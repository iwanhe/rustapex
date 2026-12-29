//! Interactive reports (E06-013, ADR-0030): column filters, shown columns and settings saved
//! per user.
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
const API: &str = "/api/v1/runtime/apps/shop";

fn definition() -> Value {
    json!({
        "schema_version": "1.0",
        "application": {
            "id": "app_shop", "name": "Shop", "slug": "shop", "version": "0.1.0",
            "security": { "authentication": true, "roles": ["CLERK", "MANAGER"] }
        },
        "datasources": { "primary": { "type": "postgres", "connection_secret": "RUSTAPEX_DB_PRIMARY" } },
        "pages": [
            { "id": "orders", "page_number": 1, "name": "Orders", "path": "/",
              "authorization": { "roles": ["CLERK", "MANAGER"] },
              "regions": [
                { "id": "order_report", "type": "interactive_report",
                  "source": { "datasource": "primary", "table": "orders", "primary_key": "id",
                              "columns": ["order_number", "customer", "amount", "ordered_on"],
                              "order_by": [{ "column": "order_number" }] } },
                { "id": "manager_report", "type": "interactive_report",
                  "authorization": { "roles": ["MANAGER"] },
                  "source": { "datasource": "primary", "table": "orders", "columns": ["order_number"] } },
                { "id": "plain_report", "type": "report",
                  "source": { "datasource": "primary", "table": "orders", "columns": ["order_number"] } }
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
            "create table orders (
                id            bigint generated always as identity primary key,
                order_number  text not null,
                customer      text,
                amount        numeric(12,2) not null,
                ordered_on    date not null,
                secret        text);
             insert into orders (order_number, customer, amount, ordered_on, secret) values
                ('SO-001', 'Ana', 100, '2026-12-01', 'x'), ('SO-002', 'Budi', 250, '2026-12-02', 'x'),
                ('SO-003', 'Citra', 900, '2026-12-03', 'x'), ('SO-004', 'Budiman', 40, '2026-12-04', 'x'),
                ('SO-005', 'Dewi', 1200, '2026-12-05', 'x');",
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
                "/api/v1/applications/shop/publish",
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
        for role in roles {
            let r = self
                .admin(
                    Method::PUT,
                    &format!("/api/v1/applications/shop/roles/{role}/users/{username}"),
                    Value::Null,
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

    async fn send_json(
        &self,
        method: Method,
        uri: &str,
        s: &Session,
        body: Option<Value>,
    ) -> Reply {
        let req = Request::builder()
            .method(method)
            .uri(uri)
            .header(header::CONTENT_TYPE, "application/json")
            .header(
                header::COOKIE,
                format!("{SESSION_COOKIE}={}", s.token.expose()),
            )
            .header("x-csrf-token", &s.csrf)
            .body(body.map_or_else(Body::empty, |b| Body::from(b.to_string())))
            .unwrap();
        self.send(req).await.0
    }

    async fn put(&self, region: &str, s: &Session, settings: Value) -> Reply {
        self.send_json(
            Method::PUT,
            &format!("{API}/regions/{region}/settings"),
            s,
            Some(json!({ "settings": settings })),
        )
        .await
    }

    async fn saved(&self, region: &str, s: Option<&Session>) -> Reply {
        self.get(&format!("{API}/regions/{region}/settings"), s)
            .await
    }
}

fn rows_url(query: &str) -> String {
    format!("{API}/regions/order_report/rows?{query}")
}

#[sqlx::test(migrator = "rustapex_db_postgres::MIGRATOR")]
async fn rows_take_column_filters_and_shown_columns(pool: PgPool) {
    let app = App::new(pool).await;
    let clerk = app.user("ana", &["CLERK"]).await;

    let r = app
        .get(
            &rows_url("filter=amount:gte:200&filter=customer:contains:i&columns=customer,order_number&total=true"),
            Some(&clerk),
        )
        .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.json);
    // Shown in the source's order; every column stays available for filters and the chooser.
    assert_eq!(r.json["columns"], json!(["order_number", "customer"]));
    assert_eq!(
        r.json["available"],
        json!(["order_number", "customer", "amount", "ordered_on"])
    );
    assert_eq!(
        r.json["rows"],
        json!([["SO-002", "Budi"], ["SO-003", "Citra"], ["SO-005", "Dewi"]])
    );

    let dated = app
        .get(
            &rows_url("filter=ordered_on:lte:2026-12-02&total=true"),
            Some(&clerk),
        )
        .await;
    assert_eq!(dated.json["total"], 2);

    // A column outside the source, a repeated one, a bad value or operator: 400.
    for bad in [
        "columns=secret",
        "columns=amount,amount",
        "filter=secret:eq:x",
        "filter=amount:gte:lots",
        "filter=amount:like:1",
    ] {
        let r = app.get(&rows_url(bad), Some(&clerk)).await;
        assert_eq!(r.status, StatusCode::BAD_REQUEST, "{bad}: {}", r.json);
    }
    let many = (0..21)
        .map(|_| "filter=amount:gte:1")
        .collect::<Vec<_>>()
        .join("&");
    let r = app.get(&rows_url(&many), Some(&clerk)).await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST);
}

#[sqlx::test(migrator = "rustapex_db_postgres::MIGRATOR")]
async fn settings_are_saved_per_user_and_reset(pool: PgPool) {
    let app = App::new(pool).await;
    let ana = app.user("ana", &["CLERK"]).await;
    let budi = app.user("budi", &["CLERK"]).await;

    let none = app.saved("order_report", Some(&ana)).await;
    assert_eq!(none.status, StatusCode::OK, "{}", none.json);
    assert!(none.json["settings"].is_null());

    let settings = json!({
        "q": "  i ",
        "sort": "-amount",
        "filters": [{ "column": "amount", "op": "gte", "value": "200" }],
        "columns": ["order_number", "amount"]
    });
    let saved = app.put("order_report", &ana, settings).await;
    assert_eq!(saved.status, StatusCode::OK, "{}", saved.json);
    // The search text is trimmed.
    assert_eq!(saved.json["settings"]["q"], "i");

    let read = app.saved("order_report", Some(&ana)).await;
    assert_eq!(
        read.json["settings"],
        json!({
            "q": "i",
            "sort": "-amount",
            "filters": [{ "column": "amount", "op": "gte", "value": "200" }],
            "columns": ["order_number", "amount"]
        })
    );
    // Another user has their own (none), and saving again replaces.
    assert!(app.saved("order_report", Some(&budi)).await.json["settings"].is_null());
    let again = app
        .put("order_report", &ana, json!({ "sort": "customer" }))
        .await;
    assert_eq!(again.status, StatusCode::OK, "{}", again.json);
    assert_eq!(
        app.saved("order_report", Some(&ana)).await.json["settings"],
        json!({ "sort": "customer" })
    );
    let count: i64 = sqlx::query_scalar("select count(*) from report_settings")
        .fetch_one(&app.pool)
        .await
        .unwrap();
    assert_eq!(count, 1);

    let reset = app
        .send_json(
            Method::DELETE,
            &format!("{API}/regions/order_report/settings"),
            &ana,
            None,
        )
        .await;
    assert_eq!(reset.status, StatusCode::NO_CONTENT);
    assert!(app.saved("order_report", Some(&ana)).await.json["settings"].is_null());
}

#[sqlx::test(migrator = "rustapex_db_postgres::MIGRATOR")]
async fn settings_the_report_refuses_are_not_saved(pool: PgPool) {
    let app = App::new(pool).await;
    let ana = app.user("ana", &["CLERK"]).await;
    for bad in [
        json!({ "columns": ["secret"] }),
        json!({ "sort": "secret" }),
        json!({ "filters": [{ "column": "secret", "op": "eq", "value": "x" }] }),
        json!({ "filters": [{ "column": "amount", "op": "gte", "value": "lots" }] }),
        json!({ "filters": [{ "column": "amount", "op": "between", "value": "1" }] }),
        json!({ "q": "x".repeat(201) }),
        json!({ "page_size": 1000 }),
        json!({ "columns": ["amount", "amount"] }),
    ] {
        let r = app.put("order_report", &ana, bad.clone()).await;
        assert_eq!(r.status, StatusCode::BAD_REQUEST, "{bad}: {}", r.json);
    }
    let count: i64 = sqlx::query_scalar("select count(*) from report_settings")
        .fetch_one(&app.pool)
        .await
        .unwrap();
    assert_eq!(count, 0);
}

#[sqlx::test(migrator = "rustapex_db_postgres::MIGRATOR")]
async fn settings_need_a_session_csrf_and_access_to_the_region(pool: PgPool) {
    let app = App::new(pool).await;
    let ana = app.user("ana", &["CLERK"]).await;
    let outsider = app.user("eko", &[]).await;
    let ok = json!({ "sort": "customer" });

    // Anonymous viewers of a protected application: 401; no settings are read or written.
    assert_eq!(
        app.saved("order_report", None).await.status,
        StatusCode::UNAUTHORIZED
    );
    // A region the viewer may not see, a page they may not open: 403.
    assert_eq!(
        app.put("manager_report", &ana, ok.clone()).await.status,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        app.saved("manager_report", Some(&ana)).await.status,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        app.put("order_report", &outsider, ok.clone()).await.status,
        StatusCode::FORBIDDEN
    );
    // A plain report and an unknown region have no settings.
    assert_eq!(
        app.put("plain_report", &ana, ok.clone()).await.status,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        app.saved("nope", Some(&ana)).await.status,
        StatusCode::NOT_FOUND
    );
    // Without the session's CSRF token the change is refused.
    let forged = Session {
        token: SessionToken::from_client(ana.token.expose()).unwrap(),
        csrf: "not-the-token".to_owned(),
    };
    assert_eq!(
        app.put("order_report", &forged, ok.clone()).await.status,
        StatusCode::FORBIDDEN
    );
    let count: i64 = sqlx::query_scalar("select count(*) from report_settings")
        .fetch_one(&app.pool)
        .await
        .unwrap();
    assert_eq!(count, 0);
}
