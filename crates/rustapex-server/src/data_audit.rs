//! Writes application data changes to the platform audit trail (ADR-0010).

use async_trait::async_trait;
use rustapex_data::{AuditSink, DataChange, DataOperation};
use sqlx::PgPool;
use uuid::Uuid;

/// Records data changes of one application into `audit_logs` (append-only).
///
/// The data engine calls [`AuditSink::record`] *before* committing a change; if this insert
/// fails, the change is rolled back, so there is never an unaudited data change.
#[derive(Debug, Clone)]
pub struct PlatformAuditSink {
    pool: PgPool,
    workspace_id: Uuid,
    application_id: Uuid,
    actor: String,
    actor_id: Option<Uuid>,
    correlation_id: Option<String>,
    ip_address: Option<String>,
}

impl PlatformAuditSink {
    #[must_use]
    pub fn new(
        pool: PgPool,
        workspace_id: Uuid,
        application_id: Uuid,
        actor: impl Into<String>,
    ) -> Self {
        Self {
            pool,
            workspace_id,
            application_id,
            actor: actor.into(),
            actor_id: None,
            correlation_id: None,
            ip_address: None,
        }
    }

    /// The signed-in user behind the change (recorded as `actor_id`).
    #[must_use]
    pub fn with_actor_id(mut self, actor_id: Uuid) -> Self {
        self.actor_id = Some(actor_id);
        self
    }

    #[must_use]
    pub fn with_request(
        mut self,
        correlation_id: Option<String>,
        ip_address: Option<String>,
    ) -> Self {
        self.correlation_id = correlation_id;
        self.ip_address = ip_address;
        self
    }
}

#[async_trait]
impl AuditSink for PlatformAuditSink {
    async fn record(
        &self,
        change: &DataChange,
    ) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
        let action = match change.operation {
            DataOperation::Create => "create",
            DataOperation::Update => "update",
            DataOperation::Delete => "delete",
            DataOperation::CommitFailed => "commit_failed",
            DataOperation::Conflict => "conflict",
            DataOperation::RowDenied => "row_denied",
        };
        sqlx::query(
            "insert into audit_logs
                (id, workspace_id, application_id, actor, actor_id, action, object_type,
                 object_id, old_data, new_data, ip_address, correlation_id)
             values ($1, $2, $3, $4, $5, $6, 'record', $7, $8, $9, $10::inet, $11)",
        )
        .bind(rustapex_core::new_id())
        .bind(self.workspace_id)
        .bind(self.application_id)
        .bind(&self.actor)
        .bind(self.actor_id)
        .bind(action)
        .bind(format!("{}:{}", change.table, change.record_id))
        .bind(&change.old)
        .bind(&change.new)
        .bind(&self.ip_address)
        .bind(&self.correlation_id)
        .execute(&self.pool)
        .await?;
        Ok(())
    }
}
