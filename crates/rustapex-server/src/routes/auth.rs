//! Sign-in, session and sign-out (E07-003, E07-004).
//!
//! ```text
//! POST /api/v1/auth/login     {"username","password"} → user, CSRF token, session cookie
//! GET  /api/v1/auth/session   current user, CSRF token and session deadlines, or 401
//! POST /api/v1/auth/logout    ends the session (idempotent), clears the cookie
//! *    /api/v1/auth/tokens    personal API tokens (see `tokens`)
//! ```
//!
//! Failed sign-ins always answer `401 invalid_credentials` with the same message, whether
//! the user is unknown, disabled or the password is wrong. Repeated failures per username
//! and per client IP are throttled with `429` + `Retry-After` (E07-008).

use axum::extract::State;
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json};
use rustapex_auth::{
    AuthError, ClientInfo, Password, Session, SessionToken, User, clear_session_cookie,
    session_cookie, token_from_cookie_header,
};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::error::{ApiError, ApiResult};
use crate::security::audit::{self, SecurityEvent};
use crate::security::{RequestContext, retry_after_secs};
use crate::state::AppState;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

/// Longest username accepted for a sign-in attempt (longer ones cannot exist).
const MAX_USERNAME: usize = 200;
/// Longest password accepted (matches the password policy; bounds hashing cost).
const MAX_PASSWORD_BYTES: usize = 1024;

pub fn router() -> OpenApiRouter<AppState> {
    OpenApiRouter::new()
        .routes(routes!(login))
        .routes(routes!(current_session))
        .routes(routes!(logout))
        .merge(super::tokens::router())
}

/// The session token from the request cookies, if well-formed.
pub(crate) fn session_token(headers: &HeaderMap) -> Option<SessionToken> {
    headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .find_map(token_from_cookie_header)
}

/// The signed-in user for this request, if the session is valid.
pub(crate) async fn signed_in(
    state: &AppState,
    headers: &HeaderMap,
) -> ApiResult<Option<(User, Session, SessionToken)>> {
    let Some(token) = session_token(headers) else {
        return Ok(None);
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
            return Ok(None);
        }
    };
    let user = state
        .users()
        .get(session.user_id)
        .await
        .map_err(auth_error)?;
    Ok(user.map(|u| (u, session, token)))
}

/// User (id, username) behind a token in any state; for audit attribution only.
pub(crate) async fn user_for(
    state: &AppState,
    token: &SessionToken,
) -> Option<(uuid::Uuid, String)> {
    let id = state.sessions().user_of(token).await.ok()??;
    state
        .users()
        .get(id)
        .await
        .ok()?
        .map(|u| (u.id, u.username))
}

fn with_cookie(mut res: Response, cookie: &str) -> Response {
    if let Ok(v) = HeaderValue::from_str(cookie) {
        res.headers_mut().append(header::SET_COOKIE, v);
    }
    res
}

/// 401 that also tells the browser to drop a dead cookie.
fn signed_out(message: &str) -> Response {
    with_cookie(
        ApiError::AuthenticationRequired(message.to_owned()).into_response(),
        &clear_session_cookie(),
    )
}

fn rfc3339(t: time::OffsetDateTime) -> String {
    t.format(&time::format_description::well_known::Rfc3339)
        .unwrap_or_default()
}

/// Session payload: the user, their platform roles (for showing the Builder; the server
/// re-checks on every call), the CSRF token and the session deadlines.
async fn session_body(
    state: &AppState,
    user: &User,
    session: &Session,
    token: &SessionToken,
) -> ApiResult<Value> {
    let platform_roles = state
        .roles()
        .platform_roles(user.id)
        .await
        .map_err(auth_error)?;
    Ok(json!({
        "user": user,
        "platform_roles": platform_roles,
        "csrf_token": token.csrf_token(),
        "session": {
            "created_at": rfc3339(session.created_at),
            "idle_expires_at": rfc3339(session.idle_expires_at),
            "absolute_expires_at": rfc3339(session.absolute_expires_at),
        }
    }))
}

/// Sign-in request. Deliberately not `Debug`: it holds a password.
#[derive(Deserialize)]
struct LoginRequest {
    username: String,
    password: String,
}

#[utoipa::path(
    post,
    path = "/login",
    tag = "auth",
    operation_id = "auth_login",
    summary = "Sign in with username and password; sets the session cookie",
    request_body(content = Object, content_type = "application/json"),
    responses((status = 200, description = "Signed in: user, CSRF token, session deadlines", body = Object)),
)]
async fn login(
    State(state): State<AppState>,
    Extension(ctx): Extension<RequestContext>,
    headers: HeaderMap,
    Json(body): Json<LoginRequest>,
) -> ApiResult<Response> {
    let username: String = body
        .username
        .trim()
        .chars()
        .take(MAX_USERNAME + 1)
        .collect();
    let client = ctx.client_key();
    let failed = |reason: &'static str| SecurityEvent {
        action: "login_failed",
        actor: audit::ANONYMOUS,
        actor_id: None,
        object_id: Some(&username),
        detail: json!({ "reason": reason }),
    };

    if let Some(wait) = state.login_throttle().check(&client, &username) {
        audit::record(state.pool(), &ctx, failed("throttled")).await;
        return Err(ApiError::TooManyRequests {
            retry_after: retry_after_secs(wait),
        });
    }
    if username.is_empty()
        || username.chars().count() > MAX_USERNAME
        || body.password.len() > MAX_PASSWORD_BYTES
    {
        state.login_throttle().failure(&client, &username);
        audit::record(state.pool(), &ctx, failed("malformed")).await;
        return Err(ApiError::InvalidCredentials);
    }

    let password = Password::new(body.password);
    let user = match state.users().authenticate(&username, &password).await {
        Ok(user) => user,
        Err(e @ (AuthError::InvalidCredentials | AuthError::Disabled)) => {
            state.login_throttle().failure(&client, &username);
            let reason = if matches!(e, AuthError::Disabled) {
                "disabled"
            } else {
                "invalid_credentials"
            };
            audit::record(state.pool(), &ctx, failed(reason)).await;
            return Err(ApiError::InvalidCredentials);
        }
        Err(e) => return Err(auth_error(e)),
    };
    state.login_throttle().success(&username);

    // Never reuse a session the browser already had (session fixation).
    if let Some(old) = session_token(&headers) {
        state
            .sessions()
            .revoke(&old, "replaced_by_login")
            .await
            .map_err(auth_error)?;
    }
    let (token, session) = state
        .sessions()
        .create(
            user.id,
            &ClientInfo {
                ip_address: ctx.ip.map(|ip| ip.to_string()),
                user_agent: ctx.user_agent.clone(),
            },
        )
        .await
        .map_err(auth_error)?;
    audit::record(
        state.pool(),
        &ctx,
        SecurityEvent {
            action: "login",
            actor: &user.username,
            actor_id: Some(user.id),
            object_id: Some(&user.username),
            detail: json!({ "session_id": session.id }),
        },
    )
    .await;
    let cookie = session_cookie(&token, &state.sessions().config());
    Ok(with_cookie(
        Json(session_body(&state, &user, &session, &token).await?).into_response(),
        &cookie,
    ))
}

#[utoipa::path(
    get,
    path = "/session",
    tag = "auth",
    operation_id = "auth_current_session",
    summary = "The signed-in user, CSRF token and session deadlines",
    responses((status = 200, description = "Current session", body = Object)),
    security(("session" = [])),
)]
async fn current_session(State(state): State<AppState>, headers: HeaderMap) -> ApiResult<Response> {
    if session_token(&headers).is_none() {
        return Ok(signed_out("not signed in"));
    }
    Ok(match signed_in(&state, &headers).await? {
        Some((user, session, token)) => {
            Json(session_body(&state, &user, &session, &token).await?).into_response()
        }
        None => signed_out("your session has ended; sign in again"),
    })
}

#[utoipa::path(
    post,
    path = "/logout",
    tag = "auth",
    operation_id = "auth_logout",
    summary = "Sign out and revoke the session",
    responses((status = 204, description = "Signed out")),
    security(("session" = [], "csrf" = [])),
)]
async fn logout(
    State(state): State<AppState>,
    Extension(ctx): Extension<RequestContext>,
    headers: HeaderMap,
) -> ApiResult<Response> {
    if let Some(token) = session_token(&headers) {
        let actor = user_for(&state, &token).await;
        let ended = state
            .sessions()
            .revoke(&token, "logout")
            .await
            .map_err(auth_error)?;
        if ended {
            let (actor_id, actor) = actor.map_or_else(
                || (None, audit::ANONYMOUS.to_owned()),
                |(id, name)| (Some(id), name),
            );
            audit::record(
                state.pool(),
                &ctx,
                SecurityEvent {
                    action: "logout",
                    actor: &actor,
                    actor_id,
                    object_id: Some(&actor),
                    detail: json!({}),
                },
            )
            .await;
        }
    }
    Ok(with_cookie(
        StatusCode::NO_CONTENT.into_response(),
        &clear_session_cookie(),
    ))
}

pub(crate) fn auth_error(e: AuthError) -> ApiError {
    ApiError::Internal(anyhow::Error::new(e))
}
