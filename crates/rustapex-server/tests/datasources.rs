//! Application datasources (E05-011) against a real PostgreSQL.
#![allow(clippy::unwrap_used)]

use std::sync::Arc;

use axum::body::Body;
use axum::http::{Method, Request, StatusCode, header};
use http_body_util::BodyExt;
use rustapex_server::{AdminToken, AppState, StaticSecrets, router};
use serde_json::{Value, json};
use sqlx::PgPool;
use tower::ServiceExt;

const TOKEN: &str = "test-admin-token-0123456789abcdef0123456789";

/// `DATABASE_URL` with its database name replaced.
fn url_for(database: &str) -> String {
    let base = std::env::var("DATABASE_URL").unwrap();
    let (prefix, _) = base.rsplit_once('/').unwrap();
    format!("{prefix}/{database}")
}

async fn call(
    app: &axum::Router,
    method: Method,
    uri: &str,
    ct: &str,
    body: String,
) -> (StatusCode, Value) {
    let req = Request::builder()
        .method(method)
        .uri(uri)
        .header(header::AUTHORIZATION, format!("Bearer {TOKEN}"))
        .header(header::CONTENT_TYPE, ct)
        .body(Body::from(body))
        .unwrap();
    let res = app.clone().oneshot(req).await.unwrap();
    let status = res.status();
    let bytes = res.into_body().collect().await.unwrap().to_bytes();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

fn app_doc(datasources: Value) -> String {
    json!({
        "schema_version": "1.0",
        "application": { "id": "app_ds", "name": "DS", "slug": "ds", "version": "0.1.0" },
        "datasources": datasources,
        "pages": [ { "id": "home", "page_number": 1, "name": "Home", "path": "/" } ]
    })
    .to_string()
}

#[sqlx::test(migrator = "rustapex_db_postgres::MIGRATOR")]
async fn test_connection_reports_each_datasource(pool: PgPool) {
    let test_db: String = sqlx::query_scalar("select current_database()::text")
        .fetch_one(&pool)
        .await
        .unwrap();
    let secrets = StaticSecrets::new([
        ("RUSTAPEX_DB_PRIMARY", url_for(&test_db)),
        ("RUSTAPEX_DB_ARCHIVE", url_for("postgres")),
        (
            "RUSTAPEX_DB_DOWN",
            "postgres://nobody@127.0.0.1:1/none".to_owned(),
        ),
    ]);
    let token = Some(AdminToken::new(TOKEN).unwrap());
    let app = router(AppState::with_secrets(pool, token, Arc::new(secrets)));

    let doc = app_doc(json!({
        "primary": { "type": "postgres", "connection_secret": "RUSTAPEX_DB_PRIMARY" },
        "archive": { "type": "postgres", "connection_secret": "RUSTAPEX_DB_ARCHIVE" },
        "down":    { "type": "postgres", "connection_secret": "RUSTAPEX_DB_DOWN" },
        "missing": { "type": "postgres", "connection_secret": "RUSTAPEX_DB_MISSING" }
    }));
    let (status, body) = call(
        &app,
        Method::POST,
        "/api/v1/applications",
        "application/json",
        doc,
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");

    let (status, body) = call(
        &app,
        Method::GET,
        "/api/v1/applications/ds/datasources",
        "application/json",
        String::new(),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let by_name = |n: &str| {
        body["datasources"]
            .as_array()
            .unwrap()
            .iter()
            .find(|d| d["name"] == n)
            .unwrap()
            .clone()
    };

    // Two datasources resolve to two different databases.
    assert_eq!(by_name("primary")["health"]["status"], "ok");
    assert_eq!(by_name("primary")["health"]["database"], test_db.as_str());
    assert_eq!(by_name("archive")["health"]["status"], "ok");
    assert_eq!(by_name("archive")["health"]["database"], "postgres");

    // Failures are reported per datasource, without secret values.
    assert_eq!(by_name("down")["health"]["status"], "unavailable");
    let missing = by_name("missing");
    assert_eq!(missing["health"]["status"], "unavailable");
    assert!(
        missing["health"]["message"]
            .as_str()
            .unwrap()
            .contains("not configured")
    );
    assert!(
        !body.to_string().contains("nobody@"),
        "secret value leaked: {body}"
    );

    // Readiness lists created pools but a down datasource never makes the platform unready.
    let ready = app
        .clone()
        .oneshot(Request::get("/ready").body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(ready.status(), StatusCode::OK);
    let ready: Value =
        serde_json::from_slice(&ready.into_body().collect().await.unwrap().to_bytes()).unwrap();
    assert_eq!(
        ready["checks"]["datasources"]["RUSTAPEX_DB_PRIMARY"]["status"],
        "ok"
    );
    assert_eq!(
        ready["checks"]["datasources"]["RUSTAPEX_DB_DOWN"]["status"],
        "error"
    );
}

#[sqlx::test(migrator = "rustapex_db_postgres::MIGRATOR")]
async fn platform_secrets_are_rejected_at_import(pool: PgPool) {
    let secrets = StaticSecrets::new([("DATABASE_URL", url_for("postgres"))]);
    let token = Some(AdminToken::new(TOKEN).unwrap());
    let app = router(AppState::with_secrets(pool, token, Arc::new(secrets)));
    let doc =
        app_doc(json!({ "primary": { "type": "postgres", "connection_secret": "DATABASE_URL" } }));
    let (status, body) = call(
        &app,
        Method::POST,
        "/api/v1/applications",
        "application/json",
        doc,
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(
        body["error"]["issues"][0]["path"],
        "/datasources/primary/connection_secret"
    );
}
