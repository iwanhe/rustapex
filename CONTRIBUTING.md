# Contributing to RustAPEX

Thank you for helping build RustAPEX. This guide covers how work flows from idea to `main`.

## Ground rules

- **Metadata is the product.** Any new capability starts as a change to the metadata schema
  (`schema/metadata/v1`), its Rust model and its validation — then runtime and UI follow.
- **Security is not a feature.** Read [`docs/SECURITY.md`](docs/SECURITY.md). No SQL string
  concatenation with user or metadata values, no raw HTML from metadata, authorization always
  server-side.
- **Small, reviewed pull requests.** One concern per PR. Every PR needs a review and green CI.
- **Decisions are written down.** Architecture-level choices get an ADR in [`docs/adr`](docs/adr).

## Workflow

1. Open or pick an issue. For larger changes, discuss the approach in the issue first.
2. Branch from `main`: `feat/<short-name>`, `fix/<short-name>`, `docs/<short-name>`, `chore/<short-name>`.
3. Commit using [Conventional Commits](https://www.conventionalcommits.org/):
   `feat(metadata): add tabs region`, `fix(server): reject empty slug`.
4. Run the checks below locally, then open a pull request using the template.
5. Squash-merge once approved and CI is green.

## Local checks (same as CI)

```bash
# Rust — needs a PostgreSQL reachable through DATABASE_URL for integration tests
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --all-features -- -D warnings
DATABASE_URL=postgres://postgres:postgres@localhost:5432/postgres cargo test --workspace
cargo run -q -p rustapex-cli -- app validate examples/*/app.yaml

# Web
npm ci
npm run gen:types && git diff --exit-code apps/web/src/lib/metadata.generated.ts
npm run lint && npm run typecheck && npm run test && npm run build
```

## Changing the metadata schema

1. Edit `schema/metadata/v1/application.schema.json`.
2. Mirror the change in `crates/rustapex-metadata/src/model.rs` and add semantic checks in
   `semantic.rs` when the rule spans objects.
3. Add positive and negative tests in `crates/rustapex-metadata/src/tests.rs`.
4. Run `npm run gen:types` and commit the regenerated TypeScript types.
5. Update [`docs/METADATA-SCHEMA.md`](docs/METADATA-SCHEMA.md) and the examples if useful.
6. Breaking changes need a new `schema_version` and a migration (see the schema-versioning section
   of the metadata docs).

## Adding a component type

A component is only real when all of these exist: schema enum value + properties, Rust model,
validation rules, a renderer in `apps/web/src/components/renderer` registered in
`componentRegistry`, and tests on both sides.

## Code style

- Rust: `rustfmt` defaults (see `rustfmt.toml`), Clippy clean with `-D warnings`, no `unwrap()` in
  non-test code, errors via `thiserror`/`anyhow`.
- SQL migrations: lowercase keywords, 3-space indentation, explicit constraint names.
- TypeScript: strict mode, ESLint clean, server-only modules import `server-only`.
- Text visible to users stays plain text; never `dangerouslySetInnerHTML`.

## Licensing

By contributing you agree that your contributions are licensed under the
[Apache License 2.0](LICENSE).
