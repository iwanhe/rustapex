//! AI drafts over the platform API (Phase 5 Session 31, E13-001, ADR-0042), with a scripted
//! provider: what the provider sees (structure, never rows), validation and correction, saving
//! only as a draft, the permission, and the audit trail.
#![allow(clippy::unwrap_used)]

use std::sync::Arc;

use axum::Router;
use axum::body::Body;
use axum::http::{Method, Request, StatusCode, header};
use http_body_util::BodyExt;
use rustapex_ai::FakeProvider;
use rustapex_server::{AppState, StaticSecrets, router};
use serde_json::{Value, json};
use sqlx::PgPool;
use tower::ServiceExt;

mod common;

/// A developer token with the AI scope.
const DEV: &str = "rpx_a1000000000000000000000000000000000000000000000000000000000000aa";
/// A developer token without it.
const NO_AI: &str = "rpx_b2000000000000000000000000000000000000000000000000000000000000bb";
/// An auditor's token that names the scope its role does not grant.
const AUDITOR: &str = "rpx_c3000000000000000000000000000000000000000000000000000000000000cc";
/// A token of the auditor that may only read the audit trail.
const AUDIT_ONLY: &str = "rpx_d4000000000000000000000000000000000000000000000000000000000000dd";
const ROW_VALUE: &str = "SERIAL-ROW-VALUE-7731";

fn url_for(database: &str) -> String {
    let base = std::env::var("DATABASE_URL").unwrap();
    let (prefix, _) = base.rsplit_once('/').unwrap();
    format!("{prefix}/{database}")
}

fn primary() -> Value {
    json!({ "primary": { "type": "postgres", "connection_secret": "RUSTAPEX_DB_PRIMARY" } })
}

fn assets_app() -> Value {
    json!({
        "schema_version": "1.8",
        "application": {
            "id": "app_assets", "name": "Assets", "slug": "assets", "version": "0.1.0",
            "security": { "authentication": true, "roles": ["ASSET_ADMIN"] }
        },
        "datasources": primary(),
        "pages": [{
            "id": "assets", "page_number": 10, "name": "Assets", "path": "/",
            "regions": [{
                "id": "asset_list", "type": "report", "title": "Assets",
                "source": { "datasource": "primary", "table": "assets",
                            "columns": ["asset_no", "name", "location"] }
            }]
        }]
    })
}

fn with_locations_page(mut doc: Value) -> Value {
    doc["pages"].as_array_mut().unwrap().push(json!({
        "id": "locations", "page_number": 20, "name": "Locations", "path": "/locations",
        "regions": [{
            "id": "location_list", "type": "report",
            "source": { "datasource": "primary", "table": "locations", "columns": ["code", "name"] }
        }]
    }));
    doc
}

struct App {
    router: Router,
    pool: PgPool,
}

struct Answer {
    status: StatusCode,
    json: Value,
}

impl App {
    async fn new(pool: PgPool, ai: Option<&FakeProvider>) -> Self {
        sqlx::raw_sql(sqlx::AssertSqlSafe(format!(
            "create table locations (code text primary key, name text not null);
             create table assets (
                asset_no text primary key, name text not null,
                location text references locations (code), cost numeric(14,2));
             insert into locations values ('KDS', 'Kudus');
             insert into assets values ('{ROW_VALUE}', 'Forklift', 'KDS', 125000000);"
        )))
        .execute(&pool)
        .await
        .unwrap();
        let db: String = sqlx::query_scalar("select current_database()::text")
            .fetch_one(&pool)
            .await
            .unwrap();
        let pool = common::seeded(pool).await;
        common::seed_user(
            &pool,
            "dev",
            &["DEVELOPER"],
            Some((DEV, &["apps:read", "apps:write", "ai:generate"])),
        )
        .await;
        common::seed_user(
            &pool,
            "dev-no-ai",
            &["DEVELOPER"],
            Some((NO_AI, &["apps:read", "apps:write"])),
        )
        .await;
        common::seed_user(
            &pool,
            "auditor",
            &["AUDITOR"],
            Some((AUDITOR, &["apps:read", "ai:generate"])),
        )
        .await;
        let secrets = StaticSecrets::new([("RUSTAPEX_DB_PRIMARY", url_for(&db))]);
        let mut builder = AppState::builder(pool.clone()).secrets(Arc::new(secrets));
        if let Some(ai) = ai {
            builder = builder.ai(Arc::new(ai.clone()));
        }
        Self {
            router: router(builder.build()),
            pool,
        }
    }

    async fn call(&self, token: &str, method: Method, uri: &str, body: Value) -> Answer {
        self.call_with(token, method, uri, body, None).await
    }

    async fn call_with(
        &self,
        token: &str,
        method: Method,
        uri: &str,
        body: Value,
        if_match: Option<&str>,
    ) -> Answer {
        let mut req = Request::builder()
            .method(method)
            .uri(uri)
            .header(header::AUTHORIZATION, format!("Bearer {token}"))
            .header(header::CONTENT_TYPE, "application/json");
        if let Some(tag) = if_match {
            req = req.header(header::IF_MATCH, format!("\"{tag}\""));
        }
        let req = req
            .body(if body.is_null() {
                Body::empty()
            } else {
                Body::from(body.to_string())
            })
            .unwrap();
        let res = self.router.clone().oneshot(req).await.unwrap();
        let status = res.status();
        let bytes = res.into_body().collect().await.unwrap().to_bytes();
        Answer {
            status,
            json: serde_json::from_slice(&bytes).unwrap_or(Value::Null),
        }
    }

    async fn audit(&self) -> Vec<Value> {
        sqlx::query_scalar(
            "select new_data from audit_logs where action = 'ai_draft' order by created_at",
        )
        .fetch_all(&self.pool)
        .await
        .unwrap()
    }
}

fn new_app_request(save: bool) -> Value {
    json!({ "prompt": "An asset register: a list of assets with their location",
            "datasources": primary(), "tables": ["assets", "locations"], "save": save })
}

#[sqlx::test(migrator = "rustapex_db_postgres::MIGRATOR")]
async fn ai_is_off_unless_configured(pool: PgPool) {
    let app = App::new(pool, None).await;
    let res = app
        .call(
            DEV,
            Method::POST,
            "/api/v1/ai/applications",
            new_app_request(false),
        )
        .await;
    assert_eq!(res.status, StatusCode::SERVICE_UNAVAILABLE, "{}", res.json);
    assert_eq!(res.json["error"]["code"], "ai_unavailable");
}

#[sqlx::test(migrator = "rustapex_db_postgres::MIGRATOR")]
async fn drafting_needs_its_own_permission(pool: PgPool) {
    let ai = FakeProvider::new();
    let app = App::new(pool, Some(&ai)).await;
    for token in [NO_AI, AUDITOR] {
        let res = app
            .call(
                token,
                Method::POST,
                "/api/v1/ai/applications",
                new_app_request(false),
            )
            .await;
        assert_eq!(res.status, StatusCode::FORBIDDEN, "{}", res.json);
    }
    // The administrator's test token lacks the scope as well: a token names it explicitly.
    let res = app
        .call(
            common::TOKEN,
            Method::POST,
            "/api/v1/ai/applications",
            new_app_request(false),
        )
        .await;
    assert_eq!(res.status, StatusCode::FORBIDDEN);
    assert!(ai.prompts().is_empty(), "nothing reached the provider");
}

#[sqlx::test(migrator = "rustapex_db_postgres::MIGRATOR")]
async fn a_new_application_is_proposed_from_table_structure_without_rows(pool: PgPool) {
    let ai = FakeProvider::new();
    ai.reply(assets_app().to_string());
    let app = App::new(pool, Some(&ai)).await;
    let res = app
        .call(
            DEV,
            Method::POST,
            "/api/v1/ai/applications",
            new_app_request(false),
        )
        .await;
    assert_eq!(res.status, StatusCode::OK, "{}", res.json);
    assert_eq!(res.json["valid"], true);
    assert_eq!(res.json["saved"], false);
    assert_eq!(res.json["slug"], "assets");
    assert_eq!(res.json["document"]["application"]["id"], "app_assets");
    assert_eq!(res.json["ai"]["attempts"].as_array().unwrap().len(), 1);

    let prompt = &ai.prompts()[0];
    assert!(prompt.user.contains("\"asset_no\"") && prompt.user.contains("\"locations\""));
    assert!(prompt.user.contains("RUSTAPEX_DB_PRIMARY"));
    let everything = format!("{}{}", prompt.system, prompt.user);
    assert!(
        !everything.contains(ROW_VALUE),
        "rows never reach the provider"
    );
    assert!(!everything.contains("Forklift"));

    // A proposal is not saved.
    let res = app
        .call(DEV, Method::GET, "/api/v1/applications/assets", Value::Null)
        .await;
    assert_eq!(res.status, StatusCode::NOT_FOUND);
    let audit = app.audit().await;
    assert_eq!(audit.len(), 1);
    assert_eq!(audit[0]["provider"], "fake");
    assert_eq!(audit[0]["valid"], true);
    assert_eq!(audit[0]["saved_revision"], Value::Null);
    assert!(
        audit[0]["prompt"]
            .as_str()
            .unwrap()
            .contains("asset register")
    );
}

#[sqlx::test(migrator = "rustapex_db_postgres::MIGRATOR")]
async fn a_saved_draft_is_never_published(pool: PgPool) {
    let ai = FakeProvider::new();
    ai.reply(assets_app().to_string());
    let app = App::new(pool, Some(&ai)).await;
    let res = app
        .call(
            DEV,
            Method::POST,
            "/api/v1/ai/applications",
            new_app_request(true),
        )
        .await;
    assert_eq!(res.status, StatusCode::CREATED, "{}", res.json);
    assert_eq!(res.json["saved"], true);
    assert_eq!(res.json["version"]["revision"], 1);
    assert_eq!(res.json["version"]["status"], "draft");
    let detail = app
        .call(DEV, Method::GET, "/api/v1/applications/assets", Value::Null)
        .await;
    assert_eq!(
        detail.json["application"]["published_revision"],
        Value::Null
    );
    assert_eq!(app.audit().await[0]["saved_revision"], 1);
}

#[sqlx::test(migrator = "rustapex_db_postgres::MIGRATOR")]
async fn a_change_starts_from_the_editable_version_and_is_saved_to_the_draft(pool: PgPool) {
    let ai = FakeProvider::new();
    let app = App::new(pool, Some(&ai)).await;
    let created = app
        .call(DEV, Method::POST, "/api/v1/applications", assets_app())
        .await;
    assert_eq!(created.status, StatusCode::CREATED, "{}", created.json);
    let checksum = created.json["version"]["checksum"]
        .as_str()
        .unwrap()
        .to_owned();

    // Someone else saved in between: nothing is asked.
    let stale = app
        .call_with(
            DEV,
            Method::POST,
            "/api/v1/applications/assets/ai",
            json!({ "prompt": "Add a page for locations", "tables": ["locations"], "save": true }),
            Some(&"0".repeat(64)),
        )
        .await;
    assert_eq!(stale.status, StatusCode::PRECONDITION_FAILED);
    assert!(ai.prompts().is_empty());

    ai.reply(with_locations_page(assets_app()).to_string());
    let res = app
        .call_with(
            DEV,
            Method::POST,
            "/api/v1/applications/assets/ai",
            json!({ "prompt": "Add a page for locations", "tables": ["locations"], "save": true }),
            Some(&checksum),
        )
        .await;
    assert_eq!(res.status, StatusCode::OK, "{}", res.json);
    assert_eq!(
        res.json["version"]["revision"], 1,
        "the open draft is updated"
    );
    assert_eq!(res.json["document"]["pages"][1]["id"], "locations");
    let prompt = &ai.prompts()[0];
    assert!(prompt.user.contains("<current_application>"));
    assert!(prompt.user.contains("\"app_assets\""));
}

#[sqlx::test(migrator = "rustapex_db_postgres::MIGRATOR")]
async fn catalogue_issues_go_back_to_the_model(pool: PgPool) {
    let ai = FakeProvider::new();
    let mut wrong = assets_app();
    wrong["pages"][0]["regions"][0]["source"]["columns"] = json!(["asset_no", "colour"]);
    ai.reply(wrong.to_string()).reply(assets_app().to_string());
    let app = App::new(pool, Some(&ai)).await;
    let res = app
        .call(
            DEV,
            Method::POST,
            "/api/v1/ai/applications",
            new_app_request(false),
        )
        .await;
    assert_eq!(res.status, StatusCode::OK, "{}", res.json);
    assert_eq!(res.json["ai"]["attempts"][0]["issues"], 1);
    let retry = &ai.prompts()[1].user;
    assert!(retry.contains("colour"), "{retry}");
    assert!(
        retry.contains("/pages/0/regions[asset_list]/source/columns/1"),
        "{retry}"
    );
}

#[sqlx::test(migrator = "rustapex_db_postgres::MIGRATOR")]
async fn a_draft_that_stays_invalid_or_oversteps_is_not_saved(pool: PgPool) {
    let ai = FakeProvider::new();
    // Every attempt points the application at another database.
    let mut elsewhere = assets_app();
    elsewhere["datasources"]["primary"]["connection_secret"] = json!("RUSTAPEX_DB_PAYROLL");
    for _ in 0..3 {
        ai.reply(elsewhere.to_string());
    }
    let app = App::new(pool, Some(&ai)).await;
    let res = app
        .call(
            DEV,
            Method::POST,
            "/api/v1/ai/applications",
            new_app_request(true),
        )
        .await;
    assert_eq!(res.status, StatusCode::UNPROCESSABLE_ENTITY, "{}", res.json);
    assert_eq!(res.json["error"]["code"], "ai_draft_invalid");
    assert_eq!(res.json["saved"], false);
    assert_eq!(res.json["error"]["issues"][0]["path"], "/datasources");
    assert_eq!(ai.prompts().len(), 3);
    let res = app
        .call(DEV, Method::GET, "/api/v1/applications/assets", Value::Null)
        .await;
    assert_eq!(res.status, StatusCode::NOT_FOUND, "nothing was created");
    assert_eq!(app.audit().await[0]["valid"], false);
}

#[sqlx::test(migrator = "rustapex_db_postgres::MIGRATOR")]
async fn requests_are_checked_before_the_provider_is_asked(pool: PgPool) {
    let ai = FakeProvider::new();
    let app = App::new(pool, Some(&ai)).await;
    let cases = [
        json!({ "prompt": "   " }),
        json!({ "prompt": "x".repeat(4001) }),
        json!({ "prompt": "x", "datasources": primary(), "tables": ["Assets; drop table x"] }),
        json!({ "prompt": "x", "datasources": { "primary": {
            "type": "postgres", "connection_secret": "DATABASE_URL" } } }),
        json!({ "prompt": "x", "unknown": true }),
    ];
    for body in cases {
        let res = app
            .call(DEV, Method::POST, "/api/v1/ai/applications", body.clone())
            .await;
        assert!(
            res.status.is_client_error(),
            "{body}: {} {}",
            res.status,
            res.json
        );
    }
    let res = app
        .call(
            DEV,
            Method::POST,
            "/api/v1/ai/applications",
            json!({ "prompt": "x", "datasources": primary(), "tables": ["no_such_table"] }),
        )
        .await;
    assert_eq!(res.status, StatusCode::NOT_FOUND, "{}", res.json);
    assert!(ai.prompts().is_empty());

    ai.fail("HTTP 529: overloaded");
    let res = app
        .call(
            DEV,
            Method::POST,
            "/api/v1/ai/applications",
            json!({ "prompt": "x" }),
        )
        .await;
    assert_eq!(res.status, StatusCode::SERVICE_UNAVAILABLE, "{}", res.json);
    assert!(
        app.audit().await[0]["error"]
            .as_str()
            .unwrap()
            .contains("overloaded")
    );
}

#[sqlx::test(migrator = "rustapex_db_postgres::MIGRATOR")]
async fn the_status_names_the_provider_and_whether_the_caller_may_ask(pool: PgPool) {
    let off = App::new(pool.clone(), None).await;
    let res = off.call(DEV, Method::GET, "/api/v1/ai", Value::Null).await;
    assert_eq!(res.status, StatusCode::OK, "{}", res.json);
    assert_eq!(res.json, json!({ "enabled": false, "allowed": true }));

    let ai = FakeProvider::new();
    let on = App {
        router: router(
            AppState::builder(off.pool.clone())
                .ai(Arc::new(ai.clone()))
                .build(),
        ),
        pool: off.pool.clone(),
    };
    let res = on.call(DEV, Method::GET, "/api/v1/ai", Value::Null).await;
    assert_eq!(res.json["enabled"], true, "{}", res.json);
    assert_eq!(res.json["provider"], "fake");
    assert_eq!(res.json["allowed"], true);
    assert!(
        !res.json.to_string().contains("RUSTAPEX_"),
        "no secret names"
    );
    for token in [NO_AI, AUDITOR] {
        let res = on.call(token, Method::GET, "/api/v1/ai", Value::Null).await;
        assert_eq!(res.status, StatusCode::OK);
        assert_eq!(res.json["allowed"], false, "{token}");
    }
    common::seed_user(
        &on.pool,
        "audit-only",
        &["AUDITOR"],
        Some((AUDIT_ONLY, &["audit:read"])),
    )
    .await;
    let res = on
        .call(AUDIT_ONLY, Method::GET, "/api/v1/ai", Value::Null)
        .await;
    assert_eq!(res.status, StatusCode::FORBIDDEN, "{}", res.json);
    let anonymous = on
        .router
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/v1/ai")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(anonymous.status(), StatusCode::UNAUTHORIZED);
}

#[sqlx::test(migrator = "rustapex_db_postgres::MIGRATOR")]
async fn a_page_scoped_change_touches_only_that_page(pool: PgPool) {
    let ai = FakeProvider::new();
    let app = App::new(pool, Some(&ai)).await;
    let created = app
        .call(
            DEV,
            Method::POST,
            "/api/v1/applications",
            with_locations_page(assets_app()),
        )
        .await;
    assert_eq!(created.status, StatusCode::CREATED, "{}", created.json);

    let unknown = app
        .call(
            DEV,
            Method::POST,
            "/api/v1/applications/assets/ai",
            json!({ "prompt": "Add a chart", "page": "nope" }),
        )
        .await;
    assert_eq!(unknown.status, StatusCode::NOT_FOUND, "{}", unknown.json);
    assert!(
        ai.prompts().is_empty(),
        "nothing is asked for a missing page"
    );

    let mut chart = with_locations_page(assets_app());
    chart["pages"][0]["regions"]
        .as_array_mut()
        .unwrap()
        .push(json!({
            "id": "asset_cost", "type": "report", "title": "Cost",
            "source": { "datasource": "primary", "table": "assets", "columns": ["asset_no", "cost"] }
        }));
    ai.reply(chart.to_string());
    let res = app
        .call(
            DEV,
            Method::POST,
            "/api/v1/applications/assets/ai",
            json!({ "prompt": "Add a report of costs", "page": "assets", "tables": ["assets"] }),
        )
        .await;
    assert_eq!(res.status, StatusCode::OK, "{}", res.json);
    assert_eq!(
        res.json["document"]["pages"][0]["regions"][1]["id"],
        "asset_cost"
    );
    assert!(res.json["version"].is_null(), "a proposal is not saved");
    assert!(
        ai.prompts()[0]
            .user
            .contains("Change only the page with id \"assets\"")
    );

    // A reply that also renames the other page goes back, and is refused when it stays so.
    let mut outside = chart.clone();
    outside["pages"][1]["name"] = json!("Places");
    for _ in 0..3 {
        ai.reply(outside.to_string());
    }
    let res = app
        .call(
            DEV,
            Method::POST,
            "/api/v1/applications/assets/ai",
            json!({ "prompt": "Add a report of costs", "page": "assets", "save": true }),
        )
        .await;
    assert_eq!(res.status, StatusCode::UNPROCESSABLE_ENTITY, "{}", res.json);
    assert_eq!(res.json["error"]["code"], "ai_draft_invalid");
    assert!(
        res.json
            .to_string()
            .contains("only page `assets` may change"),
        "{}",
        res.json
    );
}
