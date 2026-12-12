//! Page item binding (E04-007), validation (E04-012) and the page submit pipeline (E04-011)
//! over HTTP, against a real PostgreSQL table.
#![allow(clippy::unwrap_used)]

use std::sync::Arc;

use axum::Router;
use axum::body::Body;
use axum::http::{Method, Request, StatusCode, header};
use http_body_util::BodyExt;
use rustapex_auth::{NewUser, Password, SESSION_COOKIE, SessionToken, UserStore};
use rustapex_server::{AppState, StaticSecrets, router};
use serde_json::{Value, json};
use sqlx::PgPool;
use tower::ServiceExt;
use uuid::Uuid;

mod common;
use common::TOKEN;

const PASSWORD: &str = "kata-sandi-yang-panjang";
const EDIT: &str = "/requests/edit";

struct Reply {
    status: StatusCode,
    json: Value,
}

impl Reply {
    fn code(&self) -> &str {
        self.json["error"]["code"].as_str().unwrap_or_default()
    }
}

struct Session {
    token: SessionToken,
    csrf: String,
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

fn definition() -> Value {
    json!({
        "schema_version": "1.0",
        "application": {
            "id": "app_purchases", "name": "Purchases", "slug": "purchases", "version": "0.1.0",
            "settings": { "locale": "id-ID" },
            "security": { "authentication": true, "roles": ["APP_USER", "APPROVER"] }
        },
        "datasources": { "primary": { "type": "postgres", "connection_secret": "RUSTAPEX_DB_PRIMARY" } },
        "pages": [
            { "id": "request_list", "page_number": 1, "name": "Requests", "path": "/", "regions": [
                { "id": "intro", "type": "region", "text": "Requests" }
            ] },
            { "id": "request_edit", "page_number": 10, "name": "Request", "path": EDIT,
              "authorization": { "roles": ["APP_USER"] },
              "regions": [
                { "id": "header", "type": "form",
                  "source": { "datasource": "primary", "table": "purchase_requests", "primary_key": "id" },
                  "items": [
                    { "name": "request_number", "type": "display_only", "source": "request_number", "read_only": true },
                    { "name": "request_date", "type": "date", "label": "Tanggal", "source": "request_date",
                      "required": true, "default": "2026-12-01" },
                    { "name": "department", "type": "select", "label": "Departemen", "source": "department",
                      "required": true,
                      "lov": { "static": [ { "value": "FIN", "label": "Finance" }, { "value": "IT", "label": "IT" } ] } },
                    { "name": "amount", "type": "number", "label": "Jumlah", "source": "amount",
                      "required": true, "format_mask": "999G999G999G990D00" },
                    { "name": "note", "type": "textarea", "label": "Catatan", "source": "note" },
                    { "name": "approval_level", "type": "hidden", "source": "approval_level", "default": "STANDARD" },
                    { "name": "internal_flag", "type": "text", "source": "internal_flag",
                      "authorization": { "roles": ["APPROVER"] } }
                  ],
                  "buttons": [
                    { "name": "SAVE", "action": "save" },
                    { "name": "SUBMIT", "action": "submit", "target_page": "request_list" },
                    { "name": "DELETE", "action": "delete", "authorization": { "roles": ["APPROVER"] } },
                    { "name": "CANCEL", "action": "cancel", "target_page": "request_list" },
                    { "name": "BACK", "action": "navigate", "target_page": "request_list" }
                  ] }
              ],
              "validations": [
                { "id": "amount_positive", "type": "greater_than", "item": "amount", "value": 0,
                  "message": "Amount must be greater than zero." },
                { "id": "note_length", "type": "max_length", "item": "note", "value": 20 }
              ] }
        ]
    })
}

impl App {
    async fn new(pool: PgPool) -> Self {
        Self::with(pool, definition()).await
    }

    async fn with(pool: PgPool, doc: Value) -> Self {
        sqlx::raw_sql(
            "create table purchase_requests (
                id              bigint generated always as identity primary key,
                request_number  text not null default 'PR-NEW',
                request_date    date not null,
                department      text not null,
                amount          numeric(18,2) not null,
                note            text,
                approval_level  text,
                internal_flag   text default 'n/a');",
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
        let created = app.admin(Method::POST, "/api/v1/applications", doc).await;
        assert_eq!(created.status, StatusCode::CREATED, "{}", created.json);
        let published = app
            .admin(
                Method::POST,
                "/api/v1/applications/purchases/publish",
                Value::Null,
            )
            .await;
        assert_eq!(published.status, StatusCode::OK, "{}", published.json);
        app
    }

    async fn send(&self, req: Request<Body>) -> (Reply, axum::http::HeaderMap) {
        let res = self.router.clone().oneshot(req).await.unwrap();
        let status = res.status();
        let headers = res.headers().clone();
        let bytes = res.into_body().collect().await.unwrap().to_bytes();
        let json = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
        (Reply { status, json }, headers)
    }

    async fn admin(&self, method: Method, uri: &str, body: Value) -> Reply {
        let body = if body.is_null() {
            Body::empty()
        } else {
            Body::from(body.to_string())
        };
        let req = Request::builder()
            .method(method)
            .uri(uri)
            .header(header::AUTHORIZATION, format!("Bearer {TOKEN}"))
            .header(header::CONTENT_TYPE, "application/json")
            .body(body)
            .unwrap();
        self.send(req).await.0
    }

    /// A signed-in user holding `roles` in the application.
    async fn user(&self, username: &str, roles: &[&str]) -> Uuid {
        let user = UserStore::new(self.pool.clone())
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
        for role in roles {
            let r = self
                .admin(
                    Method::PUT,
                    &format!("/api/v1/applications/purchases/roles/{role}/users/{username}"),
                    Value::Null,
                )
                .await;
            assert!(r.status.is_success(), "{}", r.json);
        }
        user.id
    }

    async fn login(&self, username: &str) -> Session {
        let req = Request::post("/api/v1/auth/login")
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(
                json!({ "username": username, "password": PASSWORD }).to_string(),
            ))
            .unwrap();
        let (res, headers) = self.send(req).await;
        assert_eq!(res.status, StatusCode::OK, "{}", res.json);
        let token = headers
            .get_all(header::SET_COOKIE)
            .iter()
            .filter_map(|v| v.to_str().ok())
            .find_map(|c| c.strip_prefix(&format!("{SESSION_COOKIE}=")))
            .and_then(|rest| rest.split(';').next())
            .and_then(SessionToken::from_client)
            .unwrap();
        Session {
            token,
            csrf: res.json["csrf_token"].as_str().unwrap().to_owned(),
        }
    }

    async fn request(
        &self,
        method: Method,
        uri: &str,
        session: Option<&Session>,
        csrf: bool,
        body: Value,
    ) -> Reply {
        let mut req = Request::builder()
            .method(method)
            .uri(uri)
            .header(header::CONTENT_TYPE, "application/json");
        if let Some(s) = session {
            req = req.header(
                header::COOKIE,
                format!("{SESSION_COOKIE}={}", s.token.expose()),
            );
            if csrf {
                req = req.header("x-csrf-token", &s.csrf);
            }
        }
        let body = if body.is_null() {
            Body::empty()
        } else {
            Body::from(body.to_string())
        };
        self.send(req.body(body).unwrap()).await.0
    }

    async fn state(&self, session: &Session, key: Option<&str>) -> Reply {
        let mut uri = format!("/api/v1/runtime/apps/purchases/page/state?path={EDIT}");
        if let Some(k) = key {
            uri.push_str(&format!("&key={k}"));
        }
        self.request(Method::GET, &uri, Some(session), false, Value::Null)
            .await
    }

    async fn submit(&self, session: &Session, button: &str, items: Value) -> Reply {
        self.request(
            Method::POST,
            "/api/v1/runtime/apps/purchases/page/submit",
            Some(session),
            true,
            json!({ "path": EDIT, "button": button, "items": items }),
        )
        .await
    }

    async fn rows(&self) -> Vec<(i64, String, String, String, Option<String>, Option<String>)> {
        sqlx::query_as(
            "select id, department, amount::text, request_date::text, note, approval_level
               from purchase_requests order by id",
        )
        .fetch_all(&self.pool)
        .await
        .unwrap()
    }

    /// (action, actor, actor_id, object_id, old_data, new_data) of record audit rows.
    async fn record_audit(
        &self,
    ) -> Vec<(
        String,
        String,
        Option<Uuid>,
        String,
        Option<Value>,
        Option<Value>,
    )> {
        sqlx::query_as(
            "select action, actor, actor_id, object_id, old_data, new_data
               from audit_logs where object_type = 'record' order by created_at, id",
        )
        .fetch_all(&self.pool)
        .await
        .unwrap()
    }

    async fn denied(&self) -> Vec<(String, Option<Uuid>, String)> {
        sqlx::query_as(
            "select actor, actor_id, object_id from audit_logs
              where action = 'access_denied' order by created_at, id",
        )
        .fetch_all(&self.pool)
        .await
        .unwrap()
    }
}

#[sqlx::test(migrator = "rustapex_db_postgres::MIGRATOR")]
async fn new_record_gets_defaults_then_create_and_update_are_audited(pool: PgPool) {
    let app = App::new(pool).await;
    let ana = app.user("ana", &["APP_USER"]).await;
    let s = app.login("ana").await;

    let state = app.state(&s, None).await;
    assert_eq!(state.status, StatusCode::OK, "{}", state.json);
    assert_eq!(state.json["key"], Value::Null);
    let items = &state.json["items"];
    assert_eq!(items["P10_REQUEST_DATE"], "2026-12-01");
    assert_eq!(items["P10_APPROVAL_LEVEL"], "STANDARD");
    assert_eq!(items["P10_AMOUNT"], Value::Null);
    assert!(
        items.get("P10_INTERNAL_FLAG").is_none(),
        "unauthorized items are not sent"
    );
    let rules = state.json["validation_rules"].as_array().unwrap();
    assert!(rules.iter().any(|r| r["id"] == "amount_positive"
        && r["item"] == "P10_AMOUNT"
        && r["message"] == "Amount must be greater than zero."));
    assert!(
        rules
            .iter()
            .any(|r| r["id"] == "department_required" && r["message"] == "Departemen wajib diisi.")
    );

    let created = app
        .submit(
            &s,
            "SAVE",
            json!({ "P10_REQUEST_DATE": "2026-12-05", "P10_DEPARTMENT": "IT",
                    "P10_AMOUNT": "1.234.567,50", "P10_NOTE": "urgent" }),
        )
        .await;
    assert_eq!(created.status, StatusCode::OK, "{}", created.json);
    assert_eq!(created.json["operation"], "create");
    assert_eq!(created.json["key"], "1");
    assert_eq!(created.json["items"]["P10_AMOUNT"], "1.234.567,50");
    assert_eq!(created.json["items"]["P10_REQUEST_NUMBER"], "PR-NEW");
    assert_eq!(
        app.rows().await,
        vec![(
            1,
            "IT".into(),
            "1234567.50".into(),
            "2026-12-05".into(),
            Some("urgent".into()),
            Some("STANDARD".into())
        )],
        "hidden items keep their server-side default"
    );

    let updated = app
        .submit(
            &s,
            "SUBMIT",
            json!({ "P10_NOTE": "changed", "P10_AMOUNT": "1.234.567,50" }),
        )
        .await;
    assert_eq!(updated.status, StatusCode::OK, "{}", updated.json);
    assert_eq!(updated.json["operation"], "update");
    assert_eq!(updated.json["key"], "1");
    assert_eq!(updated.json["redirect"], "/");
    assert_eq!(app.rows().await[0].4.as_deref(), Some("changed"));

    let audit = app.record_audit().await;
    assert_eq!(audit.len(), 2, "{audit:?}");
    let (action, actor, actor_id, object, old, new) = &audit[0];
    assert_eq!(
        (action.as_str(), actor.as_str(), *actor_id, object.as_str()),
        ("create", "ana", Some(ana), "public.purchase_requests:1")
    );
    assert!(old.is_none());
    assert_eq!(new.as_ref().unwrap()["amount"], "1234567.50");
    let (action, _, _, _, old, new) = &audit[1];
    assert_eq!(action, "update");
    assert_eq!(old.as_ref().unwrap()["note"], "urgent");
    assert_eq!(new.as_ref().unwrap()["note"], "changed");
}

#[sqlx::test(migrator = "rustapex_db_postgres::MIGRATOR")]
async fn records_load_with_formatted_values_and_sessions_are_isolated(pool: PgPool) {
    let app = App::new(pool).await;
    sqlx::query(
        "insert into purchase_requests (request_number, request_date, department, amount, approval_level)
         values ('PR-001', '2026-11-30', 'FIN', 9876543.21, 'FINANCE')",
    )
    .execute(&app.pool)
    .await
    .unwrap();
    app.user("ana", &["APP_USER"]).await;
    // Two sessions of the same user: each page binding is its own.
    let first = app.login("ana").await;
    let second = app.login("ana").await;

    let loaded = app.state(&first, Some("1")).await;
    assert_eq!(loaded.status, StatusCode::OK, "{}", loaded.json);
    assert_eq!(loaded.json["key"], "1");
    assert_eq!(loaded.json["items"]["P10_REQUEST_NUMBER"], "PR-001");
    assert_eq!(loaded.json["items"]["P10_AMOUNT"], "9.876.543,21");
    assert_eq!(loaded.json["items"]["P10_REQUEST_DATE"], "2026-11-30");
    assert_eq!(loaded.json["items"]["P10_APPROVAL_LEVEL"], "FINANCE");

    let fresh = app.state(&second, None).await;
    assert_eq!(fresh.json["key"], Value::Null);
    assert_eq!(fresh.json["items"]["P10_DEPARTMENT"], Value::Null);

    let new = app
        .submit(
            &second,
            "SAVE",
            json!({ "P10_DEPARTMENT": "IT", "P10_AMOUNT": "10,00" }),
        )
        .await;
    assert_eq!(new.status, StatusCode::OK, "{}", new.json);
    assert_eq!(new.json["operation"], "create");
    assert_eq!(new.json["key"], "2");

    let edit = app
        .submit(&first, "SAVE", json!({ "P10_NOTE": "first" }))
        .await;
    assert_eq!(edit.status, StatusCode::OK, "{}", edit.json);
    assert_eq!(edit.json["operation"], "update");
    assert_eq!(edit.json["key"], "1");

    let rows = app.rows().await;
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].4.as_deref(), Some("first"));
    assert_eq!(
        rows[0].5.as_deref(),
        Some("FINANCE"),
        "loaded hidden value kept"
    );
    assert_eq!(rows[1].4, None, "the other session's record is untouched");
    assert_eq!(rows[1].5.as_deref(), Some("STANDARD"));

    let missing = app.state(&first, Some("99")).await;
    assert_eq!(missing.status, StatusCode::NOT_FOUND);
    let bad_key = app.state(&first, Some("abc")).await;
    assert_eq!(bad_key.status, StatusCode::BAD_REQUEST);
}

#[sqlx::test(migrator = "rustapex_db_postgres::MIGRATOR")]
async fn validation_failure_answers_item_errors_and_writes_nothing(pool: PgPool) {
    let app = App::new(pool).await;
    app.user("ana", &["APP_USER"]).await;
    let s = app.login("ana").await;
    app.state(&s, None).await;

    let failed = app
        .submit(
            &s,
            "SAVE",
            json!({ "P10_REQUEST_DATE": "2026-02-30", "P10_DEPARTMENT": "",
                    "P10_AMOUNT": "0,00", "P10_NOTE": "this note is far too long" }),
        )
        .await;
    assert_eq!(
        failed.status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "{}",
        failed.json
    );
    assert_eq!(failed.code(), "validation_failed");
    assert_eq!(
        failed.json["error"]["items"],
        json!([
            { "item": "P10_REQUEST_DATE", "validation": "invalid_value",
              "message": "Tanggal tidak valid: expected a date (YYYY-MM-DD)." },
            { "item": "P10_DEPARTMENT", "validation": "department_required",
              "message": "Departemen wajib diisi." },
            { "item": "P10_AMOUNT", "validation": "amount_positive",
              "message": "Amount must be greater than zero." },
            { "item": "P10_NOTE", "validation": "note_length",
              "message": "Catatan maksimal 20 karakter." }
        ])
    );

    let masked = app
        .submit(
            &s,
            "SAVE",
            json!({ "P10_DEPARTMENT": "IT", "P10_AMOUNT": "1,234.50" }),
        )
        .await;
    assert_eq!(
        masked.status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "{}",
        masked.json
    );
    assert_eq!(masked.json["error"]["items"][0]["item"], "P10_AMOUNT");
    assert_eq!(
        masked.json["error"]["items"][0]["validation"],
        "invalid_value"
    );

    assert!(app.rows().await.is_empty());
    assert!(app.record_audit().await.is_empty());
}

#[sqlx::test(migrator = "rustapex_db_postgres::MIGRATOR")]
async fn protected_items_cannot_be_changed_by_tampering(pool: PgPool) {
    let app = App::new(pool).await;
    let ana = app.user("ana", &["APP_USER"]).await;
    let s = app.login("ana").await;
    app.state(&s, None).await;
    let valid = json!({ "P10_DEPARTMENT": "IT", "P10_AMOUNT": "5,00" });

    for (item, value) in [
        ("P10_APPROVAL_LEVEL", json!("FINANCE")), // hidden
        ("P10_REQUEST_NUMBER", json!("PR-HACK")), // display only, read only
        ("P10_INTERNAL_FLAG", json!("yes")),      // not authorized for APP_USER
    ] {
        let mut items = valid.clone();
        items[item] = value;
        let r = app.submit(&s, "SAVE", items).await;
        assert_eq!(r.status, StatusCode::FORBIDDEN, "{item}: {}", r.json);
        assert_eq!(r.code(), "forbidden");
    }
    for unknown in ["P10_NOPE", "P99_AMOUNT", "amount"] {
        let mut items = valid.clone();
        items[unknown] = json!("1");
        let r = app.submit(&s, "SAVE", items).await;
        assert_eq!(r.status, StatusCode::BAD_REQUEST, "{unknown}: {}", r.json);
    }
    assert!(app.rows().await.is_empty());
    let denied = app.denied().await;
    assert_eq!(denied.len(), 3, "{denied:?}");
    assert!(denied.iter().all(|(actor, id, path)| actor == "ana"
        && *id == Some(ana)
        && path == "/api/v1/runtime/apps/purchases/page/submit"));

    // The untampered submit still works and uses the server-side hidden value.
    let ok = app.submit(&s, "SAVE", valid).await;
    assert_eq!(ok.status, StatusCode::OK, "{}", ok.json);
    assert_eq!(app.rows().await[0].5.as_deref(), Some("STANDARD"));
}

#[sqlx::test(migrator = "rustapex_db_postgres::MIGRATOR")]
async fn buttons_are_authorized_and_delete_is_audited(pool: PgPool) {
    let app = App::new(pool).await;
    sqlx::query(
        "insert into purchase_requests (request_date, department, amount)
         values ('2026-11-30', 'FIN', 100)",
    )
    .execute(&app.pool)
    .await
    .unwrap();
    app.user("ana", &["APP_USER"]).await;
    let boss = app.user("boss", &["APP_USER", "APPROVER"]).await;
    let ana = app.login("ana").await;
    app.state(&ana, Some("1")).await;

    let refused = app.submit(&ana, "DELETE", json!({})).await;
    assert_eq!(refused.status, StatusCode::FORBIDDEN, "{}", refused.json);
    assert_eq!(app.denied().await.len(), 1);
    assert_eq!(app.rows().await.len(), 1);

    let navigate = app.submit(&ana, "BACK", json!({})).await;
    assert_eq!(navigate.status, StatusCode::BAD_REQUEST);
    let unknown = app.submit(&ana, "LAUNCH", json!({})).await;
    assert_eq!(unknown.status, StatusCode::NOT_FOUND);

    let s = app.login("boss").await;
    let nothing = app.state(&s, None).await;
    assert!(nothing.json["items"].get("P10_INTERNAL_FLAG").is_some());
    let no_record = app.submit(&s, "DELETE", json!({})).await;
    assert_eq!(
        no_record.status,
        StatusCode::BAD_REQUEST,
        "{}",
        no_record.json
    );

    app.state(&s, Some("1")).await;
    let deleted = app.submit(&s, "DELETE", json!({})).await;
    assert_eq!(deleted.status, StatusCode::OK, "{}", deleted.json);
    assert_eq!(deleted.json["operation"], "delete");
    assert_eq!(deleted.json["key"], "1");
    assert!(app.rows().await.is_empty());
    let audit = app.record_audit().await;
    assert_eq!(audit.len(), 1);
    assert_eq!(audit[0].0, "delete");
    assert_eq!(audit[0].2, Some(boss));
    assert_eq!(audit[0].4.as_ref().unwrap()["department"], "FIN");
    assert!(audit[0].5.is_none());
}

#[sqlx::test(migrator = "rustapex_db_postgres::MIGRATOR")]
async fn submit_needs_a_session_and_its_csrf_token(pool: PgPool) {
    let app = App::new(pool).await;
    app.user("ana", &["APP_USER"]).await;
    let s = app.login("ana").await;
    app.state(&s, None).await;
    let body = json!({ "path": EDIT, "button": "SAVE",
                       "items": { "P10_DEPARTMENT": "IT", "P10_AMOUNT": "5,00" } });
    let uri = "/api/v1/runtime/apps/purchases/page/submit";

    let anonymous = app
        .request(Method::POST, uri, None, false, body.clone())
        .await;
    assert_eq!(
        anonymous.status,
        StatusCode::UNAUTHORIZED,
        "{}",
        anonymous.json
    );

    let no_csrf = app
        .request(Method::POST, uri, Some(&s), false, body.clone())
        .await;
    assert_eq!(no_csrf.status, StatusCode::FORBIDDEN);
    assert_eq!(no_csrf.code(), "csrf_failed");

    let bad = app
        .request(
            Method::POST,
            uri,
            Some(&s),
            true,
            json!({ "path": EDIT, "button": "SAVE", "extra": 1 }),
        )
        .await;
    assert_eq!(bad.status, StatusCode::BAD_REQUEST);

    assert!(app.rows().await.is_empty());
    assert!(app.record_audit().await.is_empty());
}

#[sqlx::test(migrator = "rustapex_db_postgres::MIGRATOR")]
async fn cancel_forgets_the_bound_record(pool: PgPool) {
    let app = App::new(pool).await;
    sqlx::query(
        "insert into purchase_requests (request_date, department, amount)
         values ('2026-11-30', 'FIN', 100)",
    )
    .execute(&app.pool)
    .await
    .unwrap();
    app.user("ana", &["APP_USER"]).await;
    let s = app.login("ana").await;
    app.state(&s, Some("1")).await;

    let cancelled = app.submit(&s, "CANCEL", json!({})).await;
    assert_eq!(cancelled.status, StatusCode::OK, "{}", cancelled.json);
    assert_eq!(cancelled.json["operation"], "cancel");
    assert_eq!(cancelled.json["redirect"], "/");

    // Without a bound record, the next save creates a new one instead of changing record 1.
    let saved = app
        .submit(
            &s,
            "SAVE",
            json!({ "P10_DEPARTMENT": "IT", "P10_AMOUNT": "7,00" }),
        )
        .await;
    assert_eq!(saved.json["operation"], "create", "{}", saved.json);
    let rows = app.rows().await;
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].2, "100.00");
}

/// FR-DATA-012: two sessions open the same record; the second save and a delete of the changed
/// row are refused with 409 and audited, and the row keeps the first save.
#[sqlx::test(migrator = "rustapex_db_postgres::MIGRATOR")]
async fn a_record_changed_since_it_was_opened_is_not_overwritten(pool: PgPool) {
    let app = App::new(pool).await;
    sqlx::query(
        "insert into purchase_requests (request_date, department, amount)
         values ('2026-11-30', 'FIN', 100)",
    )
    .execute(&app.pool)
    .await
    .unwrap();
    app.user("ana", &["APP_USER"]).await;
    app.user("boss", &["APP_USER", "APPROVER"]).await;
    let ana = app.login("ana").await;
    let boss = app.login("boss").await;
    app.state(&ana, Some("1")).await;
    app.state(&boss, Some("1")).await;

    let first = app
        .submit(&ana, "SAVE", json!({ "P10_AMOUNT": "250,00" }))
        .await;
    assert_eq!(first.status, StatusCode::OK, "{}", first.json);

    let second = app
        .submit(&boss, "SAVE", json!({ "P10_NOTE": "mine" }))
        .await;
    assert_eq!(second.status, StatusCode::CONFLICT, "{}", second.json);
    assert_eq!(second.code(), "conflict");
    let delete = app.submit(&boss, "DELETE", json!({})).await;
    assert_eq!(delete.status, StatusCode::CONFLICT, "{}", delete.json);

    let rows = app.rows().await;
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].2, "250.00", "the row keeps the first save");
    assert_eq!(rows[0].4, None);

    let audit = app.record_audit().await;
    let actions: Vec<_> = audit.iter().map(|a| a.0.as_str()).collect();
    assert_eq!(actions, ["update", "conflict", "conflict"]);
    assert_eq!(audit[1].1, "boss");
    assert_eq!(audit[1].4.as_ref().unwrap()["amount"], "250.00");
    assert_eq!(audit[1].5.as_ref().unwrap()["note"], "mine");

    // After reloading, the change goes through.
    app.state(&boss, Some("1")).await;
    let again = app
        .submit(&boss, "SAVE", json!({ "P10_NOTE": "mine" }))
        .await;
    assert_eq!(again.status, StatusCode::OK, "{}", again.json);
    assert_eq!(app.rows().await[0].4.as_deref(), Some("mine"));
}

/// #49 / ADR-0021: the server runs the page's dynamic actions on the submitted values. An item
/// the actions hide or disable cannot be sent; a `set_value` lands in the record.
#[sqlx::test(migrator = "rustapex_db_postgres::MIGRATOR")]
async fn dynamic_actions_are_enforced_on_submit(pool: PgPool) {
    let mut doc = definition();
    let page = &mut doc["pages"][1];
    // `note` is hidden until the amount passes the threshold.
    page["regions"][0]["items"][4]["hidden"] = json!(true);
    page["actions"] = json!([
        { "id": "finance_threshold", "event": "change", "target": "amount",
          "condition": { "operator": "greater_than", "value": 1000 },
          "execute": [ { "type": "show", "target": "note" },
                       { "type": "set_value", "target": "approval_level", "value": "FINANCE" } ] },
        { "id": "finance_locks_note", "event": "change", "target": "department",
          "condition": { "operator": "equals", "value": "FIN" },
          "execute": [ { "type": "disable", "target": "note" } ] }
    ]);
    let app = App::with(pool, doc).await;
    app.user("ana", &["APP_USER"]).await;
    let s = app.login("ana").await;
    app.state(&s, None).await;
    let base = json!({ "P10_REQUEST_DATE": "2026-12-01", "P10_DEPARTMENT": "IT" });
    let with = |extra: Value| {
        let mut items = base.clone();
        for (k, v) in extra.as_object().unwrap() {
            items[k] = v.clone();
        }
        items
    };

    // Below the threshold the note is hidden: sending it is tampering.
    let hidden = app
        .submit(
            &s,
            "SAVE",
            with(json!({ "P10_AMOUNT": "500,00", "P10_NOTE": "x" })),
        )
        .await;
    assert_eq!(hidden.status, StatusCode::FORBIDDEN, "{}", hidden.json);
    // A value the actions set cannot be sent either.
    let level = app
        .submit(
            &s,
            "SAVE",
            with(json!({ "P10_AMOUNT": "5000,00", "P10_APPROVAL_LEVEL": "LOW" })),
        )
        .await;
    assert_eq!(level.status, StatusCode::FORBIDDEN, "{}", level.json);
    // A disabled item neither.
    let disabled = app
        .submit(
            &s,
            "SAVE",
            with(json!({ "P10_AMOUNT": "5000,00", "P10_DEPARTMENT": "FIN", "P10_NOTE": "x" })),
        )
        .await;
    assert_eq!(disabled.status, StatusCode::FORBIDDEN, "{}", disabled.json);
    assert!(app.rows().await.is_empty());

    // Below the threshold the record keeps the default level.
    let small = app
        .submit(&s, "SAVE", with(json!({ "P10_AMOUNT": "500,00" })))
        .await;
    assert_eq!(small.status, StatusCode::OK, "{}", small.json);
    assert_eq!(app.rows().await[0].5.as_deref(), Some("STANDARD"));

    // Above it the note may be sent and the level becomes FINANCE.
    let big = app
        .submit(
            &s,
            "SAVE",
            with(json!({ "P10_AMOUNT": "5000,00", "P10_NOTE": "big" })),
        )
        .await;
    assert_eq!(big.status, StatusCode::OK, "{}", big.json);
    let row = &app.rows().await[0];
    assert_eq!(row.2, "5000.00");
    assert_eq!(row.4.as_deref(), Some("big"));
    assert_eq!(row.5.as_deref(), Some("FINANCE"));
    assert_eq!(big.json["items"]["P10_APPROVAL_LEVEL"], "FINANCE");
}
