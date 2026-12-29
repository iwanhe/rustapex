//! Personal API tokens of the signed-in user (E07-010).
//!
//! ```text
//! GET    /api/v1/auth/tokens        own tokens (session or token)
//! POST   /api/v1/auth/tokens        {"name", "scopes"?, "expires_in_days"?} → secret, once (session only)
//! DELETE /api/v1/auth/tokens/{id}   revoke an own token (session or token)
//! ```
//!
//! Scopes default to everything the user may do: what their platform roles allow, plus `data:api`
//! (the application REST API, which every user may call within their application roles). They
//! may not exceed it.
//! Tokens expire after 90 days unless `expires_in_days` (1–365) says otherwise. A token
//! cannot create tokens: creation needs an interactive session (and its CSRF token).

use std::time::Duration;

use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::{Extension, Json};
use rustapex_auth::{AuthError, NewApiToken, Permission};
use serde::Deserialize;
use serde_json::{Value, json};
use uuid::Uuid;

use crate::authz::{Credential, Principal, authenticate};
use crate::error::{ApiError, ApiResult};
use crate::routes::auth::auth_error;
use crate::security::RequestContext;
use crate::state::AppState;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

const DEFAULT_LIFETIME_DAYS: u64 = 90;

pub fn router() -> OpenApiRouter<AppState> {
    OpenApiRouter::new()
        .routes(routes!(list, create))
        .routes(routes!(revoke))
}

async fn caller(state: &AppState, headers: &HeaderMap) -> ApiResult<Principal> {
    authenticate(state, headers)
        .await?
        .ok_or_else(|| ApiError::AuthenticationRequired("sign in first".to_owned()))
}

#[utoipa::path(
    get,
    path = "/tokens",
    tag = "tokens",
    operation_id = "tokens_list",
    summary = "The caller's personal API tokens (never their secrets)",
    responses((status = 200, description = "Tokens", body = Object)),
    security(("api_token" = []), ("session" = [])),
)]
async fn list(State(state): State<AppState>, headers: HeaderMap) -> ApiResult<Json<Value>> {
    let me = caller(&state, &headers).await?;
    let tokens = state.tokens().list(me.user.id).await.map_err(auth_error)?;
    Ok(Json(json!({ "tokens": tokens })))
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct CreateRequest {
    name: String,
    #[serde(default)]
    scopes: Option<Vec<String>>,
    #[serde(default)]
    expires_in_days: Option<u64>,
}

#[utoipa::path(
    post,
    path = "/tokens",
    tag = "tokens",
    operation_id = "tokens_create",
    summary = "Create a personal API token; the secret is returned once",
    request_body(content = Object, content_type = "application/json"),
    responses((status = 201, description = "Token created, with its secret", body = Object)),
    security(("api_token" = []), ("session" = [], "csrf" = [])),
)]
async fn create(
    State(state): State<AppState>,
    Extension(ctx): Extension<RequestContext>,
    headers: HeaderMap,
    Json(body): Json<CreateRequest>,
) -> ApiResult<(StatusCode, Json<Value>)> {
    let me = caller(&state, &headers).await?;
    if me.credential != Credential::Session {
        return Err(ApiError::Forbidden(
            "API tokens can only be created from a signed-in session".to_owned(),
        ));
    }
    // Every user may hold `data:api` (the REST API); the other scopes come from platform roles.
    let allowed = me.permissions();
    let scopes: Vec<Permission> = match body.scopes {
        None => allowed.iter().copied().collect(),
        Some(names) => names
            .iter()
            .map(|n| n.parse::<Permission>())
            .collect::<Result<_, _>>()
            .map_err(|e| ApiError::BadRequest(e.to_string()))?,
    };
    if let Some(extra) = scopes.iter().find(|s| !allowed.contains(s)) {
        return Err(ApiError::Forbidden(format!(
            "your platform roles do not allow the scope `{extra}`"
        )));
    }
    let days = body.expires_in_days.unwrap_or(DEFAULT_LIFETIME_DAYS);
    let new = NewApiToken {
        name: body.name,
        scopes,
        lifetime: Some(Duration::from_secs(days.saturating_mul(24 * 3600))),
    };
    let (token, info) = state
        .tokens()
        .create(me.user.id, &new, &me.audit_actor(&ctx))
        .await
        .map_err(|e| match e {
            AuthError::InvalidTokenName | AuthError::InvalidLifetime | AuthError::UnknownScope => {
                ApiError::BadRequest(e.to_string())
            }
            other => auth_error(other),
        })?;
    Ok((
        StatusCode::CREATED,
        Json(json!({
            "token": token.expose(),
            "info": info,
            "notice": "store this token now: it is shown only once",
        })),
    ))
}

#[utoipa::path(
    delete,
    path = "/tokens/{id}",
    tag = "tokens",
    operation_id = "tokens_revoke",
    summary = "Revoke one of the caller's tokens",
    responses((status = 204, description = "Revoked")),
    security(("api_token" = []), ("session" = [], "csrf" = [])),
)]
async fn revoke(
    State(state): State<AppState>,
    Extension(ctx): Extension<RequestContext>,
    headers: HeaderMap,
    Path(id): Path<Uuid>,
) -> ApiResult<StatusCode> {
    let me = caller(&state, &headers).await?;
    let revoked = state
        .tokens()
        .revoke(id, Some(me.user.id), &me.audit_actor(&ctx))
        .await
        .map_err(auth_error)?;
    if revoked {
        Ok(StatusCode::NO_CONTENT)
    } else {
        Err(ApiError::NotFound("token not found".to_owned()))
    }
}
