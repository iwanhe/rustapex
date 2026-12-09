# Security Architecture

Security is not an add-on. A metadata-driven runtime is high-risk if queries, authorization,
component definitions and dynamic execution are not designed safely. To report a vulnerability see
[`/SECURITY.md`](../SECURITY.md).

## Threat model

| Threat | Mitigation | WP-00 |
|---|---|---|
| SQL injection | Typed parameter binding only; identifiers restricted by schema, verified against the datasource catalogue at publish, and emitted only through `Dialect::quote_ident` | ✅ adapter + publish verification; CRUD generators in E05-006 |
| Unauthorized access | RBAC + page/component authorization, server-side | ◐ admin token; sign-in required for `authentication: true` apps; role-guarded objects never served (RBAC in E07-005) |
| Privilege escalation | Server-side permission validation on every request | ◐ |
| CSRF | Session-bound token (`X-CSRF-Token`, derived one-way from the session token, rotates with it) on every state-changing request that carries the session cookie; Origin / `Sec-Fetch-Site` check on all state-changing requests (login CSRF); web forms use Server Actions (Next.js Origin = Host check) | ✅ tested (E07-007) |
| XSS | Output encoding; metadata is plain text; no `dangerouslySetInnerHTML` (lint-enforced) | ✅ tested |
| Session theft | `__Host-` cookie (Secure, HttpOnly, SameSite=Lax, Path=/); only SHA-256 of the 256-bit token stored; idle + absolute expiry; rotation; revocation on logout, password reset, disable | ✅ E07-003/004: sign-in replaces any existing session (fixation) |
| Password compromise | Argon2id (OWASP m=19 MiB, t=2, p=1), PHC strings, upgrade on login, policy, passwords only via stdin/secrets and redacted in `Debug` | ✅ (E07-002) |
| Account enumeration | Unknown users cost the same hashing work as wrong passwords; unknown, disabled and wrong-password sign-ins return the identical `401 invalid_credentials` body; throttling treats unknown usernames like real ones | ✅ tested |
| Brute force / credential stuffing | Per-username (5 failures) and per-IP (20 failures) throttling with exponential back-off (30 s … 15 min), checked before any hashing; global per-IP token bucket (50 req/s, burst 100); `429` + `Retry-After`. State is **per server instance** (see below) | ✅ tested (E07-008) |
| Client IP spoofing | `X-Forwarded-For` honoured only from `RUSTAPEX_TRUSTED_PROXIES`, right-most untrusted hop used | ✅ tested |
| Arbitrary code execution | No scripts/HTML in metadata (schema `additionalProperties: false`, allowlists); no `eval` (lint-enforced) | ✅ tested |
| Metadata tampering | Schema validation, canonical SHA-256 per version, DB-enforced immutability after publish | ✅ |
| Secrets leakage | Datasources reference secret names only; tokens redacted in logs/`Debug`; `.env` never committed (CI check) | ✅ |
| Data leakage | Datasource permissions + row access | ◐ role-guarded objects never sent to anonymous clients |
| File upload attack | MIME/content validation, size limits | ☐ (request body limited to 2 MiB) |
| SSRF | URL allowlisting, network restrictions | ☐ with REST adapters |
| Audit manipulation | Append-only audit table (update/delete/truncate blocked by trigger) | ✅ tested |
| Unnoticed attacks | Security events audited with IP, user agent and correlation id: `login`, `login_failed` (reason), `logout`, `access_denied` (every 401/403 under `/api/`), `session_revoked`; never passwords, tokens or CSRF values | ✅ tested (E07-011) |
| Unaudited data change | Application data changes audited before commit; audit failure rolls the change back (ADR-0010) | ✅ tested |
| Dependency vulnerabilities | cargo-deny (advisories, licenses, sources), npm audit, Dependabot | ✅ CI |

## Authorization model

Hierarchical: Workspace → Application → Page → Region → Component → Action.

**Authorization is always checked on the server. Hiding something in the UI is not security.**
The runtime API already applies this: applications with `security.authentication: true` (the
default) need a valid session (401 otherwise); pages with `authorization` return 401 to anonymous
and 403 to signed-in users until roles exist (E07-005); regions, items and buttons with
`authorization` are removed before the response is built.

## Sign-in, CSRF and rate limiting (E07-003, -007, -008)

See [ADR-0011](adr/0011-sign-in-csrf-rate-limiting.md).

- **Sign-in**: `POST /api/v1/auth/login` `{"username","password"}` sets the session cookie and
  returns the user and the CSRF token. The web app's `/login` page calls it from a Server Action
  and re-sets the cookie on its own origin; protected runtime pages redirect there and back
  (only same-site `next` paths are accepted).
- **CSRF**: clients send the token from the login or `GET /api/v1/auth/session` response in
  `X-CSRF-Token` with every POST/PUT/PATCH/DELETE that carries the session cookie. Missing or
  wrong → `403 csrf_failed`. Cross-origin state-changing requests are refused unless the origin
  is listed in `RUSTAPEX_ALLOWED_ORIGINS`.
- **Throttling is per instance.** Each replica keeps its own counters, so with *n* replicas an
  attacker gets at most *n ×* the budget; the per-account limit still stops online guessing at a
  low rate. A shared store (PostgreSQL or Redis) is the upgrade path if that is not enough.
- **Behind a proxy** (the web app, a load balancer), set `RUSTAPEX_TRUSTED_PROXIES` so limits and
  audit see real client addresses; otherwise every user shares the proxy's address and limits.

## Interim authentication (until E07)

See [ADR-0009](adr/0009-interim-admin-authentication.md).

- **Platform API** (`/api/v1/applications`, `/api/v1/metadata`): `Authorization: Bearer
  $RUSTAPEX_ADMIN_TOKEN`, minimum 32 characters, constant-time comparison. Without a configured
  token the API is disabled (503).
- **Builder** (`/builder`): HTTP Basic auth, user `admin`, password `RUSTAPEX_BUILDER_PASSWORD`;
  disabled when unset. The admin token is only used server-side by the web app.
- **Runtime**: applications with `security.authentication: false` are public; all others need a
  signed-in session (E07-003).
- Compose binds every port to `127.0.0.1`; put a TLS-terminating proxy in front for remote access.

## Controls checklist

| Control | Status |
|---|---|
| HTTPS in production | Reverse proxy (documented) |
| Security headers | ✅ server: CSP `default-src 'none'`, nosniff, frame deny, no-referrer, no-store; web: nosniff, frame deny, referrer and permissions policy |
| Request IDs / correlation | ✅ `x-request-id` generated, propagated, stored in audit |
| Request size limits | ✅ 2 MiB |
| Password hashing, sessions, rotation | ✅ E07-002, E07-004 |
| Brute-force protection, rate limiting, CSRF, sign-in | ✅ E07-003, E07-007, E07-008 (per-instance limits) |
| SQL bind variables | ✅ (all platform SQL is static text with `$n` binds) |
| Authorization tests | ✅ API token, runtime filtering; RBAC tests with E07 |
| Audit events | ✅ metadata create/update/publish/rollback/archive; security events (E07-011) |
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
