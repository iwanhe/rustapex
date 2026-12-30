//! Create pages from a table (E08-012): `POST /api/v1/applications/{slug}/generate`.
#![allow(clippy::unwrap_used)]

use std::sync::Arc;

use axum::Router;
use axum::body::Body;
use axum::http::{Method, Request, StatusCode, header};
use http_body_util::BodyExt;
use rustapex_auth::{NewUser, Password, SESSION_COOKIE, UserStore};
use rustapex_server::{AppState, StaticSecrets, router};
use serde_json::{Value, json};
use sqlx::PgPool;
use tower::ServiceExt;

mod common;
use common::TOKEN;

const TABLES: &str =
    "create table departments (code varchar(10) primary key, name varchar(100) not null);
create table purchase_requests (
    id           bigint generated always as identity primary key,
    request_date date not null default current_date,
    department   varchar(10) not null references departments (code),
    description  varchar(200) not null,
    amount       numeric(15, 0) not null,
    created_at   timestamptz not null default now()
);
create table event_log (line text);";

/// A new application as the Builder creates it: a home page and no datasource.
const NEW_APP: &str = r#"{
  "schema_version": "1.1",
  "application": { "id": "app_shop", "name": "Shop", "slug": "shop", "version": "0.1.0", "home_page": "home",
                   "security": { "authentication": false } },
  "pages": [{ "id": "home", "page_number": 1, "name": "Home", "path": "/" }]
}"#;

const AUDITOR_TOKEN: &str = "rpx_fedcba9876543210fedcba9876543210fedcba9876543210fedcba9876543210";

fn url_for(database: &str) -> String {
    let base = std::env::var("DATABASE_URL").unwrap();
    let (prefix, _) = base.rsplit_once('/').unwrap();
    format!("{prefix}/{database}")
}

/// The test database doubles as the application datasource `RUSTAPEX_DB_PRIMARY`.
async fn app_for(pool: PgPool) -> Router {
    sqlx::raw_sql(TABLES).execute(&pool).await.unwrap();
    let db: String = sqlx::query_scalar("select current_database()::text")
        .fetch_one(&pool)
        .await
        .unwrap();
    let secrets = StaticSecrets::new([("RUSTAPEX_DB_PRIMARY", url_for(&db))]);
    let pool = common::seeded(pool).await;
    common::seed_user(
        &pool,
        "auditor",
        &["AUDITOR"],
        Some((AUDITOR_TOKEN, &["apps:read"])),
    )
    .await;
    let app = router(AppState::with_secrets(pool, Arc::new(secrets)));
    let (s, b) = call(
        &app,
        Method::POST,
        "/api/v1/applications",
        NEW_APP,
        TOKEN,
        None,
    )
    .await;
    assert_eq!(s, StatusCode::CREATED, "{b}");
    app
}

async fn call(
    app: &Router,
    method: Method,
    uri: &str,
    body: &str,
    token: &str,
    if_match: Option<&str>,
) -> (StatusCode, Value) {
    let mut req = Request::builder()
        .method(method)
        .uri(uri)
        .header(header::CONTENT_TYPE, "application/json")
        .header(header::AUTHORIZATION, format!("Bearer {token}"));
    if let Some(tag) = if_match {
        req = req.header(header::IF_MATCH, tag);
    }
    let res = app
        .clone()
        .oneshot(req.body(Body::from(body.to_owned())).unwrap())
        .await
        .unwrap();
    let status = res.status();
    let bytes = res.into_body().collect().await.unwrap().to_bytes();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

const GENERATE: &str = "/api/v1/applications/shop/generate";

async fn generate(app: &Router, body: Value) -> (StatusCode, Value) {
    call(app, Method::POST, GENERATE, &body.to_string(), TOKEN, None).await
}

async fn definition(app: &Router) -> Value {
    let (s, b) = call(
        app,
        Method::GET,
        "/api/v1/applications/shop/export?format=json&revision=1",
        "",
        TOKEN,
        None,
    )
    .await;
    assert_eq!(s, StatusCode::OK, "{b}");
    b
}

#[sqlx::test(migrator = "rustapex_db_postgres::MIGRATOR")]
async fn generates_report_and_form_pages_into_the_draft(pool: PgPool) {
    let app = app_for(pool).await;
    let (s, b) = generate(
        &app,
        json!({ "datasource": "primary", "connection_secret": "RUSTAPEX_DB_PRIMARY", "table": "purchase_requests" }),
    )
    .await;
    assert_eq!(s, StatusCode::OK, "{b}");
    assert_eq!(b["report_page"], "purchase_requests_list");
    assert_eq!(b["form_page"], "purchase_requests_form");
    assert_eq!(b["version"]["revision"], 1);

    let def = definition(&app).await;
    assert_eq!(
        def["datasources"]["primary"]["connection_secret"],
        "RUSTAPEX_DB_PRIMARY"
    );
    let form = def["pages"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["id"] == "purchase_requests_form")
        .unwrap();
    let items = form["regions"][0]["items"].as_array().unwrap();
    let names: Vec<_> = items.iter().map(|i| i["name"].as_str().unwrap()).collect();
    assert_eq!(
        names,
        [
            "request_date",
            "department",
            "description",
            "amount",
            "created_at"
        ]
    );
    // The foreign key became a table LOV on the referenced table, read from the catalogue.
    assert_eq!(
        items[1]["lov"],
        json!({ "datasource": "primary", "table": "departments", "value_column": "code", "label_column": "name" })
    );
    assert_eq!(
        def["application"]["navigation"]["items"][0]["page"],
        "purchase_requests_list"
    );

    // The generated application passes the catalogue check, so it can be published.
    let (s, b) = call(
        &app,
        Method::POST,
        "/api/v1/applications/shop/publish",
        "",
        TOKEN,
        None,
    )
    .await;
    assert_eq!(s, StatusCode::OK, "{b}");

    // The published report runs: it sorts only by columns it shows (the key breaks ties).
    let report = app
        .clone()
        .oneshot(
            Request::get("/api/v1/runtime/apps/shop/regions/purchase_requests_report/rows")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let status = report.status();
    let bytes = report.into_body().collect().await.unwrap().to_bytes();
    assert_eq!(
        status,
        StatusCode::OK,
        "{}",
        String::from_utf8_lossy(&bytes)
    );

    // Generating again (from the live version now) opens a new draft with fresh names.
    let (s, b) = generate(
        &app,
        json!({ "datasource": "primary", "table": "purchase_requests" }),
    )
    .await;
    assert_eq!(s, StatusCode::CREATED, "{b}");
    assert_eq!(b["version"]["revision"], 2);
    assert_eq!(b["report_page"], "purchase_requests_list_2");
}

#[sqlx::test(migrator = "rustapex_db_postgres::MIGRATOR")]
async fn refuses_tables_and_datasources_it_cannot_use(pool: PgPool) {
    let app = app_for(pool).await;
    // No primary key: a form could not open a row.
    let (s, b) = generate(
        &app,
        json!({ "datasource": "primary", "connection_secret": "RUSTAPEX_DB_PRIMARY", "table": "event_log" }),
    )
    .await;
    assert_eq!(s, StatusCode::BAD_REQUEST, "{b}");
    assert!(
        b["message"]
            .as_str()
            .unwrap_or_default()
            .contains("no primary key")
            || b.to_string().contains("no primary key"),
        "{b}"
    );

    // An unknown table.
    let (s, _) = generate(
        &app,
        json!({ "datasource": "primary", "connection_secret": "RUSTAPEX_DB_PRIMARY", "table": "nope" }),
    )
    .await;
    assert_eq!(s, StatusCode::NOT_FOUND);

    // An undeclared datasource needs its secret; a platform secret is never used.
    let (s, _) = generate(
        &app,
        json!({ "datasource": "primary", "table": "purchase_requests" }),
    )
    .await;
    assert_eq!(s, StatusCode::NOT_FOUND);
    for secret in ["DATABASE_URL", "RUSTAPEX_BOOTSTRAP_API_TOKEN"] {
        let (s, b) = generate(
            &app,
            json!({ "datasource": "primary", "connection_secret": secret, "table": "purchase_requests" }),
        )
        .await;
        assert_eq!(s, StatusCode::BAD_REQUEST, "{secret}: {b}");
    }
    // An unconfigured application secret.
    let (s, _) = generate(
        &app,
        json!({ "datasource": "primary", "connection_secret": "RUSTAPEX_DB_OTHER", "table": "purchase_requests" }),
    )
    .await;
    assert!(s.is_client_error() || s.is_server_error(), "{s}");
    assert_ne!(s, StatusCode::OK);

    // Malformed requests.
    let (s, _) = generate(
        &app,
        json!({ "datasource": "Primary", "table": "purchase_requests" }),
    )
    .await;
    assert_eq!(s, StatusCode::BAD_REQUEST);
    let (s, _) = generate(
        &app,
        json!({ "datasource": "primary", "table": "purchase_requests", "sql": "drop" }),
    )
    .await;
    assert!(s.is_client_error());

    // Nothing was saved by any refused request.
    let def = definition(&app).await;
    assert_eq!(def["pages"].as_array().unwrap().len(), 1);
    assert!(
        def.get("datasources")
            .is_none_or(|d| d.as_object().is_none_or(serde_json::Map::is_empty))
    );
}

#[sqlx::test(migrator = "rustapex_db_postgres::MIGRATOR")]
async fn needs_apps_write_and_the_current_checksum(pool: PgPool) {
    let app = app_for(pool).await;
    let body = json!({ "datasource": "primary", "connection_secret": "RUSTAPEX_DB_PRIMARY", "table": "purchase_requests" }).to_string();

    let (s, _) = call(&app, Method::POST, GENERATE, &body, AUDITOR_TOKEN, None).await;
    assert_eq!(s, StatusCode::FORBIDDEN);
    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri(GENERATE)
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(body.clone()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::UNAUTHORIZED);

    // A stale checksum is refused and changes nothing.
    let stale = format!("\"{}\"", "0".repeat(64));
    let (s, _) = call(&app, Method::POST, GENERATE, &body, TOKEN, Some(&stale)).await;
    assert_eq!(s, StatusCode::PRECONDITION_FAILED);
    assert_eq!(definition(&app).await["pages"].as_array().unwrap().len(), 1);

    let (_, detail) = call(
        &app,
        Method::GET,
        "/api/v1/applications/shop",
        "",
        TOKEN,
        None,
    )
    .await;
    let checksum = detail["versions"][0]["checksum"]
        .as_str()
        .unwrap()
        .to_owned();
    let (s, b) = call(
        &app,
        Method::POST,
        GENERATE,
        &body,
        TOKEN,
        Some(&format!("\"{checksum}\"")),
    )
    .await;
    assert_eq!(s, StatusCode::OK, "{b}");
}

/// Signs in a new user with a password and answers their session cookie.
async fn session(app: &Router, pool: &PgPool, username: &str) -> String {
    UserStore::new(pool.clone())
        .create(
            &NewUser {
                username: username.into(),
                email: None,
                display_name: None,
                password: Password::new("kata-sandi-yang-panjang"),
            },
            "test",
        )
        .await
        .unwrap();
    let req = Request::post("/api/v1/auth/login")
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(
            json!({ "username": username, "password": "kata-sandi-yang-panjang" }).to_string(),
        ))
        .unwrap();
    let res = app.clone().oneshot(req).await.unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    res.headers()
        .get_all(header::SET_COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .find(|c| c.starts_with(&format!("{SESSION_COOKIE}=")))
        .and_then(|c| c.split(';').next())
        .unwrap()
        .to_owned()
}

async fn runtime(app: &Router, uri: &str, cookie: &str) -> Value {
    let req = Request::get(uri)
        .header(header::COOKIE, cookie)
        .body(Body::empty())
        .unwrap();
    let res = app.clone().oneshot(req).await.unwrap();
    let status = res.status();
    let bytes = res.into_body().collect().await.unwrap().to_bytes();
    let body: Value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    assert_eq!(status, StatusCode::OK, "{uri}: {body}");
    body
}

#[sqlx::test(migrator = "rustapex_db_postgres::MIGRATOR")]
async fn generates_a_master_detail_form_that_lists_the_records_lines(pool: PgPool) {
    let app = app_for(pool.clone()).await;
    sqlx::raw_sql(
        "create table purchase_request_lines (
            id bigint generated always as identity primary key,
            request_id bigint not null references purchase_requests (id),
            item varchar(100) not null,
            quantity numeric(12, 0) not null);
         insert into departments values ('IT', 'Information Technology');
         insert into purchase_requests (department, description, amount)
              values ('IT', 'Laptops', 300), ('IT', 'Desks', 100);
         insert into purchase_request_lines (request_id, item, quantity)
              values (1, 'Laptop', 2), (1, 'Dock', 2), (2, 'Desk', 4);",
    )
    .execute(&pool)
    .await
    .unwrap();

    // A detail table that does not point to the table is refused, saying why (negative).
    let (s, b) = generate(
        &app,
        json!({ "datasource": "primary", "connection_secret": "RUSTAPEX_DB_PRIMARY",
                "table": "purchase_requests", "detail": "departments" }),
    )
    .await;
    assert_eq!(s, StatusCode::BAD_REQUEST, "{b}");
    assert!(
        b["error"]["message"]
            .as_str()
            .unwrap()
            .contains("no single-column foreign key"),
        "{b}"
    );
    let (s, b) = generate(
        &app,
        json!({ "datasource": "primary", "connection_secret": "RUSTAPEX_DB_PRIMARY",
                "table": "purchase_requests", "detail": "Lines; drop" }),
    )
    .await;
    assert_eq!(s, StatusCode::BAD_REQUEST, "{b}");

    let (s, b) = generate(
        &app,
        json!({ "datasource": "primary", "connection_secret": "RUSTAPEX_DB_PRIMARY",
                "table": "purchase_requests", "detail": "purchase_request_lines" }),
    )
    .await;
    assert_eq!(s, StatusCode::OK, "{b}");
    assert_eq!(b["detail_region"], "purchase_request_lines_report");
    let (s, b) = call(
        &app,
        Method::POST,
        "/api/v1/applications/shop/publish",
        "",
        TOKEN,
        None,
    )
    .await;
    assert_eq!(s, StatusCode::OK, "{b}");

    // Opening a record shows its lines, and only its lines.
    let cookie = session(&app, &pool, "ana").await;
    let lines = |key: &'static str| {
        let app = app.clone();
        let cookie = cookie.clone();
        async move {
            let state = runtime(
                &app,
                &format!(
                    "/api/v1/runtime/apps/shop/page/state?path=/purchase-requests/edit&key={key}"
                ),
                &cookie,
            )
            .await;
            assert_eq!(state["key"], key);
            let rows = runtime(
                &app,
                "/api/v1/runtime/apps/shop/regions/purchase_request_lines_report/rows",
                &cookie,
            )
            .await;
            assert_eq!(rows["columns"], json!(["id", "item", "quantity"]));
            rows["rows"]
                .as_array()
                .unwrap()
                .iter()
                .map(|r| r[1].as_str().unwrap().to_owned())
                .collect::<Vec<_>>()
        }
    };
    assert_eq!(lines("1").await, ["Laptop", "Dock"]);
    assert_eq!(lines("2").await, ["Desk"]);
    // A new record has no lines yet.
    runtime(
        &app,
        "/api/v1/runtime/apps/shop/page/state?path=/purchase-requests/edit",
        &cookie,
    )
    .await;
    let rows = runtime(
        &app,
        "/api/v1/runtime/apps/shop/regions/purchase_request_lines_report/rows",
        &cookie,
    )
    .await;
    assert_eq!(rows["rows"], json!([]));
}
