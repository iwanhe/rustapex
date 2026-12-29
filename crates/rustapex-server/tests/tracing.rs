//! OpenTelemetry trace context (E02-007, ADR-0036): a request continues the caller's trace
//! (`traceparent`) and its span is named after the route template.

#![allow(clippy::unwrap_used)] // test helpers panic on failure by design

use axum::body::Body;
use axum::http::{Request, StatusCode};
use opentelemetry::trace::{SpanKind, TraceId, TracerProvider as _};
use opentelemetry_sdk::propagation::TraceContextPropagator;
use opentelemetry_sdk::trace::{InMemorySpanExporter, SdkTracerProvider};
use rustapex_server::{AppState, router};
use sqlx::PgPool;
use tower::ServiceExt;
use tracing_subscriber::layer::SubscriberExt as _;

const TRACE: &str = "4bf92f3577b34da6a3ce929d0e0e4736";

async fn spans_of(
    pool: PgPool,
    uri: &str,
    traceparent: Option<&str>,
) -> Vec<opentelemetry_sdk::trace::SpanData> {
    opentelemetry::global::set_text_map_propagator(TraceContextPropagator::new());
    let exporter = InMemorySpanExporter::default();
    let provider = SdkTracerProvider::builder()
        .with_simple_exporter(exporter.clone())
        .build();
    let subscriber = tracing_subscriber::registry()
        .with(tracing_opentelemetry::layer().with_tracer(provider.tracer("test")));
    let _guard = tracing::subscriber::set_default(subscriber);
    let app = router(AppState::new(pool));
    let mut request = Request::builder().uri(uri);
    if let Some(tp) = traceparent {
        request = request.header("traceparent", tp);
    }
    let response = app
        .oneshot(request.body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    drop(response);
    provider.force_flush().unwrap();
    exporter.get_finished_spans().unwrap()
}

#[sqlx::test(migrator = "rustapex_db_postgres::MIGRATOR")]
async fn a_request_continues_the_callers_trace(pool: PgPool) {
    let spans = spans_of(
        pool,
        "/health",
        Some(&format!("00-{TRACE}-00f067aa0ba902b7-01")),
    )
    .await;
    let span = spans
        .iter()
        .find(|s| s.span_kind == SpanKind::Server)
        .unwrap_or_else(|| panic!("no server span: {spans:#?}"));
    assert_eq!(
        span.span_context.trace_id(),
        TraceId::from_hex(TRACE).unwrap()
    );
    assert_eq!(span.parent_span_id.to_string(), "00f067aa0ba902b7");
    assert_eq!(span.name, "GET /health");
    let route = span
        .attributes
        .iter()
        .find(|kv| kv.key.as_str() == "http.route")
        .map(|kv| kv.value.to_string());
    assert_eq!(route.as_deref(), Some("/health"));
}

#[sqlx::test(migrator = "rustapex_db_postgres::MIGRATOR")]
async fn without_a_valid_traceparent_a_new_trace_starts(pool: PgPool) {
    let spans = spans_of(pool, "/health", Some("00-not-a-valid-trace")).await;
    let span = spans
        .iter()
        .find(|s| s.span_kind == SpanKind::Server)
        .unwrap_or_else(|| panic!("no server span: {spans:#?}"));
    assert_ne!(
        span.span_context.trace_id(),
        TraceId::from_hex(TRACE).unwrap()
    );
    assert!(span.span_context.is_valid());
    assert_eq!(span.parent_span_id.to_string(), "0000000000000000");
}
