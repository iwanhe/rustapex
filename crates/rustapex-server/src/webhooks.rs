//! Outgoing webhooks (E11-003, ADR-0028): the `webhook.event` and `webhook.deliver` jobs.
//!
//! The workflow engine queues `webhook.event` with an event's trail id when an enabled
//! webhook of the application subscribes to it. That job writes one delivery per subscribed
//! webhook and queues `webhook.deliver` for each. A delivery is signed at send time
//! (Standard Webhooks) and sent through the outbound guard. A response other than 2xx, a
//! timeout or a connection failure fails the job, which retries with backoff; a destination
//! the outbound policy refuses is recorded and not retried.

use async_trait::async_trait;
use rustapex_jobs::{Job, JobHandler};
use rustapex_outbound::{OutboundClient, OutboundError};
use rustapex_webhooks::{WebhookStore, sign};
use time::OffsetDateTime;
use uuid::Uuid;

/// The `webhook.event` handler: fans an event out to the subscribed webhooks.
pub struct WebhookEvent(pub WebhookStore);

#[async_trait]
impl JobHandler for WebhookEvent {
    async fn run(&self, job: &Job) -> Result<(), String> {
        let event_id = job.payload["event_id"]
            .as_i64()
            .ok_or("payload has no event_id")?;
        let queued = self
            .0
            .fan_out(event_id)
            .await
            .map_err(|e| format!("fan-out failed: {e}"))?;
        tracing::debug!(event_id, queued, "webhook event fanned out");
        Ok(())
    }
}

/// The `webhook.deliver` handler: sends one signed delivery.
pub struct WebhookDeliver {
    pub store: WebhookStore,
    pub client: OutboundClient,
}

#[async_trait]
impl JobHandler for WebhookDeliver {
    async fn run(&self, job: &Job) -> Result<(), String> {
        let delivery_id = job.payload["delivery_id"]
            .as_str()
            .and_then(|s| Uuid::parse_str(s).ok())
            .ok_or("payload has no delivery_id")?;
        let Some(out) = self
            .store
            .outgoing(delivery_id)
            .await
            .map_err(|e| format!("reading the delivery: {e}"))?
        else {
            return Ok(());
        };
        let id = delivery_id.to_string();
        let timestamp = OffsetDateTime::now_utc().unix_timestamp();
        let signature =
            sign(&out.secret, &id, timestamp, &out.body).map_err(|e| format!("signing: {e}"))?;
        let timestamp = timestamp.to_string();
        let headers = [
            ("content-type", "application/json"),
            ("webhook-id", id.as_str()),
            ("webhook-timestamp", timestamp.as_str()),
            ("webhook-signature", signature.as_str()),
        ];
        let sent = self.client.post(&out.url, &headers, out.body).await;
        match sent {
            Ok(r) => {
                self.store
                    .record_attempt(delivery_id, Ok(r.status))
                    .await
                    .map_err(|e| format!("recording the attempt: {e}"))?;
                if r.is_success() {
                    Ok(())
                } else {
                    Err(format!("the receiver answered HTTP {}", r.status))
                }
            }
            Err(e @ (OutboundError::Blocked(_) | OutboundError::Invalid(_))) => {
                // The destination is refused by policy: retrying cannot help.
                let message = e.to_string();
                tracing::warn!(%delivery_id, error = %message, "webhook delivery refused");
                self.store
                    .record_attempt(delivery_id, Err(&message))
                    .await
                    .map_err(|e| format!("recording the attempt: {e}"))?;
                Ok(())
            }
            Err(e) => {
                let message = e.to_string();
                self.store
                    .record_attempt(delivery_id, Err(&message))
                    .await
                    .map_err(|e| format!("recording the attempt: {e}"))?;
                Err(message)
            }
        }
    }
}
