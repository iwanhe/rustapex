//! Action plugins (E12-001, ADR-0039): the `plugin.invoke` job and the plugin steps of a
//! page submit.
//!
//! A successful submit queues one invocation per `plugin` step whose condition holds; each is
//! sent by `plugin.invoke`, signed like a Standard Webhooks request with the plugin's secret,
//! through the outbound guard. A response other than 2xx, a timeout or a connection failure
//! fails the job, which retries with backoff; a destination the outbound policy refuses, or a
//! permission that is no longer granted, is recorded and not retried.

use std::collections::{BTreeMap, BTreeSet};

use async_trait::async_trait;
use rustapex_jobs::{Job, JobHandler};
use rustapex_metadata::model::{ActionStepType, Page};
use rustapex_outbound::{OutboundClient, OutboundError};
use rustapex_plugins::{PluginPermission, PluginStore, SubmitContext, Submitter};
use rustapex_webhooks::sign;
use serde_json::Value as Json;
use time::OffsetDateTime;
use uuid::Uuid;

use crate::state::AppState;

/// The `plugin.invoke` handler: sends one signed invocation.
pub struct PluginInvoke {
    pub store: PluginStore,
    pub client: OutboundClient,
}

#[async_trait]
impl JobHandler for PluginInvoke {
    async fn run(&self, job: &Job) -> Result<(), String> {
        let id = job.payload["invocation_id"]
            .as_str()
            .and_then(|s| Uuid::parse_str(s).ok())
            .ok_or("payload has no invocation_id")?;
        let needs: BTreeSet<PluginPermission> = job.payload["needs"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Json::as_str)
            .filter_map(PluginPermission::parse)
            .collect();
        let Some(out) = self
            .store
            .outgoing(id, &needs)
            .await
            .map_err(|e| format!("reading the invocation: {e}"))?
        else {
            return Ok(());
        };
        let msg_id = id.to_string();
        let timestamp = OffsetDateTime::now_utc().unix_timestamp();
        let signature = sign(&out.secret, &msg_id, timestamp, &out.body)
            .map_err(|e| format!("signing: {e}"))?;
        let timestamp = timestamp.to_string();
        let headers = [
            ("content-type", "application/json"),
            ("webhook-id", msg_id.as_str()),
            ("webhook-timestamp", timestamp.as_str()),
            ("webhook-signature", signature.as_str()),
        ];
        let record = |outcome| async move {
            self.store
                .record_attempt(id, outcome)
                .await
                .map_err(|e| format!("recording the attempt: {e}"))
        };
        match self.client.post(&out.url, &headers, out.body).await {
            Ok(r) => {
                record(Ok(r.status)).await?;
                if r.is_success() {
                    Ok(())
                } else {
                    Err(format!("the plugin answered HTTP {}", r.status))
                }
            }
            Err(e @ (OutboundError::Blocked(_) | OutboundError::Invalid(_))) => {
                // The destination is refused by policy: retrying cannot help.
                let message = e.to_string();
                tracing::warn!(invocation_id = %id, error = %message, "plugin invocation refused");
                record(Err((message.as_str(), true))).await?;
                Ok(())
            }
            Err(e) => {
                let message = e.to_string();
                record(Err((message.as_str(), false))).await?;
                Err(message)
            }
        }
    }
}

/// What a submit tells [`after_submit`].
#[derive(Debug)]
pub struct Submitted<'a> {
    pub application_id: Uuid,
    pub application: &'a str,
    pub page: &'a Page,
    pub operation: &'a str,
    pub username: &'a str,
    pub user_id: Uuid,
    pub values: &'a BTreeMap<String, Json>,
}

/// Queues the page's plugin steps after a successful submit. The record is saved by then, so
/// a failure here is logged and does not fail the submit.
pub async fn after_submit(state: &AppState, s: &Submitted<'_>) {
    let has_steps = s
        .page
        .actions
        .iter()
        .flat_map(|a| &a.execute)
        .any(|step| step.kind == ActionStepType::Plugin);
    if !has_steps {
        return;
    }
    let ids: Vec<String> = s
        .page
        .actions
        .iter()
        .flat_map(|a| &a.execute)
        .filter_map(|step| step.plugin.clone())
        .collect();
    let installed = match state.plugins().find(&ids).await {
        Ok(found) => found,
        Err(e) => {
            tracing::error!(error = %e, page = %s.page.id, "reading the plugins of a submit failed");
            return;
        }
    };
    let email = match state.users().get(s.user_id).await {
        Ok(user) => user.and_then(|u| u.email),
        Err(_) => None,
    };
    let ctx = SubmitContext {
        application_id: s.application_id,
        application: s.application,
        page: s.page,
        operation: s.operation,
        user: Submitter {
            username: s.username,
            email: email.as_deref(),
        },
        values: s.values,
    };
    let (queued, skipped) = rustapex_plugins::invocations_for(&ctx, &installed);
    for reason in &skipped {
        tracing::warn!(page = %s.page.id, %reason, "plugin step not run");
    }
    let count = queued.len();
    if let Err(e) = state.plugins().enqueue(queued).await {
        tracing::error!(error = %e, page = %s.page.id, "queueing plugin invocations failed");
    } else if count > 0 {
        tracing::debug!(page = %s.page.id, count, "plugin invocations queued");
    }
}
