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
    created_at       timestamptz not null default now(),
    attachment_id    uuid,
    description      varchar(200)
);
create table purchase_request_lines (
    id bigint generated always as identity primary key,
    request_id bigint not null,
    item varchar(100) not null,
    quantity numeric(12,0) not null,
    unit varchar(10) not null,
    unit_price numeric(15,0) not null default 0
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
            "/pages/1/regions[request_lines]/source/table",
            "/pages/2/regions[department_requests]/source/query",
            "/pages/2/regions[filters]/items[department]/lov/query",
            "/pages/3/regions[amount_by_department]/source/query",
            "/pages/3/regions[approved_amount]/source/query",
            "/pages/3/regions[recent_requests]/source/table",
            "/pages/3/regions[requests_by_status]/source/query",
            "/pages/3/regions[submitted_count]/source/query",
            "/rest_api/endpoints[request_totals/v1]/source/query",
            "/rest_api/resources[departments]/source/table",
            "/rest_api/resources[purchase_requests]/source/table",
            "/row_policies[own_department_requests]/table",
            "/row_policies[own_departments]/table",
            "/workflows[purchase_approval]/subject/table",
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
            "/pages/2/regions[department_requests]/source/query",
            // The dashboard's queries and cards (schema 1.6) are checked the same way.
            "/pages/3/regions[approved_amount]/source/query",
            "/pages/3/regions[recent_requests]/source/columns/1",
            "/pages/3/regions[recent_requests]/source/columns/2",
            "/pages/3/regions[requests_by_status]/source/query",
            "/pages/3/regions[submitted_count]/source/query",
            "/rest_api/endpoints[request_totals/v1]/source/query",
            "/rest_api/resources[purchase_requests]/source/columns/4",
            "/rest_api/resources[purchase_requests]/source/columns/6",
            "/workflows[purchase_approval]/subject/status_column",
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

    let v2 = PURCHASE_REQUEST.replace("version: 1.11.0", "version: 1.11.1");
    assert_ne!(
        v2, PURCHASE_REQUEST,
        "the example version changed; update this test"
    );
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

/// Schema 1.1 query sources are described by the datasource on publish (#123, ADR-0022): a
/// statement it refuses, or whose columns a report cannot use, is a catalogue issue; invalid SQL
/// is refused already at import. Nothing is executed.
#[sqlx::test(migrator = "rustapex_db_postgres::MIGRATOR")]
async fn query_sources_are_described_on_publish(pool: PgPool) {
    let app = app_for(pool.clone()).await;
    sqlx::raw_sql(PURCHASE_TABLE).execute(&pool).await.unwrap();
    let doc = |slug: &str, statement: &str| {
        json!({
            "schema_version": "1.1",
            "application": { "id": format!("app_{slug}"), "name": "Q", "slug": slug, "version": "0.1.0" },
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
    let create = |body: String| {
        let app = app.clone();
        async move {
            call(
                &app,
                Method::POST,
                "/api/v1/applications",
                "application/json",
                &body,
                true,
            )
            .await
        }
    };

    let (s, b) = call(
        &app,
        Method::POST,
        "/api/v1/metadata/validate",
        "application/json",
        &doc(
            "q",
            "select id from purchase_requests where department = :P10_DEPARTMENT",
        ),
        true,
    )
    .await;
    assert_eq!(s, StatusCode::OK, "{b}");

    let (s, b) = create(doc(
        "q",
        "select id from purchase_requests; drop table purchase_requests",
    ))
    .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{b}");
    assert!(b.to_string().contains("exactly one statement"), "{b}");

    // Refused statements and unusable columns are issues at the query's path.
    for (slug, statement, expect) in [
        (
            "missing",
            "select id, nope from purchase_requests where department = :P10_DEPARTMENT",
            "nope",
        ),
        (
            "untyped",
            "select id from purchase_requests where (:P10_DEPARTMENT is null or department = :P10_DEPARTMENT)",
            "::text is null",
        ),
        (
            "unnamed",
            "select id, amount * 2 from purchase_requests",
            "?column?",
        ),
        (
            "twice",
            "select id, id from purchase_requests",
            "two columns named",
        ),
    ] {
        let (s, b) = create(doc(slug, statement)).await;
        assert_eq!(s, StatusCode::CREATED, "{slug}: {b}");
        let (s, b) = publish(&app, slug).await;
        assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{slug}: {b}");
        assert_eq!(
            issue_paths(&b),
            ["/pages/0/regions[requests]/source/query"],
            "{slug}"
        );
        assert!(b.to_string().contains(expect), "{slug}: {b}");
    }

    // A query the datasource accepts goes live.
    let (s, b) = create(doc(
        "q",
        "select id, request_number, amount from purchase_requests \
         where (:P10_DEPARTMENT::text is null or department = :P10_DEPARTMENT) \
         and status <> :APP_USER",
    ))
    .await;
    assert_eq!(s, StatusCode::CREATED, "{b}");
    let (s, b) = publish(&app, "q").await;
    assert_eq!(s, StatusCode::OK, "{b}");

    // The table still exists: nothing was executed.
    let n: i64 = sqlx::query_scalar("select count(*) from purchase_requests")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(n, 0);
}

/// Workflow subjects are checked like regions (E09-002): table, key, status column, column
/// assignees and the columns route conditions read.
#[sqlx::test(migrator = "rustapex_db_postgres::MIGRATOR")]
async fn workflow_subjects_are_verified(pool: PgPool) {
    sqlx::raw_sql(PURCHASE_TABLE).execute(&pool).await.unwrap();
    let app = app_for(pool.clone()).await;
    let bad = PURCHASE_REQUEST
        .replace(
            "      primary_key: id
      status_column: status",
            "      primary_key: request_id
      status_column: state",
        )
        .replace(
            "              column: amount
",
            "              column: total
",
        )
        .replace(
            "          role: FINANCE
",
            "          column: finance_approver
",
        );
    assert_ne!(bad, PURCHASE_REQUEST);
    let (s, b) = call(
        &app,
        Method::POST,
        "/api/v1/applications",
        "application/yaml",
        &bad,
        true,
    )
    .await;
    assert_eq!(s, StatusCode::CREATED, "{b}");
    let (s, b) = publish(&app, "purchase-request").await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{b}");
    let wf = "/workflows[purchase_approval]";
    assert_eq!(
        issue_paths(&b),
        [
            format!("{wf}/steps[department_approval]/on_approve/0/when/column"),
            format!("{wf}/steps[finance_review]/assignee/column"),
            format!("{wf}/subject/primary_key"),
            format!("{wf}/subject/status_column"),
        ]
    );
    assert!(
        b.to_string().contains("column `total` does not exist"),
        "{b}"
    );

    // The example itself publishes.
    let (s, b) = call(
        &app,
        Method::PUT,
        "/api/v1/applications/purchase-request/draft",
        "application/yaml",
        PURCHASE_REQUEST,
        true,
    )
    .await;
    assert!(s.is_success(), "{b}");
    let (s, b) = publish(&app, "purchase-request").await;
    assert_eq!(s, StatusCode::OK, "{b}");
}
