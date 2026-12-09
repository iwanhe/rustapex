//! Session endpoints over HTTP (E07-004).
#![allow(clippy::unwrap_used)]

use std::io::Write;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::Router;
use axum::body::Body;
use axum::http::{Method, Request, StatusCode, header};
use http_body_util::BodyExt;
use rustapex_auth::{
    ClientInfo, NewUser, Password, SESSION_COOKIE, SessionConfig, SessionStore, SessionToken,
    UserStatus, UserStore,
};
use rustapex_server::{AppState, router};
use serde_json::Value;
use sqlx::PgPool;
use tower::ServiceExt;

async fn user_and_session(pool: &PgPool, config: SessionConfig) -> (UserStore, SessionToken) {
    let users = UserStore::new(pool.clone());
    let user = users
        .create(
            &NewUser {
                username: "dewi".into(),
                email: None,
                display_name: Some("Dewi".into()),
                password: Password::new("panjang-sekali-sandinya"),
            },
            "test",
        )
        .await
        .unwrap();
    let (token, _) = SessionStore::new(pool.clone(), config)
        .create(user.id, &ClientInfo::default())
        .await
        .unwrap();
    (users, token)
}

async fn call(
    app: &Router,
    method: Method,
    uri: &str,
    token: Option<&SessionToken>,
) -> (StatusCode, Vec<String>, Value) {
    let mut req = Request::builder().method(method.clone()).uri(uri);
    if let Some(t) = token {
        req = req.header(
            header::COOKIE,
            format!("theme=dark; {SESSION_COOKIE}={}", t.expose()),
        );
        if method != Method::GET {
            req = req.header("x-csrf-token", t.csrf_token());
        }
    }
    let res = app
        .clone()
        .oneshot(req.body(Body::empty()).unwrap())
        .await
        .unwrap();
    let status = res.status();
    let cookies = res
        .headers()
        .get_all(header::SET_COOKIE)
        .iter()
        .map(|v| v.to_str().unwrap().to_owned())
        .collect();
    let bytes = res.into_body().collect().await.unwrap().to_bytes();
    (
        status,
        cookies,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

#[sqlx::test(migrator = "rustapex_db_postgres::MIGRATOR")]
async fn session_is_unusable_after_logout(pool: PgPool) {
    let (_, token) = user_and_session(&pool, SessionConfig::default()).await;
    let app = router(AppState::new(pool, None));

    let (s, _, body) = call(&app, Method::GET, "/api/v1/auth/session", Some(&token)).await;
    assert_eq!(s, StatusCode::OK, "{body}");
    assert_eq!(body["user"]["username"], "dewi");
    assert!(body["session"]["absolute_expires_at"].is_string());
    assert!(
        !body.to_string().contains("password"),
        "no hash or password in responses: {body}"
    );

    let (s, cookies, _) = call(&app, Method::POST, "/api/v1/auth/logout", Some(&token)).await;
    assert_eq!(s, StatusCode::NO_CONTENT);
    assert!(
        cookies
            .iter()
            .any(|c| c.starts_with(&format!("{SESSION_COOKIE}=;")) && c.contains("Max-Age=0"))
    );

    // Release gate: the same cookie must not work after logout.
    let (s, cookies, body) = call(&app, Method::GET, "/api/v1/auth/session", Some(&token)).await;
    assert_eq!(s, StatusCode::UNAUTHORIZED, "{body}");
    assert_eq!(body["error"]["code"], "authentication_required");
    assert!(
        cookies.iter().any(|c| c.contains("Max-Age=0")),
        "dead cookie is cleared"
    );

    // Logging out again is harmless.
    assert_eq!(
        call(&app, Method::POST, "/api/v1/auth/logout", Some(&token))
            .await
            .0,
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        call(&app, Method::POST, "/api/v1/auth/logout", None)
            .await
            .0,
        StatusCode::NO_CONTENT
    );
}

#[sqlx::test(migrator = "rustapex_db_postgres::MIGRATOR")]
async fn expired_sessions_and_disabled_users_get_401(pool: PgPool) {
    let config = SessionConfig {
        idle_timeout: Duration::from_secs(1),
        absolute_timeout: Duration::from_secs(60),
        touch_interval: Duration::from_secs(60),
    };
    let (users, token) = user_and_session(&pool, config).await;
    let app = router(
        AppState::builder(pool.clone())
            .session_config(config)
            .build(),
    );
    assert_eq!(
        call(&app, Method::GET, "/api/v1/auth/session", Some(&token))
            .await
            .0,
        StatusCode::OK
    );
    tokio::time::sleep(Duration::from_millis(1300)).await;
    assert_eq!(
        call(&app, Method::GET, "/api/v1/auth/session", Some(&token))
            .await
            .0,
        StatusCode::UNAUTHORIZED
    );

    let user = users.find("dewi").await.unwrap().unwrap();
    let (fresh, _) = SessionStore::new(pool.clone(), SessionConfig::default())
        .create(user.id, &ClientInfo::default())
        .await
        .unwrap();
    let app = router(AppState::new(pool, None));
    assert_eq!(
        call(&app, Method::GET, "/api/v1/auth/session", Some(&fresh))
            .await
            .0,
        StatusCode::OK
    );
    users
        .set_status("dewi", UserStatus::Disabled, "admin")
        .await
        .unwrap();
    assert_eq!(
        call(&app, Method::GET, "/api/v1/auth/session", Some(&fresh))
            .await
            .0,
        StatusCode::UNAUTHORIZED
    );
}

#[sqlx::test(migrator = "rustapex_db_postgres::MIGRATOR")]
async fn missing_malformed_and_forged_cookies_get_401(pool: PgPool) {
    let app = router(AppState::new(pool, None));
    assert_eq!(
        call(&app, Method::GET, "/api/v1/auth/session", None)
            .await
            .0,
        StatusCode::UNAUTHORIZED
    );
    let forged = SessionToken::from_client(&"f".repeat(64)).unwrap();
    assert_eq!(
        call(&app, Method::GET, "/api/v1/auth/session", Some(&forged))
            .await
            .0,
        StatusCode::UNAUTHORIZED
    );
    let res = app
        .clone()
        .oneshot(
            Request::get("/api/v1/auth/session")
                .header(header::COOKIE, format!("{SESSION_COOKIE}=' or 1=1 --"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
}

/// Captures everything the server logs, down to TRACE.
#[derive(Clone, Default)]
struct Captured(Arc<Mutex<Vec<u8>>>);

impl Write for Captured {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(buf);
        Ok(buf.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

#[sqlx::test(migrator = "rustapex_db_postgres::MIGRATOR")]
async fn session_tokens_never_appear_in_logs(pool: PgPool) {
    let logs = Captured::default();
    let writer = logs.clone();
    let subscriber = tracing_subscriber::fmt()
        .with_max_level(tracing::Level::TRACE)
        .with_ansi(false)
        .with_writer(move || writer.clone())
        .finish();
    let _guard = tracing::subscriber::set_default(subscriber);

    let (_, token) = user_and_session(&pool, SessionConfig::default()).await;
    let app = router(AppState::new(pool, None));
    call(&app, Method::GET, "/api/v1/auth/session", Some(&token)).await;
    call(&app, Method::POST, "/api/v1/auth/logout", Some(&token)).await;
    call(&app, Method::GET, "/api/v1/auth/session", Some(&token)).await;
    tracing::debug!(?token, "debug-printing the token type itself");

    let text = String::from_utf8(logs.0.lock().unwrap().clone()).unwrap();
    assert!(
        text.contains("SessionToken(***)"),
        "logging captured nothing useful:\n{text}"
    );
    assert!(!text.contains(token.expose()), "token leaked into logs");
}
