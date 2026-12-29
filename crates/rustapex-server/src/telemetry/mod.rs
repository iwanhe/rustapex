//! Operational visibility (E02-007, NFR-010, ADR-0036): Prometheus metrics on an internal
//! port and OpenTelemetry trace export.
//!
//! - [`metrics`]: request latency histograms per route template, in-flight requests, the
//!   database pool and the metadata cache, rendered in the Prometheus text format by a router
//!   that is served on its own address (`RUSTAPEX_METRICS_BIND`), never on the public one.
//! - [`tracing`]: the log subscriber, plus an OTLP/HTTP span exporter when
//!   `OTEL_EXPORTER_OTLP_ENDPOINT` (or `OTEL_EXPORTER_OTLP_TRACES_ENDPOINT`) is set. Incoming
//!   W3C `traceparent` headers continue the caller's trace.

pub mod metrics;
pub mod tracing;
