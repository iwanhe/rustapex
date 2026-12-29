//! RustAPEX workflow engine (E09-002, ADR-0024).
//!
//! Runs the approval workflows declared in metadata (schema 1.2, ADR-0023). State lives in the
//! platform database: `workflow_instances` (one run over one subject row), `workflow_tasks` (the
//! open approval of a running instance, and the decided ones) and `workflow_events` (the
//! append-only trail). Every transition — submit, approve, reject, return, cancel — runs in one
//! platform transaction that locks the rows it changes, so:
//!
//! - an invalid transition (deciding a closed task, cancelling a finished instance, acting on a
//!   task that is not yours) is refused and changes nothing;
//! - two concurrent decisions on the same task are applied once: the second waits for the lock
//!   and then finds the task decided;
//! - repeating the same action (a double click, a retried request) by the same user is
//!   **idempotent**: it returns the current state marked `replayed` instead of failing.
//!
//! Every transition that changes state also writes an `audit_logs` entry (E09-004) in the same
//! transaction — `workflow_submit`, `workflow_approve`, `workflow_reject`, `workflow_return`,
//! `workflow_cancel` — with the actor, the comment, the steps, the client IP and the request
//! id. A replayed action writes nothing.
//!
//! The subject row lives in an application datasource, usually another database. The engine
//! reads it on submit (the instance keeps it as `payload`; conditions and column assignees read
//! that snapshot) and writes the step's `status` to its `status_column` inside the platform
//! transaction, before committing it. See [`engine`] for the ordering and its one failure window.

pub mod condition;
pub mod engine;
pub mod subject;

use serde::Serialize;
use serde_json::Value as Json;
use time::OffsetDateTime;
use uuid::Uuid;

pub use engine::{
    APPROVAL_REQUEST_JOB, HISTORY_LIMIT, INBOX_LIMIT, InboxItem, MAX_DELEGATION_DAYS, Outcome,
    SYSTEM_ACTOR, SubjectResolver, TaskNotice, WorkflowEngine,
};
pub use subject::SubjectAccess;

/// Longest comment accepted with an action.
pub const MAX_COMMENT_CHARS: usize = 4000;

/// Who acts: a signed-in user, their roles in the application and, for the audit trail,
/// where the request came from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Actor {
    pub username: String,
    pub roles: Vec<String>,
    /// Client IP address (audit).
    pub ip: Option<String>,
    /// Request / correlation id (audit).
    pub request_id: Option<String>,
    /// Users whose tasks this actor may also decide, through an active delegation (E09-009),
    /// with their roles in the application. Never transitive: the server lists only direct
    /// delegators.
    pub on_behalf: Vec<Principal>,
}

/// A user and their roles in the application: the delegator an actor stands in for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Principal {
    pub username: String,
    pub roles: Vec<String>,
}

impl Principal {
    #[must_use]
    pub fn new(username: impl Into<String>, roles: &[&str]) -> Self {
        Self {
            username: username.into(),
            roles: roles.iter().map(|r| (*r).to_owned()).collect(),
        }
    }
}

impl Actor {
    #[must_use]
    pub fn new(username: impl Into<String>, roles: &[&str]) -> Self {
        Self {
            username: username.into(),
            roles: roles.iter().map(|r| (*r).to_owned()).collect(),
            ip: None,
            request_id: None,
            on_behalf: Vec::new(),
        }
    }

    /// The delegators this actor currently stands in for (E09-009).
    #[must_use]
    pub fn with_delegators(mut self, delegators: Vec<Principal>) -> Self {
        self.on_behalf = delegators;
        self
    }

    /// Records where the request came from in the audit entries of this actor's actions.
    #[must_use]
    pub fn with_request(mut self, ip: Option<String>, request_id: Option<String>) -> Self {
        self.ip = ip;
        self.request_id = request_id;
        self
    }

    #[must_use]
    pub fn has_role(&self, role: &str) -> bool {
        self.roles.iter().any(|r| r == role)
    }
}

/// What a user does on an open task.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskDecision {
    Approve,
    Reject,
    /// Send the request back to its initiator; the instance ends as `returned`.
    Return,
}

impl TaskDecision {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Approve => "approve",
            Self::Reject => "reject",
            Self::Return => "return",
        }
    }

    fn parse(s: &str) -> Option<Self> {
        match s {
            "approve" => Some(Self::Approve),
            "reject" => Some(Self::Reject),
            "return" => Some(Self::Return),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum InstanceStatus {
    Running,
    Approved,
    Rejected,
    Returned,
    Cancelled,
}

impl InstanceStatus {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Running => "running",
            Self::Approved => "approved",
            Self::Rejected => "rejected",
            Self::Returned => "returned",
            Self::Cancelled => "cancelled",
        }
    }

    fn parse(s: &str) -> Result<Self, WorkflowError> {
        Ok(match s {
            "running" => Self::Running,
            "approved" => Self::Approved,
            "rejected" => Self::Rejected,
            "returned" => Self::Returned,
            "cancelled" => Self::Cancelled,
            other => {
                return Err(WorkflowError::Corrupt(format!(
                    "unknown instance status `{other}`"
                )));
            }
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskStatus {
    Open,
    Completed,
    Cancelled,
}

impl TaskStatus {
    fn parse(s: &str) -> Result<Self, WorkflowError> {
        Ok(match s {
            "open" => Self::Open,
            "completed" => Self::Completed,
            "cancelled" => Self::Cancelled,
            other => {
                return Err(WorkflowError::Corrupt(format!(
                    "unknown task status `{other}`"
                )));
            }
        })
    }
}

/// A run of a workflow over one subject row.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Instance {
    pub id: Uuid,
    pub application_id: Uuid,
    pub version_id: Uuid,
    pub workflow_id: String,
    pub business_key: String,
    pub status: InstanceStatus,
    pub current_step: String,
    pub payload: serde_json::Value,
    pub started_by: String,
    #[serde(with = "time::serde::rfc3339")]
    pub started_at: OffsetDateTime,
    pub ended_by: Option<String>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub ended_at: Option<OffsetDateTime>,
}

/// An approval step an instance entered.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Task {
    pub id: Uuid,
    pub instance_id: Uuid,
    pub step_id: String,
    pub assignee_role: Option<String>,
    pub assignee_users: Vec<String>,
    pub status: TaskStatus,
    pub decision: Option<TaskDecision>,
    pub decided_by: Option<String>,
    pub comment: Option<String>,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
    #[serde(with = "time::serde::rfc3339::option")]
    pub completed_at: Option<OffsetDateTime>,
    /// When the step's `sla` makes the task due (E09-009).
    #[serde(with = "time::serde::rfc3339::option")]
    pub due_at: Option<OffsetDateTime>,
    /// When the escalation sweep found the task overdue (and reassigned it, with `escalate_to`).
    #[serde(with = "time::serde::rfc3339::option")]
    pub escalated_at: Option<OffsetDateTime>,
}

impl Task {
    fn assigned(&self, username: &str, roles: &[String]) -> bool {
        self.assignee_role
            .as_deref()
            .is_some_and(|r| roles.iter().any(|x| x == r))
            || self.assignee_users.iter().any(|u| u == username)
    }

    /// Whether `actor` may decide this task themselves: holds its role, or is one of its users.
    #[must_use]
    pub fn assigned_to(&self, actor: &Actor) -> bool {
        self.assigned(&actor.username, &actor.roles)
    }

    /// Whom `actor` decides this task as: `Some(None)` for themselves, `Some(Some(delegator))`
    /// on behalf of a delegator it is assigned to (E09-009), `None` when they may not.
    #[must_use]
    pub fn acting_for<'a>(&self, actor: &'a Actor) -> Option<Option<&'a str>> {
        if self.assigned_to(actor) {
            return Some(None);
        }
        actor
            .on_behalf
            .iter()
            .find(|p| self.assigned(&p.username, &p.roles))
            .map(|p| Some(p.username.as_str()))
    }

    /// Open and past its due time.
    #[must_use]
    pub fn overdue_at(&self, now: OffsetDateTime) -> bool {
        self.status == TaskStatus::Open && self.due_at.is_some_and(|d| d <= now)
    }
}

/// An approver's tasks of one application handed to another user for a time window (E09-009).
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Delegation {
    pub id: Uuid,
    pub application_id: Uuid,
    pub delegator: String,
    pub delegate: String,
    #[serde(with = "time::serde::rfc3339")]
    pub starts_at: OffsetDateTime,
    #[serde(with = "time::serde::rfc3339")]
    pub ends_at: OffsetDateTime,
    pub comment: Option<String>,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
    #[serde(with = "time::serde::rfc3339::option")]
    pub revoked_at: Option<OffsetDateTime>,
}

impl Delegation {
    /// In force at `now`: not revoked and inside its window.
    #[must_use]
    pub fn active_at(&self, now: OffsetDateTime) -> bool {
        self.revoked_at.is_none() && self.starts_at <= now && now < self.ends_at
    }
}

/// One task the escalation sweep handled.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Escalation {
    pub task_id: Uuid,
    pub instance_id: Uuid,
    pub application_id: Uuid,
    /// The new role or users, when the step has `escalate_to`; otherwise the task was only
    /// marked overdue.
    pub reassigned_to: Option<Json>,
}

/// One entry of the trail.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Event {
    pub id: i64,
    pub instance_id: Uuid,
    pub task_id: Option<Uuid>,
    pub action: String,
    pub actor: String,
    pub comment: Option<String>,
    pub from_step: Option<String>,
    pub to_step: Option<String>,
    /// The delegator a delegate decided for (E09-009).
    pub on_behalf_of: Option<String>,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
}

#[derive(Debug, thiserror::Error)]
pub enum WorkflowError {
    /// Unknown application, version, workflow, instance, task or subject row.
    #[error("{0}")]
    NotFound(String),
    /// The actor may not do this (not the assignee, not the initiator, missing start role).
    #[error("{0}")]
    NotAllowed(String),
    /// The state does not allow the action (a finished instance, a decided task, a request that
    /// is already approved, a missing approver).
    #[error("{0}")]
    InvalidTransition(String),
    /// A running instance for this subject row already exists (started by someone else).
    #[error("this record is already in approval")]
    AlreadyRunning,
    /// Someone else decided this task first, or the same user decided it differently.
    #[error("this task was already decided ({decision} by {by})")]
    AlreadyDecided { decision: String, by: String },
    /// The request itself is malformed (comment too long, bad key).
    #[error("{0}")]
    Invalid(String),
    /// Stored state that cannot be read back (a bug or a manual edit).
    #[error("{0}")]
    Corrupt(String),
    #[error(transparent)]
    Database(#[from] sqlx::Error),
    #[error(transparent)]
    Datasource(#[from] rustapex_db::DatabaseError),
    #[error(transparent)]
    Data(#[from] rustapex_data::DataError),
}
