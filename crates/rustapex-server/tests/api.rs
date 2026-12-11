//! Integration tests against a real PostgreSQL.
//!
//! `#[sqlx::test]` creates an isolated database per test from `DATABASE_URL`
//! (e.g. `postgres://postgres:postgres@localhost:5432/postgres`) and applies the
//! embedded platform migrations.

#![allow(clippy::unwrap_used)] // test helpers panic on failure by design

use axum::Router;
use axum::body::Body;
use axum::http::{Method, Request, StatusCode, header};
use http_body_util::BodyExt;
use rustapex_server::{AppState, router};
use serde_json::{Value, json};
use sqlx::PgPool;
use tower::ServiceExt;

mod common;
use common::TOKEN;

const HELLO: &str = include_str!("../../../examples/hello-world/app.yaml");

struct TestApp {
    router: Router,
}

struct Reply {
    status: StatusCode,
    headers: axum::http::HeaderMap,
    text: String,
}

impl Reply {
    fn json(&self) -> Value {
        serde_json::from_str(&self.text).unwrap_or_else(|e| panic!("not JSON ({e}): {}", self.text))
    }
}

impl TestApp {
    /// The app plus an ADMIN user whose API token is [`TOKEN`].
    async fn new(pool: PgPool) -> Self {
        Self::bare(common::seeded(pool).await)
    }

    /// The app without any user (for databases without the platform schema).
    fn bare(pool: PgPool) -> Self {
        Self {
            router: router(AppState::new(pool)),
        }
    }

    async fn send(&self, req: Request<Body>) -> Reply {
        let res = self.router.clone().oneshot(req).await.unwrap();
        let status = res.status();
        let headers = res.headers().clone();
        let bytes = res.into_body().collect().await.unwrap().to_bytes();
        Reply {
            status,
            headers,
            text: String::from_utf8(bytes.to_vec()).unwrap(),
        }
    }

    async fn get(&self, uri: &str) -> Reply {
        self.send(Request::get(uri).body(Body::empty()).unwrap())
            .await
    }

    async fn admin(&self, method: Method, uri: &str, content_type: &str, body: &str) -> Reply {
        let req = Request::builder()
            .method(method)
            .uri(uri)
            .header(header::AUTHORIZATION, format!("Bearer {TOKEN}"))
            .header(header::CONTENT_TYPE, content_type)
            .body(Body::from(body.to_owned()))
            .unwrap();
        self.send(req).await
    }

    /// [`Self::admin`] with an `If-Match` header.
    async fn admin_if_match(
        &self,
        method: Method,
        uri: &str,
        content_type: &str,
        body: &str,
        if_match: &str,
    ) -> Reply {
        let req = Request::builder()
            .method(method)
            .uri(uri)
            .header(header::AUTHORIZATION, format!("Bearer {TOKEN}"))
            .header(header::CONTENT_TYPE, content_type)
            .header(header::IF_MATCH, if_match)
            .body(Body::from(body.to_owned()))
            .unwrap();
        self.send(req).await
    }

    async fn admin_get(&self, uri: &str) -> Reply {
        self.admin(Method::GET, uri, "application/json", "").await
    }

    async fn create_yaml(&self, yaml: &str) -> Reply {
        self.admin(
            Method::POST,
            "/api/v1/applications",
            "application/yaml",
            yaml,
        )
        .await
    }

    async fn publish(&self, slug: &str) -> Reply {
        let uri = format!("/api/v1/applications/{slug}/publish");
        self.admin(Method::POST, &uri, "application/json", "").await
    }
}

async fn audit_actions(pool: &PgPool) -> Vec<String> {
    sqlx::query_scalar("select action from audit_logs order by created_at, id")
        .fetch_all(pool)
        .await
        .unwrap()
}

// --- probes ----------------------------------------------------------------------------

#[sqlx::test(migrator = "rustapex_db_postgres::MIGRATOR")]
async fn health_and_ready(pool: PgPool) {
    let app = TestApp::new(pool).await;
    let health = app.get("/health").await;
    assert_eq!(health.status, StatusCode::OK);
    assert_eq!(health.json()["status"], "ok");

    let ready = app.get("/ready").await;
    assert_eq!(ready.status, StatusCode::OK, "{}", ready.text);
    assert_eq!(ready.json()["checks"]["database"]["adapter"], "postgres");
    assert_eq!(ready.json()["checks"]["migrations"]["status"], "ok");
}

#[sqlx::test(migrations = false)]
async fn not_ready_without_migrations(pool: PgPool) {
    let app = TestApp::bare(pool);
    let ready = app.get("/ready").await;
    assert_eq!(ready.status, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(ready.json()["status"], "not_ready");
}

#[sqlx::test(migrator = "rustapex_db_postgres::MIGRATOR")]
async fn responses_carry_security_headers_and_request_id(pool: PgPool) {
    let app = TestApp::new(pool).await;
    let res = app.get("/health").await;
    for name in [
        "x-content-type-options",
        "x-frame-options",
        "content-security-policy",
        "x-request-id",
    ] {
        assert!(res.headers.contains_key(name), "missing {name}");
    }
    assert_eq!(app.get("/nope").await.status, StatusCode::NOT_FOUND);
}

// --- platform API security --------------------------------------------------------------

#[sqlx::test(migrator = "rustapex_db_postgres::MIGRATOR")]
async fn platform_api_requires_credentials(pool: PgPool) {
    let app = TestApp::new(pool.clone()).await;
    let anonymous = app.get("/api/v1/applications").await;
    assert_eq!(anonymous.status, StatusCode::UNAUTHORIZED);
    assert_eq!(anonymous.headers[header::WWW_AUTHENTICATE], "Bearer");

    let wrong = Request::post("/api/v1/applications")
        .header(header::AUTHORIZATION, "Bearer not-the-token")
        .header(header::CONTENT_TYPE, "application/yaml")
        .body(Body::from(HELLO))
        .unwrap();
    assert_eq!(app.send(wrong).await.status, StatusCode::UNAUTHORIZED);

    // Rejected calls write nothing but an `access_denied` security event each (AC-08).
    assert_eq!(
        audit_actions(&pool).await,
        ["access_denied", "access_denied"]
    );
    let (actor, object, ip_set, correlation): (String, String, bool, Option<String>) = sqlx::query_as(
        "select actor, object_id, ip_address is not null, correlation_id from audit_logs order by created_at limit 1",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(
        (actor.as_str(), object.as_str()),
        ("anonymous", "/api/v1/applications")
    );
    assert!(!ip_set, "no peer address in in-process tests");
    assert!(
        correlation.is_some(),
        "request id recorded as correlation id"
    );
}

// --- application lifecycle --------------------------------------------------------------

// --- If-Match on draft save and publish (E08-010) -------------------------------------------

#[sqlx::test(migrator = "rustapex_db_postgres::MIGRATOR")]
async fn draft_save_and_publish_honour_if_match(pool: PgPool) {
    let app = TestApp::new(pool.clone()).await;
    let created = app.create_yaml(HELLO).await;
    assert_eq!(created.status, StatusCode::CREATED, "{}", created.text);
    let r1 = created.json()["version"]["checksum"]
        .as_str()
        .unwrap()
        .to_owned();
    let uri = "/api/v1/applications/hello/draft";
    let first = HELLO.replace("name: Hello RustAPEX", "name: Hello One");
    let second = HELLO.replace("name: Hello RustAPEX", "name: Hello Two");

    // A save based on what the caller read succeeds (quoted entity tag) …
    let saved = app
        .admin_if_match(
            Method::PUT,
            uri,
            "application/yaml",
            &first,
            &format!("\"{r1}\""),
        )
        .await;
    assert_eq!(saved.status, StatusCode::OK, "{}", saved.text);
    let after = saved.json()["version"]["checksum"]
        .as_str()
        .unwrap()
        .to_owned();
    assert_ne!(after, r1);

    // … a second save from the same stale read is refused and changes nothing.
    let audit_before = audit_actions(&pool).await.len();
    let stale = app
        .admin_if_match(Method::PUT, uri, "application/yaml", &second, &r1)
        .await;
    assert_eq!(
        stale.status,
        StatusCode::PRECONDITION_FAILED,
        "{}",
        stale.text
    );
    assert_eq!(stale.json()["error"]["code"], "precondition_failed");
    let detail = app.admin_get("/api/v1/applications/hello").await.json();
    assert_eq!(detail["application"]["name"], "Hello One");
    assert_eq!(audit_actions(&pool).await.len(), audit_before);

    // Even an identical document is refused when the precondition fails.
    let same = app
        .admin_if_match(Method::PUT, uri, "application/yaml", &first, &r1)
        .await;
    assert_eq!(same.status, StatusCode::PRECONDITION_FAILED);

    // Malformed or weak tags are a bad request; `*` means no precondition.
    for bad in ["W/\"abc\"", "abc", "\"a\", \"b\""] {
        let res = app
            .admin_if_match(Method::PUT, uri, "application/yaml", &second, bad)
            .await;
        assert_eq!(res.status, StatusCode::BAD_REQUEST, "{bad}: {}", res.text);
    }
    let any = app
        .admin_if_match(Method::PUT, uri, "application/yaml", &second, "*")
        .await;
    assert_eq!(any.status, StatusCode::OK, "{}", any.text);
    let current = any.json()["version"]["checksum"]
        .as_str()
        .unwrap()
        .to_owned();

    // Publish with a stale checksum is refused; nothing goes live.
    let publish = "/api/v1/applications/hello/publish";
    let refused = app
        .admin_if_match(Method::POST, publish, "application/json", "", &after)
        .await;
    assert_eq!(refused.status, StatusCode::PRECONDITION_FAILED);
    assert_eq!(
        app.get("/api/v1/runtime/apps/hello").await.status,
        StatusCode::NOT_FOUND
    );
    let published = app
        .admin_if_match(Method::POST, publish, "application/json", "", &current)
        .await;
    assert_eq!(published.status, StatusCode::OK, "{}", published.text);

    // With no draft open, a save is checked against the live version.
    let third = HELLO.replace("name: Hello RustAPEX", "name: Hello Three");
    let stale_live = app
        .admin_if_match(Method::PUT, uri, "application/yaml", &third, &r1)
        .await;
    assert_eq!(stale_live.status, StatusCode::PRECONDITION_FAILED);
    let fresh = app
        .admin_if_match(Method::PUT, uri, "application/yaml", &third, &current)
        .await;
    assert_eq!(fresh.status, StatusCode::CREATED, "{}", fresh.text);
    assert_eq!(fresh.json()["version"]["revision"], 2);
}

#[sqlx::test(migrator = "rustapex_db_postgres::MIGRATOR")]
async fn full_lifecycle_create_publish_draft_isolation_rollback(pool: PgPool) {
    let app = TestApp::new(pool.clone()).await;

    // Create → draft revision 1, not yet visible to the runtime.
    let created = app.create_yaml(HELLO).await;
    assert_eq!(created.status, StatusCode::CREATED, "{}", created.text);
    assert_eq!(created.json()["version"]["revision"], 1);
    assert_eq!(created.json()["version"]["status"], "draft");
    assert_eq!(
        app.get("/api/v1/runtime/apps/hello").await.status,
        StatusCode::NOT_FOUND
    );

    let list = app.admin_get("/api/v1/applications").await.json();
    assert_eq!(list["applications"][0]["slug"], "hello");
    assert_eq!(list["applications"][0]["draft_revision"], 1);

    // Publish → runtime serves revision 1.
    let published = app.publish("hello").await;
    assert_eq!(published.status, StatusCode::OK, "{}", published.text);
    let shell = app.get("/api/v1/runtime/apps/hello").await;
    assert_eq!(shell.status, StatusCode::OK, "{}", shell.text);
    let shell = shell.json();
    assert_eq!(shell["revision"], 1);
    assert_eq!(shell["application"]["home_path"], "/");
    assert_eq!(
        shell["application"]["navigation"]["items"][1]["path"],
        "/about"
    );

    let about = app
        .get("/api/v1/runtime/apps/hello/page?path=/about")
        .await
        .json();
    assert_eq!(about["page"]["id"], "about");
    assert_eq!(
        about["page"]["regions"][0]["regions"][0]["id"],
        "about_text"
    );

    // Publishing again without a draft is a conflict.
    assert_eq!(app.publish("hello").await.status, StatusCode::CONFLICT);

    // A new draft (revision 2) does not affect the runtime (AC-07).
    let changed = HELLO.replace("name: Hello RustAPEX", "name: Hello RustAPEX v2");
    let draft = app
        .admin(
            Method::PUT,
            "/api/v1/applications/hello/draft",
            "application/yaml",
            &changed,
        )
        .await;
    assert_eq!(draft.status, StatusCode::CREATED, "{}", draft.text);
    assert_eq!(draft.json()["version"]["revision"], 2);
    // Saving an identical draft again is a no-op.
    let draft_uri = "/api/v1/applications/hello/draft";
    let again = app
        .admin(Method::PUT, draft_uri, "application/yaml", &changed)
        .await;
    assert_eq!(again.status, StatusCode::OK);
    assert_eq!(again.json()["version"]["revision"], 2);
    assert_eq!(again.json()["unchanged"], true);
    // A different document replaces the open draft in place.
    let edited = changed.replace("version: 0.0.1", "version: 0.0.2");
    let replaced = app
        .admin(Method::PUT, draft_uri, "application/yaml", &edited)
        .await;
    assert_eq!(replaced.status, StatusCode::OK);
    assert_eq!(replaced.json()["version"]["revision"], 2);
    assert_eq!(replaced.json()["version"]["version"], "0.0.2");
    assert_eq!(replaced.json()["unchanged"], false);

    let shell = app.get("/api/v1/runtime/apps/hello").await.json();
    assert_eq!(shell["revision"], 1);
    assert_eq!(shell["application"]["name"], "Hello RustAPEX");

    // Publish revision 2, then roll back to revision 1.
    assert_eq!(app.publish("hello").await.status, StatusCode::OK);
    assert_eq!(
        app.get("/api/v1/runtime/apps/hello").await.json()["application"]["name"],
        "Hello RustAPEX v2"
    );

    let rollback = app
        .admin(
            Method::POST,
            "/api/v1/applications/hello/rollback",
            "application/json",
            r#"{"revision":1}"#,
        )
        .await;
    assert_eq!(rollback.status, StatusCode::OK, "{}", rollback.text);
    let shell = app.get("/api/v1/runtime/apps/hello").await.json();
    assert_eq!(shell["revision"], 1);

    let detail = app.admin_get("/api/v1/applications/hello").await.json();
    let statuses: Vec<&str> = detail["versions"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v["status"].as_str().unwrap())
        .collect();
    assert_eq!(statuses, ["superseded", "published"]); // ordered by revision desc

    assert_eq!(
        audit_actions(&pool).await,
        [
            "create", "publish", "update", "update", "publish", "rollback"
        ]
    );
}

#[sqlx::test(migrator = "rustapex_db_postgres::MIGRATOR")]
async fn export_round_trips_with_same_checksum(pool: PgPool) {
    let app = TestApp::new(pool).await;
    let created = app.create_yaml(HELLO).await.json();
    let checksum = created["version"]["checksum"].as_str().unwrap().to_owned();

    let exported = app
        .admin_get("/api/v1/applications/hello/export?format=yaml")
        .await;
    assert_eq!(exported.status, StatusCode::OK);
    assert_eq!(exported.headers["x-rustapex-checksum"], checksum.as_str());
    assert!(
        exported.headers[header::CONTENT_DISPOSITION]
            .to_str()
            .unwrap()
            .contains("hello-r1.yaml")
    );
    let reloaded =
        rustapex_metadata::load(&exported.text, rustapex_metadata::Format::Yaml).unwrap();
    assert_eq!(reloaded.checksum, checksum);

    let json = app
        .admin_get("/api/v1/applications/hello/export?format=json&revision=1")
        .await;
    assert_eq!(json.json()["application"]["slug"], "hello");
    assert_eq!(
        app.admin_get("/api/v1/applications/hello/export?revision=9")
            .await
            .status,
        StatusCode::NOT_FOUND
    );
}

#[sqlx::test(migrator = "rustapex_db_postgres::MIGRATOR")]
async fn rejects_invalid_and_conflicting_documents(pool: PgPool) {
    let app = TestApp::new(pool.clone()).await;
    assert_eq!(app.create_yaml(HELLO).await.status, StatusCode::CREATED);
    let duplicate = app.create_yaml(HELLO).await;
    assert_eq!(duplicate.status, StatusCode::CONFLICT);
    assert!(duplicate.text.contains("slug `hello`"));

    let invalid = app
        .create_yaml(&HELLO.replace("type: breadcrumb", "type: iframe"))
        .await;
    assert_eq!(invalid.status, StatusCode::UNPROCESSABLE_ENTITY);
    let body = invalid.json();
    assert_eq!(body["error"]["code"], "invalid_metadata");
    assert_eq!(body["error"]["issues"][0]["kind"], "schema");

    let wrong_type = app
        .admin(Method::POST, "/api/v1/applications", "text/plain", HELLO)
        .await;
    assert_eq!(wrong_type.status, StatusCode::UNSUPPORTED_MEDIA_TYPE);

    let renamed = HELLO.replace("slug: hello", "slug: hello-two");
    let mismatch = app
        .admin(
            Method::PUT,
            "/api/v1/applications/hello/draft",
            "application/yaml",
            &renamed,
        )
        .await;
    assert_eq!(mismatch.status, StatusCode::BAD_REQUEST);

    let ghost = HELLO.replace("slug: hello", "slug: ghost");
    let missing = app
        .admin(
            Method::PUT,
            "/api/v1/applications/ghost/draft",
            "application/yaml",
            &ghost,
        )
        .await;
    assert_eq!(missing.status, StatusCode::NOT_FOUND);

    let validate = app
        .admin(
            Method::POST,
            "/api/v1/metadata/validate",
            "application/yaml",
            HELLO,
        )
        .await;
    assert_eq!(validate.status, StatusCode::OK);
    assert_eq!(validate.json()["valid"], true);

    assert_eq!(audit_actions(&pool).await, ["create"]);
}

// --- database-level guarantees ----------------------------------------------------------

#[sqlx::test(migrator = "rustapex_db_postgres::MIGRATOR")]
async fn published_versions_and_audit_log_are_immutable(pool: PgPool) {
    let app = TestApp::new(pool.clone()).await;
    app.create_yaml(HELLO).await;
    app.publish("hello").await;

    let tamper = sqlx::query(
        "update application_versions set definition = '{}'::jsonb where status = 'published'",
    )
    .execute(&pool)
    .await;
    assert!(tamper.unwrap_err().to_string().contains("immutable"));

    let delete = sqlx::query("delete from application_versions")
        .execute(&pool)
        .await;
    assert!(delete.is_err());

    for sql in [
        "update audit_logs set actor = 'x'",
        "delete from audit_logs",
        "truncate audit_logs",
    ] {
        let err = sqlx::query(sqlx::AssertSqlSafe(sql))
            .execute(&pool)
            .await
            .unwrap_err();
        assert!(err.to_string().contains("append-only"), "{sql}: {err}");
    }
}

// --- runtime security --------------------------------------------------------------------

#[sqlx::test(migrator = "rustapex_db_postgres::MIGRATOR")]
async fn runtime_refuses_apps_that_require_authentication(pool: PgPool) {
    let app = TestApp::new(pool).await;
    // Same app as hello, but declaring that it needs signed-in users.
    let secured = HELLO
        .replace("authentication: false", "authentication: true")
        .replace("slug: hello", "slug: secured")
        .replace("id: app_hello", "id: app_secured");
    assert_eq!(app.create_yaml(&secured).await.status, StatusCode::CREATED);
    assert_eq!(app.publish("secured").await.status, StatusCode::OK);
    let res = app.get("/api/v1/runtime/apps/secured").await;
    assert_eq!(res.status, StatusCode::UNAUTHORIZED);
    assert_eq!(res.json()["error"]["code"], "authentication_required");
}

#[sqlx::test(migrator = "rustapex_db_postgres::MIGRATOR")]
async fn runtime_strips_role_protected_objects_server_side(pool: PgPool) {
    let doc = json!({
        "schema_version": "1.0",
        "application": {
            "id": "app_mixed", "name": "Mixed", "slug": "mixed", "version": "0.1.0",
            "security": { "authentication": false, "roles": ["ADMIN"] },
            "navigation": { "items": [
                { "label": "Home", "page": "home" },
                { "label": "Admin", "page": "admin" }
            ] }
        },
        "pages": [
            { "id": "home", "page_number": 1, "name": "Home", "path": "/",
              "regions": [
                { "id": "public_info", "type": "region", "text": "hello",
                  "buttons": [ { "name": "DANGER", "action": "delete", "authorization": { "roles": ["ADMIN"] } } ] },
                { "id": "secret_panel", "type": "region", "text": "salary data",
                  "authorization": { "roles": ["ADMIN"] } }
              ] },
            { "id": "admin", "page_number": 2, "name": "Admin", "path": "/admin",
              "authorization": { "roles": ["ADMIN"] } }
        ]
    });
    let app = TestApp::new(pool).await;
    let created = app
        .admin(
            Method::POST,
            "/api/v1/applications",
            "application/json",
            &doc.to_string(),
        )
        .await;
    assert_eq!(created.status, StatusCode::CREATED, "{}", created.text);
    app.publish("mixed").await;

    let shell = app.get("/api/v1/runtime/apps/mixed").await;
    assert!(
        !shell.text.contains("/admin"),
        "protected page leaked: {}",
        shell.text
    );

    let home = app.get("/api/v1/runtime/apps/mixed/page?path=/").await;
    assert_eq!(home.status, StatusCode::OK);
    assert!(
        !home.text.contains("secret_panel") && !home.text.contains("salary"),
        "{}",
        home.text
    );
    assert!(!home.text.contains("DANGER"), "{}", home.text);
    assert!(home.text.contains("public_info"));

    let admin = app.get("/api/v1/runtime/apps/mixed/page?path=/admin").await;
    assert_eq!(admin.status, StatusCode::UNAUTHORIZED);
}

#[sqlx::test(migrator = "rustapex_db_postgres::MIGRATOR")]
async fn archived_apps_disappear_from_runtime(pool: PgPool) {
    let app = TestApp::new(pool.clone()).await;
    app.create_yaml(HELLO).await;
    app.publish("hello").await;
    assert_eq!(
        app.get("/api/v1/runtime/apps/hello").await.status,
        StatusCode::OK
    );

    let archived = app
        .admin(
            Method::DELETE,
            "/api/v1/applications/hello",
            "application/json",
            "",
        )
        .await;
    assert_eq!(archived.status, StatusCode::NO_CONTENT);
    assert_eq!(
        app.get("/api/v1/runtime/apps/hello").await.status,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        app.get("/api/v1/runtime/apps/hello/page").await.status,
        StatusCode::NOT_FOUND
    );
    assert_eq!(audit_actions(&pool).await.last().unwrap(), "archive");
}

#[sqlx::test(migrator = "rustapex_db_postgres::MIGRATOR")]
async fn reimporting_the_live_version_is_idempotent(pool: PgPool) {
    let app = TestApp::new(pool.clone()).await;
    app.create_yaml(HELLO).await;
    app.publish("hello").await;
    for _ in 0..3 {
        let res = app
            .admin(
                Method::PUT,
                "/api/v1/applications/hello/draft",
                "application/yaml",
                HELLO,
            )
            .await;
        assert_eq!(res.status, StatusCode::OK, "{}", res.text);
        assert_eq!(res.json()["unchanged"], true);
        assert_eq!(res.json()["version"]["status"], "published");
    }
    let detail = app.admin_get("/api/v1/applications/hello").await.json();
    assert_eq!(detail["versions"].as_array().unwrap().len(), 1);
    assert_eq!(audit_actions(&pool).await, ["create", "publish"]);
}
