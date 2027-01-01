import { cleanup, render, screen, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";

const { editDraftAction } = vi.hoisted(() => ({
  editDraftAction: vi.fn(async () => ({ status: "ok" as const, message: "Saved.", issues: [] })),
}));
vi.mock("@/app/builder/actions", () => ({ editDraftAction }));

import type { Definition } from "@/lib/builder/definition";
import { store, type History } from "@/lib/builder/history";

import { NavigationEditor } from "./navigation-editor";
import { PageManager, type PageRow } from "./page-manager";

afterEach(() => {
  cleanup();
  sessionStorage.clear();
});

const definition: Definition = {
  schema_version: "1.10",
  application: {
    id: "app_demo",
    name: "Demo",
    slug: "demo",
    version: "1.0.0",
    home_page: "home",
    navigation: { type: "side_menu", items: [{ label: "Home", page: "home" }] },
  },
  pages: [
    { id: "home", page_number: 1, name: "Home", path: "/" },
    { id: "about", page_number: 2, name: "About", path: "/about" },
  ],
};
const rows: PageRow[] = definition.pages.map((p) => ({
  id: p.id,
  page_number: p.page_number,
  name: p.name,
  path: p.path,
  type: "blank",
  regions: 0,
  inNavigation: p.id === "home",
}));

/** The history after deleting page `about`, as the Designer or the page list keep it. */
function deletedAbout(): History {
  const before = { checksum: "a".repeat(64), definition };
  const after = { checksum: "b".repeat(64), definition: { ...definition, pages: [definition.pages[0]] as Definition["pages"] } };
  return { undo: [before], redo: [], last: after };
}

function manager(canWrite = true) {
  return render(
    <PageManager
      slug="demo"
      base={"b".repeat(64)}
      definition={{ ...definition, pages: [definition.pages[0]] as Definition["pages"] }}
      pages={rows.slice(0, 1)}
      homePage="home"
      nextNumber={3}
      canWrite={canWrite}
      runtimePrefix={null}
    />,
  );
}

describe("undo on the page list and in the menu editor (#133)", () => {
  it("offers to undo a page deleted in this tab, with the whole definition from before", async () => {
    store(sessionStorage, "demo", deletedAbout());
    manager();
    const toolbar = screen.getByRole("toolbar", { name: "History" });
    const undo = within(toolbar).getByRole("button", { name: /Undo/ });
    await vi.waitFor(() => expect((undo as HTMLButtonElement).disabled).toBe(false));
    const form = undo.closest("form")!;
    const fields = Object.fromEntries(new FormData(form).entries());
    expect(fields).toMatchObject({ slug: "demo", base: "b".repeat(64), op: "restore_definition", history: "undo" });
    expect(JSON.parse(String(fields.definition))).toEqual(definition);
    expect((within(toolbar).getByRole("button", { name: /Redo/ }) as HTMLButtonElement).disabled).toBe(true);
  });

  it("forgets the history when the draft changed elsewhere", async () => {
    store(sessionStorage, "demo", { ...deletedAbout(), last: { checksum: "c".repeat(64), definition } });
    manager();
    const undo = within(screen.getByRole("toolbar", { name: "History" })).getByRole("button", { name: /Undo/ });
    await vi.waitFor(() => expect(sessionStorage.getItem("rustapex.undo.demo")).toContain("b".repeat(64)));
    expect((undo as HTMLButtonElement).disabled).toBe(true);
  });

  it("shows no history to a reader", () => {
    manager(false);
    expect(screen.queryByRole("toolbar", { name: "History" })).toBeNull();
  });

  it("puts the menu editor on the same history", async () => {
    store(sessionStorage, "demo", deletedAbout());
    render(
      <NavigationEditor
        slug="demo"
        base={"b".repeat(64)}
        definition={{ ...definition, pages: [definition.pages[0]] as Definition["pages"] }}
        type="side_menu"
        items={[{ label: "Home", page: "home" }]}
        pages={[{ id: "home", page_number: 1, name: "Home" }]}
        canWrite
      />,
    );
    const undo = within(screen.getByRole("toolbar", { name: "History" })).getByRole("button", { name: /Undo/ });
    await vi.waitFor(() => expect((undo as HTMLButtonElement).disabled).toBe(false));
  });
});
