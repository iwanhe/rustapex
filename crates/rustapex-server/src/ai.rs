//! The configured AI provider and how many drafts may run at once (E13-001, ADR-0042).

use std::sync::Arc;

use tokio::sync::Semaphore;

/// Drafts that may run on this replica at the same time. Each one is a request to a paid or
/// local model that can take minutes; more callers get 429 and try again later.
const CONCURRENT_DRAFTS: usize = 4;

#[derive(Debug, Clone)]
pub struct Ai {
    provider: Arc<dyn rustapex_ai::Provider>,
    permits: Arc<Semaphore>,
}

impl Ai {
    pub fn new(provider: Arc<dyn rustapex_ai::Provider>) -> Self {
        Self {
            provider,
            permits: Arc::new(Semaphore::new(CONCURRENT_DRAFTS)),
        }
    }

    pub fn provider(&self) -> &dyn rustapex_ai::Provider {
        self.provider.as_ref()
    }

    /// A slot for one draft, or `None` when all are taken.
    pub fn slot(&self) -> Option<tokio::sync::OwnedSemaphorePermit> {
        Arc::clone(&self.permits).try_acquire_owned().ok()
    }
}
