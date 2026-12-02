# ADR-0001: Modular monolith for the MVP

- Status: Accepted
- Date: 2026-12-02

## Context

RustAPEX has many capabilities (metadata, runtime, security, workflow, integration, jobs). Splitting
them into services early multiplies deployment, testing and operational cost before the boundaries
are proven.

## Decision

Ship one Rust process. Enforce module boundaries with Cargo crates (`rustapex-*`) and explicit
public APIs between them. The binary `rustapex` contains the server and the CLI.

## Consequences

- Faster development, single deployable, no Kubernetes requirement, simple integration tests.
- Crate boundaries keep a later split possible (e.g. workflow workers, job runners).
- Discipline needed: crates must not reach into each other's internals.
