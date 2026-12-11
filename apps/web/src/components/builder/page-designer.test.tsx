import { cleanup, render, screen, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";

vi.mock("@/app/builder/actions", () => ({ editDraftAction: vi.fn() }));

import { componentTree, formatRef, paletteEntries, placement, type ComponentRef } from "@/lib/builder/design";
import type { Definition } from "@/lib/builder/definition";
import type { Page } from "@/lib/metadata.generated";

import { PageDesigner } from "./page-designer";

afterEach(cleanup);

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

function designer(selected?: ComponentRef, canWrite = true) {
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
      canvas={<p>canvas</p>}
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
