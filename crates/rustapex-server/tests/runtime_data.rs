//! Runtime data for regions and items (Phase 1 Session 7): table LOVs (E06-012), report rows
//! with search and row links (E06-009), form create/update/delete through the page (E06-008)
//! and the page access check the web app uses for real status codes (E04-009).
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
            "settings": { "locale": "id-ID" },
            "security": { "authentication": true, "roles": ["CLERK", "MANAGER"] }
        },
        "datasources": { "primary": { "type": "postgres", "connection_secret": "RUSTAPEX_DB_PRIMARY" } },
        "pages": [
            { "id": "orders", "page_number": 1, "name": "Orders", "path": "/",
              "authorization": { "roles": ["CLERK", "MANAGER"] },
              "regions": [
                { "id": "order_report", "type": "interactive_report",
                  "source": { "datasource": "primary", "table": "orders", "primary_key": "id",
                              "columns": ["order_number", "customer", "department_id"],
                              "order_by": [{ "column": "order_number" }], "page_size": 2 },
                  "row_link": { "page": "order_edit" } },
                { "id": "manager_report", "type": "report",
                  "authorization": { "roles": ["MANAGER"] },
                  "source": { "datasource": "primary", "table": "orders", "columns": ["order_number"] } }
              ] },
            { "id": "order_edit", "page_number": 2, "name": "Order", "path": "/edit",
              "authorization": { "roles": ["CLERK", "MANAGER"] },
              "regions": [
                { "id": "order_form", "type": "form",
                  "source": { "datasource": "primary", "table": "orders", "primary_key": "id" },
                  "items": [
                    { "name": "order_number", "type": "text", "source": "order_number", "required": true },
                    { "name": "customer", "type": "text", "source": "customer" },
                    { "name": "department_id", "type": "lov", "label": "Departemen", "source": "department_id",
                      "required": true,
                      "lov": { "datasource": "primary", "table": "departments",
                               "value_column": "id", "label_column": "name" } },
                    { "name": "approver_id", "type": "select", "source": "approver_id",
                      "authorization": { "roles": ["MANAGER"] },
                      "lov": { "datasource": "primary", "table": "departments",
                               "value_column": "id", "label_column": "name" } },
                    { "name": "channel", "type": "select", "source": "channel",
                      "lov": { "static": [ { "value": "WEB", "label": "Web" }, { "value": "SHOP", "label": "Shop" } ] } }
                  ],
                  "buttons": [
                    { "name": "SAVE", "action": "save" },
                    { "name": "DELETE", "action": "delete", "target_page": "orders" }
                  ] }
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
            "create table departments (id bigint primary key, name text not null);
             insert into departments
             select g, 'Department ' || lpad(g::text, 3, '0') from generate_series(1, 150) g;
             create table orders (
                id            bigint generated always as identity primary key,
                order_number  text not null,
                customer      text,
                department_id bigint not null references departments(id),
                approver_id   bigint references departments(id),
                channel       text);
             insert into orders (order_number, customer, department_id) values
                ('SO-001', 'Ana', 1), ('SO-002', 'Budi', 2), ('SO-003', 'Citra', 3),
                ('SO-004', 'Budiman', 140), ('SO-005', '50% off', 5);",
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

    async fn submit(&self, s: &Session, button: &str, items: Value) -> Reply {
        let req = Request::post(format!("{API}/page/submit"))
            .header(header::CONTENT_TYPE, "application/json")
            .header(
                header::COOKIE,
                format!("{SESSION_COOKIE}={}", s.token.expose()),
            )
            .header("x-csrf-token", &s.csrf)
            .body(Body::from(
                json!({ "path": "/edit", "button": button, "items": items }).to_string(),
            ))
            .unwrap();
        self.send(req).await.0
    }

    async fn orders(&self) -> Vec<(i64, String, i64, Option<String>)> {
        sqlx::query_as("select id, order_number, department_id, channel from orders order by id")
            .fetch_all(&self.pool)
            .await
            .unwrap()
    }
}

fn labels(v: &Value) -> Vec<&str> {
    v["entries"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["label"].as_str().unwrap())
        .collect()
}

#[sqlx::test(migrator = "rustapex_db_postgres::MIGRATOR")]
async fn page_state_carries_table_lov_entries_with_the_current_label(pool: PgPool) {
    let app = App::new(pool).await;
    let clerk = app.user("ana", &["CLERK"]).await;

    let fresh = app
        .get(&format!("{API}/page/state?path=/edit"), Some(&clerk))
        .await;
    assert_eq!(fresh.status, StatusCode::OK, "{}", fresh.json);
    let lov = &fresh.json["lovs"]["P2_DEPARTMENT_ID"];
    assert_eq!(lov["entries"].as_array().unwrap().len(), 100);
    assert_eq!(lov["has_more"], true);
    assert_eq!(
        lov["entries"][0],
        json!({ "value": 1, "label": "Department 001" })
    );
    assert!(
        fresh.json["lovs"].get("P2_APPROVER_ID").is_none(),
        "lists of items the viewer may not see are not sent"
    );
    assert!(
        fresh.json["lovs"].get("P2_CHANNEL").is_none(),
        "static lists are in the page metadata"
    );

    // Record 4 points at department 140, beyond the first 100 entries: its label is added.
    let bound = app
        .get(&format!("{API}/page/state?path=/edit&key=4"), Some(&clerk))
        .await;
    assert_eq!(bound.status, StatusCode::OK, "{}", bound.json);
    let entries = bound.json["lovs"]["P2_DEPARTMENT_ID"]["entries"]
        .as_array()
        .unwrap();
    assert_eq!(entries.len(), 101);
    assert_eq!(
        entries[100],
        json!({ "value": 140, "label": "Department 140" })
    );
}

#[sqlx::test(migrator = "rustapex_db_postgres::MIGRATOR")]
async fn lov_endpoint_searches_and_respects_item_authorization(pool: PgPool) {
    let app = App::new(pool).await;
    let clerk = app.user("ana", &["CLERK"]).await;
    let manager = app.user("maya", &["MANAGER"]).await;
    let lov = |item: &str, extra: &str| format!("{API}/page/lov?path=/edit&item={item}{extra}");

    let found = app
        .get(&lov("P2_DEPARTMENT_ID", "&search=ment%2014"), Some(&clerk))
        .await;
    assert_eq!(found.status, StatusCode::OK, "{}", found.json);
    assert_eq!(found.json["has_more"], false);
    // Department 140..149; "Department 014" does not contain "ment 14".
    assert_eq!(labels(&found.json).len(), 10);
    assert!(
        labels(&found.json)
            .iter()
            .all(|l| l.starts_with("Department 14"))
    );

    let limited = app
        .get(&lov("P2_DEPARTMENT_ID", "&limit=5"), Some(&clerk))
        .await;
    assert_eq!(labels(&limited.json).len(), 5);
    assert_eq!(limited.json["has_more"], true);

    let wildcard = app
        .get(&lov("P2_DEPARTMENT_ID", "&search=%25"), Some(&clerk))
        .await;
    assert!(labels(&wildcard.json).is_empty(), "`%` is literal");

    let statics = app
        .get(&lov("P2_CHANNEL", "&search=we"), Some(&clerk))
        .await;
    assert_eq!(statics.status, StatusCode::OK, "{}", statics.json);
    assert_eq!(labels(&statics.json), ["Web"]);

    // The approver list belongs to an item only managers see.
    let hidden = app.get(&lov("P2_APPROVER_ID", ""), Some(&clerk)).await;
    assert_eq!(hidden.status, StatusCode::FORBIDDEN);
    let allowed = app.get(&lov("P2_APPROVER_ID", ""), Some(&manager)).await;
    assert_eq!(allowed.status, StatusCode::OK, "{}", allowed.json);

    let anonymous = app.get(&lov("P2_DEPARTMENT_ID", ""), None).await;
    assert_eq!(anonymous.status, StatusCode::UNAUTHORIZED);
    let unknown = app.get(&lov("P2_NOPE", ""), Some(&clerk)).await;
    assert_eq!(unknown.status, StatusCode::NOT_FOUND);
    let no_list = app.get(&lov("P2_CUSTOMER", ""), Some(&clerk)).await;
    assert_eq!(no_list.status, StatusCode::BAD_REQUEST);
    let too_long = app
        .get(
            &lov("P2_DEPARTMENT_ID", &format!("&search={}", "x".repeat(201))),
            Some(&clerk),
        )
        .await;
    assert_eq!(too_long.status, StatusCode::BAD_REQUEST);
}

#[sqlx::test(migrator = "rustapex_db_postgres::MIGRATOR")]
async fn submitted_values_must_be_in_the_list(pool: PgPool) {
    let app = App::new(pool).await;
    let clerk = app.user("ana", &["CLERK"]).await;
    app.get(&format!("{API}/page/state?path=/edit"), Some(&clerk))
        .await;

    for (department, channel, bad) in [
        (json!("999"), json!("WEB"), "P2_DEPARTMENT_ID"),
        (json!("12 or 1=1"), json!("WEB"), "P2_DEPARTMENT_ID"),
        (json!("12"), json!("FAX"), "P2_CHANNEL"),
    ] {
        let refused = app
            .submit(
                &clerk,
                "SAVE",
                json!({ "P2_ORDER_NUMBER": "SO-100", "P2_DEPARTMENT_ID": department, "P2_CHANNEL": channel }),
            )
            .await;
        assert_eq!(
            refused.status,
            StatusCode::UNPROCESSABLE_ENTITY,
            "{}",
            refused.json
        );
        let items = refused.json["error"]["items"].as_array().unwrap();
        assert_eq!(items.len(), 1, "{}", refused.json);
        assert_eq!(items[0]["item"], bad);
        assert_eq!(items[0]["validation"], "lov");
    }
    assert_eq!(
        app.orders().await.len(),
        5,
        "nothing is written when a value is not in the list"
    );
    let message = app
        .submit(
            &clerk,
            "SAVE",
            json!({ "P2_ORDER_NUMBER": "SO-100", "P2_DEPARTMENT_ID": "999" }),
        )
        .await;
    assert_eq!(
        message.json["error"]["items"][0]["message"],
        "Departemen harus dipilih dari daftar."
    );

    // Required still comes first for an empty value.
    let empty = app
        .submit(
            &clerk,
            "SAVE",
            json!({ "P2_ORDER_NUMBER": "SO-100", "P2_DEPARTMENT_ID": "" }),
        )
        .await;
    assert_eq!(
        empty.json["error"]["items"][0]["validation"],
        "department_id_required"
    );

    let saved = app
        .submit(
            &clerk,
            "SAVE",
            json!({ "P2_ORDER_NUMBER": "SO-100", "P2_DEPARTMENT_ID": "120", "P2_CHANNEL": "SHOP" }),
        )
        .await;
    assert_eq!(saved.status, StatusCode::OK, "{}", saved.json);
    let last = app.orders().await.pop().unwrap();
    assert_eq!(
        (last.1.as_str(), last.2, last.3.as_deref()),
        ("SO-100", 120, Some("SHOP"))
    );
}

#[sqlx::test(migrator = "rustapex_db_postgres::MIGRATOR")]
async fn a_record_is_created_updated_and_deleted_through_its_form(pool: PgPool) {
    let app = App::new(pool).await;
    let clerk = app.user("ana", &["CLERK"]).await;

    // Create: a new binding, then save.
    app.get(&format!("{API}/page/state?path=/edit"), Some(&clerk))
        .await;
    let created = app
        .submit(
            &clerk,
            "SAVE",
            json!({ "P2_ORDER_NUMBER": "SO-200", "P2_DEPARTMENT_ID": "7" }),
        )
        .await;
    assert_eq!(created.status, StatusCode::OK, "{}", created.json);
    assert_eq!(created.json["operation"], "create");
    let key = created.json["key"].as_str().unwrap().to_owned();
    assert_eq!(key, "6");

    // Update: open the record by key, change one item.
    let opened = app
        .get(
            &format!("{API}/page/state?path=/edit&key={key}"),
            Some(&clerk),
        )
        .await;
    assert_eq!(opened.json["items"]["P2_ORDER_NUMBER"], "SO-200");
    let updated = app
        .submit(
            &clerk,
            "SAVE",
            json!({ "P2_ORDER_NUMBER": "SO-200", "P2_CUSTOMER": "Dewi", "P2_DEPARTMENT_ID": "7" }),
        )
        .await;
    assert_eq!(updated.status, StatusCode::OK, "{}", updated.json);
    assert_eq!(updated.json["operation"], "update");
    let customer: Option<String> = sqlx::query_scalar("select customer from orders where id = 6")
        .fetch_one(&app.pool)
        .await
        .unwrap();
    assert_eq!(customer.as_deref(), Some("Dewi"));

    // Delete: the bound record goes, and the button's target page is returned.
    let deleted = app.submit(&clerk, "DELETE", json!({})).await;
    assert_eq!(deleted.status, StatusCode::OK, "{}", deleted.json);
    assert_eq!(deleted.json["operation"], "delete");
    assert_eq!(deleted.json["redirect"], "/");
    assert_eq!(app.orders().await.len(), 5);
    // The binding is gone: a second delete has no record.
    let again = app.submit(&clerk, "DELETE", json!({})).await;
    assert_eq!(again.status, StatusCode::BAD_REQUEST);

    let actions: Vec<String> = sqlx::query_scalar(
        "select action from audit_logs where object_type = 'record' order by created_at, id",
    )
    .fetch_all(&app.pool)
    .await
    .unwrap();
    assert_eq!(actions, ["create", "update", "delete"]);
}

#[sqlx::test(migrator = "rustapex_db_postgres::MIGRATOR")]
async fn report_rows_search_and_carry_row_keys(pool: PgPool) {
    let app = App::new(pool).await;
    let clerk = app.user("ana", &["CLERK"]).await;
    let rows = |query: &str| format!("{API}/regions/order_report/rows?{query}");

    let first = app.get(&rows("total=true"), Some(&clerk)).await;
    assert_eq!(first.status, StatusCode::OK, "{}", first.json);
    assert_eq!(
        first.json["rows"],
        json!([["SO-001", "Ana", 1], ["SO-002", "Budi", 2]])
    );
    assert_eq!(first.json["keys"], json!(["1", "2"]));
    assert_eq!(
        (
            first.json["total"].as_i64(),
            first.json["has_more"].as_bool()
        ),
        (Some(5), Some(true))
    );

    let second = app.get(&rows("page=3"), Some(&clerk)).await;
    assert_eq!(second.json["rows"], json!([["SO-005", "50% off", 5]]));
    assert_eq!(second.json["has_more"], false);

    let sorted = app
        .get(&rows("sort=-customer&page_size=1"), Some(&clerk))
        .await;
    assert_eq!(sorted.json["rows"][0][1], "Citra");

    // `q` searches every returned column, case-insensitively and literally.
    let budi = app.get(&rows("q=BUDI&total=true"), Some(&clerk)).await;
    assert_eq!(budi.json["total"], 2);
    assert_eq!(budi.json["keys"], json!(["2", "4"]));
    let percent = app.get(&rows("q=%25&total=true"), Some(&clerk)).await;
    assert_eq!(percent.json["total"], 1);
    let number = app.get(&rows("q=140&total=true"), Some(&clerk)).await;
    assert_eq!(number.json["keys"], json!(["4"]));
    let too_long = app
        .get(&rows(&format!("q={}", "x".repeat(201))), Some(&clerk))
        .await;
    assert_eq!(too_long.status, StatusCode::BAD_REQUEST);

    // A report without a row link gets no keys.
    let manager = app.user("maya", &["MANAGER"]).await;
    let plain = app
        .get(
            &format!("{API}/regions/manager_report/rows"),
            Some(&manager),
        )
        .await;
    assert_eq!(plain.status, StatusCode::OK, "{}", plain.json);
    assert!(plain.json["keys"].is_null());
}

#[sqlx::test(migrator = "rustapex_db_postgres::MIGRATOR")]
async fn reports_send_no_rows_to_unauthorized_viewers(pool: PgPool) {
    let app = App::new(pool).await;
    let clerk = app.user("ana", &["CLERK"]).await;
    let outsider = app.user("eko", &[]).await;
    let rows = |id: &str| format!("{API}/regions/{id}/rows");

    let denied = app.get(&rows("manager_report"), Some(&clerk)).await;
    assert_eq!(denied.status, StatusCode::FORBIDDEN);
    assert!(denied.json.get("rows").is_none());
    let page_denied = app.get(&rows("order_report"), Some(&outsider)).await;
    assert_eq!(page_denied.status, StatusCode::FORBIDDEN);
    assert!(page_denied.json.get("rows").is_none());
    let anonymous = app.get(&rows("order_report"), None).await;
    assert_eq!(anonymous.status, StatusCode::UNAUTHORIZED);
    assert!(anonymous.json.get("rows").is_none());

    let audited: i64 =
        sqlx::query_scalar("select count(*) from audit_logs where action = 'access_denied'")
            .fetch_one(&app.pool)
            .await
            .unwrap();
    // Every 401 and 403 is audited, the anonymous one included.
    assert_eq!(audited, 3);
}

#[sqlx::test(migrator = "rustapex_db_postgres::MIGRATOR")]
async fn page_access_answers_the_status_the_page_would_have(pool: PgPool) {
    let app = App::new(pool).await;
    let clerk = app.user("ana", &["CLERK"]).await;
    let outsider = app.user("eko", &[]).await;

    let ok = app
        .get(&format!("{API}/access?path=/edit"), Some(&clerk))
        .await;
    assert_eq!(ok.status, StatusCode::NO_CONTENT);
    let home = app.get(&format!("{API}/access"), Some(&clerk)).await;
    assert_eq!(home.status, StatusCode::NO_CONTENT);

    let anonymous = app.get(&format!("{API}/access?path=/edit"), None).await;
    assert_eq!(anonymous.status, StatusCode::UNAUTHORIZED);
    assert_eq!(anonymous.json["error"]["code"], "authentication_required");
    let forbidden = app
        .get(&format!("{API}/access?path=/edit"), Some(&outsider))
        .await;
    assert_eq!(forbidden.status, StatusCode::FORBIDDEN);
    let no_page = app
        .get(&format!("{API}/access?path=/nope"), Some(&clerk))
        .await;
    assert_eq!(no_page.status, StatusCode::NOT_FOUND);
    let no_app = app
        .get("/api/v1/runtime/apps/unknown/access?path=/", Some(&clerk))
        .await;
    assert_eq!(no_app.status, StatusCode::NOT_FOUND);
}
