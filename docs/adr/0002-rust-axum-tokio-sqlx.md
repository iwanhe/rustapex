# ADR-0002: Rust backend on Axum, Tokio and SQLx

- Status: Accepted
- Date: 2026-12-02

## Context

The runtime serves many applications from metadata and must be fast, memory-safe and portable.

## Decision

Rust (edition 2024, toolchain pinned in `rust-toolchain.toml`) with Axum (HTTP), Tokio (async),
SQLx (PostgreSQL, migrations, `#[sqlx::test]`), Serde, `jsonschema`, `tracing`, `thiserror`/`anyhow`,
`clap`, rustls for all TLS. `unsafe_code` is forbidden workspace-wide.

## Consequences

- One static-ish binary on a distroless image; low memory footprint.
- SQLx compile-time query macros are not used for dynamic metadata queries (see ADR-0008); platform
  queries use runtime-checked static SQL covered by integration tests against real PostgreSQL.
