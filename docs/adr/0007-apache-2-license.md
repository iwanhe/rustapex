# ADR-0007: Apache License 2.0

- Status: Accepted
- Date: 2026-12-02

## Context

RustAPEX targets enterprise adoption and community contribution.

## Decision

License the core under Apache-2.0: permissive, allows commercial use, modification and
distribution, includes an explicit patent grant, and does not require users to publish the source of
applications they build. MIT was considered; Apache-2.0 is preferred for the patent grant.
Dependencies are restricted to compatible permissive licenses (enforced by cargo-deny).

## Consequences

- Low adoption friction for enterprises.
- Contributors license their contributions under Apache-2.0 (CONTRIBUTING.md).
