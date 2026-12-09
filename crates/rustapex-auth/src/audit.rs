//! Security audit records for user administration. Passwords and hashes are never included.

use sqlx::{Postgres, Transaction};

pub(crate) async fn record(
    tx: &mut Transaction<'_, Postgres>,
    actor: &str,
    action: &str,
    username: &str,
    old: Option<serde_json::Value>,
    new: Option<serde_json::Value>,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "insert into audit_logs (id, actor, action, object_type, object_id, old_data, new_data)
         values ($1, $2, $3, 'platform_user', $4, $5, $6)",
    )
    .bind(rustapex_core::new_id())
    .bind(actor)
    .bind(action)
    .bind(username)
    .bind(old)
    .bind(new)
    .execute(&mut **tx)
    .await?;
    Ok(())
}
