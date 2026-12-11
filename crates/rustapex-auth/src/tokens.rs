//! Personal API tokens for the CLI and CI (E07-010).
//!
//! A token is `rpx_` followed by 64 hex characters (256 random bits). Only its SHA-256 is
//! stored. A token belongs to one user and carries scopes; what it may do on a request is
//! `scopes ∩ permissions of the owner's current platform roles`, so removing a role or
//! disabling the user takes effect on the next request.

use std::fmt;
use std::time::Duration;

use serde::Serialize;
use serde_json::json;
use sha2::{Digest, Sha256};
use sqlx::PgPool;
use time::OffsetDateTime;
use uuid::Uuid;

use crate::AuthError;
use crate::audit::{self, AuditActor, Entry};
use crate::roles::Permission;

/// Prefix of every API token (makes leaked tokens easy to spot with secret scanners).
pub const API_TOKEN_PREFIX: &str = "rpx_";
/// Longest lifetime a token may be given.
pub const MAX_TOKEN_LIFETIME: Duration = Duration::from_secs(365 * 24 * 3600);
/// Minimum time between `last_used_at` updates.
const TOUCH_INTERVAL_SECS: i64 = 60;

/// The secret token value. Never printed; only its hash is stored.
#[derive(Clone, PartialEq, Eq)]
pub struct ApiToken(String);

impl ApiToken {
    fn generate() -> Result<Self, AuthError> {
        let mut bytes = [0u8; 32];
        getrandom::fill(&mut bytes).map_err(|_| AuthError::Random)?;
        Ok(Self(format!("{API_TOKEN_PREFIX}{}", hex::encode(bytes))))
    }

    /// Parses a token presented by a client or configured by an operator.
    #[must_use]
    pub fn parse(value: &str) -> Option<Self> {
        let hex_part = value.trim().strip_prefix(API_TOKEN_PREFIX)?;
        let ok = hex_part.len() == 64 && hex_part.bytes().all(|b| b.is_ascii_hexdigit());
        ok.then(|| {
            Self(format!(
                "{API_TOKEN_PREFIX}{}",
                hex_part.to_ascii_lowercase()
            ))
        })
    }

    /// The raw value, for showing to its owner exactly once.
    #[must_use]
    pub fn expose(&self) -> &str {
        &self.0
    }

    fn hash(&self) -> String {
        hex::encode(Sha256::digest(self.0.as_bytes()))
    }
}

impl fmt::Debug for ApiToken {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("ApiToken(***)")
    }
}

/// Token metadata (never the secret).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, sqlx::FromRow)]
pub struct ApiTokenInfo {
    pub id: Uuid,
    pub user_id: Uuid,
    pub name: String,
    #[sqlx(try_from = "Vec<String>")]
    pub scopes: Scopes,
    pub created_by: String,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
    #[serde(with = "time::serde::rfc3339::option")]
    pub expires_at: Option<OffsetDateTime>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub last_used_at: Option<OffsetDateTime>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub revoked_at: Option<OffsetDateTime>,
}

/// The scopes of a token, sorted and without duplicates.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(transparent)]
pub struct Scopes(pub Vec<Permission>);

impl TryFrom<Vec<String>> for Scopes {
    type Error = AuthError;

    fn try_from(value: Vec<String>) -> Result<Self, Self::Error> {
        let mut scopes = value
            .iter()
            .map(|s| s.parse())
            .collect::<Result<Vec<Permission>, _>>()?;
        scopes.sort();
        scopes.dedup();
        Ok(Self(scopes))
    }
}

/// Request to create a token.
#[derive(Debug, Clone)]
pub struct NewApiToken {
    pub name: String,
    pub scopes: Vec<Permission>,
    /// `None` = never expires (only for the operator-provided bootstrap token).
    pub lifetime: Option<Duration>,
}

const TOKEN_COLUMNS: &str =
    "id, user_id, name, scopes, created_by, created_at, expires_at, last_used_at, revoked_at";
const T_TOKEN_COLUMNS: &str = "t.id, t.user_id, t.name, t.scopes, t.created_by, t.created_at, t.expires_at, t.last_used_at, t.revoked_at";

/// API token administration and validation.
#[derive(Debug, Clone)]
pub struct ApiTokenStore {
    pool: PgPool,
}

impl ApiTokenStore {
    #[must_use]
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }

    /// Creates a new random token for `user_id`. The secret is returned once and never again.
    pub async fn create(
        &self,
        user_id: Uuid,
        new: &NewApiToken,
        actor: &AuditActor,
    ) -> Result<(ApiToken, ApiTokenInfo), AuthError> {
        let token = ApiToken::generate()?;
        let info = self
            .insert(user_id, &token, new, actor)
            .await?
            .ok_or(AuthError::Random)?;
        Ok((token, info))
    }

    /// Registers an operator-provided token (bootstrap). Returns `None` when a token with this
    /// value is already known, in any state — so a revoked bootstrap token stays revoked.
    pub async fn register(
        &self,
        user_id: Uuid,
        token: &ApiToken,
        new: &NewApiToken,
        actor: &AuditActor,
    ) -> Result<Option<ApiTokenInfo>, AuthError> {
        self.insert(user_id, token, new, actor).await
    }

    async fn insert(
        &self,
        user_id: Uuid,
        token: &ApiToken,
        new: &NewApiToken,
        actor: &AuditActor,
    ) -> Result<Option<ApiTokenInfo>, AuthError> {
        let name = new.name.trim();
        if name.is_empty() || name.chars().count() > 100 {
            return Err(AuthError::InvalidTokenName);
        }
        let mut scopes = new.scopes.clone();
        scopes.sort();
        scopes.dedup();
        if scopes.is_empty() {
            return Err(AuthError::UnknownScope);
        }
        if new
            .lifetime
            .is_some_and(|l| l > MAX_TOKEN_LIFETIME || l.is_zero())
        {
            return Err(AuthError::InvalidLifetime);
        }
        let expires_at = new.lifetime.map(|l| OffsetDateTime::now_utc() + l);
        let scope_names: Vec<&str> = scopes.iter().map(|s| s.as_str()).collect();
        let mut tx = self.pool.begin().await?;
        let owner: Option<String> =
            sqlx::query_scalar("select username from platform_users where id = $1")
                .bind(user_id)
                .fetch_optional(&mut *tx)
                .await?;
        let owner = owner.ok_or(AuthError::NotFound)?;
        let sql = sqlx::AssertSqlSafe(format!(
            "insert into api_tokens (id, user_id, name, token_hash, scopes, created_by, expires_at)
             values ($1, $2, $3, $4, $5, $6, $7)
             on conflict (token_hash) do nothing
             returning {TOKEN_COLUMNS}"
        ));
        let info: Option<ApiTokenInfo> = sqlx::query_as(sql)
            .bind(rustapex_core::new_id())
            .bind(user_id)
            .bind(name)
            .bind(token.hash())
            .bind(&scope_names)
            .bind(&actor.name)
            .bind(expires_at)
            .fetch_optional(&mut *tx)
            .await?;
        if let Some(info) = &info {
            audit::write(
                &mut tx,
                actor,
                Entry {
                    action: "api_token_create",
                    object_type: "api_token",
                    object_id: &info.id.to_string(),
                    application_id: None,
                    old: None,
                    new: Some(json!({
                        "owner": owner,
                        "name": info.name,
                        "scopes": info.scopes,
                        "expires_at": info.expires_at.map(rfc3339),
                    })),
                },
            )
            .await?;
        }
        tx.commit().await?;
        Ok(info)
    }

    /// The token's metadata if it is usable now: known, not revoked, not expired, and its
    /// owner is active. Records the time of use (at most once a minute).
    pub async fn validate(&self, token: &ApiToken) -> Result<Option<ApiTokenInfo>, AuthError> {
        let sql = sqlx::AssertSqlSafe(format!(
            "select {T_TOKEN_COLUMNS} from api_tokens t join platform_users u on u.id = t.user_id
              where t.token_hash = $1
                and t.revoked_at is null
                and (t.expires_at is null or t.expires_at > now())
                and u.status = 'active'"
        ));
        let info: Option<ApiTokenInfo> = sqlx::query_as(sql)
            .bind(token.hash())
            .fetch_optional(&self.pool)
            .await?;
        if let Some(info) = &info {
            let stale = info.last_used_at.is_none_or(|t| {
                (OffsetDateTime::now_utc() - t).whole_seconds() >= TOUCH_INTERVAL_SECS
            });
            if stale {
                sqlx::query("update api_tokens set last_used_at = now() where id = $1")
                    .bind(info.id)
                    .execute(&self.pool)
                    .await?;
            }
        }
        Ok(info)
    }

    /// Tokens of a user, newest first (revoked ones included).
    pub async fn list(&self, user_id: Uuid) -> Result<Vec<ApiTokenInfo>, AuthError> {
        let sql = sqlx::AssertSqlSafe(format!(
            "select {TOKEN_COLUMNS} from api_tokens where user_id = $1 order by created_at desc, id desc"
        ));
        Ok(sqlx::query_as(sql)
            .bind(user_id)
            .fetch_all(&self.pool)
            .await?)
    }

    /// Revokes a token. With `owner`, only that user's token is affected. Returns `false` if
    /// no matching active token exists.
    pub async fn revoke(
        &self,
        id: Uuid,
        owner: Option<Uuid>,
        actor: &AuditActor,
    ) -> Result<bool, AuthError> {
        let mut tx = self.pool.begin().await?;
        let revoked: Option<(String,)> = sqlx::query_as(
            "update api_tokens set revoked_at = now()
              where id = $1 and revoked_at is null and ($2::uuid is null or user_id = $2)
             returning name",
        )
        .bind(id)
        .bind(owner)
        .fetch_optional(&mut *tx)
        .await?;
        if let Some((name,)) = &revoked {
            audit::write(
                &mut tx,
                actor,
                Entry {
                    action: "api_token_revoke",
                    object_type: "api_token",
                    object_id: &id.to_string(),
                    application_id: None,
                    old: Some(json!({ "name": name })),
                    new: None,
                },
            )
            .await?;
        }
        tx.commit().await?;
        Ok(revoked.is_some())
    }
}

fn rfc3339(t: OffsetDateTime) -> String {
    t.format(&time::format_description::well_known::Rfc3339)
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    #[test]
    fn tokens_are_prefixed_random_and_never_printed() {
        let a = ApiToken::generate().unwrap();
        let b = ApiToken::generate().unwrap();
        assert_ne!(a, b);
        assert!(a.expose().starts_with(API_TOKEN_PREFIX));
        assert_eq!(a.expose().len(), 68);
        assert_eq!(format!("{a:?}"), "ApiToken(***)");
        assert_eq!(ApiToken::parse(a.expose()), Some(a));
    }

    #[test]
    fn parses_only_well_formed_tokens() {
        let hex = "ab".repeat(32);
        assert!(ApiToken::parse(&format!("rpx_{hex}")).is_some());
        assert_eq!(
            ApiToken::parse(&format!("rpx_{}", hex.to_uppercase())),
            ApiToken::parse(&format!("rpx_{hex}"))
        );
        assert!(ApiToken::parse(&hex).is_none());
        assert!(ApiToken::parse(&format!("rpx_{}", &hex[1..])).is_none());
        assert!(ApiToken::parse(&format!("rpx_{}zz", &hex[2..])).is_none());
        assert!(ApiToken::parse("").is_none());
    }

    #[test]
    fn scopes_parse_sorted_and_deduplicated() {
        let s = Scopes::try_from(vec![
            "apps:write".to_owned(),
            "apps:read".to_owned(),
            "apps:write".to_owned(),
        ])
        .unwrap();
        assert_eq!(s.0, vec![Permission::AppsRead, Permission::AppsWrite]);
        assert!(Scopes::try_from(vec!["root".to_owned()]).is_err());
    }
}
