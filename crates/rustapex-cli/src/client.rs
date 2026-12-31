//! Minimal HTTP client for the RustAPEX platform API.

use anyhow::{Context as _, bail};
use reqwest::{Method, RequestBuilder, Response, StatusCode, header};
use rustapex_metadata::Format;
use serde_json::Value;

#[derive(Debug)]
pub struct Client {
    http: reqwest::Client,
    base: String,
    token: Option<String>,
}

impl Client {
    pub fn new(base: &str, token: Option<&str>) -> anyhow::Result<Self> {
        Self::with_timeout(base, token, std::time::Duration::from_secs(30))
    }

    /// A client for calls that take longer than 30 s, such as an AI draft.
    pub fn with_timeout(
        base: &str,
        token: Option<&str>,
        timeout: std::time::Duration,
    ) -> anyhow::Result<Self> {
        let http = reqwest::Client::builder()
            .user_agent(concat!("rustapex-cli/", env!("CARGO_PKG_VERSION")))
            .timeout(timeout)
            .build()?;
        Ok(Self {
            http,
            base: base.trim_end_matches('/').to_owned(),
            token: token.filter(|t| !t.is_empty()).map(str::to_owned),
        })
    }

    fn request(&self, method: Method, path: &str) -> RequestBuilder {
        let req = self.http.request(method, format!("{}{path}", self.base));
        match &self.token {
            Some(t) => req.bearer_auth(t),
            None => req,
        }
    }

    pub async fn probe(&self, path: &str) -> anyhow::Result<(StatusCode, String)> {
        let res = self
            .request(Method::GET, path)
            .send()
            .await
            .with_context(|| format!("connecting to {}", self.base))?;
        Ok((res.status(), res.text().await.unwrap_or_default()))
    }

    pub async fn get_json(&self, path: &str) -> anyhow::Result<Value> {
        let res = self.send(self.request(Method::GET, path)).await?;
        Ok(res.json().await?)
    }

    pub async fn get_text(&self, path: &str) -> anyhow::Result<String> {
        let res = self.send(self.request(Method::GET, path)).await?;
        Ok(res.text().await?)
    }

    pub async fn post_json(&self, path: &str, body: Option<&Value>) -> anyhow::Result<Value> {
        let mut req = self.request(Method::POST, path);
        if let Some(b) = body {
            req = req.json(b);
        }
        Ok(self.send(req).await?.json().await?)
    }

    /// Posts JSON and returns the answer with its status; only 422 is returned as an answer,
    /// other failures are errors like [`Self::post_json`].
    pub async fn post_json_or_invalid(
        &self,
        path: &str,
        body: &Value,
    ) -> anyhow::Result<(StatusCode, Value)> {
        let res = self
            .request(Method::POST, path)
            .json(body)
            .send()
            .await
            .with_context(|| format!("connecting to {}", self.base))?;
        if res.status() == StatusCode::UNPROCESSABLE_ENTITY {
            return Ok((res.status(), res.json().await?));
        }
        let res = check(res).await?;
        Ok((res.status(), res.json().await?))
    }

    pub async fn patch_json(&self, path: &str, body: &Value) -> anyhow::Result<Value> {
        let req = self.request(Method::PATCH, path).json(body);
        Ok(self.send(req).await?.json().await?)
    }

    pub async fn put_json(&self, path: &str, body: &Value) -> anyhow::Result<()> {
        self.send(self.request(Method::PUT, path).json(body))
            .await?;
        Ok(())
    }

    pub async fn put(&self, path: &str) -> anyhow::Result<()> {
        self.send(self.request(Method::PUT, path)).await?;
        Ok(())
    }

    pub async fn delete(&self, path: &str) -> anyhow::Result<()> {
        self.send(self.request(Method::DELETE, path)).await?;
        Ok(())
    }

    /// Creates the application, or saves the document as its draft if it already exists.
    pub async fn import(&self, slug: &str, text: &str, format: Format) -> anyhow::Result<Value> {
        let content_type = match format {
            Format::Yaml => "application/yaml",
            Format::Json => "application/json",
        };
        let create = self
            .request(Method::POST, "/api/v1/applications")
            .header(header::CONTENT_TYPE, content_type)
            .body(text.to_owned())
            .send()
            .await
            .with_context(|| format!("connecting to {}", self.base))?;
        let res = if create.status() == StatusCode::CONFLICT {
            let update = self
                .request(Method::PUT, &format!("/api/v1/applications/{slug}/draft"))
                .header(header::CONTENT_TYPE, content_type)
                .body(text.to_owned());
            self.send(update).await?
        } else {
            check(create).await?
        };
        let mut body: Value = res.json().await?;
        let unchanged = body["unchanged"].as_bool().unwrap_or(false);
        let mut version = body["version"].take();
        version["unchanged"] = Value::Bool(unchanged);
        Ok(version)
    }

    async fn send(&self, req: RequestBuilder) -> anyhow::Result<Response> {
        let res = req
            .send()
            .await
            .with_context(|| format!("connecting to {}", self.base))?;
        check(res).await
    }
}

async fn check(res: Response) -> anyhow::Result<Response> {
    if res.status().is_success() {
        return Ok(res);
    }
    let status = res.status();
    let body: Value = res.json().await.unwrap_or(Value::Null);
    let message = body["error"]["message"]
        .as_str()
        .unwrap_or("request failed");
    let mut text = format!("{status}: {message}");
    if let Some(issues) = body["error"]["issues"].as_array() {
        for i in issues {
            text.push_str(&format!(
                "\n  [{}] {}: {}",
                i["kind"].as_str().unwrap_or("?"),
                i["path"].as_str().unwrap_or(""),
                i["message"].as_str().unwrap_or("")
            ));
        }
    }
    if status == StatusCode::UNAUTHORIZED {
        text.push_str(
            "\n  hint: set RUSTAPEX_TOKEN or pass --token (create one with `rustapex token create`)",
        );
    } else if status == StatusCode::FORBIDDEN {
        text.push_str(
            "\n  hint: the token's user lacks a platform role or the token a scope for this",
        );
    }
    bail!(text)
}

/// Percent-encodes one path segment (slugs, role names and usernames are mostly ASCII-safe,
/// but usernames may contain `@` or `.`).
pub fn encode(segment: &str) -> String {
    let mut out = String::with_capacity(segment.len());
    for b in segment.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}
