import { readFileSync } from "node:fs";
import { resolve } from "node:path";

import { describe, expect, it } from "vitest";

import type { Item, Page, Region } from "../metadata.generated";
import { SCHEMA_SHAPES } from "../schema-properties.generated";
import type { Definition, MetadataIssue } from "./definition";
import { componentIssuePaths, componentPointer, findComponent, type ComponentRef, type DesignEdit } from "./design";
import {
  discoveryNeeds,
  formEntries,
  INSPECTOR_TABS,
  inspectorFields,
  inspectorTabs,
  LAYOUT,
  issuesByInspectorField,
  parseValue,
  setProperties,
  type InspectorTab,
} from "./inspector";
import type { PropertySpec } from "./schema-shape";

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
      source: { datasource: "primary", table: "purchase_request", primary_key: "id" },
      items: [
        { name: "description", type: "text", label: "Description", required: true },
        { name: "amount", type: "number", default: "007" },
        { name: "status", type: "select", lov: { static: [{ value: "open", label: "Open" }, { value: 2, label: "Two" }] } },
      ],
      buttons: [
        { name: "SAVE", action: "save", style: "primary" },
        { name: "BACK", action: "navigate", target_page: "home" },
      ],
    },
    {
      id: "list",
      type: "report",
      title: "Requests",
      source: { datasource: "primary", table: "purchase_request" },
      row_link: { page: "request_form", label: "Open" },
    },
    { id: "note", type: "alert", title: "Note", text: "Hello." },
  ],
  validations: [
    { id: "amount_positive", type: "greater_than", item: "amount", value: 0 },
    { id: "amount_range", type: "range", item: "amount", min: 0, max: 100 },
  ],
  actions: [
    {
      id: "on_change",
      event: "change",
      target: "amount",
      condition: { operator: "greater_than", value: 10 },
      execute: [{ type: "alert", value: "Big." }],
    },
  ],
});

const app = (): Definition => ({
  schema_version: "1.1",
  application: { id: "demo", name: "Demo", slug: "demo", version: "1.0.0", home_page: "home" },
  datasources: { primary: { type: "postgres", connection_secret: "RUSTAPEX_DB_PRIMARY" } },
  pages: [page(), { id: "home", page_number: 1, name: "Home", path: "/" }],
});

const ref = (kind: ComponentRef["kind"], id: string): ComponentRef => ({ kind, id });

/** The current form values of a tab, as the browser would send them, with overrides. */
function submit(definition: Definition, r: ComponentRef, tab: InspectorTab, changes: Record<string, string | undefined> = {}): DesignEdit {
  const p = definition.pages[0];
  const values: Record<string, string> = {};
  for (const f of inspectorFields(definition, p, r)) {
    if (f.tab !== tab) continue;
    Object.assign(values, formEntries(f));
  }
  for (const [name, value] of Object.entries(changes)) {
    if (value === undefined) delete values[`f.${name}`];
    else values[`f.${name}`] = value;
  }
  return setProperties(definition, p.id, r, tab, (name) => values[name]);
}

function ok(edit: DesignEdit) {
  if (!edit.ok) throw new Error(`edit refused: ${edit.message} ${JSON.stringify(edit.issues)}`);
  return edit;
}

function refused(edit: DesignEdit): MetadataIssue[] {
  if (edit.ok) throw new Error("edit was not refused");
  return edit.issues ?? [];
}

const component = (d: Definition, r: ComponentRef) => findComponent(d.pages[0], r)!.value as unknown as Record<string, unknown>;

// --- an independent check of a value against the generated schema summary -------------------

function conformsTo(spec: PropertySpec, value: unknown, at: string): string[] {
  switch (spec.type) {
    case "string": {
      if (typeof value !== "string") return [`${at}: not a string`];
      const out: string[] = [];
      if (spec.pattern && !new RegExp(spec.pattern).test(value)) out.push(`${at}: pattern`);
      if (spec.minLength !== undefined && value.length < spec.minLength) out.push(`${at}: too short`);
      if (spec.maxLength !== undefined && value.length > spec.maxLength) out.push(`${at}: too long`);
      return out;
    }
    case "integer":
    case "number":
      if (typeof value !== "number" || (spec.type === "integer" && !Number.isInteger(value))) return [`${at}: not a ${spec.type}`];
      if (spec.minimum !== undefined && value < spec.minimum) return [`${at}: below minimum`];
      if (spec.maximum !== undefined && value > spec.maximum) return [`${at}: above maximum`];
      return [];
    case "boolean":
      return typeof value === "boolean" ? [] : [`${at}: not a boolean`];
    case "enum":
      return spec.enum.includes(value as string) ? [] : [`${at}: not in enum`];
    case "scalar": {
      const type = value === null ? "null" : typeof value;
      return spec.types.includes(type) ? [] : [`${at}: scalar type ${type}`];
    }
    case "array": {
      if (!Array.isArray(value)) return [`${at}: not an array`];
      const out: string[] = [];
      if (spec.minItems !== undefined && value.length < spec.minItems) out.push(`${at}: too few`);
      if (spec.uniqueItems && new Set(value.map((v) => JSON.stringify(v))).size !== value.length) out.push(`${at}: duplicates`);
      value.forEach((v, i) => {
        if (spec.element) out.push(...conformsTo(spec.element, v, `${at}/${i}`));
        if (spec.shape) out.push(...conformsToShape(spec.shape, v, `${at}/${i}`));
      });
      return out;
    }
    case "object": {
      if (typeof value !== "object" || value === null) return [`${at}: not an object`];
      if (spec.shape) return conformsToShape(spec.shape, value, at);
      if (spec.variants) {
        const fits = spec.variants.some((v) => conformsToShape(v, value, at).length === 0);
        return fits ? [] : [`${at}: fits no variant`];
      }
      return [];
    }
    case "other":
      return [];
  }
}

function conformsToShape(name: string, value: unknown, at: string): string[] {
  const shape = SCHEMA_SHAPES[name];
  const obj = value as Record<string, unknown>;
  const out: string[] = [];
  for (const required of shape.required) if (obj[required] === undefined) out.push(`${at}/${required}: missing`);
  for (const key of Object.keys(obj)) {
    const spec = shape.properties[key];
    if (!spec) out.push(`${at}/${key}: unknown property`);
    else out.push(...conformsTo(spec, obj[key], `${at}/${key}`));
  }
  for (const rule of shape.when) {
    if (rule.values.includes(obj[rule.property])) {
      for (const required of rule.required) if (obj[required] === undefined) out.push(`${at}/${required}: required by ${rule.property}`);
    }
  }
  return out;
}

const SHAPE: Record<ComponentRef["kind"], string> = {
  region: "region",
  item: "item",
  button: "button",
  validation: "validation",
  action: "dynamic_action",
};

const COMPONENTS: ComponentRef[] = [
  ref("region", "header"),
  ref("region", "list"),
  ref("region", "note"),
  ref("item", "description"),
  ref("item", "amount"),
  ref("item", "status"),
  ref("button", "SAVE"),
  ref("button", "BACK"),
  ref("validation", "amount_positive"),
  ref("validation", "amount_range"),
  ref("action", "on_change"),
];

// --- tests -----------------------------------------------------------------------------------

describe("schema property specs", () => {
  it("follow the JSON Schema", () => {
    const path = resolve(process.cwd(), "../../schema/metadata/v1/application.schema.json");
    const defs = JSON.parse(readFileSync(path, "utf8")).$defs;
    for (const [shape, def] of [
      ["region", defs.region],
      ["item", defs.item],
      ["button", defs.button],
      ["validation", defs.validation],
      ["dynamic_action", defs.dynamic_action],
    ]) {
      expect(Object.keys(SCHEMA_SHAPES[shape].properties)).toEqual(Object.keys(def.properties));
      expect(SCHEMA_SHAPES[shape].required).toEqual(def.required);
    }
    expect(SCHEMA_SHAPES.button.when).toEqual([{ property: "action", values: ["navigate"], required: ["target_page"] }]);
  });

  it("gives every schema property of every component a tab, except child lists the tree edits", () => {
    const children = ["buttons", "items", "regions"];
    const shapes = { region: "region", item: "item", button: "button", validation: "validation", action: "dynamic_action" } as const;
    for (const [kind, shape] of Object.entries(shapes) as [keyof typeof shapes, string][]) {
      const placed = LAYOUT[kind].map(([name]) => name).sort();
      const properties = Object.keys(SCHEMA_SHAPES[shape].properties).filter((p) => kind !== "region" || !children.includes(p));
      expect(placed, kind).toEqual(properties.sort());
    }
  });
});

describe("inspector fields (E08-007)", () => {
  it("puts each property under a tab and makes names editable (#130)", () => {
    const d = app();
    const fields = inspectorFields(d, d.pages[0], ref("item", "description"));
    const byName = Object.fromEntries(fields.map((f) => [f.name, f]));
    expect(byName.name).toMatchObject({ tab: "general", required: true, editor: { kind: "text" } });
    // A region's type and the ids of validations and dynamic actions stay as they are.
    const region = Object.fromEntries(inspectorFields(d, d.pages[0], ref("region", "header")).map((f) => [f.name, f]));
    expect(region.id.editor.kind).toBe("text");
    expect(region.type.editor.kind).toBe("readonly");
    expect(inspectorFields(d, d.pages[0], ref("validation", "amount_positive")).find((f) => f.name === "id")!.editor.kind).toBe("readonly");
    expect(byName.label).toMatchObject({ tab: "general", value: "Description", editor: { kind: "text" } });
    expect(byName.type.editor).toMatchObject({ kind: "select", allowEmpty: false });
    expect(byName.required).toMatchObject({ tab: "behavior", value: "true", editor: { kind: "checkbox" } });
    expect(byName["authorization.roles"]).toMatchObject({ tab: "security", editor: { kind: "list" } });
    expect(inspectorTabs(fields)).toEqual(["general", "appearance", "source", "behavior", "security"]);
    // Tabs keep their order.
    const order = fields.map((f) => INSPECTOR_TABS.indexOf(f.tab));
    expect([...order].sort((a, b) => a - b)).toEqual(order);
  });

  it("offers pages, items and regions that exist for references", () => {
    const d = app();
    const p = d.pages[0];
    const target = inspectorFields(d, p, ref("button", "BACK")).find((f) => f.name === "target_page")!;
    expect(target.editor).toMatchObject({ kind: "select", allowEmpty: true });
    expect(target.editor.kind === "select" && target.editor.options.map((o) => o.value)).toEqual(["request_form", "home"]);
    const item = inspectorFields(d, p, ref("validation", "amount_positive")).find((f) => f.name === "item")!;
    expect(item.editor.kind === "select" && item.editor.options.map((o) => o.value)).toEqual(["description", "amount", "status"]);
    const daTarget = inspectorFields(d, p, ref("action", "on_change")).find((f) => f.name === "target")!;
    expect(daTarget.editor.kind === "select" && daTarget.editor.options.map((o) => o.value)).toContain("header");
  });

  it("uses schema discovery for tables and columns, and free text without it", () => {
    const d = app();
    const p = d.pages[0];
    const discovery = {
      tables: { primary: ["purchase_request", "supplier"] },
      columns: { "primary/purchase_request": ["id", "description", "amount"] },
    };
    const region = inspectorFields(d, p, ref("region", "header"), discovery);
    const table = region.find((f) => f.name === "source.table")!;
    expect(table.editor.kind === "select" && table.editor.options.map((o) => o.value)).toEqual(["purchase_request", "supplier"]);
    const pk = region.find((f) => f.name === "source.primary_key")!;
    expect(pk.editor.kind === "select" && pk.editor.options.map((o) => o.value)).toEqual(["id", "description", "amount"]);
    const source = inspectorFields(d, p, ref("item", "amount"), discovery).find((f) => f.name === "source")!;
    expect(source.editor.kind).toBe("select");
    expect(inspectorFields(d, p, ref("item", "amount")).find((f) => f.name === "source")!.editor.kind).toBe("text");
    expect(discoveryNeeds(p, ref("item", "amount"))).toEqual({
      datasources: [],
      tables: [{ datasource: "primary", table: "purchase_request", primary_key: "id" }],
    });
    expect(discoveryNeeds(p, ref("button", "SAVE"))).toEqual({ datasources: [], tables: [] });
  });

  it("keeps an SQL source read only and edits the rest of a query source (#131)", () => {
    const d = app();
    (d.pages[0].regions![1] as Region).source = {
      datasource: "primary",
      query: { type: "sql", dialect: "postgres", statement: "select 1 as id" },
      order_by: [{ column: "id", direction: "desc" }],
    };
    const fields = Object.fromEntries(inspectorFields(d, d.pages[0], ref("region", "list")).map((f) => [f.name, f]));
    expect(fields["source.query"].editor).toEqual({ kind: "readonly", json: true });
    expect(fields["source.datasource"].editor.kind).toBe("select");
    // The columns of an SQL query are not known here: the sort column is typed.
    expect(fields["source.order_by"].editor).toEqual({ kind: "sort", columns: undefined });
    const steps = inspectorFields(d, d.pages[0], ref("action", "on_change")).find((f) => f.name === "execute")!;
    expect(steps).toMatchObject({ tab: "advanced", editor: { kind: "steps", types: ["show", "hide", "enable", "disable", "set_value", "alert"] } });
  });

  it("lists nothing for a component that is not on the page", () => {
    const d = app();
    expect(inspectorFields(d, d.pages[0], ref("item", "missing"))).toEqual([]);
  });
});

describe("property edits (E08-007)", () => {
  it("saves a label and changes nothing else", () => {
    const d = app();
    const edit = ok(submit(d, ref("item", "description"), "general", { label: "What is needed" }));
    expect(edit.message).toBe("“What is needed” updated.");
    expect(edit.select).toEqual(ref("item", "description"));
    const after = structuredClone(d);
    (after.pages[0].regions![0].items![0] as Item).label = "What is needed";
    expect(edit.definition).toEqual(after);
  });

  it("re-submitting every tab unchanged leaves the definition as it was", () => {
    const d = app();
    for (const r of COMPONENTS) {
      for (const tab of inspectorTabs(inspectorFields(d, d.pages[0], r))) {
        const edit = submit(d, r, tab);
        if (!edit.ok && edit.message === "Nothing on that tab can be edited.") continue;
        expect(ok(edit).definition, `${r.kind}:${r.id} ${tab}`).toEqual(d);
      }
    }
  });

  it("removes an optional value that is cleared, and leaves defaults implicit", () => {
    const d = app();
    const cleared = ok(submit(d, ref("button", "SAVE"), "appearance", { style: "" })).definition;
    expect(component(cleared, ref("button", "SAVE")).style).toBeUndefined();
    const unchecked = ok(submit(d, ref("item", "description"), "behavior", { required: undefined })).definition;
    expect(component(unchecked, ref("item", "description"))).not.toHaveProperty("required");
    const checked = ok(submit(d, ref("item", "amount"), "behavior", { read_only: "on" })).definition;
    expect(component(checked, ref("item", "amount")).read_only).toBe(true);
  });

  it("parses numbers, scalars, lists and static values", () => {
    const d = app();
    const region = ok(submit(d, ref("region", "list"), "source", { "source.page_size": "50", "source.columns": "id, amount" })).definition;
    expect(component(region, ref("region", "list")).source).toEqual({
      datasource: "primary",
      table: "purchase_request",
      columns: ["id", "amount"],
      page_size: 50,
    });
    // The stored text "007" stays text; a new value is typed.
    expect(component(ok(submit(d, ref("item", "amount"), "source")).definition, ref("item", "amount")).default).toBe("007");
    const typed = ok(submit(d, ref("item", "amount"), "source", { default: "12.5" })).definition;
    expect(component(typed, ref("item", "amount")).default).toBe(12.5);
    const lov = ok(submit(d, ref("item", "status"), "source", { "lov.static": "open|Open\n2|Two\nclosed" })).definition;
    expect(component(lov, ref("item", "status")).lov).toEqual({
      static: [
        { value: "open", label: "Open" },
        { value: 2, label: "Two" },
        { value: "closed", label: "closed" },
      ],
    });
  });

  it("switches a list of values to a table and back to none", () => {
    const d = app();
    const table = ok(
      submit(d, ref("item", "status"), "source", {
        "lov.kind": "table",
        "lov.datasource": "primary",
        "lov.table": "status",
        "lov.value_column": "code",
        "lov.label_column": "name",
      }),
    ).definition;
    expect(component(table, ref("item", "status")).lov).toEqual({
      datasource: "primary",
      table: "status",
      value_column: "code",
      label_column: "name",
    });
    const none = ok(submit(d, ref("item", "status"), "source", { "lov.kind": "" })).definition;
    expect(component(none, ref("item", "status"))).not.toHaveProperty("lov");
  });

  it("keeps a query list and the parents of a cascading list it cannot edit yet (#122, #124)", () => {
    const withLov = (lov: NonNullable<Page["regions"]>[number]["items"]) => {
      const d = app();
      const header = d.pages[0].regions?.[0];
      if (header?.items) header.items[2] = { ...header.items[2], ...(lov ?? [])[0] };
      return d;
    };
    const query = {
      datasource: "primary",
      query: { type: "sql" as const, dialect: "postgres" as const, statement: "select name, code from status" },
    };
    const q = withLov([{ name: "status", type: "select", lov: query }]);
    const lovField = inspectorFields(q, q.pages[0], ref("item", "status")).find((f) => f.name === "lov");
    expect(lovField?.editor.kind).toBe("readonly");
    const kept = ok(submit(q, ref("item", "status"), "source", { source: "status_code" })).definition;
    expect(component(kept, ref("item", "status")).lov).toEqual(query);

    const cascading = {
      datasource: "primary",
      table: "status",
      value_column: "code",
      label_column: "name",
      parents: [{ item: "amount", column: "amount" }] as [{ item: string; column: string }],
    };
    const t = withLov([{ name: "status", type: "select", lov: cascading }]);
    const relabelled = ok(submit(t, ref("item", "status"), "source", { "lov.label_column": "title" })).definition;
    expect(component(relabelled, ref("item", "status")).lov).toEqual({ ...cascading, label_column: "title" });
  });

  it("sets and clears roles", () => {
    const d = app();
    const set = ok(submit(d, ref("region", "note"), "security", { "authorization.roles": "APPROVER FINANCE" })).definition;
    expect(component(set, ref("region", "note")).authorization).toEqual({ roles: ["APPROVER", "FINANCE"] });
    const cleared = ok(submit(set, ref("region", "note"), "security", { "authorization.roles": " " })).definition;
    expect(component(cleared, ref("region", "note"))).not.toHaveProperty("authorization");
  });

  it("sets and clears a row link and a condition", () => {
    const d = app();
    const link = ok(submit(d, ref("region", "list"), "behavior", { "row_link.page": "", "row_link.label": "" })).definition;
    expect(component(link, ref("region", "list"))).not.toHaveProperty("row_link");
    const cond = ok(submit(d, ref("action", "on_change"), "behavior", { "condition.operator": "is_null", "condition.value": "" })).definition;
    expect(component(cond, ref("action", "on_change")).condition).toEqual({ operator: "is_null" });
  });
});

describe("refused property edits (E08-007)", () => {
  const cases: [string, ComponentRef, InspectorTab, Record<string, string | undefined>, string, RegExp][] = [
    ["an empty required enum", ref("item", "amount"), "general", { type: "" }, "type", /required/],
    ["a type the schema does not have", ref("item", "amount"), "general", { type: "rich_text" }, "type", /one of/],
    ["a label that is too long", ref("item", "amount"), "general", { label: "x".repeat(201) }, "label", /at most 200/],
    ["a column that is not an identifier", ref("item", "amount"), "source", { source: "Amount; drop table" }, "source", /lowercase/],
    ["CSS classes with markup", ref("item", "amount"), "appearance", { css_class: '"><script>' }, "css_class", /not allowed/],
    ["a format mask that is too long", ref("item", "amount"), "appearance", { format_mask: "9".repeat(65) }, "format_mask", /at most 64/],
    ["a column outside the layout grid", ref("region", "note"), "appearance", { column: "4" }, "column", /at most 3/],
    ["a fractional column", ref("region", "note"), "appearance", { column: "1.5" }, "column", /whole number/],
    ["a page size of zero", ref("region", "list"), "source", { "source.page_size": "0" }, "source.page_size", /at least 1/],
    ["a datasource the application lacks", ref("region", "list"), "source", { "source.datasource": "other" }, "source.datasource", /listed/],
    ["an empty table", ref("region", "list"), "source", { "source.table": "" }, "source.table", /required/],
    ["lowercase roles", ref("region", "note"), "security", { "authorization.roles": "admin" }, "authorization.roles", /uppercase/],
    ["a role listed twice", ref("region", "note"), "security", { "authorization.roles": "ADMIN, ADMIN" }, "authorization.roles", /twice/],
    ["a target page that does not exist", ref("button", "BACK"), "behavior", { target_page: "nowhere" }, "target_page", /listed/],
    ["a navigate button without a target", ref("button", "BACK"), "behavior", { target_page: "" }, "target_page", /required when action is navigate/],
    ["a target page on a save button", ref("button", "SAVE"), "behavior", { target_page: "home" }, "target_page", /Only navigate/],
    ["a validation of a missing item", ref("validation", "amount_positive"), "general", { item: "ghost" }, "item", /listed/],
    ["a comparison with text", ref("validation", "amount_positive"), "behavior", { value: "abc" }, "value", /number/],
    ["a range without a value it needs", ref("validation", "amount_range"), "behavior", { min: "" }, "min", /required when type is range/],
    ["a range the wrong way round", ref("validation", "amount_range"), "behavior", { min: "10", max: "1" }, "max", /less than min/],
    ["a dynamic action target that does not exist", ref("action", "on_change"), "general", { target: "ghost" }, "target", /listed/],
    ["a condition value without a condition", ref("action", "on_change"), "behavior", { "condition.operator": "" }, "condition.operator", /Choose a condition/],
    ["a condition that takes no value", ref("action", "on_change"), "behavior", { "condition.operator": "is_null" }, "condition.value", /no value/],
    ["a comparison without a value", ref("action", "on_change"), "behavior", { "condition.value": "" }, "condition.value", /needs a value/],
    ["a row link label without a page", ref("region", "list"), "behavior", { "row_link.page": "" }, "row_link.page", /Choose the page/],
    ["a static list with an empty line part", ref("item", "status"), "source", { "lov.static": "open|" }, "lov.static", /value and a label/],
    ["a static list with a value twice", ref("item", "status"), "source", { "lov.static": "a|A\na|B" }, "lov.static", /twice/],
    ["an empty static list", ref("item", "status"), "source", { "lov.static": "" }, "lov.static", /at least one/],
    ["a table list without columns", ref("item", "status"), "source", { "lov.kind": "table", "lov.datasource": "primary" }, "lov.table", /required for a list from a table/],
  ];

  it.each(cases)("refuses %s", (_name, r, tab, changes, field, message) => {
    const d = app();
    const issues = refused(submit(d, r, tab, changes));
    const issue = issues.find((i) => i.path === field);
    expect(issue, JSON.stringify(issues)).toBeDefined();
    expect(issue!.kind).toBe("inspector");
    expect(issue!.message).toMatch(message);
  });

  it("refuses a component or page that is gone, and a tab with nothing to edit", () => {
    const d = app();
    expect(setProperties(d, "request_form", ref("item", "ghost"), "general", () => undefined)).toMatchObject({ ok: false });
    expect(setProperties(d, "ghost", ref("item", "amount"), "general", () => undefined)).toMatchObject({ ok: false });
    expect(setProperties(d, "request_form", ref("validation", "amount_positive"), "security", () => undefined)).toMatchObject({
      ok: false,
      message: "Nothing on that tab can be edited.",
    });
  });

  it("renames an item in the general tab, selecting it by its new name (#130)", () => {
    const d = app();
    const edit = ok(submit(d, ref("item", "amount"), "general", { name: "total" }));
    expect(edit.select).toEqual(ref("item", "total"));
    expect(edit.message).toContain("Renamed from amount to total");
    expect(component(edit.definition, ref("item", "total")).type).toBe("number");
    expect(edit.definition.pages[0].validations![0].item).toBe("total");
  });

  it("refuses a rename to a name in use, at the name field", () => {
    const d = app();
    const edit = submit(d, ref("item", "amount"), "general", { name: "description" });
    expect(edit).toMatchObject({ ok: false, message: "An item named description is already on this page." });
    expect(!edit.ok && edit.issues).toEqual([{ kind: "inspector", path: "name", message: "An item named description is already on this page." }]);
    const bad = submit(d, ref("item", "amount"), "general", { name: "Total Amount" });
    expect(bad).toMatchObject({ ok: false });
    expect(!bad.ok && bad.issues![0].path).toBe("name");
  });

  it("cannot produce a component the schema refuses, whatever is sent", () => {
    const nasty = ["", " ", "0", "-1", "1.5", "4", "1001", "abc", "ABC", "a b", "true", "null", "<b>x</b>", "x".repeat(4001), "open|Open", "is_null"];
    let saved = 0;
    for (const r of COMPONENTS) {
      const d = app();
      const fields = inspectorFields(d, d.pages[0], r).filter((f) => f.editor.kind !== "readonly");
      for (const field of fields) {
        for (const value of nasty) {
          const edit = submit(d, r, field.tab, { [field.name]: value });
          if (!edit.ok) {
            expect(edit.issues?.length ?? 0, `${r.id}.${field.name}=${value.slice(0, 20)}`).toBeGreaterThan(0);
            continue;
          }
          saved++;
          const value2 = findComponent(edit.definition.pages[0], edit.select ?? r)!.value;
          expect(conformsToShape(SHAPE[r.kind], value2, `${r.id}`), `${r.id}.${field.name}=${value.slice(0, 20)}`).toEqual([]);
        }
      }
    }
    expect(saved).toBeGreaterThan(50);
  });
});

describe("values", () => {
  it("parse by spec", () => {
    expect(parseValue({ type: "integer", required: false, minimum: 1 }, "N", " 3 ")).toEqual({ ok: true, value: 3 });
    expect(parseValue({ type: "scalar", required: false, types: ["string", "number", "boolean", "null"] }, "D", "null")).toEqual({ ok: true, value: null });
    expect(parseValue({ type: "scalar", required: false, types: ["string", "number"] }, "V", "true")).toEqual({ ok: true, value: "true" });
    expect(parseValue({ type: "scalar", required: false, types: ["number"] }, "V", "x")).toMatchObject({ ok: false });
    expect(parseValue({ type: "boolean", required: false, default: false }, "B", "on")).toEqual({ ok: true, value: true });
    expect(parseValue({ type: "boolean", required: false }, "B", "")).toEqual({ ok: true, value: undefined });
  });
});

describe("issues per field", () => {
  it("maps the server's pointers and the inspector's names to fields", () => {
    const d = app();
    const r = ref("item", "status");
    const pointer = componentPointer(d, "request_form", r);
    expect(pointer).toBe("/pages/0/regions/0/items/2");
    expect(componentPointer(d, "request_form", ref("validation", "amount_range"))).toBe("/pages/0/validations/1");
    expect(componentPointer(d, "request_form", ref("button", "BACK"))).toBe("/pages/0/regions/0/buttons/1");
    expect(componentPointer(d, "request_form", ref("item", "ghost"))).toBeUndefined();
    const fields = inspectorFields(d, d.pages[0], r);
    const { fields: byField, other } = issuesByInspectorField(
      [
        { kind: "schema", path: `${pointer}/lov/static/0/label`, message: "Too long." },
        { kind: "semantic", path: `${pointer}/authorization/roles/1`, message: "Unknown role." },
        { kind: "inspector", path: "label", message: "Required." },
        { kind: "semantic", path: "/pages/0/regions/0/items/0/label", message: "Elsewhere." },
      ],
      fields,
      pointer,
    );
    expect(byField).toEqual({ "lov.static": "Too long.", "authorization.roles": "Unknown role.", label: "Required." });
    expect(other.map((i) => i.message)).toEqual(["Elsewhere."]);
  });

  it("also maps the named paths of cross-reference checks (#129)", () => {
    const d = app();
    const region = ref("region", "header");
    const paths = componentIssuePaths(d, "request_form", region);
    expect(paths).toEqual(["/pages/0/regions/0", "/pages/0/regions[header]"]);
    expect(componentIssuePaths(d, "request_form", ref("item", "amount"))).toEqual([
      "/pages/0/regions/0/items/1",
      "/pages/0/regions[header]/items[amount]",
    ]);
    expect(componentIssuePaths(d, "request_form", ref("validation", "amount_range"))).toEqual(["/pages/0/validations/1"]);
    expect(componentIssuePaths(d, "request_form", ref("item", "ghost"))).toEqual([]);
    const { fields: byField, other } = issuesByInspectorField(
      [
        { kind: "semantic", path: "/pages/0/regions[header]/source/order_by/0/column", message: "Not a listed column." },
        { kind: "semantic", path: "/pages/0/regions[other]/source/order_by/0/column", message: "Elsewhere." },
      ],
      inspectorFields(d, d.pages[0], region),
      paths,
    );
    expect(byField).toEqual({ "source.order_by": "Not a listed column." });
    expect(other.map((i) => i.message)).toEqual(["Elsewhere."]);
  });
});

describe("row editors (#131)", () => {
  const discovery = {
    tables: { primary: ["purchase_request", "departments"] },
    columns: {
      "primary/purchase_request": ["id", "description", "amount", "status", "department"],
      "primary/departments": ["code", "name"],
    },
  };

  /** Sends `changes` over the stored values of `tab`, as the inspector's form would. */
  const send = (d: Definition, r: ComponentRef, tab: InspectorTab, changes: Record<string, string | undefined>) => {
    const values: Record<string, string> = {};
    for (const f of inspectorFields(d, d.pages[0], r, discovery)) if (f.tab === tab) Object.assign(values, formEntries(f));
    for (const [k, v] of Object.entries(changes)) {
      if (v === undefined) delete values[k];
      else values[k] = v;
    }
    return setProperties(d, "request_form", r, tab, (n) => values[n], discovery);
  };
  const region = (d: Definition, id: string) => d.pages[0].regions!.find((x) => x.id === id)!;

  describe("report sort", () => {
    it("offers the region's own columns and saves a sort", () => {
      const d = app();
      const sort = inspectorFields(d, d.pages[0], ref("region", "list"), discovery).find((f) => f.name === "source.order_by")!;
      expect(sort).toMatchObject({ tab: "source", editor: { kind: "sort", columns: ["id", "description", "amount", "status", "department"] } });
      const edit = ok(
        send(d, ref("region", "list"), "source", {
          "f.source.order_by.0.column": "amount",
          "f.source.order_by.0.direction": "desc",
          "f.source.order_by.1.column": "id",
          "f.source.order_by.1.direction": "asc",
          "f.source.order_by.2.column": "",
          "f.source.order_by.2.direction": "asc",
        }),
      );
      expect(region(edit.definition, "list").source).toMatchObject({ order_by: [{ column: "amount", direction: "desc" }, { column: "id" }] });
      // Columns chosen for the region narrow the choice.
      const narrowed = app();
      (region(narrowed, "list").source as { columns?: string[] }).columns = ["id", "status"];
      const own = inspectorFields(narrowed, narrowed.pages[0], ref("region", "list"), discovery).find((f) => f.name === "source.order_by")!;
      expect(own.editor).toEqual({ kind: "sort", columns: ["id", "status"] });
    });

    it("clears the sort when every row is empty, and keeps an unchanged one as it was", () => {
      const d = app();
      (region(d, "list").source as { order_by?: unknown }).order_by = [{ column: "id", direction: "asc" }];
      expect(ok(send(d, ref("region", "list"), "source", {})).definition).toEqual(d);
      const cleared = ok(send(d, ref("region", "list"), "source", { "f.source.order_by.0.column": "" }));
      expect(region(cleared.definition, "list").source).not.toHaveProperty("order_by");
    });

    it("refuses a column the region does not have, twice, or a bad direction", () => {
      const d = app();
      const field = (changes: Record<string, string>) => send(d, ref("region", "list"), "source", changes);
      expect(field({ "f.source.order_by.0.column": "salary" })).toMatchObject({ ok: false, message: "Sort 1: choose one of the region's columns." });
      expect(
        field({ "f.source.order_by.0.column": "id", "f.source.order_by.1.column": "id", "f.source.order_by.1.direction": "asc" }),
      ).toMatchObject({ ok: false, message: "Sort lists id twice." });
      expect(field({ "f.source.order_by.0.column": "id", "f.source.order_by.0.direction": "sideways" })).toMatchObject({ ok: false });
      expect(field({ "f.source.order_by.0.column": "id; drop table x" })).toMatchObject({ ok: false });
      const refused = field({ "f.source.order_by.0.column": "salary" });
      expect(!refused.ok && refused.issues).toEqual([{ kind: "inspector", path: "source.order_by", message: "Sort 1: choose one of the region's columns." }]);
    });
  });

  describe("query builder source", () => {
    const withBuilder = (): Definition => {
      const d = app();
      region(d, "list").source = {
        datasource: "primary",
        query: { type: "query_builder", source: { table: "purchase_request" }, select: ["id", "description"] },
      };
      return d;
    };

    it("edits the table, columns, filters and sort from the table discovery", () => {
      const d = withBuilder();
      expect(discoveryNeeds(d.pages[0], ref("region", "list"))).toEqual({
        datasources: ["primary"],
        tables: [{ datasource: "primary", table: "purchase_request", schema: undefined }],
      });
      const fields = Object.fromEntries(inspectorFields(d, d.pages[0], ref("region", "list"), discovery).map((f) => [f.name, f]));
      expect(fields["source.query.source.table"].editor).toMatchObject({ kind: "select" });
      expect(fields["source.query.select"].editor).toEqual({ kind: "columns", columns: ["id", "description", "amount", "status", "department"] });
      expect(fields["source.query.filters"].editor).toMatchObject({ kind: "filters", binds: expect.arrayContaining([{ value: "P10_AMOUNT", label: "Amount (P10_AMOUNT)" }]) });
      expect(fields["source.order_by"].editor).toEqual({ kind: "sort", columns: ["id", "description"] });

      const edit = ok(
        send(d, ref("region", "list"), "source", {
          "f.source.query.select.1": undefined,
          "f.source.query.select.2": "amount",
          "f.source.query.filters.0.column": "status",
          "f.source.query.filters.0.operator": "equals",
          "f.source.query.filters.0.bind": "P10_STATUS",
          "f.source.query.filters.0.value": "",
          "f.source.query.filters.1.column": "amount",
          "f.source.query.filters.1.operator": "greater_than",
          "f.source.query.filters.1.bind": "",
          "f.source.query.filters.1.value": "100",
          "f.source.query.filters.2.column": "department",
          "f.source.query.filters.2.operator": "is_not_null",
          "f.source.query.filters.2.bind": "",
          "f.source.query.filters.2.value": "",
          "f.source.order_by.0.column": "amount",
          "f.source.order_by.0.direction": "desc",
        }),
      );
      expect(region(edit.definition, "list").source).toEqual({
        datasource: "primary",
        query: {
          type: "query_builder",
          source: { table: "purchase_request" },
          select: ["id", "amount"],
          filters: [
            { column: "status", operator: "equals", bind: "P10_STATUS" },
            { column: "amount", operator: "greater_than", value: 100 },
            { column: "department", operator: "is_not_null" },
          ],
        },
        order_by: [{ column: "amount", direction: "desc" }],
      });
    });

    it("re-saves an unchanged query builder source unchanged", () => {
      const d = withBuilder();
      const q = (region(d, "list").source as { query: { filters?: unknown[] } }).query;
      q.filters = [{ column: "status", operator: "equals", value: "007" }];
      expect(ok(send(d, ref("region", "list"), "source", {})).definition).toEqual(d);
    });

    it("refuses filters that are not complete, or compare with two things or an unknown item", () => {
      const d = withBuilder();
      const filter = (row: Record<string, string>) =>
        send(d, ref("region", "list"), "source", Object.fromEntries(Object.entries(row).map(([k, v]) => [`f.source.query.filters.0.${k}`, v])));
      const base = { column: "status", operator: "equals", bind: "", value: "" };
      expect(filter({ ...base, bind: "P10_STATUS", value: "open" })).toMatchObject({ ok: false, message: "Filter 1: compare with a page item or a value, not both." });
      expect(filter(base)).toMatchObject({ ok: false, message: "Filter 1: compare with a page item or a value." });
      expect(filter({ ...base, operator: "is_null", value: "x" })).toMatchObject({ ok: false });
      expect(filter({ ...base, bind: "P20_DEPARTMENT" })).toMatchObject({ ok: false, message: "Filter 1: choose an item of this page." });
      expect(filter({ ...base, column: "salary", value: "1" })).toMatchObject({ ok: false, message: "Filter 1: choose a column of the table." });
      expect(filter({ ...base, operator: "like", value: "1" })).toMatchObject({ ok: false, message: "Filter 1: choose a condition." });
      expect(filter({ ...base, column: "", value: "1" })).toMatchObject({ ok: false, message: "Filter 1: choose a column." });
    });
  });

  describe("dynamic action steps", () => {
    const steps = (d: Definition) => d.pages[0].actions![0].execute;
    const rowsOf = (list: [string, string, string][]) =>
      Object.fromEntries(
        list.flatMap(([type, target, value], i) => [
          [`f.execute.${i}.type`, type],
          [`f.execute.${i}.target`, target],
          [`f.execute.${i}.value`, value],
          [`f.execute.${i}.from`, String(i)],
        ]),
      );

    it("adds, edits, moves and removes steps of the kinds the event allows", () => {
      const d = app();
      const added = ok(
        send(d, ref("action", "on_change"), "advanced", rowsOf([["alert", "", "Big."], ["show", "list", ""], ["set_value", "status", "2"]])),
      );
      expect(steps(added.definition)).toEqual([
        { type: "alert", value: "Big." },
        { type: "show", target: "list" },
        { type: "set_value", target: "status", value: 2 },
      ]);
      const moved = ok(send(added.definition, ref("action", "on_change"), "advanced", { "f.execute.op": "up:2" }));
      expect(steps(moved.definition).map((s) => s.type)).toEqual(["alert", "set_value", "show"]);
      const removed = ok(send(moved.definition, ref("action", "on_change"), "advanced", { "f.execute.op": "remove:0" }));
      expect(steps(removed.definition).map((s) => s.type)).toEqual(["set_value", "show"]);
      // An unchanged list saves unchanged.
      expect(ok(send(removed.definition, ref("action", "on_change"), "advanced", {})).definition).toEqual(removed.definition);
    });

    it("keeps a plugin step as it is", () => {
      const d = app();
      d.pages[0].actions!.push({
        id: "notify",
        event: "submit",
        execute: [
          { type: "plugin", plugin: "example.notify", action: "send_whatsapp", inputs: { to: { bind: "P10_DESCRIPTION" } } },
          { type: "set_value", target: "status", value: "open" },
        ],
      });
      const r = ref("action", "notify");
      const editor = inspectorFields(d, d.pages[0], r).find((f) => f.name === "execute")!.editor;
      expect(editor).toMatchObject({ kind: "steps", types: ["set_value"] });
      const edit = ok(send(d, r, "advanced", { "f.execute.op": "down:0" }));
      expect(edit.definition.pages[0].actions![1].execute).toEqual([
        { type: "set_value", target: "status", value: "open" },
        { type: "plugin", plugin: "example.notify", action: "send_whatsapp", inputs: { to: { bind: "P10_DESCRIPTION" } } },
      ]);
      // A plugin step cannot be made up in the form.
      expect(send(d, r, "advanced", { "f.execute.0.from": "1" })).toMatchObject({ ok: false });
    });

    it("refuses steps the server would refuse, at the steps field", () => {
      const d = app();
      const step = (row: [string, string, string]) => send(d, ref("action", "on_change"), "advanced", rowsOf([row]));
      expect(step(["navigate", "home", ""])).toMatchObject({
        ok: false,
        message: "Step 1: a change action cannot run navigate; allowed: show, hide, enable, disable, set_value, alert.",
      });
      expect(step(["set_value", "list", "1"])).toMatchObject({ ok: false, message: "Step 1: set value targets an item; list is not one." });
      expect(step(["show", "", ""])).toMatchObject({ ok: false, message: "Step 1: show needs a target." });
      expect(step(["alert", "", ""])).toMatchObject({ ok: false, message: "Step 1: an alert needs its message as the value." });
      expect(step(["alert", "amount", "x"])).toMatchObject({ ok: false, message: "Step 1: alert takes no target." });
      expect(step(["hide", "amount", "x"])).toMatchObject({ ok: false, message: "Step 1: hide takes no value." });
      expect(step(["script", "", "alert(1)"])).toMatchObject({ ok: false });
      const last = send(d, ref("action", "on_change"), "advanced", { "f.execute.op": "remove:0" });
      expect(last).toMatchObject({ ok: false, message: "A dynamic action needs at least one step; remove the action instead." });
      expect(!last.ok && last.issues![0].path).toBe("execute");
    });

    it("checks the button a click's submit step names", () => {
      const d = app();
      d.pages[0].actions!.push({ id: "go", event: "click", target: "list", execute: [{ type: "alert", value: "Hi" }] });
      const r = ref("action", "go");
      const edit = ok(send(d, r, "advanced", rowsOf([["submit", "", "SAVE"], ["navigate", "home", ""]])));
      expect(edit.definition.pages[0].actions![1].execute).toEqual([{ type: "submit", value: "SAVE" }, { type: "navigate", target: "home" }]);
      expect(send(d, r, "advanced", rowsOf([["submit", "", "BACK"]]))).toMatchObject({ ok: false });
    });
  });
});
