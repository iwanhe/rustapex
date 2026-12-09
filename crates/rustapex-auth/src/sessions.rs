//! Server-side sessions (E07-004).
//!
//! The browser holds a random 256-bit token in a `__Host-` cookie (Secure, HttpOnly,
//! SameSite=Lax, Path=/). The database stores only its SHA-256, so a database leak does not
//! reveal usable sessions. A session ends at the first of: idle timeout, absolute timeout,
//! logout, revocation (password reset, user disabled, admin) or rotation.

use std::fmt;
use std::time::Duration;

use sha2::{Digest, Sha256};
use sqlx::{PgPool, Postgres, Transaction};
use time::OffsetDateTime;
use uuid::Uuid;

use crate::AuthError;
use crate::users::UserStatus;

/// Cookie name. The `__Host-` prefix makes browsers require Secure, Path=/ and no Domain.
pub const SESSION_COOKIE: &str = "__Host-rustapex_session";

#[derive(Debug, Clone, Copy)]
pub struct SessionConfig {
    /// Session ends after this long without a request.
    pub idle_timeout: Duration,
    /// Session ends this long after sign-in, whatever the activity.
    pub absolute_timeout: Duration,
    /// Minimum time between `last_seen` updates (limits writes on busy sessions).
    pub touch_interval: Duration,
}

impl Default for SessionConfig {
    fn default() -> Self {
        Self {
            idle_timeout: Duration::from_secs(30 * 60),
            absolute_timeout: Duration::from_secs(12 * 60 * 60),
            touch_interval: Duration::from_secs(60),
        }
    }
}

/// The secret session token. Never printed; only its hash is stored.
#[derive(Clone, PartialEq, Eq)]
pub struct SessionToken(String);

impl SessionToken {
    fn generate() -> Result<Self, AuthError> {
        let mut bytes = [0u8; 32];
        getrandom::fill(&mut bytes).map_err(|_| AuthError::Random)?;
        Ok(Self(hex::encode(bytes)))
    }

    /// Wraps a token received from a client (e.g. a cookie value).
    #[must_use]
    pub fn from_client(value: &str) -> Option<Self> {
        let ok = value.len() == 64 && value.bytes().all(|b| b.is_ascii_hexdigit());
        ok.then(|| Self(value.to_ascii_lowercase()))
    }

    /// The raw value, for writing the cookie only.
    #[must_use]
    pub fn expose(&self) -> &str {
        &self.0
    }

    fn hash(&self) -> String {
        hex::encode(Sha256::digest(self.0.as_bytes()))
    }

    /// The CSRF token bound to this session (E07-007).
    ///
    /// Derived one-way from the session token, so it needs no storage, changes whenever the
    /// session rotates, and reveals nothing about the session token. Clients read it from
    /// the sign-in or session response and send it back in `X-CSRF-Token`.
    #[must_use]
    pub fn csrf_token(&self) -> String {
        let mut h = Sha256::new();
        h.update(b"rustapex-csrf-v1\0");
        h.update(self.0.as_bytes());
        hex::encode(h.finalize())
    }

    /// Constant-time check of a presented CSRF token.
    #[must_use]
    pub fn verify_csrf(&self, presented: &str) -> bool {
        let expected = self.csrf_token();
        let (a, b) = (expected.as_bytes(), presented.trim().as_bytes());
        if a.len() != b.len() {
            return false;
        }
        a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
    }
}

impl fmt::Debug for SessionToken {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("SessionToken(***)")
    }
}

/// A live session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Session {
    pub id: Uuid,
    pub user_id: Uuid,
    pub created_at: OffsetDateTime,
    pub idle_expires_at: OffsetDateTime,
    pub absolute_expires_at: OffsetDateTime,
}

/// Why a token was not accepted. All variants mean "401, sign in again".
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum SessionRejection {
    #[error("unknown session")]
    Unknown,
    #[error("session expired")]
    Expired,
    #[error("session revoked")]
    Revoked,
    #[error("user disabled")]
    UserDisabled,
}

#[derive(Debug, Clone)]
pub struct SessionStore {
    pool: PgPool,
    config: SessionConfig,
}

/// Client details stored with a session (shown to users and in investigations).
#[derive(Debug, Clone, Default)]
pub struct ClientInfo {
    pub ip_address: Option<String>,
    pub user_agent: Option<String>,
}

impl SessionStore {
    #[must_use]
    pub fn new(pool: PgPool, config: SessionConfig) -> Self {
        Self { pool, config }
    }

    #[must_use]
    pub fn config(&self) -> SessionConfig {
        self.config
    }

    /// Starts a session for a signed-in user.
    pub async fn create(
        &self,
        user_id: Uuid,
        client: &ClientInfo,
    ) -> Result<(SessionToken, Session), AuthError> {
        let mut tx = self.pool.begin().await?;
        let created = self.create_in(&mut tx, user_id, client).await?;
        tx.commit().await?;
        Ok(created)
    }

    /// Checks a token. On success the idle deadline slides forward (at most every
    /// `touch_interval`, never past the absolute deadline).
    pub async fn validate(
        &self,
        token: &SessionToken,
    ) -> Result<Result<Session, SessionRejection>, AuthError> {
        type Row = (
            Uuid,
            Uuid,
            OffsetDateTime,
            OffsetDateTime,
            OffsetDateTime,
            OffsetDateTime,
            Option<OffsetDateTime>,
            UserStatus,
            OffsetDateTime,
        );
        let row: Option<Row> = sqlx::query_as(
            "select s.id, s.user_id, s.created_at, s.last_seen_at, s.idle_expires_at, s.absolute_expires_at,
                    s.revoked_at, u.status, now()
               from sessions s
               join platform_users u on u.id = s.user_id
              where s.token_hash = $1",
        )
        .bind(token.hash())
        .fetch_optional(&self.pool)
        .await?;
        let Some((id, user_id, created_at, last_seen, idle_exp, abs_exp, revoked_at, status, now)) =
            row
        else {
            return Ok(Err(SessionRejection::Unknown));
        };
        if revoked_at.is_some() {
            return Ok(Err(SessionRejection::Revoked));
        }
        if now >= idle_exp || now >= abs_exp {
            return Ok(Err(SessionRejection::Expired));
        }
        if status == UserStatus::Disabled {
            return Ok(Err(SessionRejection::UserDisabled));
        }
        let mut idle_expires_at = idle_exp;
        if now - last_seen >= self.config.touch_interval {
            idle_expires_at = sqlx::query_scalar(
                "update sessions
                    set last_seen_at = now(),
                        idle_expires_at = least(now() + make_interval(secs => $2), absolute_expires_at)
                  where id = $1 and revoked_at is null
                 returning idle_expires_at",
            )
            .bind(id)
            .bind(self.config.idle_timeout.as_secs_f64())
            .fetch_optional(&self.pool)
            .await?
            .unwrap_or(idle_exp);
        }
        Ok(Ok(Session {
            id,
            user_id,
            created_at,
            idle_expires_at,
            absolute_expires_at: abs_exp,
        }))
    }

    /// Replaces a session with a fresh token for the same user (sign-in, privilege change).
    /// The old token stops working immediately.
    pub async fn rotate(
        &self,
        token: &SessionToken,
        client: &ClientInfo,
    ) -> Result<Option<(SessionToken, Session)>, AuthError> {
        let mut tx = self.pool.begin().await?;
        let user: Option<Uuid> = sqlx::query_scalar(
            "update sessions set revoked_at = now(), revoked_reason = 'rotated'
              where token_hash = $1 and revoked_at is null and now() < idle_expires_at and now() < absolute_expires_at
             returning user_id",
        )
        .bind(token.hash())
        .fetch_optional(&mut *tx)
        .await?;
        let Some(user_id) = user else { return Ok(None) };
        let created = self.create_in(&mut tx, user_id, client).await?;
        tx.commit().await?;
        Ok(Some(created))
    }

    /// The user a token belongs to, whatever the session's state (for audit attribution).
    /// Has no side effects: unlike [`Self::validate`] it never extends the session.
    pub async fn user_of(&self, token: &SessionToken) -> Result<Option<Uuid>, AuthError> {
        Ok(
            sqlx::query_scalar("select user_id from sessions where token_hash = $1")
                .bind(token.hash())
                .fetch_optional(&self.pool)
                .await?,
        )
    }

    /// Ends one session (logout). Returns `false` if it was already gone.
    pub async fn revoke(&self, token: &SessionToken, reason: &str) -> Result<bool, AuthError> {
        let done = sqlx::query(
            "update sessions set revoked_at = now(), revoked_reason = $2 where token_hash = $1 and revoked_at is null",
        )
        .bind(token.hash())
        .bind(reason)
        .execute(&self.pool)
        .await?;
        Ok(done.rows_affected() > 0)
    }

    /// Ends every session of a user (admin-forced sign-out). Returns how many were ended.
    /// Audited as `session_revoked` when at least one session ended.
    pub async fn revoke_user(
        &self,
        user_id: Uuid,
        reason: &str,
        actor: &str,
    ) -> Result<u64, AuthError> {
        let mut tx = self.pool.begin().await?;
        let n = revoke_user_in(&mut tx, user_id, reason, actor).await?;
        tx.commit().await?;
        Ok(n)
    }

    /// Deletes sessions that ended more than `keep` ago (kept briefly for investigations).
    pub async fn purge_expired(&self, keep: Duration) -> Result<u64, AuthError> {
        let done = sqlx::query(
            "delete from sessions
              where coalesce(revoked_at, least(idle_expires_at, absolute_expires_at)) < now() - make_interval(secs => $1)",
        )
        .bind(keep.as_secs_f64())
        .execute(&self.pool)
        .await?;
        Ok(done.rows_affected())
    }

    async fn create_in(
        &self,
        tx: &mut Transaction<'_, Postgres>,
        user_id: Uuid,
        client: &ClientInfo,
    ) -> Result<(SessionToken, Session), AuthError> {
        let token = SessionToken::generate()?;
        let user_agent: Option<String> = client
            .user_agent
            .as_deref()
            .map(|ua| ua.chars().take(500).collect());
        let (id, created_at, idle_expires_at, absolute_expires_at): (Uuid, OffsetDateTime, OffsetDateTime, OffsetDateTime) =
            sqlx::query_as(
                "insert into sessions (id, token_hash, user_id, idle_expires_at, absolute_expires_at, ip_address, user_agent)
                 values ($1, $2, $3,
                         least(now() + make_interval(secs => $4), now() + make_interval(secs => $5)),
                         now() + make_interval(secs => $5),
                         $6::inet, $7)
                 returning id, created_at, idle_expires_at, absolute_expires_at",
            )
            .bind(rustapex_core::new_id())
            .bind(token.hash())
            .bind(user_id)
            .bind(self.config.idle_timeout.as_secs_f64())
            .bind(self.config.absolute_timeout.as_secs_f64())
            .bind(client.ip_address.as_deref())
            .bind(user_agent)
            .fetch_one(&mut **tx)
            .await?;
        Ok((
            token,
            Session {
                id,
                user_id,
                created_at,
                idle_expires_at,
                absolute_expires_at,
            },
        ))
    }
}

pub(crate) async fn revoke_user_in(
    tx: &mut Transaction<'_, Postgres>,
    user_id: Uuid,
    reason: &str,
    actor: &str,
) -> Result<u64, AuthError> {
    let done = sqlx::query("update sessions set revoked_at = now(), revoked_reason = $2 where user_id = $1 and revoked_at is null")
        .bind(user_id)
        .bind(reason)
        .execute(&mut **tx)
        .await?;
    let n = done.rows_affected();
    if n > 0 {
        sqlx::query(
            "insert into audit_logs (id, actor, action, object_type, object_id, new_data)
             select $1, $2, 'session_revoked', 'platform_user', username, $3
               from platform_users where id = $4",
        )
        .bind(rustapex_core::new_id())
        .bind(actor)
        .bind(serde_json::json!({ "reason": reason, "sessions": n }))
        .bind(user_id)
        .execute(&mut **tx)
        .await?;
    }
    Ok(n)
}

/// `Set-Cookie` value establishing a session.
#[must_use]
pub fn session_cookie(token: &SessionToken, config: &SessionConfig) -> String {
    format!(
        "{SESSION_COOKIE}={}; Path=/; Secure; HttpOnly; SameSite=Lax; Max-Age={}",
        token.expose(),
        config.absolute_timeout.as_secs()
    )
}

/// `Set-Cookie` value deleting the session cookie.
#[must_use]
pub fn clear_session_cookie() -> String {
    format!("{SESSION_COOKIE}=; Path=/; Secure; HttpOnly; SameSite=Lax; Max-Age=0")
}

/// Extracts the session token from a `Cookie` request header.
#[must_use]
pub fn token_from_cookie_header(header: &str) -> Option<SessionToken> {
    header
        .split(';')
        .filter_map(|pair| pair.trim().split_once('='))
        .find(|(name, _)| *name == SESSION_COOKIE)
        .and_then(|(_, value)| SessionToken::from_client(value.trim()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tokens_are_random_hex_and_never_printed() {
        let a = SessionToken::generate().unwrap();
        let b = SessionToken::generate().unwrap();
        assert_ne!(a, b);
        assert_eq!(a.expose().len(), 64);
        assert_eq!(format!("{a:?}"), "SessionToken(***)");
        assert_ne!(a.hash(), a.expose(), "only the hash is stored");
    }

    #[test]
    fn cookie_has_all_hardening_attributes() {
        let t = SessionToken::generate().unwrap();
        let c = session_cookie(&t, &SessionConfig::default());
        for attr in [
            "__Host-rustapex_session=",
            "Path=/",
            "Secure",
            "HttpOnly",
            "SameSite=Lax",
            "Max-Age=43200",
        ] {
            assert!(c.contains(attr), "{attr} missing in {c}");
        }
        assert!(!c.contains("Domain"), "__Host- cookies must not set Domain");
        assert!(clear_session_cookie().contains("Max-Age=0"));
    }

    #[test]
    fn parses_only_well_formed_tokens_from_cookie_headers() {
        let t = SessionToken::generate().unwrap();
        let header = format!("theme=dark; {SESSION_COOKIE}={}; other=1", t.expose());
        assert_eq!(token_from_cookie_header(&header), Some(t));
        for bad in [
            format!("{SESSION_COOKIE}=short"),
            format!("{SESSION_COOKIE}={}", "z".repeat(64)),
            "rustapex_session=abc".to_owned(),
            String::new(),
        ] {
            assert_eq!(token_from_cookie_header(&bad), None, "{bad}");
        }
    }
}
