import { cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";

import type { Page, Region } from "@/lib/metadata.generated";
import type { ReportRows } from "@/lib/types";

import { PageRenderer, type RenderContext, type ReportView } from "./page-renderer";

afterEach(cleanup);

const source = { datasource: "primary", table: "requests" };

function rows(columns: string[], data: ReportRows["rows"], extra: Partial<ReportRows> = {}): ReportRows {
  return { columns, rows: data, page: 1, page_size: 50, has_more: false, ...extra };
}

function renderPage(regions: Region[], reports: Record<string, ReportView> = {}, extra: Partial<RenderContext> = {}) {
  const page: Page = { id: "dash", page_number: 30, name: "Dashboard", path: "/", regions };
  return render(<PageRenderer ctx={{ appSlug: "demo", appName: "Demo", pagePaths: {}, page, reports, ...extra }} />);
}

const view = (r: ReportRows): ReportView => ({ query: {}, params: [], rows: r });

describe("chart regions", () => {
  const byStatus = rows(["status", "requests", "total"], [
    ["OPEN", 2, "200.00"],
    ["APPROVED", 1, "500.00"],
  ]);

  it("draws bars as SVG with an accessible name and a data table", () => {
    const { container } = renderPage(
      [{ id: "by_status", type: "chart", title: "By status", source, chart: { type: "bar", label_column: "status", value_columns: ["requests", "total"] } }],
      { by_status: view(byStatus) },
    );
    const figure = container.querySelector("figure[data-chart-type=bar]")!;
    expect(figure.querySelectorAll("rect")).toHaveLength(4);
    expect(screen.getByRole("img").getAttribute("aria-labelledby")).toBe("by_status-chart-title");
    const table = within(figure as HTMLElement).getByRole("table");
    expect(within(table).getByRole("rowheader", { name: "APPROVED" })).toBeDefined();
    expect(within(table).getByText("500")).toBeDefined();
  });

  it("draws lines and pie slices", () => {
    const { container } = renderPage(
      [
        { id: "trend", type: "chart", source, chart: { type: "line", label_column: "status", value_columns: ["total"] } },
        { id: "share", type: "chart", source, chart: { type: "pie", label_column: "status", value_columns: ["total"] } },
      ],
      { trend: view(byStatus), share: view(byStatus) },
    );
    expect(container.querySelectorAll("figure[data-chart-type=line] polyline")).toHaveLength(1);
    expect(container.querySelectorAll("figure[data-chart-type=pie] path")).toHaveLength(2);
  });

  it("renders labels from data as text, never as markup", () => {
    const hostile = rows(["status", "total"], [["<img src=x onerror=alert(1)>", 3]]);
    const { container } = renderPage(
      [{ id: "c", type: "chart", source, chart: { type: "bar", label_column: "status", value_columns: ["total"] } }],
      { c: view(hostile) },
    );
    expect(container.querySelector("img")).toBeNull();
    expect(container.textContent).toContain("<img src=x onerror=alert(1)>");
  });

  it("says why it shows nothing", () => {
    renderPage(
      [
        { id: "failed", type: "chart", source, chart: { type: "bar", label_column: "status", value_columns: ["total"] } },
        { id: "wrong", type: "chart", source, chart: { type: "bar", label_column: "department", value_columns: ["total"] } },
        { id: "empty", type: "chart", source, chart: { type: "bar", label_column: "status", value_columns: ["total"] } },
      ],
      {
        failed: { query: {}, params: [], error: "The datasource is unavailable." },
        wrong: view(byStatus),
        empty: view(rows(["status", "total"], [])),
      },
    );
    const alerts = screen.getAllByRole("alert").map((a) => a.textContent);
    expect(alerts).toEqual(["The datasource is unavailable.", "The chart's columns are not in the rows."]);
    expect(screen.getByText("No rows found.")).toBeDefined();
  });
});

describe("KPI regions", () => {
  it("shows the first row's figure with the number mask and locale", () => {
    renderPage(
      [{ id: "total", type: "kpi", title: "Open total", source, kpi: { value_column: "total", caption_column: "period", format_mask: "999G999G990D00" } }],
      { total: view(rows(["total", "period"], [["1234567.5", "Desember 2026"]])) },
      { locale: "id-ID" },
    );
    const region = screen.getByRole("region", { name: "Open total" });
    expect(within(region).getByText("1.234.567,50")).toBeDefined();
    expect(within(region).getByText("Desember 2026")).toBeDefined();
  });

  it("shows a dash without rows", () => {
    renderPage([{ id: "total", type: "kpi", title: "Total", source, kpi: { value_column: "total" } }], {
      total: view(rows(["total"], [])),
    });
    expect(within(screen.getByRole("region", { name: "Total" })).getByText("—")).toBeDefined();
  });
});

describe("cards regions", () => {
  it("shows each row as a card with badge, body and meta columns, and pages", () => {
    renderPage(
      [{ id: "recent", type: "cards", title: "Recent", source, cards: { title_column: "number", body_column: "title", badge_column: "status", meta_columns: ["amount"] } }],
      { recent: view(rows(["number", "title", "status", "amount"], [["PR-001", "Laptop", "OPEN", "100.00"], ["PR-002", "Desk", null, "50.00"]], { has_more: true })) },
    );
    const region = screen.getByRole("region", { name: "Recent" });
    const cards = within(region).getAllByRole("listitem");
    expect(cards).toHaveLength(2);
    expect(within(cards[0]).getByRole("heading", { name: "PR-001" })).toBeDefined();
    expect(within(cards[0]).getByText("OPEN")).toBeDefined();
    expect(within(cards[1]).queryByText("—")).toBeNull();
    expect(within(cards[0]).getByText("100.00")).toBeDefined();
    expect(within(region).getByRole("link", { name: "Next" }).getAttribute("href")).toContain("recent_page=2");
  });
});

describe("tabs and modal regions", () => {
  const tabs: Region = {
    id: "tabs",
    type: "tabs",
    title: "Views",
    regions: [
      { id: "first", type: "region", title: "First", text: "One." },
      { id: "second", type: "region", title: "Second", text: "Two." },
    ],
  };

  it("shows one tab panel at a time and moves with the arrow keys", () => {
    renderPage([tabs]);
    const list = screen.getByRole("tablist", { name: "Views" });
    const [first, second] = within(list).getAllByRole("tab");
    expect(first.getAttribute("aria-selected")).toBe("true");
    expect(screen.getByText("One.").closest("[role=tabpanel]")?.hasAttribute("hidden")).toBe(false);
    expect(screen.getByText("Two.").closest("[role=tabpanel]")?.hasAttribute("hidden")).toBe(true);
    fireEvent.keyDown(first, { key: "ArrowRight" });
    expect(second.getAttribute("aria-selected")).toBe("true");
    expect(document.activeElement).toBe(second);
    expect(screen.getByText("Two.").closest("[role=tabpanel]")?.hasAttribute("hidden")).toBe(false);
    fireEvent.keyDown(second, { key: "Home" });
    expect(first.getAttribute("aria-selected")).toBe("true");
  });

  it("opens a modal dialog, keeps focus in it and closes with Escape", () => {
    renderPage([
      {
        id: "about",
        type: "modal",
        title: "About",
        modal: { open_label: "Read more" },
        regions: [{ id: "inner", type: "region", text: "Inside the dialog." }],
      },
    ]);
    expect(screen.queryByRole("dialog")).toBeNull();
    const opener = screen.getByRole("button", { name: "Read more" });
    fireEvent.click(opener);
    const dialog = screen.getByRole("dialog", { name: "About" });
    expect(dialog.getAttribute("aria-modal")).toBe("true");
    expect(within(dialog).getByText("Inside the dialog.")).toBeDefined();
    expect(document.activeElement).toBe(within(dialog).getByRole("button", { name: "Close" }));
    fireEvent.keyDown(dialog, { key: "Escape" });
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(document.activeElement).toBe(opener);
  });

  it("shows a modal's regions in place in the Page Designer", () => {
    renderPage(
      [{ id: "about", type: "modal", title: "About", regions: [{ id: "inner", type: "region", text: "Inside." }] }],
      {},
      { designer: { frame: (_ref, _label, node) => node } },
    );
    expect(screen.getByText("Inside.")).toBeDefined();
    expect(screen.queryByRole("button", { name: "About" })).toBeNull();
  });
});
