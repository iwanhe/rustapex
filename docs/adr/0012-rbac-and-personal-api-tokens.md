# ADR-0012: Roles, object authorization and personal API tokens

- Status: Accepted
- Date: 2026-12-11
- Supersedes: [ADR-0009](0009-interim-admin-authentication.md)

## Context

ADR-0009 protected the platform API with one shared bearer token (`RUSTAPEX_ADMIN_TOKEN`) and the
Builder with HTTP Basic auth, and withheld every object carrying an `authorization` block from
everyone. With sign-in and server-side sessions in place (E07-003/004, ADR-0011), E07-005, E07-006
and E07-010 need:

1. who may build applications and who may hand out access (no shared secret, per-person audit);
2. which application pages, regions, items and buttons a signed-in user may use;
3. a credential for the CLI and CI that is not a browser session.

## Decision

1. **Two kinds of role.**
   - *Platform roles* (stored in `platform_user_roles`) govern the platform API and the Builder:

     | Role | `apps:read` | `apps:write` | `roles:manage` |
     |---|---|---|---|
     | `ADMIN` | ✓ | ✓ | ✓ |
     | `DEVELOPER` | ✓ | ✓ | |
     | `AUDITOR` | ✓ | | |

     `GET`/`HEAD` need `apps:read`, every other method `apps:write`; schema discovery (it reads
     application databases) needs `apps:write`; assigning application roles needs `roles:manage`.
     Platform roles are granted with `rustapex user grant|revoke` (direct database access). The
     last active `ADMIN` cannot lose the role. At every start the bootstrap user
     (`RUSTAPEX_BOOTSTRAP_ADMIN_USERNAME`) is made `ADMIN` if no active administrator exists — this
     upgrades installations from before RBAC and recovers a lost administrator without SQL.
   - *Application roles* are the names an application declares in `security.roles`. They are
     synchronised into `application_roles` in the same transaction as publish and rollback; a
     role the live version no longer declares is *retired*, not deleted, so rolling back restores
     it together with its assignments. Only active roles count and only they can be assigned
     (`PUT|DELETE /api/v1/applications/{slug}/roles/{role}/users/{username}`, `rustapex app
     assign|unassign`). Platform roles do not imply application roles, not even `ADMIN`.
2. **One authorization function.** `authz::allows(roles, authorization)` decides every page,
   region, item and button: no `authorization` block → allowed; otherwise the viewer needs any one
   of the listed roles. Roles are not hierarchical. The runtime removes what is not allowed
   *before* the response is built (including everything nested in a removed region and navigation
   entries to forbidden pages). A forbidden page or region endpoint answers `401
   authentication_required` to anonymous viewers and `403 forbidden` to signed-in ones; unknown
   objects answer 404. Role names are not secret, so 403 is not disguised as 404. Every denial is
   audited as `access_denied` with the user.
3. **No caching of grants.** Platform roles, application roles, token state and user status are
   read from PostgreSQL on every request, so a removal applies to the next request. The extra
   indexed lookups per request are acceptable for Phase 1 and avoid invalidation bugs.
4. **Personal API tokens instead of the shared admin token.** A token is `rpx_` + 64 hex
   characters (256 bits); only its SHA-256 is stored. It belongs to one user, has scopes
   (`apps:read`, `apps:write`, `roles:manage`), an expiry (default 90 days, at most 365) and can be
   revoked. What a token may do is *scopes ∩ the owner's current platform-role permissions*; a
   disabled owner invalidates all tokens. Tokens are created from a signed-in session
   (`POST /api/v1/auth/tokens`, with CSRF; a token cannot mint tokens) or by an operator with
   `rustapex token create`. The secret is shown once. A presented but unusable bearer token is
   rejected with 401 and never falls back to the session cookie. The CLI reads `RUSTAPEX_TOKEN`.
5. **Bootstrap token for automation.** `RUSTAPEX_BOOTSTRAP_API_TOKEN` (optional) is registered at
   start for the bootstrap user with scopes `apps:read apps:write` and no expiry. Registration is
   keyed by the hash, so a revoked bootstrap token stays revoked. Docker Compose uses it for the
   sample seed.
6. **Builder = sign-in.** The Next.js proxy sends requests without a session cookie to
   `/login?next=…`; Builder pages call the platform API with the browser's session cookie. The web
   app holds no credential of its own. `RUSTAPEX_ADMIN_TOKEN` and `RUSTAPEX_BUILDER_PASSWORD` are
   removed (the server logs a warning if `RUSTAPEX_ADMIN_TOKEN` is still set).
7. **Accountability.** Audit entries carry the acting user's name in `actor` and their id in the
   new `audit_logs.actor_id`. New events: `platform_role_grant|revoke`, `role_assign|unassign`,
   `roles_sync`, `api_token_create|revoke`.

## Consequences

- Every change on the platform is attributable to a person; there is no shared secret to rotate.
- Upgrades need one step: set `RUSTAPEX_BOOTSTRAP_ADMIN_USERNAME` to an existing user (made ADMIN
  on start), or run `rustapex user grant <user> ADMIN`. Scripts move from `RUSTAPEX_ADMIN_TOKEN`
  to `RUSTAPEX_TOKEN` with a personal token.
- Runtime data endpoints are protected at region level today; buttons are only hidden. The
  submit/process endpoint (E04-011) must call the same `allows` for the pressed button.
- Platform roles have no HTTP API yet (CLI only); a user-administration UI can add one later.
- Per-request lookups add a few indexed queries; revisit with a short-lived cache only if
  profiling shows a need, and keep "effective on the next request" as the contract.
