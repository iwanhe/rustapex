//! Outgoing webhooks (E11-003, ADR-0028).
//!
//! An administrator registers, per application, a URL and the workflow events it receives.
//! The workflow engine enqueues [`EVENT_JOB`] in the transaction that records an event, when
//! an enabled webhook of the application subscribes to it. That job fans out: one
//! `webhook_deliveries` row and one [`DELIVER_JOB`] per subscribed webhook, so each endpoint
//! retries on its own. Requests follow [Standard Webhooks]: a JSON body
//! `{type, timestamp, data}` and the headers `webhook-id`, `webhook-timestamp` and
//! `webhook-signature` (`v1,` + base64 HMAC-SHA256 of `id.timestamp.body`).
//!
//! Each webhook receives at most its rate limit per minute; a delivery over it waits for its
//! slot instead of being dropped. A daily job deletes finished deliveries after the retention
//! period (ADR-0050).
//!
//! Payloads carry the workflow facts (application, workflow, record key, step, actor, status,
//! comment), never the record's data. Every request goes through `rustapex-outbound`.
//!
//! [Standard Webhooks]: https://www.standardwebhooks.com/

mod store;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use hmac::{Hmac, KeyInit, Mac};
use sha2::Sha256;

pub use store::{Delivery, NewWebhook, Outgoing, Webhook, WebhookPatch, WebhookStore};

/// Fans one workflow event out to the subscribed webhooks. Payload `{"event_id": 42}`.
pub const EVENT_JOB: &str = "webhook.event";
/// Sends one delivery. Payload `{"delivery_id": "…"}`.
pub const DELIVER_JOB: &str = "webhook.deliver";
/// Attempts per delivery: about 21 minutes of retries with the default backoff.
pub const DELIVERY_ATTEMPTS: i32 = 8;
/// Deletes old finished deliveries, daily (ADR-0050). No payload.
pub const PRUNE_JOB: &str = "webhook.prune";
/// Requests per minute a webhook receives when it sets no limit of its own.
pub const DEFAULT_RATE_LIMIT_PER_MINUTE: i32 = 60;
/// Highest rate limit a webhook or the server may set, per minute.
pub const MAX_RATE_LIMIT_PER_MINUTE: i32 = 600;
/// Most webhooks one application may register.
pub const MAX_WEBHOOKS_PER_APPLICATION: i64 = 20;
/// The event sent by the ping endpoint; not subscribable.
pub const PING: &str = "ping";

/// The events a webhook can subscribe to, one per workflow trail action.
pub const EVENT_TYPES: [&str; 6] = [
    "workflow.submitted",
    "workflow.approved",
    "workflow.rejected",
    "workflow.returned",
    "workflow.cancelled",
    "workflow.escalated",
];

/// The event type for a `workflow_events.action`.
#[must_use]
pub fn event_type_for_action(action: &str) -> Option<&'static str> {
    Some(match action {
        "submit" => "workflow.submitted",
        "approve" => "workflow.approved",
        "reject" => "workflow.rejected",
        "return" => "workflow.returned",
        "cancel" => "workflow.cancelled",
        "escalate" => "workflow.escalated",
        _ => return None,
    })
}

/// Why a webhook operation failed.
#[derive(Debug, thiserror::Error)]
pub enum WebhookError {
    #[error("{0}")]
    Invalid(String),
    #[error("webhook not found")]
    NotFound,
    #[error("{0}")]
    Conflict(String),
    #[error("could not generate a secret")]
    Random,
    #[error("could not queue the delivery: {0}")]
    Queue(String),
    #[error(transparent)]
    Database(#[from] sqlx::Error),
}

impl From<rustapex_jobs::JobError> for WebhookError {
    fn from(e: rustapex_jobs::JobError) -> Self {
        match e {
            rustapex_jobs::JobError::Database(d) => Self::Database(d),
            other => Self::Queue(other.to_string()),
        }
    }
}

const SECRET_PREFIX: &str = "whsec_";

/// A new signing secret: `whsec_` and 32 random bytes in base64.
pub fn new_secret() -> Result<String, WebhookError> {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).map_err(|_| WebhookError::Random)?;
    Ok(format!("{SECRET_PREFIX}{}", STANDARD.encode(bytes)))
}

fn mac(secret: &str, id: &str, timestamp: i64, body: &[u8]) -> Result<Hmac<Sha256>, WebhookError> {
    let key = secret
        .strip_prefix(SECRET_PREFIX)
        .and_then(|k| STANDARD.decode(k).ok())
        .ok_or_else(|| WebhookError::Invalid("malformed webhook secret".to_owned()))?;
    let mut mac = Hmac::<Sha256>::new_from_slice(&key)
        .map_err(|_| WebhookError::Invalid("malformed webhook secret".to_owned()))?;
    mac.update(id.as_bytes());
    mac.update(b".");
    mac.update(timestamp.to_string().as_bytes());
    mac.update(b".");
    mac.update(body);
    Ok(mac)
}

/// The `webhook-signature` header value: `v1,<base64 HMAC-SHA256 of id.timestamp.body>`.
pub fn sign(secret: &str, id: &str, timestamp: i64, body: &[u8]) -> Result<String, WebhookError> {
    let tag = mac(secret, id, timestamp, body)?.finalize().into_bytes();
    Ok(format!("v1,{}", STANDARD.encode(tag)))
}

/// Whether one of the space-separated signatures in `header` is valid, in constant time.
/// What a receiver does; used by the tests.
#[must_use]
pub fn verify(secret: &str, id: &str, timestamp: i64, body: &[u8], header: &str) -> bool {
    header.split(' ').any(|sig| {
        let Some(tag) = sig
            .strip_prefix("v1,")
            .and_then(|b| STANDARD.decode(b).ok())
        else {
            return false;
        };
        mac(secret, id, timestamp, body).is_ok_and(|m| m.verify_slice(&tag).is_ok())
    })
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use super::*;

    #[test]
    fn signs_like_the_standard_webhooks_example() {
        // Test vector from the Standard Webhooks specification.
        let secret = "whsec_MfKQ9r8GKYqrTwjUPD8ILPZIo2LaLaSw";
        let id = "msg_p5jXN8AQM9LWM0D4loKWxJek";
        let body = br#"{"test": 2432232314}"#;
        let sig = sign(secret, id, 1_614_265_330, body).unwrap();
        assert_eq!(sig, "v1,g0hM9SsE+OTPJTGt/tmIKtSyZlE3uFJELVlNIOLJ1OE=");
        assert!(verify(
            secret,
            id,
            1_614_265_330,
            body,
            &format!("v1,bogus {sig}")
        ));
        assert!(!verify(secret, id, 1_614_265_331, body, &sig));
        assert!(!verify(secret, id, 1_614_265_330, b"{}", &sig));
        assert!(!verify("whsec_AAAA", id, 1_614_265_330, body, &sig));
    }

    #[test]
    fn secrets_are_random_and_well_formed() {
        let a = new_secret().unwrap();
        let b = new_secret().unwrap();
        assert_ne!(a, b);
        assert!(a.starts_with("whsec_"));
        assert_eq!(STANDARD.decode(&a[6..]).unwrap().len(), 32);
        assert!(sign("not-a-secret", "x", 1, b"").is_err());
    }

    #[test]
    fn maps_actions_to_events() {
        for action in [
            "submit", "approve", "reject", "return", "cancel", "escalate",
        ] {
            let t = event_type_for_action(action).unwrap();
            assert!(EVENT_TYPES.contains(&t));
        }
        assert_eq!(event_type_for_action("delete"), None);
    }
}
