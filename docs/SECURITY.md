# Security Architecture

Security is not an add-on. A metadata-driven runtime is high-risk if queries, authorization,
component definitions and dynamic execution are not designed safely. To report a vulnerability see
[`/SECURITY.md`](../SECURITY.md).

## Threat model

| Threat | Mitigation | WP-00 |
|---|---|---|
| SQL injection | Typed parameter binding only; identifiers restricted by schema, verified against the datasource catalogue at publish, and emitted only through `Dialect::quote_ident` | ✅ adapter + publish verification; CRUD generators in E05-006 |
| Unauthorized access | RBAC + page/component authorization, server-side | ✅ tested: platform roles on the platform API, application roles on pages/regions/items/buttons (E07-005/006) |
| Unauthorized approval | Workflow tasks are decided only by their assignee (role, named user or the record's assignee column), checked by the engine inside the locked transaction; only the initiator cancels; start roles; the inbox lists only the viewer's tasks; tasks of other applications are not found; every transition in the append-only `workflow_events` trail and an `audit_logs` entry with actor, comment, IP and request ID written in the same transaction (replays and refused actions write none); the form page panel and the approval history region take the record key from server-side page state, so a viewer acts on and reads only the record the page opened (history also checks the region's own authorization); a delegate decides only the tasks of a user who delegated to them in an active window (delegator's roles read fresh, disabled delegators lend nothing, never transitive, never their own request), only the delegator revokes, and delegations, decisions on behalf and escalations are audited | ✅ tested (E09-002/003/004/007/009) |
| Email header injection, data leakage or credential exposure | Notifications are plain text from a code template, never HTML from metadata; single-line values (subject, names, keys) lose control characters so they cannot add headers or lines; a message carries no record data beyond its key; recipients are only users who may decide the task (and their delegates), each recorded in `notification_deliveries`; SMTP credentials are refused over an unencrypted connection or inside the URL and never logged | ✅ tested (E11-005) |
| Background job abuse or double execution | Jobs are claimed with `for update skip locked` under a lease and completed only by the claim holding the attempt (fenced), so replicas never run a job side by side and a stale worker cannot record a result; job kinds are code (no metadata or user input chooses what runs); payloads are capped at 64 KiB and hold references, never credentials; failures stop at `max_attempts` and dead jobs are audited; the job API is read-only behind platform authentication (`apps:read`), and the `job_events` trail cannot be updated | ✅ tested (E11-004) |
| Privilege escalation | Server-side permission validation on every request | ✅ grants, token state and user status read on every request; token = scopes ∩ roles; tokens cannot mint tokens; last ADMIN protected |
| Credential sharing | Personal, scoped, expiring, revocable API tokens (`rpx_…`, SHA-256 at rest) instead of a shared admin secret | ✅ tested (E07-010) |
| CSRF | Session-bound token (`X-CSRF-Token`, derived one-way from the session token, rotates with it) on every state-changing request that carries the session cookie; Origin / `Sec-Fetch-Site` check on all state-changing requests (login CSRF); web forms use Server Actions (Next.js Origin = Host check) | ✅ tested (E07-007) |
| XSS | Output encoding; metadata is plain text; no `dangerouslySetInnerHTML` (lint-enforced) | ✅ tested |
| Session theft | `__Host-` cookie (Secure, HttpOnly, SameSite=Lax, Path=/); only SHA-256 of the 256-bit token stored; idle + absolute expiry; rotation; revocation on logout, password reset, disable | ✅ E07-003/004: sign-in replaces any existing session (fixation) |
| Password compromise | Argon2id (OWASP m=19 MiB, t=2, p=1), PHC strings, upgrade on login, policy, passwords only via stdin/secrets and redacted in `Debug` | ✅ (E07-002) |
| Account enumeration | Unknown users cost the same hashing work as wrong passwords; unknown, disabled and wrong-password sign-ins return the identical `401 invalid_credentials` body; throttling treats unknown usernames like real ones | ✅ tested |
| Brute force / credential stuffing | Per-username (5 failures) and per-IP (20 failures) throttling with exponential back-off (30 s … 15 min), checked before any hashing; global per-IP token bucket (50 req/s, burst 100); `429` + `Retry-After`. State is **per server instance** (see below) | ✅ tested (E07-008) |
| Client IP spoofing | `X-Forwarded-For` honoured only from `RUSTAPEX_TRUSTED_PROXIES`, right-most untrusted hop used | ✅ tested |
| Arbitrary code execution | No scripts/HTML in metadata (schema `additionalProperties: false`, allowlists); no `eval` (lint-enforced) | ✅ tested |
| Metadata tampering | Schema validation, canonical SHA-256 per version, DB-enforced immutability after publish | ✅ |
| Unreviewed production change | With `RUSTAPEX_DEPLOY_APPROVAL=required`, deployments and rollbacks wait as `pending` until another user with `deployments:approve` approves them (same user refused, by id, even ADMIN); direct metadata changes are refused (409); stored packages are verified again before they run; every request and decision is audited ([ADR-0034](adr/0034-environments-and-approved-deployments.md)) | ✅ tested (E10-007) |
| Information exposure through operations endpoints | Metrics only on the separate `RUSTAPEX_METRICS_BIND` address, never the public router (tested); labels are route templates, never paths, keys or search text; request logs and spans record the path without the query string; the public OpenAPI document describes the API only, holds no data or secrets ([ADR-0036](adr/0036-observability-benchmark-and-platform-openapi.md)) | ✅ tested (E02-007, E11-006) |
| Tampered release artifact or image (supply chain) | Releases only from a maintainer's tag; images and `SHA256SUMS` signed keylessly with cosign (Sigstore, identity of this repository's release workflow), GitHub build provenance attestations, CycloneDX SBOMs for Rust and npm dependencies on every release; dry run on pull requests without credentials ([ADR-0035](adr/0035-release-pipeline-and-helm-chart.md)) | ✅ dry run in CI (E01-007/008); verification commands in RELEASING.md |
| Tampered or rogue deployment | Deploying needs `apps:deploy` (ADMIN only, separate token scope); packages carry a SHA-256 per file and a digest over all of them, checked before anything runs; an applied script whose checksum changed stops the deployment; every deployment, failed ones too, is recorded and audited (`deploy`, `deploy_failed`) ([ADR-0033](adr/0033-deployment-packages.md)). Scripts run with the datasource user's rights: give that user only the application's schema | ✅ tested (E10-006); signing packages is still open (release artifacts are signed, E01-008) |
| Secrets leakage | Datasources reference secret names only; tokens redacted in logs/`Debug`; `.env` never committed (CI check) | ✅ |
| Data leakage | Object authorization, and row policies on every path to the data: reports, forms, lists, SQL sources (rewritten), workflow actions; closed by default; read and write policies apart, a refused write is audited ([ADR-0029](adr/0029-row-policies.md), [ADR-0047](adr/0047-read-and-write-row-policies.md)) | ✅ tested (E07-006, E07-012, E07-015); views and functions over a protected table need their own policy |
| File upload attack | The type is read from the content, never the name or the browser's claim; programs (PE, ELF, Mach-O, Java, `#!` scripts, WebAssembly), HTML, SVG, XML and text with markup are refused whatever the metadata accepts, and the metadata cannot accept them; size limited on the server (`RUSTAPEX_UPLOAD_MAX_BYTES`, the item's `max_size_mb`); optional ClamAV scan that refuses uploads when the scanner is unreachable; files stored under random ids (no name reaches a path or object key) in a private directory or bucket; a page submit attaches only the user's own upload for that item; downloads only with an HMAC-signed link that expires, always `attachment`, `nosniff` and `sandbox` CSP ([ADR-0037](adr/0037-editable-grids-and-file-storage.md)) | ✅ tested (E06-015) |
| Grid batch tampering | Grid rows are scoped to the master record of the session's page state and to the viewer's row policies; the parent column, the key and protected columns cannot be written; changes the grid does not allow, unknown columns and oversized batches are refused before anything is read; every row is locked and version-checked, and the batch is all or nothing, audited per row ([ADR-0037](adr/0037-editable-grids-and-file-storage.md)) | ✅ tested (E06-010) |
| SSRF | One guarded client for outbound requests: https only, optional host allowlist, non-public addresses refused as literals and after DNS (cloud metadata included), connection pinned to the checked address, no redirects, no proxies, timeouts ([ADR-0028](adr/0028-webhooks-and-outbound-http.md)) | ✅ tested (E11-003) |
| Plugin overreach or data exfiltration | A plugin receives only what an administrator granted from what its manifest declares (`outbound_http`, `item_values`, `user_identity`); `plugins:manage` is ADMIN only; the endpoint must be on a host the manifest declares and pass the outbound policy; publish refuses plugin steps whose bound inputs need an ungranted permission, and the grant is read again before every request, so a revoked permission stops queued calls; requests are signed with a per-plugin secret; the plugin's answer changes no data ([ADR-0039](adr/0039-action-plugins-over-http.md)) | ✅ tested (E12-001) |
| AI drafts: data exposure, prompt injection, overreach | Off unless the operator sets a provider; asking needs `ai:generate` and `apps:write`; the provider gets the JSON Schema, the metadata and the structure of the tables named, never rows (tested with a planted row value); every reply passes schema, semantic and catalogue validation, and guards refuse any change to datasources, the application's id and slug, sign-in, row policies, the REST API or plugin steps, so a prompt or text planted in metadata cannot widen access; results are proposals, saved only as drafts on request, never published; the Builder saves only the proposal the user reviewed, through the ordinary validated draft save, and a page-scoped request (Page Designer) may change nothing outside its page; every request audited (`ai_draft`) with the prompt, provider, model and tokens; four at once per replica ([ADR-0042](adr/0042-ai-drafts.md)) | ✅ tested (E13-001) |
| APEX exports: untrusted files, code in them | `rustapex apex analyze` reads the export and runs nothing in it; only literal arguments are evaluated, nesting and size are bounded, symbolic links in a split export are not followed; the report holds no SQL text and Markdown output keeps names in code spans; substitution strings, dynamic SQL, unescaped output, public pages and every authorization and authentication scheme are reported for security review ([ADR-0044](adr/0044-apex-export-analyzer.md)); the importer never carries PL/SQL, JavaScript or plug-ins into a draft, turns substitution strings in SQL into bind parameters, leaves out SQL it cannot rewrite, and the draft passes the same validation as any other before it can be created or published ([ADR-0045](adr/0045-apex-importer.md)); `rustapex apex check` reads a report as data only and validates it against an embedded schema, so a reader can refuse a malformed or tampered report ([ADR-0046](adr/0046-migration-report-contract.md)) | ✅ tested (E13-002, E13-003, E13-004) |
| Draft data seen or written through the preview | The Builder's preview reads draft data only through `/api/v1/applications/{slug}/preview/*`, behind `apps:read` (runtime users get 403, audited); it reads with the caller's own application roles, row policies and user name, so it shows no row the runtime would hide from them; it keeps no page state, and its submit always answers `403 preview_read_only` and is audited as `access_denied`; the runtime still serves published versions only ([ADR-0040](adr/0040-preview-data-shared-undo-master-detail.md)) | ✅ tested (#132) |
| Webhook forgery or leakage | Standard Webhooks HMAC-SHA256 signatures with a per-webhook secret shown once; payloads hold workflow facts only, never record data; registration needs `webhooks:manage` (ADMIN) and is audited without the secret | ✅ tested (E11-003) |
| Flooding a webhook receiver | Each webhook receives at most its rate limit per minute (GCRA, default 60); a burst waits for its slots instead of failing; old finished deliveries are deleted after the retention period ([ADR-0050](adr/0050-webhook-retention-and-rate-limits.md)) | ✅ tested (E11-008) |
| Audit manipulation | Append-only audit table (update/delete/truncate blocked by trigger) | ✅ tested |
| Audit trail disclosure or CSV injection | Reading needs `audit:read` (ADMIN, AUDITOR), checked on the server; values are rendered as text; CSV cells starting with `=`, `+`, `-`, `@`, tab or CR get a `'` prefix; exports are capped at 10,000 rows and audited (`audit_exported`) | ✅ tested (E07-013) |
| Unnoticed attacks | Security events audited with IP, user agent and correlation id: `login`, `login_failed` (reason), `logout`, `access_denied` (every 401/403 under `/api/`, with the user), `session_revoked`; role and token changes; never passwords, tokens or CSRF values | ✅ tested (E07-011) |
| Unaudited data change | Application data changes audited before commit; audit failure rolls the change back (ADR-0010) | ✅ tested |
| Dependency vulnerabilities | cargo-deny (advisories, licenses, sources), npm audit, Dependabot | ✅ CI |

## Authorization model

See [ADR-0012](adr/0012-rbac-and-personal-api-tokens.md).

Hierarchical: Workspace → Application → Page → Region → Component → Action.

**Authorization is always checked on the server. Hiding something in the UI is not security.**

### Platform roles (platform API and Builder, E07-005)

| Permission | Allows | ADMIN | DEVELOPER | AUDITOR |
|---|---|---|---|---|
| `apps:read` | list, view, export applications; list application roles | ✓ | ✓ | ✓ |
| `apps:write` | create, save draft, publish, roll back, archive, validate; schema discovery; generate pages from a table | ✓ | ✓ | |
| `roles:manage` | assign and remove application roles; set user attributes (row policies) | ✓ | | |
| `webhooks:manage` | register, change, test and delete outgoing webhooks; read their deliveries | ✓ | | |
| `audit:read` | browse and export the audit trail (Builder *Audit trail*, `GET /api/v1/audit[/export]`) | ✓ | | ✓ |
| `apps:deploy` | deploy application packages: run their migrations and seed scripts against the application's datasources, then import and publish (`POST /api/v1/deployments`, `rustapex app deploy`) | ✓ | | |
| `deployments:approve` | approve or reject a pending deployment or rollback another user requested, where the server requires approval (`rustapex app approve`); never one's own | ✓ | | |
| `plugins:manage` | install, change, enable, disable and remove plugins, grant their permissions, rotate their signing secrets, read their invocations (`/api/v1/plugins`, `rustapex plugin`) | ✓ | | |
| `ai:generate` | ask the configured AI provider for draft metadata (`/api/v1/ai/applications`, `/api/v1/applications/{slug}/ai`, `rustapex app ai`, the Builder's "Generate with AI"); with `apps:write`; never publishes | ✓ | ✓ | |
| `jobs:manage` | queue a dead background job again (`POST /api/v1/jobs/{id}/requeue`, `rustapex jobs requeue`, the Builder's *Jobs* screen), with `apps:write`, audited `job_requeued`; reading jobs needs only `apps:read` | ✓ | | |
| `data:api` | call application REST APIs (`/api/v1/rest`), within the application's roles and row policies | every user, with or without a platform role | | |

Platform roles are granted with `rustapex user grant <user> <ROLE>` (and removed with `revoke`);
the last active ADMIN cannot lose the role. On start, the bootstrap user becomes ADMIN when no
active administrator exists. A signed-in user without a platform role gets `403` from the platform
API and the Builder.

### Application roles (runtime, E07-005/006)

- Roles are what the published version declares in `security.roles`; they are synchronised on
  publish and rollback (undeclared roles are retired, not deleted). Assign them with
  `PUT /api/v1/applications/{slug}/roles/{role}/users/{username}` or `rustapex app assign`.
- One function decides every object: no `authorization` block → allowed, otherwise the viewer
  needs **any one** of the listed roles (no hierarchy; platform roles do not count).
- The runtime removes forbidden pages (and their navigation entries), regions (with everything
  inside), items and buttons before the response is built.
- Status codes: forbidden page or region endpoint → `401 authentication_required` (anonymous) or
  `403 forbidden` (signed in); missing object → `404`. Every denial is audited as
  `access_denied` with the user.
- Assignments and removals apply on the viewer's next request (nothing is cached).

### Personal API tokens (CLI and CI, E07-010)

- `Authorization: Bearer rpx_…` (64 hex characters after the prefix, 256 bits). Only SHA-256 is
  stored; the value is shown once. Scopes `apps:read`, `apps:write`, `apps:deploy`, `deployments:approve`, `roles:manage`,
  `webhooks:manage`, `plugins:manage`, `ai:generate`, `jobs:manage`, `audit:read`, `data:api` (every user may hold it; application users get only this one); default
  expiry 90 days, maximum 365; revocable; `last_used_at` recorded.
- Effective permissions = token scopes ∩ the owner's current platform-role permissions. Disabled
  owners, revoked and expired tokens → `401`. A bad bearer token never falls back to the cookie.
- Created from a signed-in session (`POST /api/v1/auth/tokens` with CSRF) or by an operator
  (`rustapex token create`); a token cannot create tokens. `RUSTAPEX_BOOTSTRAP_API_TOKEN` registers
  one token for the bootstrap user (apps:read, apps:write) for automation.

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

## Deployment notes

- The web app holds no credential: Builder and runtime calls carry the browser's session cookie.
  The Builder sends visitors without a session to `/login`.
- Applications with `security.authentication: false` are public; all others need a session.
- Compose binds every port to `127.0.0.1`; put a TLS-terminating proxy in front for remote access.
- `RUSTAPEX_ADMIN_TOKEN` and `RUSTAPEX_BUILDER_PASSWORD` (ADR-0009) no longer exist; the server
  warns if the former is still set.

## Controls checklist

| Control | Status |
|---|---|
| HTTPS in production | Reverse proxy (documented) |
| Security headers | ✅ server: CSP `default-src 'none'`, nosniff, frame deny, no-referrer, no-store; web: nosniff, frame deny, referrer and permissions policy |
| Request IDs / correlation | ✅ `x-request-id` generated, propagated, stored in audit |
| Request size limits | ✅ 2 MiB |
| Password hashing, sessions, rotation | ✅ E07-002, E07-004 |
| Brute-force protection, rate limiting, CSRF, sign-in | ✅ E07-003, E07-007, E07-008 (per-instance limits) |
| SQL bind variables | ✅ (all platform SQL is static text with `$n` binds; query builder aggregates come from a closed list with quoted identifiers, ADR-0038) |
| Metadata never becomes markup or CSS | ✅ components from an allowlist, text as text nodes (ADR-0005); charts are SVG from numbers; themes are `#rrggbb`, font and radius tokens, written only as known custom properties (ADR-0038) |
| Authorization tests | ✅ role × object matrix, platform permission matrix, token scopes/expiry/revocation, next-request revocation |
| Audit events | ✅ metadata create/update/publish/rollback/archive; security events (E07-011); role and token changes with `actor_id` |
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
