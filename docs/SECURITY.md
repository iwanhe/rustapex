# Security Architecture

Security is not an add-on. A metadata-driven runtime is high-risk if queries, authorization,
component definitions and dynamic execution are not designed safely. To report a vulnerability see
[`/SECURITY.md`](../SECURITY.md).

## Threat model

| Threat | Mitigation | WP-00 |
|---|---|---|
| SQL injection | Typed parameter binding only; identifiers restricted by schema, verified against the datasource catalogue at publish, and emitted only through `Dialect::quote_ident` | ✅ adapter + publish verification; CRUD generators in E05-006 |
| Unauthorized access | RBAC + page/component authorization, server-side | ◐ admin token; anonymous runtime filtering |
| Privilege escalation | Server-side permission validation on every request | ◐ |
| CSRF | Token validation for cookie sessions | ☐ E07 (bearer/basic auth are not CSRF-prone) |
| XSS | Output encoding; metadata is plain text; no `dangerouslySetInnerHTML` (lint-enforced) | ✅ tested |
| Session theft | `__Host-` cookie (Secure, HttpOnly, SameSite=Lax, Path=/); only SHA-256 of the 256-bit token stored; idle + absolute expiry; rotation; revocation on logout, password reset, disable | ✅ store + `/api/v1/auth/session`, `/logout` (E07-004); sign-in in E07-003 |
| Password compromise | Argon2id (OWASP m=19 MiB, t=2, p=1), PHC strings, upgrade on login, policy, passwords only via stdin/secrets and redacted in `Debug` | ✅ (E07-002) |
| Account enumeration | Unknown users cost the same hashing work as wrong passwords; disabled = same generic error | ✅ tested |
| Arbitrary code execution | No scripts/HTML in metadata (schema `additionalProperties: false`, allowlists); no `eval` (lint-enforced) | ✅ tested |
| Metadata tampering | Schema validation, canonical SHA-256 per version, DB-enforced immutability after publish | ✅ |
| Secrets leakage | Datasources reference secret names only; tokens redacted in logs/`Debug`; `.env` never committed (CI check) | ✅ |
| Data leakage | Datasource permissions + row access | ◐ role-guarded objects never sent to anonymous clients |
| File upload attack | MIME/content validation, size limits | ☐ (request body limited to 2 MiB) |
| SSRF | URL allowlisting, network restrictions | ☐ with REST adapters |
| Audit manipulation | Append-only audit table (update/delete/truncate blocked by trigger) | ✅ tested |
| Unaudited data change | Application data changes audited before commit; audit failure rolls the change back (ADR-0010) | ✅ tested |
| Dependency vulnerabilities | cargo-deny (advisories, licenses, sources), npm audit, Dependabot | ✅ CI |

## Authorization model

Hierarchical: Workspace → Application → Page → Region → Component → Action.

**Authorization is always checked on the server. Hiding something in the UI is not security.**
The runtime API already applies this: for an anonymous request, pages with `authorization` return
401 and regions, items and buttons with `authorization` are removed before the response is built.

## Interim authentication (until E07)

See [ADR-0009](adr/0009-interim-admin-authentication.md).

- **Platform API** (`/api/v1/applications`, `/api/v1/metadata`): `Authorization: Bearer
  $RUSTAPEX_ADMIN_TOKEN`, minimum 32 characters, constant-time comparison. Without a configured
  token the API is disabled (503).
- **Builder** (`/builder`): HTTP Basic auth, user `admin`, password `RUSTAPEX_BUILDER_PASSWORD`;
  disabled when unset. The admin token is only used server-side by the web app.
- **Runtime**: only applications declaring `security.authentication: false` are served; all others
  return 401 until sign-in exists.
- Compose binds every port to `127.0.0.1`; put a TLS-terminating proxy in front for remote access.

## Controls checklist

| Control | Status |
|---|---|
| HTTPS in production | Reverse proxy (documented) |
| Security headers | ✅ server: CSP `default-src 'none'`, nosniff, frame deny, no-referrer, no-store; web: nosniff, frame deny, referrer and permissions policy |
| Request IDs / correlation | ✅ `x-request-id` generated, propagated, stored in audit |
| Request size limits | ✅ 2 MiB |
| Password hashing, sessions, rotation | ✅ E07-002, E07-004 |
| Brute-force protection, rate limiting, CSRF, sign-in | ☐ E07-003, E07-007, E07-008 |
| SQL bind variables | ✅ (all platform SQL is static text with `$n` binds) |
| Authorization tests | ✅ API token, runtime filtering; RBAC tests with E07 |
| Audit events | ✅ metadata create/update/publish/rollback/archive |
| Secrets management | ✅ env/secret references; ☐ encrypted secret store |
| Dependency scanning | ✅ cargo-deny, npm audit, Dependabot |
| SBOM | ☐ release pipeline (P1) |
| Containers | ✅ distroless non-root server image, non-root web image |

## Release security gate

An MVP release is **blocked** if any of these is true:

- unauthorized CRUD access is possible;
- SQL injection is found;
- a session can be used after logout;
- a password is stored in plaintext;
- a secret is present in source code;
- a public API bypasses authorization.
