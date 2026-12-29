//! Attributes of an application's users (E07-012, ADR-0029), such as `department`.
//!
//! Row policies compare columns with them. Like application roles they are read fresh for every
//! request, so a change takes effect on the user's next request. Names are declared by the
//! published metadata (`application.security.user_attributes`); the caller checks them.

use std::collections::BTreeMap;

use serde::Serialize;
use serde_json::json;
use sqlx::PgPool;
use uuid::Uuid;

use crate::AuthError;
use crate::audit::{self, AuditActor, Entry};
use crate::roles::user_by_name;

/// Most values one attribute of a user may have.
pub const MAX_ATTRIBUTE_VALUES: usize = 100;
/// Longest attribute value, in characters.
pub const MAX_ATTRIBUTE_CHARS: usize = 200;

/// One attribute of one user.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct UserAttribute {
    pub username: String,
    pub name: String,
    pub values: Vec<String>,
}

/// User attributes in the platform database.
#[derive(Debug, Clone)]
pub struct AttributeStore {
    pool: PgPool,
}

impl AttributeStore {
    #[must_use]
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }

    /// The user's attributes in the application: name → values, sorted.
    pub async fn of_user(
        &self,
        user_id: Uuid,
        application_id: Uuid,
    ) -> Result<BTreeMap<String, Vec<String>>, AuthError> {
        let rows: Vec<(String, String)> = sqlx::query_as(
            "select name, value from user_attributes
              where user_id = $1 and application_id = $2 order by name, value",
        )
        .bind(user_id)
        .bind(application_id)
        .fetch_all(&self.pool)
        .await?;
        let mut out: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for (name, value) in rows {
            out.entry(name).or_default().push(value);
        }
        Ok(out)
    }

    /// Every attribute set in the application, by user and name.
    pub async fn list(&self, application_id: Uuid) -> Result<Vec<UserAttribute>, AuthError> {
        let rows: Vec<(String, String, Vec<String>)> = sqlx::query_as(
            "select u.username, a.name, array_agg(a.value::text order by a.value)
               from user_attributes a
               join platform_users u on u.id = a.user_id
              where a.application_id = $1
              group by u.username, a.name
              order by u.username, a.name",
        )
        .bind(application_id)
        .fetch_all(&self.pool)
        .await?;
        Ok(rows
            .into_iter()
            .map(|(username, name, values)| UserAttribute {
                username,
                name,
                values,
            })
            .collect())
    }

    /// Replaces the values of one attribute of a user; no values remove it. Values are
    /// trimmed; an empty, over-long or control-character value is refused. Audited as
    /// `user_attribute_set` when something changed. Returns the values now stored.
    pub async fn set(
        &self,
        application_id: Uuid,
        username: &str,
        name: &str,
        values: &[String],
        actor: &AuditActor,
    ) -> Result<Vec<String>, AuthError> {
        let mut new: Vec<String> = values.iter().map(|v| v.trim().to_owned()).collect();
        new.sort();
        new.dedup();
        if new.len() > MAX_ATTRIBUTE_VALUES {
            return Err(AuthError::InvalidAttribute(format!(
                "an attribute has at most {MAX_ATTRIBUTE_VALUES} values"
            )));
        }
        if new.iter().any(|v| {
            v.is_empty()
                || v.chars().count() > MAX_ATTRIBUTE_CHARS
                || v.chars().any(char::is_control)
        }) {
            return Err(AuthError::InvalidAttribute(format!(
                "an attribute value has 1 to {MAX_ATTRIBUTE_CHARS} characters and no control characters"
            )));
        }
        let mut tx = self.pool.begin().await?;
        let (user_id, username) = user_by_name(&mut tx, username).await?;
        // Serialises changes to one user, so the audited old values are the real ones.
        sqlx::query("select id from platform_users where id = $1 for update")
            .bind(user_id)
            .execute(&mut *tx)
            .await?;
        let mut old: Vec<String> = sqlx::query_scalar(
            "delete from user_attributes
              where user_id = $1 and application_id = $2 and name = $3 returning value",
        )
        .bind(user_id)
        .bind(application_id)
        .bind(name)
        .fetch_all(&mut *tx)
        .await?;
        old.sort();
        if old == new {
            return Ok(new); // rolls back: nothing changed
        }
        sqlx::query(
            "insert into user_attributes (user_id, application_id, name, value, granted_by)
             select $1, $2, $3, v, $5 from unnest($4::text[]) as v",
        )
        .bind(user_id)
        .bind(application_id)
        .bind(name)
        .bind(&new)
        .bind(&actor.name)
        .execute(&mut *tx)
        .await?;
        audit::write(
            &mut tx,
            actor,
            Entry {
                action: "user_attribute_set",
                object_type: "user_attribute",
                object_id: name,
                application_id: Some(application_id),
                old: Some(json!({ "username": username, "values": old })),
                new: Some(json!({ "username": username, "values": new })),
            },
        )
        .await?;
        tx.commit().await?;
        Ok(new)
    }
}
