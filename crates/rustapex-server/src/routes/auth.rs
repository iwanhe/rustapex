//! Session endpoints (E07-004). Sign-in (`POST /api/v1/auth/login`) arrives with E07-003.
//!
//! ```text
//! GET  /api/v1/auth/session   current user and session deadlines, or 401
//! POST /api/v1/auth/logout    ends the session (idempotent), clears the cookie
//! ```

use axum::extract::State;
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use rustapex_auth::{SessionToken, clear_session_cookie, token_from_cookie_header};
use serde_json::json;

use crate::error::{ApiError, ApiResult};
use crate::state::AppState;

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/session", get(current_session))
        .route("/logout", post(logout))
}

fn session_token(headers: &HeaderMap) -> Option<SessionToken> {
    headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .find_map(token_from_cookie_header)
}

/// 401 that also tells the browser to drop a dead cookie.
fn signed_out(message: &str) -> Response {
    let mut res = ApiError::AuthenticationRequired(message.to_owned()).into_response();
    if let Ok(v) = HeaderValue::from_str(&clear_session_cookie()) {
        res.headers_mut().append(header::SET_COOKIE, v);
    }
    res
}

async fn current_session(State(state): State<AppState>, headers: HeaderMap) -> ApiResult<Response> {
    let Some(token) = session_token(&headers) else {
        return Ok(signed_out("not signed in"));
    };
    let session = match state
        .sessions()
        .validate(&token)
        .await
        .map_err(auth_error)?
    {
        Ok(s) => s,
        Err(reason) => {
            // The reason (expired, revoked …) is logged, never the token.
            tracing::debug!(%reason, "session rejected");
            return Ok(signed_out("your session has ended; sign in again"));
        }
    };
    let user = state
        .users()
        .get(session.user_id)
        .await
        .map_err(auth_error)?
        .ok_or_else(|| ApiError::AuthenticationRequired("not signed in".to_owned()))?;
    let fmt = |t: time::OffsetDateTime| {
        t.format(&time::format_description::well_known::Rfc3339)
            .unwrap_or_default()
    };
    Ok(Json(json!({
        "user": user,
        "session": {
            "created_at": fmt(session.created_at),
            "idle_expires_at": fmt(session.idle_expires_at),
            "absolute_expires_at": fmt(session.absolute_expires_at),
        }
    }))
    .into_response())
}

async fn logout(State(state): State<AppState>, headers: HeaderMap) -> ApiResult<Response> {
    if let Some(token) = session_token(&headers) {
        state
            .sessions()
            .revoke(&token, "logout")
            .await
            .map_err(auth_error)?;
    }
    let mut res = StatusCode::NO_CONTENT.into_response();
    if let Ok(v) = HeaderValue::from_str(&clear_session_cookie()) {
        res.headers_mut().append(header::SET_COOKIE, v);
    }
    Ok(res)
}

pub(crate) fn auth_error(e: rustapex_auth::AuthError) -> ApiError {
    ApiError::Internal(anyhow::Error::new(e))
}
