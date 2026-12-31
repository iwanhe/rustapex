//! Any server with an OpenAI-compatible Chat Completions API: OpenAI, Azure OpenAI, and local
//! models through Ollama, vLLM or LM Studio (ADR-0042). The reply is asked for as a JSON object.

use serde_json::{Value, json};

use crate::{AiError, Prompt, Provider, Reply, Settings, Usage};

#[derive(Debug, Clone)]
pub struct OpenAiCompatibleProvider {
    http: reqwest::Client,
    url: String,
    model: String,
    api_key: Option<String>,
    timeout: std::time::Duration,
}

impl OpenAiCompatibleProvider {
    /// `settings.base_url` (http or https) and `settings.model` are required; `api_key` is sent
    /// as a bearer token when given.
    pub fn new(settings: &Settings, api_key: Option<&str>) -> Result<Self, AiError> {
        let base = settings.base_url.trim().trim_end_matches('/');
        if !(base.starts_with("https://") || base.starts_with("http://")) {
            return Err(AiError::Config(
                "RUSTAPEX_AI_BASE_URL must be the http(s) address of an OpenAI-compatible API, such as https://api.openai.com/v1".to_owned(),
            ));
        }
        let model = settings.model.trim();
        if model.is_empty() {
            return Err(AiError::Config(
                "RUSTAPEX_AI_MODEL is required for an OpenAI-compatible provider".to_owned(),
            ));
        }
        let http = reqwest::Client::builder()
            .user_agent(concat!("rustapex/", env!("CARGO_PKG_VERSION")))
            .timeout(settings.timeout)
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .map_err(|e| AiError::Config(e.to_string()))?;
        Ok(Self {
            http,
            url: format!("{base}/chat/completions"),
            model: model.to_owned(),
            api_key: api_key.filter(|k| !k.trim().is_empty()).map(str::to_owned),
            timeout: settings.timeout,
        })
    }
}

#[async_trait::async_trait]
impl Provider for OpenAiCompatibleProvider {
    fn name(&self) -> &'static str {
        "openai"
    }

    fn model(&self) -> &str {
        &self.model
    }

    async fn complete(&self, prompt: &Prompt) -> Result<Reply, AiError> {
        let body = json!({
            "model": self.model,
            "messages": [
                { "role": "system", "content": prompt.system },
                { "role": "user", "content": prompt.user },
            ],
            "response_format": { "type": "json_object" },
        });
        let mut request = self.http.post(&self.url).json(&body);
        if let Some(key) = &self.api_key {
            request = request.bearer_auth(key);
        }
        let response = request.send().await.map_err(|e| {
            if e.is_timeout() {
                AiError::Timeout(self.timeout)
            } else {
                // Without the URL: it can carry a deployment name or a key in its query.
                AiError::Provider(e.without_url().to_string())
            }
        })?;
        let status = response.status();
        let answer: Value = response.json().await.map_err(|e| {
            AiError::Provider(format!("the reply is not JSON: {}", e.without_url()))
        })?;
        if !status.is_success() {
            let message = answer["error"]["message"]
                .as_str()
                .unwrap_or("no error message");
            let message: String = message.chars().take(300).collect();
            return Err(AiError::Provider(format!("HTTP {status}: {message}")));
        }
        let choice = &answer["choices"][0];
        match choice["finish_reason"].as_str() {
            Some("length") => return Err(AiError::Truncated),
            Some("content_filter") => return Err(AiError::Refused(None)),
            _ => {}
        }
        if let Some(refusal) = choice["message"]["refusal"].as_str()
            && !refusal.is_empty()
        {
            return Err(AiError::Refused(None));
        }
        let text = choice["message"]["content"]
            .as_str()
            .ok_or_else(|| AiError::Provider("the reply has no message content".to_owned()))?
            .to_owned();
        Ok(Reply {
            text,
            model: answer["model"].as_str().unwrap_or(&self.model).to_owned(),
            usage: Usage {
                input_tokens: answer["usage"]["prompt_tokens"]
                    .as_u64()
                    .unwrap_or_default(),
                output_tokens: answer["usage"]["completion_tokens"]
                    .as_u64()
                    .unwrap_or_default(),
            },
        })
    }
}
