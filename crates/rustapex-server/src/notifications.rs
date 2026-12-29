//! Email notifications (E11-005, ADR-0027): the `mail.approval_request` job.
//!
//! The workflow engine enqueues one job per new or escalated task, in the transaction that
//! creates it. This handler emails everyone who may decide the task now: its named users, the
//! active holders of its role, and their active delegates (E09-009). Recipients without an
//! email address or with a disabled account are skipped; each recipient is recorded in
//! `notification_deliveries`, so a retried job never mails the same person twice.

use async_trait::async_trait;
use rustapex_auth::UserStatus;
use rustapex_jobs::{Job, JobHandler};
use rustapex_mail::{ApprovalRequest, Mailer, approval_request};
use rustapex_workflow::{APPROVAL_REQUEST_JOB, TaskNotice, TaskStatus};
use std::collections::BTreeMap;
use std::sync::Arc;
use time::OffsetDateTime;
use uuid::Uuid;

use crate::AppState;

/// The `mail.approval_request` handler.
pub struct ApprovalMail {
    pub state: AppState,
    /// `None`: email is not configured; jobs succeed without sending.
    pub mailer: Option<Arc<dyn Mailer>>,
    /// The web app's public address, for the inbox link (`https://apps.example.com`).
    pub public_url: Option<String>,
}

/// Who gets the message and why: `None` for an assignee, the delegator for a delegate.
type Recipients = BTreeMap<String, Option<String>>;

fn due_text(due: OffsetDateTime, timezone: Option<&str>) -> String {
    let utc =
        jiff::Timestamp::from_second(due.unix_timestamp()).unwrap_or(jiff::Timestamp::UNIX_EPOCH);
    let zone = timezone
        .and_then(|tz| jiff::tz::TimeZone::get(tz).ok())
        .unwrap_or(jiff::tz::TimeZone::UTC);
    let name = timezone.unwrap_or("UTC");
    format!(
        "{} ({name})",
        utc.to_zoned_datetime(zone).strftime("%Y-%m-%d %H:%M")
    )
}

impl ApprovalMail {
    /// Everyone who may decide the task now.
    async fn recipients(&self, notice: &TaskNotice) -> Result<Recipients, String> {
        let mut to: Recipients = BTreeMap::new();
        for user in &notice.task.assignee_users {
            to.insert(user.clone(), None);
        }
        if let Some(role) = &notice.task.assignee_role {
            let roles = self
                .state
                .roles()
                .list_application_roles(notice.application_id)
                .await
                .map_err(|e| format!("reading role holders: {e}"))?;
            for r in roles
                .into_iter()
                .filter(|r| &r.name == role && r.status == "active")
            {
                for user in r.users {
                    to.insert(user, None);
                }
            }
        }
        let assignees: Vec<String> = to.keys().cloned().collect();
        let delegates = self
            .state
            .workflows()
            .delegates_of(notice.application_id, &assignees, OffsetDateTime::now_utc())
            .await
            .map_err(|e| format!("reading delegations: {e}"))?;
        for (delegator, delegate) in delegates {
            to.entry(delegate).or_insert(Some(delegator));
        }
        Ok(to)
    }

    async fn delivered(&self, task: Uuid, reason: &str, username: &str) -> Result<bool, String> {
        sqlx::query_scalar::<_, bool>(
            "select exists (select 1 from notification_deliveries
                             where kind = $1 and task_id = $2 and reason = $3 and username = $4)",
        )
        .bind(APPROVAL_REQUEST_JOB)
        .bind(task)
        .bind(reason)
        .bind(username)
        .fetch_one(self.state.pool())
        .await
        .map_err(|e| format!("reading deliveries: {e}"))
    }

    #[allow(clippy::too_many_arguments)]
    async fn record(
        &self,
        job: &Job,
        task: Uuid,
        reason: &str,
        username: &str,
        email: Option<&str>,
        status: &str,
        detail: Option<&str>,
    ) -> Result<(), String> {
        sqlx::query(
            "insert into notification_deliveries
                (id, kind, task_id, reason, username, email, status, detail, job_id)
             values ($1, $2, $3, $4, $5, $6, $7, $8, $9)
             on conflict (kind, task_id, reason, username) do nothing",
        )
        .bind(rustapex_core::new_id())
        .bind(APPROVAL_REQUEST_JOB)
        .bind(task)
        .bind(reason)
        .bind(username)
        .bind(email)
        .bind(status)
        .bind(detail)
        .bind(job.id)
        .execute(self.state.pool())
        .await
        .map(|_| ())
        .map_err(|e| format!("recording a delivery: {e}"))
    }
}

#[async_trait]
impl JobHandler for ApprovalMail {
    async fn run(&self, job: &Job) -> Result<(), String> {
        let Some(mailer) = &self.mailer else {
            tracing::debug!(job = %job.id, "email is not configured; approval request not sent");
            return Ok(());
        };
        let task_id = job
            .payload
            .get("task_id")
            .and_then(|v| v.as_str())
            .and_then(|s| Uuid::parse_str(s).ok())
            .ok_or("the job names no task")?;
        let reason = match job.payload.get("reason").and_then(|v| v.as_str()) {
            Some("escalated") => "escalated",
            _ => "assigned",
        };
        let Some(notice) = self
            .state
            .workflows()
            .notice(task_id)
            .await
            .map_err(|e| format!("reading the task: {e}"))?
        else {
            return Ok(());
        };
        // Decided or cancelled before the job ran: nobody needs to act any more.
        if notice.task.status != TaskStatus::Open {
            return Ok(());
        }
        let link = self
            .public_url
            .as_deref()
            .map(|base| format!("{}/apps/{}/inbox", base.trim_end_matches('/'), notice.slug));
        let due = notice
            .task
            .due_at
            .map(|d| due_text(d, notice.settings_timezone.as_deref()));
        let mut failures = Vec::new();
        for (username, on_behalf_of) in self.recipients(&notice).await? {
            if self.delivered(task_id, reason, &username).await? {
                continue;
            }
            let user = self
                .state
                .users()
                .find(&username)
                .await
                .map_err(|e| format!("reading user {username}: {e}"))?;
            let Some(user) = user.filter(|u| u.status == UserStatus::Active) else {
                self.record(
                    job,
                    task_id,
                    reason,
                    &username,
                    None,
                    "skipped",
                    Some("no active account"),
                )
                .await?;
                continue;
            };
            let Some(address) = user.email.clone().filter(|e| !e.trim().is_empty()) else {
                self.record(
                    job,
                    task_id,
                    reason,
                    &username,
                    None,
                    "skipped",
                    Some("no email address"),
                )
                .await?;
                continue;
            };
            let email = approval_request(&ApprovalRequest {
                to: address.clone(),
                greeting_name: user
                    .display_name
                    .clone()
                    .unwrap_or_else(|| user.username.clone()),
                application: notice.application_name.clone(),
                workflow: notice.workflow_name.clone(),
                step: notice.step_name.clone(),
                key: notice.key.clone(),
                submitted_by: notice.submitted_by.clone(),
                due: due.clone(),
                link: link.clone(),
                escalated: reason == "escalated",
                on_behalf_of: on_behalf_of.clone(),
            });
            match mailer.send(&email).await {
                Ok(()) => {
                    self.record(
                        job,
                        task_id,
                        reason,
                        &username,
                        Some(&address),
                        "sent",
                        None,
                    )
                    .await?;
                }
                Err(rustapex_mail::MailError::Address(a)) => {
                    self.record(
                        job,
                        task_id,
                        reason,
                        &username,
                        Some(&address),
                        "skipped",
                        Some(&format!("invalid address {a}")),
                    )
                    .await?;
                }
                Err(e) => failures.push(format!("{username}: {e}")),
            }
        }
        if failures.is_empty() {
            Ok(())
        } else {
            // Retried later; the recipients already reached are skipped then.
            Err(failures.join("; "))
        }
    }
}
