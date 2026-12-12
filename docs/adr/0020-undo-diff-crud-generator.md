# ADR-0020: Undo and redo from draft snapshots, structural diff, server-side CRUD generator

- Status: Accepted
- Date: 2026-12-12

## Context

Session 13 closes Phase 2 (milestone 0.3.0) with three Builder features: undo/redo and keyboard
shortcuts in the Page Designer (E08-011, #40), a diff between two revisions (E08-013, #41,
FR-APP-004), and a generator that builds a CRUD application from a table (E08-012, #39).

Earlier decisions constrain all three. Every Builder edit is a pure function over the whole
definition, saved as the draft with `If-Match` (ADR-0017); the server validates every save; the
canvas is the runtime renderer and the Builder's state lives on the server, not in the browser
(ADR-0018, ADR-0019). Several people can edit one draft. Metadata is never executed (ADR-0005)
and SQL stays static text with binds (ADR-0008). `docs/PAGE-DESIGNER.md` and issue #40 sketched
undo as a Zustand store of designer state.

## Decision

1. **Undo and redo replay whole-draft snapshots, saved like any edit.** The Page Designer keeps,
   per application and per browser tab (`sessionStorage`, key `rustapex.undo.<slug>`), an undo
   and a redo stack of `{checksum, definition}` snapshots, at most 50 each; a full storage quota
   halves the stacks. Each Designer form marks its submit as an edit, an undo or a redo; when
   the page comes back with a new checksum, the mark decides the move (an edit pushes the
   previous snapshot and clears redo; undo and redo move one snapshot between the stacks).
   Undo sends the snapshot through the ordinary `editDraftAction` (`restore_definition`), so it
   is saved with `If-Match` on the current checksum and validated by the server like any other
   edit. "Undo restores the exact previous metadata" holds because the snapshot is the previous
   document itself, not an inverse operation.
2. **A change the tab did not make clears the history.** When the draft's checksum changes
   without a mark from this tab (another tab, another person, the generator, a publish), both
   stacks are emptied: undoing past someone else's edit would silently overwrite it. A stale
   undo is refused by `If-Match` (412) and also clears the stacks.
3. **Not Zustand.** The Designer has no client-side component state to hold: selection is in the
   URL and every edit is a server round trip. A store would duplicate the server's draft; the
   snapshot stacks are read through `useSyncExternalStore` over `sessionStorage` instead. This
   deviates from the wording of #40 and `PAGE-DESIGNER.md`, which is updated.
4. **Shortcuts are thin.** Ctrl/⌘+Z undo, Ctrl/⌘+Shift+Z or Ctrl+Y redo, Ctrl/⌘+D duplicate the
   selected component, Delete/Backspace remove it, Ctrl/⌘+S save the focused inspector tab. They
   submit the same forms as the buttons (which stay the accessible path and carry
   `aria-keyshortcuts`), are ignored while an action is pending and, except Ctrl/⌘+S, while focus
   is in a text field. Duplicate gives the copy fresh names (item and button names unique per page,
   region ids unique in the application, validation and action ids) so the copy is valid.
5. **The diff compares definitions, in the browser.** Two revisions are fetched with the user's
   own session (`apps:read`) and compared object by object, keyed by id: the application, menu,
   datasources by name, pages, regions (nested), items and buttons by name per page, validations
   and dynamic actions. Each object is compared without its children, so a changed item does not
   also mark its region as changed; the changed properties are listed. Under the list, a line
   diff (Myers' algorithm) of the two YAML exports shows the text, in hunks with context. No server endpoint
   is added: both documents are already readable through the API.
6. **The CRUD generator runs on the server.** `POST /api/v1/applications/{slug}/generate`
   (`apps:write`, CSRF, optional `If-Match`) reads the table through schema discovery, builds a
   report page and a form page with `rustapex_metadata::generate::crud_pages`, validates the
   result and saves it as the draft (201 when this opened a draft, else 200). The Builder wizard
   (`/builder/apps/{slug}/generate`) and `rustapex app generate` call the same endpoint. The
   generator only writes metadata:
   - the table needs a single-column primary key; the key is the record identity, not an item;
   - items are picked from the column type; generated columns and timestamps with a default are
     read-only display items; columns no item type fits are skipped and reported;
   - a single-column foreign key to a table becomes a table LOV, labelled by the first of
     `name`, `title`, `label`, `description`, `code` the target has;
   - an item is required when its column is `not null` without a default; empty optional items
     are left out of an insert, so the database fills its defaults;
   - the report shows up to eight columns, newest first by the first timestamp (else date)
     column it shows; the runtime sorts only by shown columns, and the key breaks ties;
   - ids, paths and page numbers never collide with existing ones (`_2` / `-2` suffixes, the
     next free block of ten), and a menu entry is added.
   Schema discovery now also reports `has_default`, `generated` and `references` per column
   (additive fields).
7. **A new datasource only through a `RUSTAPEX_DB_*` secret.** An application without the named
   datasource can declare it in the same request (`connection_secret`); the server refuses any
   secret outside the `RUSTAPEX_DB_` prefix (so `DATABASE_URL` or the bootstrap token can never
   become an application datasource) and a secret that differs from an existing datasource of
   that name.

## Consequences

- Undo survives a reload in the same tab but not a new tab, and it only covers Page Designer
  edits; edits on the application page (pages, menu) are not undoable yet.
- A large draft can exceed what one undo form may carry; such an undo is refused with a message
  (`MAX_SNAPSHOT`, 900 000 characters) rather than truncated.
- The diff costs nothing on the server, but compares only revisions of one application.
- The generator gives a working starting point in seconds (Playwright `08-generator-undo-diff`
  creates a record through generated pages); everything it writes is ordinary metadata that the
  Page Designer edits afterwards. Composite keys, multi-column foreign keys and master-detail
  pages are out of scope.
