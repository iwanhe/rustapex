//! Interim platform-API authentication (ADR-0009).
//!
//! Until epic E07 delivers users, sessions and RBAC, every platform API call must carry
//! `Authorization: Bearer <RUSTAPEX_ADMIN_TOKEN>`. The comparison is constant-time.

use axum::extract::{Request, State};
use axum::http::header::AUTHORIZATION;
use axum::middleware::Next;
use axum::response::Response;
use subtle::ConstantTimeEq;

use crate::error::ApiError;
use crate::state::AppState;

/// Identity recorded in the audit trail for admin-token requests.
pub const ADMIN_ACTOR: &str = "platform-admin";

pub async fn require_admin(
    State(state): State<AppState>,
    request: Request,
    next: Next,
) -> Result<Response, ApiError> {
    let Some(expected) = state.admin_token() else {
        return Err(ApiError::AdminDisabled);
    };
    let presented = request
        .headers()
        .get(AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .map(str::trim)
        .unwrap_or_default();
    if presented.is_empty() || !bool::from(presented.as_bytes().ct_eq(expected.expose())) {
        return Err(ApiError::Unauthorized);
    }
    Ok(next.run(request).await)
}
