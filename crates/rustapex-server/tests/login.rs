//! Sign-in, CSRF, throttling and security audit over HTTP (E07-003, -007, -008, -011).
#![allow(clippy::unwrap_used)]

use std::net::SocketAddr;
use std::time::Duration;

use axum::Router;
use axum::body::Body;
use axum::extract::ConnectInfo;
use axum::http::{HeaderMap, Method, Request, StatusCode, header};
use http_body_util::BodyExt;
use rustapex_auth::{NewUser, Password, SESSION_COOKIE, SessionToken, UserStatus, UserStore};
use rustapex_server::security::{LoginThrottleConfig, RateLimitConfig, SecurityConfig};
use rustapex_server::{AdminToken, AppState, router};
use serde_json::{Value, json};
use sqlx::PgPool;
use tower::ServiceExt;

const PASSWORD: &str = "kata-sandi-yang-panjang";
const TOKEN: &str = "test-admin-token-0123456789abcdef0123456789";
const HELLO: &str = include_str!("../../../examples/hello-world/app.yaml");

struct Reply {
    status: StatusCode,
    headers: HeaderMap,
    json: Value,
}

impl Reply {
    fn session_token(&self) -> Option<SessionToken> {
        self.headers
            .get_all(header::SET_COOKIE)
            .iter()
            .filter_map(|v| v.to_str().ok())
            .find_map(|c| c.strip_prefix(&format!("{SESSION_COOKIE}=")))
            .and_then(|rest| rest.split(';').next())
            .and_then(SessionToken::from_client)
    }
}

struct Client {
    app: Router,
    ip: SocketAddr,
}

impl Client {
    fn new(app: &Router, ip: &str) -> Self {
        Self {
            app: app.clone(),
            ip: format!("{ip}:40000").parse().unwrap(),
        }
    }

    async fn send(&self, mut req: Request<Body>) -> Reply {
        req.extensions_mut().insert(ConnectInfo(self.ip));
        let res = self.app.clone().oneshot(req).await.unwrap();
        let status = res.status();
        let headers = res.headers().clone();
        let bytes = res.into_body().collect().await.unwrap().to_bytes();
        Reply {
            status,
            headers,
            json: serde_json::from_slice(&bytes).unwrap_or(Value::Null),
        }
    }

    async fn login(&self, username: &str, password: &str) -> Reply {
        self.send(
            Request::post("/api/v1/auth/login")
                .header(header::CONTENT_TYPE, "application/json")
                .header(header::USER_AGENT, "test-browser/1.0")
                .body(Body::from(
                    json!({ "username": username, "password": password }).to_string(),
                ))
                .unwrap(),
        )
        .await
    }

    async fn with_session(
        &self,
        method: Method,
        uri: &str,
        token: &SessionToken,
        csrf: Option<&str>,
    ) -> Reply {
        let mut req = Request::builder().method(method).uri(uri).header(
            header::COOKIE,
            format!("{SESSION_COOKIE}={}", token.expose()),
        );
        if let Some(c) = csrf {
            req = req.header("x-csrf-token", c);
        }
        self.send(req.body(Body::empty()).unwrap()).await
    }
}

async fn create_user(pool: &PgPool, username: &str) -> UserStore {
    let users = UserStore::new(pool.clone());
    users
        .create(
            &NewUser {
                username: username.into(),
                email: None,
                display_name: None,
                password: Password::new(PASSWORD),
            },
            "test",
        )
        .await
        .unwrap();
    users
}

fn app_with(pool: PgPool, security: SecurityConfig) -> Router {
    router(
        AppState::builder(pool)
            .admin_token(Some(AdminToken::new(TOKEN).unwrap()))
            .security(security)
            .build(),
    )
}

async fn audit(
    pool: &PgPool,
    action: &str,
) -> Vec<(
    String,
    Option<String>,
    Value,
    Option<String>,
    Option<String>,
)> {
    sqlx::query_as(
        "select actor, object_id, new_data, host(ip_address), correlation_id
           from audit_logs where action = $1 order by created_at, id",
    )
    .bind(action)
    .fetch_all(pool)
    .await
    .unwrap()
}

#[sqlx::test(migrator = "rustapex_db_postgres::MIGRATOR")]
async fn login_logout_round_trip_with_csrf_and_audit(pool: PgPool) {
    create_user(&pool, "agus").await;
    let app = app_with(pool.clone(), SecurityConfig::default());
    let c = Client::new(&app, "203.0.113.10");

    let res = c.login(" Agus ", PASSWORD).await;
    assert_eq!(res.status, StatusCode::OK, "{}", res.json);
    let cookie = res
        .headers
        .get(header::SET_COOKIE)
        .unwrap()
        .to_str()
        .unwrap();
    for attr in ["HttpOnly", "Secure", "SameSite=Lax", "Path=/"] {
        assert!(cookie.contains(attr), "cookie lacks {attr}: {cookie}");
    }
    let token = res.session_token().unwrap();
    let csrf = res.json["csrf_token"].as_str().unwrap().to_owned();
    assert_eq!(csrf, token.csrf_token());
    assert_eq!(res.json["user"]["username"], "agus");
    assert!(
        !res.json.to_string().contains(token.expose()),
        "token only in the cookie"
    );

    let me = c
        .with_session(Method::GET, "/api/v1/auth/session", &token, None)
        .await;
    assert_eq!(me.status, StatusCode::OK);
    assert_eq!(me.json["csrf_token"], csrf.as_str());

    // CSRF: a state-changing request with the cookie but without/with a wrong token → 403.
    let r = c
        .with_session(Method::POST, "/api/v1/auth/logout", &token, None)
        .await;
    assert_eq!(r.status, StatusCode::FORBIDDEN);
    assert_eq!(r.json["error"]["code"], "csrf_failed");
    let r = c
        .with_session(
            Method::POST,
            "/api/v1/auth/logout",
            &token,
            Some(&"0".repeat(64)),
        )
        .await;
    assert_eq!(r.status, StatusCode::FORBIDDEN);
    // …and the session survived the forged attempts.
    assert_eq!(
        c.with_session(Method::GET, "/api/v1/auth/session", &token, None)
            .await
            .status,
        StatusCode::OK
    );

    let out = c
        .with_session(Method::POST, "/api/v1/auth/logout", &token, Some(&csrf))
        .await;
    assert_eq!(out.status, StatusCode::NO_CONTENT);
    // Release gate: the old cookie is rejected after logout.
    assert_eq!(
        c.with_session(Method::GET, "/api/v1/auth/session", &token, None)
            .await
            .status,
        StatusCode::UNAUTHORIZED
    );

    let login = audit(&pool, "login").await;
    assert_eq!(login.len(), 1);
    let (actor, object, data, ip, correlation) = &login[0];
    assert_eq!((actor.as_str(), object.as_deref()), ("agus", Some("agus")));
    assert_eq!(data["user_agent"], "test-browser/1.0");
    assert_eq!(ip.as_deref(), Some("203.0.113.10"));
    assert!(correlation.is_some());
    assert_eq!(audit(&pool, "logout").await[0].0, "agus");
    // Each forged CSRF attempt is an access_denied event attributed to the session owner.
    let denied = audit(&pool, "access_denied").await;
    assert_eq!(denied.len(), 2);
    assert!(denied.iter().all(|d| d.0 == "agus" && d.2["status"] == 403));
    let everything: String =
        sqlx::query_scalar("select string_agg(coalesce(new_data::text, ''), ' ') from audit_logs")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert!(!everything.contains(PASSWORD));
    assert!(!everything.contains(token.expose()));
    assert!(!everything.contains(&csrf));
}

#[sqlx::test(migrator = "rustapex_db_postgres::MIGRATOR")]
async fn failed_logins_are_indistinguishable_and_audited(pool: PgPool) {
    let users = create_user(&pool, "agus").await;
    create_user(&pool, "budi").await;
    users
        .set_status("budi", UserStatus::Disabled, "test")
        .await
        .unwrap();
    let app = app_with(pool.clone(), SecurityConfig::default());
    let c = Client::new(&app, "198.51.100.1");

    let wrong = c.login("agus", "bukan-sandi-yang-benar").await;
    let unknown = c.login("tidak-ada", PASSWORD).await;
    let disabled = c.login("budi", PASSWORD).await;
    for r in [&wrong, &unknown, &disabled] {
        assert_eq!(r.status, StatusCode::UNAUTHORIZED);
        assert_eq!(r.json, wrong.json, "same body for every failure");
        assert!(r.session_token().is_none());
    }
    assert_eq!(wrong.json["error"]["code"], "invalid_credentials");
    let empty = c.login("", "").await;
    assert_eq!(empty.status, StatusCode::UNAUTHORIZED);

    let failed = audit(&pool, "login_failed").await;
    let reasons: Vec<_> = failed
        .iter()
        .map(|f| f.2["reason"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(
        reasons,
        [
            "invalid_credentials",
            "invalid_credentials",
            "disabled",
            "malformed"
        ]
    );
    assert!(
        failed
            .iter()
            .all(|f| f.0 == "anonymous" && f.3.as_deref() == Some("198.51.100.1"))
    );
    assert!(
        audit(&pool, "access_denied").await.is_empty(),
        "failed sign-ins are not double-counted"
    );
}

#[sqlx::test(migrator = "rustapex_db_postgres::MIGRATOR")]
async fn repeated_failures_are_throttled_per_user_and_per_ip(pool: PgPool) {
    create_user(&pool, "agus").await;
    create_user(&pool, "citra").await;
    let app = app_with(
        pool.clone(),
        SecurityConfig {
            login_throttle: LoginThrottleConfig {
                user_threshold: 3,
                ip_threshold: 6,
                base_delay: Duration::from_secs(30),
                max_delay: Duration::from_secs(60),
            },
            ..Default::default()
        },
    );
    let attacker = Client::new(&app, "192.0.2.66");
    for _ in 0..3 {
        assert_eq!(
            attacker.login("agus", "salah-salah-salah").await.status,
            StatusCode::UNAUTHORIZED
        );
    }
    // The account is locked for everyone, even with the right password — no hashing happens.
    let locked = attacker.login("agus", PASSWORD).await;
    assert_eq!(locked.status, StatusCode::TOO_MANY_REQUESTS);
    let retry: u64 = locked.headers[header::RETRY_AFTER]
        .to_str()
        .unwrap()
        .parse()
        .unwrap();
    assert!((1..=30).contains(&retry));
    let elsewhere = Client::new(&app, "192.0.2.77");
    assert_eq!(
        elsewhere.login("agus", PASSWORD).await.status,
        StatusCode::TOO_MANY_REQUESTS
    );

    // Unknown usernames are throttled exactly the same way (no account enumeration).
    for _ in 0..3 {
        elsewhere.login("hantu", "apa-saja-boleh-di-sini").await;
    }
    assert_eq!(
        elsewhere
            .login("hantu", "apa-saja-boleh-di-sini")
            .await
            .status,
        StatusCode::TOO_MANY_REQUESTS
    );

    // Per-IP: the attacker's address hits its limit across usernames.
    for i in 0..3 {
        attacker
            .login(&format!("user{i}"), "salah-salah-salah")
            .await;
    }
    assert_eq!(
        attacker.login("citra", PASSWORD).await.status,
        StatusCode::TOO_MANY_REQUESTS
    );
    // A different client can still sign in to an untouched account.
    let friend = Client::new(&app, "192.0.2.88");
    assert_eq!(friend.login("citra", PASSWORD).await.status, StatusCode::OK);

    let throttled = audit(&pool, "login_failed")
        .await
        .into_iter()
        .filter(|f| f.2["reason"] == "throttled")
        .count();
    assert_eq!(throttled, 4);
}

#[sqlx::test(migrator = "rustapex_db_postgres::MIGRATOR")]
async fn global_rate_limit_answers_429_but_spares_probes(pool: PgPool) {
    let app = app_with(
        pool,
        SecurityConfig {
            rate_limit: RateLimitConfig {
                per_second: 1,
                burst: 3,
            },
            ..Default::default()
        },
    );
    let noisy = Client::new(&app, "192.0.2.1");
    let get = |uri: &'static str| Request::get(uri).body(Body::empty()).unwrap();
    for _ in 0..3 {
        assert_eq!(
            noisy.send(get("/api/v1/runtime/apps/none")).await.status,
            StatusCode::NOT_FOUND
        );
    }
    let limited = noisy.send(get("/api/v1/runtime/apps/none")).await;
    assert_eq!(limited.status, StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(limited.json["error"]["code"], "too_many_requests");
    assert!(limited.headers.contains_key(header::RETRY_AFTER));
    assert_eq!(noisy.send(get("/health")).await.status, StatusCode::OK);
    let quiet = Client::new(&app, "192.0.2.2");
    assert_eq!(
        quiet.send(get("/api/v1/runtime/apps/none")).await.status,
        StatusCode::NOT_FOUND
    );
}

#[sqlx::test(migrator = "rustapex_db_postgres::MIGRATOR")]
async fn cross_origin_posts_and_session_fixation_are_refused(pool: PgPool) {
    create_user(&pool, "agus").await;
    let app = app_with(pool.clone(), SecurityConfig::default());
    let c = Client::new(&app, "203.0.113.20");

    // Login CSRF: a form on another site cannot sign the victim in.
    let forged = c
        .send(
            Request::post("/api/v1/auth/login")
                .header(header::CONTENT_TYPE, "application/json")
                .header(header::HOST, "localhost:8080")
                .header(header::ORIGIN, "https://evil.example")
                .body(Body::from(
                    json!({ "username": "agus", "password": PASSWORD }).to_string(),
                ))
                .unwrap(),
        )
        .await;
    assert_eq!(forged.status, StatusCode::FORBIDDEN);
    assert_eq!(forged.json["error"]["code"], "csrf_failed");
    assert_eq!(audit(&pool, "access_denied").await.len(), 1);

    // Same-origin sign-in works and replaces any session the browser already had.
    let first = c.login("agus", PASSWORD).await.session_token().unwrap();
    let second = c
        .send(
            Request::post("/api/v1/auth/login")
                .header(header::CONTENT_TYPE, "application/json")
                .header(header::HOST, "localhost:8080")
                .header(header::ORIGIN, "http://localhost:8080")
                .header(
                    header::COOKIE,
                    format!("{SESSION_COOKIE}={}", first.expose()),
                )
                .body(Body::from(
                    json!({ "username": "agus", "password": PASSWORD }).to_string(),
                ))
                .unwrap(),
        )
        .await;
    assert_eq!(second.status, StatusCode::OK);
    let second = second.session_token().unwrap();
    assert_ne!(first, second);
    assert_ne!(
        first.csrf_token(),
        second.csrf_token(),
        "CSRF token rotates with the session"
    );
    assert_eq!(
        c.with_session(Method::GET, "/api/v1/auth/session", &first, None)
            .await
            .status,
        StatusCode::UNAUTHORIZED
    );
    // The old session's CSRF token does not work with the new session.
    assert_eq!(
        c.with_session(
            Method::POST,
            "/api/v1/auth/logout",
            &second,
            Some(&first.csrf_token())
        )
        .await
        .status,
        StatusCode::FORBIDDEN
    );
}

#[sqlx::test(migrator = "rustapex_db_postgres::MIGRATOR")]
async fn runtime_serves_protected_apps_to_signed_in_users_only(pool: PgPool) {
    create_user(&pool, "agus").await;
    let app = app_with(pool.clone(), SecurityConfig::default());
    let c = Client::new(&app, "203.0.113.30");
    let admin = |method: Method, uri: String, body: String, ct: &'static str| {
        Request::builder()
            .method(method)
            .uri(uri)
            .header(header::AUTHORIZATION, format!("Bearer {TOKEN}"))
            .header(header::CONTENT_TYPE, ct)
            .body(Body::from(body))
            .unwrap()
    };
    let secured = HELLO
        .replace("authentication: false", "authentication: true")
        .replace("slug: hello", "slug: secured")
        .replace("id: app_hello", "id: app_secured");
    let created = c
        .send(admin(
            Method::POST,
            "/api/v1/applications".into(),
            secured,
            "application/yaml",
        ))
        .await;
    assert_eq!(created.status, StatusCode::CREATED, "{}", created.json);
    let published = c
        .send(admin(
            Method::POST,
            "/api/v1/applications/secured/publish".into(),
            String::new(),
            "application/json",
        ))
        .await;
    assert_eq!(published.status, StatusCode::OK);

    let anonymous = c
        .send(
            Request::get("/api/v1/runtime/apps/secured")
                .body(Body::empty())
                .unwrap(),
        )
        .await;
    assert_eq!(anonymous.status, StatusCode::UNAUTHORIZED);
    assert_eq!(anonymous.json["error"]["code"], "authentication_required");
    // AC-08: the denied direct API call is audited.
    let denied = audit(&pool, "access_denied").await;
    assert_eq!(denied.len(), 1);
    assert_eq!(denied[0].1.as_deref(), Some("/api/v1/runtime/apps/secured"));
    assert_eq!(denied[0].3.as_deref(), Some("203.0.113.30"));

    let token = c.login("agus", PASSWORD).await.session_token().unwrap();
    let shell = c
        .with_session(Method::GET, "/api/v1/runtime/apps/secured", &token, None)
        .await;
    assert_eq!(shell.status, StatusCode::OK, "{}", shell.json);
    let page = c
        .with_session(
            Method::GET,
            "/api/v1/runtime/apps/secured/page",
            &token,
            None,
        )
        .await;
    assert_eq!(page.status, StatusCode::OK);

    // A forged or ended session is treated as anonymous.
    let forged = SessionToken::from_client(&"a".repeat(64)).unwrap();
    assert_eq!(
        c.with_session(Method::GET, "/api/v1/runtime/apps/secured", &forged, None)
            .await
            .status,
        StatusCode::UNAUTHORIZED
    );
}
