//! Platform users (E07-001).

use serde::Serialize;
use sqlx::PgPool;
use time::OffsetDateTime;
use uuid::Uuid;

use crate::password::{self, Password};
use crate::{AuthError, audit};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, sqlx::Type)]
#[sqlx(type_name = "varchar", rename_all = "lowercase")]
#[serde(rename_all = "lowercase")]
pub enum UserStatus {
    Active,
    Disabled,
}

/// A platform user. The password hash is never part of this type.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, sqlx::FromRow)]
pub struct User {
    pub id: Uuid,
    pub username: String,
    pub email: Option<String>,
    pub display_name: Option<String>,
    pub status: UserStatus,
    #[serde(with = "time::serde::rfc3339::option")]
    pub last_login_at: Option<OffsetDateTime>,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
}

#[derive(Debug, Clone)]
pub struct NewUser {
    pub username: String,
    pub email: Option<String>,
    pub display_name: Option<String>,
    pub password: Password,
}

const USER_COLUMNS: &str = "id, username, email, display_name, status, last_login_at, created_at";

/// Normalises and validates a username: trimmed, lowercase, `[a-z0-9][a-z0-9._@-]*`, ≤ 100.
pub fn normalize_username(raw: &str) -> Result<String, AuthError> {
    let u = raw.trim().to_lowercase();
    let mut chars = u.chars();
    let valid_first = chars
        .next()
        .is_some_and(|c| c.is_ascii_lowercase() || c.is_ascii_digit());
    let valid_rest = chars.all(|c| {
        c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '.' | '_' | '@' | '-')
    });
    if !valid_first || !valid_rest || u.len() > 100 {
        return Err(AuthError::InvalidUsername);
    }
    Ok(u)
}

/// User administration and credential checks against the platform database.
#[derive(Debug, Clone)]
pub struct UserStore {
    pool: PgPool,
}

impl UserStore {
    #[must_use]
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }

    pub async fn count(&self) -> Result<i64, AuthError> {
        Ok(sqlx::query_scalar("select count(*) from platform_users")
            .fetch_one(&self.pool)
            .await?)
    }

    pub async fn list(&self) -> Result<Vec<User>, AuthError> {
        let sql = sqlx::AssertSqlSafe(format!(
            "select {USER_COLUMNS} from platform_users order by username"
        ));
        Ok(sqlx::query_as(sql).fetch_all(&self.pool).await?)
    }

    pub async fn find(&self, username: &str) -> Result<Option<User>, AuthError> {
        let sql = sqlx::AssertSqlSafe(format!(
            "select {USER_COLUMNS} from platform_users where lower(username) = lower($1)"
        ));
        Ok(sqlx::query_as(sql)
            .bind(username.trim())
            .fetch_optional(&self.pool)
            .await?)
    }

    pub async fn get(&self, id: Uuid) -> Result<Option<User>, AuthError> {
        let sql = sqlx::AssertSqlSafe(format!(
            "select {USER_COLUMNS} from platform_users where id = $1"
        ));
        Ok(sqlx::query_as(sql)
            .bind(id)
            .fetch_optional(&self.pool)
            .await?)
    }

    /// Creates an active user. Usernames are stored lowercase and unique case-insensitively.
    pub async fn create(&self, new: &NewUser, actor: &str) -> Result<User, AuthError> {
        let username = normalize_username(&new.username)?;
        password::check_policy(&username, &new.password)?;
        let hash = password::hash(&new.password).map_err(|_| AuthError::Hashing)?;
        let email = new
            .email
            .as_deref()
            .map(str::trim)
            .filter(|e| !e.is_empty());
        let mut tx = self.pool.begin().await?;
        let sql = sqlx::AssertSqlSafe(format!(
            "insert into platform_users (id, username, email, display_name, password_hash)
             values ($1, $2, $3, $4, $5)
             returning {USER_COLUMNS}"
        ));
        let user: User = sqlx::query_as(sql)
            .bind(rustapex_core::new_id())
            .bind(&username)
            .bind(email)
            .bind(new.display_name.as_deref())
            .bind(&hash)
            .fetch_one(&mut *tx)
            .await
            .map_err(|e| match &e {
                sqlx::Error::Database(db)
                    if db.constraint() == Some("platform_users_username_ux") =>
                {
                    AuthError::UsernameTaken
                }
                sqlx::Error::Database(db) if db.constraint() == Some("platform_users_email_ux") => {
                    AuthError::EmailTaken
                }
                _ => e.into(),
            })?;
        audit::record(
            &mut tx,
            actor,
            "user_create",
            &user.username,
            None,
            Some(serde_json::json!({
                "email": user.email, "display_name": user.display_name
            })),
        )
        .await?;
        tx.commit().await?;
        Ok(user)
    }

    /// Creates `new` only if there are no users yet (first start). Safe across replicas.
    pub async fn bootstrap(&self, new: &NewUser) -> Result<Option<User>, AuthError> {
        let mut tx = self.pool.begin().await?;
        sqlx::query("select pg_advisory_xact_lock(hashtext('rustapex_user_bootstrap'))")
            .execute(&mut *tx)
            .await?;
        let existing: i64 = sqlx::query_scalar("select count(*) from platform_users")
            .fetch_one(&mut *tx)
            .await?;
        if existing > 0 {
            return Ok(None);
        }
        // Holding the lock while creating keeps concurrent bootstraps from both inserting.
        let user = self.create(new, "bootstrap").await?;
        tx.commit().await?;
        Ok(Some(user))
    }

    /// Enables or disables a user. Disabling revokes all of the user's sessions at once.
    pub async fn set_status(
        &self,
        username: &str,
        status: UserStatus,
        actor: &str,
    ) -> Result<User, AuthError> {
        let mut tx = self.pool.begin().await?;
        let sql = sqlx::AssertSqlSafe(format!(
            "update platform_users set status = $1, updated_at = now() where lower(username) = lower($2)
             returning {USER_COLUMNS}"
        ));
        let user: User = sqlx::query_as(sql)
            .bind(status)
            .bind(username.trim())
            .fetch_optional(&mut *tx)
            .await?
            .ok_or(AuthError::NotFound)?;
        if status == UserStatus::Disabled {
            crate::sessions::revoke_user_in(&mut tx, user.id, "user_disabled", actor).await?;
        }
        let action = if status == UserStatus::Disabled {
            "user_disable"
        } else {
            "user_enable"
        };
        audit::record(&mut tx, actor, action, &user.username, None, None).await?;
        tx.commit().await?;
        Ok(user)
    }

    /// Sets a new password and revokes every existing session of the user.
    pub async fn reset_password(
        &self,
        username: &str,
        new_password: &Password,
        actor: &str,
    ) -> Result<User, AuthError> {
        let canonical = normalize_username(username)?;
        password::check_policy(&canonical, new_password)?;
        let hash = password::hash(new_password).map_err(|_| AuthError::Hashing)?;
        let mut tx = self.pool.begin().await?;
        let sql = sqlx::AssertSqlSafe(format!(
            "update platform_users
                set password_hash = $1, password_changed_at = now(), failed_logins = 0, updated_at = now()
              where lower(username) = $2
             returning {USER_COLUMNS}"
        ));
        let user: User = sqlx::query_as(sql)
            .bind(&hash)
            .bind(&canonical)
            .fetch_optional(&mut *tx)
            .await?
            .ok_or(AuthError::NotFound)?;
        crate::sessions::revoke_user_in(&mut tx, user.id, "password_reset", actor).await?;
        audit::record(
            &mut tx,
            actor,
            "user_password_reset",
            &user.username,
            None,
            None,
        )
        .await?;
        tx.commit().await?;
        Ok(user)
    }

    /// Checks credentials. Unknown users cost the same hashing work as wrong passwords.
    ///
    /// Returns [`AuthError::InvalidCredentials`] or [`AuthError::Disabled`]; callers must show
    /// both as the same generic message so accounts cannot be enumerated. A hash created with
    /// older parameters is upgraded after a successful check.
    pub async fn authenticate(
        &self,
        username: &str,
        password: &Password,
    ) -> Result<User, AuthError> {
        let row: Option<(Uuid, String, UserStatus)> =
            sqlx::query_as("select id, password_hash, status from platform_users where lower(username) = lower($1)")
                .bind(username.trim())
                .fetch_optional(&self.pool)
                .await?;
        let Some((id, hash, status)) = row else {
            password::verify_dummy(password);
            return Err(AuthError::InvalidCredentials);
        };
        if !password::verify(password, &hash) {
            sqlx::query(
                "update platform_users set failed_logins = failed_logins + 1 where id = $1",
            )
            .bind(id)
            .execute(&self.pool)
            .await?;
            return Err(AuthError::InvalidCredentials);
        }
        if status == UserStatus::Disabled {
            return Err(AuthError::Disabled);
        }
        if password::needs_rehash(&hash) {
            let upgraded = password::hash(password).map_err(|_| AuthError::Hashing)?;
            sqlx::query("update platform_users set password_hash = $1 where id = $2")
                .bind(upgraded)
                .bind(id)
                .execute(&self.pool)
                .await?;
            tracing::info!(user_id = %id, "password hash upgraded to current parameters");
        }
        let sql = sqlx::AssertSqlSafe(format!(
            "update platform_users set last_login_at = now(), failed_logins = 0 where id = $1 returning {USER_COLUMNS}"
        ));
        Ok(sqlx::query_as(sql).bind(id).fetch_one(&self.pool).await?)
    }
}
