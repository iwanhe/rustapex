pub mod applications;
pub mod auth;
pub mod health;
pub mod runtime;

use std::net::SocketAddr;

use axum::extract::{ConnectInfo, FromRequestParts};
use axum::http::request::Parts;

use crate::error::ApiError;
use crate::store::AuditContext;

pub async fn not_found() -> ApiError {
    ApiError::NotFound("route not found".to_owned())
}

/// Extracts the audit context (actor, request id, client address) for a request.
///
/// The actor is fixed to the admin identity until E07 introduces user sessions.
#[derive(Debug)]
pub struct Audit(pub AuditContext);

impl<S: Send + Sync> FromRequestParts<S> for Audit {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, _state: &S) -> Result<Self, Self::Rejection> {
        let correlation_id = parts
            .headers
            .get("x-request-id")
            .and_then(|v| v.to_str().ok())
            .map(|v| v.chars().take(200).collect());
        let ip_address = parts
            .extensions
            .get::<ConnectInfo<SocketAddr>>()
            .map(|ConnectInfo(addr)| addr.ip().to_string());
        Ok(Self(AuditContext {
            actor: crate::auth::ADMIN_ACTOR.to_owned(),
            correlation_id,
            ip_address,
        }))
    }
}
