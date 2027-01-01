//! Writing and process REST endpoints (E11-007, ADR-0048) on the Purchase Request demo: a
//! writing endpoint honours roles, row policies (reading and writing), validations and audit like
//! a form submit, and a workflow endpoint starts or cancels an approval like the workflow panel.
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
const REST: &str = "/api/v1/rest/purchase-request";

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

/// The demo at schema 1.10 with writing endpoints, and a write policy that leaves submitted
/// requests read-only for requesters.
fn with_endpoints() -> String {
    let endpoints = r#"  endpoints:
    - name: new_request
      version: 1
      method: post
      description: Create a purchase request
      parameters:
        - { name: department, type: string, required: true }
        - { name: description, type: string, required: true }
        - { name: amount, type: number, required: true }
      validations:
        - { id: amount_positive, type: greater_than, item: amount, value: 0, message: The amount must be more than zero. }
        - { id: description_short, type: max_length, item: description, value: 200 }
      process:
        type: write
        datasource: primary
        table: purchase_requests
        primary_key: id
        values:
          department: { parameter: department }
          description: { parameter: description }
          amount: { parameter: amount }
          status: { value: DRAFT }
      authorization: { roles: [APP_USER] }
    - name: change_request
      version: 1
      method: put
      parameters:
        - { name: id, type: integer, required: true }
        - { name: description, type: string, required: true }
      process:
        type: write
        datasource: primary
        table: purchase_requests
        primary_key: id
        key: id
        values:
          description: { parameter: description }
      authorization: { roles: [APP_USER] }
    - name: drop_request
      version: 1
      method: delete
      parameters:
        - { name: id, type: integer, required: true }
      process: { type: write, datasource: primary, table: purchase_requests, primary_key: id, key: id }
      authorization: { roles: [APP_USER] }
    - name: submit_request
      version: 1
      method: post
      parameters:
        - { name: id, type: integer, required: true }
        - { name: note, type: string }
      process: { type: workflow, workflow: purchase_approval, action: submit, key: id, comment: note }
      authorization: { roles: [APP_USER] }
"#;
    let app = APP
        .replacen("schema_version: \"1.6\"", "schema_version: \"1.10\"", 1)
        .replacen("  endpoints:\n", endpoints, 1)
        .replacen(
            "row_policies:\n",
            "row_policies:\n  - id: change_drafts_only\n    datasource: primary\n    table: purchase_requests\n    applies_to: [write]\n    bypass_roles: [APPROVER, FINANCE]\n    conditions:\n      - column: status\n        values: [DRAFT]\n",
            1,
        );
    assert_ne!(app, APP);
    app
}

impl Demo {
    /// A REST call as a signed-in user, with the session's CSRF token.
    async fn rest(&self, method: Method, uri: &str, s: &Session, body: Option<Value>) -> Reply {
        let mut req = Request::builder()
            .method(method)
            .uri(format!("{REST}{uri}"))
            .header(
                header::COOKIE,
                format!("{SESSION_COOKIE}={}", s.token.expose()),
            )
            .header("x-csrf-token", &s.csrf);
        let body = match body {
            Some(b) => {
                req = req.header(header::CONTENT_TYPE, "application/json");
                Body::from(b.to_string())
            }
            None => Body::empty(),
        };
        self.send(req.body(body).unwrap()).await.0
    }

    async fn status_of(&self, id: &str) -> String {
        sqlx::query_scalar("select status from purchase_requests where id = $1::bigint")
            .bind(id)
            .fetch_one(&self.pool)
            .await
            .unwrap()
    }
}

fn request(department: &str, amount: Value) -> Value {
    json!({ "department": department, "description": "From the API", "amount": amount })
}

#[sqlx::test(migrator = "rustapex_db_postgres::MIGRATOR")]
async fn a_writing_endpoint_creates_changes_and_deletes_like_a_form(pool: PgPool) {
    let demo = Demo::with_app(pool, &without_department_list_policy_of(&with_endpoints())).await;
    let andi = demo.user("andi", &["APP_USER"], &["IT"]).await;

    let created = demo
        .rest(
            Method::POST,
            "/v1/new_request",
            &andi,
            Some(request("IT", json!("1500000"))),
        )
        .await;
    assert_eq!(created.status, StatusCode::CREATED, "{}", created.json);
    assert_eq!(created.json["operation"], "create");
    let record = &created.json["record"];
    assert_eq!(record["status"], "DRAFT", "a fixed value");
    assert_eq!(record["amount"], "1500000");
    let id = record["id"].to_string();
    assert_eq!(
        demo.scalar("select count(*) from audit_logs where action = 'create' and actor = 'andi' and object_type = 'record'").await,
        1
    );

    let changed = demo
        .rest(
            Method::PUT,
            "/v1/change_request",
            &andi,
            Some(json!({ "id": id, "description": "Changed" })),
        )
        .await;
    assert_eq!(changed.status, StatusCode::OK, "{}", changed.json);
    assert_eq!(changed.json["record"]["description"], "Changed");

    // DELETE takes its parameters from the query string too.
    let dropped = demo
        .rest(
            Method::DELETE,
            &format!("/v1/drop_request?id={id}"),
            &andi,
            None,
        )
        .await;
    assert_eq!(dropped.status, StatusCode::OK, "{}", dropped.json);
    assert_eq!(dropped.json["operation"], "delete");
    let left: i64 =
        sqlx::query_scalar("select count(*) from purchase_requests where id = $1::bigint")
            .bind(&id)
            .fetch_one(&demo.pool)
            .await
            .unwrap();
    assert_eq!(left, 0);
    assert_eq!(
        demo.scalar("select count(*) from audit_logs where action in ('create', 'update', 'delete') and actor = 'andi'").await,
        3
    );
}

#[sqlx::test(migrator = "rustapex_db_postgres::MIGRATOR")]
async fn parameters_validations_and_methods_are_checked_before_anything_is_written(pool: PgPool) {
    let demo = Demo::with_app(pool, &without_department_list_policy_of(&with_endpoints())).await;
    let andi = demo.user("andi", &["APP_USER"], &["IT"]).await;
    let count = demo.scalar("select count(*) from purchase_requests").await;

    // Validations and required parameters: 422, one error per parameter.
    let r = demo
        .rest(
            Method::POST,
            "/v1/new_request",
            &andi,
            Some(json!({ "department": "IT", "amount": -1 })),
        )
        .await;
    assert_eq!(r.status, StatusCode::UNPROCESSABLE_ENTITY, "{}", r.json);
    let errors = r.json["error"]["items"].as_array().unwrap();
    let by_item = |item: &str| errors.iter().find(|e| e["item"] == item).unwrap().clone();
    assert_eq!(by_item("description")["validation"], "description_required");
    assert_eq!(
        by_item("amount")["message"],
        "The amount must be more than zero."
    );

    // Unknown parameters, wrong types, a body that is not an object, the wrong method.
    for (method, uri, body, status) in [
        (
            Method::POST,
            "/v1/new_request",
            json!({ "department": "IT", "description": "x", "amount": 1, "status": "APPROVED" }),
            StatusCode::BAD_REQUEST,
        ),
        (
            Method::POST,
            "/v1/new_request",
            json!({ "department": "IT", "description": "x", "amount": "lots" }),
            StatusCode::BAD_REQUEST,
        ),
        (
            Method::POST,
            "/v1/new_request",
            json!(["IT"]),
            StatusCode::BAD_REQUEST,
        ),
        (
            Method::PUT,
            "/v1/new_request",
            request("IT", json!(1)),
            StatusCode::METHOD_NOT_ALLOWED,
        ),
        (
            Method::POST,
            "/v2/new_request",
            request("IT", json!(1)),
            StatusCode::NOT_FOUND,
        ),
    ] {
        let r = demo.rest(method.clone(), uri, &andi, Some(body)).await;
        assert_eq!(r.status, status, "{method} {uri}: {}", r.json);
    }
    let r = demo
        .get(&format!("{REST}/v1/new_request"), Some(&andi))
        .await;
    assert_eq!(r.status, StatusCode::METHOD_NOT_ALLOWED, "{}", r.json);

    // Roles: an approver without APP_USER may not call it; without the CSRF token, no session call.
    let rina = demo.user("rina", &["APPROVER"], &[]).await;
    let r = demo
        .rest(
            Method::POST,
            "/v1/new_request",
            &rina,
            Some(request("IT", json!(1))),
        )
        .await;
    assert_eq!(r.status, StatusCode::FORBIDDEN, "{}", r.json);
    let no_csrf = Session {
        token: andi.token.clone(),
        csrf: "wrong".into(),
    };
    let r = demo
        .rest(
            Method::POST,
            "/v1/new_request",
            &no_csrf,
            Some(request("IT", json!(1))),
        )
        .await;
    assert_eq!(r.status, StatusCode::FORBIDDEN, "{}", r.json);

    assert_eq!(
        demo.scalar("select count(*) from purchase_requests").await,
        count
    );
}

#[sqlx::test(migrator = "rustapex_db_postgres::MIGRATOR")]
async fn row_policies_limit_writing_endpoints_like_forms(pool: PgPool) {
    let demo = Demo::with_app(pool, &without_department_list_policy_of(&with_endpoints())).await;
    let andi = demo.user("andi", &["APP_USER"], &["IT"]).await;
    let (own, other, submitted) = (
        demo.insert("IT").await,
        demo.insert("HR").await,
        demo.insert("IT").await,
    );
    sqlx::query("update purchase_requests set status = 'SUBMITTED' where id = $1::bigint")
        .bind(&submitted)
        .execute(&demo.pool)
        .await
        .unwrap();

    // Creating a request for another department is refused and rolled back.
    let count = demo.scalar("select count(*) from purchase_requests").await;
    let r = demo
        .rest(
            Method::POST,
            "/v1/new_request",
            &andi,
            Some(request("HR", json!(1))),
        )
        .await;
    assert_eq!(r.status, StatusCode::FORBIDDEN, "{}", r.json);
    assert_eq!(
        demo.scalar("select count(*) from purchase_requests").await,
        count
    );

    // Another department's request is not found; a submitted one is read-only (write policy).
    for (key, status) in [
        (&other, StatusCode::NOT_FOUND),
        (&submitted, StatusCode::FORBIDDEN),
    ] {
        let r = demo
            .rest(
                Method::PUT,
                "/v1/change_request",
                &andi,
                Some(json!({ "id": key, "description": "Changed" })),
            )
            .await;
        assert_eq!(r.status, status, "{}", r.json);
        let r = demo
            .rest(
                Method::DELETE,
                &format!("/v1/drop_request?id={key}"),
                &andi,
                None,
            )
            .await;
        assert_eq!(r.status, status, "{}", r.json);
    }
    assert_eq!(
        demo.scalar(
            "select count(*) from audit_logs where action = 'row_denied' and actor = 'andi'"
        )
        .await,
        3,
        "the create outside the rows and the two changes to the submitted request"
    );
    let r = demo
        .rest(
            Method::PUT,
            "/v1/change_request",
            &andi,
            Some(json!({ "id": own, "description": "Changed" })),
        )
        .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.json);
}

#[sqlx::test(migrator = "rustapex_db_postgres::MIGRATOR")]
async fn a_workflow_endpoint_submits_a_record_the_caller_may_change(pool: PgPool) {
    let demo = Demo::with_app(pool, &without_department_list_policy_of(&with_endpoints())).await;
    let andi = demo.user("andi", &["APP_USER"], &["IT"]).await;
    let (own, other) = (demo.insert("IT").await, demo.insert("HR").await);

    let r = demo
        .rest(
            Method::POST,
            "/v1/submit_request",
            &andi,
            Some(json!({ "id": other })),
        )
        .await;
    assert_eq!(r.status, StatusCode::NOT_FOUND, "{}", r.json);
    let r = demo
        .rest(
            Method::POST,
            "/v1/submit_request",
            &andi,
            Some(json!({ "id": own, "note": "Please approve" })),
        )
        .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.json);
    assert_eq!(demo.status_of(&own).await, "SUBMITTED");
    let comment: String =
        sqlx::query_scalar("select comment from workflow_events where comment is not null limit 1")
            .fetch_one(&demo.pool)
            .await
            .unwrap();
    assert_eq!(comment, "Please approve");
    // Submitted, it is read-only for andi: a second submit is refused with 403.
    let r = demo
        .rest(
            Method::POST,
            "/v1/submit_request",
            &andi,
            Some(json!({ "id": own })),
        )
        .await;
    assert_eq!(r.status, StatusCode::FORBIDDEN, "{}", r.json);
}

#[sqlx::test(migrator = "rustapex_db_postgres::MIGRATOR")]
async fn writing_endpoints_are_in_the_openapi_document_and_checked_on_publish(pool: PgPool) {
    let demo = Demo::with_app(pool, &without_department_list_policy_of(&with_endpoints())).await;
    let andi = demo.user("andi", &["APP_USER"], &["IT"]).await;
    let doc = demo.get(&format!("{REST}/openapi.json"), Some(&andi)).await;
    assert_eq!(doc.status, StatusCode::OK, "{}", doc.json);
    let paths = &doc.json["paths"];
    assert!(
        paths["/v1/new_request"]["post"]["requestBody"].is_object(),
        "{paths}"
    );
    assert!(paths["/v1/change_request"]["put"].is_object());
    assert!(paths["/v1/drop_request"]["delete"].is_object());
    assert!(paths["/v1/submit_request"]["post"]["responses"]["200"].is_object());
    let params = &doc.json["components"]["schemas"]["NewRequestV1Parameters"];
    assert_eq!(
        params["required"],
        json!(["department", "description", "amount"])
    );

    // Publish refuses a column the table does not have.
    let app = with_endpoints()
        .replacen(
            "          amount: { parameter: amount }\n",
            "          amounts: { parameter: amount }\n",
            1,
        )
        .replace("version: 1.11.0", "version: 1.11.1");
    let req = Request::put("/api/v1/applications/purchase-request/draft")
        .header(header::AUTHORIZATION, format!("Bearer {TOKEN}"))
        .header(header::CONTENT_TYPE, "application/yaml")
        .body(Body::from(app))
        .unwrap();
    assert!(demo.send(req).await.0.status.is_success());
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
            .any(|i| i["path"] == "/rest_api/endpoints[new_request/v1]/process/values/amounts"),
        "{issues:?}"
    );
}

/// `app` without the policy on `departments`.
fn without_department_list_policy_of(app: &str) -> String {
    let start = app.find("  # The department lists offer only").unwrap();
    let end = app.find("# Approval workflow (E09-001").unwrap();
    format!("{}{}", &app[..start], &app[end..])
}
