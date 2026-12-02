import { cleanup, render, screen, within } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";

import type { Page, Region } from "@/lib/metadata.generated";

import { componentRegistry, PageRenderer, RegionRenderer, runtimeHref, type RenderContext } from "./page-renderer";

afterEach(cleanup);

function ctxFor(page: Page): RenderContext {
  return { appSlug: "demo", appName: "Demo App", pagePaths: { home: "/", about: "/about" }, page };
}

const page = (regions: Region[], extra: Partial<Page> = {}): Page => ({
  id: "home",
  page_number: 10,
  name: "Home",
  path: "/",
  regions,
  ...extra,
});

describe("component registry", () => {
  it("covers every allowlisted region type of schema v1", () => {
    expect(Object.keys(componentRegistry).sort()).toEqual(
      ["alert", "breadcrumb", "container", "form", "interactive_report", "region", "report"].sort(),
    );
  });

  it("falls back safely for unknown types instead of rendering arbitrary content", () => {
    const bogus = { id: "x", type: "iframe" } as unknown as Region;
    render(<RegionRenderer region={bogus} ctx={ctxFor(page([]))} />);
    expect(screen.getByRole("note")).toHaveProperty("textContent", "Unsupported component type.");
  });
});

describe("PageRenderer", () => {
  it("renders the page title and static text", () => {
    const p = page([{ id: "welcome", type: "region", title: "Hello", text: "Rendered from metadata." }]);
    render(<PageRenderer ctx={ctxFor(p)} />);
    expect(screen.getByRole("heading", { level: 1, name: "Home" })).toBeDefined();
    expect(screen.getByRole("heading", { level: 2, name: "Hello" })).toBeDefined();
    expect(screen.getByText("Rendered from metadata.")).toBeDefined();
  });

  it("escapes HTML in metadata text (no markup injection)", () => {
    const payload = '<img src=x onerror="alert(1)"><script>alert(2)</script>';
    const p = page([{ id: "xss", type: "region", title: payload, text: payload }]);
    const { container } = render(<PageRenderer ctx={ctxFor(p)} />);
    expect(container.querySelector("img")).toBeNull();
    expect(container.querySelector("script")).toBeNull();
    expect(screen.getAllByText(payload)).toHaveLength(2);
  });

  it("renders nested container regions and alerts with the right role", () => {
    const p = page([
      {
        id: "outer",
        type: "container",
        regions: [
          { id: "inner", type: "region", text: "inside" },
          { id: "warn", type: "alert", variant: "danger", text: "careful" },
        ],
      },
    ]);
    const { container } = render(<PageRenderer ctx={ctxFor(p)} />);
    const outer = container.querySelector('[data-region-id="outer"]')!;
    expect(within(outer as HTMLElement).getByText("inside")).toBeDefined();
    expect(screen.getByRole("alert").textContent).toContain("careful");
  });

  it("renders form items with APEX-style qualified names, required markers and LOV options", () => {
    const p = page([
      {
        id: "f",
        type: "form",
        title: "Request",
        source: { datasource: "primary", table: "requests" },
        items: [
          { name: "amount", type: "number", label: "Amount", required: true },
          {
            name: "department",
            type: "select",
            lov: { static: [{ value: "IT", label: "Information Technology" }] },
          },
          { name: "secret", type: "hidden" },
        ],
      },
    ]);
    render(<PageRenderer ctx={ctxFor(p)} />);
    const amount = screen.getByLabelText(/Amount/) as HTMLInputElement;
    expect(amount.id).toBe("P10_AMOUNT");
    expect(amount.type).toBe("number");
    expect(screen.getByLabelText("required")).toBeDefined();
    expect(screen.getByRole("option", { name: "Information Technology" })).toBeDefined();
    expect(document.getElementById("P10_SECRET")).toBeNull();
  });

  it("renders report headers from source columns", () => {
    const p = page([
      {
        id: "r",
        type: "interactive_report",
        source: { datasource: "primary", table: "requests", columns: ["request_number", "amount"] },
      },
    ]);
    render(<PageRenderer ctx={ctxFor(p)} />);
    expect(screen.getByRole("columnheader", { name: "Request number" })).toBeDefined();
    expect(screen.getByRole("columnheader", { name: "Amount" })).toBeDefined();
  });

  it("links navigate buttons to the target page and disables pending actions", () => {
    const p = page([
      {
        id: "actions",
        type: "region",
        buttons: [
          { name: "ABOUT", label: "About", action: "navigate", target_page: "about", style: "primary" },
          { name: "SAVE", action: "save" },
        ],
      },
    ]);
    render(<PageRenderer ctx={ctxFor(p)} />);
    expect(screen.getByRole("link", { name: "About" }).getAttribute("href")).toBe("/apps/demo/about");
    expect((screen.getByRole("button", { name: "Save" }) as HTMLButtonElement).disabled).toBe(true);
  });

  it("lays out two-column pages", () => {
    const p = page([{ id: "a", type: "region", column: 2 }], { layout: { type: "two_column" } });
    const { container } = render(<PageRenderer ctx={ctxFor(p)} />);
    const grid = container.querySelector('[data-layout="two_column"]')!;
    expect(grid.className).toContain("md:grid-cols-2");
    expect(grid.firstElementChild!.className).toContain("md:col-start-2");
  });
});

describe("runtimeHref", () => {
  it("maps page paths under the application slug", () => {
    expect(runtimeHref("hello", "/")).toBe("/apps/hello");
    expect(runtimeHref("hello", "/about")).toBe("/apps/hello/about");
  });
});
