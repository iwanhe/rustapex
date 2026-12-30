//! Dashboards and layout regions at run time (Phase 4 Session 26, ADR-0038): chart, KPI and
//! cards regions read their rows like reports, under the viewer's row policies; a chart reads
//! its first `max_points` rows and a KPI one row whatever the request asks; regions inside tabs
//! and modals keep their authorization.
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
const API: &str = "/api/v1/runtime/apps/dash";

fn builder(select: Value, group_by: Value, aggregates: Value) -> Value {
    json!({ "datasource": "primary", "query": {
        "type": "query_builder", "source": { "table": "requests" },
        "select": select, "group_by": group_by, "aggregates": aggregates } })
}

fn definition() -> Value {
    let mut by_department = builder(
        json!(["department"]),
        json!(["department"]),
        json!([ { "function": "count", "as": "requests" },
                { "function": "sum", "column": "amount", "as": "total" } ]),
    );
    by_department["order_by"] = json!([ { "column": "department" } ]);
    let mut top = builder(
        json!(["request_number", "amount"]),
        json!(["request_number", "amount"]),
        json!([]),
    );
    top["order_by"] = json!([ { "column": "amount", "direction": "desc" } ]);
    json!({
        "schema_version": "1.6",
        "application": {
            "id": "app_dash", "name": "Dash", "slug": "dash", "version": "0.1.0",
            "settings": { "theme": "ocean" },
            "security": { "authentication": true, "roles": ["CLERK", "MANAGER"] }
        },
        "datasources": { "primary": { "type": "postgres", "connection_secret": "RUSTAPEX_DB_PRIMARY" } },
        "themes": [ { "id": "ocean", "name": "Ocean",
            "colors": { "primary": "#0b5394", "on_primary": "#ffffff", "background": "#f4f8fb",
                        "surface": "#ffffff", "text": "#10202f", "muted": "#4a5a6a",
                        "border": "#c7d3de", "danger": "#b3261e" } } ],
        "row_policies": [ { "id": "own_requests", "datasource": "primary", "table": "requests",
                            "bypass_roles": ["MANAGER"],
                            "conditions": [ { "column": "requested_by", "username": true } ] } ],
        "pages": [
            { "id": "dashboard", "page_number": 30, "name": "Dashboard", "path": "/",
              "authorization": { "roles": ["CLERK", "MANAGER"] },
              "regions": [
                { "id": "by_department", "type": "chart", "title": "By department",
                  "source": by_department,
                  "chart": { "type": "bar", "label_column": "department",
                             "value_columns": ["requests", "total"] } },
                { "id": "top", "type": "chart", "title": "Largest",
                  "source": top,
                  "chart": { "type": "line", "label_column": "request_number",
                             "value_columns": ["amount"], "max_points": 2 } },
                { "id": "tabs", "type": "tabs", "regions": [
                    { "id": "recent", "type": "cards", "title": "Recent",
                      "source": { "datasource": "primary", "table": "requests",
                                  "columns": ["request_number", "department", "amount"],
                                  "order_by": [ { "column": "request_number" } ] },
                      "cards": { "title_column": "request_number", "badge_column": "department",
                                 "meta_columns": ["amount"] } },
                    { "id": "managers", "type": "kpi", "title": "All requests",
                      "authorization": { "roles": ["MANAGER"] },
                      "source": builder(json!([]), json!([]),
                          json!([ { "function": "count", "as": "requests" } ])),
                      "kpi": { "value_column": "requests" } }
                ] },
                { "id": "about", "type": "modal", "title": "Totals",
                  "regions": [
                    { "id": "total", "type": "kpi", "title": "My total",
                      "source": builder(json!([]), json!([]),
                          json!([ { "function": "sum", "column": "amount", "as": "total" } ])),
                      "kpi": { "value_column": "total", "format_mask": "999G990D00" } } ] }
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
            "create table requests (
                id bigint primary key, request_number text not null, department text not null,
                amount numeric(18,2) not null, requested_by text not null);
             insert into requests values
                (1, 'PR-001', 'FIN', 100, 'ana'), (2, 'PR-002', 'IT', 200, 'ana'),
                (3, 'PR-003', 'FIN', 300, 'ana'), (4, 'PR-004', 'FIN', 400, 'budi'),
                (5, 'PR-005', 'OPS', 50, 'budi');",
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
                "/api/v1/applications/dash/publish",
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

    async fn user(&self, username: &str, role: &str) -> Session {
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
                &format!("/api/v1/applications/dash/roles/{role}/users/{username}"),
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
        Session { token }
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

    async fn rows(&self, region: &str, query: &str, session: &Session) -> Reply {
        self.get(
            &format!("{API}/regions/{region}/rows{query}"),
            Some(session),
        )
        .await
    }
}

fn table(reply: &Reply) -> Vec<String> {
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.json);
    reply.json["rows"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| {
            row.as_array()
                .unwrap()
                .iter()
                .map(|v| v.as_str().map_or_else(|| v.to_string(), str::to_owned))
                .collect::<Vec<_>>()
                .join("|")
        })
        .collect()
}

#[sqlx::test(migrator = "rustapex_db_postgres::MIGRATOR")]
async fn charts_aggregate_the_viewers_rows_only(pool: PgPool) {
    let app = App::new(pool).await;
    let ana = app.user("ana", "CLERK").await;
    let boss = app.user("boss", "MANAGER").await;
    assert_eq!(
        table(&app.rows("by_department", "", &ana).await),
        ["FIN|2|400.00", "IT|1|200.00"]
    );
    assert_eq!(
        table(&app.rows("by_department", "", &boss).await),
        ["FIN|3|800.00", "IT|1|200.00", "OPS|1|50.00"]
    );
}

#[sqlx::test(migrator = "rustapex_db_postgres::MIGRATOR")]
async fn charts_and_kpis_read_a_fixed_slice_whatever_the_request_asks(pool: PgPool) {
    let app = App::new(pool).await;
    let boss = app.user("boss", "MANAGER").await;
    // `max_points: 2`, in the source's order; page, size, filters and sort are ignored.
    let asked = "?page=2&page_size=1000&sort=request_number&filter=amount:gte:0&q=PR&total=true";
    let top = app.rows("top", asked, &boss).await;
    assert_eq!(table(&top), ["PR-004|400.00", "PR-003|300.00"]);
    assert_eq!(top.json["page_size"], 2);
    assert_eq!(top.json["total"], Value::Null);
    let kpi = app.rows("total", "?page_size=50", &boss).await;
    assert_eq!(table(&kpi), ["1050.00"]);
    assert_eq!(kpi.json["page_size"], 1);
}

#[sqlx::test(migrator = "rustapex_db_postgres::MIGRATOR")]
async fn regions_in_tabs_and_modals_keep_paging_and_authorization(pool: PgPool) {
    let app = App::new(pool).await;
    let ana = app.user("ana", "CLERK").await;
    let boss = app.user("boss", "MANAGER").await;
    // Cards page like a report, under the viewer's row policy.
    let cards = app.rows("recent", "?page_size=2", &ana).await;
    assert_eq!(table(&cards), ["PR-001|FIN|100.00", "PR-002|IT|200.00"]);
    assert_eq!(cards.json["has_more"], true);
    // A region only managers may see stays hidden inside the tabs.
    assert_eq!(
        app.rows("managers", "", &ana).await.status,
        StatusCode::FORBIDDEN
    );
    assert_eq!(table(&app.rows("managers", "", &boss).await), ["5"]);
    // A KPI inside a modal reads the viewer's rows.
    assert_eq!(table(&app.rows("total", "", &ana).await), ["600.00"]);
    // Tabs and modals hold regions and read no rows.
    for region in ["tabs", "about"] {
        assert_eq!(
            app.rows(region, "", &ana).await.status,
            StatusCode::NOT_FOUND
        );
    }
    // Anonymous viewers are refused.
    let anon = app
        .get(&format!("{API}/regions/by_department/rows"), None)
        .await;
    assert_eq!(anon.status, StatusCode::UNAUTHORIZED, "{}", anon.json);
}

#[sqlx::test(migrator = "rustapex_db_postgres::MIGRATOR")]
async fn the_runtime_definition_carries_the_chosen_theme(pool: PgPool) {
    let app = App::new(pool).await;
    let ana = app.user("ana", "CLERK").await;
    let page = app.get(&format!("{API}/page?path=/"), Some(&ana)).await;
    assert_eq!(page.status, StatusCode::OK, "{}", page.json);
    let text = page.json.to_string();
    assert!(text.contains("#0b5394"), "theme tokens missing: {text}");
}
