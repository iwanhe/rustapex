import { cleanup, render, screen, within } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";

import { PageRenderer, type RenderContext } from "@/components/renderer/page-renderer";
import { dropZones } from "@/lib/builder/design";
import type { Definition } from "@/lib/builder/definition";
import type { Page } from "@/lib/metadata.generated";

import { DesignerCanvas } from "./designer-canvas";

afterEach(cleanup);

const page: Page = {
  id: "request_form",
  page_number: 10,
  name: "Purchase Request",
  path: "/requests/edit",
  layout: { type: "two_column" },
  regions: [
    { id: "trail", type: "breadcrumb" },
    {
      id: "header",
      type: "form",
      title: "Request header",
      column: 1,
      source: { datasource: "primary", table: "purchase_request" },
      items: [
        { name: "description", type: "text", label: "Description", required: true, help_text: "What is needed." },
        { name: "amount", type: "number" },
        { name: "department", type: "lov", lov: { static: [{ value: "it", label: "IT" }] } },
        { name: "secret", type: "hidden" },
      ],
      buttons: [
        { name: "SAVE", action: "save", style: "primary" },
        { name: "BACK", action: "navigate", target_page: "home", label: "Back" },
      ],
    },
    {
      id: "side",
      type: "container",
      column: 2,
      title: "Side",
      regions: [
        { id: "note", type: "region", title: "Note", text: "<b>not bold</b>" },
        { id: "warn", type: "alert", variant: "warning", text: "Careful." },
        { id: "list", type: "report", source: { datasource: "primary", table: "t", columns: ["a", "b"] } },
      ],
    },
  ],
};

const ctx: RenderContext = { appSlug: "demo", appName: "Demo", pagePaths: { home: "/", request_form: "/requests/edit" }, page };
const hrefFor = (ref: { kind: string; id: string }) => `/builder/apps/demo/pages/request_form?sel=${ref.kind}:${ref.id}`;

/** The canvas without its designer chrome: overlays removed, frames replaced by their content. */
function withoutChrome(root: Element): string {
  const copy = root.cloneNode(true) as Element;
  copy.querySelectorAll("[data-designer-overlay]").forEach((el) => el.remove());
  for (let frame = copy.querySelector("[data-designer-frame]"); frame; frame = copy.querySelector("[data-designer-frame]")) {
    frame.replaceWith(...Array.from(frame.childNodes));
  }
  return copy.innerHTML;
}

describe("DesignerCanvas (E08-005)", () => {
  it("renders exactly what the runtime renders for the same metadata", () => {
    const runtime = render(<PageRenderer ctx={ctx} />).container.innerHTML;
    cleanup();
    const { container } = render(<DesignerCanvas ctx={ctx} hrefFor={hrefFor} />);
    const canvas = screen.getByRole("region", { name: "Canvas" });
    expect(withoutChrome(canvas)).toBe(runtime);
    // The chrome is there: one frame per region, visible item and button.
    expect(container.querySelectorAll("[data-designer-frame]")).toHaveLength(6 + 3 + 2);
  });

  it("differs from the runtime as soon as the metadata differs (the comparison is not vacuous)", () => {
    const changed = { ...ctx, page: { ...page, name: "Changed" } };
    const runtime = render(<PageRenderer ctx={changed} />).container.innerHTML;
    cleanup();
    render(<DesignerCanvas ctx={ctx} hrefFor={hrefFor} />);
    expect(withoutChrome(screen.getByRole("region", { name: "Canvas" }))).not.toBe(runtime);
  });

  it("makes every component selectable and marks the selection", () => {
    const { container } = render(<DesignerCanvas ctx={ctx} hrefFor={hrefFor} selected={{ kind: "item", id: "amount" }} />);
    const select = screen.getByRole("link", { name: "Select item Amount" });
    expect(select.getAttribute("href")).toBe("/builder/apps/demo/pages/request_form?sel=item:amount");
    expect(select.getAttribute("aria-current")).toBe("true");
    expect(screen.getByRole("link", { name: "Select region Request header" }).getAttribute("aria-current")).toBeNull();
    expect(screen.getByRole("link", { name: "Select button Save" })).toBeDefined();
    const selected = container.querySelectorAll("[data-selected]");
    expect(selected).toHaveLength(1);
    expect(selected[0].getAttribute("data-designer-frame")).toBe("item:amount");
  });

  it("frames nested regions inside their container and keeps metadata text escaped", () => {
    const { container } = render(<DesignerCanvas ctx={ctx} hrefFor={hrefFor} />);
    const side = container.querySelector('[data-designer-frame="region:side"]')!;
    expect(side.querySelector('[data-designer-frame="region:note"]')).not.toBeNull();
    expect(container.querySelector("b")).toBeNull();
    expect(within(side as HTMLElement).getByText("<b>not bold</b>")).toBeDefined();
  });

  it("leaves the runtime renderer unchanged when no designer is set", () => {
    const { container } = render(<PageRenderer ctx={ctx} />);
    expect(container.querySelector("[data-designer-frame]")).toBeNull();
    expect(container.querySelector("[data-designer-overlay]")).toBeNull();
  });

  it("marks what each frame accepts on drop and the list it sits in (E08-008)", () => {
    const definition: Definition = {
      schema_version: "1.1",
      application: { id: "demo", name: "Demo", slug: "demo", version: "1.0.0" },
      datasources: { primary: { type: "postgres", connection_secret: "RUSTAPEX_DB_PRIMARY" } },
      pages: [page],
    };
    const { container } = render(<DesignerCanvas ctx={ctx} hrefFor={hrefFor} zones={dropZones(definition, page)} />);
    const header = container.querySelector('[data-designer-frame="region:header"]')!;
    expect(header.getAttribute("data-drop-accepts")!.split(" ")).toContain("item:text");
    expect(header.getAttribute("data-drop-list")).toBe("regions@page");
    expect(container.querySelector('[data-designer-frame="region:note"]')!.getAttribute("data-drop-list")).toBe("regions@side");
    expect(screen.getByRole("region", { name: "Canvas" }).getAttribute("data-drop-accepts")!.split(" ")).toContain("region:container");
  });
});
