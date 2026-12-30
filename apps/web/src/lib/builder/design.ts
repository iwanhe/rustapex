/**
 * The Page Designer's model (E08-004 palette, E08-005 canvas, E08-006 component tree).
 *
 * Pure functions over a page of the application definition: the palette is built from the
 * schema's own enums, the tree mirrors the page's hierarchy, and every edit (add, move,
 * remove) returns a new definition or a refusal, like the edits in `definition.ts`. The Rust
 * server validates every saved draft again.
 */

import type { Button, DynamicAction, Item, Page, Query, Region, Validation, Workflow } from "../metadata.generated";
import { humanize, qualifiedName } from "../naming";
import { SCHEMA_ENUMS } from "../schema-enums.generated";
import { regionIds, uniqueIdentifier, type Definition, type MetadataIssue } from "./definition";

// --- component references --------------------------------------------------------------

/** The kinds of component on a page; `action` is a dynamic action. */
export type ComponentKind = "region" | "item" | "button" | "validation" | "action";
export const COMPONENT_KINDS: readonly ComponentKind[] = ["region", "item", "button", "validation", "action"];

/**
 * One component of a page: a region by id, an item by name, a button by name (both unique on
 * a page), a validation or dynamic action by id.
 */
export interface ComponentRef {
  kind: ComponentKind;
  id: string;
}

const REF_ID = /^[A-Za-z][A-Za-z0-9_]{0,62}$/;

/** `item:amount` — the form used in the Designer's URL (`?sel=`) and its forms. */
export function formatRef(ref: ComponentRef): string {
  return `${ref.kind}:${ref.id}`;
}

/** The reference in `text`, or `undefined` when it is not one. */
export function parseRef(text: string | null | undefined): ComponentRef | undefined {
  if (!text) return undefined;
  const at = text.indexOf(":");
  if (at < 0) return undefined;
  const kind = text.slice(0, at) as ComponentKind;
  const id = text.slice(at + 1);
  if (!COMPONENT_KINDS.includes(kind) || !REF_ID.test(id)) return undefined;
  return { kind, id };
}

export function sameRef(a: ComponentRef | undefined, b: ComponentRef | undefined): boolean {
  return a !== undefined && b !== undefined && a.kind === b.kind && a.id === b.id;
}

function allRegions(regions: Region[] | undefined): Region[] {
  return (regions ?? []).flatMap((r) => [r, ...allRegions(r.regions)]);
}

function pageItems(page: Page): Item[] {
  return allRegions(page.regions).flatMap((r) => r.items ?? []);
}

/** A component found on a page, with the list that holds it (for moves and removals). */
interface Located {
  ref: ComponentRef;
  label: string;
  /** The region that holds an item, a button or a child region. */
  region?: Region;
  list: unknown[];
  index: number;
}

/** `display_only` → `Display only`; `lov` → `LOV`. */
export function typeLabel(type: string): string {
  return type === "lov" ? "LOV" : humanize(type);
}

function regionLabel(region: Region): string {
  return region.title ?? humanize(region.id);
}

/** Finds `ref` on `page` (the first match). */
function locate(page: Page, ref: ComponentRef): Located | undefined {
  const inRegions = (regions: Region[], parent?: Region): Located | undefined => {
    for (const [index, region] of regions.entries()) {
      if (ref.kind === "region" && region.id === ref.id) {
        return { ref, label: regionLabel(region), region: parent, list: regions, index };
      }
      if (ref.kind === "item") {
        const i = (region.items ?? []).findIndex((item) => item.name === ref.id);
        if (i >= 0) {
          const item = region.items![i];
          return { ref, label: item.label ?? humanize(item.name), region, list: region.items!, index: i };
        }
      }
      if (ref.kind === "button") {
        const i = (region.buttons ?? []).findIndex((button) => button.name === ref.id);
        if (i >= 0) {
          const button = region.buttons![i];
          return { ref, label: button.label ?? humanize(button.name), region, list: region.buttons!, index: i };
        }
      }
      const found = inRegions(region.regions ?? [], region);
      if (found) return found;
    }
    return undefined;
  };
  if (ref.kind === "validation") {
    const list = page.validations ?? [];
    const index = list.findIndex((v) => v.id === ref.id);
    return index < 0 ? undefined : { ref, label: validationLabel(list[index]), list, index };
  }
  if (ref.kind === "action") {
    const list = page.actions ?? [];
    const index = list.findIndex((a) => a.id === ref.id);
    return index < 0 ? undefined : { ref, label: actionLabel(list[index]), list, index };
  }
  return inRegions(page.regions ?? []);
}

/** A component of a page, as stored in the definition. */
export type Component = Region | Item | Button | Validation | DynamicAction;

/** The component `ref` names on `page` (the stored object), its label and the region that holds it. */
export function findComponent(
  page: Page,
  ref: ComponentRef,
): { value: Component; label: string; region?: Region } | undefined {
  const at = locate(page, ref);
  return at ? { value: at.list[at.index] as Component, label: at.label, region: at.region } : undefined;
}

/**
 * The JSON pointer of the component `ref` names, as the server reports issues
 * (`/pages/2/regions/0/items/1`), or `undefined` when it is not on the page.
 */
export function componentPointer(definition: Definition, pageId: string, ref: ComponentRef): string | undefined {
  const pageIndex = definition.pages.findIndex((p) => p.id === pageId);
  if (pageIndex < 0) return undefined;
  const page = definition.pages[pageIndex];
  const base = `/pages/${pageIndex}`;
  if (ref.kind === "validation") {
    const i = (page.validations ?? []).findIndex((v) => v.id === ref.id);
    return i < 0 ? undefined : `${base}/validations/${i}`;
  }
  if (ref.kind === "action") {
    const i = (page.actions ?? []).findIndex((a) => a.id === ref.id);
    return i < 0 ? undefined : `${base}/actions/${i}`;
  }
  const walk = (regions: Region[], at: string): string | undefined => {
    for (const [i, region] of regions.entries()) {
      const here = `${at}/regions/${i}`;
      if (ref.kind === "region" && region.id === ref.id) return here;
      if (ref.kind === "item") {
        const j = (region.items ?? []).findIndex((item) => item.name === ref.id);
        if (j >= 0) return `${here}/items/${j}`;
      }
      if (ref.kind === "button") {
        const j = (region.buttons ?? []).findIndex((button) => button.name === ref.id);
        if (j >= 0) return `${here}/buttons/${j}`;
      }
      const found = walk(region.regions ?? [], here);
      if (found) return found;
    }
    return undefined;
  };
  return walk(page.regions ?? [], base);
}

/**
 * Every path under which the server may report issues about the component `ref` names: its
 * JSON pointer, and for regions, items and buttons the named form that cross-reference checks
 * use (`/pages/2/regions[header]/items[amount]`).
 */
export function componentIssuePaths(definition: Definition, pageId: string, ref: ComponentRef): string[] {
  const pointer = componentPointer(definition, pageId, ref);
  if (pointer === undefined) return [];
  const pageIndex = definition.pages.findIndex((p) => p.id === pageId);
  const at = locate(definition.pages[pageIndex], ref);
  const base = `/pages/${pageIndex}`;
  if (ref.kind === "region") return [pointer, `${base}/regions[${ref.id}]`];
  if ((ref.kind === "item" || ref.kind === "button") && at?.region) {
    const list = ref.kind === "item" ? "items" : "buttons";
    return [pointer, `${base}/regions[${at.region.id}]/${list}[${ref.id}]`];
  }
  return [pointer];
}

/** True when `ref` names a component of `page`. */
export function exists(page: Page, ref: ComponentRef | undefined): boolean {
  return ref !== undefined && locate(page, ref) !== undefined;
}

function validationLabel(v: Validation): string {
  return `${humanize(v.type)} on ${v.item}`;
}

function actionLabel(a: DynamicAction): string {
  return a.target ? `On ${a.event} of ${a.target}` : `On ${a.event}`;
}

// --- component tree (E08-006) -----------------------------------------------------------

export interface TreeNode {
  ref: ComponentRef;
  label: string;
  /** The component's type, or its qualified name for an item. */
  detail: string;
  children: TreeNode[];
  /** Position among the siblings of the same kind, for the move buttons. */
  index: number;
  siblings: number;
}

export interface ComponentTree {
  regions: TreeNode[];
  validations: TreeNode[];
  actions: TreeNode[];
}

/**
 * The page's components as a tree: regions (with their child regions, items and buttons),
 * then the page's validations and dynamic actions.
 */
export function componentTree(page: Page): ComponentTree {
  const regionNodes = (regions: Region[]): TreeNode[] =>
    regions.map((region, index) => ({
      ref: { kind: "region", id: region.id },
      label: regionLabel(region),
      detail: typeLabel(region.type),
      index,
      siblings: regions.length,
      children: [
        ...regionNodes(region.regions ?? []),
        ...(region.items ?? []).map((item, i, items) => ({
          ref: { kind: "item" as const, id: item.name },
          label: item.label ?? humanize(item.name),
          detail: `${qualifiedName(page, item)} · ${typeLabel(item.type)}`,
          index: i,
          siblings: items.length,
          children: [],
        })),
        ...(region.buttons ?? []).map((button, i, buttons) => ({
          ref: { kind: "button" as const, id: button.name },
          label: button.label ?? humanize(button.name),
          detail: `${humanize(button.action)} button`,
          index: i,
          siblings: buttons.length,
          children: [],
        })),
      ],
    }));
  const validations = page.validations ?? [];
  const actions = page.actions ?? [];
  return {
    regions: regionNodes(page.regions ?? []),
    validations: validations.map((v, index) => ({
      ref: { kind: "validation", id: v.id },
      label: validationLabel(v),
      detail: "Validation",
      index,
      siblings: validations.length,
      children: [],
    })),
    actions: actions.map((a, index) => ({
      ref: { kind: "action", id: a.id },
      label: actionLabel(a),
      detail: `Dynamic action · ${a.execute.length} step${a.execute.length === 1 ? "" : "s"}`,
      index,
      siblings: actions.length,
      children: [],
    })),
  };
}

// --- palette (E08-004) ------------------------------------------------------------------

export const PALETTE_CATEGORIES = ["Layout", "Data", "Items", "Actions"] as const;
export type PaletteCategory = (typeof PALETTE_CATEGORIES)[number];

/** The schema enums the palette is built from (see `schema-enums.generated.ts`). */
export interface SchemaEnums {
  region: readonly string[];
  item: readonly string[];
  button: readonly string[];
  validation: readonly string[];
  dynamic_action: readonly string[];
}

export interface PaletteEntry {
  kind: ComponentKind;
  /** The schema enum value: a region type, item type, button action, validation type or event. */
  type: string;
  label: string;
  category: PaletteCategory;
  /** Data regions need a datasource and a table (the server requires a source for them). */
  needsSource: boolean;
}

/**
 * Region types the server requires a source for (`RegionType::requires_source`). They go
 * under Data; every other region type, including one new to the schema, goes under Layout.
 */
const SOURCED_REGION_TYPES = new Set(["form", "report", "interactive_report", "editable_grid", "chart", "kpi", "cards"]);

/** Regions that hold other regions; new components can be added into them. */
const PARENT_REGION_TYPES = new Set(["container", "tabs", "modal"]);

/** Regions that hold items: forms, and static regions (a filter form, ADR-0022). */
const ITEM_REGION_TYPES = new Set(["form", "region"]);

/** Regions that take no buttons, and why (the server refuses the same). */
const NO_BUTTONS: Record<string, string> = {
  breadcrumb: "Breadcrumbs have no buttons.",
  workflow_history: "Workflow history regions have no buttons.",
  tabs: "Tabs and modal regions only hold other regions.",
  modal: "Tabs and modal regions only hold other regions.",
  chart: "This region shows data and takes no buttons.",
  kpi: "This region shows data and takes no buttons.",
  cards: "This region shows data and takes no buttons.",
};

/**
 * Every component type of the active schema, by category: region types under Layout or
 * Data, item types under Items, buttons (by action), validations and dynamic actions (by
 * event) under Actions. Nothing here lists the types themselves: a type added to the schema
 * appears after `npm run gen:types`.
 */
export function paletteEntries(enums: SchemaEnums = SCHEMA_ENUMS): PaletteEntry[] {
  return [
    ...enums.region.map((type) => ({
      kind: "region" as const,
      type,
      label: type === "region" ? "Static region" : typeLabel(type),
      category: (SOURCED_REGION_TYPES.has(type) ? "Data" : "Layout") as PaletteCategory,
      needsSource: SOURCED_REGION_TYPES.has(type),
    })),
    ...enums.item.map((type) => ({
      kind: "item" as const,
      type,
      label: typeLabel(type),
      category: "Items" as const,
      needsSource: false,
    })),
    ...enums.button.map((type) => ({
      kind: "button" as const,
      type,
      label: `${humanize(type)} button`,
      category: "Actions" as const,
      needsSource: false,
    })),
    ...enums.validation.map((type) => ({
      kind: "validation" as const,
      type,
      label: `${humanize(type)} validation`,
      category: "Actions" as const,
      needsSource: false,
    })),
    ...enums.dynamic_action.map((type) => ({
      kind: "action" as const,
      type,
      label: `Dynamic action on ${type.replace(/_/g, " ")}`,
      category: "Actions" as const,
      needsSource: false,
    })),
  ];
}

/** Where a palette entry would go given the current selection, or why it cannot be added. */
export type Placement = { ok: true; into: string } | { ok: false; reason: string };

/** The region an item or button would go into: the selected region, or the selected item's or button's region. */
function targetRegion(page: Page, selection: ComponentRef | undefined): Region | undefined {
  if (!selection) return undefined;
  const found = locate(page, selection);
  if (!found) return undefined;
  if (selection.kind === "region") return allRegions(page.regions).find((r) => r.id === selection.id);
  if (selection.kind === "item" || selection.kind === "button") return found.region;
  return undefined;
}

function sourcedForm(page: Page): Region | undefined {
  return allRegions(page.regions).find((r) => r.type === "form" && r.source !== undefined);
}

/**
 * The workflow whose subject is the table of the page's form region (E09-007): the one a
 * workflow history region on the page can show. The server checks the same on publish.
 */
export function pageWorkflow(definition: Definition, page: Page): Workflow | undefined {
  const source = sourcedForm(page)?.source;
  if (!source || !("table" in source)) return undefined;
  return (definition.workflows ?? []).find(
    (w) =>
      w.subject.datasource === source.datasource &&
      w.subject.table === source.table &&
      (w.subject.schema ?? null) === (source.schema ?? null),
  );
}

export function placement(
  definition: Definition,
  page: Page,
  entry: Pick<PaletteEntry, "kind" | "type">,
  selection: ComponentRef | undefined,
): Placement {
  const region = targetRegion(page, selection);
  switch (entry.kind) {
    case "region": {
      if (SOURCED_REGION_TYPES.has(entry.type) && Object.keys(definition.datasources ?? {}).length === 0) {
        return { ok: false, reason: "Needs a datasource, and the application has none." };
      }
      if (entry.type === "form" && sourcedForm(page)) {
        return { ok: false, reason: "The page already has a form region with a source." };
      }
      if (entry.type === "workflow_history" && !pageWorkflow(definition, page)) {
        return { ok: false, reason: "Needs a form region on the table of one of the application's workflows." };
      }
      const parent = region?.type === "container" && selection?.kind === "region" ? region : undefined;
      return { ok: true, into: parent ? `into “${regionLabel(parent)}”` : "at the end of the page" };
    }
    case "item":
      if (!region) return { ok: false, reason: "Select a form region first." };
      if (!ITEM_REGION_TYPES.has(region.type)) return { ok: false, reason: "Items go into form or static regions." };
      return { ok: true, into: `into “${regionLabel(region)}”` };
    case "button":
      if (!region) return { ok: false, reason: "Select a region first." };
      if (NO_BUTTONS[region.type]) return { ok: false, reason: NO_BUTTONS[region.type] };
      return { ok: true, into: `into “${regionLabel(region)}”` };
    case "validation":
      if (selection?.kind !== "item" || !exists(page, selection)) return { ok: false, reason: "Select an item first." };
      return { ok: true, into: `for ${selection.id}` };
    case "action":
      return { ok: true, into: "on the page" };
  }
}

// --- edits ------------------------------------------------------------------------------

/** Outcome of a Designer edit: like `Edit`, plus the component to select afterwards. */
export type DesignEdit =
  | { ok: true; definition: Definition; message: string; select?: ComponentRef }
  | { ok: false; message: string; issues?: MetadataIssue[] };

export interface AddInput {
  kind: ComponentKind;
  type: string;
  selection?: ComponentRef;
  /** For data regions. */
  datasource?: string;
  table?: string;
}

const COLUMN_NAME = /^[a-z_][a-z0-9_]{0,62}$/;

function withPage(definition: Definition, pageId: string): { next: Definition; page: Page } | undefined {
  const next = structuredClone(definition);
  const page = next.pages.find((p) => p.id === pageId);
  return page ? { next, page } : undefined;
}

function enumFor(kind: ComponentKind): readonly string[] {
  return kind === "action" ? SCHEMA_ENUMS.dynamic_action : SCHEMA_ENUMS[kind];
}

/** Defaults that make a new validation of `type` valid (a value where the type needs one). */
function validationDefaults(type: Validation["type"]): Partial<Validation> {
  switch (type) {
    case "min_length":
      return { value: 1 };
    case "max_length":
      return { value: 255 };
    case "greater_than":
      return { value: 0 };
    case "less_than":
      return { value: 100 };
    case "range":
      return { min: 0, max: 100 };
    case "pattern":
      return { value: ".+" };
    default:
      return {};
  }
}

const BUTTON_STYLES: Partial<Record<Button["action"], Button["style"]>> = {
  save: "primary",
  submit: "primary",
  delete: "danger",
};

/**
 * Adds a component of the palette entry's type to the page, where `placement` says, with
 * defaults that pass validation: unique ids and names, a title or label, and the values a
 * type requires. The new component is selected.
 */
export function addComponent(definition: Definition, pageId: string, input: AddInput): DesignEdit {
  if (!(enumFor(input.kind) as readonly string[]).includes(input.type)) {
    return { ok: false, message: `“${input.type}” is not a ${input.kind} type of this schema.` };
  }
  const found = withPage(definition, pageId);
  if (!found) return { ok: false, message: "That page no longer exists. Reload the page." };
  const { next, page } = found;
  const where = placement(next, page, input, input.selection);
  if (!where.ok) return { ok: false, message: where.reason };
  const region = targetRegion(page, input.selection);

  switch (input.kind) {
    case "region": {
      const type = input.type as Region["type"];
      const id = uniqueIdentifier(type, regionIds(next), "region");
      const added: Region = { id, type };
      if (type !== "breadcrumb") added.title = type === "region" ? "New region" : humanize(type);
      if (type === "alert") added.text = "Alert text.";
      if (type === "workflow_history") {
        const workflow = pageWorkflow(next, page);
        if (!workflow) return { ok: false, message: "Needs a form region on the table of one of the application's workflows." };
        added.workflow = workflow.id;
        added.title = "Approval history";
      }
      if (SOURCED_REGION_TYPES.has(type)) {
        const datasource = input.datasource ?? "";
        const table = input.table ?? "";
        if (!(datasource in (next.datasources ?? {}))) return { ok: false, message: "Choose one of the application's datasources." };
        if (!COLUMN_NAME.test(table)) {
          return {
            ok: false,
            message: "The table name is lowercase letters, digits and underscores, starting with a letter or underscore.",
          };
        }
        added.source = { datasource, table };
        // Dashboards (schema 1.6) start from the table's key column; the YAML sets the rest.
        if (type === "chart") added.chart = { type: "bar", label_column: "id", value_columns: ["id"] };
        if (type === "kpi") added.kpi = { value_column: "id" };
        if (type === "cards") added.cards = { title_column: "id" };
      }
      if (type === "tabs" || type === "modal") {
        // Tabs and modals hold at least one region: a first, titled one to fill in.
        added.title = type === "tabs" ? "Tabs" : "Dialog";
        const child: Region = { id: uniqueIdentifier(`${id}_content`, new Set([...regionIds(next), id]), "region"), type: "region", text: "Content." };
        if (type === "tabs") child.title = "First tab";
        added.regions = [child];
      }
      const parent = region && PARENT_REGION_TYPES.has(region.type) && input.selection?.kind === "region" ? region : undefined;
      if (parent) parent.regions = [...(parent.regions ?? []), added];
      else page.regions = [...(page.regions ?? []), added];
      return {
        ok: true,
        definition: next,
        message: `${type === "region" ? "Static region" : `${humanize(type)} region`} “${added.title ?? id}” added ${where.into}.`,
        select: { kind: "region", id },
      };
    }
    case "item": {
      const type = input.type as Item["type"];
      const taken = new Set(pageItems(page).map((i) => i.name));
      const name = uniqueIdentifier(`new_${type}`, taken, "item");
      const item: Item = { name, type, label: typeLabel(type) };
      region!.items = [...(region!.items ?? []), item];
      return {
        ok: true,
        definition: next,
        message: `${typeLabel(type)} item ${qualifiedName(page, item)} added ${where.into}.`,
        select: { kind: "item", id: name },
      };
    }
    case "button": {
      const action = input.type as Button["action"];
      const taken = new Set(allRegions(page.regions).flatMap((r) => (r.buttons ?? []).map((b) => b.name)));
      const name = uniqueIdentifier(action, new Set([...taken].map((n) => n.toLowerCase())), "button").toUpperCase();
      const button: Button = { name, action, label: humanize(action) };
      const style = BUTTON_STYLES[action];
      if (style) button.style = style;
      if (action === "navigate") button.target_page = next.application.home_page ?? next.pages[0].id;
      region!.buttons = [...(region!.buttons ?? []), button];
      return {
        ok: true,
        definition: next,
        message: `Button ${name} added ${where.into}.`,
        select: { kind: "button", id: name },
      };
    }
    case "validation": {
      const type = input.type as Validation["type"];
      const item = input.selection!.id;
      const taken = new Set((page.validations ?? []).map((v) => v.id));
      const id = uniqueIdentifier(`${item}_${type}`, taken, "validation");
      page.validations = [...(page.validations ?? []), { id, type, item, ...validationDefaults(type) }];
      return {
        ok: true,
        definition: next,
        message: `${humanize(type)} validation added ${where.into}.`,
        select: { kind: "validation", id },
      };
    }
    case "action": {
      const event = input.type as DynamicAction["event"];
      const taken = new Set((page.actions ?? []).map((a) => a.id));
      const id = uniqueIdentifier(`on_${event}`, taken, "action");
      const target =
        event !== "load" && (input.selection?.kind === "item" || input.selection?.kind === "region") && exists(page, input.selection)
          ? input.selection.id
          : undefined;
      const action: DynamicAction = {
        id,
        event,
        ...(target ? { target } : {}),
        execute: [{ type: "alert", value: "Dynamic action ran." }],
      };
      page.actions = [...(page.actions ?? []), action];
      return {
        ok: true,
        definition: next,
        message: `Dynamic action ${id} added ${where.into}.`,
        select: { kind: "action", id },
      };
    }
  }
}

/** Moves a component one place up (-1) or down (1) among its siblings of the same kind. */
export function moveComponent(definition: Definition, pageId: string, ref: ComponentRef, delta: -1 | 1): DesignEdit {
  const found = withPage(definition, pageId);
  if (!found) return { ok: false, message: "That page no longer exists. Reload the page." };
  const at = locate(found.page, ref);
  if (!at) return { ok: false, message: "That component no longer exists. Reload the page." };
  const to = at.index + delta;
  if (to < 0 || to >= at.list.length) {
    return { ok: false, message: `“${at.label}” is already ${delta < 0 ? "first" : "last"}.` };
  }
  [at.list[at.index], at.list[to]] = [at.list[to], at.list[at.index]];
  return { ok: true, definition: found.next, message: `“${at.label}” moved ${delta < 0 ? "up" : "down"}.`, select: ref };
}

/** What still refers to the item names and region ids being removed. */
function references(page: Page, items: Set<string>, regions: Set<string>): string[] {
  const named = (id: string) => items.has(id) || regions.has(id);
  const found: string[] = [];
  for (const v of page.validations ?? []) {
    if (items.has(v.item)) found.push(`validation ${v.id}`);
  }
  for (const a of page.actions ?? []) {
    if ((a.target && named(a.target)) || a.execute.some((s) => s.type !== "navigate" && s.target && named(s.target))) {
      found.push(`dynamic action ${a.id}`);
    }
  }
  return found;
}

/**
 * Removes a component (a region with everything in it). Refused while a validation or a
 * dynamic action of the page refers to it, as the server would refuse the draft.
 */
export function removeComponent(definition: Definition, pageId: string, ref: ComponentRef): DesignEdit {
  const found = withPage(definition, pageId);
  if (!found) return { ok: false, message: "That page no longer exists. Reload the page." };
  const { next, page } = found;
  const at = locate(page, ref);
  if (!at) return { ok: false, message: "That component no longer exists. Reload the page." };
  if (ref.kind === "region" || ref.kind === "item") {
    const removed = ref.kind === "region" ? allRegions([at.list[at.index] as Region]) : [];
    const items = new Set(ref.kind === "item" ? [ref.id] : removed.flatMap((r) => (r.items ?? []).map((i) => i.name)));
    const regions = new Set(removed.map((r) => r.id));
    const users = references(page, items, regions);
    if (users.length > 0) {
      return { ok: false, message: `“${at.label}” is still used by ${users.join(", ")}. Remove or change that first.` };
    }
  }
  at.list.splice(at.index, 1);
  return { ok: true, definition: next, message: `“${at.label}” removed.` };
}

/**
 * Moves a component to the place of `target` (drag and drop on the canvas, E08-008; moves
 * between regions, #130). Within one list, dragged down it lands after the target and dragged
 * up before it. An item or button may also go to another region: onto an item or button
 * there it lands before it, onto a region at its end, as long as that region takes it by the
 * rules of `placement`. Regions, validations and dynamic actions move among their siblings
 * only. The component keeps its name, properties and value.
 */
export function moveComponentTo(definition: Definition, pageId: string, ref: ComponentRef, target: ComponentRef): DesignEdit {
  const found = withPage(definition, pageId);
  if (!found) return { ok: false, message: "That page no longer exists. Reload the page." };
  const { next, page } = found;
  const at = locate(page, ref);
  const to = locate(page, target);
  if (!at || !to) return { ok: false, message: "That component no longer exists. Reload the page." };
  if (at.list === to.list && ref.kind === target.kind) {
    if (at.index === to.index) return { ok: false, message: `“${at.label}” is already there.` };
    const [moved] = at.list.splice(at.index, 1);
    at.list.splice(to.index, 0, moved);
    return { ok: true, definition: next, message: `“${at.label}” moved.`, select: ref };
  }
  if ((ref.kind === "item" || ref.kind === "button") && (target.kind === ref.kind || target.kind === "region")) {
    const region =
      target.kind === "region" ? allRegions(page.regions).find((r) => r.id === target.id) : to.region;
    if (!region) return { ok: false, message: "That component no longer exists. Reload the page." };
    return moveInto(next, page, ref, region, target.kind === "region" ? undefined : to.index);
  }
  return { ok: false, message: `“${at.label}” can only be moved among the components next to it.` };
}

/**
 * Moves an item or button into `region`, before position `index` of its items or buttons (at
 * the end without one): the keyboard alternative to dragging it there (#130).
 */
export function moveComponentInto(
  definition: Definition,
  pageId: string,
  ref: ComponentRef,
  regionId: string,
  index?: number,
): DesignEdit {
  const found = withPage(definition, pageId);
  if (!found) return { ok: false, message: "That page no longer exists. Reload the page." };
  const region = allRegions(found.page.regions).find((r) => r.id === regionId);
  if (!region) return { ok: false, message: "That region no longer exists. Reload the page." };
  if (ref.kind !== "item" && ref.kind !== "button") {
    return { ok: false, message: "Only items and buttons move to another region." };
  }
  return moveInto(found.next, found.page, ref, region, index);
}

/** Why `ref` cannot move into `region`, or where it would go. */
function moveCheck(definition: Definition, page: Page, ref: ComponentRef, region: Region): Placement {
  const at = locate(page, ref);
  if (!at || (ref.kind !== "item" && ref.kind !== "button")) {
    return { ok: false, reason: "That component no longer exists. Reload the page." };
  }
  if (at.region === region) return { ok: false, reason: `“${at.label}” is already in “${regionLabel(region)}”.` };
  const component = at.list[at.index] as Item | Button;
  const type = ref.kind === "item" ? (component as Item).type : (component as Button).action;
  const where = placement(definition, page, { kind: ref.kind, type }, { kind: "region", id: region.id });
  if (!where.ok) return { ok: false, reason: `“${at.label}” cannot go there: ${where.reason}` };
  const item = component as Item;
  // A column of the form's record is saved by that form only.
  if (ref.kind === "item" && item.source !== undefined && !(region.type === "form" && region.source !== undefined)) {
    return {
      ok: false,
      reason: `“${at.label}” is column ${item.source} of the form's record; it can only move to a form region with a source.`,
    };
  }
  return where;
}

function moveInto(next: Definition, page: Page, ref: ComponentRef, region: Region, index?: number): DesignEdit {
  const where = moveCheck(next, page, ref, region);
  if (!where.ok) return { ok: false, message: where.reason };
  const at = locate(page, ref)!;
  const component = at.list[at.index];
  at.list.splice(at.index, 1);
  const list: unknown[] = ref.kind === "item" ? (region.items ??= []) : (region.buttons ??= []);
  list.splice(index === undefined ? list.length : Math.min(index, list.length), 0, component);
  if (at.region && at.region.items?.length === 0) delete at.region.items;
  if (at.region && at.region.buttons?.length === 0) delete at.region.buttons;
  return { ok: true, definition: next, message: `“${at.label}” moved ${where.into}.`, select: ref };
}

/** Where the selected item or button could move: the other regions that take it (#130). */
export function moveTargets(definition: Definition, page: Page, ref: ComponentRef): { id: string; label: string }[] {
  if (ref.kind !== "item" && ref.kind !== "button") return [];
  return allRegions(page.regions)
    .filter((r) => moveCheck(definition, page, ref, r).ok)
    .map((r) => ({ id: r.id, label: regionLabel(r) }));
}

/**
 * Duplicates a component right after itself and selects the copy (E08-011). A region is
 * copied with everything in it; every copied region id, item name and button name gets a
 * numeric suffix so the copy stays valid, as do the ids of a copied validation or action.
 */
export function duplicateComponent(definition: Definition, pageId: string, ref: ComponentRef): DesignEdit {
  const found = withPage(definition, pageId);
  if (!found) return { ok: false, message: "That page no longer exists. Reload the page." };
  const { next, page } = found;
  const at = locate(page, ref);
  if (!at) return { ok: false, message: "That component no longer exists. Reload the page." };
  const copy = structuredClone(at.list[at.index]) as Component;
  const items = new Set(pageItems(page).map((i) => i.name));
  const buttons = new Set(allRegions(page.regions).flatMap((r) => (r.buttons ?? []).map((b) => b.name.toLowerCase())));
  const regions = regionIds(next);
  const rename = {
    item: (item: Item) => {
      item.name = uniqueIdentifier(item.name, items, "item");
      items.add(item.name);
    },
    button: (button: Button) => {
      const name = uniqueIdentifier(button.name.toLowerCase(), buttons, "button");
      buttons.add(name);
      button.name = name.toUpperCase();
    },
    region: (region: Region) => {
      region.id = uniqueIdentifier(region.id, regions, "region");
      regions.add(region.id);
      for (const item of region.items ?? []) rename.item(item);
      for (const button of region.buttons ?? []) rename.button(button);
      for (const child of region.regions ?? []) rename.region(child);
    },
  };
  let select: ComponentRef;
  switch (ref.kind) {
    case "region": {
      const region = copy as Region;
      rename.region(region);
      select = { kind: "region", id: region.id };
      break;
    }
    case "item": {
      const item = copy as Item;
      rename.item(item);
      select = { kind: "item", id: item.name };
      break;
    }
    case "button": {
      const button = copy as Button;
      rename.button(button);
      select = { kind: "button", id: button.name };
      break;
    }
    case "validation": {
      const validation = copy as Validation;
      validation.id = uniqueIdentifier(validation.id, new Set((page.validations ?? []).map((v) => v.id)), "validation");
      select = { kind: "validation", id: validation.id };
      break;
    }
    case "action": {
      const action = copy as DynamicAction;
      action.id = uniqueIdentifier(action.id, new Set((page.actions ?? []).map((a) => a.id)), "action");
      select = { kind: "action", id: action.id };
      break;
    }
  }
  at.list.splice(at.index + 1, 0, copy);
  return { ok: true, definition: next, message: `“${at.label}” duplicated.`, select };
}

// --- rename (#130) -------------------------------------------------------------------------

/** Step types whose `target` names an item or region (not `navigate`, which names a page). */
const STEP_TARGETS_COMPONENT = new Set(["show", "hide", "enable", "disable", "set_value", "refresh", "execute_query"]);

/** Every query of the page: region sources and lists of values from a query. */
function pageQueries(page: Page): Query[] {
  const out: Query[] = [];
  for (const region of allRegions(page.regions)) {
    if (region.source && "query" in region.source) out.push(region.source.query);
    for (const item of region.items ?? []) {
      if (item.lov && "query" in item.lov) out.push(item.lov.query);
    }
  }
  return out;
}

/** `:P10_OLD` → `:P10_NEW` in SQL text, as a whole bind name and in any case. */
function renameBindInSql(sql: string, from: string, to: string): string {
  return sql.replace(new RegExp(`:${from}(?![A-Za-z0-9_$])`, "gi"), `:${to}`);
}

/**
 * Renames the component `ref` names to `to` and makes every reference on the page follow
 * (#130): for an item, validations, dynamic actions, parents of cascading lists and the bind
 * variables (`P10_NAME`) of queries and plugin steps; for a button, `submit` steps; for a
 * region, dynamic actions. Refused when another component already uses the name (region ids:
 * anywhere in the application). Works on `definition` in place; the server validates the
 * saved draft again.
 */
export function renameInPlace(definition: Definition, page: Page, ref: ComponentRef, to: string): string | undefined {
  const at = locate(page, ref);
  if (!at) return "That component no longer exists. Reload the page.";
  const from = ref.id;
  if (from === to) return undefined;
  switch (ref.kind) {
    case "item": {
      if (pageItems(page).some((i) => i.name === to)) return `An item named ${to} is already on this page.`;
      (at.list[at.index] as Item).name = to;
      for (const v of page.validations ?? []) if (v.item === from) v.item = to;
      for (const a of page.actions ?? []) {
        if (a.target === from) a.target = to;
        for (const step of a.execute) if (step.target === from && STEP_TARGETS_COMPONENT.has(step.type)) step.target = to;
      }
      for (const item of pageItems(page)) {
        if (item.lov && "parents" in item.lov) for (const p of item.lov.parents ?? []) if (p.item === from) p.item = to;
      }
      const oldBind = qualifiedName(page, { name: from });
      const newBind = qualifiedName(page, { name: to });
      const sameBind = (b: string) => b.replace(/^:/, "").toUpperCase() === oldBind;
      for (const query of pageQueries(page)) {
        if (query.type === "sql") query.statement = renameBindInSql(query.statement, oldBind, newBind);
        else for (const f of query.filters ?? []) if (f.bind && sameBind(f.bind)) f.bind = newBind;
      }
      for (const a of page.actions ?? []) {
        for (const step of a.execute) {
          for (const input of Object.values(step.inputs ?? {})) if (input.bind && sameBind(input.bind)) input.bind = newBind;
        }
      }
      return undefined;
    }
    case "button": {
      const taken = allRegions(page.regions).flatMap((r) => (r.buttons ?? []).map((b) => b.name));
      if (taken.includes(to)) return `A button named ${to} is already on this page.`;
      (at.list[at.index] as Button).name = to;
      for (const a of page.actions ?? []) for (const step of a.execute) if (step.type === "submit" && step.value === from) step.value = to;
      return undefined;
    }
    case "region": {
      if (regionIds(definition).has(to)) return `A region with id ${to} already exists in this application.`;
      (at.list[at.index] as Region).id = to;
      for (const a of page.actions ?? []) {
        if (a.target === from) a.target = to;
        for (const step of a.execute) if (step.target === from && STEP_TARGETS_COMPONENT.has(step.type)) step.target = to;
      }
      return undefined;
    }
    default:
      return "Only regions, items and buttons can be renamed.";
  }
}

// --- drop zones (E08-008) -----------------------------------------------------------------

/** What each canvas frame accepts when something is dropped on it. */
export interface DropZones {
  /** Palette entries (`item:text`) the page itself accepts: regions and dynamic actions. */
  root: string[];
  /**
   * Per component (`region:header`): the palette entries it accepts, the list it sits in, and
   * for an item or button the other regions it may be moved into (#130).
   */
  frames: Record<string, { accepts: string[]; list: string; into?: string[] }>;
}

/** Which palette entries a frame of `ref`'s kind takes; the rest go to the page or nowhere. */
const DROPS_ON: Record<ComponentKind, ComponentKind[]> = {
  region: ["region", "item", "button"],
  item: ["item", "button", "validation"],
  button: ["item", "button"],
  validation: [],
  action: [],
};

/**
 * Where palette entries can be dropped on the canvas, by the same rules as adding them with
 * the component selected (`placement`), and the sibling list of each component so the canvas
 * only offers moves within it. The server validates every saved draft again.
 */
export function dropZones(definition: Definition, page: Page, entries: PaletteEntry[] = paletteEntries()): DropZones {
  const draggable = entries.filter((e) => !e.needsSource);
  const accepts = (selection: ComponentRef | undefined, kinds: ComponentKind[]) =>
    draggable
      .filter((e) => kinds.includes(e.kind) && placement(definition, page, e, selection).ok)
      // A region dropped on a region goes into it only when it is a container.
      .filter((e) => e.kind !== "region" || selection === undefined || targetRegion(page, selection)?.type === "container")
      .map((e) => `${e.kind}:${e.type}`);
  const frames: DropZones["frames"] = {};
  const walk = (regions: Region[], parent: string) => {
    for (const region of regions) {
      const ref: ComponentRef = { kind: "region", id: region.id };
      frames[formatRef(ref)] = { accepts: accepts(ref, DROPS_ON.region), list: `regions@${parent}` };
      for (const item of region.items ?? []) {
        const r: ComponentRef = { kind: "item", id: item.name };
        const into = moveTargets(definition, page, r).map((t) => t.id);
        frames[formatRef(r)] = { accepts: accepts(r, DROPS_ON.item), list: `items@${region.id}`, ...(into.length ? { into } : {}) };
      }
      for (const button of region.buttons ?? []) {
        const r: ComponentRef = { kind: "button", id: button.name };
        const into = moveTargets(definition, page, r).map((t) => t.id);
        frames[formatRef(r)] = { accepts: accepts(r, DROPS_ON.button), list: `buttons@${region.id}`, ...(into.length ? { into } : {}) };
      }
      walk(region.regions ?? [], region.id);
    }
  };
  walk(page.regions ?? [], "page");
  return { root: accepts(undefined, ["region", "action"]), frames };
}
