//! The OpenAPI document of the platform and runtime API (E11-006, ADR-0036): valid OpenAPI
//! 3.1, complete (every route is documented and every documented operation is a route),
//! served without authentication and committed as `docs/api/openapi.json`.
//!
//! Regenerate the committed copy with
//! `RUSTAPEX_UPDATE_OPENAPI=1 cargo test -p rustapex-server --test openapi`.

#![allow(clippy::unwrap_used)] // test helpers panic on failure by design

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use axum::body::Body;
use axum::http::{Method, Request, StatusCode};
use http_body_util::BodyExt;
use rustapex_server::security::{RateLimitConfig, SecurityConfig};
use rustapex_server::{AppState, openapi_document, router};
use serde_json::Value;
use sqlx::PgPool;
use tower::ServiceExt;

mod common;
use common::TOKEN;

const OAS_31: &str = include_str!("fixtures/openapi-3.1.schema.json");
const METHODS: [&str; 5] = ["get", "post", "put", "patch", "delete"];

fn repository() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn operations(doc: &Value) -> Vec<(String, String, &Value)> {
    let mut out = Vec::new();
    for (path, item) in doc["paths"].as_object().unwrap() {
        for method in METHODS {
            if let Some(op) = item.get(method) {
                out.push((method.to_owned(), path.clone(), op));
            }
        }
    }
    out
}

fn schema_errors(doc: &Value) -> Vec<String> {
    let schema: Value = serde_json::from_str(OAS_31).unwrap();
    let validator = jsonschema::draft202012::new(&schema).unwrap();
    validator
        .iter_errors(doc)
        .map(|e| format!("{e} at {}", e.instance_path()))
        .collect()
}

async fn send(app: &axum::Router, method: &str, path: &str) -> (StatusCode, String) {
    let request = Request::builder()
        .method(Method::from_bytes(method.to_uppercase().as_bytes()).unwrap())
        .uri(path)
        .header("authorization", format!("Bearer {TOKEN}"))
        .header("content-type", "application/json")
        .body(Body::from("{}"))
        .unwrap();
    let response = app.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let body = response.into_body().collect().await.unwrap().to_bytes();
    (status, String::from_utf8_lossy(&body).into_owned())
}

#[sqlx::test(migrator = "rustapex_db_postgres::MIGRATOR")]
async fn the_document_is_valid_openapi_3_1_and_every_operation_is_described(pool: PgPool) {
    let doc = openapi_document(&AppState::new(pool));
    assert_eq!(doc["openapi"], "3.1.0");
    assert_eq!(doc["info"]["version"], env!("CARGO_PKG_VERSION"));
    let errors = schema_errors(&doc);
    assert!(errors.is_empty(), "{errors:#?}");

    let ops = operations(&doc);
    assert!(ops.len() >= 70, "only {} operations", ops.len());
    let mut ids = BTreeSet::new();
    let tags: BTreeSet<&str> = doc["tags"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["name"].as_str().unwrap())
        .collect();
    for (method, path, op) in &ops {
        let at = format!("{method} {path}");
        let id = op["operationId"]
            .as_str()
            .unwrap_or_else(|| panic!("{at}: no operationId"));
        assert!(
            ids.insert(id.to_owned()),
            "{at}: operationId `{id}` used twice"
        );
        assert!(
            op["summary"].as_str().is_some_and(|s| !s.is_empty()),
            "{at}: no summary"
        );
        let tag = op["tags"][0]
            .as_str()
            .unwrap_or_else(|| panic!("{at}: no tag"));
        assert!(tags.contains(tag), "{at}: tag `{tag}` is not described");
        assert!(
            op["responses"].as_object().is_some_and(|r| !r.is_empty()),
            "{at}: no responses"
        );
        // Every `{name}` of the template is a required path parameter.
        for name in path
            .split('/')
            .filter_map(|s| s.strip_prefix('{')?.strip_suffix('}'))
        {
            let declared = op["parameters"].as_array().is_some_and(|ps| {
                ps.iter()
                    .any(|p| p["name"] == name && p["in"] == "path" && p["required"] == true)
            });
            assert!(declared, "{at}: path parameter `{name}` is not declared");
        }
        // Platform operations name the scopes a token needs.
        if path.starts_with("/api/v1/applications") || path.starts_with("/api/v1/deployments") {
            let scopes = op["security"]
                .as_array()
                .and_then(|reqs| reqs.iter().find_map(|r| r.get("api_token")))
                .and_then(Value::as_array)
                .unwrap_or_else(|| panic!("{at}: no api_token requirement"));
            assert!(!scopes.is_empty(), "{at}: no scopes");
        }
        // Changes made with a session need its CSRF token.
        if method != "get" {
            for req in op["security"].as_array().into_iter().flatten() {
                if req.get("session").is_some() {
                    assert!(
                        req.get("csrf").is_some(),
                        "{at}: session change without csrf"
                    );
                }
            }
        }
    }
    for scheme in ["api_token", "session", "csrf"] {
        assert!(
            doc["components"]["securitySchemes"].get(scheme).is_some(),
            "no `{scheme}` security scheme"
        );
    }
    let session = &doc["paths"]["/api/v1/auth/session"]["get"];
    assert_eq!(session["security"][0]["session"], serde_json::json!([]));
    let health = &doc["paths"]["/health"]["get"];
    assert!(
        health.get("security").is_none(),
        "probes need no credentials"
    );
}

/// Every documented operation is a route of the server (the fallback answers 404 `route not
/// found`, an undocumented method on a known path 405), and a method the document leaves out
/// is not served.
#[sqlx::test(migrator = "rustapex_db_postgres::MIGRATOR")]
async fn documented_operations_and_routes_are_the_same(pool: PgPool) {
    common::seed_admin(&pool).await;
    // Hundreds of requests from one client: no rate limit for this test.
    let security = SecurityConfig {
        rate_limit: RateLimitConfig {
            per_second: 0,
            burst: 0,
        },
        ..SecurityConfig::default()
    };
    let state = AppState::builder(pool).security(security).build();
    let doc = openapi_document(&state);
    let app = router(state);
    for (method, path, _) in operations(&doc) {
        let concrete = path
            .split('/')
            .map(|s| if s.starts_with('{') { "x" } else { s })
            .collect::<Vec<_>>()
            .join("/");
        let (status, body) = send(&app, &method, &concrete).await;
        assert_ne!(
            status,
            StatusCode::METHOD_NOT_ALLOWED,
            "{method} {path}: not routed"
        );
        assert!(
            !(status == StatusCode::NOT_FOUND && body.contains("route not found")),
            "{method} {path}: documented but not routed"
        );
        // The methods the document does not list for this path are not served.
        let item = &doc["paths"][&path];
        for other in METHODS.iter().filter(|m| item.get(**m).is_none()) {
            let (status, _) = send(&app, other, &concrete).await;
            assert!(
                matches!(
                    status,
                    StatusCode::METHOD_NOT_ALLOWED | StatusCode::NOT_FOUND
                ),
                "{other} {path} answers {status} but is not documented"
            );
        }
    }
    let (status, body) = send(&app, "get", "/api/v1/no-such-route").await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert!(body.contains("route not found"));
}

/// Routes are added only through `utoipa_axum::routes!` (method and path from the handler's
/// operation). A plain `.route(…)` would add a route the document does not know.
#[test]
fn routes_are_only_added_with_their_documentation() {
    let src = repository().join("crates/rustapex-server/src");
    let mut offenders = Vec::new();
    let mut stack = vec![src.clone()];
    while let Some(dir) = stack.pop() {
        for entry in std::fs::read_dir(&dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                stack.push(path);
            } else if path.extension().is_some_and(|e| e == "rs") {
                let text = std::fs::read_to_string(&path).unwrap();
                for line in undocumented_routes(&text) {
                    offenders.push(format!("{}:{line}", path.display()));
                }
            }
        }
    }
    assert!(
        offenders.is_empty(),
        "routes without an OpenAPI operation: {offenders:#?}"
    );
}

/// Lines that register a route with axum's `.route(` (other than the document's own route,
/// which `openapi::finish` documents, and `/metrics`, which only the internal metrics address
/// serves).
fn undocumented_routes(text: &str) -> Vec<usize> {
    text.lines()
        .enumerate()
        .filter(|(_, l)| {
            let l = l.trim_start();
            !l.starts_with("//") && (l.contains(".route(") || l.contains(".route_service("))
        })
        .filter(|(_, l)| !l.contains("openapi::PATH") && !l.contains("\"/metrics\""))
        .map(|(i, _)| i + 1)
        .collect()
}

#[test]
fn the_route_check_finds_a_plain_route() {
    let src = "Router::new()\n    .route(\"/x\", get(x))\n    .routes(routes!(y))\n";
    assert_eq!(undocumented_routes(src), vec![2]);
    assert!(undocumented_routes("// .route(\"/x\", get(x))\n").is_empty());
    assert!(undocumented_routes("api.route(\n").len() == 1);
}

#[sqlx::test(migrator = "rustapex_db_postgres::MIGRATOR")]
async fn the_server_serves_the_document_without_credentials(pool: PgPool) {
    let state = AppState::new(pool);
    let doc = openapi_document(&state);
    let app = router(state);
    let (status, body) = send(&app, "get", "/api/v1/openapi.json").await;
    assert_eq!(status, StatusCode::OK);
    let served: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(served, doc);
    assert!(served["paths"]["/api/v1/openapi.json"]["get"].is_object());
    // Changing it is not possible.
    let (status, _) = send(&app, "post", "/api/v1/openapi.json").await;
    assert_eq!(status, StatusCode::METHOD_NOT_ALLOWED);
}

/// `docs/api/openapi.json` is the document the server builds.
#[sqlx::test(migrator = "rustapex_db_postgres::MIGRATOR")]
async fn the_committed_document_is_current(pool: PgPool) {
    let doc = openapi_document(&AppState::new(pool));
    let text = format!("{}\n", serde_json::to_string_pretty(&doc).unwrap());
    let file = repository().join("docs/api/openapi.json");
    if std::env::var_os("RUSTAPEX_UPDATE_OPENAPI").is_some() {
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, &text).unwrap();
        return;
    }
    let committed = std::fs::read_to_string(&file).unwrap_or_default();
    assert!(
        committed == text,
        "docs/api/openapi.json is out of date: run \
         `RUSTAPEX_UPDATE_OPENAPI=1 cargo test -p rustapex-server --test openapi`"
    );
}

#[test]
fn a_broken_document_fails_the_schema_check() {
    let broken = serde_json::json!({ "openapi": "3.1.0", "paths": {} });
    assert!(
        !schema_errors(&broken).is_empty(),
        "a document without info passed"
    );
    let wrong_version = serde_json::json!({
        "openapi": "2.0", "info": { "title": "x", "version": "1" }, "paths": {}
    });
    assert!(!schema_errors(&wrong_version).is_empty());
}
