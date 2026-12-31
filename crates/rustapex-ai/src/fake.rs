//! A provider that returns scripted replies: tests and CI need no network and no key.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex, PoisonError};

use crate::{AiError, Prompt, Provider, Reply, Usage};

/// Returns the queued replies in order and records every prompt. With nothing queued it fails
/// like an unreachable provider.
#[derive(Debug, Clone, Default)]
pub struct FakeProvider {
    replies: Arc<Mutex<VecDeque<Result<String, String>>>>,
    prompts: Arc<Mutex<Vec<Prompt>>>,
}

impl FakeProvider {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Queues a reply text.
    pub fn reply(&self, text: impl Into<String>) -> &Self {
        self.replies
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push_back(Ok(text.into()));
        self
    }

    /// Queues a provider failure.
    pub fn fail(&self, message: impl Into<String>) -> &Self {
        self.replies
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push_back(Err(message.into()));
        self
    }

    /// Every prompt received so far, in order.
    #[must_use]
    pub fn prompts(&self) -> Vec<Prompt> {
        self.prompts
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }
}

#[async_trait::async_trait]
impl Provider for FakeProvider {
    fn name(&self) -> &'static str {
        "fake"
    }

    fn model(&self) -> &str {
        "fake"
    }

    async fn complete(&self, prompt: &Prompt) -> Result<Reply, AiError> {
        self.prompts
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(prompt.clone());
        let next = self
            .replies
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .pop_front();
        match next {
            Some(Ok(text)) => Ok(Reply {
                usage: Usage {
                    input_tokens: (prompt.system.len() + prompt.user.len()) as u64 / 4,
                    output_tokens: text.len() as u64 / 4,
                },
                text,
                model: "fake".to_owned(),
            }),
            Some(Err(message)) => Err(AiError::Provider(message)),
            None => Err(AiError::Provider("no scripted reply left".to_owned())),
        }
    }
}
