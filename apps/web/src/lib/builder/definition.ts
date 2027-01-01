/**
 * Pure edits of an application definition for the Builder (E08-002, E08-003).
 *
 * Every function takes a definition and returns a new one (or a refusal with a message); none
 * of them talks to the server. The Builder saves the result as the draft, and the Rust server
 * validates it again, so these functions only have to produce documents that are *likely*
 * valid and explain refusals the server would make in Builder terms.
 */

import type { Page, Region, RustAPEXApplicationDefinition as Definition } from "../metadata.generated";

export type { Definition };

export type PageType = NonNullable<Page["type"]>;
export type NavigationType = NonNullable<NonNullable<Definition["application"]["navigation"]>["type"]>;
export type NavigationItem = NonNullable<NonNullable<Definition["application"]["navigation"]>["items"]>[number];

export const PAGE_TYPES: readonly PageType[] = [
  "blank",
  "landing",
  "report",
  "form",
  "detail",
  "dashboard",
  "wizard",
  "modal",
];
export const NAVIGATION_TYPES: readonly NavigationType[] = ["side_menu", "top_menu", "none"];

/** Outcome of an edit: the new definition, or why the edit is refused. */
export type Edit = { ok: true; definition: Definition; message: string } | { ok: false; message: string };

const IDENTIFIER = /^[a-z][a-z0-9_]*$/;
const PATH = /^\/(?:[a-z0-9]+(?:-[a-z0-9]+)*(?:\/[a-z0-9]+(?:-[a-z0-9]+)*)*)?$/;
const MAX_IDENTIFIER = 63;

function clone<T>(value: T): T {
  return structuredClone(value);
}

/** `Purchase Requests!` → `purchase-requests` (empty when nothing usable is left). */
export function slugify(text: string): string {
  return text
    .normalize("NFKD")
    .replace(/[̀-ͯ]/g, "")
    .toLowerCase()
    .replace(/[^a-z0-9]+/g, "-")
    .replace(/^[^a-z]+/, "")
    .replace(/-+$/, "")
    .slice(0, MAX_IDENTIFIER)
    .replace(/-+$/, "");
}

/** `Purchase Requests` → `purchase_requests`; `prefix` is used when the text starts with no letter. */
export function identifierFrom(text: string, prefix = "page"): string {
  const base = slugify(text).replace(/-/g, "_");
  const id = base.length > 0 ? base : prefix;
  return id.slice(0, MAX_IDENTIFIER);
}

/** `identifierFrom(text)` made unique against `taken` with a numeric suffix. */
export function uniqueIdentifier(text: string, taken: Set<string>, prefix = "page"): string {
  const base = identifierFrom(text, prefix);
  if (!taken.has(base)) return base;
  for (let n = 2; ; n++) {
    const suffix = `_${n}`;
    const candidate = `${base.slice(0, MAX_IDENTIFIER - suffix.length)}${suffix}`;
    if (!taken.has(candidate)) return candidate;
  }
}

function allRegions(regions: Region[] | undefined): Region[] {
  return (regions ?? []).flatMap((r) => [r, ...allRegions(r.regions)]);
}

/** Every region id in the application (region ids are unique across the whole application). */
export function regionIds(definition: Definition): Set<string> {
  return new Set(definition.pages.flatMap((p) => allRegions(p.regions).map((r) => r.id)));
}

/** The next free page number after the highest one in use (APEX style: 1, 2, 3 …). */
export function nextPageNumber(definition: Definition): number {
  return Math.min(99999, Math.max(0, ...definition.pages.map((p) => p.page_number)) + 1);
}

// --- new application (E08-002) ----------------------------------------------------------

export interface NewApplicationInput {
  name: string;
  slug: string;
  id: string;
  description?: string;
  theme?: string;
  timezone?: string;
  locale?: string;
  authentication: boolean;
}

/**
 * The first draft (r1) of a new application: the settings given, a side menu and one home
 * page with a welcome region. Validation is left to the server, which reports problems with
 * paths such as `/application/slug`.
 */
export function newApplication(input: NewApplicationInput): Definition {
  const settings: NonNullable<Definition["application"]["settings"]> = {};
  if (input.theme) settings.theme = input.theme;
  if (input.timezone) settings.timezone = input.timezone;
  if (input.locale) settings.locale = input.locale;
  return {
    schema_version: "1.11",
    application: {
      id: input.id,
      name: input.name,
      slug: input.slug,
      version: "0.1.0",
      ...(input.description ? { description: input.description } : {}),
      home_page: "home",
      ...(Object.keys(settings).length > 0 ? { settings } : {}),
      security: { authentication: input.authentication },
      navigation: { type: "side_menu", items: [{ label: "Home", page: "home" }] },
    },
    pages: [
      {
        id: "home",
        page_number: 1,
        name: "Home",
        path: "/",
        type: "landing",
        regions: [{ id: "home_welcome", type: "region", title: input.name || "Home" }],
      },
    ],
  };
}

/** Suggested slug and application id for an application name (`Purchase Request` → `purchase-request`, `app_purchase_request`). */
export function suggestIdentity(name: string): { slug: string; id: string } {
  const slug = slugify(name);
  return { slug, id: slug ? `app_${slug.replace(/-/g, "_")}`.slice(0, MAX_IDENTIFIER) : "" };
}

// --- pages (E08-003) --------------------------------------------------------------------

export interface PageInput {
  name: string;
  page_number: number;
  path: string;
  type: PageType;
}

function checkPageInput(definition: Definition, input: PageInput, exceptId?: string): string | null {
  if (input.name.trim().length === 0) return "Give the page a name.";
  if (!Number.isInteger(input.page_number) || input.page_number < 1 || input.page_number > 99999) {
    return "The page number must be a whole number from 1 to 99999.";
  }
  if (!PATH.test(input.path)) {
    return "The path must start with / and use lowercase letters, digits and single hyphens, e.g. /purchase-requests.";
  }
  if (!PAGE_TYPES.includes(input.type)) return "Pick a page type from the list.";
  const others = definition.pages.filter((p) => p.id !== exceptId);
  const sameNumber = others.find((p) => p.page_number === input.page_number);
  if (sameNumber) return `Page number ${input.page_number} is already used by “${sameNumber.name}”.`;
  const samePath = others.find((p) => p.path === input.path);
  if (samePath) return `The path ${input.path} is already used by “${samePath.name}”.`;
  return null;
}

function findPage(definition: Definition, pageId: string): Page | undefined {
  return definition.pages.find((p) => p.id === pageId);
}

/** Adds a page with a starter region, optionally with a navigation entry. */
export function addPage(definition: Definition, input: PageInput, addToNavigation: boolean): Edit {
  const problem = checkPageInput(definition, input);
  if (problem) return { ok: false, message: problem };
  const next = clone(definition);
  const id = uniqueIdentifier(input.name, new Set(next.pages.map((p) => p.id)));
  const regionId = uniqueIdentifier(`${id}_content`, regionIds(next), "region");
  next.pages.push({
    id,
    page_number: input.page_number,
    name: input.name.trim(),
    path: input.path,
    type: input.type,
    regions: [{ id: regionId, type: "region", title: input.name.trim() }],
  });
  if (addToNavigation) appendNavigation(next, { label: input.name.trim(), page: id });
  return { ok: true, definition: next, message: `Page ${input.page_number} “${input.name.trim()}” added.` };
}

/**
 * Changes a page's name, number, path or type. A new page number renames its items
 * (`P2_AMOUNT` → `P5_AMOUNT`), so bind variables in the page's query sources follow.
 */
export function updatePage(definition: Definition, pageId: string, input: PageInput): Edit {
  const current = findPage(definition, pageId);
  if (!current) return { ok: false, message: "That page no longer exists. Reload the Builder." };
  const problem = checkPageInput(definition, input, pageId);
  if (problem) return { ok: false, message: problem };
  const next = clone(definition);
  const page = findPage(next, pageId);
  if (!page) return { ok: false, message: "That page no longer exists. Reload the Builder." };
  if (page.page_number !== input.page_number) rebindPage(page, page.page_number, input.page_number);
  page.name = input.name.trim();
  page.page_number = input.page_number;
  page.path = input.path;
  page.type = input.type;
  return { ok: true, definition: next, message: `Page ${input.page_number} “${page.name}” saved.` };
}

/**
 * Copies a page under a new id, number, path and name. Region ids get a new unique id (they
 * are unique across the application) and references to them inside the copy follow; item
 * names stay, their qualified names follow the new page number.
 */
export function duplicatePage(definition: Definition, pageId: string, input: PageInput): Edit {
  const source = findPage(definition, pageId);
  if (!source) return { ok: false, message: "That page no longer exists. Reload the Builder." };
  const problem = checkPageInput(definition, input);
  if (problem) return { ok: false, message: problem };
  const next = clone(definition);
  const copy = clone(source);
  copy.id = uniqueIdentifier(input.name, new Set(next.pages.map((p) => p.id)));
  copy.name = input.name.trim();
  copy.path = input.path;
  copy.type = input.type;
  const taken = regionIds(next);
  const renamed = new Map<string, string>();
  for (const region of allRegions(copy.regions)) {
    const id = uniqueIdentifier(`${copy.id}_${region.id}`, taken, "region");
    taken.add(id);
    renamed.set(region.id, id);
    region.id = id;
  }
  for (const action of copy.actions ?? []) {
    if (action.target && renamed.has(action.target)) action.target = renamed.get(action.target);
    for (const step of action.execute) {
      if (step.target && renamed.has(step.target)) step.target = renamed.get(step.target);
    }
  }
  rebindPage(copy, source.page_number, input.page_number);
  copy.page_number = input.page_number;
  next.pages.push(copy);
  return {
    ok: true,
    definition: next,
    message: `Page ${source.page_number} copied to page ${input.page_number} “${copy.name}”.`,
  };
}

/** Where a page is referenced from: navigation, home page, row links and buttons of other pages. */
export function pageReferences(definition: Definition, pageId: string): string[] {
  const out: string[] = [];
  for (const page of definition.pages) {
    if (page.id === pageId) continue;
    for (const region of allRegions(page.regions)) {
      if (region.row_link?.page === pageId) {
        out.push(`row link of region “${region.title ?? region.id}” on page ${page.page_number}`);
      }
      for (const button of region.buttons ?? []) {
        if (button.target_page === pageId) {
          out.push(`button “${button.label ?? button.name}” on page ${page.page_number}`);
        }
      }
    }
  }
  return out;
}

/**
 * Deletes a page and its navigation entries. Refused for the last page and for a page that
 * row links or buttons of other pages open, which the server would reject as dangling.
 */
export function deletePage(definition: Definition, pageId: string): Edit {
  const page = findPage(definition, pageId);
  if (!page) return { ok: false, message: "That page no longer exists. Reload the Builder." };
  if (definition.pages.length === 1) return { ok: false, message: "An application needs at least one page." };
  const refs = pageReferences(definition, pageId);
  if (refs.length > 0) {
    return { ok: false, message: `Page ${page.page_number} is still opened by the ${refs.join(", ")}. Change those first.` };
  }
  const next = clone(definition);
  next.pages = next.pages.filter((p) => p.id !== pageId) as Definition["pages"];
  const nav = next.application.navigation;
  if (nav?.items) nav.items = nav.items.filter((i) => i.page !== pageId);
  if (next.application.home_page === pageId) delete next.application.home_page;
  return { ok: true, definition: next, message: `Page ${page.page_number} “${page.name}” deleted.` };
}

/** Makes a page the one opened at the application root. */
export function setHomePage(definition: Definition, pageId: string): Edit {
  const page = findPage(definition, pageId);
  if (!page) return { ok: false, message: "That page no longer exists. Reload the Builder." };
  const next = clone(definition);
  next.application.home_page = pageId;
  return { ok: true, definition: next, message: `“${page.name}” is now the home page.` };
}

/** The page opened at the application root: `home_page`, else the first page. */
export function homePageId(definition: Definition): string {
  return definition.application.home_page ?? definition.pages[0].id;
}

/** Moves `:P{from}_ITEM` binds of a page's query sources to `:P{to}_ITEM` (case-insensitive). */
function rebindPage(page: Page, from: number, to: number): void {
  if (from === to) return;
  const bind = new RegExp(`(:)P${from}_`, "gi");
  const name = new RegExp(`^(:?)P${from}_`, "i");
  for (const region of allRegions(page.regions)) {
    const source = region.source;
    if (!source || !("query" in source)) continue;
    const query = source.query;
    if (query.type === "sql") {
      query.statement = query.statement.replace(bind, `$1P${to}_`);
    } else {
      for (const filter of query.filters ?? []) {
        if (filter.bind) filter.bind = filter.bind.replace(name, `$1P${to}_`);
      }
    }
  }
}

// --- navigation (E08-003) ---------------------------------------------------------------

function appendNavigation(definition: Definition, item: NavigationItem): void {
  const nav = (definition.application.navigation ??= { type: "side_menu" });
  nav.items = [...(nav.items ?? []), item];
}

function checkNavigationItem(definition: Definition, item: NavigationItem): string | null {
  if (item.label.trim().length === 0) return "Give the menu entry a label.";
  if (!findPage(definition, item.page)) return "Pick the page the menu entry opens.";
  if (item.icon !== undefined && !IDENTIFIER.test(item.icon)) {
    return "An icon name uses lowercase letters, digits and underscores, e.g. home.";
  }
  return null;
}

export function addNavigationItem(definition: Definition, item: NavigationItem): Edit {
  const problem = checkNavigationItem(definition, item);
  if (problem) return { ok: false, message: problem };
  const next = clone(definition);
  appendNavigation(next, { ...item, label: item.label.trim() });
  return { ok: true, definition: next, message: `Menu entry “${item.label.trim()}” added.` };
}

export function updateNavigationItem(definition: Definition, index: number, item: NavigationItem): Edit {
  const items = definition.application.navigation?.items ?? [];
  if (!Number.isInteger(index) || index < 0 || index >= items.length) {
    return { ok: false, message: "That menu entry no longer exists. Reload the Builder." };
  }
  const problem = checkNavigationItem(definition, item);
  if (problem) return { ok: false, message: problem };
  const next = clone(definition);
  const nextItems = next.application.navigation?.items ?? [];
  nextItems[index] = { ...item, label: item.label.trim() };
  return { ok: true, definition: next, message: `Menu entry “${item.label.trim()}” saved.` };
}

export function removeNavigationItem(definition: Definition, index: number): Edit {
  const items = definition.application.navigation?.items ?? [];
  const item = items[index];
  if (!Number.isInteger(index) || !item) {
    return { ok: false, message: "That menu entry no longer exists. Reload the Builder." };
  }
  const next = clone(definition);
  const nav = next.application.navigation;
  if (nav) nav.items = items.filter((_, i) => i !== index);
  return { ok: true, definition: next, message: `Menu entry “${item.label}” removed.` };
}

/** Moves a menu entry up (`-1`) or down (`+1`). */
export function moveNavigationItem(definition: Definition, index: number, delta: -1 | 1): Edit {
  const items = definition.application.navigation?.items ?? [];
  const target = index + delta;
  if (!Number.isInteger(index) || !items[index] || target < 0 || target >= items.length) {
    return { ok: false, message: "That menu entry cannot move further." };
  }
  const next = clone(definition);
  const nextItems = next.application.navigation?.items ?? [];
  [nextItems[index], nextItems[target]] = [nextItems[target], nextItems[index]];
  return { ok: true, definition: next, message: `Menu entry “${items[index].label}” moved.` };
}

export function setNavigationType(definition: Definition, type: NavigationType): Edit {
  if (!NAVIGATION_TYPES.includes(type)) return { ok: false, message: "Pick a menu type from the list." };
  const next = clone(definition);
  const nav = (next.application.navigation ??= {});
  nav.type = type;
  return { ok: true, definition: next, message: "Menu type saved." };
}

// --- warnings (E08-010) -----------------------------------------------------------------

/**
 * Findings that do not stop a save or a publish but usually mean something was forgotten.
 * Errors come from the server; these are the Builder's own warnings.
 */
export function draftWarnings(definition: Definition): string[] {
  const out: string[] = [];
  const nav = definition.application.navigation;
  const menu = nav?.type !== "none";
  const reachable = new Set<string>([homePageId(definition)]);
  for (const item of nav?.items ?? []) reachable.add(item.page);
  for (const page of definition.pages) {
    for (const region of allRegions(page.regions)) {
      if (region.row_link) reachable.add(region.row_link.page);
      for (const button of region.buttons ?? []) if (button.target_page) reachable.add(button.target_page);
    }
  }
  if (menu) {
    for (const page of definition.pages) {
      if (!reachable.has(page.id)) {
        out.push(`Page ${page.page_number} “${page.name}” is not in the menu and no page links to it.`);
      }
    }
    if ((nav?.items ?? []).length === 0) out.push("The menu has no entries.");
  }
  for (const page of definition.pages) {
    if ((page.regions ?? []).length === 0) out.push(`Page ${page.page_number} “${page.name}” has no regions yet.`);
  }
  return out;
}

// --- server issues → form fields --------------------------------------------------------

export interface MetadataIssue {
  kind: string;
  path: string;
  message: string;
}

/**
 * Splits server issues into messages per form field (by path prefix, first match wins) and
 * the rest, e.g. `{"/application/slug": "slug"}` puts `/application/slug` issues on `slug`.
 */
export function issuesByField(
  issues: MetadataIssue[],
  fields: Record<string, string>,
): { fields: Record<string, string>; other: MetadataIssue[] } {
  const byField: Record<string, string> = {};
  const other: MetadataIssue[] = [];
  const prefixes = Object.keys(fields).sort((a, b) => b.length - a.length);
  for (const issue of issues) {
    const prefix = prefixes.find((p) => issue.path === p || issue.path.startsWith(`${p}/`));
    if (prefix) {
      const field = fields[prefix];
      byField[field] = byField[field] ? `${byField[field]} ${issue.message}` : issue.message;
    } else {
      other.push(issue);
    }
  }
  return { fields: byField, other };
}
