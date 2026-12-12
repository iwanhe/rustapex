import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import type { ReactNode } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";

const { editDraftAction } = vi.hoisted(() => ({
  editDraftAction: vi.fn(async () => ({ status: "ok" as const, message: "Saved.", issues: [] })),
}));
vi.mock("@/app/builder/actions", () => ({ editDraftAction }));

import { componentTree, formatRef, paletteEntries, placement, type ComponentRef } from "@/lib/builder/design";
import type { Definition } from "@/lib/builder/definition";
import type { Page } from "@/lib/metadata.generated";

import { PageDesigner } from "./page-designer";

afterEach(() => {
  cleanup();
  editDraftAction.mockClear();
});

const page: Page = {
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
    },
    { id: "note", type: "region", title: "Note" },
  ],
};
const definition: Definition = {
  schema_version: "1.1",
  application: { id: "demo", name: "Demo", slug: "demo", version: "1.0.0" },
  datasources: { primary: { type: "postgres", connection_secret: "RUSTAPEX_DB_PRIMARY" } },
  pages: [page],
};

function designer(selected?: ComponentRef, canWrite = true, canvas: ReactNode = <p>canvas</p>) {
  return render(
    <PageDesigner
      slug="demo"
      pageId="request_form"
      base={"a".repeat(64)}
      canWrite={canWrite}
      selected={selected ? formatRef(selected) : undefined}
      palette={paletteEntries().map((e) => ({ ...e, placement: placement(definition, page, e, selected) }))}
      datasources={["primary"]}
      tree={componentTree(page)}
      designHref="/builder/apps/demo/pages/request_form"
      canvas={canvas}
    />,
  );
}

describe("PageDesigner", () => {
  it("offers a text item once a form region is selected (E08-004)", () => {
    designer({ kind: "region", id: "header" });
    const add = screen.getByRole("button", { name: "Add text item" });
    expect(add.hasAttribute("disabled")).toBe(false);
    const fields = Object.fromEntries(new FormData(add.closest("form")!).entries());
    expect(fields).toMatchObject({ op: "add_component", kind: "item", type: "text", page_id: "request_form", sel: "region:header" });
  });

  it("disables entries that cannot go next to the selection and says why", () => {
    designer({ kind: "region", id: "note" });
    const add = screen.getByRole("button", { name: "Add text item" });
    expect(add.hasAttribute("disabled")).toBe(true);
    expect(document.getElementById(add.getAttribute("aria-describedby")!)!.textContent).toBe("Items go into form regions.");
  });

  it("shows the tree with the selection marked and its move and remove controls (E08-006)", () => {
    designer({ kind: "item", id: "amount" });
    const tree = screen.getByRole("navigation", { name: "Component tree" });
    // The label and the detail are separate words for screen readers.
    const selected = within(tree).getByRole("link", { name: /^Amount P\d+_AMOUNT · Number$/ });
    expect(selected.getAttribute("aria-current")).toBe("true");
    expect(selected.getAttribute("href")).toBe("/builder/apps/demo/pages/request_form?sel=item%3Aamount");
    expect(within(tree).getByRole("link", { name: /Description/ }).getAttribute("aria-current")).toBeNull();
    expect(screen.getByRole("button", { name: "Move Amount up" }).hasAttribute("disabled")).toBe(false);
    expect(screen.getByRole("button", { name: "Move Amount down" }).hasAttribute("disabled")).toBe(true);
    const remove = screen.getByRole("form", { name: "Remove Amount" });
    expect(Object.fromEntries(new FormData(remove as HTMLFormElement).entries())).toMatchObject({ op: "remove_component", ref: "item:amount" });
  });

  it("is read-only without the developer role", () => {
    designer({ kind: "item", id: "amount" }, false);
    expect(screen.queryByRole("heading", { name: "Components" })).toBeNull();
    expect(screen.queryByRole("button", { name: /Move/ })).toBeNull();
    expect(screen.getByRole("navigation", { name: "Component tree" })).toBeDefined();
  });
});

describe("drag and drop (E08-008)", () => {
  // The canvas as the server marks it up: what each frame accepts and which list it is in.
  const canvas = (
    <section aria-label="Canvas" data-drop-accepts="region:container action:click">
      <div data-designer-frame="region:header" data-drop-accepts="item:text button:save" data-drop-list="regions@page">
        <a href="#header">Header</a>
        <div data-designer-frame="item:description" data-drop-accepts="item:text" data-drop-list="items@header">
          <a href="#description">Description</a>
        </div>
        <div data-designer-frame="item:amount" data-drop-accepts="item:text" data-drop-list="items@header">
          <a href="#amount">Amount</a>
        </div>
      </div>
      <div data-designer-frame="region:note" data-drop-accepts="" data-drop-list="regions@page">
        <a href="#note">Note</a>
      </div>
    </section>
  );
  const transfer = () => ({ setData: vi.fn(), effectAllowed: "", dropEffect: "" });
  const sent = () => {
    const call = editDraftAction.mock.calls[0] as unknown as [unknown, FormData];
    return Object.fromEntries(call[1].entries());
  };
  const row = (entry: string) => document.querySelector(`[data-palette-entry="${entry}"]`)!;
  const frame = (ref: string) => document.querySelector(`[data-designer-frame="${ref}"]`)!;

  it("adds a palette entry dropped on a region that takes it", async () => {
    designer(undefined, true, canvas);
    const dataTransfer = transfer();
    fireEvent.dragStart(row("item:text"), { dataTransfer });
    expect(dataTransfer.effectAllowed).toBe("copy");
    // Every zone that takes it is marked; the others are not.
    expect(frame("region:header").hasAttribute("data-drop-zone")).toBe(true);
    expect(frame("region:note").hasAttribute("data-drop-zone")).toBe(false);
    const target = within(frame("region:header") as HTMLElement).getByText("Header");
    fireEvent.dragOver(target, { dataTransfer });
    expect(frame("region:header").hasAttribute("data-drop-target")).toBe(true);
    fireEvent.drop(target, { dataTransfer });
    await waitFor(() => expect(editDraftAction).toHaveBeenCalledTimes(1));
    expect(sent()).toMatchObject({ op: "add_component", kind: "item", type: "text", sel: "region:header", slug: "demo", page_id: "request_form" });
    expect(document.querySelector("[data-drop-zone],[data-drop-target]")).toBeNull();
  });

  it("drops a region on the page when no frame takes it", async () => {
    designer(undefined, true, canvas);
    const dataTransfer = transfer();
    fireEvent.dragStart(row("region:container"), { dataTransfer });
    fireEvent.drop(within(frame("region:note") as HTMLElement).getByText("Note"), { dataTransfer });
    await waitFor(() => expect(editDraftAction).toHaveBeenCalledTimes(1));
    expect(sent()).toMatchObject({ op: "add_component", kind: "region", type: "container", sel: "" });
  });

  it("refuses a drop where nothing takes the entry", () => {
    designer(undefined, true, canvas);
    const dataTransfer = transfer();
    fireEvent.dragStart(row("validation:required"), { dataTransfer });
    const target = within(frame("region:note") as HTMLElement).getByText("Note");
    // Not cancelled: the browser shows the drop as not allowed.
    expect(fireEvent.dragOver(target, { dataTransfer })).toBe(true);
    fireEvent.drop(target, { dataTransfer });
    expect(editDraftAction).not.toHaveBeenCalled();
  });

  it("moves a canvas component onto a sibling, and only a sibling", async () => {
    designer(undefined, true, canvas);
    const dataTransfer = transfer();
    fireEvent.dragStart(within(frame("item:description") as HTMLElement).getByText("Description"), { dataTransfer });
    expect(frame("item:amount").hasAttribute("data-drop-zone")).toBe(true);
    expect(frame("region:note").hasAttribute("data-drop-zone")).toBe(false);
    // The region around the items is another list: no drop there.
    expect(fireEvent.dragOver(within(frame("region:header") as HTMLElement).getByText("Header"), { dataTransfer })).toBe(true);
    fireEvent.drop(within(frame("item:amount") as HTMLElement).getByText("Amount"), { dataTransfer });
    await waitFor(() => expect(editDraftAction).toHaveBeenCalledTimes(1));
    expect(sent()).toMatchObject({ op: "move_component_to", ref: "item:description", target: "item:amount" });
  });

  it("offers no drag and drop to readers", () => {
    designer(undefined, false, canvas);
    const dataTransfer = transfer();
    fireEvent.dragStart(within(frame("item:description") as HTMLElement).getByText("Description"), { dataTransfer });
    expect(document.querySelector("[data-drop-zone]")).toBeNull();
    expect(document.querySelector("[data-palette-entry]")).toBeNull();
  });

  it("marks only entries that need no table as draggable", () => {
    designer({ kind: "region", id: "header" });
    expect(row("item:text").getAttribute("draggable")).toBe("true");
    expect(document.querySelector('[data-palette-entry="region:form"]')).toBeNull();
  });
});
