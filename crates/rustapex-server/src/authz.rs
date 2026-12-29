//! Authentication of platform callers and the single authorization function (E07-005,
//! E07-006, E07-010).
//!
//! **Platform API** (`/api/v1/applications`, `/api/v1/metadata`): the caller is a
//! [`Principal`], identified by either
//!
//! - `Authorization: Bearer rpx_…` — a personal API token (CLI, CI), or
//! - the session cookie — a signed-in user (Builder); state-changing requests also need the
//!   CSRF token (see `security::csrf`).
//!
//! A malformed or unknown bearer token is rejected outright; it never falls back to the
//! cookie. [`require_platform`] then checks the permission implied by the HTTP method
//! (`GET`/`HEAD` → `apps:read`, anything else → `apps:write`); handlers that need more ask for
//! it with [`Principal::require`]. No credentials → 401, insufficient permission → 403.
//!
//! **Runtime** (`/api/v1/runtime`): [`allows`] decides every page, region, item and button
//! from the viewer's application roles, read fresh from the database on every request.

use std::collections::{BTreeSet, HashSet};

use axum::extract::{FromRequestParts, Request, State};
use axum::http::request::Parts;
use axum::http::{HeaderMap, Method, header::AUTHORIZATION};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use rustapex_auth::{ApiToken, AuditActor, Permission, PlatformRole, User, permissions_of};
use rustapex_metadata::model::Authorization;
use uuid::Uuid;

use crate::error::{ApiError, ApiResult};
use crate::security::RequestContext;
use crate::state::AppState;
use crate::store::AuditContext;

/// How a platform caller proved who they are.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Credential {
    Session,
    ApiToken { id: Uuid, scopes: Vec<Permission> },
}

/// An authenticated platform caller.
#[derive(Debug, Clone)]
pub struct Principal {
    pub user: User,
    pub platform_roles: Vec<PlatformRole>,
    pub credential: Credential,
}

impl Principal {
    /// What this caller may do now: the permissions of their platform roles, limited to the
    /// token's scopes when they use an API token.
    #[must_use]
    pub fn permissions(&self) -> BTreeSet<Permission> {
        let mut granted = permissions_of(&self.platform_roles);
        granted.extend(Permission::BASELINE);
        match &self.credential {
            Credential::Session => granted,
            Credential::ApiToken { scopes, .. } => {
                granted.into_iter().filter(|p| scopes.contains(p)).collect()
            }
        }
    }

    #[must_use]
    pub fn can(&self, permission: Permission) -> bool {
        self.permissions().contains(&permission)
    }

    /// `403 forbidden` unless the caller holds `permission`.
    pub fn require(&self, permission: Permission) -> ApiResult<()> {
        if self.can(permission) {
            Ok(())
        } else {
            Err(ApiError::Forbidden(format!(
                "this action needs the `{permission}` permission ({})",
                holders(permission)
            )))
        }
    }

    /// Audit identity for changes made by this caller.
    #[must_use]
    pub fn audit_actor(&self, ctx: &RequestContext) -> AuditActor {
        AuditActor {
            name: self.user.username.clone(),
            id: Some(self.user.id),
            ip_address: ctx.ip.map(|ip| ip.to_string()),
            correlation_id: ctx.request_id.clone(),
        }
    }
}

/// Human-readable list of the platform roles that grant `permission` (for error messages).
fn holders(permission: Permission) -> String {
    let roles: Vec<&str> = PlatformRole::ALL
        .into_iter()
        .filter(|r| r.permissions().contains(&permission))
        .map(PlatformRole::as_str)
        .collect();
    match &roles[..] {
        [one] => format!("platform role {one}"),
        many => format!("platform roles {}", many.join(", ")),
    }
}

/// The platform caller of this request, if any credentials were presented.
///
/// `Err(Unauthorized)` for a presented but unusable bearer token; `Ok(None)` when nothing
/// usable was presented (no header, no valid session).
pub async fn authenticate(state: &AppState, headers: &HeaderMap) -> ApiResult<Option<Principal>> {
    if let Some(value) = headers.get(AUTHORIZATION) {
        let presented = value
            .to_str()
            .ok()
            .and_then(|v| v.strip_prefix("Bearer "))
            .and_then(ApiToken::parse)
            .ok_or(ApiError::Unauthorized)?;
        let info = state
            .tokens()
            .validate(&presented)
            .await
            .map_err(crate::routes::auth::auth_error)?
            .ok_or(ApiError::Unauthorized)?;
        let user = state
            .users()
            .get(info.user_id)
            .await
            .map_err(crate::routes::auth::auth_error)?
            .ok_or(ApiError::Unauthorized)?;
        return Ok(Some(
            principal(
                state,
                user,
                Credential::ApiToken {
                    id: info.id,
                    scopes: info.scopes.0,
                },
            )
            .await?,
        ));
    }
    match crate::routes::auth::signed_in(state, headers).await? {
        Some((user, _, _)) => Ok(Some(principal(state, user, Credential::Session).await?)),
        None => Ok(None),
    }
}

async fn principal(state: &AppState, user: User, credential: Credential) -> ApiResult<Principal> {
    let platform_roles = state
        .roles()
        .platform_roles(user.id)
        .await
        .map_err(crate::routes::auth::auth_error)?;
    Ok(Principal {
        user,
        platform_roles,
        credential,
    })
}

/// Middleware for the platform API: authenticates the caller, checks the permission implied
/// by the method and stores the [`Principal`] in the request extensions (and in the response
/// extensions, so the `access_denied` audit can name the caller).
pub async fn require_platform(
    State(state): State<AppState>,
    mut request: Request,
    next: Next,
) -> Response {
    let principal = match authenticate(&state, request.headers()).await {
        Ok(Some(p)) => p,
        Ok(None) => return ApiError::Unauthorized.into_response(),
        Err(e) => return e.into_response(),
    };
    let needed = if matches!(*request.method(), Method::GET | Method::HEAD) {
        Permission::AppsRead
    } else {
        Permission::AppsWrite
    };
    let mut response = match principal.require(needed) {
        Ok(()) => {
            request.extensions_mut().insert(principal.clone());
            next.run(request).await
        }
        Err(e) => e.into_response(),
    };
    response.extensions_mut().insert(principal);
    response
}

/// Extractor for handlers behind [`require_platform`].
#[derive(Debug, Clone)]
pub struct Caller(pub Principal);

impl<S: Send + Sync> FromRequestParts<S> for Caller {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, _state: &S) -> Result<Self, Self::Rejection> {
        parts
            .extensions
            .get::<Principal>()
            .cloned()
            .map(Self)
            .ok_or(ApiError::Unauthorized)
    }
}

/// Extracts the audit context (acting user, request id, client address) for a platform API
/// request. Only available behind [`require_platform`].
#[derive(Debug)]
pub struct Audit(pub AuditContext);

impl<S: Send + Sync> FromRequestParts<S> for Audit {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, Self::Rejection> {
        let Caller(principal) = Caller::from_request_parts(parts, state).await?;
        let ctx = parts
            .extensions
            .get::<RequestContext>()
            .cloned()
            .unwrap_or_default();
        Ok(Self(AuditContext {
            actor: principal.user.username,
            actor_id: Some(principal.user.id),
            correlation_id: ctx.request_id,
            ip_address: ctx.ip.map(|ip| ip.to_string()),
        }))
    }
}

/// **The** authorization decision for runtime objects (application pages, regions, items,
/// buttons and the data endpoints behind them): an object without an `authorization` block
/// is open to everyone who may open the application; otherwise the viewer needs at least one
/// of the listed roles.
#[must_use]
pub fn allows(roles: &HashSet<String>, authorization: Option<&Authorization>) -> bool {
    authorization.is_none_or(|a| a.roles.iter().any(|r| roles.contains(r)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn auth(roles: &[&str]) -> Authorization {
        Authorization {
            roles: roles.iter().map(|r| (*r).to_owned()).collect(),
        }
    }

    fn roles(r: &[&str]) -> HashSet<String> {
        r.iter().map(|r| (*r).to_owned()).collect()
    }

    #[test]
    fn allows_is_any_of() {
        assert!(allows(&roles(&[]), None));
        assert!(allows(&roles(&["A"]), None));
        assert!(!allows(&roles(&[]), Some(&auth(&["A"]))));
        assert!(!allows(&roles(&["B"]), Some(&auth(&["A"]))));
        assert!(allows(&roles(&["A"]), Some(&auth(&["A", "B"]))));
        assert!(allows(&roles(&["B", "C"]), Some(&auth(&["A", "B"]))));
        // Case matters: role names are exact identifiers.
        assert!(!allows(&roles(&["a"]), Some(&auth(&["A"]))));
    }

    #[test]
    fn holders_names_roles() {
        assert_eq!(holders(Permission::RolesManage), "platform role ADMIN");
        assert_eq!(
            holders(Permission::AppsRead),
            "platform roles ADMIN, DEVELOPER, AUDITOR"
        );
    }
}
