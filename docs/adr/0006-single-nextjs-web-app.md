# ADR-0006: One Next.js app for Builder, Runtime UI and Admin

- Status: Accepted
- Date: 2026-12-02

## Context

The blueprint lists `apps/builder`, `apps/runtime-ui` and `apps/admin-ui`. They share the metadata
types, the renderer (the designer canvas must render exactly what the runtime renders) and the API
client.

## Decision

Build one Next.js app, `apps/web`, with route areas `/builder`, `/apps/{slug}` (runtime) and later
`/admin`. Keep the boundaries as folders; split into separate apps only when deployment needs
diverge (e.g. runtime on the edge, builder internal).

## Consequences

- One build, one image, shared renderer and generated types with no package plumbing.
- Route-level protection is needed per area (Basic auth on `/builder` today, sessions/RBAC in E07).
