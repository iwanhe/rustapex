//! Requests against a local server: blocked by default, allowed only for listed private hosts,
//! never following redirects, and bounded by the timeout.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use axum::Router;
use axum::http::{HeaderMap, StatusCode, header};
use axum::routing::post;
use rustapex_outbound::{OutboundClient, OutboundError, OutboundPolicy};

struct Receiver {
    port: u16,
    hits: Arc<AtomicUsize>,
}

async fn receiver() -> Receiver {
    let hits = Arc::new(AtomicUsize::new(0));
    let counted = hits.clone();
    let app = Router::new()
        .route(
            "/hook",
            post(move |headers: HeaderMap, body: String| {
                let hits = counted.clone();
                async move {
                    hits.fetch_add(1, Ordering::SeqCst);
                    assert_eq!(headers["x-test"], "1");
                    assert_eq!(body, "{\"ok\":true}");
                    StatusCode::NO_CONTENT
                }
            }),
        )
        .route(
            "/redirect",
            post(|| async {
                (
                    StatusCode::TEMPORARY_REDIRECT,
                    [(header::LOCATION, "/hook")],
                )
            }),
        )
        .route(
            "/slow",
            post(|| async {
                tokio::time::sleep(Duration::from_secs(5)).await;
                StatusCode::OK
            }),
        )
        .route(
            "/fail",
            post(|| async { StatusCode::INTERNAL_SERVER_ERROR }),
        );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    Receiver { port, hits }
}

fn client(private: &[&str]) -> OutboundClient {
    OutboundClient::new(
        OutboundPolicy::new([""; 0], private)
            .unwrap()
            .with_timeout(Duration::from_millis(500)),
        "rustapex-test",
    )
}

async fn send(client: &OutboundClient, url: &str) -> Result<u16, OutboundError> {
    client
        .post(url, &[("x-test", "1")], b"{\"ok\":true}".to_vec())
        .await
        .map(|r| r.status)
}

#[tokio::test]
async fn local_addresses_are_blocked_by_default() {
    let r = receiver().await;
    let c = client(&[]);
    for url in [
        format!("http://127.0.0.1:{}/hook", r.port),
        format!("https://127.0.0.1:{}/hook", r.port),
        format!("https://localhost:{}/hook", r.port),
        "https://169.254.169.254/latest/meta-data/".to_owned(),
    ] {
        assert!(
            matches!(send(&c, &url).await, Err(OutboundError::Blocked(_))),
            "{url} must be blocked"
        );
    }
    assert_eq!(
        r.hits.load(Ordering::SeqCst),
        0,
        "nothing reached the server"
    );
}

#[tokio::test]
async fn listed_private_hosts_are_reached() {
    let r = receiver().await;
    let by_ip = client(&["127.0.0.1"]);
    assert_eq!(
        send(&by_ip, &format!("http://127.0.0.1:{}/hook", r.port))
            .await
            .unwrap(),
        204
    );
    let by_name = client(&["localhost"]);
    assert_eq!(
        send(&by_name, &format!("http://localhost:{}/hook", r.port))
            .await
            .unwrap(),
        204
    );
    assert_eq!(r.hits.load(Ordering::SeqCst), 2);
    assert_eq!(
        send(&by_ip, &format!("http://127.0.0.1:{}/fail", r.port))
            .await
            .unwrap(),
        500,
        "an error status is a response, not a transport error"
    );
}

#[tokio::test]
async fn redirects_are_not_followed() {
    let r = receiver().await;
    let c = client(&["127.0.0.1"]);
    assert_eq!(
        send(&c, &format!("http://127.0.0.1:{}/redirect", r.port))
            .await
            .unwrap(),
        307
    );
    assert_eq!(r.hits.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn slow_receivers_time_out() {
    let r = receiver().await;
    let c = client(&["127.0.0.1"]);
    let started = std::time::Instant::now();
    assert!(matches!(
        send(&c, &format!("http://127.0.0.1:{}/slow", r.port)).await,
        Err(OutboundError::Timeout)
    ));
    assert!(started.elapsed() < Duration::from_secs(3));
}

#[tokio::test]
async fn closed_ports_are_transport_errors() {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    drop(listener);
    let c = client(&["127.0.0.1"]);
    assert!(matches!(
        send(&c, &format!("http://127.0.0.1:{port}/hook")).await,
        Err(OutboundError::Request(_))
    ));
}
