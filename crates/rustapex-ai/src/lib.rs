//! AI drafts of application metadata (E13-001, ADR-0042).
//!
//! A [`Provider`] turns one prompt into one reply. [`draft`] builds the prompt from the user's
//! request, the current metadata and the structure of the tables it names, asks the provider for
//! a complete metadata document, and runs the reply through the same validation as anything a
//! person writes. Issues go back to the provider with their paths for another attempt, up to a
//! fixed number of attempts. The caller decides what happens to a valid document: it is a
//! proposal, saved only as a draft and never published by AI.
//!
//! Providers:
//!
//! - [`AnthropicProvider`]: Claude through Anthropic's official Rust SDK.
//! - [`OpenAiCompatibleProvider`]: any server with an OpenAI-compatible Chat Completions API
//!   (OpenAI, Azure OpenAI, Ollama, vLLM, LM Studio …).
//! - [`FakeProvider`]: scripted replies, for tests and CI (no network, no key).
//!
//! AI sees the JSON Schema, the application's metadata and table structure (names, columns,
//! types, keys); never row data.

mod anthropic;
mod draft;
mod fake;
mod openai;

use std::time::Duration;

pub use crate::anthropic::AnthropicProvider;
pub use crate::draft::{
    Attempt, Checker, Draft, DraftError, DraftRequest, MAX_ATTEMPTS, MAX_PROMPT_CHARS, Outcome,
    draft, guard,
};
pub use crate::fake::FakeProvider;
pub use crate::openai::OpenAiCompatibleProvider;

/// One request to a model: instructions (stable, cacheable) and one user message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Prompt {
    /// Instructions and the JSON Schema; the same for every request, so providers can cache it.
    pub system: String,
    /// The task: the user's request, the context and, on a later attempt, the issues to fix.
    pub user: String,
}

/// A model's answer.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Reply {
    pub text: String,
    /// The model that answered (a fallback model when the first one declined).
    pub model: String,
    pub usage: Usage,
}

/// Tokens a request used, as the provider reports them.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize)]
pub struct Usage {
    pub input_tokens: u64,
    pub output_tokens: u64,
}

impl std::ops::AddAssign for Usage {
    fn add_assign(&mut self, other: Self) {
        self.input_tokens += other.input_tokens;
        self.output_tokens += other.output_tokens;
    }
}

/// Why a provider gave no usable reply.
#[derive(Debug, thiserror::Error)]
pub enum AiError {
    /// The provider settings are incomplete or wrong.
    #[error("AI settings: {0}")]
    Config(String),
    /// The provider could not be reached, or answered with an error.
    #[error("the AI provider failed: {0}")]
    Provider(String),
    /// The model declined the request.
    #[error("the model declined the request{}", .0.as_deref().map(|c| format!(" ({c})")).unwrap_or_default())]
    Refused(Option<String>),
    /// The reply hit the output limit before the document was complete.
    #[error("the reply was cut off at the output limit")]
    Truncated,
    /// No reply within the time limit.
    #[error("the AI provider did not answer within {} s", .0.as_secs())]
    Timeout(Duration),
}

/// A model behind a fixed interface. Implementations hold their own client and settings.
#[async_trait::async_trait]
pub trait Provider: Send + Sync + std::fmt::Debug {
    /// `anthropic`, `openai` or `fake`: recorded in the audit trail.
    fn name(&self) -> &'static str;
    /// The model asked for (the reply names the one that answered).
    fn model(&self) -> &str;
    async fn complete(&self, prompt: &Prompt) -> Result<Reply, AiError>;
}

/// Which provider a server uses, from its settings (`RUSTAPEX_AI_*`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ProviderKind {
    /// AI is off: the AI endpoints answer that it is not configured.
    #[default]
    Off,
    Anthropic,
    /// An OpenAI-compatible Chat Completions API.
    OpenAi,
}

impl std::str::FromStr for ProviderKind {
    type Err = AiError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "" | "off" | "none" => Ok(Self::Off),
            "anthropic" => Ok(Self::Anthropic),
            "openai" | "openai-compatible" => Ok(Self::OpenAi),
            other => Err(AiError::Config(format!(
                "RUSTAPEX_AI_PROVIDER `{other}` is not one of off, anthropic, openai"
            ))),
        }
    }
}

/// Provider settings. Secrets are not part of it: the Anthropic client reads its credential
/// from the environment itself, and the OpenAI-compatible key is passed separately.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Settings {
    pub kind: ProviderKind,
    /// Empty: the provider's default (`claude-opus-5-6` for Anthropic; required otherwise).
    pub model: String,
    /// Anthropic only: `low`, `medium`, `high`, `xhigh` or `max`.
    pub effort: String,
    /// OpenAI-compatible only: the API's base address, such as `https://api.openai.com/v1` or
    /// `http://localhost:11434/v1`.
    pub base_url: String,
    /// Time limit of one request to the provider.
    pub timeout: Duration,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            kind: ProviderKind::Off,
            model: String::new(),
            effort: "medium".to_owned(),
            base_url: String::new(),
            timeout: Duration::from_secs(300),
        }
    }
}

/// Builds the provider of `settings`; `None` when AI is off. `api_key` is the OpenAI-compatible
/// key (optional, local servers often need none).
pub fn provider(
    settings: &Settings,
    api_key: Option<&str>,
) -> Result<Option<std::sync::Arc<dyn Provider>>, AiError> {
    Ok(match settings.kind {
        ProviderKind::Off => None,
        ProviderKind::Anthropic => {
            Some(std::sync::Arc::new(AnthropicProvider::from_env(settings)?))
        }
        ProviderKind::OpenAi => Some(std::sync::Arc::new(OpenAiCompatibleProvider::new(
            settings, api_key,
        )?)),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn provider_kinds_parse() {
        assert_eq!("".parse::<ProviderKind>().unwrap(), ProviderKind::Off);
        assert_eq!("off".parse::<ProviderKind>().unwrap(), ProviderKind::Off);
        assert_eq!(
            "Anthropic".parse::<ProviderKind>().unwrap(),
            ProviderKind::Anthropic
        );
        assert_eq!(
            "openai".parse::<ProviderKind>().unwrap(),
            ProviderKind::OpenAi
        );
        assert!("gemini".parse::<ProviderKind>().is_err());
        assert!(provider(&Settings::default(), None).unwrap().is_none());
    }

    #[test]
    fn openai_needs_a_base_url_and_a_model() {
        let settings = Settings {
            kind: ProviderKind::OpenAi,
            ..Settings::default()
        };
        assert!(matches!(provider(&settings, None), Err(AiError::Config(_))));
        let settings = Settings {
            kind: ProviderKind::OpenAi,
            base_url: "http://localhost:11434/v1".to_owned(),
            ..Settings::default()
        };
        assert!(matches!(provider(&settings, None), Err(AiError::Config(_))));
        let settings = Settings {
            kind: ProviderKind::OpenAi,
            base_url: "ftp://x".to_owned(),
            model: "llama3.3".to_owned(),
            ..Settings::default()
        };
        assert!(matches!(provider(&settings, None), Err(AiError::Config(_))));
    }
}
