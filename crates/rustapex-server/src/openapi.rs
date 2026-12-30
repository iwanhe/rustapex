//! OpenAPI 3.1 document of the platform and runtime API (E11-006, ADR-0036).
//!
//! Each handler carries its operation (`#[utoipa::path]`) and the routers add routes only
//! with `utoipa_axum::routes!`, which takes the method and path from that operation: a route
//! cannot exist without its documentation. [`finish`] adds what is the same for every
//! operation — path parameters, error responses, security schemes, tags — and the operation
//! for the document itself, served at [`PATH`] without authentication.

use std::sync::Arc;

use axum::http::header;
use axum::response::{IntoResponse, Response};
use serde_json::{Map, Value, json};

/// Where the server serves the document.
pub const PATH: &str = "/api/v1/openapi.json";

const METHODS: [&str; 5] = ["get", "post", "put", "patch", "delete"];

const TAGS: [(&str, &str); 16] = [
    ("health", "Liveness and readiness probes."),
    ("auth", "Sign-in, the current session and sign-out."),
    ("tokens", "Personal API tokens of the caller."),
    (
        "applications",
        "Application metadata: drafts, publish, rollback, export, datasources.",
    ),
    ("metadata", "Validating metadata documents."),
    ("roles", "Application roles and their holders."),
    ("attributes", "User attributes read by row policies."),
    ("webhooks", "Outgoing webhooks of an application."),
    (
        "plugins",
        "Installed action plugins: manifests, granted permissions, invocations.",
    ),
    ("environment", "The environment this server serves."),
    (
        "deployments",
        "Deployment packages, approvals and the deployment history.",
    ),
    ("jobs", "Background jobs."),
    ("audit", "The audit log."),
    (
        "runtime",
        "Published applications as the runtime UI uses them: pages, rows, forms, lists of values.",
    ),
    ("workflow", "Approval tasks, workflows and delegations."),
    (
        "rest",
        "Application REST APIs; each application describes its own at `/api/v1/rest/{slug}/openapi.json`.",
    ),
];

/// Completes the generated document; see the module documentation.
#[must_use]
pub fn finish(doc: utoipa::openapi::OpenApi) -> Value {
    let mut doc = serde_json::to_value(doc).unwrap_or_else(|_| json!({}));
    doc["info"] = json!({
        "title": "RustAPEX platform and runtime API",
        "version": env!("CARGO_PKG_VERSION"),
        "description": "The HTTP API of a RustAPEX server. Platform calls authenticate with a \
            personal API token (`Authorization: Bearer rpx_…`, limited to its scopes) or a \
            signed-in session; changes made with a session also send the session's CSRF token \
            in `x-csrf-token`. Errors are JSON: `{\"error\": {\"code\", \"message\"}}`.",
        "license": { "name": "Apache-2.0", "identifier": "Apache-2.0" },
    });
    doc["tags"] = Value::Array(
        TAGS.iter()
            .map(|(name, description)| json!({ "name": name, "description": description }))
            .collect(),
    );
    let components = doc
        .as_object_mut()
        .map(|d| d.entry("components").or_insert_with(|| json!({})));
    if let Some(Value::Object(components)) = components {
        components.insert("securitySchemes".to_owned(), security_schemes());
        let schemas = components.entry("schemas").or_insert_with(|| json!({}));
        schemas["Error"] = error_schema();
        components.insert("responses".to_owned(), error_responses());
    }
    if let Some(Value::Object(paths)) = doc.get_mut("paths") {
        for (path, item) in paths.iter_mut() {
            let params = path_parameters(path);
            for method in METHODS {
                if let Some(Value::Object(op)) = item.get_mut(method) {
                    complete(op, &params, method);
                }
            }
        }
        paths.insert(PATH.to_owned(), document_operation());
    }
    doc
}

/// The document as the server sends it.
pub async fn serve(document: Arc<str>) -> Response {
    (
        [(header::CONTENT_TYPE, "application/json")],
        document.to_string(),
    )
        .into_response()
}

/// `{name}` segments of a path template.
fn path_parameters(path: &str) -> Vec<String> {
    path.split('/')
        .filter_map(|s| s.strip_prefix('{').and_then(|s| s.strip_suffix('}')))
        .map(str::to_owned)
        .collect()
}

fn complete(op: &mut Map<String, Value>, params: &[String], method: &str) {
    let list = op
        .entry("parameters")
        .or_insert_with(|| Value::Array(Vec::new()));
    if let Value::Array(list) = list {
        for (i, name) in params.iter().enumerate() {
            list.insert(
                i,
                json!({
                    "name": name,
                    "in": "path",
                    "required": true,
                    "schema": { "type": "string" },
                }),
            );
        }
        if list.is_empty() {
            op.remove("parameters");
        }
    }
    let authenticated = op
        .get("security")
        .and_then(Value::as_array)
        .is_some_and(|reqs| {
            !reqs
                .iter()
                .any(|r| r.as_object().is_some_and(Map::is_empty))
        });
    let optional_auth = op.contains_key("security") && !authenticated;
    let responses = op.entry("responses").or_insert_with(|| json!({}));
    let mut add = |status: &str, name: &str| {
        if responses.get(status).is_none() {
            responses[status] = json!({ "$ref": format!("#/components/responses/{name}") });
        }
    };
    add("400", "BadRequest");
    if authenticated || optional_auth {
        add("401", "Unauthorized");
        add("403", "Forbidden");
    }
    if !params.is_empty() {
        add("404", "NotFound");
    }
    if method != "get" && method != "delete" {
        add("422", "Unprocessable");
    }
    add("429", "TooManyRequests");
    add("500", "Internal");
}

fn security_schemes() -> Value {
    json!({
        "api_token": {
            "type": "http",
            "scheme": "bearer",
            "bearerFormat": "rpx_ personal API token",
            "description": "A personal API token (`rustapex token create`). It acts as its user, \
                limited to its scopes; the scopes listed on an operation are the ones it needs.",
        },
        "session": {
            "type": "apiKey",
            "in": "cookie",
            "name": rustapex_auth::SESSION_COOKIE,
            "description": "A signed-in session (`POST /api/v1/auth/login`). The permissions \
                come from the user's platform roles.",
        },
        "csrf": {
            "type": "apiKey",
            "in": "header",
            "name": crate::security::csrf::CSRF_HEADER,
            "description": "The session's CSRF token (from the login or session answer); \
                required with the session cookie on every state-changing request.",
        },
    })
}

fn error_schema() -> Value {
    json!({
        "type": "object",
        "required": ["error"],
        "properties": {
            "error": {
                "type": "object",
                "required": ["code", "message"],
                "properties": {
                    "code": { "type": "string" },
                    "message": { "type": "string" },
                    "issues": { "type": "array", "items": { "type": "object" } },
                    "items": { "type": "array", "items": { "type": "object" } },
                },
            },
        },
    })
}

fn error_responses() -> Value {
    let error = |text: &str| {
        json!({
            "description": text,
            "content": { "application/json": { "schema": { "$ref": "#/components/schemas/Error" } } },
        })
    };
    json!({
        "BadRequest": error("The request, a parameter or a value was refused."),
        "Unauthorized": error("No usable API token or session (`unauthorized`, `authentication_required`)."),
        "Forbidden": error("Authenticated, but without the permission, scope or role the operation needs, or a failed CSRF check."),
        "NotFound": error("No such object."),
        "Unprocessable": error("The document or values were checked and refused (`invalid_metadata`, `validation_failed`, …)."),
        "TooManyRequests": error("Rate limit or sign-in throttling; see `Retry-After`."),
        "Internal": error("An unexpected failure; details are only in the server log."),
    })
}

fn document_operation() -> Value {
    json!({
        "get": {
            "tags": ["health"],
            "operationId": "openapi_document",
            "summary": "This OpenAPI document",
            "responses": {
                "200": {
                    "description": "OpenAPI 3.1 document of the platform and runtime API",
                    "content": { "application/json": { "schema": { "type": "object" } } },
                },
            },
        },
    })
}
