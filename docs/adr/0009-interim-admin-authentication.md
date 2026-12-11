# ADR-0009: Interim admin authentication until E07

- Status: Superseded by [ADR-0012](0012-rbac-and-personal-api-tokens.md) (2026-12-11)
- Date: 2026-12-02

## Context

WP-00 exposes a platform API that creates and publishes applications, and a Builder dashboard.
Users, sessions and RBAC (E07) do not exist yet, but the API must not be open.

## Decision

- Platform API: `Authorization: Bearer <RUSTAPEX_ADMIN_TOKEN>`, ≥ 32 characters, constant-time
  comparison, redacted in logs. No token configured → platform API disabled (503).
- Builder: HTTP Basic auth (`admin` / `RUSTAPEX_BUILDER_PASSWORD`) in the Next.js proxy; no password
  configured → Builder disabled. The admin token stays on the web server.
- Runtime: serves only published applications with `security.authentication: false`; everything
  carrying an `authorization` block is withheld from anonymous requests.
- Audit actor is recorded as `platform-admin`.

## Consequences

- Safe defaults now, with no throw-away user model.
- No per-user accountability until E07; deployments must keep the platform API internal.
- E07 replaces token/Basic auth with sessions and RBAC; this ADR is then marked superseded.
