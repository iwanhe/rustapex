import { cleanup, render, screen, within } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";

import type { Page, Region } from "@/lib/metadata.generated";
import type { HistoryView } from "@/lib/workflow-history";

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
      [
        "alert",
        "breadcrumb",
        "cards",
        "chart",
        "container",
        "editable_grid",
        "form",
        "interactive_report",
        "kpi",
        "modal",
        "region",
        "report",
        "tabs",
        "workflow_history",
      ].sort(),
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

  it("shows the items of a plain region as a filter form, after its text (#123)", () => {
    const p = page([
      {
        id: "filters",
        type: "region",
        title: "Filters",
        text: "Pick a department.",
        items: [{ name: "department", type: "text" }],
      },
    ]);
    render(<PageRenderer ctx={ctxFor(p)} />);
    expect(screen.getByText("Pick a department.")).toBeDefined();
    expect(screen.getByRole("form", { name: "Filters" })).toBeDefined();
    expect(screen.getByLabelText("Department")).toHaveProperty("disabled", true);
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

  it("renders report rows with sorting, paging, search and row links", () => {
    const report: Region = {
      id: "orders",
      type: "interactive_report",
      title: "Orders",
      source: { datasource: "primary", table: "orders", columns: ["order_number", "customer", "paid"] },
      row_link: { page: "edit" },
    };
    const p = page([report]);
    render(
      <PageRenderer
        ctx={{
          ...ctxFor(p),
          pagePaths: { home: "/", edit: "/orders/edit" },
          reports: {
            orders: {
              query: { page: 2, sort: "-customer", q: "bu" },
              params: [["orders_page", "2"], ["orders_sort", "-customer"], ["orders_q", "bu"]],
              rows: {
                columns: ["order_number", "customer", "paid"],
                rows: [
                  ["SO-003", "Budi", true],
                  ["SO-004", null, false],
                ],
                keys: ["3", "4"],
                page: 2,
                page_size: 2,
                has_more: true,
                total: 5,
              },
            },
          },
        }}
      />,
    );
    const cells = screen.getAllByRole("row").slice(1).map((r) => within(r).getAllByRole("cell").map((c) => c.textContent));
    expect(cells).toEqual([
      ["SO-003", "Budi", "Yes", "Edit"],
      ["SO-004", "—", "No", "Edit"],
    ]);
    expect(screen.getByRole("link", { name: "Edit SO-003" }).getAttribute("href")).toBe("/apps/demo/orders/edit?key=3");
    const customer = screen.getByRole("columnheader", { name: /Customer/ });
    expect(customer.getAttribute("aria-sort")).toBe("descending");
    expect(within(customer).getByRole("link").getAttribute("href")).toBe(
      "/apps/demo?orders_sort=customer&orders_q=bu",
    );
    expect(screen.getByText("Rows 3–4 of 5")).toBeDefined();
    expect(screen.getByRole("link", { name: "Previous" }).getAttribute("href")).toBe(
      "/apps/demo?orders_sort=-customer&orders_q=bu",
    );
    expect(screen.getByRole("link", { name: "Next" }).getAttribute("href")).toBe(
      "/apps/demo?orders_page=3&orders_sort=-customer&orders_q=bu",
    );
    const search = screen.getByRole("searchbox", { name: "Search Orders" }) as HTMLInputElement;
    expect(search.name).toBe("orders_q");
    expect(search.defaultValue).toBe("bu");
  });

  it("explains an empty search and a report that could not load", () => {
    const report: Region = {
      id: "orders",
      type: "report",
      source: { datasource: "primary", table: "orders", columns: ["order_number"] },
    };
    render(
      <PageRenderer
        ctx={{
          ...ctxFor(page([report])),
          reports: {
            orders: {
              query: { q: "<b>zzz</b>" },
              params: [],
              rows: { columns: ["order_number"], rows: [], page: 1, page_size: 25, has_more: false, total: 0 },
            },
          },
        }}
      />,
    );
    expect(screen.getByText("No rows match “<b>zzz</b>”.")).toBeDefined();
    expect(screen.queryByRole("navigation", { name: /pages/ })).toBeNull();
    cleanup();

    render(
      <PageRenderer
        ctx={{ ...ctxFor(page([report])), reports: { orders: { query: {}, params: [], error: "The datasource is unavailable." } } }}
      />,
    );
    expect(screen.getByRole("alert").textContent).toBe("The datasource is unavailable.");
  });

  it("gives no row link when the target page is not in the app", () => {
    const report: Region = {
      id: "orders",
      type: "report",
      source: { datasource: "primary", table: "orders", columns: ["order_number"] },
      row_link: { page: "missing" },
    };
    render(
      <PageRenderer
        ctx={{
          ...ctxFor(page([report])),
          reports: {
            orders: {
              query: {},
              params: [],
              rows: { columns: ["order_number"], rows: [["SO-1"]], keys: ["1"], page: 1, page_size: 25, has_more: false },
            },
          },
        }}
      />,
    );
    expect(screen.queryByRole("link", { name: /Edit/ })).toBeNull();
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

  it("sends links through the preview's own mapping when one is set (E08-009)", () => {
    const p = page([
      { id: "trail", type: "breadcrumb" },
      { id: "actions", type: "region", buttons: [{ name: "ABOUT", label: "About", action: "navigate", target_page: "about" }] },
    ]);
    render(<PageRenderer ctx={{ ...ctxFor(p), href: (path) => `/preview/demo${path === "/" ? "/home" : path}` }} />);
    expect(screen.getByRole("link", { name: "About" }).getAttribute("href")).toBe("/preview/demo/about");
    expect(screen.getByRole("link", { name: "Demo App" }).getAttribute("href")).toBe("/preview/demo/home");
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

describe("workflow history region (E09-007)", () => {
  const region = { id: "approval_history", type: "workflow_history", title: "Approval History", workflow: "purchase_approval" } as Region;
  const view: HistoryView = {
    workflowName: "Purchase Request Approval",
    key: "42",
    rounds: 2,
    lines: [
      {
        at: "2026-12-13T03:00:00Z",
        when: "13 Dec 2026, 10:00",
        actor: "andi",
        onBehalfOf: null,
        action: "submit",
        label: "Submitted",
        comment: "<b>Please</b> approve",
        steps: "Department approval",
        round: 1,
      },
      {
        at: "2026-12-13T04:00:00Z",
        when: "13 Dec 2026, 11:00",
        actor: "dewi",
        onBehalfOf: "rina",
        action: "approve",
        label: "Approved",
        comment: null,
        steps: "Department approval → Finance review",
        round: 2,
      },
    ],
  };

  it("lists actor, action, time and comment, as text", () => {
    render(<RegionRenderer region={region} ctx={{ ...ctxFor(page([region])), histories: { approval_history: view } }} />);
    const entries = screen.getAllByTestId("history-entry");
    expect(entries).toHaveLength(2);
    expect(entries[0].textContent).toContain("Submitted by andi · 13 Dec 2026, 10:00");
    expect(entries[0].textContent).toContain("Round 1");
    expect(entries[1].textContent).toContain("Department approval → Finance review");
    expect(entries[1].textContent).toContain("Approved by dewi on behalf of rina");
    // A comment is text: its markup is shown, never rendered.
    expect(screen.getByTestId("history-comment").textContent).toBe("<b>Please</b> approve");
    expect(entries[0].querySelector("b")).toBeNull();
    expect(entries[0].querySelector("time")?.getAttribute("datetime")).toBe("2026-12-13T03:00:00Z");
  });

  it("says why there is no trail", () => {
    const shown = (v: HistoryView | undefined) => {
      const { container, unmount } = render(
        <RegionRenderer region={region} ctx={{ ...ctxFor(page([region])), histories: v ? { approval_history: v } : undefined }} />,
      );
      const text = container.textContent;
      unmount();
      return text;
    };
    expect(shown(undefined)).toContain("appears here");
    expect(shown({ key: null, lines: [] })).toContain("Save the record");
    expect(shown({ key: "42", lines: [] })).toContain("Not submitted for approval yet.");
    expect(shown({ error: "The approval history could not be loaded." })).toContain("could not be loaded");
  });
});
