# Page Designer (Phase 2 specification)

The Page Designer is the product's main differentiator. It edits **metadata**; it never generates
code. Everything it does must be expressible as a change to the application definition and pass the
same validation as the CLI.

> Status: the Builder creates applications (E08-002), manages pages and the menu (E08-003) and
> publishes, rolls back and shows the version history and the YAML of the draft (E08-010). Every
> change is saved to the draft at once, validated by the server and guarded by `If-Match`
> (ADR-0017). The Page Designer (`/builder/apps/{slug}/pages/{id}`) has the palette, generated
> from the schema's enums, the canvas, which is the runtime renderer with selection outlines, and
> the component tree with selection, move up/down and remove (ADR-0018). Selection is in the URL
> (`?sel=kind:id`), so all of it works without JavaScript. The property inspector is generated
> from the schema, with tabs, inline and server validation and table/column pickers from schema
> discovery; palette rows and components can be dragged onto the drop zones that accept them
> (the palette buttons and move up/down stay the keyboard alternative); the draft can be
> previewed at desktop, tablet and mobile width by developers only (ADR-0019), with data
> (ADR-0040). Undo/redo covers the Designer, the page list and the menu (ADR-0020, ADR-0040).

## Layout

```text
┌──────────────────────────────────────────────────────────────────────────────┐
│ RustAPEX Page Designer                              Save · Preview · Publish │
├───────────────┬──────────────────────────────────────────┬───────────────────┤
│ Component     │ Canvas — Page 10 "Purchase Request"      │ Property          │
│ palette       │ ┌──────────────────────────────────────┐ │ inspector         │
│               │ │ Region: Request Header                │ │ Selected: Amount  │
│ Layout        │ │  Request Number   Request Date        │ │ Type: Number      │
│ Data          │ │  Department       Amount  ◄ selected  │ │ Label             │
│ Items         │ │  [Save] [Submit]                      │ │ Required          │
│ Actions       │ └──────────────────────────────────────┘ │ Source column     │
│               │                                          │ Validation        │
├───────────────┴──────────────────────────────────────────┴───────────────────┤
│ Errors · Warnings · SQL · Metadata · Preview                                  │
└──────────────────────────────────────────────────────────────────────────────┘
```

Conceptual wireframe, not the final UI. A component tree sits beside the palette.

## Component palette

```text
Layout   Container · Region · Tabs · Accordion · Grid
Data     Form · Report · Interactive Grid · Chart · KPI
Items    Text · Number · Date · Select · Checkbox · File
Actions  Button · Dynamic Action · Validation · Process
```

Only types that exist in the active metadata schema are offered.

## Canvas

Drag-and-drop · component hierarchy · visual selection · resize · responsive preview · reorder ·
undo/redo · keyboard shortcuts · preview mode · desktop/tablet/mobile viewports.

The canvas reuses the runtime `PageRenderer` and `componentRegistry` so that *what you design is
what runs*; designer chrome (selection, drop zones) is layered on top.

## Preview with data (#132)

**Preview** shows the page of the draft at desktop, tablet and mobile width, with data
(ADR-0040): reports, charts, KPIs and cards read their rows and a form page opens a record
(`?key=`, or a row link) through the preview endpoints. Only users with `apps:read` (ADMIN,
DEVELOPER, AUDITOR) get them, and they read as that user would in the runtime: their own
application roles and row policies, so a region they may not see shows a message instead of rows.
The preview never writes: Save, Delete and Submit are refused by the server (and audited), lists
are not searched, files are not uploaded and nothing is kept, so a report that reads page items
sees their defaults. Runtime users never see the draft.

## Property inspector

Tabs: General · Appearance · Source · Behavior · Security · Advanced. Fields and enums are derived
from the JSON Schema so the inspector cannot produce invalid metadata.

### Row editors (#131)

Some properties are lists of rows. The inspector edits them as rows: change a row, add one in the
empty row at the end, move it up or down, or remove it. Each change is one draft save, and the
server's messages show at the row they concern.

| Property | Rows | Choices come from |
|---|---|---|
| Report sort (`source.order_by`) | column, direction | the region's own columns (a table's listed columns, or the query builder's selected columns) |
| Query builder columns (`source.select`) | a checkbox per column | table discovery |
| Query builder filters (`source.filters`) | column, condition, page item or constant | table discovery and the page's items |
| Dynamic action steps (`execute`) | type, target, value | the steps the action's event allows, and the page's items, regions, pages and buttons |

A `plugin` step (ADR-0039) is shown and kept as it is; its inputs are edited in the metadata. SQL
query sources stay read only.

### Moving and renaming (#130)

- **Move to another region.** Drag an item or a button onto another region on the canvas, or use
  *Move to region* in the component tree (the keyboard alternative). Items go into form and static
  regions (a static region's items are a filter form, live on a page without a form, ADR-0022); an item that reads a column (`source`) only into another form region with a source.
  Buttons go into any region but breadcrumbs, workflow histories, tabs, modals, charts, KPIs and
  cards. Drops the rules forbid are refused, and the server validates the result.
- **Rename.** A region's id, an item's name and a button's name are edited in the General tab.
  Region ids are unique in the application, item and button names on their page; a name already
  taken is refused at the field. References follow the new name: validations, dynamic action
  targets and steps, cascading list parents, query binds (`:P10_NAME` in SQL text too), query
  builder filters, plugin input binds, and submit steps that name a button. The URL keeps the
  selection and the inspector says what was renamed.
- A move or a rename is one undo step.

## State model

The Designer keeps no component state of its own: the draft on the server is the state, the
selection is in the URL (`?sel=`), and every edit is a Server Action that saves the whole draft
with `If-Match` (ADR-0017, ADR-0018).

## Undo, redo and shortcuts (E08-011)

Undo and redo replay snapshots of the whole draft (ADR-0020). Per application and browser tab,
`sessionStorage` (`rustapex.undo.<slug>`) holds an undo and a redo stack of `{checksum, definition}`,
50 entries each. Each Designer edit pushes the snapshot it started from; **Undo** saves that
snapshot back as the draft through the same validated, `If-Match`-guarded save, so the draft is
exactly the previous document. A change this tab did not make (another tab or person, the
generator, publish) clears both stacks, so an undo never overwrites someone else's work.

The page list and the menu editor record their changes in the same history (#133, ADR-0040) and
show the same Undo and Redo buttons: a page deleted on the page list comes back with its regions
and ids, a menu change is undone and redone, and an undo made in the Designer can be redone on the
page list. The history is kept per browser tab and is not shared between tabs.

| Shortcut | Action |
|---|---|
| Ctrl/⌘+Z | undo |
| Ctrl/⌘+Shift+Z, Ctrl+Y | redo |
| Ctrl/⌘+D | duplicate the selected component (fresh names and ids) |
| Delete, Backspace | remove the selected component |
| Ctrl/⌘+S | save the inspector tab that has focus |

The toolbar buttons (Undo, Redo) and the tree's Duplicate and Remove buttons do the same and carry
`aria-keyshortcuts`. Shortcuts other than Ctrl/⌘+S are ignored while focus is in a text field.

## Generate pages from a table (E08-012)

**Generate from table** on the page list opens `/builder/apps/{slug}/generate`: pick a datasource
and a table (or, for an application without datasources, name one and its `RUSTAPEX_DB_*`
connection secret). The server adds a report page, a form page with Save/Delete/Cancel, a menu
entry and table LOVs for single-column foreign keys to the draft (ADR-0020). The same from the
command line:

```bash
rustapex app generate <slug> --table purchase_requests [--datasource primary] \
  [--schema public] [--connection-secret RUSTAPEX_DB_PRIMARY] [--detail purchase_request_lines]
```

**Master-detail** (#134, ADR-0040): pick a *Detail table* (`--detail`), a table in the same schema
whose single-column foreign key points to the table's key. The form page then also lists the open
record's detail rows: a report whose query filters the link column by a hidden item that holds the
record's key. A table without such a link, or with several, is refused with a message that says so.

Tables with a primary key of several columns are refused: forms open a row by one key column. A
foreign key of several columns gives plain items, not a list of values.

## Compare revisions (E08-013)

**Compare** in the version history opens `/builder/apps/{slug}/diff?from=r&to=r`: the pages,
regions, items, buttons, validations, dynamic actions, datasources and menu that were added,
changed (with the changed properties) or removed, then the YAML text diff.

## Requirements

| ID | Requirement | Priority |
|---|---|---|
| UI-001 | Component palette | P0 ✅ |
| UI-002 | Canvas | P0 ✅ |
| UI-003 | Drag/drop | P0 ✅ |
| UI-004 | Property inspector | P0 ✅ |
| UI-005 | Component tree | P0 ✅ |
| UI-006 | Preview | P0 ✅ |
| UI-007 | Save metadata | P0 ✅ |
| UI-008 | Undo/redo | P1 ✅ |
| UI-009 | Responsive preview | P1 ✅ |
| UI-010 | Keyboard shortcuts | P1 ✅ |
| UI-011 | AI component generation | P2 ✅ (E08-014, ADR-0043) |

## Acceptance (AC-02)

Given a user opens the Page Designer, when they add a Text item to the canvas, then the item appears
on the canvas and in the component tree, its properties are editable, the metadata is saved, and the
component is still there after reload.

Risk R05 (designer complexity) is mitigated by starting with a **constrained canvas** (column/slot
layout rather than free positioning).
