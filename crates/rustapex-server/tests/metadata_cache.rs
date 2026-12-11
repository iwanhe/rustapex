//! Runtime metadata cache (E04-010, ADR-0016): fewer database round trips per page request,
//! and a publish is visible on every replica within the documented bound.
#![allow(clippy::unwrap_used)]

use std::time::{Duration, Instant};

use axum::Router;
use axum::body::Body;
use axum::http::{Method, Request, StatusCode, header};
use http_body_util::BodyExt;
use rustapex_server::{AppState, router};
use serde_json::{Value, json};
use sqlx::PgPool;
use tower::ServiceExt;
use tracing_subscriber::layer::SubscriberExt as _;

mod common;
use common::TOKEN;

const SLUG: &str = "cache-demo";
const PAGE: &str = "/api/v1/runtime/apps/cache-demo/page?path=/";

/// A public application whose only page says `text`.
fn doc(text: &str) -> Value {
    json!({
        "schema_version": "1.0",
        "application": {
            "id": "app_cache_demo", "name": "Cache demo", "slug": SLUG, "version": "1.0.0",
            "security": { "authentication": false }
        },
        "pages": [{
            "id": "home", "page_number": 1, "name": "Home", "path": "/",
            "regions": [{ "id": "hello", "type": "region", "text": text }]
        }]
    })
}

struct Replica {
    router: Router,
    state: AppState,
}

impl Replica {
    fn new(pool: &PgPool, ttl: Duration) -> Self {
        let state = AppState::builder(pool.clone())
            .metadata_cache_ttl(ttl)
            .build();
        Self {
            router: router(state.clone()),
            state,
        }
    }

    async fn send(&self, method: Method, uri: &str, body: Option<Value>) -> (StatusCode, Value) {
        let mut req = Request::builder()
            .method(method)
            .uri(uri)
            .header(header::AUTHORIZATION, format!("Bearer {TOKEN}"))
            .header(header::CONTENT_TYPE, "application/json");
        if body.is_none() {
            req = req.header(header::CONTENT_LENGTH, "0");
        }
        let req = req
            .body(body.map_or_else(Body::empty, |b| Body::from(b.to_string())))
            .unwrap();
        let res = self.router.clone().oneshot(req).await.unwrap();
        let status = res.status();
        let bytes = res.into_body().collect().await.unwrap().to_bytes();
        (
            status,
            serde_json::from_slice(&bytes).unwrap_or(Value::Null),
        )
    }

    /// The text the runtime currently serves (`None` when the app is not served).
    async fn served(&self) -> Option<String> {
        let (status, body) = self.send(Method::GET, PAGE, None).await;
        (status == StatusCode::OK).then(|| {
            body["page"]["regions"][0]["text"]
                .as_str()
                .unwrap()
                .to_owned()
        })
    }

    async fn create(&self, text: &str) {
        let (status, body) = self
            .send(Method::POST, "/api/v1/applications", Some(doc(text)))
            .await;
        assert_eq!(status, StatusCode::CREATED, "{body}");
        self.publish().await;
    }

    async fn change(&self, text: &str) {
        let (status, body) = self
            .send(
                Method::PUT,
                &format!("/api/v1/applications/{SLUG}/draft"),
                Some(doc(text)),
            )
            .await;
        assert!(status.is_success(), "{status}: {body}");
    }

    async fn publish(&self) {
        let (status, body) = self
            .send(
                Method::POST,
                &format!("/api/v1/applications/{SLUG}/publish"),
                None,
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{body}");
    }
}

#[sqlx::test(migrator = "rustapex_db_postgres::MIGRATOR")]
async fn page_requests_are_served_from_the_cache(pool: PgPool) {
    common::seed_admin(&pool).await;
    let app = Replica::new(&pool, Duration::from_secs(60));
    app.create("one").await;

    for _ in 0..20 {
        assert_eq!(app.served().await.as_deref(), Some("one"));
    }
    let stats = app.state.metadata_cache().stats();
    assert_eq!((stats.loads, stats.hits), (1, 19), "{stats:?}");

    // A saved draft is not live: the cache keeps serving the published revision.
    app.change("two").await;
    assert_eq!(app.served().await.as_deref(), Some("one"));

    // Publishing on this replica is visible on its very next request.
    app.publish().await;
    assert_eq!(app.served().await.as_deref(), Some("two"));
    assert_eq!(app.state.metadata_cache().stats().loads, 2);

    // So are a rollback and an archive (404 at once, not after the TTL).
    let (status, body) = app
        .send(
            Method::POST,
            &format!("/api/v1/applications/{SLUG}/rollback"),
            Some(json!({ "revision": 1 })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(app.served().await.as_deref(), Some("one"));
    let (status, _) = app
        .send(
            Method::DELETE,
            &format!("/api/v1/applications/{SLUG}"),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    assert_eq!(app.served().await, None);
    let (status, body) = app.send(Method::GET, PAGE, None).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");

    // Unknown applications are never cached (no entry per probed slug).
    for i in 0..5 {
        let (status, _) = app
            .send(
                Method::GET,
                &format!("/api/v1/runtime/apps/nope-{i}/page?path=/"),
                None,
            )
            .await;
        assert_eq!(status, StatusCode::NOT_FOUND);
    }
}

#[sqlx::test(migrator = "rustapex_db_postgres::MIGRATOR")]
async fn other_replicas_see_a_publish_within_the_bound(pool: PgPool) {
    common::seed_admin(&pool).await;
    let writer = Replica::new(&pool, Duration::from_secs(60));
    writer.create("one").await;

    // Replica that listens for notifications (as `serve` does), with a long TTL.
    let listening = Replica::new(&pool, Duration::from_secs(60));
    let task = listening.state.spawn_metadata_listener();
    wait_until_listening(&pool).await;
    // Replica without a listener and a short TTL: bounded by the TTL alone.
    let short_ttl = Replica::new(&pool, Duration::from_millis(300));
    // Replica without a listener and a long TTL: proves that entries really are cached.
    let unnotified = Replica::new(&pool, Duration::from_secs(60));
    for replica in [&listening, &short_ttl, &unnotified] {
        assert_eq!(replica.served().await.as_deref(), Some("one"));
    }

    // While nothing changes, an expired entry is confirmed with the small query, not reloaded.
    tokio::time::sleep(Duration::from_millis(350)).await;
    assert_eq!(short_ttl.served().await.as_deref(), Some("one"));
    let stats = short_ttl.state.metadata_cache().stats();
    assert_eq!((stats.loads, stats.revalidations), (1, 1), "{stats:?}");

    writer.change("two").await;
    writer.publish().await;

    // The listening replica drops its entry as soon as the notification arrives.
    let started = Instant::now();
    loop {
        if listening.served().await.as_deref() == Some("two") {
            break;
        }
        assert!(
            started.elapsed() < Duration::from_secs(5),
            "notification did not arrive"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    // Without a notification, the TTL is the bound.
    assert_eq!(unnotified.served().await.as_deref(), Some("one"));
    tokio::time::sleep(Duration::from_millis(350)).await;
    assert_eq!(short_ttl.served().await.as_deref(), Some("two"));
    task.abort();
}

/// Waits until the listener task has issued `LISTEN` (so the publish cannot outrun it).
async fn wait_until_listening(pool: &PgPool) {
    let started = Instant::now();
    loop {
        let n: i64 = sqlx::query_scalar(
            "select count(*) from pg_stat_activity
              where datname = current_database() and query like 'LISTEN %'",
        )
        .fetch_one(pool)
        .await
        .unwrap();
        if n > 0 {
            return;
        }
        assert!(
            started.elapsed() < Duration::from_secs(10),
            "listener did not start"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

thread_local! {
    /// Statements run on this thread while counting (each test runs on its own thread with a
    /// current-thread runtime, so the queries of its requests are logged here).
    static STATEMENTS: std::cell::Cell<Option<usize>> = const { std::cell::Cell::new(None) };
}

/// Counts SQL statements: sqlx logs one `sqlx::query` event per statement. Installed as the
/// global subscriber, so callsite interest cannot be cached as "never" by another thread.
struct CountQueries;

impl<S: tracing::Subscriber> tracing_subscriber::Layer<S> for CountQueries {
    fn register_callsite(
        &self,
        meta: &'static tracing::Metadata<'static>,
    ) -> tracing::subscriber::Interest {
        if meta.target() == "sqlx::query" {
            tracing::subscriber::Interest::always()
        } else {
            tracing::subscriber::Interest::never()
        }
    }

    fn on_event(&self, event: &tracing::Event<'_>, _: tracing_subscriber::layer::Context<'_, S>) {
        if event.metadata().target() == "sqlx::query" {
            STATEMENTS.with(|n| n.set(n.get().map(|n| n + 1)));
        }
    }
}

fn count_statements() {
    static INSTALL: std::sync::Once = std::sync::Once::new();
    INSTALL.call_once(|| {
        let _ = tracing::subscriber::set_global_default(
            tracing_subscriber::registry().with(CountQueries),
        );
        tracing::callsite::rebuild_interest_cache();
    });
    STATEMENTS.with(|n| n.set(Some(0)));
}

fn statements_counted() -> usize {
    STATEMENTS.with(|n| n.take().unwrap_or_default())
}

/// Benchmark (NFR-002): database round trips for 50 page requests of a public application,
/// with the cache disabled (TTL 0, the behaviour before E04-010) and enabled.
#[sqlx::test(migrator = "rustapex_db_postgres::MIGRATOR")]
async fn benchmark_database_round_trips_per_page_request(pool: PgPool) {
    common::seed_admin(&pool).await;
    Replica::new(&pool, Duration::ZERO).create("one").await;
    const REQUESTS: usize = 50;

    let mut results = Vec::new();
    for ttl in [Duration::ZERO, Duration::from_secs(60)] {
        let replica = Replica::new(&pool, ttl);
        count_statements();
        let started = Instant::now();
        for _ in 0..REQUESTS {
            assert_eq!(replica.served().await.as_deref(), Some("one"));
        }
        let elapsed = started.elapsed();
        let statements = statements_counted();
        println!(
            "metadata cache ttl={ttl:?}: {statements} statements for {REQUESTS} page requests \
             ({:.2} per request, {:.2} ms per request)",
            statements as f64 / REQUESTS as f64,
            elapsed.as_secs_f64() * 1000.0 / REQUESTS as f64
        );
        results.push(statements);
    }
    let (uncached, cached) = (results[0], results[1]);
    // TTL 0: the definition is read and parsed on every request. Cached: one load in total.
    assert!(uncached >= REQUESTS, "uncached: {uncached} statements");
    assert!(cached <= 2, "cached: {cached} statements");
}
