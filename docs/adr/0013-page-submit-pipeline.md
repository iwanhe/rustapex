# ADR-0013: Server-side page state, validation and the page submit pipeline

- Status: Accepted
- Date: 2026-12-11

## Context

Phase 1 pages could show forms but not change data. E04-007 (item binding), E04-011 (submit
pipeline) and E04-012 (validation) need a way for a user to open a record in a form, change it
and save it, with:

1. values the browser cannot forge for items it may not change (hidden, read-only, display-only
   or not authorized), and no way to point a form at another record than the one it opened;
2. validations that the server enforces, the browser can repeat for instant feedback, and that
   cannot be turned into a denial of service (patterns run on user input);
3. button authorization on the server (ADR-0012 left buttons only hidden);
4. format masks (`FM999G999D00`) that display and accept numbers in the application's locale.

## Decision

1. **Page state lives on the server.** `GET /api/v1/runtime/apps/{slug}/page/state?path=…[&key=…]`
   binds a page to a record (`key`) or to a new record and answers the visible item values,
   formatted with their masks, and the page's client rules. For a signed-in viewer the record key
   and the canonical values are stored in `page_session_state`, keyed by (session, application,
   page) and deleted with the session. The browser never sends the record key back: submit acts
   on the record the session bound. A page state written for an older application revision is
   refused with 409 (reload the page).
2. **One submit endpoint, one pipeline.** `POST /api/v1/runtime/apps/{slug}/page/submit` with
   `{path, button, items}` (unknown fields are refused) runs, in order:
   1. sign-in required (401); CSRF checked by middleware for every POST (403, ADR-0011);
   2. page, button and every enclosing region authorized with `authz::allows` (403, audited as
      `access_denied`); an unknown button is 404; a `navigate` button does not submit (400);
   3. item binding: an unknown item is 400; a value for an item the viewer may not change is
      tampering and refused as a whole with 403 (audited) — such items keep their server value;
   4. masks are parsed strictly, then every validation runs on the merged values; any failure
      answers `422 validation_failed` with one error per item (`{item, validation, message}`,
      the first failing rule, `required` first) and writes nothing;
   5. `save`/`submit` insert (no bound record yet; null values are left to column defaults) or
      update only the writable columns whose value changed; `delete` deletes the bound record
      (400 without one); `cancel` forgets the page state. Every data change is audited before
      commit with the acting user (ADR-0010); a database constraint violation is 409.
   The response names the operation, the record key, the new item values and, for buttons with
   `target_page`, the page to go to.
3. **Writable items** are items with a `source` that are visible to the viewer, not `hidden`, not
   `type: hidden`, not `read_only` and not `display_only`. The web form sends only those.
4. **Validation semantics** (shared by server and browser): empty means null, missing or blank
   text (`false` is empty only for `required`); only `required` fires on empty values; lengths
   count Unicode characters; `greater_than`/`less_than` are strict, `range` is inclusive, numbers
   compare as exact decimals and dates as dates; `pattern` must match the whole value and is
   compiled with Rust's linear-time `regex` crate (no backreferences or look-around, at most 500
   characters, size limits) so a pattern cannot cause catastrophic backtracking; `email` is a
   pragmatic `local@domain.tld` check. Messages are the validation's `message` or a default in
   the application locale (`settings.locale`; English and Indonesian today).
5. **The server is authoritative.** The browser runs the same rules from `validation_rules` for
   instant feedback; JavaScript regular expressions are compiled with the `u` flag and anchored,
   and a rule the browser cannot evaluate is left to the server.
6. **Format masks** support numbers (`9`, `0`, `G`, `D`, literal `,`/`.`, `FM`) and dates (`YYYY`,
   `MM`, `MON`, `DD`, `HH24`, `MI`, `SS` with `-`, `/`, `.`, `:`, `,` or space). Parsing is strict. `G`/`D` take the separators of the application locale.
   Values are stored canonically; masks apply only at the edge (display and parsing of input).
7. **Publish rejects what the runtime could not run:** invalid validation parameters (bad
   numbers or dates, `min > max`, patterns that do not compile), masks that do not fit the item
   type, duplicate button names on a page and more than one form region with a source per page.

## Consequences

- A form cannot be pointed at another record, and hidden values cannot be changed from the
  browser; there is no hidden-item checksum to manage because the server never takes a value for
  such an item back (authorized hidden items are still sent for display logic).
- Every submit costs one read and one upsert of `page_session_state`; rows go away with their
  session.
- **Breaking:** application definitions that publish today may be refused if they contain the
  problems listed in decision 7.
- Not yet: optimistic locking against concurrent edits by other users (the last save wins),
  dynamic actions (a dynamic action that sets a hidden item will need server-side evaluation),
  table-based LOVs, and different behaviour for `save` and `submit` (workflow, Phase 3). Only
  buttons of the form region with the source act on the record.
