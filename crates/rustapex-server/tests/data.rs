//! Report rows endpoint (E05-007) and data-change audit into the platform DB (E05-006, ADR-0010).
#![allow(clippy::unwrap_used)]

use std::sync::Arc;

use axum::Router;
use axum::body::Body;
use axum::http::{Method, Request, StatusCode, header};
use http_body_util::BodyExt;
use rustapex_data::FormAccess;
use rustapex_db::{DatabaseAdapter, TableRef};
use rustapex_db_postgres::PostgresAdapter;
use rustapex_server::{AdminToken, AppState, PlatformAuditSink, StaticSecrets, router};
use serde_json::{Value, json};
use sqlx::PgPool;
use tower::ServiceExt;
use uuid::Uuid;

/// (action, object_id, old_data, new_data, ip, correlation_id)
type AuditRow = (String, String, Option<Value>, Option<Value>, String, String);

const TOKEN: &str = "test-admin-token-0123456789abcdef0123456789";

fn url_for(database: &str) -> String {
    let base = std::env::var("DATABASE_URL").unwrap();
    let (prefix, _) = base.rsplit_once('/').unwrap();
    format!("{prefix}/{database}")
}

async fn setup(pool: &PgPool) -> Router {
    sqlx::raw_sql(
        "create table requests (
            id bigint primary key, request_number text not null, department text not null,
            amount numeric(18,2) not null, secret_note text);
         insert into requests
         select g, 'PR-' || lpad(g::text, 3, '0'), (array['FIN','IT','OPS'])[1 + g % 3], g * 100, 'hidden'
           from generate_series(1, 60) g;",
    )
    .execute(pool)
    .await
    .unwrap();
    let db: String = sqlx::query_scalar("select current_database()::text")
        .fetch_one(pool)
        .await
        .unwrap();
    let secrets = StaticSecrets::new([("RUSTAPEX_DB_PRIMARY", url_for(&db))]);
    let app = router(AppState::with_secrets(
        pool.clone(),
        Some(AdminToken::new(TOKEN).unwrap()),
        Arc::new(secrets),
    ));

    let doc = json!({
        "schema_version": "1.0",
        "application": { "id": "app_reports", "name": "Reports", "slug": "reports", "version": "0.1.0",
                         "security": { "authentication": false, "roles": ["ADMIN"] } },
        "datasources": { "primary": { "type": "postgres", "connection_secret": "RUSTAPEX_DB_PRIMARY" } },
        "pages": [
            { "id": "list", "page_number": 1, "name": "Requests", "path": "/", "regions": [
                { "id": "requests", "type": "report",
                  "source": { "datasource": "primary", "table": "requests", "primary_key": "id",
                              "columns": ["request_number", "department", "amount"],
                              "order_by": [{ "column": "request_number" }], "page_size": 25 } },
                { "id": "guarded", "type": "report", "authorization": { "roles": ["ADMIN"] },
                  "source": { "datasource": "primary", "table": "requests", "columns": ["secret_note"] } },
                { "id": "intro", "type": "region", "text": "hi" }
            ] }
        ]
    });
    assert_eq!(
        send(&app, Method::POST, "/api/v1/applications", Some(doc))
            .await
            .0,
        StatusCode::CREATED
    );
    let (s, b) = send(
        &app,
        Method::POST,
        "/api/v1/applications/reports/publish",
        None,
    )
    .await;
    assert_eq!(s, StatusCode::OK, "{b}");
    app
}

async fn send(app: &Router, method: Method, uri: &str, body: Option<Value>) -> (StatusCode, Value) {
    let req = Request::builder()
        .method(method)
        .uri(uri)
        .header(header::AUTHORIZATION, format!("Bearer {TOKEN}"))
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(body.map(|b| b.to_string()).unwrap_or_default()))
        .unwrap();
    let res = app.clone().oneshot(req).await.unwrap();
    let status = res.status();
    let bytes = res.into_body().collect().await.unwrap().to_bytes();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

async fn rows(app: &Router, query: &str) -> (StatusCode, Value) {
    let res = app
        .clone()
        .oneshot(
            Request::get(format!(
                "/api/v1/runtime/apps/reports/regions/requests/rows{query}"
            ))
            .body(Body::empty())
            .unwrap(),
        )
        .await
        .unwrap();
    let status = res.status();
    let bytes = res.into_body().collect().await.unwrap().to_bytes();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

#[sqlx::test(migrator = "rustapex_db_postgres::MIGRATOR")]
async fn report_rows_are_paged_sorted_and_filtered(pool: PgPool) {
    let app = setup(&pool).await;

    let (s, p1) = rows(&app, "?total=true").await;
    assert_eq!(s, StatusCode::OK, "{p1}");
    assert_eq!(
        p1["columns"],
        json!(["request_number", "department", "amount"])
    );
    assert_eq!(
        (
            p1["page_size"].as_u64(),
            p1["has_more"].as_bool(),
            p1["total"].as_i64()
        ),
        (Some(25), Some(true), Some(60))
    );
    assert_eq!(
        p1["rows"][0],
        json!(["PR-001", "IT", "100.00"]),
        "plain JSON, exact decimals"
    );

    let (_, p3) = rows(&app, "?page=3").await;
    assert_eq!(
        (
            p3["rows"].as_array().unwrap().len(),
            p3["has_more"].as_bool()
        ),
        (10, Some(false))
    );

    let (_, desc) = rows(&app, "?sort=-amount&page_size=2").await;
    assert_eq!(desc["rows"][0][2], json!("6000.00"));

    let (_, it) = rows(
        &app,
        "?filter=department:eq:IT&filter=amount:gte:3000&total=true",
    )
    .await;
    assert_eq!(it["total"], json!(10));
    assert!(it["rows"].as_array().unwrap().iter().all(|r| r[1] == "IT"));

    let (_, like) = rows(&app, "?filter=request_number:contains:PR-05&total=true").await;
    assert_eq!(like["total"], json!(10));

    // A value with colons is kept whole (split at the first two colons only).
    let (s, _) = rows(&app, "?filter=request_number:eq:a:b:c").await;
    assert_eq!(s, StatusCode::OK);
}

#[sqlx::test(migrator = "rustapex_db_postgres::MIGRATOR")]
async fn report_rows_reject_anything_outside_the_allowlist(pool: PgPool) {
    let app = setup(&pool).await;
    for q in [
        "?sort=secret_note",
        "?filter=secret_note:eq:hidden",
        "?filter=department:like:IT",
        "?filter=department",
        "?filter=amount:gte:1%20or%201%3D1",
        "?page=-1",
        "?columns=secret_note",
    ] {
        let (s, b) = rows(&app, q).await;
        assert_eq!(s, StatusCode::BAD_REQUEST, "{q}: {b}");
        assert!(!b.to_string().contains("hidden"), "{q} leaked data");
    }
    // Role-guarded region and non-report region.
    let guarded = app
        .clone()
        .oneshot(
            Request::get("/api/v1/runtime/apps/reports/regions/guarded/rows")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(guarded.status(), StatusCode::UNAUTHORIZED);
    let intro = app
        .clone()
        .oneshot(
            Request::get("/api/v1/runtime/apps/reports/regions/intro/rows")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(intro.status(), StatusCode::NOT_FOUND);
}

#[sqlx::test(migrator = "rustapex_db_postgres::MIGRATOR")]
async fn data_changes_are_audited_in_the_platform_audit_log(pool: PgPool) {
    sqlx::raw_sql("create table notes (id bigint generated always as identity primary key, body text not null)")
        .execute(&pool)
        .await
        .unwrap();
    let workspace: Uuid = sqlx::query_scalar("select id from workspaces where slug = 'default'")
        .fetch_one(&pool)
        .await
        .unwrap();
    let app_id = Uuid::now_v7();
    sqlx::query("insert into applications (id, workspace_id, app_key, name, slug) values ($1, $2, 'app_notes', 'Notes', 'notes')")
        .bind(app_id)
        .bind(workspace)
        .execute(&pool)
        .await
        .unwrap();

    let region: rustapex_metadata::model::Region = serde_json::from_value(json!({
        "id": "note", "type": "form", "source": { "datasource": "primary", "table": "notes" },
        "items": [ { "name": "body", "type": "textarea", "source": "body" } ]
    }))
    .unwrap();
    let db = PostgresAdapter::new(pool.clone());
    let meta = db
        .describe_table(TableRef {
            schema: None,
            name: "notes",
        })
        .await
        .unwrap();
    let form = FormAccess::new(db.dialect(), &region, &meta).unwrap();
    let sink = PlatformAuditSink::new(pool.clone(), workspace, app_id, "platform-admin")
        .with_request(Some("req-123".into()), Some("10.1.2.3".into()));

    let values = form
        .coerce_input(json!({ "body": "hello" }).as_object().unwrap())
        .unwrap();
    let created = form.create(&db, &sink, &values).await.unwrap();
    let change = form
        .coerce_input(json!({ "body": "edited" }).as_object().unwrap())
        .unwrap();
    form.update(&db, &sink, &created["id"], &change)
        .await
        .unwrap();
    form.delete(&db, &sink, &created["id"]).await.unwrap();

    let audit: Vec<AuditRow> = sqlx::query_as(
        "select action, object_id, old_data, new_data, host(ip_address), correlation_id
           from audit_logs where object_type = 'record' order by created_at, id",
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    let actions: Vec<_> = audit.iter().map(|a| a.0.as_str()).collect();
    assert_eq!(actions, ["create", "update", "delete"]);
    assert!(
        audit
            .iter()
            .all(|a| a.1 == "public.notes:1" && a.4 == "10.1.2.3" && a.5 == "req-123")
    );
    assert_eq!(audit[1].2.as_ref().unwrap()["body"], "hello");
    assert_eq!(audit[1].3.as_ref().unwrap()["body"], "edited");
}
