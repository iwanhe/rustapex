//! Row-level access policies (E07-012, ADR-0029) on the Purchase Request demo: every way to the
//! data (reports, forms, lists of values, SQL queries, workflow actions) keeps a viewer inside
//! their own rows.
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
        Self::with_app(pool, APP).await
    }

    async fn with_app(pool: PgPool, app: &str) -> Self {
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
            .body(Body::from(app.to_owned()))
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
    async fn user(&self, username: &str, roles: &[&str], departments: &[&str]) -> Session {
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
        common::set_departments(&self.pool, username, departments).await;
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

    async fn total(&self, s: &Session, query: &str) -> i64 {
        self.rows(s, &format!("total=true&{query}")).await["total"]
            .as_i64()
            .unwrap()
    }

    async fn state(&self, s: &Session, key: &str) -> Reply {
        self.get(&format!("{API}/page/state?path={FORM}&key={key}"), Some(s))
            .await
    }

    /// A runtime POST with the session's CSRF token.
    async fn post(&self, uri: &str, s: &Session, body: Value) -> Reply {
        let req = Request::post(uri)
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

    /// A platform API call with a token.
    async fn api(&self, method: Method, uri: &str, token: &str, body: Value) -> Reply {
        let req = Request::builder()
            .method(method)
            .uri(uri)
            .header(header::AUTHORIZATION, format!("Bearer {token}"))
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(body.to_string()))
            .unwrap();
        self.send(req).await.0
    }

    async fn insert(&self, department: &str) -> String {
        let id: i64 = sqlx::query_scalar(
            "insert into purchase_requests (department, description, amount)
             values ($1, 'Row policy', 1000000) returning id",
        )
        .bind(department)
        .fetch_one(&self.pool)
        .await
        .unwrap();
        id.to_string()
    }

    async fn scalar(&self, sql: &'static str) -> i64 {
        sqlx::query_scalar(sql).fetch_one(&self.pool).await.unwrap()
    }
}

/// The demo without the policy on `departments`, so that every department is offered and only
/// the policy on `purchase_requests` stands in the way.
fn without_department_list_policy() -> String {
    let start = APP.find("  # The department lists offer only").unwrap();
    let end = APP.find("# Approval workflow (E09-001").unwrap();
    format!("{}{}", &APP[..start], &APP[end..])
}

fn item(department: &str) -> Value {
    json!({ "P10_REQUEST_DATE": "2026-12-01", "P10_DEPARTMENT": department,
            "P10_DESCRIPTION": "Monitors", "P10_AMOUNT": "1.500.000" })
}

const ATTR: &str = "/api/v1/applications/purchase-request/attributes";

#[sqlx::test(migrator = "rustapex_db_postgres::MIGRATOR")]
async fn reports_lists_and_queries_show_only_the_viewers_rows(pool: PgPool) {
    let demo = Demo::new(pool).await;
    let andi = demo.user("andi", &["APP_USER"], &["IT"]).await;
    let hana = demo.user("hana", &["APP_USER"], &["HR", "FIN"]).await;
    let nobody = demo.user("nina", &["APP_USER"], &[]).await;
    let rina = demo.user("rina", &["APPROVER"], &[]).await;

    // The report: rows, total, search and filters all stay inside the viewer's departments.
    let it = demo
        .scalar("select count(*) from purchase_requests where department = 'IT'")
        .await;
    assert_eq!(it, 7);
    let rows = demo.rows(&andi, "total=true").await;
    assert_eq!(rows["total"], it);
    assert!(
        rows["rows"]
            .as_array()
            .unwrap()
            .iter()
            .all(|r| r[2] == "IT")
    );
    assert_eq!(rows["rows"].as_array().unwrap().len(), 7);
    assert_eq!(demo.total(&andi, "filter=department:eq:HR").await, 0);
    assert_eq!(demo.total(&andi, "q=HR").await, 0);
    assert_eq!(
        demo.total(&hana, "").await,
        13,
        "several values: any of them"
    );
    assert_eq!(demo.total(&nobody, "").await, 0, "no value: no rows");
    assert_eq!(
        demo.total(&rina, "").await,
        40,
        "a bypass role sees everything"
    );

    // Table and query lists of values.
    for (path, item) in [
        (FORM, "P10_DEPARTMENT"),
        ("/requests/by-department", "P20_DEPARTMENT"),
    ] {
        let state = demo
            .get(&format!("{API}/page/state?path={path}"), Some(&andi))
            .await;
        assert_eq!(state.status, StatusCode::OK, "{}", state.json);
        assert_eq!(
            state.json["lovs"][item]["entries"],
            json!([{ "value": "IT", "label": "Information Technology" }])
        );
        let lov = demo
            .get(
                &format!("{API}/page/lov?path={path}&item={item}&search=human"),
                Some(&andi),
            )
            .await;
        assert_eq!(lov.json["entries"], json!([]), "{}", lov.json);
    }

    // The SQL query report, with and without its filter.
    let query = format!("{API}/regions/department_requests/rows?total=true");
    assert_eq!(demo.get(&query, Some(&andi)).await.json["total"], it);
    assert_eq!(demo.get(&query, Some(&nobody)).await.json["total"], 0);
}

#[sqlx::test(migrator = "rustapex_db_postgres::MIGRATOR")]
async fn records_outside_the_viewers_rows_cannot_be_read_or_changed(pool: PgPool) {
    let demo = Demo::with_app(pool, &without_department_list_policy()).await;
    let andi = demo.user("andi", &["APP_USER"], &["IT"]).await;
    let (own, other) = (demo.insert("IT").await, demo.insert("HR").await);

    // Another department's record looks like one that does not exist.
    let hidden = demo.state(&andi, &other).await;
    let missing = demo.state(&andi, "999999").await;
    assert_eq!(hidden.status, StatusCode::NOT_FOUND);
    assert_eq!(hidden.json["error"], missing.json["error"]);
    assert_eq!(demo.state(&andi, &own).await.status, StatusCode::OK);

    // Moving a record to another department, or creating one there, is refused and rolled back.
    let count = demo.scalar("select count(*) from purchase_requests").await;
    let moved = demo.submit(&andi, "SAVE", item("HR")).await;
    assert_eq!(moved.status, StatusCode::FORBIDDEN, "{}", moved.json);
    let department: String =
        sqlx::query_scalar("select department from purchase_requests where id = $1::bigint")
            .bind(&own)
            .fetch_one(&demo.pool)
            .await
            .unwrap();
    assert_eq!(department, "IT");
    demo.get(&format!("{API}/page/state?path={FORM}"), Some(&andi))
        .await;
    let created = demo.submit(&andi, "SAVE", item("HR")).await;
    assert_eq!(created.status, StatusCode::FORBIDDEN, "{}", created.json);
    assert_eq!(
        demo.scalar("select count(*) from purchase_requests").await,
        count
    );
    assert_eq!(
        demo.scalar("select count(*) from audit_logs where action in ('create', 'update') and object_type = 'record'").await,
        0,
        "refused changes are not recorded as changes"
    );
    assert_eq!(
        demo.scalar(
            "select count(*) from audit_logs where action = 'access_denied' and actor = 'andi'"
        )
        .await,
        2
    );
    let ok = demo.submit(&andi, "SAVE", item("IT")).await;
    assert_eq!(ok.json["operation"], "create", "{}", ok.json);

    // A record that leaves the viewer's rows while it is open can no longer be saved or deleted.
    assert_eq!(demo.state(&andi, &own).await.status, StatusCode::OK);
    sqlx::query("update purchase_requests set department = 'HR' where id = $1::bigint")
        .bind(&own)
        .execute(&demo.pool)
        .await
        .unwrap();
    for (button, items) in [("SAVE", item("IT")), ("DELETE", json!({}))] {
        let r = demo.submit(&andi, button, items).await;
        assert_eq!(r.status, StatusCode::NOT_FOUND, "{button}: {}", r.json);
    }
    assert_eq!(
        demo.scalar("select count(*) from purchase_requests").await,
        count + 1
    );
}

#[sqlx::test(migrator = "rustapex_db_postgres::MIGRATOR")]
async fn workflow_actions_need_access_to_the_record(pool: PgPool) {
    let demo = Demo::new(pool).await;
    let andi = demo.user("andi", &["APP_USER"], &["IT"]).await;
    // An approver limited to nothing still decides what the workflow assigns to her.
    let rina = demo.user("rina", &["APPROVER"], &[]).await;
    let (own, other) = (demo.insert("IT").await, demo.insert("HR").await);
    let workflow = format!("{API}/workflows/purchase_approval");
    for action in ["submit", "cancel"] {
        let r = demo
            .post(
                &format!("{workflow}/{action}"),
                &andi,
                json!({ "key": other }),
            )
            .await;
        assert_eq!(r.status, StatusCode::NOT_FOUND, "{action}: {}", r.json);
    }
    assert_eq!(
        demo.scalar("select count(*) from workflow_instances").await,
        0
    );
    let r = demo
        .post(&format!("{workflow}/submit"), &andi, json!({ "key": own }))
        .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.json);
    let inbox = demo.get(&format!("{API}/inbox"), Some(&rina)).await;
    assert_eq!(inbox.json["tasks"].as_array().unwrap().len(), 1);

    // The panel and the history of an open record close when the user loses the department.
    assert_eq!(demo.state(&andi, &own).await.status, StatusCode::OK);
    let panel = format!("{API}/page/workflow?path={FORM}");
    let history = format!("{API}/page/workflow/history?path={FORM}&region=approval_history");
    for uri in [&panel, &history] {
        assert_eq!(demo.get(uri, Some(&andi)).await.status, StatusCode::OK);
    }
    let gone = demo
        .api(
            Method::DELETE,
            &format!("{ATTR}/department/users/andi"),
            TOKEN,
            Value::Null,
        )
        .await;
    assert_eq!(gone.status, StatusCode::NO_CONTENT);
    for uri in [&panel, &history] {
        assert_eq!(
            demo.get(uri, Some(&andi)).await.status,
            StatusCode::NOT_FOUND,
            "{uri}"
        );
    }
    let cancel = demo
        .post(
            &format!("{API}/page/workflow"),
            &andi,
            json!({ "path": FORM, "workflow": "purchase_approval", "action": "cancel" }),
        )
        .await;
    assert_eq!(cancel.status, StatusCode::NOT_FOUND);
}

#[sqlx::test(migrator = "rustapex_db_postgres::MIGRATOR")]
async fn attributes_are_set_by_role_managers_and_apply_at_once(pool: PgPool) {
    let demo = Demo::new(pool.clone()).await;
    let andi = demo.user("andi", &["APP_USER"], &[]).await;
    let uri = format!("{ATTR}/department/users/andi");
    assert_eq!(demo.total(&andi, "").await, 0);

    let set = demo
        .api(
            Method::PUT,
            &uri,
            TOKEN,
            json!({ "values": [" IT ", "IT"] }),
        )
        .await;
    assert_eq!(set.status, StatusCode::OK, "{}", set.json);
    assert_eq!(set.json["values"], json!(["IT"]));
    assert_eq!(demo.total(&andi, "").await, 7);
    demo.api(Method::PUT, &uri, TOKEN, json!({ "values": ["HR"] }))
        .await;
    assert_eq!(demo.total(&andi, "filter=department:eq:HR").await, 7);
    assert_eq!(demo.total(&andi, "filter=department:eq:IT").await, 0);

    // Values are data, whatever they look like.
    for value in ["') or true --", "[\"IT\"]", "\"IT\"", "%", "it", "null"] {
        let r = demo
            .api(Method::PUT, &uri, TOKEN, json!({ "values": [value] }))
            .await;
        assert_eq!(r.status, StatusCode::OK, "{value}: {}", r.json);
        assert_eq!(demo.total(&andi, "").await, 0, "{value}");
        let q = format!("{API}/regions/department_requests/rows?total=true");
        assert_eq!(demo.get(&q, Some(&andi)).await.json["total"], 0, "{value}");
    }

    // Only holders of `roles:manage` change them; anyone with a platform role may read.
    let (dev, auditor) = (common::new_token(), common::new_token());
    let scopes = ["apps:read", "apps:write", "roles:manage"];
    common::seed_user(&pool, "dev", &["DEVELOPER"], Some((&dev, &scopes))).await;
    common::seed_user(&pool, "auditor", &["AUDITOR"], Some((&auditor, &scopes))).await;
    for token in [&dev, &auditor] {
        for method in [Method::PUT, Method::DELETE] {
            let r = demo
                .api(method, &uri, token, json!({ "values": ["IT"] }))
                .await;
            assert_eq!(r.status, StatusCode::FORBIDDEN);
        }
        let list = demo.api(Method::GET, ATTR, token, Value::Null).await;
        assert_eq!(list.json["declared"], json!(["department"]));
        assert_eq!(
            list.json["attributes"],
            json!([{ "username": "andi", "name": "department", "values": ["null"] }])
        );
    }
    let own = demo.post(&uri, &andi, json!({ "values": ["IT"] })).await;
    assert!(
        !own.status.is_success(),
        "a user cannot raise their own access"
    );

    for (target, body, status) in [
        (
            format!("{ATTR}/region/users/andi"),
            json!({ "values": ["x"] }),
            StatusCode::NOT_FOUND,
        ),
        (
            format!("{ATTR}/department/users/ghost"),
            json!({ "values": ["x"] }),
            StatusCode::NOT_FOUND,
        ),
        (
            uri.clone(),
            json!({ "values": [" "] }),
            StatusCode::BAD_REQUEST,
        ),
        (
            uri.clone(),
            json!({ "values": ["a\u{0}b"] }),
            StatusCode::BAD_REQUEST,
        ),
        (
            uri.clone(),
            json!({ "values": ["x".repeat(201)] }),
            StatusCode::BAD_REQUEST,
        ),
    ] {
        let r = demo.api(Method::PUT, &target, TOKEN, body).await;
        assert_eq!(r.status, status, "{target}: {}", r.json);
    }
    let (old, new): (Value, Value) = sqlx::query_as(
        "select old_data, new_data from audit_logs where action = 'user_attribute_set'
          order by created_at, id limit 1",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(old, json!({ "username": "andi", "values": [] }));
    assert_eq!(new, json!({ "username": "andi", "values": ["IT"] }));
}

/// A user name condition, two policies on one table, and a second datasource name for the same
/// database, which must not be a way around a policy.
#[sqlx::test(migrator = "rustapex_db_postgres::MIGRATOR")]
async fn policies_combine_and_follow_the_database_not_its_name(pool: PgPool) {
    let app = APP
        .replacen(
            "    connection_secret: RUSTAPEX_DB_PRIMARY\n",
            "    connection_secret: RUSTAPEX_DB_PRIMARY\n  mirror:\n    type: postgres\n    connection_secret: RUSTAPEX_DB_PRIMARY\n",
            1,
        )
        .replacen(
            "        source:\n          datasource: primary\n          table: purchase_requests",
            "        source:\n          datasource: mirror\n          schema: public\n          table: purchase_requests",
            1,
        )
        .replacen(
            "row_policies:\n",
            "row_policies:\n  - id: own_requests\n    datasource: primary\n    table: purchase_requests\n    conditions:\n      - column: description\n        username: true\n",
            1,
        );
    let demo = Demo::with_app(pool, &app).await;
    let andi = demo.user("andi", &["APP_USER"], &["IT"]).await;
    let rina = demo.user("rina", &["APPROVER"], &[]).await;
    assert_eq!(demo.total(&andi, "").await, 0);
    sqlx::query(
        "update purchase_requests set description = 'andi' where department in ('IT', 'HR')",
    )
    .execute(&demo.pool)
    .await
    .unwrap();
    assert_eq!(
        demo.total(&andi, "").await,
        7,
        "both policies must admit a row"
    );
    assert_eq!(
        demo.total(&rina, "").await,
        0,
        "she bypasses only one of them"
    );
}

#[sqlx::test(migrator = "rustapex_db_postgres::MIGRATOR")]
async fn publishing_checks_policies_against_the_database(pool: PgPool) {
    let demo = Demo::new(pool).await;
    for (from, to, path, needle) in [
        (
            "      - column: code\n        attribute: department",
            "      - column: codes\n        attribute: department",
            "/row_policies[own_departments]/conditions/0/column",
            "codes",
        ),
        (
            "    table: departments\n    bypass_roles",
            "    table: departmentz\n    bypass_roles",
            "/row_policies[own_departments]/table",
            "departmentz",
        ),
        (
            "statement: select name, code from departments order by name",
            "statement: with departments as (select 'x' as name, 'y' as code) select name, code from departments",
            "query",
            "row policies applied",
        ),
    ] {
        let app = APP
            .replacen(from, to, 1)
            .replace("version: 1.11.0", "version: 1.11.1");
        assert_ne!(app, APP);
        let req = Request::put("/api/v1/applications/purchase-request/draft")
            .header(header::AUTHORIZATION, format!("Bearer {TOKEN}"))
            .header(header::CONTENT_TYPE, "application/yaml")
            .body(Body::from(app))
            .unwrap();
        let saved = demo.send(req).await.0;
        assert!(saved.status.is_success(), "{}", saved.json);
        let r = demo
            .admin(
                Method::POST,
                "/api/v1/applications/purchase-request/publish",
            )
            .await;
        assert_eq!(r.status, StatusCode::UNPROCESSABLE_ENTITY, "{}", r.json);
        let issues = r.json["error"]["issues"].as_array().unwrap();
        assert!(
            issues
                .iter()
                .any(|i| i["path"].as_str().unwrap().contains(path)
                    && i["message"].as_str().unwrap().contains(needle)),
            "{issues:?}"
        );
    }
}

/// A write-only policy (schema 1.9, E07-015, ADR-0047): requesters read every request of
/// their department but change only drafts. A write outside is refused with 403 and audited.
fn drafts_only() -> String {
    without_department_list_policy()
        .replacen("schema_version: \"1.6\"", "schema_version: \"1.9\"", 1)
        .replacen(
            "row_policies:\n",
            "row_policies:\n  - id: change_drafts_only\n    datasource: primary\n    table: purchase_requests\n    applies_to: [write]\n    bypass_roles: [APPROVER, FINANCE]\n    conditions:\n      - column: status\n        values: [DRAFT]\n",
            1,
        )
}

#[sqlx::test(migrator = "rustapex_db_postgres::MIGRATOR")]
async fn a_write_policy_leaves_rows_readable_but_refuses_changes(pool: PgPool) {
    let demo = Demo::with_app(pool, &drafts_only()).await;
    let andi = demo.user("andi", &["APP_USER"], &["IT"]).await;
    let (draft, submitted) = (demo.insert("IT").await, demo.insert("IT").await);
    sqlx::query("update purchase_requests set status = 'SUBMITTED' where id = $1::bigint")
        .bind(&submitted)
        .execute(&demo.pool)
        .await
        .unwrap();

    // Both can be read: the write policy does not limit reading.
    assert_eq!(demo.total(&andi, "").await, 9);
    assert_eq!(demo.state(&andi, &submitted).await.status, StatusCode::OK);

    // Saving or deleting the submitted request is refused, changes nothing and is audited.
    for (button, items) in [("SAVE", item("IT")), ("DELETE", json!({}))] {
        let r = demo.submit(&andi, button, items).await;
        assert_eq!(r.status, StatusCode::FORBIDDEN, "{button}: {}", r.json);
    }
    let described: String =
        sqlx::query_scalar("select description from purchase_requests where id = $1::bigint")
            .bind(&submitted)
            .fetch_one(&demo.pool)
            .await
            .unwrap();
    assert_eq!(described, "Row policy");
    let (object, old, new): (String, Option<Value>, Option<Value>) = sqlx::query_as(
        "select object_id, old_data, new_data from audit_logs
          where action = 'row_denied' and actor = 'andi' order by created_at, id limit 1",
    )
    .fetch_one(&demo.pool)
    .await
    .unwrap();
    assert_eq!(object, format!("public.purchase_requests:{submitted}"));
    assert_eq!(old.unwrap()["status"], "SUBMITTED");
    assert_eq!(new.unwrap()["description"], "Monitors");

    // Submitting or cancelling its approval is a change too.
    let workflow = format!("{API}/workflows/purchase_approval");
    for action in ["submit", "cancel"] {
        let r = demo
            .post(
                &format!("{workflow}/{action}"),
                &andi,
                json!({ "key": submitted }),
            )
            .await;
        assert_eq!(r.status, StatusCode::FORBIDDEN, "{action}: {}", r.json);
    }
    assert_eq!(
        demo.scalar(
            "select count(*) from audit_logs where action = 'row_denied' and actor = 'andi'"
        )
        .await,
        4
    );
    assert_eq!(
        demo.scalar("select count(*) from workflow_instances").await,
        0
    );

    // A draft can still be changed, and a new request starts as a draft.
    assert_eq!(demo.state(&andi, &draft).await.status, StatusCode::OK);
    let saved = demo.submit(&andi, "SAVE", item("IT")).await;
    assert_eq!(saved.json["operation"], "update", "{}", saved.json);
    demo.get(&format!("{API}/page/state?path={FORM}"), Some(&andi))
        .await;
    let created = demo.submit(&andi, "SAVE", item("IT")).await;
    assert_eq!(created.json["operation"], "create", "{}", created.json);
    let r = demo
        .post(
            &format!("{workflow}/submit"),
            &andi,
            json!({ "key": draft }),
        )
        .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.json);

    // A bypass role changes any of them.
    let fina = demo.user("fina", &["APP_USER", "FINANCE"], &[]).await;
    assert_eq!(demo.state(&fina, &submitted).await.status, StatusCode::OK);
    let r = demo.submit(&fina, "SAVE", item("IT")).await;
    assert_eq!(r.json["operation"], "update", "{}", r.json);
}
