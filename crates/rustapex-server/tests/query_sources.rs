//! Query sources and lists at run time (Phase 3 Session 15, ADR-0022): a report over a SQL
//! query bound from the page state and `:APP_USER` (#123), a list of values from a query
//! (#124) and a list that follows its parent item (#122).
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

const PASSWORD: &str = "kata-sandi-yang-panjang";
const API: &str = "/api/v1/runtime/apps/desk";

fn definition() -> Value {
    json!({
        "schema_version": "1.1",
        "application": {
            "id": "app_desk", "name": "Desk", "slug": "desk", "version": "0.1.0",
            "security": { "authentication": true, "roles": ["CLERK"] }
        },
        "datasources": { "primary": { "type": "postgres", "connection_secret": "RUSTAPEX_DB_PRIMARY" } },
        "pages": [
            { "id": "desk", "page_number": 10, "name": "Desk", "path": "/",
              "authorization": { "roles": ["CLERK"] },
              "regions": [
                { "id": "filters", "type": "region",
                  "items": [
                    { "name": "department", "type": "select", "label": "Department",
                      "lov": { "datasource": "primary",
                               "query": { "type": "sql", "dialect": "postgres",
                                          "statement": "select name, code from departments order by name" } } },
                    { "name": "cost_center", "type": "select", "label": "Cost center",
                      "lov": { "datasource": "primary", "table": "cost_centers",
                               "value_column": "code", "label_column": "name",
                               "parents": [ { "item": "department", "column": "department" } ] } },
                    { "name": "region_code", "type": "text", "read_only": true, "default": "WEST" },
                    { "name": "approver", "type": "select",
                      "lov": { "datasource": "primary",
                               "query": { "type": "sql", "dialect": "postgres",
                                          "statement": "select name, username from approvers where region = :P10_REGION_CODE and username <> :APP_USER order by name" } } }
                  ],
                  "buttons": [ { "name": "GO", "action": "submit" } ] },
                { "id": "requests", "type": "report",
                  "source": { "datasource": "primary",
                              "query": { "type": "sql", "dialect": "postgres",
                                         "statement": "select id, request_number, department, amount from requests where (:P10_DEPARTMENT::text is null or department = :P10_DEPARTMENT) and requested_by = :APP_USER" },
                              "primary_key": "id",
                              "order_by": [ { "column": "request_number" } ],
                              "page_size": 10 } }
              ] }
        ]
    })
}

struct Reply {
    status: StatusCode,
    json: Value,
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

impl App {
    async fn new(pool: PgPool) -> Self {
        sqlx::raw_sql(
            "create table departments (code text primary key, name text not null);
             insert into departments values
                ('FIN', 'Finance'), ('IT', 'Information Technology'), ('OPS', 'Operations');
             create table cost_centers (code text primary key, department text not null, name text not null);
             insert into cost_centers values
                ('FIN-1', 'FIN', 'Ledger'), ('FIN-2', 'FIN', 'Payroll'), ('IT-1', 'IT', 'Servers');
             create table approvers (username text primary key, name text not null, region text not null);
             insert into approvers values ('ana', 'Ana', 'WEST'), ('maya', 'Maya', 'WEST'), ('rudi', 'Rudi', 'EAST');
             create table requests (
                id bigint primary key, request_number text not null, department text not null,
                amount numeric(18,2) not null, requested_by text not null);
             insert into requests values
                (1, 'PR-001', 'FIN', 100, 'ana'), (2, 'PR-002', 'IT', 200, 'ana'),
                (3, 'PR-003', 'FIN', 300, 'ana'), (4, 'PR-004', 'FIN', 400, 'budi');",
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
            .admin(Method::POST, "/api/v1/applications", definition())
            .await;
        assert_eq!(created.status, StatusCode::CREATED, "{}", created.json);
        let published = app
            .admin(
                Method::POST,
                "/api/v1/applications/desk/publish",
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

    async fn user(&self, username: &str) -> Session {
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
        let r = self
            .admin(
                Method::PUT,
                &format!("/api/v1/applications/desk/roles/CLERK/users/{username}"),
                Value::Null,
            )
            .await;
        assert!(r.status.is_success(), "{}", r.json);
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

    async fn submit(&self, s: &Session, items: Value) -> Reply {
        let req = Request::post(format!("{API}/page/submit"))
            .header(header::CONTENT_TYPE, "application/json")
            .header(
                header::COOKIE,
                format!("{SESSION_COOKIE}={}", s.token.expose()),
            )
            .header("x-csrf-token", &s.csrf)
            .body(Body::from(
                json!({ "path": "/", "button": "GO", "items": items }).to_string(),
            ))
            .unwrap();
        self.send(req).await.0
    }

    /// Request numbers of the report's rows for `session`.
    async fn numbers(&self, session: &Session) -> Vec<String> {
        let r = self
            .get(&format!("{API}/regions/requests/rows"), Some(session))
            .await;
        assert_eq!(r.status, StatusCode::OK, "{}", r.json);
        r.json["rows"]
            .as_array()
            .unwrap()
            .iter()
            .map(|row| row[1].as_str().unwrap().to_owned())
            .collect()
    }

    async fn lov(&self, item: &str, extra: &str, session: &Session) -> Reply {
        self.get(
            &format!("{API}/page/lov?path=/&item={item}{extra}"),
            Some(session),
        )
        .await
    }
}

fn labels(v: &Value) -> Vec<&str> {
    v["entries"]
        .as_array()
        .unwrap_or_else(|| panic!("no entries in {v}"))
        .iter()
        .map(|e| e["label"].as_str().unwrap())
        .collect()
}

#[sqlx::test(migrator = "rustapex_db_postgres::MIGRATOR")]
async fn query_reports_bind_the_page_state_and_the_signed_in_user(pool: PgPool) {
    let app = App::new(pool).await;
    let ana = app.user("ana").await;
    let budi = app.user("budi").await;

    let state = app
        .get(&format!("{API}/page/state?path=/"), Some(&ana))
        .await;
    assert_eq!(state.status, StatusCode::OK, "{}", state.json);
    assert_eq!(
        labels(&state.json["lovs"]["P10_DEPARTMENT"]),
        ["Finance", "Information Technology", "Operations"]
    );
    assert_eq!(
        state.json["lovs"]["P10_DEPARTMENT"]["entries"][0],
        json!({ "value": "FIN", "label": "Finance" })
    );
    assert!(
        labels(&state.json["lovs"]["P10_COST_CENTER"]).is_empty(),
        "no department chosen yet"
    );
    assert_eq!(labels(&state.json["lovs"]["P10_APPROVER"]), ["Maya"]);
    assert_eq!(
        state.json["lov_parents"],
        json!({ "P10_COST_CENTER": ["P10_DEPARTMENT"] }),
        "only parents the viewer can change"
    );

    // Each user sees their own requests: `:APP_USER` is the signed-in user.
    assert_eq!(app.numbers(&ana).await, ["PR-001", "PR-002", "PR-003"]);
    assert_eq!(app.numbers(&budi).await, ["PR-004"]);

    // Bind values never come from the request.
    let tampered = app
        .get(
            &format!("{API}/regions/requests/rows?P10_DEPARTMENT=IT"),
            Some(&ana),
        )
        .await;
    assert_eq!(
        tampered.status,
        StatusCode::BAD_REQUEST,
        "{}",
        tampered.json
    );
    let anonymous = app.get(&format!("{API}/regions/requests/rows"), None).await;
    assert_eq!(anonymous.status, StatusCode::UNAUTHORIZED);

    // The filter is set by submitting the page; the report reads it from the page state.
    let go = app.submit(&ana, json!({ "P10_DEPARTMENT": "FIN" })).await;
    assert_eq!(go.status, StatusCode::OK, "{}", go.json);
    assert_eq!(go.json["operation"], "none");
    assert_eq!(app.numbers(&ana).await, ["PR-001", "PR-003"]);
    assert_eq!(
        app.numbers(&budi).await,
        ["PR-004"],
        "page state is per user"
    );

    // The page keeps the filter when it is opened again, and the child list follows it.
    let again = app
        .get(&format!("{API}/page/state?path=/"), Some(&ana))
        .await;
    assert_eq!(
        again.json["items"]["P10_DEPARTMENT"], "FIN",
        "{}",
        again.json
    );
    assert_eq!(
        labels(&again.json["lovs"]["P10_COST_CENTER"]),
        ["Ledger", "Payroll"]
    );

    // Search, sort and paging work over the query.
    let searched = app
        .get(
            &format!("{API}/regions/requests/rows?q=003&sort=-amount"),
            Some(&ana),
        )
        .await;
    assert_eq!(searched.status, StatusCode::OK, "{}", searched.json);
    assert_eq!(searched.json["rows"].as_array().unwrap().len(), 1);
    assert_eq!(
        searched.json["columns"],
        json!(["id", "request_number", "department", "amount"])
    );

    let cleared = app.submit(&ana, json!({ "P10_DEPARTMENT": "" })).await;
    assert_eq!(cleared.status, StatusCode::OK, "{}", cleared.json);
    assert_eq!(app.numbers(&ana).await, ["PR-001", "PR-002", "PR-003"]);
}

#[sqlx::test(migrator = "rustapex_db_postgres::MIGRATOR")]
async fn submitted_values_must_be_in_the_list_for_the_submitted_parents(pool: PgPool) {
    let app = App::new(pool).await;
    let ana = app.user("ana").await;
    app.get(&format!("{API}/page/state?path=/"), Some(&ana))
        .await;

    for (items, bad) in [
        (json!({ "P10_DEPARTMENT": "XX" }), "P10_DEPARTMENT"),
        (
            json!({ "P10_DEPARTMENT": "FIN' or '1'='1" }),
            "P10_DEPARTMENT",
        ),
        // Servers belongs to IT, not to the submitted department.
        (
            json!({ "P10_DEPARTMENT": "FIN", "P10_COST_CENTER": "IT-1" }),
            "P10_COST_CENTER",
        ),
        // A cost center needs its department.
        (json!({ "P10_COST_CENTER": "FIN-1" }), "P10_COST_CENTER"),
        // Ana cannot approve her own requests.
        (json!({ "P10_APPROVER": "ana" }), "P10_APPROVER"),
    ] {
        let refused = app.submit(&ana, items.clone()).await;
        assert_eq!(
            refused.status,
            StatusCode::UNPROCESSABLE_ENTITY,
            "{items}: {}",
            refused.json
        );
        let errors = refused.json["error"]["items"].as_array().unwrap();
        assert_eq!(errors.len(), 1, "{items}: {}", refused.json);
        assert_eq!(errors[0]["item"], bad);
        assert_eq!(errors[0]["validation"], "lov");
    }

    let ok = app
        .submit(
            &ana,
            json!({ "P10_DEPARTMENT": "FIN", "P10_COST_CENTER": "FIN-2", "P10_APPROVER": "maya" }),
        )
        .await;
    assert_eq!(ok.status, StatusCode::OK, "{}", ok.json);

    // A read-only item cannot be submitted, so the approver list cannot be widened.
    let tampered = app.submit(&ana, json!({ "P10_REGION_CODE": "EAST" })).await;
    assert_eq!(tampered.status, StatusCode::FORBIDDEN, "{}", tampered.json);
}

#[sqlx::test(migrator = "rustapex_db_postgres::MIGRATOR")]
async fn lov_endpoint_follows_parents_the_viewer_may_change(pool: PgPool) {
    let app = App::new(pool).await;
    let ana = app.user("ana").await;
    let maya = app.user("maya").await;

    let fin = app
        .lov("P10_COST_CENTER", "&P10_DEPARTMENT=FIN", &ana)
        .await;
    assert_eq!(fin.status, StatusCode::OK, "{}", fin.json);
    assert_eq!(labels(&fin.json), ["Ledger", "Payroll"]);
    let it = app.lov("P10_COST_CENTER", "&P10_DEPARTMENT=IT", &ana).await;
    assert_eq!(labels(&it.json), ["Servers"]);
    let none = app.lov("P10_COST_CENTER", "&P10_DEPARTMENT=", &ana).await;
    assert_eq!(none.status, StatusCode::OK, "{}", none.json);
    assert!(labels(&none.json).is_empty());
    let injected = app
        .lov(
            "P10_COST_CENTER",
            "&P10_DEPARTMENT=FIN%27%20or%20%271%27%3D%271",
            &ana,
        )
        .await;
    assert_eq!(injected.status, StatusCode::OK, "{}", injected.json);
    assert!(labels(&injected.json).is_empty(), "values are bound");

    // Without an override the list uses the page state.
    let stored = app.lov("P10_COST_CENTER", "", &ana).await;
    assert!(labels(&stored.json).is_empty());
    app.get(&format!("{API}/page/state?path=/"), Some(&ana))
        .await;
    app.submit(&ana, json!({ "P10_DEPARTMENT": "IT" })).await;
    let stored = app.lov("P10_COST_CENTER", "", &ana).await;
    assert_eq!(labels(&stored.json), ["Servers"]);

    // Query lists search their label and bind `:APP_USER`.
    let searched = app.lov("P10_DEPARTMENT", "&search=tech", &ana).await;
    assert_eq!(labels(&searched.json), ["Information Technology"]);
    assert_eq!(
        labels(&app.lov("P10_APPROVER", "", &ana).await.json),
        ["Maya"]
    );
    assert_eq!(
        labels(&app.lov("P10_APPROVER", "", &maya).await.json),
        ["Ana"]
    );

    // Only items the viewer could submit may be overridden, and only the list's parents.
    let locked = app.lov("P10_APPROVER", "&P10_REGION_CODE=EAST", &ana).await;
    assert_eq!(locked.status, StatusCode::FORBIDDEN, "{}", locked.json);
    let unrelated = app
        .lov("P10_DEPARTMENT", "&P10_COST_CENTER=FIN-1", &ana)
        .await;
    assert_eq!(
        unrelated.status,
        StatusCode::BAD_REQUEST,
        "{}",
        unrelated.json
    );
    let unknown = app.lov("P10_COST_CENTER", "&P10_NOPE=1", &ana).await;
    assert_eq!(unknown.status, StatusCode::BAD_REQUEST, "{}", unknown.json);
}

#[sqlx::test(migrator = "rustapex_db_postgres::MIGRATOR")]
async fn cascading_parent_columns_are_verified_on_publish(pool: PgPool) {
    let app = App::new(pool).await;
    let mut doc = definition();
    doc["application"]["id"] = json!("app_desk2");
    doc["application"]["slug"] = json!("desk2");
    doc["pages"][0]["regions"][0]["items"][1]["lov"]["parents"][0]["column"] = json!("dept");
    doc["pages"][0]["regions"][0]["items"][3]["lov"]["query"]["statement"] =
        json!("select name from approvers");
    let saved = app.admin(Method::POST, "/api/v1/applications", doc).await;
    assert_eq!(saved.status, StatusCode::CREATED, "{}", saved.json);
    let published = app
        .admin(
            Method::POST,
            "/api/v1/applications/desk2/publish",
            Value::Null,
        )
        .await;
    assert_eq!(
        published.status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "{}",
        published.json
    );
    let paths: Vec<&str> = published.json["error"]["issues"]
        .as_array()
        .unwrap()
        .iter()
        .map(|i| i["path"].as_str().unwrap())
        .collect();
    assert_eq!(
        paths,
        [
            "/pages/0/regions[filters]/items[approver]/lov/query",
            "/pages/0/regions[filters]/items[cost_center]/lov/parents/0/column",
        ],
        "{}",
        published.json
    );
}
