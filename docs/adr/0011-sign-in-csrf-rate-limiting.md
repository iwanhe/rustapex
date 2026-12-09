# ADR-0011: Sign-in through the web app, derived CSRF tokens, per-instance rate limits

- Status: Accepted
- Date: 2026-12-09

## Context

E07-003/007/008 add sign-in, CSRF protection and brute-force protection on top of the server-side
sessions of E07-004. Three questions had to be settled:

1. Browsers talk to the Next.js app, not to the Rust server. Whose origin holds the cookie?
2. CSRF tokens can be stored per session or derived. Which?
3. Throttling state can live in memory or in a shared store. Which, for Phase 1?

## Decision

1. **The cookie lives on the web app's origin.** The `/login` Server Action calls
   `POST /api/v1/auth/login` server-to-server, takes the token from `Set-Cookie` and sets the same
   `__Host-rustapex_session` cookie (Secure, HttpOnly, SameSite=Lax) on its own response. Server
   Components forward only that cookie, `X-Forwarded-For` and `User-Agent` to the Rust server.
   The Rust server believes `X-Forwarded-For` only from `RUSTAPEX_TRUSTED_PROXIES`. Direct API
   clients can use the same endpoint and cookie.
2. **CSRF token = SHA-256("rustapex-csrf-v1\0" ‖ session token).** No storage, rotates with the
   session, reveals nothing about the session token, constant-time comparison. It is required on
   POST/PUT/PATCH/DELETE carrying the session cookie; an Origin / `Sec-Fetch-Site` check applies to
   every state-changing request (this also blocks login CSRF). Web forms rely on Next.js Server
   Actions, which reject requests whose Origin does not match Host.
3. **Throttling is in memory, per instance**, documented in SECURITY.md. Per-username and per-IP
   counters are checked before any password hashing; unknown usernames count like real ones so
   throttling does not reveal accounts. A global per-IP token bucket bounds request floods.

## Consequences

- No new tables, no Redis; one replica (Phase 1 target) gets the full protection.
- With *n* replicas an attacker gets up to *n ×* the attempt budget. Moving the counters to
  PostgreSQL or Redis is the upgrade path, behind the same `LoginThrottle` interface.
- A deployment without `RUSTAPEX_TRUSTED_PROXIES` behind a proxy sees one client address for all
  users: limits are shared and the audit shows the proxy. Compose configures it.
- The CSRF derivation is a contract between server and clients only through the API response
  (`csrf_token`); clients never compute it.
