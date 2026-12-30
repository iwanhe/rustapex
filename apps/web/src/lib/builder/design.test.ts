import { readFileSync } from "node:fs";
import { resolve } from "node:path";

import { describe, expect, it } from "vitest";

import type { Page } from "../metadata.generated";
import { SCHEMA_ENUMS } from "../schema-enums.generated";
import {
  addComponent,
  componentTree,
  dropZones,
  duplicateComponent,
  exists,
  formatRef,
  moveComponent,
  moveComponentTo,
  pageWorkflow,
  paletteEntries,
  parseRef,
  placement,
  removeComponent,
  type ComponentRef,
  type DesignEdit,
} from "./design";
import type { Definition } from "./definition";

const page = (): Page => ({
  id: "request_form",
  page_number: 10,
  name: "Purchase Request",
  path: "/requests/edit",
  regions: [
    {
      id: "header",
      type: "form",
      title: "Request header",
      source: { datasource: "primary", table: "purchase_request" },
      items: [
        { name: "description", type: "text", label: "Description" },
        { name: "amount", type: "number" },
      ],
      buttons: [{ name: "SAVE", action: "save", style: "primary" }],
    },
    {
      id: "side",
      type: "container",
      regions: [{ id: "note", type: "region", title: "Note", text: "Hello." }],
    },
    { id: "trail", type: "breadcrumb" },
  ],
  validations: [{ id: "amount_positive", type: "greater_than", item: "amount", value: 0 }],
});

const app = (pages: [Page, ...Page[]] = [page()], datasources = true): Definition => ({
  schema_version: "1.1",
  application: { id: "demo", name: "Demo", slug: "demo", version: "1.0.0", home_page: "request_form" },
  ...(datasources ? { datasources: { primary: { type: "postgres", connection_secret: "RUSTAPEX_DB_PRIMARY" } } } : {}),
  pages,
});

const ref = (kind: ComponentRef["kind"], id: string): ComponentRef => ({ kind, id });

function ok(edit: DesignEdit) {
  if (!edit.ok) throw new Error(`edit refused: ${edit.message}`);
  return edit;
}

const form = (d: Definition) => d.pages[0].regions![0];

describe("schema enums", () => {
  it("are generated from the JSON Schema and up to date", () => {
    // Tests run in apps/web.
    const path = resolve(process.cwd(), "../../schema/metadata/v1/application.schema.json");
    const defs = JSON.parse(readFileSync(path, "utf8")).$defs;
    expect(SCHEMA_ENUMS.region).toEqual(defs.region.properties.type.enum);
    expect(SCHEMA_ENUMS.item).toEqual(defs.item.properties.type.enum);
    expect(SCHEMA_ENUMS.button).toEqual(defs.button.properties.action.enum);
    expect(SCHEMA_ENUMS.validation).toEqual(defs.validation.properties.type.enum);
    expect(SCHEMA_ENUMS.dynamic_action).toEqual(defs.dynamic_action.properties.event.enum);
  });
});

describe("component references", () => {
  it("round-trip through text", () => {
    expect(parseRef(formatRef(ref("item", "amount")))).toEqual(ref("item", "amount"));
    expect(parseRef("button:SAVE")).toEqual(ref("button", "SAVE"));
  });

  it("refuse anything else", () => {
    for (const text of ["", "amount", "page:home", "item:", "item:<script>", "item:a b", `item:${"x".repeat(80)}`, null, undefined]) {
      expect(parseRef(text)).toBeUndefined();
    }
  });
});

describe("palette (E08-004)", () => {
  it("offers every type of the active schema under its category", () => {
    const entries = paletteEntries();
    const of = (category: string) => entries.filter((e) => e.category === category).map((e) => e.type);
    expect(of("Layout")).toEqual(["container", "region", "breadcrumb", "alert", "workflow_history", "tabs", "modal"]);
    expect(of("Data")).toEqual(["form", "report", "interactive_report", "editable_grid", "chart", "kpi", "cards"]);
    expect(of("Items")).toEqual([...SCHEMA_ENUMS.item]);
    expect(entries.filter((e) => e.category === "Actions")).toHaveLength(
      SCHEMA_ENUMS.button.length + SCHEMA_ENUMS.validation.length + SCHEMA_ENUMS.dynamic_action.length,
    );
  });

  it("shows a region type new to the schema without palette changes", () => {
    const enums = { ...SCHEMA_ENUMS, region: [...SCHEMA_ENUMS.region, "timeline"] };
    const added = paletteEntries(enums).find((e) => e.type === "timeline");
    expect(added).toMatchObject({ kind: "region", category: "Layout", label: "Timeline", needsSource: false });
  });

  it("drops a type the schema no longer has", () => {
    const enums = { ...SCHEMA_ENUMS, item: SCHEMA_ENUMS.item.filter((t) => t !== "lov") };
    expect(paletteEntries(enums).some((e) => e.kind === "item" && e.type === "lov")).toBe(false);
  });

  it("places items only into form regions", () => {
    const d = app();
    const p = d.pages[0];
    expect(placement(d, p, { kind: "item", type: "text" }, ref("region", "header"))).toEqual({ ok: true, into: "into “Request header”" });
    expect(placement(d, p, { kind: "item", type: "text" }, ref("item", "amount"))).toMatchObject({ ok: true });
    expect(placement(d, p, { kind: "item", type: "text" }, undefined)).toEqual({ ok: false, reason: "Select a form region first." });
    expect(placement(d, p, { kind: "item", type: "text" }, ref("region", "note"))).toEqual({ ok: false, reason: "Items go into form regions." });
  });

  it("needs a datasource for data regions and allows one sourced form per page", () => {
    const d = app();
    expect(placement(d, d.pages[0], { kind: "region", type: "form" }, undefined)).toEqual({
      ok: false,
      reason: "The page already has a form region with a source.",
    });
    expect(placement(d, d.pages[0], { kind: "region", type: "report" }, undefined)).toMatchObject({ ok: true });
    const bare = app([page()], false);
    expect(placement(bare, bare.pages[0], { kind: "region", type: "report" }, undefined)).toEqual({
      ok: false,
      reason: "Needs a datasource, and the application has none.",
    });
  });

  it("needs a selected item for validations and a region without breadcrumb for buttons", () => {
    const d = app();
    const p = d.pages[0];
    expect(placement(d, p, { kind: "validation", type: "required" }, ref("region", "header"))).toMatchObject({ ok: false });
    expect(placement(d, p, { kind: "validation", type: "required" }, ref("item", "amount"))).toMatchObject({ ok: true });
    expect(placement(d, p, { kind: "button", type: "save" }, ref("region", "trail"))).toEqual({ ok: false, reason: "Breadcrumbs have no buttons." });
    expect(placement(d, p, { kind: "button", type: "save" }, undefined)).toMatchObject({ ok: false });
    expect(placement(d, p, { kind: "action", type: "load" }, undefined)).toMatchObject({ ok: true });
  });
});

describe("addComponent", () => {
  it("adds a text item to the selected form region and selects it (AC-02)", () => {
    const edit = ok(addComponent(app(), "request_form", { kind: "item", type: "text", selection: ref("region", "header") }));
    expect(form(edit.definition).items!.at(-1)).toEqual({ name: "new_text", type: "text", label: "Text" });
    expect(edit.select).toEqual(ref("item", "new_text"));
    expect(edit.message).toBe("Text item P10_NEW_TEXT added into “Request header”.");
    // The tree shows it in its region.
    const tree = componentTree(edit.definition.pages[0]);
    expect(tree.regions[0].children.map((c) => formatRef(c.ref))).toContain("item:new_text");
  });

  it("keeps item names unique on the page", () => {
    let d = app();
    d = ok(addComponent(d, "request_form", { kind: "item", type: "text", selection: ref("region", "header") })).definition;
    const edit = ok(addComponent(d, "request_form", { kind: "item", type: "text", selection: ref("item", "new_text") }));
    expect(edit.select).toEqual(ref("item", "new_text_2"));
  });

  it("does not change the definition it was given", () => {
    const d = app();
    const before = structuredClone(d);
    ok(addComponent(d, "request_form", { kind: "region", type: "alert" }));
    expect(d).toEqual(before);
  });

  it("adds regions at the end of the page or into the selected container", () => {
    const atEnd = ok(addComponent(app(), "request_form", { kind: "region", type: "alert" }));
    expect(atEnd.definition.pages[0].regions!.at(-1)).toEqual({ id: "alert", type: "alert", title: "Alert", text: "Alert text." });
    const inside = ok(addComponent(app(), "request_form", { kind: "region", type: "region", selection: ref("region", "side") }));
    expect(inside.definition.pages[0].regions![1].regions!.at(-1)).toEqual({ id: "region", type: "region", title: "New region" });
    // A selected non-container region does not take children.
    const after = ok(addComponent(app(), "request_form", { kind: "region", type: "region", selection: ref("region", "header") }));
    expect(after.definition.pages[0].regions).toHaveLength(4);
  });

  it("makes region ids unique across the application", () => {
    const other: Page = { id: "other", page_number: 2, name: "Other", path: "/other", regions: [{ id: "alert", type: "alert" }] };
    const edit = ok(addComponent(app([page(), other]), "request_form", { kind: "region", type: "alert" }));
    expect(edit.select).toEqual(ref("region", "alert_2"));
  });

  it("adds a data region with the chosen datasource and table", () => {
    const edit = ok(addComponent(app(), "request_form", { kind: "region", type: "report", datasource: "primary", table: "purchase_request" }));
    expect(edit.definition.pages[0].regions!.at(-1)).toMatchObject({
      type: "report",
      source: { datasource: "primary", table: "purchase_request" },
    });
  });

  it("refuses a data region without a known datasource or a valid table", () => {
    expect(addComponent(app(), "request_form", { kind: "region", type: "report", datasource: "nope", table: "t" })).toMatchObject({ ok: false });
    for (const table of ["", "Purchase", "drop table x", "a;b"]) {
      expect(addComponent(app(), "request_form", { kind: "region", type: "report", datasource: "primary", table })).toMatchObject({ ok: false });
    }
  });

  it("refuses types that are not in the schema", () => {
    for (const [kind, type] of [["region", "iframe"], ["item", "script"], ["button", "eval"], ["action", "hover"]] as const) {
      const edit = addComponent(app(), "request_form", { kind, type, selection: ref("region", "header") });
      expect(edit).toMatchObject({ ok: false });
    }
  });

  it("refuses an item outside a form region and a missing page", () => {
    expect(addComponent(app(), "request_form", { kind: "item", type: "text", selection: ref("region", "note") })).toEqual({
      ok: false,
      message: "Items go into form regions.",
    });
    expect(addComponent(app(), "gone", { kind: "region", type: "alert" })).toMatchObject({ ok: false });
  });

  it("adds buttons with unique upper-case names, and a target for navigate", () => {
    const save = ok(addComponent(app(), "request_form", { kind: "button", type: "save", selection: ref("region", "header") }));
    expect(save.select).toEqual(ref("button", "SAVE_2"));
    expect(form(save.definition).buttons!.at(-1)).toEqual({ name: "SAVE_2", action: "save", label: "Save", style: "primary" });
    const nav = ok(addComponent(app(), "request_form", { kind: "button", type: "navigate", selection: ref("region", "note") }));
    expect(nav.definition.pages[0].regions![1].regions![0].buttons).toEqual([
      { name: "NAVIGATE", action: "navigate", label: "Navigate", target_page: "request_form" },
    ]);
  });

  it("adds validations with the values their type needs", () => {
    const sel = ref("item", "description");
    const range = ok(addComponent(app(), "request_form", { kind: "validation", type: "range", selection: sel }));
    expect(range.definition.pages[0].validations!.at(-1)).toEqual({ id: "description_range", type: "range", item: "description", min: 0, max: 100 });
    const pattern = ok(addComponent(app(), "request_form", { kind: "validation", type: "pattern", selection: sel }));
    expect(pattern.definition.pages[0].validations!.at(-1)).toMatchObject({ type: "pattern", value: ".+" });
  });

  it("adds a dynamic action bound to the selection", () => {
    const edit = ok(addComponent(app(), "request_form", { kind: "action", type: "change", selection: ref("item", "amount") }));
    expect(edit.definition.pages[0].actions).toEqual([
      { id: "on_change", event: "change", target: "amount", execute: [{ type: "alert", value: "Dynamic action ran." }] },
    ]);
  });
});

describe("moveComponent", () => {
  it("swaps a component with its neighbour of the same kind", () => {
    const edit = ok(moveComponent(app(), "request_form", ref("item", "amount"), -1));
    expect(form(edit.definition).items!.map((i) => i.name)).toEqual(["amount", "description"]);
    expect(edit.select).toEqual(ref("item", "amount"));
    const regions = ok(moveComponent(app(), "request_form", ref("region", "header"), 1));
    expect(regions.definition.pages[0].regions!.map((r) => r.id)).toEqual(["side", "header", "trail"]);
  });

  it("refuses to move past either end or a missing component", () => {
    expect(moveComponent(app(), "request_form", ref("item", "description"), -1)).toEqual({ ok: false, message: "“Description” is already first." });
    expect(moveComponent(app(), "request_form", ref("button", "SAVE"), 1)).toMatchObject({ ok: false });
    expect(moveComponent(app(), "request_form", ref("item", "nope"), 1)).toMatchObject({ ok: false });
  });
});

describe("removeComponent", () => {
  it("removes a component", () => {
    const edit = ok(removeComponent(app(), "request_form", ref("item", "description")));
    expect(form(edit.definition).items!.map((i) => i.name)).toEqual(["amount"]);
    expect(exists(edit.definition.pages[0], ref("item", "description"))).toBe(false);
  });

  it("refuses while a validation or dynamic action uses the component", () => {
    expect(removeComponent(app(), "request_form", ref("item", "amount"))).toEqual({
      ok: false,
      message: "“Amount” is still used by validation amount_positive. Remove or change that first.",
    });
    // A region is checked with everything in it.
    expect(removeComponent(app(), "request_form", ref("region", "header"))).toMatchObject({ ok: false });
    const p = page();
    p.validations = [];
    p.actions = [{ id: "refresh", event: "load", execute: [{ type: "refresh", target: "note" }] }];
    expect(removeComponent(app([p]), "request_form", ref("region", "side"))).toMatchObject({ ok: false });
    expect(ok(removeComponent(app([p]), "request_form", ref("region", "header"))).definition.pages[0].regions).toHaveLength(2);
  });
});

describe("componentTree (E08-006)", () => {
  it("mirrors the page hierarchy", () => {
    const tree = componentTree(page());
    expect(tree.regions.map((n) => n.label)).toEqual(["Request header", "Side", "Trail"]);
    expect(tree.regions[0].children.map((n) => [formatRef(n.ref), n.detail])).toEqual([
      ["item:description", "P10_DESCRIPTION · Text"],
      ["item:amount", "P10_AMOUNT · Number"],
      ["button:SAVE", "Save button"],
    ]);
    expect(tree.regions[1].children.map((n) => n.label)).toEqual(["Note"]);
    expect(tree.validations.map((n) => n.label)).toEqual(["Greater than on amount"]);
    expect(tree.actions).toEqual([]);
  });
});

describe("moveComponentTo (E08-008)", () => {
  const names = (d: Definition) => form(d).items!.map((i) => i.name);

  it("puts a component dragged down after its target, and dragged up before it", () => {
    const p = page();
    p.regions![0].items!.push({ name: "notes", type: "textarea" });
    const down = ok(moveComponentTo(app([p]), "request_form", ref("item", "description"), ref("item", "notes")));
    expect(names(down.definition)).toEqual(["amount", "notes", "description"]);
    expect(down).toMatchObject({ message: "“Description” moved.", select: ref("item", "description") });
    const up = ok(moveComponentTo(app([p]), "request_form", ref("item", "notes"), ref("item", "description")));
    expect(names(up.definition)).toEqual(["notes", "description", "amount"]);
  });

  it("moves regions among their siblings", () => {
    const edit = ok(moveComponentTo(app(), "request_form", ref("region", "trail"), ref("region", "header")));
    expect(edit.definition.pages[0].regions!.map((r) => r.id)).toEqual(["trail", "header", "side"]);
  });

  it("refuses a move to another list, another kind, the same place or a missing component", () => {
    const into = moveComponentTo(app(), "request_form", ref("region", "note"), ref("region", "header"));
    expect(into).toEqual({ ok: false, message: "“Note” can only be moved among the components next to it." });
    expect(moveComponentTo(app(), "request_form", ref("button", "SAVE"), ref("item", "amount"))).toMatchObject({ ok: false });
    expect(moveComponentTo(app(), "request_form", ref("item", "amount"), ref("item", "amount"))).toMatchObject({ ok: false });
    expect(moveComponentTo(app(), "request_form", ref("item", "ghost"), ref("item", "amount"))).toMatchObject({ ok: false });
    expect(moveComponentTo(app(), "nowhere", ref("item", "amount"), ref("item", "description"))).toMatchObject({ ok: false });
  });
});

describe("duplicateComponent (E08-011)", () => {
  it("puts a copy of an item with a free name right after it and selects the copy", () => {
    const edit = ok(duplicateComponent(app(), "request_form", ref("item", "description")));
    expect(form(edit.definition).items!.map((i) => i.name)).toEqual(["description", "description_2", "amount"]);
    expect(form(edit.definition).items![1]).toEqual({ name: "description_2", type: "text", label: "Description" });
    expect(edit).toMatchObject({ message: "“Description” duplicated.", select: ref("item", "description_2") });
    // The next copy takes the next free name, and the original stays as it was.
    const again = ok(duplicateComponent(edit.definition, "request_form", ref("item", "description")));
    expect(form(again.definition).items!.map((i) => i.name)).toEqual(["description", "description_3", "description_2", "amount"]);
  });

  it("gives a copied button an unused upper-case name", () => {
    const edit = ok(duplicateComponent(app(), "request_form", ref("button", "SAVE")));
    expect(form(edit.definition).buttons!.map((b) => b.name)).toEqual(["SAVE", "SAVE_2"]);
    expect(edit.select).toEqual(ref("button", "SAVE_2"));
  });

  it("renames every region, item and button inside a copied region", () => {
    const p = page();
    p.regions![1].regions![0].items = [{ name: "amount", type: "display_only" }];
    const edit = ok(duplicateComponent(app([p]), "request_form", ref("region", "side")));
    const regions = edit.definition.pages[0].regions!;
    expect(regions.map((r) => r.id)).toEqual(["header", "side", "side_2", "trail"]);
    expect(regions[2].regions!.map((r) => r.id)).toEqual(["note_2"]);
    // `amount` is taken by the form and by the original note, so the copy is amount_2.
    expect(regions[2].regions![0].items!.map((i) => i.name)).toEqual(["amount_2"]);
    expect(edit.select).toEqual(ref("region", "side_2"));
    // Region ids are unique across the application, not only the page.
    const other: Page = { id: "other", page_number: 20, name: "Other", path: "/other", regions: [{ id: "side_2", type: "region" }] };
    const across = ok(duplicateComponent(app([p, other]), "request_form", ref("region", "side")));
    expect(across.definition.pages[0].regions![2].id).toBe("side_3");
  });

  it("copies validations and dynamic actions with new ids", () => {
    const p = page();
    p.actions = [{ id: "on_load", event: "load", execute: [{ type: "alert", value: "Hi." }] }];
    const v = ok(duplicateComponent(app([p]), "request_form", ref("validation", "amount_positive")));
    expect(v.definition.pages[0].validations!.map((x) => [x.id, x.item])).toEqual([
      ["amount_positive", "amount"],
      ["amount_positive_2", "amount"],
    ]);
    const a = ok(duplicateComponent(app([p]), "request_form", ref("action", "on_load")));
    expect(a.definition.pages[0].actions!.map((x) => x.id)).toEqual(["on_load", "on_load_2"]);
  });

  it("leaves the definition it was given alone and refuses a missing component or page", () => {
    const before = app();
    duplicateComponent(before, "request_form", ref("region", "header"));
    expect(before).toEqual(app());
    expect(duplicateComponent(app(), "request_form", ref("item", "ghost"))).toMatchObject({ ok: false });
    expect(duplicateComponent(app(), "nowhere", ref("item", "amount"))).toMatchObject({ ok: false });
  });
});

describe("dropZones (E08-008)", () => {
  it("lets items into form regions only, and regions into containers and the page", () => {
    const zones = dropZones(app(), page());
    const header = zones.frames["region:header"];
    expect(header.list).toBe("regions@page");
    expect(header.accepts).toContain("item:text");
    expect(header.accepts).toContain("button:save");
    expect(header.accepts.some((e) => e.startsWith("region:"))).toBe(false);
    expect(zones.frames["region:side"].accepts).toContain("region:region");
    expect(zones.frames["region:side"].accepts.some((e) => e.startsWith("item:"))).toBe(false);
    expect(zones.frames["region:note"]).toEqual({ accepts: ["button:save", "button:submit", "button:delete", "button:cancel", "button:navigate"], list: "regions@side" });
    expect(zones.frames["region:trail"].accepts).toEqual([]);
    expect(zones.frames["item:amount"]).toMatchObject({ list: "items@header" });
    expect(zones.frames["item:amount"].accepts).toContain("validation:required");
    expect(zones.frames["button:SAVE"]).toMatchObject({ list: "buttons@header" });
    expect(zones.root).toContain("region:container");
    expect(zones.root).toContain("action:click");
    expect(zones.root.some((e) => e.startsWith("item:"))).toBe(false);
  });

  it("never offers data regions, which need a table chosen first", () => {
    const zones = dropZones(app(), page());
    const all = [...zones.root, ...Object.values(zones.frames).flatMap((f) => f.accepts)];
    expect(all.some((e) => ["region:form", "region:report", "region:interactive_report"].includes(e))).toBe(false);
  });
});

describe("workflow history regions (E09-007)", () => {
  const withWorkflow = (table = "purchase_request"): Definition => ({
    ...app(),
    schema_version: "1.2",
    workflows: [
      {
        id: "purchase_approval",
        name: "Purchase approval",
        subject: { datasource: "primary", table, primary_key: "id" },
        start: { step: "manager" },
        steps: [
          { id: "manager", type: "approval", assignee: { role: "APPROVER" }, on_approve: "done", on_reject: "done" },
          { id: "done", type: "terminal", outcome: "approved" },
        ],
      },
    ],
  });

  it("go on a page whose form is the subject of a workflow, naming that workflow", () => {
    const d = withWorkflow();
    expect(pageWorkflow(d, d.pages[0])?.id).toBe("purchase_approval");
    expect(placement(d, d.pages[0], { kind: "region", type: "workflow_history" }, undefined)).toEqual({
      ok: true,
      into: "at the end of the page",
    });
    const edit = ok(addComponent(d, "request_form", { kind: "region", type: "workflow_history" }));
    const added = edit.definition.pages[0].regions!.find((r) => r.type === "workflow_history");
    expect(added).toEqual({
      id: "workflow_history",
      type: "workflow_history",
      title: "Approval history",
      workflow: "purchase_approval",
    });
    // It takes no buttons.
    expect(placement(edit.definition, edit.definition.pages[0], { kind: "button", type: "save" }, ref("region", "workflow_history"))).toEqual({
      ok: false,
      reason: "Workflow history regions have no buttons.",
    });
  });

  it("are refused without a workflow on the page's table", () => {
    const reason = "Needs a form region on the table of one of the application's workflows.";
    const none = app();
    expect(placement(none, none.pages[0], { kind: "region", type: "workflow_history" }, undefined)).toEqual({ ok: false, reason });
    expect(addComponent(none, "request_form", { kind: "region", type: "workflow_history" })).toMatchObject({ ok: false });
    const elsewhere = withWorkflow("orders");
    expect(pageWorkflow(elsewhere, elsewhere.pages[0])).toBeUndefined();
    expect(placement(elsewhere, elsewhere.pages[0], { kind: "region", type: "workflow_history" }, undefined)).toEqual({
      ok: false,
      reason,
    });
  });
});
