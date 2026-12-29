//! Recurring jobs: every replica enqueues each time slot, the dedupe key keeps one job per slot.

use serde_json::Value as Json;
use std::time::Duration;
use time::OffsetDateTime;

use crate::{Job, JobError, JobQueue, NewJob};

/// A job of `kind` every `every`, enqueued once per slot by however many replicas tick.
#[derive(Debug, Clone)]
pub struct Schedule {
    pub kind: String,
    pub every: Duration,
    pub payload: Json,
    pub max_attempts: i32,
}

impl Schedule {
    /// `kind` every `every` (at least one second), with an empty payload and one attempt: a
    /// failed run is followed by the next slot rather than retried.
    #[must_use]
    pub fn every(kind: impl Into<String>, every: Duration) -> Self {
        Self {
            kind: kind.into(),
            every: every.max(Duration::from_secs(1)),
            payload: Json::Object(serde_json::Map::new()),
            max_attempts: 1,
        }
    }

    /// The slot `now` falls in and when it starts.
    #[must_use]
    pub fn slot(&self, now: OffsetDateTime) -> (i64, OffsetDateTime) {
        let step = i64::try_from(self.every.as_secs())
            .unwrap_or(i64::MAX)
            .max(1);
        let slot = now.unix_timestamp().div_euclid(step);
        let start = OffsetDateTime::from_unix_timestamp(slot.saturating_mul(step)).unwrap_or(now);
        (slot, start)
    }

    /// Enqueues the job of the slot `now` falls in, unless it exists. Returns the new job.
    pub async fn tick(
        &self,
        queue: &JobQueue,
        now: OffsetDateTime,
    ) -> Result<Option<Job>, JobError> {
        let (slot, start) = self.slot(now);
        let key = format!("{}@{}s#{slot}", self.kind, self.every.as_secs());
        queue
            .enqueue(
                NewJob::new(self.kind.clone(), self.payload.clone())
                    .at(start)
                    .dedupe(key)
                    .attempts(self.max_attempts),
            )
            .await
    }
}
