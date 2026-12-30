//! The Purchase Request reference application (E04-014, Phase 1 acceptance) at the API level:
//! `examples/purchase-request/schema.sql` + `app.yaml`, exactly as shipped. The browser walk
//! through the same scenario is the Playwright suite in `tests/e2e`.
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

mod common;
use common::TOKEN;

const SCHEMA: &str = include_str!("../../../examples/purchase-request/schema.sql");
const APP: &str = include_str!("../../../examples/purchase-request/app.yaml");
const PASSWORD: &str = "correct-horse-battery-staple-7";
const API: &str = "/api/v1/runtime/apps/purchase-request";
const FORM: &str = "/requests/edit";

struct Reply {
    status: StatusCode,
    json: Value,
}

struct Session {
    token: SessionToken,
    csrf: String,
}

struct Demo {
    router: Router,
    pool: PgPool,
}

impl Demo {
    async fn new(pool: PgPool) -> Self {
        // The schema script is idempotent: a second run adds no rows.
        for _ in 0..2 {
            sqlx::raw_sql(SCHEMA).execute(&pool).await.unwrap();
        }
        let db: String = sqlx::query_scalar("select current_database()::text")
            .fetch_one(&pool)
            .await
            .unwrap();
        let base = std::env::var("DATABASE_URL").unwrap();
        let url = format!("{}/{db}", base.rsplit_once('/').unwrap().0);
        let secrets = StaticSecrets::new([("RUSTAPEX_DB_PRIMARY", url)]);
        let demo = Self {
            router: router(AppState::with_secrets(
                common::seeded(pool.clone()).await,
                Arc::new(secrets),
            )),
            pool,
        };
        let req = Request::post("/api/v1/applications")
            .header(header::AUTHORIZATION, format!("Bearer {TOKEN}"))
            .header(header::CONTENT_TYPE, "application/yaml")
            .body(Body::from(APP))
            .unwrap();
        let created = demo.send(req).await.0;
        assert_eq!(created.status, StatusCode::CREATED, "{}", created.json);
        let published = demo
            .admin(
                Method::POST,
                "/api/v1/applications/purchase-request/publish",
            )
            .await;
        assert_eq!(published.status, StatusCode::OK, "{}", published.json);
        demo
    }

    async fn send(&self, req: Request<Body>) -> (Reply, axum::http::HeaderMap) {
        let res = self.router.clone().oneshot(req).await.unwrap();
        let status = res.status();
        let headers = res.headers().clone();
        let bytes = res.into_body().collect().await.unwrap().to_bytes();
        let json = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
        (Reply { status, json }, headers)
    }

    async fn admin(&self, method: Method, uri: &str) -> Reply {
        let req = Request::builder()
            .method(method)
            .uri(uri)
            .header(header::AUTHORIZATION, format!("Bearer {TOKEN}"))
            .body(Body::empty())
            .unwrap();
        self.send(req).await.0
    }

    /// Creates `username` with application `roles` (as `setup.sh` does) and signs in.
    async fn user(&self, username: &str, roles: &[&str]) -> Session {
        UserStore::new(self.pool.clone())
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
        common::set_departments(&self.pool, username, &common::DEPARTMENTS).await;
        for role in roles {
            let r = self
                .admin(
                    Method::PUT,
                    &format!("/api/v1/applications/purchase-request/roles/{role}/users/{username}"),
                )
                .await;
            assert!(r.status.is_success(), "{}", r.json);
        }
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

    async fn get(&self, uri: &str, session: Option<&Session>) -> Reply {
        let mut req = Request::get(uri);
        if let Some(s) = session {
            req = req.header(
                header::COOKIE,
                format!("{SESSION_COOKIE}={}", s.token.expose()),
            );
        }
        self.send(req.body(Body::empty()).unwrap()).await.0
    }

    async fn submit(&self, s: &Session, button: &str, items: Value) -> Reply {
        self.submit_on(FORM, s, button, items).await
    }

    async fn submit_on(&self, path: &str, s: &Session, button: &str, items: Value) -> Reply {
        let req = Request::post(format!("{API}/page/submit"))
            .header(header::CONTENT_TYPE, "application/json")
            .header(
                header::COOKIE,
                format!("{SESSION_COOKIE}={}", s.token.expose()),
            )
            .header("x-csrf-token", &s.csrf)
            .body(Body::from(
                json!({ "path": path, "button": button, "items": items }).to_string(),
            ))
            .unwrap();
        self.send(req).await.0
    }

    async fn rows(&self, s: &Session, query: &str) -> Value {
        let r = self
            .get(
                &format!("{API}/regions/request_report/rows?{query}"),
                Some(s),
            )
            .await;
        assert_eq!(r.status, StatusCode::OK, "{}", r.json);
        r.json
    }

    async fn audit(&self, action: &str) -> Vec<(String, String)> {
        sqlx::query_as(
            "select actor, object_type from audit_logs where action = $1 order by created_at",
        )
        .bind(action)
        .fetch_all(&self.pool)
        .await
        .unwrap()
    }
}

fn error_items(reply: &Reply) -> Vec<(String, String)> {
    let mut items: Vec<(String, String)> = reply.json["error"]["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| {
            (
                e["item"].as_str().unwrap().to_owned(),
                e["validation"].as_str().unwrap().to_owned(),
            )
        })
        .collect();
    items.sort();
    items
}

#[sqlx::test(migrator = "rustapex_db_postgres::MIGRATOR")]
async fn purchase_request_phase_1_acceptance(pool: PgPool) {
    let demo = Demo::new(pool).await;

    // AC-05: nobody gets in without signing in.
    let anonymous = demo.get(&format!("{API}/page?path=/requests"), None).await;
    assert_eq!(anonymous.status, StatusCode::UNAUTHORIZED);

    let andi = demo.user("andi", &["APP_USER"]).await;
    let rina = demo.user("rina", &["APPROVER"]).await;
    let fajar = demo.user("fajar", &["FINANCE"]).await;

    // Report: 40 demo rows, 25 per page, newest first, searchable, each row with its key.
    let first = demo.rows(&andi, "total=true").await;
    assert_eq!(first["total"], 40);
    assert_eq!(first["rows"].as_array().unwrap().len(), 25);
    assert_eq!(first["keys"].as_array().unwrap().len(), 25);
    assert_eq!(first["rows"][0][0], "PR-00001");
    assert_eq!(first["rows"][0][3], "Office chairs batch 1");
    let second = demo.rows(&andi, "page=2").await;
    assert_eq!(second["rows"].as_array().unwrap().len(), 15);
    let by_amount = demo.rows(&andi, "sort=-amount&page_size=1").await;
    assert_eq!(by_amount["rows"][0][3], "Laptops batch 40");
    let search = demo.rows(&andi, "q=server%20RACK&total=true").await;
    assert_eq!(search["total"], 5);

    // Form page: the department list comes from the departments table.
    let state = demo
        .get(&format!("{API}/page/state?path={FORM}"), Some(&andi))
        .await;
    assert_eq!(state.status, StatusCode::OK, "{}", state.json);
    let departments: Vec<&str> = state.json["lovs"]["P10_DEPARTMENT"]["entries"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["label"].as_str().unwrap())
        .collect();
    assert_eq!(
        departments,
        [
            "Finance",
            "Human Resources",
            "Information Technology",
            "Marketing",
            "Operations",
            "Procurement"
        ]
    );

    // AC-03: validation errors per item, nothing saved.
    let invalid = demo
        .submit(
            &andi,
            "SAVE",
            json!({ "P10_REQUEST_DATE": null, "P10_DEPARTMENT": "IT",
                    "P10_DESCRIPTION": "", "P10_AMOUNT": "-5" }),
        )
        .await;
    assert_eq!(
        invalid.status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "{}",
        invalid.json
    );
    assert_eq!(
        error_items(&invalid),
        [
            ("P10_AMOUNT".into(), "amount_positive".into()),
            ("P10_DESCRIPTION".into(), "description_required".into()),
            ("P10_REQUEST_DATE".into(), "request_date_required".into()),
        ]
    );
    // A department that is not in the table is refused on the server.
    let outside = demo
        .submit(
            &andi,
            "SAVE",
            json!({ "P10_REQUEST_DATE": "2026-12-01", "P10_DEPARTMENT": "XXX",
                    "P10_DESCRIPTION": "Monitors", "P10_AMOUNT": "1.500.000" }),
        )
        .await;
    assert_eq!(
        error_items(&outside),
        [("P10_DEPARTMENT".into(), "lov".into())]
    );
    let count: i64 = sqlx::query_scalar("select count(*) from purchase_requests")
        .fetch_one(&demo.pool)
        .await
        .unwrap();
    assert_eq!(count, 40);

    // A valid request is saved (with the audit record) and the user returns to the report.
    let created = demo
        .submit(
            &andi,
            "SAVE",
            json!({ "P10_REQUEST_DATE": "2026-12-01", "P10_DEPARTMENT": "IT",
                    "P10_DESCRIPTION": "Monitors", "P10_AMOUNT": "1.500.000" }),
        )
        .await;
    assert_eq!(created.status, StatusCode::OK, "{}", created.json);
    assert_eq!(created.json["operation"], "create");
    assert_eq!(created.json["redirect"], "/requests");
    let key = created.json["key"].as_str().unwrap().to_owned();
    let row: (String, String, String, i64, String) = sqlx::query_as(
        "select request_number, department, description, amount::bigint, status
           from purchase_requests where id = $1::bigint",
    )
    .bind(&key)
    .fetch_one(&demo.pool)
    .await
    .unwrap();
    assert_eq!(
        row,
        (
            "PR-00041".into(),
            "IT".into(),
            "Monitors".into(),
            1_500_000,
            "DRAFT".into()
        )
    );
    assert_eq!(
        demo.audit("create").await.last().unwrap(),
        &("andi".into(), "record".into())
    );
    let found = demo.rows(&andi, "q=PR-00041&total=true").await;
    assert_eq!(found["keys"], json!([key]));

    // AC-04: edit the request, then delete it; the report follows.
    let opened = demo
        .get(
            &format!("{API}/page/state?path={FORM}&key={key}"),
            Some(&andi),
        )
        .await;
    assert_eq!(opened.json["items"]["P10_REQUEST_NUMBER"], "PR-00041");
    assert_eq!(opened.json["items"]["P10_AMOUNT"], "1.500.000");
    let updated = demo
        .submit(
            &andi,
            "SAVE",
            json!({ "P10_REQUEST_DATE": "2026-12-01", "P10_DEPARTMENT": "OPS",
                    "P10_DESCRIPTION": "Monitors (27 inch)", "P10_AMOUNT": "2.000.000" }),
        )
        .await;
    assert_eq!(updated.json["operation"], "update", "{}", updated.json);
    let changed = demo.rows(&andi, "q=PR-00041").await;
    assert_eq!(changed["rows"][0][2], "OPS");
    assert_eq!(changed["rows"][0][3], "Monitors (27 inch)");
    let deleted = demo.submit(&andi, "DELETE", json!({})).await;
    assert_eq!(deleted.json["operation"], "delete", "{}", deleted.json);
    assert_eq!(demo.rows(&andi, "q=PR-00041&total=true").await["total"], 0);
    assert_eq!(
        demo.audit("update").await.last().unwrap(),
        &("andi".into(), "record".into())
    );
    assert_eq!(
        demo.audit("delete").await.last().unwrap(),
        &("andi".into(), "record".into())
    );

    // The requester sees the CREATE button and all three menu entries.
    let list = demo
        .get(&format!("{API}/page?path=/requests"), Some(&andi))
        .await;
    assert_eq!(
        list.json["page"]["regions"][0]["buttons"][0]["name"],
        "CREATE"
    );
    let shell = demo.get(API, Some(&andi)).await;
    assert_eq!(
        shell.json["application"]["navigation"]["items"]
            .as_array()
            .unwrap()
            .len(),
        3
    );

    // Approvers and finance see the report, but neither the form page nor its button/link.
    for viewer in [&rina, &fajar] {
        let list = demo
            .get(&format!("{API}/page?path=/requests"), Some(viewer))
            .await;
        assert_eq!(list.status, StatusCode::OK, "{}", list.json);
        let buttons = &list.json["page"]["regions"][0]["buttons"];
        assert!(buttons.is_null(), "CREATE is only for APP_USER: {buttons}");
        let shell = demo.get(API, Some(viewer)).await;
        let pages: Vec<&str> = shell.json["pages"]
            .as_array()
            .unwrap()
            .iter()
            .map(|p| p["id"].as_str().unwrap())
            .collect();
        assert_eq!(
            pages,
            ["request_list", "dashboard"],
            "no link to the form page"
        );
        let menu = &shell.json["application"]["navigation"]["items"];
        assert_eq!(menu.as_array().unwrap().len(), 2, "{menu}");
        assert_eq!(demo.rows(viewer, "total=true").await["total"], 40);
    }

    // The dashboard (schema 1.6): the same figures through the row policies. Approvers bypass
    // the department policy and count every request; a requester of HR only HR's.
    let counted = |reply: &Value| -> i64 {
        reply["rows"]
            .as_array()
            .unwrap()
            .iter()
            .map(|row| row[1].as_i64().unwrap())
            .sum()
    };
    let chart = format!("{API}/regions/requests_by_status/rows");
    let all = demo.get(&chart, Some(&rina)).await;
    assert_eq!(all.status, StatusCode::OK, "{}", all.json);
    assert_eq!(counted(&all.json), 40, "{}", all.json);
    let dina = demo.user("dina", &["APP_USER"]).await;
    sqlx::query(
        "delete from user_attributes where value <> 'HR'
            and user_id = (select id from platform_users where username = 'dina')",
    )
    .execute(&demo.pool)
    .await
    .unwrap();
    let hr: i64 =
        sqlx::query_scalar("select count(*) from purchase_requests where department = 'HR'")
            .fetch_one(&demo.pool)
            .await
            .unwrap();
    let own = demo.get(&chart, Some(&dina)).await;
    assert_eq!(counted(&own.json), hr, "{}", own.json);
    assert!(hr < 40);
    assert_eq!(
        demo.get(API, Some(&rina)).await.json["application"]["theme"]["id"],
        "harbor"
    );

    // AC-08: 403 on the form page and on a direct API call, each a security audit event.
    let before = demo.audit("access_denied").await.len();
    let page = demo
        .get(&format!("{API}/page?path={FORM}"), Some(&rina))
        .await;
    assert_eq!(page.status, StatusCode::FORBIDDEN);
    let state = demo
        .get(&format!("{API}/page/state?path={FORM}"), Some(&fajar))
        .await;
    assert_eq!(state.status, StatusCode::FORBIDDEN);
    let direct = demo
        .submit(
            &rina,
            "SAVE",
            json!({ "P10_REQUEST_DATE": "2026-12-01", "P10_DEPARTMENT": "IT",
                    "P10_DESCRIPTION": "Sneaky", "P10_AMOUNT": "1" }),
        )
        .await;
    assert_eq!(direct.status, StatusCode::FORBIDDEN, "{}", direct.json);
    let denials = demo.audit("access_denied").await;
    let actors: Vec<&str> = denials[before..].iter().map(|(a, _)| a.as_str()).collect();
    assert_eq!(actors, ["rina", "fajar", "rina"]);
    let count: i64 = sqlx::query_scalar("select count(*) from purchase_requests")
        .fetch_one(&demo.pool)
        .await
        .unwrap();
    assert_eq!(count, 40);

    // Release gate: after sign-out the session is dead.
    let req = Request::post("/api/v1/auth/logout")
        .header(
            header::COOKIE,
            format!("{SESSION_COOKIE}={}", andi.token.expose()),
        )
        .header("x-csrf-token", &andi.csrf)
        .body(Body::empty())
        .unwrap();
    assert_eq!(demo.send(req).await.0.status, StatusCode::NO_CONTENT);
    let after = demo
        .get(&format!("{API}/page?path=/requests"), Some(&andi))
        .await;
    assert_eq!(after.status, StatusCode::UNAUTHORIZED);
}

/// Phase 3 Session 15: the requests-by-department page filters a report over a SQL query with
/// values kept in the user's page state; the department list comes from a query (ADR-0022).
#[sqlx::test(migrator = "rustapex_db_postgres::MIGRATOR")]
async fn requests_by_department_filters_a_query_report(pool: PgPool) {
    const PAGE: &str = "/requests/by-department";
    let demo = Demo::new(pool).await;
    let andi = demo.user("andi", &["APP_USER"]).await;
    let rina = demo.user("rina", &["APPROVER"]).await;
    let state = demo
        .get(&format!("{API}/page/state?path={PAGE}"), Some(&andi))
        .await;
    assert_eq!(state.status, StatusCode::OK, "{}", state.json);
    let departments = state.json["lovs"]["P20_DEPARTMENT"]["entries"]
        .as_array()
        .unwrap();
    assert_eq!(departments.len(), 6);
    assert_eq!(
        departments[0],
        json!({ "value": "FIN", "label": "Finance" })
    );

    let all = department_rows(&demo, &andi).await;
    assert_eq!(all["total"], 40);
    assert_eq!(all["rows"].as_array().unwrap().len(), 10);

    let applied = demo
        .submit_on(
            PAGE,
            &andi,
            "APPLY",
            json!({ "P20_DEPARTMENT": "IT", "P20_STATUS": "APPROVED" }),
        )
        .await;
    assert_eq!(applied.status, StatusCode::OK, "{}", applied.json);
    let filtered = department_rows(&demo, &andi).await;
    let expected: i64 = sqlx::query_scalar(
        "select count(*) from purchase_requests where department = 'IT' and status = 'APPROVED'",
    )
    .fetch_one(&demo.pool)
    .await
    .unwrap();
    assert!(expected > 0);
    assert_eq!(filtered["total"], expected);
    assert!(
        filtered["rows"]
            .as_array()
            .unwrap()
            .iter()
            .all(|r| r[4] == "APPROVED")
    );

    let refused = demo
        .submit_on(PAGE, &andi, "APPLY", json!({ "P20_DEPARTMENT": "XX" }))
        .await;
    assert_eq!(refused.status, StatusCode::UNPROCESSABLE_ENTITY);

    // The page is for requesters only.
    let denied = demo
        .get(
            &format!("{API}/regions/department_requests/rows"),
            Some(&rina),
        )
        .await;
    assert_eq!(denied.status, StatusCode::FORBIDDEN);
}

async fn department_rows(demo: &Demo, s: &Session) -> Value {
    let r = demo
        .get(
            &format!("{API}/regions/department_requests/rows?total=true"),
            Some(s),
        )
        .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.json);
    r.json
}

impl Demo {
    async fn grid(&self, s: &Session, query: &str) -> Reply {
        self.get(
            &format!("{API}/regions/request_lines/grid?path={FORM}{query}"),
            Some(s),
        )
        .await
    }

    async fn save_grid(&self, s: &Session, batch: Value) -> Reply {
        let mut body = batch;
        body["path"] = json!(FORM);
        let req = Request::post(format!("{API}/regions/request_lines/grid"))
            .header(header::CONTENT_TYPE, "application/json")
            .header(
                header::COOKIE,
                format!("{SESSION_COOKIE}={}", s.token.expose()),
            )
            .header("x-csrf-token", &s.csrf)
            .body(Body::from(body.to_string()))
            .unwrap();
        self.send(req).await.0
    }

    async fn lines(&self, request: i64) -> Vec<String> {
        sqlx::query_scalar(
            "select item || ':' || quantity || ':' || unit from purchase_request_lines
              where request_id = $1 order by id",
        )
        .bind(request)
        .fetch_all(&self.pool)
        .await
        .unwrap()
    }

    async fn request_id(&self, department: &str) -> i64 {
        sqlx::query_scalar(
            "select min(r.id) from purchase_requests r
              where r.department = $1 and exists (select 1 from purchase_request_lines l where l.request_id = r.id)",
        )
        .bind(department)
        .fetch_one(&self.pool)
        .await
        .unwrap()
    }
}

/// The request's lines in an editable grid (E06-010): one batch, one transaction, per-row
/// validation, scoped to the request the page opened.
#[sqlx::test(migrator = "rustapex_db_postgres::MIGRATOR")]
async fn request_lines_are_edited_in_a_grid(pool: PgPool) {
    let demo = Demo::new(pool).await;
    let andi = demo.user("andi", &["APP_USER"]).await;
    let id = demo.request_id("HR").await;

    // A new request has no lines and cannot save any yet.
    let state = demo
        .get(&format!("{API}/page/state?path={FORM}"), Some(&andi))
        .await;
    assert_eq!(state.status, StatusCode::OK, "{}", state.json);
    assert!(
        state.json["items"].get("P10_ITEM").is_none(),
        "grid columns are not page items"
    );
    let grid = demo.grid(&andi, "").await;
    assert_eq!(grid.status, StatusCode::OK, "{}", grid.json);
    assert_eq!(grid.json["rows"], json!([]));
    assert_eq!(grid.json["insert"], false);
    let refused = demo
        .save_grid(
            &andi,
            json!({ "insert": [{ "item": "Mouse", "quantity": "1", "unit": "PCS" }] }),
        )
        .await;
    assert_eq!(refused.status, StatusCode::BAD_REQUEST, "{}", refused.json);

    // Open the request: its two lines, formatted, with what to send back for locking.
    let state = demo
        .get(
            &format!("{API}/page/state?path={FORM}&key={id}"),
            Some(&andi),
        )
        .await;
    assert_eq!(state.status, StatusCode::OK, "{}", state.json);
    let grid = demo.grid(&andi, "").await;
    assert_eq!(grid.status, StatusCode::OK, "{}", grid.json);
    assert_eq!(grid.json["master"], id.to_string());
    assert_eq!(grid.json["insert"], true);
    let rows = grid.json["rows"].as_array().unwrap().clone();
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0]["values"]["item"], "Laptop 14 inch");
    assert_eq!(
        rows[0]["values"]["unit_price"], "15.000.000",
        "id-ID number mask"
    );
    let columns: Vec<&str> = grid.json["columns"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["name"].as_str().unwrap())
        .collect();
    assert_eq!(columns, ["item", "quantity", "unit", "unit_price"]);

    // One row fails: nothing is written, and the error names the row and the column.
    let bad = demo
        .save_grid(
            &andi,
            json!({
                "insert": [
                    { "item": "Mouse", "quantity": "1", "unit": "PCS" },
                    { "item": "", "quantity": "lots", "unit": "CRATE" }
                ],
                "delete": [{ "key": rows[1]["key"], "expected": rows[1]["version"] }]
            }),
        )
        .await;
    assert_eq!(bad.status, StatusCode::UNPROCESSABLE_ENTITY, "{}", bad.json);
    let errors: Vec<(String, Value)> = bad.json["error"]["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| (e["item"].as_str().unwrap().to_owned(), e["row"].clone()))
        .collect();
    let second = json!({ "change": "insert", "index": 1 });
    assert!(
        errors.contains(&("item".to_owned(), second.clone())),
        "{errors:?}"
    );
    assert!(
        errors.contains(&("quantity".to_owned(), second.clone())),
        "{errors:?}"
    );
    assert!(errors.contains(&("unit".to_owned(), second)), "{errors:?}");
    assert_eq!(
        demo.lines(id).await,
        ["Laptop 14 inch:2:UNIT", "Docking station:2:UNIT"]
    );

    // The batch saves in one go.
    let saved = demo
        .save_grid(
            &andi,
            json!({
                "insert": [{ "item": "Mouse", "quantity": "3", "unit": "PCS", "unit_price": "150.000" }],
                "update": [{ "key": rows[0]["key"], "values": { "quantity": "4" }, "expected": rows[0]["version"] }],
                "delete": [{ "key": rows[1]["key"], "expected": rows[1]["version"] }]
            }),
        )
        .await;
    assert_eq!(saved.status, StatusCode::OK, "{}", saved.json);
    assert_eq!(
        (
            saved.json["inserted"].clone(),
            saved.json["updated"].clone(),
            saved.json["deleted"].clone()
        ),
        (json!(1), json!(1), json!(1))
    );
    assert_eq!(
        demo.lines(id).await,
        ["Laptop 14 inch:4:UNIT", "Mouse:3:PCS"]
    );
    let audited: Vec<String> = sqlx::query_scalar(
        "select action from audit_logs
          where object_type = 'record' and object_id like 'public.purchase_request_lines:%'",
    )
    .fetch_all(&demo.pool)
    .await
    .unwrap();
    let mut audited = audited;
    audited.sort();
    assert_eq!(audited, ["create", "delete", "update"]);

    // Saving again with the old version of the first row is a conflict; nothing changes.
    let stale = demo
        .save_grid(
            &andi,
            json!({ "update": [{ "key": rows[0]["key"], "values": { "quantity": "9" }, "expected": rows[0]["version"] }] }),
        )
        .await;
    assert_eq!(stale.status, StatusCode::CONFLICT, "{}", stale.json);
    assert_eq!(
        demo.lines(id).await,
        ["Laptop 14 inch:4:UNIT", "Mouse:3:PCS"]
    );
}

/// Negative cases: crafted columns, rows of other requests, too many rows, and requests the
/// viewer's row policies hide.
#[sqlx::test(migrator = "rustapex_db_postgres::MIGRATOR")]
async fn grid_batches_cannot_reach_other_rows_or_columns(pool: PgPool) {
    let demo = Demo::new(pool).await;
    let andi = demo.user("andi", &["APP_USER"]).await;
    let hr = demo.request_id("HR").await;
    let it = demo.request_id("IT").await;
    let other_line: i64 =
        sqlx::query_scalar("select min(id) from purchase_request_lines where request_id = $1")
            .bind(it)
            .fetch_one(&demo.pool)
            .await
            .unwrap();
    demo.get(
        &format!("{API}/page/state?path={FORM}&key={hr}"),
        Some(&andi),
    )
    .await;
    let before_hr = demo.lines(hr).await;
    let before_it = demo.lines(it).await;

    // The parent column and the key are not columns of the grid.
    for crafted in [
        json!({ "insert": [{ "item": "x", "quantity": "1", "unit": "PCS", "request_id": it }] }),
        json!({ "insert": [{ "item": "x", "quantity": "1", "unit": "PCS", "id": 1 }] }),
    ] {
        let r = demo.save_grid(&andi, crafted).await;
        assert_eq!(r.status, StatusCode::BAD_REQUEST, "{}", r.json);
    }
    // A line of another request is not found from this request's grid.
    for crafted in [
        json!({ "update": [{ "key": other_line.to_string(), "values": { "item": "Hijacked" } }] }),
        json!({ "delete": [{ "key": other_line.to_string() }] }),
    ] {
        let r = demo.save_grid(&andi, crafted).await;
        assert_eq!(r.status, StatusCode::NOT_FOUND, "{}", r.json);
    }
    // At most `max_rows` (50) changes at once; unknown fields are refused.
    let many: Vec<Value> = (0..51)
        .map(|_| json!({ "item": "x", "quantity": "1", "unit": "PCS" }))
        .collect();
    let r = demo.save_grid(&andi, json!({ "insert": many })).await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST, "{}", r.json);
    let r = demo.save_grid(&andi, json!({ "upsert": [] })).await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST, "{}", r.json);
    assert_eq!(demo.lines(hr).await, before_hr);
    assert_eq!(demo.lines(it).await, before_it);

    // Row policies: a requester of HR only cannot open an IT request's lines by key.
    let budi = demo.user("budi", &["APP_USER"]).await;
    sqlx::query(
        "delete from user_attributes where value <> 'HR'
            and user_id = (select id from platform_users where username = 'budi')",
    )
    .execute(&demo.pool)
    .await
    .unwrap();
    let r = demo.grid(&budi, &format!("&key={it}")).await;
    assert_eq!(r.status, StatusCode::NOT_FOUND, "{}", r.json);
    let r = demo.grid(&budi, &format!("&key={hr}")).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.json);

    // An unknown grid, and a grid region read as a report, are not found.
    let r = demo
        .get(
            &format!("{API}/regions/request_header/grid?path={FORM}"),
            Some(&andi),
        )
        .await;
    assert_eq!(r.status, StatusCode::NOT_FOUND, "{}", r.json);
}

impl Demo {
    async fn upload(&self, s: &Session, name: &str, bytes: Vec<u8>) -> Reply {
        let req = Request::post(format!(
            "{API}/files?path={FORM}&item=P10_ATTACHMENT&name={name}"
        ))
        .header(header::CONTENT_TYPE, "application/octet-stream")
        .header(
            header::COOKIE,
            format!("{SESSION_COOKIE}={}", s.token.expose()),
        )
        .header("x-csrf-token", &s.csrf)
        .body(Body::from(bytes))
        .unwrap();
        self.send(req).await.0
    }

    async fn raw(&self, uri: &str) -> (StatusCode, axum::http::HeaderMap, Vec<u8>) {
        let res = self
            .router
            .clone()
            .oneshot(Request::get(uri).body(Body::empty()).unwrap())
            .await
            .unwrap();
        let status = res.status();
        let headers = res.headers().clone();
        let bytes = res.into_body().collect().await.unwrap().to_bytes().to_vec();
        (status, headers, bytes)
    }
}

const PDF: &[u8] = b"%PDF-1.7\n1 0 obj << /Type /Catalog >> endobj\n%%EOF\n";

fn file_error(reply: &Reply) -> String {
    assert_eq!(
        reply.status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "{}",
        reply.json
    );
    assert_eq!(reply.json["error"]["items"][0]["item"], "P10_ATTACHMENT");
    reply.json["error"]["items"][0]["message"]
        .as_str()
        .unwrap()
        .to_owned()
}

/// The request's attachment (E06-015): checked by content and size on the server, stored by
/// reference, downloaded with a short-lived signed link, always as an attachment.
#[sqlx::test(migrator = "rustapex_db_postgres::MIGRATOR")]
async fn attachments_are_checked_stored_by_reference_and_downloaded_safely(pool: PgPool) {
    let demo = Demo::new(pool).await;
    let andi = demo.user("andi", &["APP_USER"]).await;
    let id = demo.request_id("HR").await;

    // Upload a PDF, then attach it to the request with a normal page submit.
    let uploaded = demo
        .upload(&andi, "Penawaran%20harga.pdf", PDF.to_vec())
        .await;
    assert_eq!(uploaded.status, StatusCode::CREATED, "{}", uploaded.json);
    assert_eq!(uploaded.json["content_type"], "application/pdf");
    assert_eq!(uploaded.json["name"], "Penawaran harga.pdf");
    let file = uploaded.json["id"].as_str().unwrap().to_owned();
    demo.get(
        &format!("{API}/page/state?path={FORM}&key={id}"),
        Some(&andi),
    )
    .await;
    let saved = demo
        .submit(&andi, "SAVE", json!({ "P10_ATTACHMENT": file }))
        .await;
    assert_eq!(saved.status, StatusCode::OK, "{}", saved.json);
    let stored: Option<uuid::Uuid> =
        sqlx::query_scalar("select attachment_id from purchase_requests where id = $1")
            .bind(id)
            .fetch_one(&demo.pool)
            .await
            .unwrap();
    assert_eq!(
        stored.map(|u| u.to_string()),
        Some(file.clone()),
        "the row holds the reference"
    );

    // The page state links it; the link downloads it as an attachment with its checked type.
    let state = demo
        .get(
            &format!("{API}/page/state?path={FORM}&key={id}"),
            Some(&andi),
        )
        .await;
    let link = &state.json["files"]["P10_ATTACHMENT"];
    assert_eq!(link["name"], "Penawaran harga.pdf");
    let url = link["url"].as_str().unwrap().to_owned();
    let (status, headers, body) = demo.raw(&url).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body, PDF);
    assert_eq!(headers[header::CONTENT_TYPE], "application/pdf");
    let disposition = headers[header::CONTENT_DISPOSITION].to_str().unwrap();
    assert!(disposition.starts_with("attachment;"), "{disposition}");
    assert_eq!(headers[header::X_CONTENT_TYPE_OPTIONS], "nosniff");
    assert!(
        headers[header::CONTENT_SECURITY_POLICY]
            .to_str()
            .unwrap()
            .contains("sandbox")
    );

    // A changed link is refused: another expiry, another signature, another file.
    let tampered = [
        url.replace("expires=", "expires=9"),
        // Another last digit: the signature's own last digit may be 0.
        format!(
            "{}{}",
            &url[..url.len() - 1],
            if url.ends_with('0') { '1' } else { '0' }
        ),
        url.replace(&file, &uuid::Uuid::new_v4().to_string()),
        url.split('?').next().unwrap().to_owned(),
    ];
    for bad in tampered {
        let (status, _, _) = demo.raw(&bad).await;
        assert!(
            status == StatusCode::FORBIDDEN || status == StatusCode::BAD_REQUEST,
            "{bad}: {status}"
        );
    }
    // A picture of an accepted type is fine.
    let png = demo
        .upload(&andi, "scan.png", b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".to_vec())
        .await;
    assert_eq!(png.status, StatusCode::CREATED, "{}", png.json);
}

/// Negative cases (E06-015 acceptance): programs and HTML are refused whatever their name,
/// types the item does not accept and files over its limit are refused, and a page submit
/// cannot attach a file that was not uploaded for the item by the same user.
#[sqlx::test(migrator = "rustapex_db_postgres::MIGRATOR")]
async fn uploads_are_refused_by_content_size_and_owner(pool: PgPool) {
    let demo = Demo::new(pool).await;
    let andi = demo.user("andi", &["APP_USER"]).await;
    let budi = demo.user("budi", &["APP_USER"]).await;
    let id = demo.request_id("HR").await;

    let html = file_error(
        &demo
            .upload(
                &andi,
                "invoice.pdf",
                b"<!DOCTYPE html><script>alert(1)</script>".to_vec(),
            )
            .await,
    );
    assert!(html.contains("HTML"), "{html}");
    let svg = file_error(
        &demo
            .upload(&andi, "logo.png", b"<svg onload=alert(1)/>".to_vec())
            .await,
    );
    assert!(svg.contains("cannot be uploaded"), "{svg}");
    let exe = file_error(
        &demo
            .upload(&andi, "quote.pdf", b"MZ\x90\0\x03\0\0\0".to_vec())
            .await,
    );
    assert!(exe.contains("program"), "{exe}");
    let gif = file_error(
        &demo
            .upload(&andi, "a.gif", b"GIF89a\x01\0\x01\0".to_vec())
            .await,
    );
    assert!(gif.contains("image/gif"), "{gif}");
    let empty = file_error(&demo.upload(&andi, "a.pdf", Vec::new()).await);
    assert!(empty.contains("empty"), "{empty}");
    let mut big = PDF.to_vec();
    big.resize(5 * 1024 * 1024 + 1, b' ');
    let large = file_error(&demo.upload(&andi, "big.pdf", big).await);
    assert!(large.contains("5 MB"), "{large}");
    let count: i64 = sqlx::query_scalar("select count(*) from stored_files")
        .fetch_one(&demo.pool)
        .await
        .unwrap();
    assert_eq!(count, 0, "nothing refused was stored");

    // Only a file item takes uploads.
    let req = Request::post(format!(
        "{API}/files?path={FORM}&item=P10_DESCRIPTION&name=a.pdf"
    ))
    .header(
        header::COOKIE,
        format!("{SESSION_COOKIE}={}", andi.token.expose()),
    )
    .header("x-csrf-token", &andi.csrf)
    .body(Body::from(PDF.to_vec()))
    .unwrap();
    assert_eq!(demo.send(req).await.0.status, StatusCode::BAD_REQUEST);

    // Budi's upload, or an id nobody uploaded, cannot be attached by Andi.
    let budis = demo.upload(&budi, "b.pdf", PDF.to_vec()).await;
    assert_eq!(budis.status, StatusCode::CREATED, "{}", budis.json);
    demo.get(
        &format!("{API}/page/state?path={FORM}&key={id}"),
        Some(&andi),
    )
    .await;
    for value in [
        budis.json["id"].clone(),
        json!(uuid::Uuid::new_v4().to_string()),
        json!("../../etc/passwd"),
    ] {
        let r = demo
            .submit(&andi, "SAVE", json!({ "P10_ATTACHMENT": value }))
            .await;
        assert_eq!(r.status, StatusCode::FORBIDDEN, "{}", r.json);
    }
    let stored: Option<uuid::Uuid> =
        sqlx::query_scalar("select attachment_id from purchase_requests where id = $1")
            .bind(id)
            .fetch_one(&demo.pool)
            .await
            .unwrap();
    assert_eq!(stored, None);
}
