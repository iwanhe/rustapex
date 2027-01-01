import { describe, expect, it } from "vitest";

import {
  addNavigationItem,
  addPage,
  deletePage,
  draftWarnings,
  duplicatePage,
  homePageId,
  identifierFrom,
  issuesByField,
  moveNavigationItem,
  newApplication,
  nextPageNumber,
  pageReferences,
  regionIds,
  removeNavigationItem,
  setHomePage,
  setNavigationType,
  slugify,
  suggestIdentity,
  uniqueIdentifier,
  updateNavigationItem,
  updatePage,
  type Definition,
  type Edit,
} from "./definition";
import { editableRevision } from "./state";

const base = () =>
  newApplication({
    name: "Asset Tracker",
    slug: "asset-tracker",
    id: "app_asset_tracker",
    theme: "default",
    timezone: "Asia/Jakarta",
    locale: "en",
    authentication: true,
  });

function ok(edit: Edit): Definition {
  if (!edit.ok) throw new Error(`edit refused: ${edit.message}`);
  return edit.definition;
}

function refused(edit: Edit): string {
  if (edit.ok) throw new Error("edit was expected to be refused");
  return edit.message;
}

const report = (name: string, page_number: number, path: string) =>
  ({ name, page_number, path, type: "report" }) as const;

describe("identifiers", () => {
  it("slugifies names", () => {
    expect(slugify("Purchase Requests!")).toBe("purchase-requests");
    expect(slugify("Ünïcödé  Café")).toBe("unicode-cafe");
    expect(slugify("2024 Budget")).toBe("budget");
    expect(slugify("!!!")).toBe("");
  });

  it("makes identifiers unique", () => {
    expect(identifierFrom("Purchase Requests")).toBe("purchase_requests");
    expect(identifierFrom("123")).toBe("page");
    expect(uniqueIdentifier("Assets", new Set(["assets", "assets_2"]))).toBe("assets_3");
    const long = "x".repeat(80);
    const id = uniqueIdentifier(long, new Set([identifierFrom(long)]));
    expect(id.length).toBeLessThanOrEqual(63);
    expect(id.endsWith("_2")).toBe(true);
  });

  it("suggests a slug and an application id from the name", () => {
    expect(suggestIdentity("Purchase Request")).toEqual({ slug: "purchase-request", id: "app_purchase_request" });
    expect(suggestIdentity("")).toEqual({ slug: "", id: "" });
  });
});

describe("newApplication", () => {
  it("builds a draft with a home page and a side menu", () => {
    const def = base();
    expect(def.schema_version).toBe("1.10");
    expect(def.application).toMatchObject({
      id: "app_asset_tracker",
      slug: "asset-tracker",
      version: "0.1.0",
      home_page: "home",
      settings: { theme: "default", timezone: "Asia/Jakarta", locale: "en" },
      security: { authentication: true },
      navigation: { type: "side_menu", items: [{ label: "Home", page: "home" }] },
    });
    expect(def.pages).toHaveLength(1);
    expect(def.pages[0]).toMatchObject({ id: "home", page_number: 1, path: "/", type: "landing" });
    expect(regionIds(def)).toEqual(new Set(["home_welcome"]));
  });

  it("leaves out empty optional settings", () => {
    const def = newApplication({ name: "X", slug: "x", id: "app_x", authentication: false });
    expect(def.application.settings).toBeUndefined();
    expect(def.application.description).toBeUndefined();
    expect(def.application.security).toEqual({ authentication: false });
  });
});

describe("pages", () => {
  it("adds a page with a starter region and a menu entry", () => {
    const def = ok(addPage(base(), report("Assets", 2, "/assets"), true));
    const page = def.pages[1];
    expect(page).toMatchObject({ id: "assets", page_number: 2, path: "/assets", type: "report" });
    expect(page.regions?.[0]).toMatchObject({ id: "assets_content", type: "region" });
    expect(def.application.navigation?.items).toContainEqual({ label: "Assets", page: "assets" });
    expect(nextPageNumber(def)).toBe(3);
  });

  it("adds a page without a menu entry when asked", () => {
    const def = ok(addPage(base(), report("Assets", 2, "/assets"), false));
    expect(def.application.navigation?.items).toHaveLength(1);
  });

  it("does not change the definition it was given", () => {
    const original = base();
    const snapshot = structuredClone(original);
    ok(addPage(original, report("Assets", 2, "/assets"), true));
    expect(original).toEqual(snapshot);
  });

  it.each([
    [report("", 2, "/a"), "Give the page a name."],
    [report("A", 0, "/a"), "whole number from 1 to 99999"],
    [report("A", 100000, "/a"), "whole number from 1 to 99999"],
    [report("A", 2.5, "/a"), "whole number from 1 to 99999"],
    [report("A", 2, "assets"), "must start with /"],
    [report("A", 2, "/Assets"), "must start with /"],
    [report("A", 2, "/a--b"), "must start with /"],
    [report("A", 1, "/a"), "Page number 1 is already used by “Home”"],
    [report("A", 2, "/"), "The path / is already used by “Home”"],
    [{ name: "A", page_number: 2, path: "/a", type: "chart" as never }, "Pick a page type"],
  ])("refuses an invalid page %#", (input, message) => {
    expect(refused(addPage(base(), input, true))).toContain(message);
  });

  it("gives a second page with the same name a new id", () => {
    let def = ok(addPage(base(), report("Assets", 2, "/assets"), false));
    def = ok(addPage(def, report("Assets", 3, "/assets-2"), false));
    expect(def.pages.map((p) => p.id)).toEqual(["home", "assets", "assets_2"]);
    expect(def.pages[2].regions?.[0].id).toBe("assets_2_content");
  });

  it("updates a page and moves its binds to the new page number", () => {
    let def = ok(addPage(base(), report("Assets", 2, "/assets"), false));
    def.pages[1].regions = [
      {
        id: "asset_list",
        type: "report",
        source: {
          datasource: "primary",
          query: { type: "sql", statement: "select * from assets where owner = :P2_OWNER and site = :p2_site" },
        },
      },
    ] as never;
    def = ok(updatePage(def, "assets", report("All Assets", 7, "/all-assets")));
    const page = def.pages[1];
    expect(page).toMatchObject({ id: "assets", name: "All Assets", page_number: 7, path: "/all-assets" });
    const source = page.regions?.[0].source as { query: { statement: string } };
    expect(source.query.statement).toBe("select * from assets where owner = :P7_OWNER and site = :P7_site");
  });

  it("keeps its own number and path when a page is updated", () => {
    const def = ok(updatePage(base(), "home", { name: "Start", page_number: 1, path: "/", type: "landing" }));
    expect(def.pages[0].name).toBe("Start");
    expect(refused(updatePage(base(), "missing", report("A", 2, "/a")))).toContain("no longer exists");
  });

  it("moves query-builder filter binds too", () => {
    let def = ok(addPage(base(), report("Assets", 2, "/assets"), false));
    def.pages[1].regions = [
      {
        id: "asset_list",
        type: "report",
        source: {
          datasource: "primary",
          query: {
            type: "query_builder",
            table: "assets",
            filters: [{ column: "owner", operator: "eq", bind: ":P2_OWNER" }],
          },
        },
      },
    ] as never;
    def = ok(updatePage(def, "assets", report("Assets", 9, "/assets")));
    const source = def.pages[1].regions?.[0].source as { query: { filters: { bind: string }[] } };
    expect(source.query.filters[0].bind).toBe(":P9_OWNER");
  });

  it("duplicates a page with new region ids and remapped dynamic-action targets", () => {
    let def = ok(addPage(base(), report("Assets", 2, "/assets"), true));
    def.pages[1].actions = [
      {
        name: "refresh_list",
        event: "click",
        target: "assets_content",
        execute: [{ action: "refresh", target: "assets_content" }],
      },
    ] as never;
    def = ok(duplicatePage(def, "assets", report("Asset Copy", 3, "/asset-copy")));
    const copy = def.pages[2];
    expect(copy).toMatchObject({ id: "asset_copy", page_number: 3, path: "/asset-copy", name: "Asset Copy" });
    expect(copy.regions?.[0].id).toBe("asset_copy_assets_content");
    expect(copy.actions?.[0].target).toBe("asset_copy_assets_content");
    expect(copy.actions?.[0].execute[0].target).toBe("asset_copy_assets_content");
    // The original keeps its ids; region ids stay unique across the application.
    expect(def.pages[1].regions?.[0].id).toBe("assets_content");
    expect(regionIds(def).size).toBe(3);
    // A copy is not added to the menu.
    expect(def.application.navigation?.items).toHaveLength(2);
  });

  it("refuses to duplicate onto a number in use", () => {
    expect(refused(duplicatePage(base(), "home", report("Copy", 1, "/copy")))).toContain("already used");
  });

  it("deletes a page, its menu entries and the home page setting", () => {
    let def = ok(addPage(base(), report("Assets", 2, "/assets"), true));
    def = ok(deletePage(def, "home"));
    expect(def.pages.map((p) => p.id)).toEqual(["assets"]);
    expect(def.application.navigation?.items).toEqual([{ label: "Assets", page: "assets" }]);
    expect(def.application.home_page).toBeUndefined();
    expect(homePageId(def)).toBe("assets");
  });

  it("refuses to delete the last page", () => {
    expect(refused(deletePage(base(), "home"))).toBe("An application needs at least one page.");
  });

  it("refuses to delete a page that other pages open", () => {
    const def = ok(addPage(base(), report("Assets", 2, "/assets"), false));
    def.pages[0].regions = [
      {
        id: "home_welcome",
        type: "region",
        buttons: [{ name: "OPEN", label: "Open assets", action: "navigate", target_page: "assets" }],
      },
    ] as never;
    expect(pageReferences(def, "assets")).toEqual(["button “Open assets” on page 1"]);
    expect(refused(deletePage(def, "assets"))).toContain("Change those first.");
  });

  it("sets the home page", () => {
    let def = ok(addPage(base(), report("Assets", 2, "/assets"), false));
    def = ok(setHomePage(def, "assets"));
    expect(homePageId(def)).toBe("assets");
    expect(refused(setHomePage(def, "nope"))).toContain("no longer exists");
  });
});

describe("navigation", () => {
  const withPages = () => {
    let def = ok(addPage(base(), report("Assets", 2, "/assets"), true));
    def = ok(addPage(def, report("Sites", 3, "/sites"), true));
    return def;
  };
  const labels = (def: Definition) => def.application.navigation?.items?.map((i) => i.label);

  it("adds, edits and removes entries", () => {
    let def = ok(addNavigationItem(withPages(), { label: "More sites", page: "sites", icon: "map" }));
    expect(labels(def)).toEqual(["Home", "Assets", "Sites", "More sites"]);
    def = ok(updateNavigationItem(def, 3, { label: "Site map", page: "sites" }));
    expect(def.application.navigation?.items?.[3]).toEqual({ label: "Site map", page: "sites" });
    def = ok(removeNavigationItem(def, 0));
    expect(labels(def)).toEqual(["Assets", "Sites", "Site map"]);
  });

  it("moves entries and refuses moves past either end", () => {
    let def = ok(moveNavigationItem(withPages(), 2, -1));
    expect(labels(def)).toEqual(["Home", "Sites", "Assets"]);
    def = ok(moveNavigationItem(def, 0, 1));
    expect(labels(def)).toEqual(["Sites", "Home", "Assets"]);
    expect(moveNavigationItem(def, 0, -1).ok).toBe(false);
    expect(moveNavigationItem(def, 2, 1).ok).toBe(false);
  });

  it.each([
    [{ label: " ", page: "assets" }, "label"],
    [{ label: "X", page: "missing" }, "Pick the page"],
    [{ label: "X", page: "assets", icon: "Bad Icon" }, "icon name"],
  ])("refuses an invalid entry %#", (item, message) => {
    expect(refused(addNavigationItem(withPages(), item))).toContain(message);
  });

  it("refuses an index that does not exist", () => {
    expect(updateNavigationItem(withPages(), 9, { label: "X", page: "home" }).ok).toBe(false);
    expect(removeNavigationItem(withPages(), -1).ok).toBe(false);
  });

  it("changes the menu type", () => {
    const def = ok(setNavigationType(withPages(), "top_menu"));
    expect(def.application.navigation?.type).toBe("top_menu");
    expect(setNavigationType(def, "floating" as never).ok).toBe(false);
  });
});

describe("draftWarnings", () => {
  it("is quiet for a new application", () => {
    expect(draftWarnings(base())).toEqual([]);
  });

  it("warns about unreachable pages and an empty menu", () => {
    let def = ok(addPage(base(), report("Assets", 2, "/assets"), false));
    expect(draftWarnings(def)).toEqual(["Page 2 “Assets” is not in the menu and no page links to it."]);
    def = ok(removeNavigationItem(def, 0));
    expect(draftWarnings(def)).toContain("The menu has no entries.");
    def = ok(setNavigationType(def, "none"));
    expect(draftWarnings(def)).toEqual([]);
  });

  it("warns about pages without regions", () => {
    const def = base();
    def.pages[0].regions = [];
    expect(draftWarnings(def)).toEqual(["Page 1 “Home” has no regions yet."]);
  });
});

describe("issuesByField", () => {
  it("puts issues on fields by path and keeps the rest", () => {
    const { fields, other } = issuesByField(
      [
        { kind: "schema", path: "/application/slug", message: "must match pattern" },
        { kind: "schema", path: "/application/settings/timezone", message: "unknown time zone" },
        { kind: "semantic", path: "/application/slug", message: "too short" },
        { kind: "semantic", path: "/pages/0", message: "bad page" },
      ],
      { "/application/slug": "slug", "/application/settings/timezone": "timezone", "/application": "app" },
    );
    expect(fields).toEqual({ slug: "must match pattern too short", timezone: "unknown time zone" });
    expect(other).toEqual([{ kind: "semantic", path: "/pages/0", message: "bad page" }]);
  });
});

describe("editableRevision", () => {
  const version = (revision: number, status: "draft" | "published" | "superseded") => ({
    revision,
    version: "1.0.0",
    schema_version: "1.1",
    status,
    checksum: "0".repeat(64),
    created_by: "admin",
    created_at: "2026-12-11T00:00:00Z",
    updated_at: "2026-12-11T00:00:00Z",
    published_at: null,
  });

  it("prefers the draft, else the live version", () => {
    expect(editableRevision([version(3, "draft"), version(2, "published")])?.revision).toBe(3);
    expect(editableRevision([version(2, "published"), version(1, "superseded")])?.revision).toBe(2);
    expect(editableRevision([version(1, "superseded")])).toBeUndefined();
  });
});
