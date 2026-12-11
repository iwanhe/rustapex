# ADR-0018: Page Designer canvas on the runtime renderer, palette from the schema

- Status: Accepted
- Date: 2026-12-11

## Context

The Page Designer (E08-004 palette, E08-005 canvas, E08-006 component tree; #32, #33, #34) needs
three things that could drift from the runtime if built separately:

- a **canvas** that shows a page the way the runtime shows it, with selection on top;
- a **palette** that offers exactly the component types the metadata schema allows;
- a **selection** shared by the canvas and the tree that survives a save and a reload.

ADR-0005 forbids rendering metadata as HTML or code, and ADR-0017 already makes every Builder
edit a pure function from definition to definition, saved to the draft with `If-Match`.

## Decision

1. **The canvas is the runtime `PageRenderer` with an optional designer hook.** The render
   context gains `designer?: DesignerHooks`, whose `frame(ref, label, node)` wraps each region,
   item and button. Without the hook the renderer's output is unchanged. The Builder passes a
   hook that adds an outline and a "Select …" link over each component. A snapshot test removes
   those frames and checks that the canvas markup equals the runtime markup for the same
   metadata. The canvas renders the page as an empty form (no data, no session values), so the
   designer reads no application data.
2. **The palette is generated from the schema.** `npm run gen:types` also writes
   `apps/web/src/lib/schema-enums.generated.ts` with the region, item, button-action, validation
   and dynamic-action enums of `application.schema.json`; CI fails when it is stale. The palette
   groups them into Layout, Data, Items and Actions: region types with a datasource (form,
   report, interactive report) are Data and every other region type is Layout, so a type added
   to the schema appears in the palette without palette code changes.
3. **Additions follow the semantic rules before the server sees them.** Each palette entry says
   where it would go for the current selection, or why it cannot be added (for example "Select a
   form region first.", "The page already has a form region with a source."). The Builder fills
   in valid defaults (unique ids and names, labels, validation parameters) so a new component
   saves; the server still validates every save as in ADR-0017.
4. **Selection lives in the URL.** `?sel=kind:id` (region, item, button, validation, action)
   selects in the tree and on the canvas; the canvas and the tree are links, so selection, add,
   move and remove all work without JavaScript. An unknown or stale reference is ignored. After
   an addition the Builder redirects to the new component.
5. **Order and removal are tree operations.** Move up/down changes the order among siblings of
   the same kind; removal is refused while a validation or dynamic action still refers to the
   component (or to anything inside a region), with the name of the referrer.

## Consequences

- No breaking change: no API, schema or runtime behaviour changes; the hook is optional.
- What the developer sees on the canvas is the runtime's markup, checked by a test, so the two
  cannot drift silently.
- A new region type needs a renderer entry (ADR-0005) but no palette code; until it has one the
  canvas shows the renderer's "Unsupported component type." note for it.
- Every click is one draft save (ADR-0017); undo/redo (#40) will build on draft history.
- Not yet covered: drop zones and drag/drop (#36), properties of the new component (#35, the
  inspector), table and column pickers (the table name is checked at publish), preview (#37).
