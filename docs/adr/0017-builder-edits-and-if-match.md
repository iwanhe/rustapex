# ADR-0017: Builder edits as whole-document drafts, guarded by `If-Match`

- Status: Accepted
- Date: 2026-12-11

## Context

Phase 2 starts the visual Builder (E08-002, E08-003, E08-010): creating an application, managing
pages and the menu, publishing and rolling back from the browser. The platform API already
stores an application as one versioned document (ADR-0004): `POST /applications` creates draft
r1, `PUT /{slug}/draft` replaces the open draft or opens a new revision from the live version,
and publish verifies the draft against the catalogue. There is no API for partial edits.

Two people (or two browser tabs, or the Builder and the CLI) can edit the same application. With
whole-document saves, the last save wins silently: a Builder user who opened the page list an
hour ago and adds a page would overwrite every change made since. Publishing has the same
problem one step later: a user confirms "publish r3" after reviewing it, but someone saved r3
again in between, so a draft nobody reviewed goes live.

## Decision

1. **The Builder edits the whole document.** Each Builder action (add, edit, duplicate or delete
   a page; set the home page; add, edit, move or remove a menu entry; change the menu type) is a
   pure function from definition to definition in `apps/web/src/lib/builder/definition.ts`. A
   Server Action loads the editable version (the open draft, else the live version), applies the
   edit and saves the result with `PUT /{slug}/draft`. The server validates every save exactly as
   it validates a CLI import; the Builder's own checks only explain likely refusals in Builder
   terms. No partial-edit API is added.
2. **Optimistic concurrency with `If-Match`.** `PUT /{slug}/draft` and `POST /{slug}/publish`
   accept an optional `If-Match` header carrying the metadata checksum (64 hex digits, optionally
   quoted; `*` means "any"). For a save, it is compared with the version the save starts from
   (the draft, else the live version) under the application lock; for a publish, with the draft.
   A mismatch returns `412 precondition_failed` and changes nothing: no new revision, no audit
   entry. Weak tags, lists and malformed values are `400`. The checksum is the one already
   returned as `x-rustapex-checksum` by export and listed per version, so no new identifier is
   introduced.
3. **The Builder always sends it.** Every edit carries the checksum of the version the user was
   looking at (`base`); the publish confirmation carries the checksum of the draft shown. A 412
   tells the user to reload and apply the change again. Clients that send no `If-Match` (the CLI,
   existing scripts) keep today's last-writer-wins behaviour.
4. **Every change is saved at once.** There is no client-side unsaved state in this phase: each
   action is one save and one draft revision update, so a reload always shows what is stored.
   Undo/redo (P1) and the canvas will build on draft history instead.

## Consequences

- No breaking change: `If-Match` is optional and existing clients are unaffected.
- Lost updates between Builder users are detected instead of silent; a reviewed draft is the
  draft that goes live.
- Saving the whole document per click is simple and keeps one validation path, but sends the
  whole document each time. That is fine for the document sizes of Phase 2; if it becomes a
  problem, a patch format can be added behind the same `If-Match` contract.
- Optimistic locking of application **data** on page submit is a separate concern (#121).
