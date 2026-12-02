# RustAPEX — notes for AI coding agents

Metadata-driven enterprise application platform: Rust server (Axum/Tokio/SQLx) + Next.js web app +
PostgreSQL. Read `docs/ARCHITECTURE.md` and `docs/adr/` before structural changes.

## Commands

```bash
cargo fmt --all && cargo clippy --workspace --all-targets --all-features -- -D warnings
DATABASE_URL=postgres://postgres:postgres@localhost:5432/postgres cargo test --workspace
cargo run -q -p rustapex-cli -- app validate examples/*/app.yaml
npm run gen:types && npm run lint && npm run typecheck && npm run test && npm run build
```

## Rules

- Metadata contract = `schema/metadata/v1/application.schema.json`. Any schema change also updates
  `crates/rustapex-metadata/src/model.rs` (+ `semantic.rs`, tests), regenerates
  `apps/web/src/lib/metadata.generated.ts` (`npm run gen:types`) and `docs/METADATA-SCHEMA.md`.
- SQL: static text + `$n` binds only (ADR-0008). Migrations are append-only, lowercase, 3-space indent.
- Never render metadata as HTML; register components in `componentRegistry` (ADR-0005).
- Authorization is enforced server-side; the admin token never reaches the browser (`server-only`).
- No `unwrap()` outside tests. Keep CI green; add negative tests for every security-relevant rule.
- Technical docs and code are in English; Conventional Commits.
