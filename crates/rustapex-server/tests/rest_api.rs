//! Generated REST API with OpenAPI (E11-001, ADR-0031): authentication by API token or session,
//! application roles, row policies, writable columns, and a valid OpenAPI 3.1 document.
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
const API: &str = "/api/v1/rest/shop";
const OAS_31: &str = include_str!("fixtures/openapi-3.1.schema.json");

fn definition() -> Value {
    json!({
        "schema_version": "1.4",
        "application": {
            "id": "app_shop", "name": "Shop", "slug": "shop", "version": "0.2.0",
            // A public application: the REST API still needs a caller.
            "security": { "authentication": false, "roles": ["USER", "CLERK"] }
        },
        "datasources": { "primary": { "type": "postgres", "connection_secret": "RUSTAPEX_DB_PRIMARY" } },
        "pages": [ { "id": "home", "page_number": 1, "name": "Home", "path": "/" } ],
        "row_policies": [ {
            "id": "own_orders", "datasource": "primary", "table": "orders",
            "bypass_roles": ["CLERK"],
            "conditions": [ { "column": "owner", "username": true } ]
        } ],
        "rest_api": { "resources": [
            { "name": "orders", "description": "Sales orders",
              "source": { "datasource": "primary", "table": "orders", "primary_key": "id",
                          "columns": ["id", "order_number", "customer", "amount", "paid", "owner",
                                      "created_at", "total_cents"],
                          "order_by": [{ "column": "order_number" }] },
              "operations": ["list", "get", "create", "update", "delete"],
              "read_only_columns": ["created_at"],
              "authorization": { "roles": ["USER", "CLERK"] },
              "write_authorization": { "roles": ["CLERK"] } },
            { "name": "departments",
              "source": { "datasource": "primary", "table": "departments", "primary_key": "id",
                          "columns": ["id", "name"] },
              "operations": ["list"],
              "authorization": { "roles": ["CLERK"] } }
        ],
        "endpoints": [
            { "name": "orders_by_customer", "version": 1, "deprecated": true,
              "source": { "datasource": "primary",
                          "query": { "type": "sql", "dialect": "postgres",
                                     "statement": "select order_number, amount from orders where customer = :customer" },
                          "primary_key": "order_number" },
              "parameters": [ { "name": "customer", "type": "string", "required": true } ],
              "authorization": { "roles": ["USER", "CLERK"] } },
            { "name": "orders_by_customer", "version": 2, "description": "Orders of a customer",
              "source": { "datasource": "primary",
                          "query": { "type": "sql", "dialect": "postgres",
                                     "statement": "select order_number, customer, amount, paid from orders where (:customer::text is null or customer ilike :customer) and (:min_amount::numeric is null or amount >= :min_amount) and (:paid::boolean is null or paid = :paid) and owner <> :APP_USER || 'x'" },
                          "primary_key": "order_number",
                          "order_by": [{ "column": "order_number" }] },
              "parameters": [
                  { "name": "customer", "type": "string", "description": "Pattern (ILIKE)" },
                  { "name": "min_amount", "type": "number" },
                  { "name": "paid", "type": "boolean" }
              ],
              "authorization": { "roles": ["USER", "CLERK"] } },
            { "name": "big_orders", "version": 1,
              "source": { "datasource": "primary",
                          "query": { "type": "query_builder", "source": { "table": "orders" },
                                     "select": ["order_number", "amount"],
                                     "filters": [ { "column": "amount", "operator": "greater_than_or_equal", "bind": "at_least" } ] } },
              "parameters": [ { "name": "at_least", "type": "integer", "required": true } ],
              "authorization": { "roles": ["CLERK"] } }
        ] }
    })
}

struct Reply {
    status: StatusCode,
    json: Value,
    location: Option<String>,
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
             insert into departments values (1, 'Sales'), (2, 'Finance');
             create table orders (
                id            bigint generated always as identity primary key,
                order_number  text not null unique,
                customer      text,
                amount        numeric(12,2) not null,
                paid          boolean not null default false,
                owner         text not null,
                created_at    timestamptz not null default now(),
                total_cents   bigint generated always as ((amount * 100)::bigint) stored,
                secret        text);
             insert into orders (order_number, customer, amount, owner, secret) values
                ('SO-001', 'Ana', 100, 'umar', 'x'), ('SO-002', 'Budi', 250.50, 'carla', 'x'),
                ('SO-003', 'Citra', 900, 'umar', 'x');",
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
        (
            Reply {
                status,
                json,
                location: None,
            },
            headers,
        )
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

    async fn call(&self, method: Method, uri: &str, auth: Auth<'_>, body: Option<Value>) -> Reply {
        let mut req = Request::builder().method(method).uri(uri);
        match auth {
            Auth::None => {}
            Auth::Token(t) => req = req.header(header::AUTHORIZATION, format!("Bearer {t}")),
            Auth::Session(s, csrf) => {
                req = req.header(
                    header::COOKIE,
                    format!("{SESSION_COOKIE}={}", s.token.expose()),
                );
                if csrf {
                    req = req.header("x-csrf-token", &s.csrf);
                }
            }
        }
        let body = match body {
            Some(b) => {
                req = req.header(header::CONTENT_TYPE, "application/json");
                Body::from(b.to_string())
            }
            None => Body::empty(),
        };
        let (reply, headers) = self.send(req.body(body).unwrap()).await;
        Reply {
            location: headers
                .get(header::LOCATION)
                .map(|v| v.to_str().unwrap().to_owned()),
            ..reply
        }
    }

    /// An API token for `username` with `scopes`.
    async fn token(&self, username: &str, scopes: &[&str]) -> String {
        let id: uuid::Uuid =
            sqlx::query_scalar("select id from platform_users where username = $1")
                .bind(username)
                .fetch_one(&self.pool)
                .await
                .unwrap();
        let value = common::new_token();
        common::add_token(&self.pool, id, &value, scopes, None).await;
        value
    }
}

enum Auth<'a> {
    None,
    Token(&'a str),
    Session(&'a Session, bool),
}

fn orders(rows: &Value) -> Vec<&str> {
    rows["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["order_number"].as_str().unwrap())
        .collect()
}

#[sqlx::test(migrator = "rustapex_db_postgres::MIGRATOR")]
async fn the_openapi_document_is_valid_and_describes_the_resources(pool: PgPool) {
    let app = App::new(pool).await;
    app.user("carla", &["CLERK"]).await;
    let token = app.token("carla", &["data:api"]).await;

    let r = app
        .call(
            Method::GET,
            &format!("{API}/openapi.json"),
            Auth::Token(&token),
            None,
        )
        .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.json);
    let schema: Value = serde_json::from_str(OAS_31).unwrap();
    let validator = jsonschema::draft202012::new(&schema).unwrap();
    let errors: Vec<String> = validator
        .iter_errors(&r.json)
        .map(|e| format!("{e} at {}", e.instance_path()))
        .collect();
    assert!(errors.is_empty(), "{errors:#?}");

    let doc = &r.json;
    assert_eq!(doc["openapi"], "3.1.0");
    assert_eq!(doc["info"]["title"], "Shop REST API");
    assert_eq!(doc["servers"][0]["url"], "/api/v1/rest/shop");
    let orders = &doc["paths"]["/orders"];
    assert!(orders["get"].is_object() && orders["post"].is_object());
    let one = &doc["paths"]["/orders/{key}"];
    assert!(one["get"].is_object() && one["patch"].is_object() && one["delete"].is_object());
    assert_eq!(one["get"]["parameters"][0]["schema"]["type"], "integer");
    // `departments` only lists.
    assert!(doc["paths"]["/departments"]["post"].is_null());
    assert!(doc["paths"]["/departments/{key}"].is_null());

    let schemas = &doc["components"]["schemas"];
    assert_eq!(schemas["Orders"]["properties"]["amount"]["type"], "string");
    assert_eq!(
        schemas["Orders"]["properties"]["amount"]["format"],
        "decimal"
    );
    assert_eq!(
        schemas["Orders"]["properties"]["customer"]["type"],
        json!(["string", "null"])
    );
    assert!(
        schemas["Orders"]["properties"].get("secret").is_none(),
        "unlisted columns stay out"
    );
    // Create: the writable columns, required when the database cannot fill them. The key,
    // read-only and generated columns are not writable.
    let create = &schemas["OrdersCreate"];
    let mut writable: Vec<&str> = create["properties"]
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    writable.sort_unstable();
    assert_eq!(
        writable,
        ["amount", "customer", "order_number", "owner", "paid"]
    );
    assert_eq!(
        create["required"],
        json!(["order_number", "amount", "owner"])
    );
    assert_eq!(create["additionalProperties"], false);
    assert!(schemas["OrdersUpdate"].get("required").is_none());
    assert!(doc["components"]["securitySchemes"]["bearerAuth"].is_object());
}

#[sqlx::test(migrator = "rustapex_db_postgres::MIGRATOR")]
async fn a_clerk_creates_reads_changes_lists_and_deletes(pool: PgPool) {
    let app = App::new(pool).await;
    app.user("carla", &["CLERK"]).await;
    let token = app.token("carla", &["data:api"]).await;
    let t = Auth::Token(&token);

    let created = app
        .call(
            Method::POST,
            &format!("{API}/orders"),
            Auth::Token(&token),
            Some(json!({ "order_number": "SO-100", "amount": "1500000.25", "owner": "umar" })),
        )
        .await;
    assert_eq!(created.status, StatusCode::CREATED, "{}", created.json);
    let id = created.json["id"].as_i64().unwrap();
    assert_eq!(
        created.location.as_deref(),
        Some(format!("{API}/orders/{id}").as_str())
    );
    assert_eq!(created.json["amount"], "1500000.25");
    assert_eq!(created.json["paid"], false);
    assert_eq!(created.json["total_cents"], 150_000_025);
    assert!(created.json["created_at"].is_string());

    let read = app
        .call(
            Method::GET,
            &format!("{API}/orders/{id}"),
            Auth::Token(&token),
            None,
        )
        .await;
    assert_eq!(read.status, StatusCode::OK);
    assert_eq!(read.json, created.json);

    let changed = app
        .call(
            Method::PATCH,
            &format!("{API}/orders/{id}"),
            Auth::Token(&token),
            Some(json!({ "paid": true, "customer": null })),
        )
        .await;
    assert_eq!(changed.status, StatusCode::OK, "{}", changed.json);
    assert_eq!(
        (
            changed.json["paid"].as_bool(),
            changed.json["order_number"].as_str()
        ),
        (Some(true), Some("SO-100"))
    );

    let listed = app
        .call(
            Method::GET,
            &format!("{API}/orders?sort=-amount&filter=amount:gte:200&total=true&page_size=2"),
            t,
            None,
        )
        .await;
    assert_eq!(listed.status, StatusCode::OK, "{}", listed.json);
    assert_eq!(orders(&listed.json), ["SO-100", "SO-003"]);
    assert_eq!(
        (
            listed.json["total"].as_i64(),
            listed.json["has_more"].as_bool()
        ),
        (Some(3), Some(true))
    );
    let narrow = app
        .call(
            Method::GET,
            &format!("{API}/orders?columns=order_number,customer&q=budi"),
            Auth::Token(&token),
            None,
        )
        .await;
    assert_eq!(
        narrow.json["items"],
        json!([{ "order_number": "SO-002", "customer": "Budi" }])
    );

    let deleted = app
        .call(
            Method::DELETE,
            &format!("{API}/orders/{id}"),
            Auth::Token(&token),
            None,
        )
        .await;
    assert_eq!(deleted.status, StatusCode::NO_CONTENT);
    let gone = app
        .call(
            Method::GET,
            &format!("{API}/orders/{id}"),
            Auth::Token(&token),
            None,
        )
        .await;
    assert_eq!(gone.status, StatusCode::NOT_FOUND);

    // Every change is audited with the caller.
    let audited: i64 = sqlx::query_scalar(
        "select count(*) from audit_logs where actor = 'carla' and object_type = 'record'",
    )
    .fetch_one(&app.pool)
    .await
    .unwrap();
    assert_eq!(audited, 3);
}

#[sqlx::test(migrator = "rustapex_db_postgres::MIGRATOR")]
async fn bodies_and_keys_are_checked(pool: PgPool) {
    let app = App::new(pool).await;
    app.user("carla", &["CLERK"]).await;
    let token = app.token("carla", &["data:api"]).await;
    let orders_uri = format!("{API}/orders");
    let post = |body: Value| app.call(Method::POST, &orders_uri, Auth::Token(&token), Some(body));

    for body in [
        json!({ "order_number": "SO-9", "amount": 1, "owner": "x", "id": 99 }),
        json!({ "order_number": "SO-9", "amount": 1, "owner": "x", "created_at": "2026-01-01T00:00:00Z" }),
        json!({ "order_number": "SO-9", "amount": 1, "owner": "x", "total_cents": 1 }),
        json!({ "order_number": "SO-9", "amount": 1, "owner": "x", "secret": "s" }),
        json!({ "order_number": "SO-9", "amount": "lots", "owner": "x" }),
        json!(["not", "an", "object"]),
    ] {
        let r = post(body.clone()).await;
        assert_eq!(r.status, StatusCode::BAD_REQUEST, "{body}: {}", r.json);
    }
    let duplicate = post(json!({ "order_number": "SO-001", "amount": 1, "owner": "x" })).await;
    assert_eq!(duplicate.status, StatusCode::CONFLICT, "{}", duplicate.json);
    let missing = post(json!({ "order_number": "SO-10" })).await;
    assert_eq!(missing.status, StatusCode::CONFLICT, "{}", missing.json);

    let req = Request::post(format!("{API}/orders"))
        .header(header::AUTHORIZATION, format!("Bearer {token}"))
        .header(header::CONTENT_TYPE, "text/plain")
        .body(Body::from("order_number=SO-11"))
        .unwrap();
    assert_eq!(
        app.send(req).await.0.status,
        StatusCode::UNSUPPORTED_MEDIA_TYPE
    );

    let bad_key = app
        .call(
            Method::GET,
            &format!("{API}/orders/abc"),
            Auth::Token(&token),
            None,
        )
        .await;
    assert_eq!(bad_key.status, StatusCode::BAD_REQUEST);
    let not_offered = app
        .call(
            Method::POST,
            &format!("{API}/departments"),
            Auth::Token(&token),
            Some(json!({ "name": "X" })),
        )
        .await;
    assert_eq!(not_offered.status, StatusCode::METHOD_NOT_ALLOWED);
    let unknown = app
        .call(
            Method::GET,
            &format!("{API}/secrets"),
            Auth::Token(&token),
            None,
        )
        .await;
    assert_eq!(unknown.status, StatusCode::NOT_FOUND);
    let no_app = app
        .call(
            Method::GET,
            "/api/v1/rest/nope/orders",
            Auth::Token(&token),
            None,
        )
        .await;
    assert_eq!(no_app.status, StatusCode::NOT_FOUND);
    let count: i64 = sqlx::query_scalar("select count(*) from orders")
        .fetch_one(&app.pool)
        .await
        .unwrap();
    assert_eq!(count, 3);
}

#[sqlx::test(migrator = "rustapex_db_postgres::MIGRATOR")]
async fn there_is_no_access_without_a_caller_scope_and_role(pool: PgPool) {
    let app = App::new(pool).await;
    app.user("umar", &["USER"]).await;
    app.user("eko", &[]).await;
    common::seed_user(&app.pool, "dev", &["DEVELOPER"], None).await;
    let user = app.token("umar", &["data:api"]).await;
    let outsider = app.token("eko", &["data:api"]).await;
    let platform_only = app.token("dev", &["apps:read"]).await;

    // Anonymous, even though the application itself is public.
    for (method, uri) in [
        (Method::GET, format!("{API}/orders")),
        (Method::GET, format!("{API}/orders/1")),
        (Method::GET, format!("{API}/openapi.json")),
        (Method::DELETE, format!("{API}/orders/1")),
    ] {
        let r = app.call(method.clone(), &uri, Auth::None, None).await;
        assert_eq!(r.status, StatusCode::UNAUTHORIZED, "{method} {uri}");
    }
    let bogus = app
        .call(
            Method::GET,
            &format!("{API}/orders"),
            Auth::Token("rpx_nope"),
            None,
        )
        .await;
    assert_eq!(bogus.status, StatusCode::UNAUTHORIZED);
    // A token without the `data:api` scope.
    let r = app
        .call(
            Method::GET,
            &format!("{API}/orders"),
            Auth::Token(&platform_only),
            None,
        )
        .await;
    assert_eq!(r.status, StatusCode::FORBIDDEN, "{}", r.json);
    // No role in the application.
    let r = app
        .call(
            Method::GET,
            &format!("{API}/orders"),
            Auth::Token(&outsider),
            None,
        )
        .await;
    assert_eq!(r.status, StatusCode::FORBIDDEN);
    // USER may read orders but not change them, and may not read departments.
    for (method, uri, body) in [
        (
            Method::POST,
            format!("{API}/orders"),
            Some(json!({ "order_number": "SO-7", "amount": 1, "owner": "umar" })),
        ),
        (
            Method::PATCH,
            format!("{API}/orders/1"),
            Some(json!({ "paid": true })),
        ),
        (Method::DELETE, format!("{API}/orders/1"), None),
        (Method::GET, format!("{API}/departments"), None),
    ] {
        let r = app
            .call(method.clone(), &uri, Auth::Token(&user), body)
            .await;
        assert_eq!(
            r.status,
            StatusCode::FORBIDDEN,
            "{method} {uri}: {}",
            r.json
        );
    }
    let paid: i64 = sqlx::query_scalar("select count(*) from orders where paid")
        .fetch_one(&app.pool)
        .await
        .unwrap();
    assert_eq!(paid, 0);
    let denied: i64 =
        sqlx::query_scalar("select count(*) from audit_logs where action = 'access_denied'")
            .fetch_one(&app.pool)
            .await
            .unwrap();
    assert!(denied >= 8, "denials are audited: {denied}");
}

#[sqlx::test(migrator = "rustapex_db_postgres::MIGRATOR")]
async fn row_policies_limit_the_api_like_the_runtime(pool: PgPool) {
    let app = App::new(pool).await;
    app.user("umar", &["USER"]).await;
    let token = app.token("umar", &["data:api"]).await;
    let mine = app
        .call(
            Method::GET,
            &format!("{API}/orders?total=true"),
            Auth::Token(&token),
            None,
        )
        .await;
    assert_eq!(mine.status, StatusCode::OK, "{}", mine.json);
    assert_eq!(orders(&mine.json), ["SO-001", "SO-003"]);
    assert_eq!(mine.json["total"], 2);
    let id: i64 = sqlx::query_scalar("select id from orders where order_number = 'SO-002'")
        .fetch_one(&app.pool)
        .await
        .unwrap();
    let theirs = app
        .call(
            Method::GET,
            &format!("{API}/orders/{id}"),
            Auth::Token(&token),
            None,
        )
        .await;
    assert_eq!(theirs.status, StatusCode::NOT_FOUND);
}

#[sqlx::test(migrator = "rustapex_db_postgres::MIGRATOR")]
async fn sessions_work_with_their_csrf_token_and_app_users_get_data_tokens(pool: PgPool) {
    let app = App::new(pool).await;
    let carla = app.user("carla", &["CLERK"]).await;
    let read = app
        .call(
            Method::GET,
            &format!("{API}/orders"),
            Auth::Session(&carla, false),
            None,
        )
        .await;
    assert_eq!(read.status, StatusCode::OK, "{}", read.json);
    let body = json!({ "order_number": "SO-200", "amount": 5, "owner": "carla" });
    let forged = app
        .call(
            Method::POST,
            &format!("{API}/orders"),
            Auth::Session(&carla, false),
            Some(body.clone()),
        )
        .await;
    assert_eq!(forged.status, StatusCode::FORBIDDEN);
    let ok = app
        .call(
            Method::POST,
            &format!("{API}/orders"),
            Auth::Session(&carla, true),
            Some(body),
        )
        .await;
    assert_eq!(ok.status, StatusCode::CREATED, "{}", ok.json);

    // An application user without a platform role creates a token for the REST API only.
    let created = app
        .call(
            Method::POST,
            "/api/v1/auth/tokens",
            Auth::Session(&carla, true),
            Some(json!({ "name": "integration" })),
        )
        .await;
    assert_eq!(created.status, StatusCode::CREATED, "{}", created.json);
    assert_eq!(created.json["info"]["scopes"], json!(["data:api"]));
    let token = created.json["token"].as_str().unwrap().to_owned();
    let listed = app
        .call(
            Method::GET,
            &format!("{API}/orders"),
            Auth::Token(&token),
            None,
        )
        .await;
    assert_eq!(listed.status, StatusCode::OK);
    let platform = app
        .call(
            Method::GET,
            "/api/v1/applications",
            Auth::Token(&token),
            None,
        )
        .await;
    assert_eq!(platform.status, StatusCode::FORBIDDEN);
    let wider = app
        .call(
            Method::POST,
            "/api/v1/auth/tokens",
            Auth::Session(&carla, true),
            Some(json!({ "name": "x", "scopes": ["apps:read"] })),
        )
        .await;
    assert_eq!(wider.status, StatusCode::FORBIDDEN);
}

#[sqlx::test(migrator = "rustapex_db_postgres::MIGRATOR")]
async fn publish_checks_resource_tables_and_columns(pool: PgPool) {
    let app = App::new(pool).await;
    let mut def = definition();
    def["application"]["slug"] = json!("shop2");
    def["application"]["id"] = json!("app_shop2");
    def["rest_api"]["resources"][0]["source"]["columns"][2] = json!("missing_column");
    def["rest_api"]["resources"][1]["source"]["table"] = json!("missing_table");
    let created = app.admin(Method::POST, "/api/v1/applications", def).await;
    assert_eq!(created.status, StatusCode::CREATED, "{}", created.json);
    let published = app
        .admin(
            Method::POST,
            "/api/v1/applications/shop2/publish",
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
    assert!(
        paths.contains(&"/rest_api/resources[orders]/source/columns/2"),
        "{paths:?}"
    );
    assert!(
        paths.contains(&"/rest_api/resources[departments]/source/table"),
        "{paths:?}"
    );
}

#[sqlx::test(migrator = "rustapex_db_postgres::MIGRATOR")]
async fn custom_endpoints_bind_parameters_and_keep_versions(pool: PgPool) {
    let app = App::new(pool).await;
    app.user("carla", &["CLERK"]).await;
    app.user("umar", &["USER"]).await;
    let clerk = app.token("carla", &["data:api"]).await;
    let user = app.token("umar", &["data:api"]).await;
    let app = &app;
    let get = |uri: String, token: String| async move {
        let req = Request::get(uri)
            .header(header::AUTHORIZATION, format!("Bearer {token}"))
            .body(Body::empty())
            .unwrap();
        app.send(req).await
    };

    // Version 1, deprecated: still served, with a header saying so.
    let (v1, headers) = get(
        format!("{API}/v1/orders_by_customer?customer=Budi"),
        clerk.clone(),
    )
    .await;
    assert_eq!(v1.status, StatusCode::OK, "{}", v1.json);
    assert_eq!(
        v1.json["items"],
        json!([{ "order_number": "SO-002", "amount": "250.50" }])
    );
    assert_eq!(headers.get("deprecation").unwrap(), "true");

    // Version 2: optional parameters, typed, with the list parameters of a report.
    let (v2, headers) = get(
        format!("{API}/v2/orders_by_customer?min_amount=200&paid=false&sort=-amount&total=true&page_size=1"),
        clerk.clone(),
    )
    .await;
    assert_eq!(v2.status, StatusCode::OK, "{}", v2.json);
    assert!(headers.get("deprecation").is_none());
    assert_eq!(v2.json["items"][0]["order_number"], "SO-003");
    assert_eq!(
        (v2.json["total"].as_i64(), v2.json["has_more"].as_bool()),
        (Some(2), Some(true))
    );
    let (pattern, _) = get(
        format!("{API}/v2/orders_by_customer?customer=bud%25&columns=order_number"),
        clerk.clone(),
    )
    .await;
    assert_eq!(pattern.json["items"], json!([{ "order_number": "SO-002" }]));
    // A value is data, never SQL.
    let (hostile, _) = get(
        format!("{API}/v1/orders_by_customer?customer=x%27%20or%20%271%27%3D%271"),
        clerk.clone(),
    )
    .await;
    assert_eq!(hostile.status, StatusCode::OK);
    assert_eq!(hostile.json["items"], json!([]));
    // Query builder binds.
    let (big, _) = get(format!("{API}/v1/big_orders?at_least=500"), clerk.clone()).await;
    assert_eq!(
        big.json["items"],
        json!([{ "order_number": "SO-003", "amount": "900.00" }])
    );

    // Row policies hold: umar's own orders only.
    let (own, _) = get(
        format!("{API}/v2/orders_by_customer?total=true"),
        user.clone(),
    )
    .await;
    assert_eq!(own.json["total"], 2, "{}", own.json);

    for (uri, status) in [
        (
            format!("{API}/v1/orders_by_customer"),
            StatusCode::BAD_REQUEST,
        ),
        (
            format!("{API}/v1/orders_by_customer?customer="),
            StatusCode::BAD_REQUEST,
        ),
        (
            format!("{API}/v2/orders_by_customer?min_amount=lots"),
            StatusCode::BAD_REQUEST,
        ),
        (
            format!("{API}/v2/orders_by_customer?paid=maybe"),
            StatusCode::BAD_REQUEST,
        ),
        (
            format!("{API}/v2/orders_by_customer?paid=true&paid=false"),
            StatusCode::BAD_REQUEST,
        ),
        (
            format!("{API}/v2/orders_by_customer?owner=umar"),
            StatusCode::BAD_REQUEST,
        ),
        (
            format!("{API}/v2/orders_by_customer?sort=secret"),
            StatusCode::BAD_REQUEST,
        ),
        (
            format!("{API}/v3/orders_by_customer"),
            StatusCode::NOT_FOUND,
        ),
        (format!("{API}/v1/nothing"), StatusCode::NOT_FOUND),
    ] {
        let (r, _) = get(uri.clone(), clerk.clone()).await;
        assert_eq!(r.status, status, "{uri}: {}", r.json);
    }
    // Roles and callers.
    let (denied, _) = get(format!("{API}/v1/big_orders?at_least=1"), user.clone()).await;
    assert_eq!(denied.status, StatusCode::FORBIDDEN);
    let anonymous = app
        .call(
            Method::GET,
            &format!("{API}/v1/orders_by_customer?customer=Ana"),
            Auth::None,
            None,
        )
        .await;
    assert_eq!(anonymous.status, StatusCode::UNAUTHORIZED);
}

#[sqlx::test(migrator = "rustapex_db_postgres::MIGRATOR")]
async fn endpoints_are_in_the_openapi_document_and_checked_on_publish(pool: PgPool) {
    let app = App::new(pool).await;
    app.user("carla", &["CLERK"]).await;
    let token = app.token("carla", &["data:api"]).await;
    let r = app
        .call(
            Method::GET,
            &format!("{API}/openapi.json"),
            Auth::Token(&token),
            None,
        )
        .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.json);
    let schema: Value = serde_json::from_str(OAS_31).unwrap();
    let validator = jsonschema::draft202012::new(&schema).unwrap();
    assert!(validator.is_valid(&r.json));
    let v1 = &r.json["paths"]["/v1/orders_by_customer"]["get"];
    assert_eq!(v1["deprecated"], true);
    assert_eq!(v1["parameters"][0]["name"], "customer");
    assert_eq!(v1["parameters"][0]["required"], true);
    let v2 = &r.json["paths"]["/v2/orders_by_customer"]["get"];
    assert!(v2.get("deprecated").is_none());
    assert_eq!(v2["parameters"][1]["schema"]["type"], "number");
    let row = &r.json["components"]["schemas"]["OrdersByCustomerV2"];
    assert_eq!(
        row["properties"]["paid"]["type"],
        json!(["boolean", "null"])
    );

    let mut def = definition();
    def["application"]["slug"] = json!("shop3");
    def["application"]["id"] = json!("app_shop3");
    def["rest_api"]["endpoints"][0]["source"]["query"]["statement"] =
        json!("select order_number, nope from orders where customer = :customer");
    let created = app.admin(Method::POST, "/api/v1/applications", def).await;
    assert_eq!(created.status, StatusCode::CREATED, "{}", created.json);
    let published = app
        .admin(
            Method::POST,
            "/api/v1/applications/shop3/publish",
            Value::Null,
        )
        .await;
    assert_eq!(
        published.status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "{}",
        published.json
    );
    assert_eq!(
        published.json["error"]["issues"][0]["path"],
        "/rest_api/endpoints[orders_by_customer/v1]/source/query"
    );
}
