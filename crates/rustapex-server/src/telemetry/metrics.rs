//! Prometheus metrics (E02-007). A small registry of fixed-bucket histograms keyed by
//! method, route template and status: route templates (`/api/v1/applications/{slug}`), never
//! raw paths, so the number of series is bounded by the routes; requests no route matched are
//! counted under `unmatched`.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::sync::Mutex;
use std::sync::atomic::{AtomicI64, Ordering};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use axum::Router;
use axum::extract::{MatchedPath, Request, State};
use axum::http::header;
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use axum::routing::get;

use crate::state::AppState;

/// Upper bounds of the latency buckets, in seconds.
pub const BUCKETS: [f64; 12] = [
    0.005, 0.01, 0.025, 0.05, 0.1, 0.25, 0.3, 0.5, 1.0, 2.5, 5.0, 10.0,
];

/// Route label of requests no route matched.
pub const UNMATCHED: &str = "unmatched";

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct Key {
    method: String,
    route: String,
    status: u16,
}

#[derive(Debug, Default)]
struct Histogram {
    /// Observations per bucket (not cumulative); the last slot is `+Inf`.
    buckets: [u64; BUCKETS.len() + 1],
    sum: f64,
    count: u64,
}

impl Histogram {
    fn observe(&mut self, seconds: f64) {
        let slot = BUCKETS
            .iter()
            .position(|b| seconds <= *b)
            .unwrap_or(BUCKETS.len());
        self.buckets[slot] += 1;
        self.sum += seconds;
        self.count += 1;
    }
}

/// The server's metrics; one per [`AppState`].
#[derive(Debug)]
pub struct Metrics {
    requests: Mutex<BTreeMap<Key, Histogram>>,
    in_flight: AtomicI64,
    started: SystemTime,
}

impl Default for Metrics {
    fn default() -> Self {
        Self {
            requests: Mutex::new(BTreeMap::new()),
            in_flight: AtomicI64::new(0),
            started: SystemTime::now(),
        }
    }
}

impl Metrics {
    /// Records one finished request.
    pub fn observe(&self, method: &str, route: &str, status: u16, seconds: f64) {
        let key = Key {
            method: method.to_owned(),
            route: route.to_owned(),
            status,
        };
        if let Ok(mut map) = self.requests.lock() {
            map.entry(key).or_default().observe(seconds);
        }
    }

    /// The Prometheus text exposition (format 0.0.4) of everything recorded, plus the
    /// gauges read from `state` now.
    #[must_use]
    pub fn render(&self, state: &AppState) -> String {
        let mut out = String::new();
        out.push_str(
            "# HELP http_server_request_duration_seconds Duration of HTTP requests, by route template.\n\
             # TYPE http_server_request_duration_seconds histogram\n",
        );
        if let Ok(map) = self.requests.lock() {
            for (key, h) in map.iter() {
                let labels = format!(
                    "method=\"{}\",route=\"{}\",status=\"{}\"",
                    escape(&key.method),
                    escape(&key.route),
                    key.status
                );
                let mut cumulative = 0;
                for (i, bound) in BUCKETS.iter().enumerate() {
                    cumulative += h.buckets[i];
                    let _ = writeln!(
                        out,
                        "http_server_request_duration_seconds_bucket{{{labels},le=\"{bound}\"}} {cumulative}"
                    );
                }
                cumulative += h.buckets[BUCKETS.len()];
                let _ = writeln!(
                    out,
                    "http_server_request_duration_seconds_bucket{{{labels},le=\"+Inf\"}} {cumulative}"
                );
                let _ = writeln!(
                    out,
                    "http_server_request_duration_seconds_sum{{{labels}}} {}",
                    h.sum
                );
                let _ = writeln!(
                    out,
                    "http_server_request_duration_seconds_count{{{labels}}} {}",
                    h.count
                );
            }
        }
        gauge(
            &mut out,
            "http_server_active_requests",
            "HTTP requests being served.",
            &[("", self.in_flight.load(Ordering::Relaxed) as f64)],
        );
        let env = state.environment_config();
        gauge(
            &mut out,
            "rustapex_build_info",
            "Version and environment of this server (always 1).",
            &[(
                &format!(
                    "version=\"{}\",environment=\"{}\"",
                    escape(rustapex_core::VERSION),
                    escape(&env.name)
                ),
                1.0,
            )],
        );
        let started = self
            .started
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs_f64())
            .unwrap_or_default();
        gauge(
            &mut out,
            "process_start_time_seconds",
            "Start time of the process since the Unix epoch.",
            &[("", started)],
        );
        let pool = state.pool();
        let size = f64::from(pool.size());
        let idle = pool.num_idle() as f64;
        gauge(
            &mut out,
            "rustapex_db_pool_connections",
            "Connections of the platform database pool.",
            &[
                ("state=\"idle\"", idle),
                ("state=\"used\"", (size - idle).max(0.0)),
            ],
        );
        gauge(
            &mut out,
            "rustapex_db_pool_max_connections",
            "Most connections the platform database pool opens.",
            &[("", f64::from(pool.options().get_max_connections()))],
        );
        let cache = state.metadata_cache().stats();
        counter(
            &mut out,
            "rustapex_metadata_cache_events_total",
            "Runtime metadata cache: hits, loads from the database, revalidations, invalidations.",
            &[
                ("event=\"hit\"", cache.hits),
                ("event=\"load\"", cache.loads),
                ("event=\"revalidation\"", cache.revalidations),
                ("event=\"invalidation\"", cache.invalidations),
            ],
        );
        out
    }
}

fn gauge(out: &mut String, name: &str, help: &str, samples: &[(&str, f64)]) {
    let _ = writeln!(out, "# HELP {name} {help}\n# TYPE {name} gauge");
    for (labels, value) in samples {
        if labels.is_empty() {
            let _ = writeln!(out, "{name} {value}");
        } else {
            let _ = writeln!(out, "{name}{{{labels}}} {value}");
        }
    }
}

fn counter(out: &mut String, name: &str, help: &str, samples: &[(&str, u64)]) {
    let _ = writeln!(out, "# HELP {name} {help}\n# TYPE {name} counter");
    for (labels, value) in samples {
        let _ = writeln!(out, "{name}{{{labels}}} {value}");
    }
}

/// Label values: backslash, double quote and line feed escaped.
fn escape(value: &str) -> String {
    value
        .replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('\n', "\\n")
}

/// Middleware on every route (and the fallback): times the request and records it under its
/// route template. Also names the request span after the route (`GET /api/v1/…/{slug}`).
pub async fn track(State(state): State<AppState>, request: Request, next: Next) -> Response {
    let route = request
        .extensions()
        .get::<MatchedPath>()
        .map_or_else(|| UNMATCHED.to_owned(), |p| p.as_str().to_owned());
    let method = request.method().as_str().to_owned();
    let span = ::tracing::Span::current();
    span.record("http.route", route.as_str());
    {
        use opentelemetry::trace::TraceContextExt as _;
        use tracing_opentelemetry::OpenTelemetrySpanExt as _;
        // The exported span already exists by now: rename it directly (no-op without export).
        span.context()
            .span()
            .update_name(format!("{method} {route}"));
    }
    let metrics = state.metrics();
    metrics.in_flight.fetch_add(1, Ordering::Relaxed);
    let start = Instant::now();
    let response = next.run(request).await;
    metrics.in_flight.fetch_sub(1, Ordering::Relaxed);
    let status = response.status().as_u16();
    span.record("http.response.status_code", status);
    metrics.observe(&method, &route, status, start.elapsed().as_secs_f64());
    response
}

/// `GET /metrics`, for the internal metrics address only.
pub fn router(state: AppState) -> Router {
    Router::new()
        .route("/metrics", get(scrape))
        .with_state(state)
}

async fn scrape(State(state): State<AppState>) -> Response {
    let body = state.metrics().render(&state);
    (
        [(
            header::CONTENT_TYPE,
            "text/plain; version=0.0.4; charset=utf-8",
        )],
        body,
    )
        .into_response()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn buckets_are_cumulative_and_ordered() {
        let mut h = Histogram::default();
        for s in [0.001, 0.2, 0.2, 0.31, 20.0] {
            h.observe(s);
        }
        assert_eq!(h.count, 5);
        assert_eq!(h.buckets[0], 1); // ≤ 5 ms
        assert_eq!(h.buckets[5], 2); // ≤ 250 ms
        assert_eq!(h.buckets[7], 1); // ≤ 500 ms (above 300 ms)
        assert_eq!(h.buckets[BUCKETS.len()], 1); // +Inf
        assert!(BUCKETS.windows(2).all(|w| w[0] < w[1]));
    }

    #[test]
    fn label_values_are_escaped() {
        assert_eq!(escape("a\"b\\c\nd"), "a\\\"b\\\\c\\nd");
    }
}
