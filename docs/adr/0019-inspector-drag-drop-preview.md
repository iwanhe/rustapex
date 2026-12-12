# ADR-0019: Schema-driven inspector, constrained drag and drop, draft preview

- Status: Accepted
- Date: 2026-12-12

## Context

Session 12 completes the Page Designer's editing loop (E08-007 inspector, E08-008 drag and drop,
E08-009 preview; #35, #36, #37). Each of the three could break a rule earlier ADRs set:

- an inspector with hand-written forms would drift from `application.schema.json` and could save
  metadata the schema refuses ("Inspector cannot produce schema-invalid metadata");
- drag and drop is a pointer-only gesture, and a drop anywhere could put a component where the
  semantic rules forbid it;
- a preview of the draft is unpublished metadata, which runtime users must never see
  ("Preview never exposes drafts to runtime users").

ADR-0017 makes every Builder edit a pure function over the whole definition, saved with
`If-Match`; ADR-0018 makes the canvas the runtime renderer with selection in `?sel=`.

## Decision

1. **The inspector is generated from the schema.** `npm run gen:types` also writes
   `apps/web/src/lib/schema-properties.generated.ts`: the property shapes (type, enum, pattern,
   length and number bounds, required, `if`/`then` rules) of every component definition. CI fails
   when it is stale. The inspector maps each property to one of the tabs General, Appearance,
   Source, Behavior, Security and Advanced and picks its editor from the shape: enums become
   selects, booleans checkboxes, integers and numbers number fields, arrays of strings lists.
   Identity fields (region id and type, item and button name, validation and action id) are
   read only, because renaming them would break references.
2. **Two layers of validation, one rule set.** In the browser the fields carry `required`,
   `maxLength`, `min`/`max` and `pattern` (only when the schema pattern compiles with the `v`
   flag). On save, `setProperties` parses each value against its shape, adds the cross-field
   rules the schema cannot express (a row link label needs a page; a unary condition operator
   takes no value; a table LOV needs a datasource that exists; min ≤ max; a regex validation must
   compile; a target page only on navigate buttons) and refuses the whole tab with per-field
   messages if any fails. The server then validates the saved draft as in ADR-0017. A fuzz test
   feeds hostile values to every field of every component and checks that each save is either
   refused or conforms to the generated shapes.
3. **Pickers come from schema discovery.** Datasource, table and column fields are selects fed by
   the discovery API (E05-005); when discovery fails (no datasource connection, no permission)
   the fields fall back to text with a note, and publish still checks the names.
4. **Drag and drop is a layer over the existing operations.** Palette rows and canvas frames are
   draggable; each frame carries the component kinds it accepts (`data-drop-accepts`), computed
   from the same placement rules as the palette buttons, so items drop only into form regions and
   regions only on the page or into container regions. A drop submits the same Server Action as
   the palette buttons (`add_component`) or a new `move_component_to` (reorder among siblings of
   the same kind). The palette buttons and the tree's move up/down remain the keyboard and no-JS
   alternative; nothing is reachable only by dragging.
5. **The preview renders the draft behind the Builder's permission.** `/preview/{slug}/{pageId}`
   renders the editable revision with the runtime `PageRenderer` and no data, behind the same
   session gate as `/builder`. The draft is read with the user's own session, so the server
   decides: only platform roles with `apps:read` (ADMIN, DEVELOPER, AUDITOR) get it; a runtime
   user gets `403` and an error panel, never the draft. The Designer frames the preview in an
   iframe at desktop (1280 px), tablet (768 px) and mobile (375 px) width. `/preview/*` alone may
   be framed by the same origin (`X-Frame-Options: SAMEORIGIN`, `frame-ancestors 'self'`); it is
   `no-store` and `noindex`. Links inside the preview stay inside the preview.

## Consequences

- No breaking change: no API, schema or runtime behaviour changes. `RenderContext` gains an
  optional `href` mapper; without it links are unchanged.
- A property added to the schema fails a unit test until it is given a tab, so the inspector cannot
  silently miss it; its editor then follows from the regenerated shape.
- Not yet covered: query sources, dynamic action steps and report `order_by` are shown read only;
  drag and drop moves only within one list (not between regions); identity fields cannot be
  renamed; the preview shows no data; undo/redo is #40.
