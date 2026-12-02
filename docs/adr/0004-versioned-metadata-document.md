# ADR-0004: Application metadata as one versioned JSONB document

- Status: Accepted
- Date: 2026-12-02

## Context

Metadata must be versioned, exportable, diffable in Git, quick to load and safe to roll back.

## Decision

Store each application revision as a single canonical JSON document
(`application_versions.definition`, JSONB) with its SHA-256 checksum. Lifecycle: one open `draft`,
one `published`, older versions `superseded`. Published and superseded rows are immutable (database
trigger). Saving an identical document is a no-op.

## Consequences

- Atomic versioning, trivial import/export, O(1) rollback (pointer switch), Git-friendly YAML.
- Cross-application queries over objects (e.g. "all pages using table X") need JSONB queries or a
  derived index table later.
- Large applications produce larger rows; acceptable for the MVP and cacheable by checksum.
