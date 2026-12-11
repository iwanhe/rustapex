//! Security audit records for user, role and token administration. Passwords, hashes and
//! tokens are never included.

use serde_json::Value;
use sqlx::{Postgres, Transaction};
use uuid::Uuid;

/// Who performed an administrative change, and from where.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AuditActor {
    /// Username, or a tool identity such as `cli:alice` or `bootstrap`.
    pub name: String,
    /// The platform user id, when the actor is a signed-in user or API token owner.
    pub id: Option<Uuid>,
    pub ip_address: Option<String>,
    pub correlation_id: Option<String>,
}

impl AuditActor {
    /// An actor known only by name (CLI, bootstrap).
    #[must_use]
    pub fn named(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            ..Self::default()
        }
    }
}

/// One audit row. `application_id` also fills `workspace_id` from the application.
pub(crate) struct Entry<'a> {
    pub action: &'a str,
    pub object_type: &'a str,
    pub object_id: &'a str,
    pub application_id: Option<Uuid>,
    pub old: Option<Value>,
    pub new: Option<Value>,
}

pub(crate) async fn write(
    tx: &mut Transaction<'_, Postgres>,
    actor: &AuditActor,
    entry: Entry<'_>,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "insert into audit_logs
            (id, workspace_id, application_id, actor, actor_id, action, object_type, object_id,
             old_data, new_data, ip_address, correlation_id)
         values ($1, (select workspace_id from applications where id = $2), $2, $3, $4, $5, $6, $7,
                 $8, $9, $10::inet, $11)",
    )
    .bind(rustapex_core::new_id())
    .bind(entry.application_id)
    .bind(&actor.name)
    .bind(actor.id)
    .bind(entry.action)
    .bind(entry.object_type)
    .bind(entry.object_id)
    .bind(entry.old)
    .bind(entry.new)
    .bind(actor.ip_address.as_deref())
    .bind(actor.correlation_id.as_deref())
    .execute(&mut **tx)
    .await?;
    Ok(())
}

/// User administration event (`object_type = 'platform_user'`).
pub(crate) async fn record(
    tx: &mut Transaction<'_, Postgres>,
    actor: &str,
    action: &str,
    username: &str,
    old: Option<Value>,
    new: Option<Value>,
) -> Result<(), sqlx::Error> {
    write(
        tx,
        &AuditActor::named(actor),
        Entry {
            action,
            object_type: "platform_user",
            object_id: username,
            application_id: None,
            old,
            new,
        },
    )
    .await
}
