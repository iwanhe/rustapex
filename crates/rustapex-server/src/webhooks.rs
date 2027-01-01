//! Outgoing webhooks (E11-003, ADR-0028): the `webhook.event` and `webhook.deliver` jobs.
//!
//! The workflow engine queues `webhook.event` with an event's trail id when an enabled
//! webhook of the application subscribes to it. That job writes one delivery per subscribed
//! webhook and queues `webhook.deliver` for each. A delivery is signed at send time
//! (Standard Webhooks) and sent through the outbound guard. A response other than 2xx, a
//! timeout or a connection failure fails the job, which retries with backoff; a destination
//! the outbound policy refuses is recorded and not retried.
//!
//! Each webhook receives at most its rate limit per minute (E11-008, ADR-0050): a delivery
//! takes the webhook's next slot before it is sent, and one whose slot is later waits for it
//! (the job is deferred, the attempt not counted). `webhook.prune` deletes old finished
//! deliveries.

use async_trait::async_trait;
use rustapex_jobs::{Job, JobHandler, Outcome};
use rustapex_outbound::{OutboundClient, OutboundError};
use rustapex_webhooks::{WebhookStore, sign};
use std::time::Duration;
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

/// The `webhook.deliver` handler: sends one signed delivery in its rate-limit slot.
pub struct WebhookDeliver {
    pub store: WebhookStore,
    pub client: OutboundClient,
    /// Requests per minute of a webhook that sets no limit of its own.
    pub default_rate_limit: i32,
}

#[async_trait]
impl JobHandler for WebhookDeliver {
    /// Without deferral: a delivery that must wait for its slot fails (and is retried).
    async fn run(&self, job: &Job) -> Result<(), String> {
        match self.attempt(job).await? {
            Outcome::Done => Ok(()),
            Outcome::Deferred { reason, .. } => Err(reason),
        }
    }

    async fn attempt(&self, job: &Job) -> Result<Outcome, String> {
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
            return Ok(Outcome::Done);
        };
        if out.limited {
            // A delivery that waited already holds its slot; any other takes the next one.
            let wait = match out.deferred_until {
                Some(slot) => self.store.held_slot(slot).await,
                None => {
                    self.store
                        .take_slot(out.webhook_id, self.default_rate_limit)
                        .await
                }
            }
            .map_err(|e| format!("taking a rate-limit slot: {e}"))?;
            if let Some(until) = wait {
                self.store
                    .defer(delivery_id, until)
                    .await
                    .map_err(|e| format!("deferring the delivery: {e}"))?;
                return Ok(Outcome::Deferred {
                    until,
                    reason: "waiting for the webhook's rate limit".to_owned(),
                });
            }
        }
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
                    Ok(Outcome::Done)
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
                Ok(Outcome::Done)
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

/// The `webhook.prune` handler: deletes finished deliveries older than the retention period.
pub struct WebhookPrune {
    pub store: WebhookStore,
    pub older_than: Duration,
}

#[async_trait]
impl JobHandler for WebhookPrune {
    async fn run(&self, _job: &Job) -> Result<(), String> {
        let deleted = self
            .store
            .prune(self.older_than)
            .await
            .map_err(|e| format!("webhook clean-up failed: {e}"))?;
        tracing::info!(deleted, "deleted old webhook deliveries");
        Ok(())
    }
}
