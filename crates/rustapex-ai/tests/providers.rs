//! The Anthropic provider against the SDK's mock transport, and the OpenAI-compatible provider
//! against a local server: what they send and how they read replies (ADR-0042).
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::time::Duration;

use anthropic::Client;
use anthropic::transport::mock::MockHttpClient;
use axum::Json;
use axum::http::{HeaderMap, StatusCode};
use axum::routing::post;
use rustapex_ai::{
    AiError, AnthropicProvider, OpenAiCompatibleProvider, Prompt, Provider, ProviderKind, Settings,
};
use serde_json::{Value, json};

fn prompt() -> Prompt {
    Prompt {
        system: "instructions".to_owned(),
        user: "the task".to_owned(),
    }
}

fn mock_client(mock: &MockHttpClient) -> Client {
    Client::builder()
        .api_key("test-key")
        .max_retries(0)
        .http_client(mock.clone())
        .build()
        .unwrap()
}

/// A streamed message with one text block.
fn stream(mock: &MockHttpClient, text: &str, stop_reason: &str) {
    let message = json!({
        "id": "msg_1", "type": "message", "role": "assistant", "model": "claude-opus-5-6",
        "content": [], "stop_reason": null, "stop_sequence": null,
        "usage": { "input_tokens": 1200, "output_tokens": 1 }
    });
    mock.push_events([
        (
            "message_start",
            json!({ "type": "message_start", "message": message }),
        ),
        (
            "content_block_start",
            json!({ "type": "content_block_start", "index": 0,
                    "content_block": { "type": "text", "text": "" } }),
        ),
        (
            "content_block_delta",
            json!({ "type": "content_block_delta", "index": 0,
                    "delta": { "type": "text_delta", "text": text } }),
        ),
        (
            "content_block_stop",
            json!({ "type": "content_block_stop", "index": 0 }),
        ),
        (
            "message_delta",
            json!({ "type": "message_delta",
                    "delta": { "stop_reason": stop_reason, "stop_sequence": null },
                    "usage": { "output_tokens": 345 } }),
        ),
        ("message_stop", json!({ "type": "message_stop" })),
    ]);
}

fn anthropic(mock: &MockHttpClient, effort: &str) -> AnthropicProvider {
    let settings = Settings {
        kind: ProviderKind::Anthropic,
        effort: effort.to_owned(),
        ..Settings::default()
    };
    AnthropicProvider::with_client(mock_client(mock), &settings).unwrap()
}

#[tokio::test]
async fn anthropic_streams_one_cached_request_with_fallbacks() {
    let mock = MockHttpClient::new();
    stream(&mock, "{\"ok\":true}", "end_turn");
    let ai = anthropic(&mock, "");
    assert_eq!(ai.model(), "claude-opus-5-6");
    let reply = ai.complete(&prompt()).await.unwrap();
    assert_eq!(reply.text, "{\"ok\":true}");
    assert_eq!(reply.model, "claude-opus-5-6");
    assert_eq!(
        (reply.usage.input_tokens, reply.usage.output_tokens),
        (1200, 345)
    );

    let request = mock.last_request();
    let body = request.json();
    assert_eq!(body["model"], "claude-opus-5-6");
    assert_eq!(body["stream"], true);
    assert_eq!(body["max_tokens"], 64000);
    assert_eq!(body["output_config"]["effort"], "medium");
    assert_eq!(body["fallbacks"], "default");
    assert_eq!(body["system"][0]["text"], "instructions");
    assert_eq!(body["system"][0]["cache_control"]["type"], "ephemeral");
    assert_eq!(body["messages"][0]["role"], "user");
    assert!(
        body.get("thinking").is_none(),
        "adaptive thinking is the model's default"
    );
    assert!(
        request
            .header("anthropic-beta")
            .unwrap()
            .contains("server-side-fallback-2026-07-01")
    );
}

#[tokio::test]
async fn anthropic_refusals_and_cut_off_replies_are_errors() {
    let mock = MockHttpClient::new();
    stream(&mock, "", "refusal");
    stream(&mock, "{\"pages\": [", "max_tokens");
    let ai = anthropic(&mock, "high");
    assert!(matches!(
        ai.complete(&prompt()).await,
        Err(AiError::Refused(_))
    ));
    assert!(matches!(
        ai.complete(&prompt()).await,
        Err(AiError::Truncated)
    ));
    assert_eq!(mock.requests()[0].json()["output_config"]["effort"], "high");

    mock.push_json(
        401,
        json!({ "type": "error",
        "error": { "type": "authentication_error", "message": "invalid x-api-key" } }),
    );
    let err = ai.complete(&prompt()).await.unwrap_err();
    assert!(matches!(err, AiError::Provider(_)), "{err}");
    assert!(!err.to_string().contains("test-key"));
}

#[test]
fn anthropic_effort_is_checked() {
    let mock = MockHttpClient::new();
    let settings = Settings {
        kind: ProviderKind::Anthropic,
        effort: "extreme".to_owned(),
        ..Settings::default()
    };
    assert!(matches!(
        AnthropicProvider::with_client(mock_client(&mock), &settings),
        Err(AiError::Config(_))
    ));
}

// --- OpenAI-compatible --------------------------------------------------------------------------

async fn server(
    reply: impl Fn(HeaderMap, Value) -> (StatusCode, Value) + Clone + Send + Sync + 'static,
) -> String {
    let app = axum::Router::new().route(
        "/v1/chat/completions",
        post(move |headers: HeaderMap, Json(body): Json<Value>| {
            let reply = reply.clone();
            async move {
                let (status, body) = reply(headers, body);
                (status, Json(body))
            }
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    format!("http://{addr}/v1")
}

fn openai(base_url: String, key: Option<&str>) -> OpenAiCompatibleProvider {
    let settings = Settings {
        kind: ProviderKind::OpenAi,
        model: "llama3.3".to_owned(),
        base_url,
        timeout: Duration::from_secs(5),
        ..Settings::default()
    };
    OpenAiCompatibleProvider::new(&settings, key).unwrap()
}

#[tokio::test]
async fn openai_compatible_asks_for_a_json_object() {
    let base = server(|headers, body| {
        assert_eq!(body["model"], "llama3.3");
        assert_eq!(body["response_format"]["type"], "json_object");
        assert_eq!(body["messages"][0]["role"], "system");
        assert_eq!(body["messages"][1]["content"], "the task");
        assert_eq!(headers["authorization"], "Bearer sk-local");
        (
            StatusCode::OK,
            json!({
                "model": "llama3.3:70b",
                "choices": [{ "finish_reason": "stop",
                              "message": { "role": "assistant", "content": "{\"ok\":1}" } }],
                "usage": { "prompt_tokens": 10, "completion_tokens": 3 }
            }),
        )
    })
    .await;
    let reply = openai(base, Some("sk-local"))
        .complete(&prompt())
        .await
        .unwrap();
    assert_eq!(reply.text, "{\"ok\":1}");
    assert_eq!(reply.model, "llama3.3:70b");
    assert_eq!(
        (reply.usage.input_tokens, reply.usage.output_tokens),
        (10, 3)
    );
}

#[tokio::test]
async fn openai_compatible_errors_are_reported_without_the_key() {
    let base = server(|headers, _| {
        assert!(headers.get("authorization").is_none(), "no key, no header");
        (
            StatusCode::TOO_MANY_REQUESTS,
            json!({ "error": { "message": "rate limit reached" } }),
        )
    })
    .await;
    let err = openai(base, None).complete(&prompt()).await.unwrap_err();
    assert!(
        err.to_string().contains("429") && err.to_string().contains("rate limit"),
        "{err}"
    );

    let cut = server(|_, _| {
        (
            StatusCode::OK,
            json!({ "choices": [{ "finish_reason": "length", "message": { "content": "{" } }] }),
        )
    })
    .await;
    assert!(matches!(
        openai(cut, None).complete(&prompt()).await,
        Err(AiError::Truncated)
    ));

    let filtered = server(|_, _| {
        (
            StatusCode::OK,
            json!({ "choices": [{ "finish_reason": "content_filter", "message": { "content": null } }] }),
        )
    })
    .await;
    assert!(matches!(
        openai(filtered, None).complete(&prompt()).await,
        Err(AiError::Refused(_))
    ));

    // Nothing listens on this port.
    let closed = openai("http://127.0.0.1:9/v1".to_owned(), Some("sk-secret"));
    let err = closed.complete(&prompt()).await.unwrap_err();
    assert!(!err.to_string().contains("sk-secret"), "{err}");
}
