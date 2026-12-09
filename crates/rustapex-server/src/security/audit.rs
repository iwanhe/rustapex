//! Security event audit (E07-011): `login`, `login_failed`, `logout`, `access_denied`
//! (`session_revoked` is written by `rustapex-auth`). Every row carries the client IP, user
//! agent and correlation id. Passwords, tokens and CSRF values are never recorded.

use axum::extract::{Request, State};
use axum::http::{Method, StatusCode};
use axum::middleware::Next;
use axum::response::Response;
use serde_json::{Value, json};
use sqlx::PgPool;

use super::RequestContext;
use crate::state::AppState;

/// Actor recorded when nobody is signed in.
pub const ANONYMOUS: &str = "anonymous";

/// One security event.
#[derive(Debug)]
pub struct SecurityEvent<'a> {
    pub action: &'a str,
    pub actor: &'a str,
    /// Username for sign-in events, request path for `access_denied`.
    pub object_id: Option<&'a str>,
    pub detail: Value,
}

/// Writes an event. Failures are logged and never change the response: denying a request
/// because the audit store is down would turn an audit outage into a full outage.
pub async fn record(pool: &PgPool, ctx: &RequestContext, event: SecurityEvent<'_>) {
    let mut data = json!({ "user_agent": ctx.user_agent });
    if let (Some(map), Value::Object(extra)) = (data.as_object_mut(), event.detail) {
        map.extend(extra);
    }
    let object_id: Option<String> = event.object_id.map(|o| o.chars().take(200).collect());
    let result = sqlx::query(
        "insert into audit_logs (id, actor, action, object_type, object_id, new_data, ip_address, correlation_id)
         values ($1, $2, $3, 'security', $4, $5, $6::inet, $7)",
    )
    .bind(rustapex_core::new_id())
    .bind(event.actor)
    .bind(event.action)
    .bind(object_id)
    .bind(data)
    .bind(ctx.ip.map(|ip| ip.to_string()))
    .bind(ctx.request_id.as_deref())
    .execute(pool)
    .await;
    if let Err(e) = result {
        tracing::error!(error = %e, action = event.action, "writing a security audit event failed");
    }
}

/// Probes that answer 401 as a normal outcome and are not access attempts.
fn is_expected_401(method: &Method, path: &str) -> bool {
    (method == Method::GET && path == "/api/v1/auth/session") || path == "/api/v1/auth/login"
}

/// Middleware: every 401/403 answer under `/api/` becomes an `access_denied` event (AC-08).
pub async fn access_denied(
    State(state): State<AppState>,
    request: Request,
    next: Next,
) -> Response {
    let method = request.method().clone();
    let path = request.uri().path().to_owned();
    let ctx = request
        .extensions()
        .get::<RequestContext>()
        .cloned()
        .unwrap_or_default();
    let token = crate::routes::auth::session_token(request.headers());
    let response = next.run(request).await;
    let status = response.status();
    let denied = status == StatusCode::UNAUTHORIZED || status == StatusCode::FORBIDDEN;
    if denied
        && path.starts_with("/api/")
        && !(status == StatusCode::UNAUTHORIZED && is_expected_401(&method, &path))
    {
        let actor = match &token {
            Some(t) => crate::routes::auth::username_for(&state, t)
                .await
                .unwrap_or_else(|| ANONYMOUS.to_owned()),
            None => ANONYMOUS.to_owned(),
        };
        record(
            state.pool(),
            &ctx,
            SecurityEvent {
                action: "access_denied",
                actor: &actor,
                object_id: Some(&path),
                detail: json!({ "method": method.as_str(), "status": status.as_u16() }),
            },
        )
        .await;
    }
    response
}
