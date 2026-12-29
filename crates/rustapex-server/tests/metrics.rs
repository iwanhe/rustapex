//! Prometheus metrics (E02-007, ADR-0036): latency histograms per route template on the
//! internal metrics router only.

#![allow(clippy::unwrap_used)] // test helpers panic on failure by design

use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use http_body_util::BodyExt;
use rustapex_server::telemetry::metrics;
use rustapex_server::{AppState, router};
use sqlx::PgPool;
use tower::ServiceExt;

mod common;
use common::TOKEN;

async fn get(app: &axum::Router, uri: &str, token: bool) -> (StatusCode, String, Option<String>) {
    let mut request = Request::builder().uri(uri);
    if token {
        request = request.header(header::AUTHORIZATION, format!("Bearer {TOKEN}"));
    }
    let response = app
        .clone()
        .oneshot(request.body(Body::empty()).unwrap())
        .await
        .unwrap();
    let status = response.status();
    let content_type = response
        .headers()
        .get(header::CONTENT_TYPE)
        .map(|v| v.to_str().unwrap().to_owned());
    let body = response.into_body().collect().await.unwrap().to_bytes();
    (
        status,
        String::from_utf8_lossy(&body).into_owned(),
        content_type,
    )
}

fn sample(text: &str, name: &str, labels: &str) -> Option<f64> {
    text.lines()
        .find(|l| l.starts_with(&format!("{name}{{{labels}")) || *l == format!("{name} {labels}"))
        .and_then(|l| l.rsplit(' ').next())
        .and_then(|v| v.parse().ok())
}

#[sqlx::test(migrator = "rustapex_db_postgres::MIGRATOR")]
async fn requests_are_counted_by_route_template(pool: PgPool) {
    common::seed_admin(&pool).await;
    let state = AppState::new(pool);
    let app = router(state.clone());
    let scrape = metrics::router(state);

    assert_eq!(get(&app, "/health", false).await.0, StatusCode::OK);
    assert_eq!(get(&app, "/health", false).await.0, StatusCode::OK);
    // Two different slugs, one route template.
    let (s1, _, _) = get(&app, "/api/v1/applications/secret-customer-a", true).await;
    let (s2, _, _) = get(&app, "/api/v1/applications/secret-customer-b", true).await;
    assert_eq!((s1, s2), (StatusCode::NOT_FOUND, StatusCode::NOT_FOUND));
    // No credentials: refused, still counted under the route.
    assert_eq!(
        get(&app, "/api/v1/applications", false).await.0,
        StatusCode::UNAUTHORIZED
    );
    // No route at all.
    assert_eq!(
        get(&app, "/no/such/page-12345", false).await.0,
        StatusCode::NOT_FOUND
    );

    let (status, text, content_type) = get(&scrape, "/metrics", false).await;
    assert_eq!(status, StatusCode::OK);
    assert!(
        content_type
            .unwrap()
            .starts_with("text/plain; version=0.0.4")
    );
    assert!(text.contains("# TYPE http_server_request_duration_seconds histogram"));
    assert_eq!(
        sample(
            &text,
            "http_server_request_duration_seconds_count",
            "method=\"GET\",route=\"/health\",status=\"200\""
        ),
        Some(2.0)
    );
    assert_eq!(
        sample(
            &text,
            "http_server_request_duration_seconds_count",
            "method=\"GET\",route=\"/api/v1/applications/{slug}\",status=\"404\""
        ),
        Some(2.0),
        "{text}"
    );
    assert_eq!(
        sample(
            &text,
            "http_server_request_duration_seconds_count",
            "method=\"GET\",route=\"/api/v1/applications\",status=\"401\""
        ),
        Some(1.0)
    );
    assert_eq!(
        sample(
            &text,
            "http_server_request_duration_seconds_count",
            "method=\"GET\",route=\"unmatched\",status=\"404\""
        ),
        Some(1.0)
    );
    // Buckets are cumulative and end with +Inf = count.
    let inf = sample(
        &text,
        "http_server_request_duration_seconds_bucket",
        "method=\"GET\",route=\"/health\",status=\"200\",le=\"+Inf\"",
    );
    assert_eq!(inf, Some(2.0));
    assert!(text.contains("le=\"0.3\""), "a bucket at the 300 ms target");
    // Raw paths never become labels.
    assert!(!text.contains("secret-customer"));
    assert!(!text.contains("page-12345"));
    assert_eq!(sample(&text, "http_server_active_requests", "0"), Some(0.0));
    assert!(text.contains("rustapex_build_info{version=\""));
    assert!(text.contains("rustapex_db_pool_connections{state=\"idle\"}"));
    assert!(text.contains("rustapex_metadata_cache_events_total{event=\"hit\"}"));
}

#[sqlx::test(migrator = "rustapex_db_postgres::MIGRATOR")]
async fn metrics_are_not_served_on_the_public_router(pool: PgPool) {
    let app = router(AppState::new(pool));
    let (status, body, _) = get(&app, "/metrics", false).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert!(body.contains("route not found"));
    assert!(!body.contains("http_server_request_duration_seconds"));
}
