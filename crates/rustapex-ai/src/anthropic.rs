//! Claude through Anthropic's official Rust SDK (`anthropic` crate, ADR-0042).
//!
//! - The client reads its credential from the environment like every Anthropic SDK:
//!   `ANTHROPIC_API_KEY`, or a profile from `ant auth login`.
//! - The model defaults to `claude-opus-5-6` with adaptive thinking (always on for it) and an
//!   explicit effort (`medium` unless set).
//! - The reply streams, so a long document does not run into HTTP timeouts.
//! - The instructions and the JSON Schema are the same in every request and are cached.
//! - Server-side fallbacks are on: if the model declines, the API runs the same request on a
//!   fallback model in the same call. A refusal of the whole chain is an [`AiError::Refused`].

use anthropic::Client;
use anthropic::types::beta::messages::{
    BetaCacheControl, BetaEffortLevel, BetaFallbacksParam, BetaMessageParam, BetaOutputConfig,
    BetaStopReason, BetaTextBlockParam, MessageCreateParams,
};

use crate::{AiError, Prompt, Provider, Reply, Settings, Usage};

/// The model used when `RUSTAPEX_AI_MODEL` is empty.
pub const DEFAULT_MODEL: &str = "claude-opus-5-6";
/// Room for a complete application document; streaming keeps it within HTTP limits.
const MAX_TOKENS: i64 = 64_000;
const FALLBACK_BETA: &str = "server-side-fallback-2026-07-01";

#[derive(Debug, Clone)]
pub struct AnthropicProvider {
    client: Client,
    model: String,
    effort: BetaEffortLevel,
    timeout: std::time::Duration,
}

impl AnthropicProvider {
    /// A provider whose client reads its credential from the environment.
    pub fn from_env(settings: &Settings) -> Result<Self, AiError> {
        let client = Client::from_env().map_err(|e| {
            AiError::Config(format!(
                "the Anthropic client found no credential (set ANTHROPIC_API_KEY): {e}"
            ))
        })?;
        Self::with_client(client, settings)
    }

    /// A provider on a client built by the caller (tests use the SDK's mock transport).
    pub fn with_client(client: Client, settings: &Settings) -> Result<Self, AiError> {
        let effort = match settings.effort.trim() {
            "" | "medium" => BetaEffortLevel::Medium,
            "low" => BetaEffortLevel::Low,
            "high" => BetaEffortLevel::High,
            "xhigh" => BetaEffortLevel::XHigh,
            "max" => BetaEffortLevel::Max,
            other => {
                return Err(AiError::Config(format!(
                    "RUSTAPEX_AI_EFFORT `{other}` is not one of low, medium, high, xhigh, max"
                )));
            }
        };
        let model = match settings.model.trim() {
            "" => DEFAULT_MODEL.to_owned(),
            m => m.to_owned(),
        };
        Ok(Self {
            client,
            model,
            effort,
            timeout: settings.timeout,
        })
    }

    async fn call(&self, prompt: &Prompt) -> Result<Reply, AiError> {
        let system = BetaTextBlockParam::new(prompt.system.clone())
            .cache_control(BetaCacheControl::ephemeral());
        let params = MessageCreateParams::new(
            self.model.clone(),
            [BetaMessageParam::user(prompt.user.clone())],
            MAX_TOKENS,
        )
        .system(vec![system])
        .output_config(BetaOutputConfig::new().effort(self.effort.clone()))
        .add_beta(FALLBACK_BETA)
        .fallbacks(BetaFallbacksParam::Default);

        let mut stream = self
            .client
            .beta()
            .messages()
            .create_stream(params)
            .accumulate()
            .await
            .map_err(provider)?;
        while stream.try_next().await.map_err(provider)?.is_some() {}
        let message = stream.final_message().await.map_err(provider)?;

        match &message.stop_reason {
            Some(BetaStopReason::Refusal) => {
                let category = message
                    .stop_details
                    .as_ref()
                    .and_then(|d| serde_json::to_value(d).ok())
                    .and_then(|d| {
                        d.get("category")
                            .and_then(|c| c.as_str())
                            .map(str::to_owned)
                    });
                return Err(AiError::Refused(category));
            }
            Some(BetaStopReason::MaxTokens) => return Err(AiError::Truncated),
            _ => {}
        }
        let usage = Usage {
            input_tokens: u64::try_from(message.usage.input_tokens).unwrap_or_default(),
            output_tokens: u64::try_from(message.usage.output_tokens).unwrap_or_default(),
        };
        Ok(Reply {
            text: message.text(),
            model: message.model.to_string(),
            usage,
        })
    }
}

/// The SDK's error, without anything that could carry the credential (its messages never do).
fn provider(e: impl std::fmt::Display) -> AiError {
    AiError::Provider(e.to_string())
}

#[async_trait::async_trait]
impl Provider for AnthropicProvider {
    fn name(&self) -> &'static str {
        "anthropic"
    }

    fn model(&self) -> &str {
        &self.model
    }

    async fn complete(&self, prompt: &Prompt) -> Result<Reply, AiError> {
        tokio::time::timeout(self.timeout, self.call(prompt))
            .await
            .map_err(|_| AiError::Timeout(self.timeout))?
    }
}
