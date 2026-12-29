# ADR-0033: Deployment packages with forward-only data-model migrations

- Status: Accepted
- Date: 2026-12-29

## Context

Phase 4 (0.5.0) must deploy an application from Git to QA and production and roll it back
(ROADMAP). Until now an environment received metadata only (`rustapex app import --publish`); the
tables behind it were created by hand or by a script outside RustAPEX (`examples/purchase-request/
setup.sh`). E10-006 (#66) asks for a package that bundles metadata, data-model migrations and seed
data, with a manifest and checksum, deployable to an empty environment. E03-010 (#65) asks for a
migration chain for the metadata schema itself, so an older document can be brought to the latest
version. ADR-0008 allows only static SQL with bind parameters in platform code; migrations are SQL
written by the application's authors.

## Decision

1. **Metadata migrations are a chain of steps on the raw document** (`rustapex_metadata::migrate`).
   One step per schema version; the document must be valid in its own version first and in the
   latest version last; a chain that changes any `id` is refused; each step declares its breaking
   changes for the report. 1.0 → 1.4 are additive, so their steps only change `schema_version`.
   Golden tests cover a document of every older version. `rustapex app migrate` prints, rewrites
   (`--write`) or checks (`--check`, exit 1 for CI) files.
2. **A package is one JSON document** (`<slug>-<version>.rpx.json`, format `rustapex-package/1`):
   the metadata file, `migrations` and `seed` scripts (each with its datasource, name and SHA-256)
   and a digest over the application identity and every file hash. JSON keeps it readable,
   diffable, easy to attach to a release, and sendable as one request body; no archive format or
   extra dependency is needed. The digest proves integrity; authenticity (signing) is E01-008.
3. **Scripts are plain SQL, numbered, forward-only.** `<number>_<words>.sql`, run once each in the
   order of their number, migrations before seed scripts, per datasource. There are no down
   migrations: rolling an application back restores its **metadata only**. Scripts are written
   expand/contract so the previous version keeps working on the newer data model. Down scripts
   are rarely safe on production data and would make a rollback depend on them.
4. **What ran is recorded in the application datasource** (`rustapex_schema_history`), in the
   same transaction as the scripts, so a script and its record commit together. An applied
   script whose checksum changed, or a new script numbered below an applied one, stops the
   deployment before any script of that datasource runs. A failing script rolls its datasource
   back. Several datasources cannot change atomically together; each has its own transaction.
5. **The server deploys** (`POST /api/v1/deployments`), because only the server resolves
   datasource secrets. It takes a per-application advisory lock (409 when another deployment
   runs), runs the scripts, creates the application or saves the document as its draft (replacing
   an open draft), verifies the catalogue and publishes; a document already live is not published
   again, so deploying the same package twice is a no-op. Every deployment, failed ones too, is
   stored in `application_deployments` and audited (`deploy`, `deploy_failed`).
6. **New permission `apps:deploy` (ADMIN).** Deploying runs authored SQL against application
   databases, which is more than `apps:write` (DEVELOPER) allows. It is a separate token scope,
   so a CI token can deploy without other administration rights. Scripts run verbatim over the
   simple query protocol (`DatabaseTransaction::run_script`); platform code never builds the text,
   so ADR-0008 still holds for everything the platform writes.

## Consequences

- An environment is reproducible from Git: a new environment receives the same packages in order.
- Environment promotion with a production approval gate (E10-007) and the Git workflow template
  (E10-009) build on `application_deployments` in Session 22.
- A failure after the scripts (for example a catalogue mismatch) leaves the data model migrated and
  the metadata unpublished; the next deployment continues from there.
- Packages are limited by the request body limit (2 MiB). Large data loads stay outside packages.
- The datasource user needs the rights the scripts use (DDL on the application's schema); it
  should not have more.
