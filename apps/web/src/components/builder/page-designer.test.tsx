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
  sessionStorage.clear();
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
    { id: "trail", type: "breadcrumb" },
  ],
};
const definition: Definition = {
  schema_version: "1.1",
  application: { id: "demo", name: "Demo", slug: "demo", version: "1.0.0" },
  datasources: { primary: { type: "postgres", connection_secret: "RUSTAPEX_DB_PRIMARY" } },
  pages: [page],
};

function designer(
  selected?: ComponentRef,
  canWrite = true,
  canvas: ReactNode = <p>canvas</p>,
  moveTargets: { id: string; label: string }[] = [],
) {
  return render(
    <PageDesigner
      slug="demo"
      pageId="request_form"
      base={"a".repeat(64)}
      definition={definition}
      canWrite={canWrite}
      selected={selected ? formatRef(selected) : undefined}
      palette={paletteEntries().map((e) => ({ ...e, placement: placement(definition, page, e, selected) }))}
      datasources={["primary"]}
      tree={componentTree(page)}
      moveTargets={moveTargets}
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
    designer({ kind: "region", id: "trail" });
    const add = screen.getByRole("button", { name: "Add text item" });
    expect(add.hasAttribute("disabled")).toBe(true);
    expect(document.getElementById(add.getAttribute("aria-describedby")!)!.textContent).toBe("Items go into form or static regions.");
  });

  it("offers to move the selected item to another region from the keyboard (#130)", () => {
    designer({ kind: "item", id: "description" }, true, <p>canvas</p>, [{ id: "note", label: "Note" }]);
    const form = screen.getByRole("form", { name: "Move Description to another region" });
    expect((within(form).getByRole("combobox", { name: "Region to move Description to" }) as HTMLSelectElement).value).toBe("note");
    const fields = Object.fromEntries(new FormData(form as HTMLFormElement).entries());
    expect(fields).toMatchObject({ op: "move_component_into", ref: "item:description", region: "note", page_id: "request_form" });
    expect(within(form).getByRole("button", { name: "Move to region" })).toBeTruthy();
  });

  it("offers no move when no other region takes the selection", () => {
    designer({ kind: "item", id: "amount" });
    expect(screen.queryByRole("form", { name: /to another region/ })).toBeNull();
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

describe("undo, redo and shortcuts (E08-011)", () => {
  const A = "a".repeat(64);
  const B = "b".repeat(64);
  const before: Definition = { ...definition, application: { ...definition.application, name: "Before" } };
  const sent = (n = 0) => {
    const call = editDraftAction.mock.calls[n] as unknown as [unknown, FormData];
    return Object.fromEntries(call[1].entries());
  };
  const stored = () => JSON.parse(sessionStorage.getItem("rustapex.undo.demo") ?? "null");
  /** History of this tab: the version shown (A) was made here from `before` (B). */
  const seed = () =>
    sessionStorage.setItem(
      "rustapex.undo.demo",
      JSON.stringify({ undo: [{ checksum: B, definition: before }], redo: [], last: { checksum: A, definition } }),
    );

  it("has nothing to undo at first and offers the shortcuts", async () => {
    designer();
    const undo = screen.getByRole("button", { name: "↶ Undo" });
    await waitFor(() => expect(stored()).toMatchObject({ undo: [], redo: [], last: { checksum: A } }));
    expect(undo.hasAttribute("disabled")).toBe(true);
    expect(undo.getAttribute("aria-keyshortcuts")).toBe("Control+Z Meta+Z");
    expect(screen.getByRole("button", { name: "↷ Redo" }).hasAttribute("disabled")).toBe(true);
  });

  it("sends the version before the last edit back as the draft", async () => {
    seed();
    designer();
    const undo = screen.getByRole("button", { name: "↶ Undo" });
    await waitFor(() => expect(undo.hasAttribute("disabled")).toBe(false));
    fireEvent.click(undo);
    await waitFor(() => expect(editDraftAction).toHaveBeenCalledTimes(1));
    expect(sent()).toMatchObject({ op: "restore_definition", history: "undo", base: A, slug: "demo" });
    // Exactly the stored snapshot, so undo restores the exact previous metadata.
    expect(JSON.parse(sent().definition as string)).toEqual(before);
    expect(stored().pending).toEqual({ kind: "undo", base: A });
  });

  it("records an edit made here once the page shows its result", async () => {
    const view = designer({ kind: "item", id: "amount" });
    await waitFor(() => expect(stored()?.last?.checksum).toBe(A));
    fireEvent.click(screen.getByRole("button", { name: "Move Amount up" }));
    await waitFor(() => expect(editDraftAction).toHaveBeenCalledTimes(1));
    expect(stored().pending).toEqual({ kind: "edit", base: A });
    const after: Definition = { ...definition, application: { ...definition.application, name: "After" } };
    view.rerender(
      <PageDesigner
        slug="demo"
        pageId="request_form"
        base={B}
        definition={after}
        canWrite
        palette={[]}
        datasources={["primary"]}
        tree={componentTree(page)}
        designHref="/builder/apps/demo/pages/request_form"
        canvas={<p>canvas</p>}
      />,
    );
    await waitFor(() => expect(stored().last.checksum).toBe(B));
    expect(stored().undo).toEqual([{ checksum: A, definition }]);
    expect(screen.getByRole("button", { name: "↶ Undo" }).hasAttribute("disabled")).toBe(false);
  });

  it("undoes, redoes, duplicates and removes from the keyboard", async () => {
    seed();
    designer({ kind: "item", id: "amount" });
    await waitFor(() => expect(screen.getByRole("button", { name: "↶ Undo" }).hasAttribute("disabled")).toBe(false));
    // Shortcuts wait while an edit is being saved; the mock saves at once.
    const settled = () => waitFor(() => expect(screen.getByRole("button", { name: "↶ Undo" }).hasAttribute("disabled")).toBe(false));
    fireEvent.keyDown(document.body, { key: "z", ctrlKey: true });
    await waitFor(() => expect(editDraftAction).toHaveBeenCalledTimes(1));
    expect(sent(0)).toMatchObject({ op: "restore_definition", history: "undo" });
    await settled();
    fireEvent.keyDown(document.body, { key: "d", metaKey: true });
    await waitFor(() => expect(editDraftAction).toHaveBeenCalledTimes(2));
    expect(sent(1)).toMatchObject({ op: "duplicate_component", ref: "item:amount", page_id: "request_form" });
    await settled();
    fireEvent.keyDown(document.body, { key: "Delete" });
    await waitFor(() => expect(editDraftAction).toHaveBeenCalledTimes(3));
    await settled();
    expect(sent(2)).toMatchObject({ op: "remove_component", ref: "item:amount" });
    // Nothing to redo yet: the shortcut says so and sends nothing.
    fireEvent.keyDown(document.body, { key: "y", ctrlKey: true });
    expect(within(screen.getByRole("toolbar", { name: "History" })).getByRole("status").textContent).toBe("Nothing to redo.");
    expect(editDraftAction).toHaveBeenCalledTimes(3);
  });

  it("leaves keys typed in a field to the field, except save", async () => {
    designer({ kind: "item", id: "amount" });
    await waitFor(() => expect(stored()).not.toBeNull());
    const field = document.createElement("input");
    document.body.append(field);
    fireEvent.keyDown(field, { key: "Delete" });
    fireEvent.keyDown(field, { key: "z", ctrlKey: true });
    expect(editDraftAction).not.toHaveBeenCalled();
    fireEvent.keyDown(field, { key: "s", ctrlKey: true });
    expect(within(screen.getByRole("toolbar", { name: "History" })).getByRole("status").textContent).toBe("All changes are saved.");
    field.remove();
  });

  it("saves the inspector tab being edited on Ctrl+S", async () => {
    designer({ kind: "item", id: "amount" });
    await waitFor(() => expect(stored()).not.toBeNull());
    // An inspector tab as the panel renders it.
    const form = document.createElement("form");
    form.innerHTML = '<input name="op" value="set_properties"><input name="f.label" value="Total">';
    const submitted = vi.fn((e: Event) => e.preventDefault());
    form.addEventListener("submit", submitted);
    screen.getByRole("toolbar", { name: "History" }).append(form);
    (form.elements.namedItem("f.label") as HTMLInputElement).focus();
    fireEvent.keyDown(document.activeElement!, { key: "s", ctrlKey: true });
    expect(submitted).toHaveBeenCalledTimes(1);
    form.remove();
  });

  it("gives readers no history and no shortcuts", async () => {
    seed();
    designer({ kind: "item", id: "amount" }, false);
    expect(screen.queryByRole("toolbar", { name: "History" })).toBeNull();
    fireEvent.keyDown(document.body, { key: "Delete" });
    fireEvent.keyDown(document.body, { key: "z", ctrlKey: true });
    expect(editDraftAction).not.toHaveBeenCalled();
  });

  it("offers Duplicate next to the selected component", () => {
    designer({ kind: "item", id: "amount" });
    const duplicate = screen.getByRole("button", { name: "Duplicate Amount" });
    expect(Object.fromEntries(new FormData(duplicate.closest("form")!).entries())).toMatchObject({
      op: "duplicate_component",
      ref: "item:amount",
    });
  });
});
