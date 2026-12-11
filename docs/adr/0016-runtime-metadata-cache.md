# ADR-0016: Runtime metadata cache with notifications and a TTL bound

- Status: Accepted
- Date: 2026-12-11

## Context

Every runtime request (shell, page, page state, report rows, LOV search, submit) needs the
published definition of one application. Before E04-010 (#14) each request read it from
PostgreSQL: the default workspace, then the published version with its JSONB document, and for a
signed-in viewer also the application id, before the session and role reads that must stay fresh.
A page that renders a form and a report makes four or five such requests, so the same immutable
document was fetched and parsed many times per page view (NFR-002).

Published versions are immutable (ADR-0004, AC-07), so a version never goes stale; what changes
is **which** version is published, through publish, rollback and archive. The server runs as
several stateless replicas (NFR-006), so a cache must notice changes made through another
replica, and must never keep serving a definition for long when that signal is lost.

## Decision

1. **One in-process cache per server**, `MetadataCache`, keyed by `(workspace, slug)`. An entry
   holds the parsed definition with its application id, workspace id, revision and checksum
   (`PublishedApp`), shared as `Arc` with the handlers. The default workspace id is cached for
   the life of the process. Only published versions are cached; drafts never reach the runtime.
2. **Change signal: `pg_notify`.** Publish, rollback and archive call
   `pg_notify('rustapex_metadata_changed', '<workspace>:<slug>')` inside their transaction, so
   the notification is delivered only if the change commits. Each replica runs one `PgListener`
   task that drops the named entry; when the listener reconnects (`Ok(None)`), notifications may
   have been missed, so it clears the whole cache. The replica that made the change also drops
   the entry directly, so its own next request never waits for the notification.
3. **Bound: TTL with revalidation.** An entry is trusted for `RUSTAPEX_METADATA_CACHE_TTL_MS`
   (default 5000 ms). After that the next request reads only the head of the published version
   (id, revision, checksum); if the checksum is unchanged the entry is renewed without reading
   or parsing the document, otherwise it is reloaded. So even with no notification at all a
   replica serves a replaced definition for at most one TTL. `0` turns the definition cache off.
4. **No stale writes from racing loads.** A generation counter is bumped by every invalidation;
   a load that started before an invalidation is returned to its caller but not stored.
5. **Authorization is never cached.** Sessions, application roles and the viewer's view of the
   page are computed per request as before (ADR-0012); only the immutable definition is shared.

## Consequences

- Benchmark (`crates/rustapex-server/tests/metadata_cache.rs`, 50 public page requests against
  PostgreSQL 16 in the test process): without the cache 51 statements, about 1–1.7 ms per
  request; with the cache 2 statements in total, about 0.17 ms per request. The test asserts the
  statement counts, not the times, so it cannot flake on a slow CI runner.
- Tests prove that a publish, rollback and archive are visible at once on the replica that made
  them, at once on a listening replica, and within the TTL on a replica that never hears the
  notification.
- Memory grows with the number of published applications served by a replica; there is no
  eviction besides invalidation. Fine for the expected number of applications per instance; an
  LRU limit can be added without changing the contract.
- Each replica holds one extra database connection for `LISTEN`.
- Anything that changes the published version outside the platform API (manual SQL) is only
  noticed through the TTL. Do not do that, or send the notification by hand.
