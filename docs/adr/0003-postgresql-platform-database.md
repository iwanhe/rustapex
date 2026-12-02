# ADR-0003: PostgreSQL as platform database; other databases as adapters

- Status: Accepted
- Date: 2026-12-02

## Context

The platform needs a reliable store for metadata, versions, users, workflow and audit. Many target
customers run Oracle (including EBS) for business data.

## Decision

PostgreSQL is the platform database and the default application database in the MVP. Oracle,
MySQL, REST and others are **datasource adapters** behind the `DatabaseAdapter` trait
(`rustapex-db`), each in its own crate so driver dependencies stay optional. Oracle is never the
platform database in the MVP.

## Consequences

- One well-supported database to operate and test against.
- Oracle support needs a driver POC (licensing, native client, CI) before it becomes a dependency.
- SQL dialects are not auto-translated: raw SQL declares its dialect; portable queries use the
  query builder.
