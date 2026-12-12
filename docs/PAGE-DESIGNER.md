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
> previewed at desktop, tablet and mobile width by developers only (ADR-0019). Undo/redo (#40)
> is still to come.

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

## Property inspector

Tabs: General · Appearance · Source · Behavior · Security · Advanced. Fields and enums are derived
from the JSON Schema so the inspector cannot produce invalid metadata.

## State model

```ts
interface DesignerState {
  applicationId: string;
  pageId: string;
  selectedComponentId?: string;
  components: ComponentDefinition[];
  history: { undo: DesignerSnapshot[]; redo: DesignerSnapshot[] };
  viewport: "desktop" | "tablet" | "mobile";
}
```

Zustand holds designer state; persistence always goes through the platform API
(`PUT /api/v1/applications/{slug}/draft`), which validates and versions every save.

## Requirements

| ID | Requirement | Priority |
|---|---|---|
| UI-001 | Component palette | P0 |
| UI-002 | Canvas | P0 |
| UI-003 | Drag/drop | P0 |
| UI-004 | Property inspector | P0 |
| UI-005 | Component tree | P0 |
| UI-006 | Preview | P0 |
| UI-007 | Save metadata | P0 |
| UI-008 | Undo/redo | P1 |
| UI-009 | Responsive preview | P1 |
| UI-010 | Keyboard shortcuts | P1 |
| UI-011 | AI component generation | P2 |

## Acceptance (AC-02)

Given a user opens the Page Designer, when they add a Text item to the canvas, then the item appears
on the canvas and in the component tree, its properties are editable, the metadata is saved, and the
component is still there after reload.

Risk R05 (designer complexity) is mitigated by starting with a **constrained canvas** (column/slot
layout rather than free positioning).
