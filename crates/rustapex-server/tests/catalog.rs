//! Schema discovery (E05-005) and catalogue verification on publish/rollback (E05-009).
#![allow(clippy::unwrap_used)]

use std::sync::Arc;

use axum::Router;
use axum::body::Body;
use axum::http::{Method, Request, StatusCode, header};
use http_body_util::BodyExt;
use rustapex_server::{AppState, StaticSecrets, router};
use serde_json::{Value, json};
use sqlx::PgPool;
use tower::ServiceExt;

mod common;
use common::TOKEN;

const PURCHASE_REQUEST: &str = include_str!("../../../examples/purchase-request/app.yaml");

const PURCHASE_TABLE: &str =
    "create table departments (code varchar(10) primary key, name varchar(100) not null);
create table purchase_requests (
    id               bigint generated always as identity primary key,
    request_number   varchar(30) not null,
    request_date     date not null,
    department       varchar(10) not null,
    amount           numeric(18,2) not null,
    status           varchar(20) not null default 'DRAFT',
    description      varchar(200)
)";

fn url_for(database: &str) -> String {
    let base = std::env::var("DATABASE_URL").unwrap();
    let (prefix, _) = base.rsplit_once('/').unwrap();
    format!("{prefix}/{database}")
}

/// The test database doubles as the application datasource `RUSTAPEX_DB_PRIMARY`.
async fn app_for(pool: PgPool) -> Router {
    let db: String = sqlx::query_scalar("select current_database()::text")
        .fetch_one(&pool)
        .await
        .unwrap();
    let secrets = StaticSecrets::new([("RUSTAPEX_DB_PRIMARY", url_for(&db))]);
    router(AppState::with_secrets(
        common::seeded(pool).await,
        Arc::new(secrets),
    ))
}

async fn call(
    app: &Router,
    method: Method,
    uri: &str,
    ct: &str,
    body: &str,
    auth: bool,
) -> (StatusCode, Value) {
    let mut req = Request::builder()
        .method(method)
        .uri(uri)
        .header(header::CONTENT_TYPE, ct);
    if auth {
        req = req.header(header::AUTHORIZATION, format!("Bearer {TOKEN}"));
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

async fn admin_get(app: &Router, uri: &str) -> (StatusCode, Value) {
    call(app, Method::GET, uri, "application/json", "", true).await
}

async fn publish(app: &Router, slug: &str) -> (StatusCode, Value) {
    call(
        app,
        Method::POST,
        &format!("/api/v1/applications/{slug}/publish"),
        "application/json",
        "",
        true,
    )
    .await
}

fn issue_paths(body: &Value) -> Vec<String> {
    body["error"]["issues"]
        .as_array()
        .unwrap_or_else(|| panic!("no issues in {body}"))
        .iter()
        .map(|i| {
            assert_eq!(i["kind"], "catalog", "{i}");
            i["path"].as_str().unwrap().to_owned()
        })
        .collect()
}

#[sqlx::test(migrator = "rustapex_db_postgres::MIGRATOR")]
async fn publish_is_refused_until_the_tables_exist(pool: PgPool) {
    let app = app_for(pool.clone()).await;
    let (s, b) = call(
        &app,
        Method::POST,
        "/api/v1/applications",
        "application/yaml",
        PURCHASE_REQUEST,
        true,
    )
    .await;
    assert_eq!(s, StatusCode::CREATED, "{b}");

    // No table yet: both regions point at a missing table.
    let (s, b) = publish(&app, "purchase-request").await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{b}");
    assert_eq!(
        issue_paths(&b),
        [
            "/pages/0/regions[request_report]/source/table",
            "/pages/1/regions[request_header]/items[department]/lov/table",
            "/pages/1/regions[request_header]/source/table",
        ]
    );
    assert!(b.to_string().contains("public.purchase_requests"));

    // A table missing two columns: every bad reference is reported with its exact path.
    sqlx::raw_sql(sqlx::AssertSqlSafe(
        PURCHASE_TABLE
            .replace(
                "    status           varchar(20) not null default 'DRAFT',\n",
                "",
            )
            .replace("    description      varchar(200)\n", "    unused int\n"),
    ))
    .execute(&pool)
    .await
    .unwrap();
    let (s, b) = publish(&app, "purchase-request").await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{b}");
    assert_eq!(
        issue_paths(&b),
        [
            "/pages/0/regions[request_report]/source/columns/3",
            "/pages/0/regions[request_report]/source/columns/5",
            "/pages/1/regions[request_header]/items[description]/source",
            "/pages/1/regions[request_header]/items[status]/source",
        ]
    );

    // Fix the database: the same draft now publishes (the catalogue was re-read, not cached).
    sqlx::raw_sql("alter table purchase_requests add column status varchar(20), add column description varchar(200)")
        .execute(&pool)
        .await
        .unwrap();
    let (s, b) = publish(&app, "purchase-request").await;
    assert_eq!(s, StatusCode::OK, "{b}");
    assert_eq!(b["version"]["status"], "published");
}

#[sqlx::test(migrator = "rustapex_db_postgres::MIGRATOR")]
async fn rollback_is_verified_against_the_current_database(pool: PgPool) {
    sqlx::raw_sql(PURCHASE_TABLE).execute(&pool).await.unwrap();
    let app = app_for(pool.clone()).await;
    call(
        &app,
        Method::POST,
        "/api/v1/applications",
        "application/yaml",
        PURCHASE_REQUEST,
        true,
    )
    .await;
    assert_eq!(publish(&app, "purchase-request").await.0, StatusCode::OK);

    let v2 = PURCHASE_REQUEST.replace("version: 1.1.0", "version: 1.1.1");
    call(
        &app,
        Method::PUT,
        "/api/v1/applications/purchase-request/draft",
        "application/yaml",
        &v2,
        true,
    )
    .await;
    assert_eq!(publish(&app, "purchase-request").await.0, StatusCode::OK);

    // r1 referenced `description`; after it is dropped, rolling back to r1 is refused.
    sqlx::raw_sql("alter table purchase_requests drop column description")
        .execute(&pool)
        .await
        .unwrap();
    let (s, b) = call(
        &app,
        Method::POST,
        "/api/v1/applications/purchase-request/rollback",
        "application/json",
        r#"{"revision":1}"#,
        true,
    )
    .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{b}");
    assert!(
        issue_paths(&b)
            .iter()
            .any(|p| p.ends_with("items[description]/source"))
    );
}

#[sqlx::test(migrator = "rustapex_db_postgres::MIGRATOR")]
async fn publish_needs_a_reachable_datasource(pool: PgPool) {
    // No secret configured for RUSTAPEX_DB_PRIMARY: verification is impossible → 503, not 422.
    let app = router(AppState::with_secrets(
        common::seeded(pool).await,
        Arc::new(StaticSecrets::default()),
    ));
    call(
        &app,
        Method::POST,
        "/api/v1/applications",
        "application/yaml",
        PURCHASE_REQUEST,
        true,
    )
    .await;
    let (s, b) = publish(&app, "purchase-request").await;
    assert_eq!(s, StatusCode::SERVICE_UNAVAILABLE, "{b}");
    assert_eq!(b["error"]["code"], "datasource_unavailable");
    let (s, _) = admin_get(&app, "/api/v1/applications/purchase-request").await;
    assert_eq!(s, StatusCode::OK);
}

#[sqlx::test(migrator = "rustapex_db_postgres::MIGRATOR")]
async fn schema_discovery_lists_and_describes_tables(pool: PgPool) {
    sqlx::raw_sql(PURCHASE_TABLE).execute(&pool).await.unwrap();
    sqlx::raw_sql(
        "create schema hr;
         create table hr.departments (code varchar(10) primary key, name text not null);
         create view hr.active_departments as select code, name from hr.departments;",
    )
    .execute(&pool)
    .await
    .unwrap();
    let app = app_for(pool).await;
    call(
        &app,
        Method::POST,
        "/api/v1/applications",
        "application/yaml",
        PURCHASE_REQUEST,
        true,
    )
    .await;
    let base = "/api/v1/applications/purchase-request/datasources/primary/tables";

    let (s, b) = admin_get(&app, base).await;
    assert_eq!(s, StatusCode::OK, "{b}");
    let names: Vec<String> = b["tables"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| {
            format!(
                "{}.{}:{}",
                t["schema"].as_str().unwrap(),
                t["name"].as_str().unwrap(),
                t["kind"].as_str().unwrap()
            )
        })
        .collect();
    for expected in [
        "public.purchase_requests:table",
        "hr.departments:table",
        "hr.active_departments:view",
    ] {
        assert!(
            names.contains(&expected.to_owned()),
            "{expected} not in {names:?}"
        );
    }
    // Platform tables live in the same database here; listing them is expected for this
    // datasource user. Filtering by schema narrows the list.
    let (_, hr) = admin_get(&app, &format!("{base}?schema=hr")).await;
    assert_eq!(hr["tables"].as_array().unwrap().len(), 2);

    let (s, t) = admin_get(&app, &format!("{base}/purchase_requests")).await;
    assert_eq!(s, StatusCode::OK, "{t}");
    let id = &t["table"]["columns"][0];
    assert_eq!(
        (
            id["name"].as_str(),
            id["primary_key"].as_bool(),
            id["nullable"].as_bool()
        ),
        (Some("id"), Some(true), Some(false))
    );
    let level = t["table"]["columns"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["name"] == "description")
        .unwrap();
    assert_eq!(
        (level["data_type"].as_str(), level["nullable"].as_bool()),
        (Some("character varying"), Some(true))
    );

    let (s, _) = admin_get(&app, &format!("{base}/departments?schema=hr")).await;
    assert_eq!(s, StatusCode::OK);
    let (s, _) = admin_get(&app, &format!("{base}/nope")).await;
    assert_eq!(s, StatusCode::NOT_FOUND);
    let (s, _) = admin_get(
        &app,
        "/api/v1/applications/purchase-request/datasources/ghost/tables",
    )
    .await;
    assert_eq!(s, StatusCode::NOT_FOUND);

    // Discovery is part of the platform API: anonymous callers are rejected.
    let (s, _) = call(&app, Method::GET, base, "application/json", "", false).await;
    assert_eq!(s, StatusCode::UNAUTHORIZED);
}

#[sqlx::test(migrator = "rustapex_db_postgres::MIGRATOR")]
async fn table_lov_references_are_verified(pool: PgPool) {
    sqlx::raw_sql("create table departments (code varchar(10) primary key, name text not null)")
        .execute(&pool)
        .await
        .unwrap();
    let app = app_for(pool).await;
    let doc = json!({
        "schema_version": "1.0",
        "application": { "id": "app_lov", "name": "LOV", "slug": "lov", "version": "0.1.0" },
        "datasources": { "primary": { "type": "postgres", "connection_secret": "RUSTAPEX_DB_PRIMARY" } },
        "pages": [ { "id": "home", "page_number": 1, "name": "Home", "path": "/", "regions": [
            { "id": "r", "type": "region", "items": [
                { "name": "dept", "type": "select",
                  "lov": { "datasource": "primary", "table": "departments", "value_column": "code", "label_column": "title" } }
            ] }
        ] } ]
    });
    call(
        &app,
        Method::POST,
        "/api/v1/applications",
        "application/json",
        &doc.to_string(),
        true,
    )
    .await;
    let (s, b) = publish(&app, "lov").await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{b}");
    assert_eq!(
        issue_paths(&b),
        ["/pages/0/regions[r]/items[dept]/lov/label_column"]
    );
}

/// Schema 1.1 query sources validate and save as drafts, but cannot go live until the runtime
/// executes them (E03-011, ADR-0015); invalid SQL is refused already at import.
#[sqlx::test(migrator = "rustapex_db_postgres::MIGRATOR")]
async fn query_sources_save_as_drafts_but_are_not_published(pool: PgPool) {
    let app = app_for(pool.clone()).await;
    sqlx::raw_sql(PURCHASE_TABLE).execute(&pool).await.unwrap();
    let doc = |statement: &str| {
        json!({
            "schema_version": "1.1",
            "application": { "id": "app_q", "name": "Q", "slug": "q", "version": "0.1.0" },
            "datasources": { "primary": { "type": "postgres", "connection_secret": "RUSTAPEX_DB_PRIMARY" } },
            "pages": [ {
                "id": "list", "page_number": 10, "name": "List", "path": "/",
                "regions": [
                    { "id": "filters", "type": "region", "items": [ { "name": "department", "type": "text" } ] },
                    { "id": "requests", "type": "report", "source": {
                        "datasource": "primary",
                        "query": { "type": "sql", "dialect": "postgres", "statement": statement } } }
                ]
            } ]
        })
        .to_string()
    };

    let (s, b) = call(
        &app,
        Method::POST,
        "/api/v1/metadata/validate",
        "application/json",
        &doc("select id from purchase_requests where department = :P10_DEPARTMENT"),
        true,
    )
    .await;
    assert_eq!(s, StatusCode::OK, "{b}");

    let (s, b) = call(
        &app,
        Method::POST,
        "/api/v1/applications",
        "application/json",
        &doc("select id from purchase_requests; drop table purchase_requests"),
        true,
    )
    .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{b}");
    assert!(b.to_string().contains("exactly one statement"), "{b}");

    let (s, b) = call(
        &app,
        Method::POST,
        "/api/v1/applications",
        "application/json",
        &doc("select id from purchase_requests where department = :P10_DEPARTMENT"),
        true,
    )
    .await;
    assert_eq!(s, StatusCode::CREATED, "{b}");

    let (s, b) = publish(&app, "q").await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{b}");
    let issues = b["error"]["issues"].as_array().unwrap();
    assert_eq!(issues.len(), 1, "{b}");
    assert_eq!(issues[0]["path"], "/pages/0/regions[requests]/source/query");
    assert!(
        issues[0]["message"]
            .as_str()
            .unwrap()
            .contains("cannot be published")
    );

    // The table still exists: nothing was executed.
    let n: i64 = sqlx::query_scalar("select count(*) from purchase_requests")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(n, 0);
}
