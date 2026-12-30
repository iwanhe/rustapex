//! Draft preview with data (#132, ADR-0040): the Builder's preview reads the rows and form values
//! of the draft, as the caller would read them in the runtime, for `apps:read` callers only; a
//! submit from the preview is refused and audited; the runtime still never serves the draft.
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

const PREVIEW: &str = "/api/v1/applications/pv/preview";
const DEV: &str = "rpx_dddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddd";
const CLERK: &str = "rpx_cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc";

fn definition() -> Value {
    json!({
        "schema_version": "1.7",
        "application": {
            "id": "app_pv", "name": "Preview", "slug": "pv", "version": "0.1.0",
            "security": { "authentication": true, "roles": ["CLERK", "MANAGER"] }
        },
        "datasources": { "primary": { "type": "postgres", "connection_secret": "RUSTAPEX_DB_PRIMARY" } },
        "row_policies": [ { "id": "own_requests", "datasource": "primary", "table": "requests",
                            "bypass_roles": ["MANAGER"],
                            "conditions": [ { "column": "requested_by", "username": true } ] } ],
        "pages": [
            { "id": "list", "page_number": 10, "name": "Requests", "path": "/",
              "regions": [
                { "id": "requests", "type": "report", "title": "Requests",
                  "source": { "datasource": "primary", "table": "requests", "primary_key": "id",
                              "columns": ["request_number", "amount", "requested_by"],
                              "order_by": [ { "column": "request_number" } ] } },
                { "id": "managers", "type": "report", "title": "Managers only",
                  "authorization": { "roles": ["MANAGER"] },
                  "source": { "datasource": "primary", "table": "requests",
                              "columns": ["request_number"] } }
              ] },
            { "id": "edit", "page_number": 11, "name": "Request", "path": "/edit",
              "regions": [
                { "id": "detail", "type": "form", "title": "Request",
                  "source": { "datasource": "primary", "table": "requests", "primary_key": "id" },
                  "items": [
                    { "name": "request_number", "type": "text", "label": "Number", "source": "request_number", "required": true },
                    { "name": "amount", "type": "number", "label": "Amount", "source": "amount", "default": 10 }
                  ],
                  "buttons": [ { "name": "SAVE", "label": "Save", "action": "save" } ] }
              ] }
        ]
    })
}

struct Reply {
    status: StatusCode,
    json: Value,
}

struct App {
    router: Router,
    pool: PgPool,
}

fn url_for(database: &str) -> String {
    let base = std::env::var("DATABASE_URL").unwrap();
    let (prefix, _) = base.rsplit_once('/').unwrap();
    format!("{prefix}/{database}")
}

impl App {
    /// The application is live as r1; draft r2 adds the report `drafted`.
    async fn new(pool: PgPool) -> Self {
        sqlx::raw_sql(
            "create table requests (
                id bigint primary key, request_number text not null,
                amount numeric(18,2) not null, requested_by text not null);
             insert into requests values
                (1, 'PR-001', 100, 'platform-admin'), (2, 'PR-002', 200, 'dev'),
                (3, 'PR-003', 300, 'platform-admin'), (4, 'PR-004', 400, 'other');",
        )
        .execute(&pool)
        .await
        .unwrap();
        let db: String = sqlx::query_scalar("select current_database()::text")
            .fetch_one(&pool)
            .await
            .unwrap();
        let secrets = StaticSecrets::new([("RUSTAPEX_DB_PRIMARY", url_for(&db))]);
        let app = Self {
            router: router(AppState::with_secrets(
                common::seeded(pool.clone()).await,
                Arc::new(secrets),
            )),
            pool,
        };
        let created = app
            .call(Method::POST, "/api/v1/applications", TOKEN, definition())
            .await;
        assert_eq!(created.status, StatusCode::CREATED, "{}", created.json);
        let published = app
            .call(
                Method::POST,
                "/api/v1/applications/pv/publish",
                TOKEN,
                Value::Null,
            )
            .await;
        assert_eq!(published.status, StatusCode::OK, "{}", published.json);
        let mut draft = definition();
        draft["application"]["version"] = json!("0.1.1");
        draft["pages"][0]["regions"].as_array_mut().unwrap().push(
            json!({ "id": "drafted", "type": "report", "title": "New in the draft",
                "source": { "datasource": "primary", "table": "requests",
                            "columns": ["request_number", "amount"],
                            "order_by": [ { "column": "amount", "direction": "desc" } ] } }),
        );
        let saved = app
            .call(Method::PUT, "/api/v1/applications/pv/draft", TOKEN, draft)
            .await;
        assert!(saved.status.is_success(), "{}", saved.json);
        common::seed_user(
            &app.pool,
            "dev",
            &["DEVELOPER"],
            Some((DEV, &["apps:read", "apps:write"])),
        )
        .await;
        common::seed_user(&app.pool, "clerk", &[], Some((CLERK, &["data:api"]))).await;
        for user in ["dev", "clerk"] {
            let r = app
                .call(
                    Method::PUT,
                    &format!("/api/v1/applications/pv/roles/CLERK/users/{user}"),
                    TOKEN,
                    Value::Null,
                )
                .await;
            assert!(r.status.is_success(), "{}", r.json);
        }
        app
    }

    async fn call(&self, method: Method, uri: &str, token: &str, body: Value) -> Reply {
        let body = if body.is_null() {
            Body::empty()
        } else {
            Body::from(body.to_string())
        };
        let req = Request::builder()
            .method(method)
            .uri(uri)
            .header(header::AUTHORIZATION, format!("Bearer {token}"))
            .header(header::CONTENT_TYPE, "application/json")
            .body(body)
            .unwrap();
        let res = self.router.clone().oneshot(req).await.unwrap();
        let status = res.status();
        let bytes = res.into_body().collect().await.unwrap().to_bytes();
        let json = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
        Reply { status, json }
    }

    async fn get(&self, uri: &str, token: &str) -> Reply {
        self.call(Method::GET, uri, token, Value::Null).await
    }

    /// A session cookie of a new runtime user with the CLERK role, signed in with a password.
    async fn runtime_session(&self) -> String {
        UserStore::new(self.pool.clone())
            .create(
                &NewUser {
                    username: "runner".into(),
                    email: None,
                    display_name: None,
                    password: Password::new("kata-sandi-yang-panjang"),
                },
                "test",
            )
            .await
            .unwrap();
        let r = self
            .call(
                Method::PUT,
                "/api/v1/applications/pv/roles/CLERK/users/runner",
                TOKEN,
                Value::Null,
            )
            .await;
        assert!(r.status.is_success(), "{}", r.json);
        let req = Request::post("/api/v1/auth/login")
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(
                json!({ "username": "runner", "password": "kata-sandi-yang-panjang" }).to_string(),
            ))
            .unwrap();
        let res = self.router.clone().oneshot(req).await.unwrap();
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

    async fn runtime(&self, uri: &str, cookie: &str) -> Reply {
        let req = Request::get(uri)
            .header(header::COOKIE, cookie)
            .body(Body::empty())
            .unwrap();
        let res = self.router.clone().oneshot(req).await.unwrap();
        let status = res.status();
        let bytes = res.into_body().collect().await.unwrap().to_bytes();
        Reply {
            status,
            json: serde_json::from_slice(&bytes).unwrap_or(Value::Null),
        }
    }

    async fn denials(&self) -> i64 {
        sqlx::query_scalar("select count(*) from audit_logs where action = 'access_denied'")
            .fetch_one(&self.pool)
            .await
            .unwrap()
    }
}

fn numbers(reply: &Reply) -> Vec<String> {
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.json);
    reply.json["rows"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| row[0].as_str().unwrap().to_owned())
        .collect()
}

#[sqlx::test(migrator = "rustapex_db_postgres::MIGRATOR")]
async fn the_preview_reads_draft_rows_as_the_caller_would(pool: PgPool) {
    let app = App::new(pool).await;

    // A report only the draft has shows rows before publish.
    let drafted = app
        .get(&format!("{PREVIEW}/regions/drafted/rows"), TOKEN)
        .await;
    assert_eq!(numbers(&drafted), ["PR-003", "PR-001"]);
    assert_eq!(drafted.json["revision"], 2);
    // Under the caller's own row policy, as in the runtime.
    let admin = app
        .get(&format!("{PREVIEW}/regions/requests/rows"), TOKEN)
        .await;
    assert_eq!(numbers(&admin), ["PR-001", "PR-003"]);
    assert_eq!(
        admin.json["columns"],
        json!(["request_number", "amount", "requested_by"])
    );
    let dev = app
        .get(&format!("{PREVIEW}/regions/requests/rows?total=true"), DEV)
        .await;
    assert_eq!(numbers(&dev), ["PR-002"]);
    assert_eq!(dev.json["total"], 1);
    // The runtime's own query parameters, sort included.
    let sorted = app
        .get(
            &format!("{PREVIEW}/regions/requests/rows?sort=-amount"),
            TOKEN,
        )
        .await;
    assert_eq!(numbers(&sorted), ["PR-003", "PR-001"]);
    // Region authorization holds as in the runtime (negative).
    let managers = app
        .get(&format!("{PREVIEW}/regions/managers/rows"), DEV)
        .await;
    assert_eq!(managers.status, StatusCode::FORBIDDEN, "{}", managers.json);
    let unknown = app.get(&format!("{PREVIEW}/regions/ghost/rows"), DEV).await;
    assert_eq!(unknown.status, StatusCode::NOT_FOUND);

    // A form page shows a record's values, and a new record's defaults.
    let state = app
        .get(&format!("{PREVIEW}/pages/edit/state?key=2"), DEV)
        .await;
    assert_eq!(state.status, StatusCode::OK, "{}", state.json);
    assert_eq!(state.json["key"], "2");
    assert_eq!(state.json["items"]["P11_REQUEST_NUMBER"], "PR-002");
    let fresh = app.get(&format!("{PREVIEW}/pages/edit/state"), DEV).await;
    assert_eq!(fresh.json["items"]["P11_AMOUNT"], 10);
    // Another user's record stays out of reach (row policy, negative).
    let other = app
        .get(&format!("{PREVIEW}/pages/edit/state?key=4"), DEV)
        .await;
    assert!(other.status.is_client_error(), "{}", other.json);
    // Nothing was kept for the session.
    let kept: i64 = sqlx::query_scalar("select count(*) from page_session_state")
        .fetch_one(&app.pool)
        .await
        .unwrap();
    assert_eq!(kept, 0);

    // The runtime still never serves the draft.
    let cookie = app.runtime_session().await;
    let runtime = app
        .runtime("/api/v1/runtime/apps/pv/regions/drafted/rows", &cookie)
        .await;
    assert_eq!(runtime.status, StatusCode::NOT_FOUND, "{}", runtime.json);
    let live = app
        .runtime("/api/v1/runtime/apps/pv/regions/requests/rows", &cookie)
        .await;
    assert_eq!(live.status, StatusCode::OK, "{}", live.json);
}

#[sqlx::test(migrator = "rustapex_db_postgres::MIGRATOR")]
async fn the_preview_never_writes_and_needs_apps_read(pool: PgPool) {
    let app = App::new(pool).await;
    let before = app.denials().await;

    // A submit from the preview is refused and audited, whoever sends it.
    let submit = app
        .call(
            Method::POST,
            &format!("{PREVIEW}/pages/edit/submit"),
            DEV,
            json!({ "button": "SAVE", "items": { "P11_REQUEST_NUMBER": "PR-009", "P11_AMOUNT": "1" } }),
        )
        .await;
    assert_eq!(submit.status, StatusCode::FORBIDDEN, "{}", submit.json);
    assert_eq!(submit.json["error"]["code"], "preview_read_only");
    let rows: i64 = sqlx::query_scalar("select count(*) from requests")
        .fetch_one(&app.pool)
        .await
        .unwrap();
    assert_eq!(rows, 4);
    assert_eq!(app.denials().await, before + 1);

    // A runtime user without `apps:read` sees no draft data (403, audited too).
    let rows = app
        .get(&format!("{PREVIEW}/regions/requests/rows"), CLERK)
        .await;
    assert_eq!(rows.status, StatusCode::FORBIDDEN, "{}", rows.json);
    let state = app.get(&format!("{PREVIEW}/pages/edit/state"), CLERK).await;
    assert_eq!(state.status, StatusCode::FORBIDDEN, "{}", state.json);
    assert_eq!(app.denials().await, before + 3);
    // No credentials at all: 401.
    let anonymous = Request::get(format!("{PREVIEW}/regions/requests/rows"))
        .body(Body::empty())
        .unwrap();
    let res = app.router.clone().oneshot(anonymous).await.unwrap();
    assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
}
