import { act, cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import type { Page, Region } from "@/lib/metadata.generated";
import type { ReportSettingsOutcome } from "@/lib/types";

import { PageRenderer, type RenderContext, type ReportView } from "./page-renderer";

const router = { push: vi.fn(), replace: vi.fn(), refresh: vi.fn() };
vi.mock("next/navigation", () => ({ useRouter: () => router }));

afterEach(cleanup);
beforeEach(() => {
  router.push.mockReset();
  router.refresh.mockReset();
});

const report: Region = {
  id: "orders",
  type: "interactive_report",
  title: "Orders",
  source: { datasource: "primary", table: "orders", columns: ["order_number", "customer", "amount"] },
};

const page: Page = { id: "home", page_number: 1, name: "Home", path: "/", regions: [report] };

function view(extra: Partial<ReportView> = {}): ReportView {
  return {
    query: {
      sort: "-amount",
      filters: [
        { column: "amount", op: "gte", value: "100" },
        { column: "customer", op: "contains", value: "bu" },
      ],
      columns: ["order_number", "amount"],
    },
    params: [
      ["key", "9"],
      ["orders_sort", "-amount"],
      ["orders_f", "amount:gte:100"],
      ["orders_f", "customer:contains:bu"],
      ["orders_col", "order_number"],
      ["orders_col", "amount"],
    ],
    rows: {
      columns: ["order_number", "amount"],
      available: ["order_number", "customer", "amount"],
      rows: [["SO-1", 120]],
      page: 1,
      page_size: 25,
      has_more: false,
      total: 1,
    },
    ...extra,
  };
}

function ctx(v: ReportView, extra: Partial<RenderContext> = {}): RenderContext {
  return { appSlug: "demo", appName: "Demo", pagePaths: { home: "/" }, page, reports: { orders: v }, ...extra };
}

describe("interactive report toolbar (E06-013)", () => {
  it("shows only the chosen columns and lists the filters with links that remove them", () => {
    render(<PageRenderer ctx={ctx(view())} />);
    expect(screen.getAllByRole("columnheader").map((h) => h.textContent)).toEqual(["Order number", "Amount ▼"]);

    const filters = screen.getByRole("list", { name: "Orders filters" });
    expect(within(filters).getByText("Amount is at least 100")).toBeDefined();
    expect(screen.getByRole("link", { name: "Remove filter Amount is at least 100" }).getAttribute("href")).toBe(
      "/apps/demo?key=9&orders_sort=-amount&orders_f=customer%3Acontains%3Abu&orders_col=order_number&orders_col=amount",
    );
    expect(screen.getByRole("link", { name: "Clear filters" }).getAttribute("href")).toBe(
      "/apps/demo?key=9&orders_sort=-amount&orders_col=order_number&orders_col=amount",
    );
  });

  it("adds a filter with a GET form that keeps the rest of the view", () => {
    render(<PageRenderer ctx={ctx(view())} />);
    const form = screen.getByRole("form", { name: "Filter Orders" }) as HTMLFormElement;
    expect(form.method).toBe("get");
    const hidden = [...form.querySelectorAll<HTMLInputElement>('input[type="hidden"]')].map((i) => [i.name, i.value]);
    expect(hidden).toEqual([
      ["key", "9"],
      ["orders_sort", "-amount"],
      ["orders_f", "amount:gte:100"],
      ["orders_f", "customer:contains:bu"],
      ["orders_col", "order_number"],
      ["orders_col", "amount"],
    ]);
    const column = within(form).getByLabelText("Column") as HTMLSelectElement;
    expect(column.name).toBe("orders_fc");
    // Every available column, the hidden ones included.
    expect([...column.options].map((o) => o.value)).toEqual(["order_number", "customer", "amount"]);
    expect([...(within(form).getByLabelText("Operator") as HTMLSelectElement).options].map((o) => o.text)).toEqual([
      "equals",
      "contains",
      "is at least",
      "is at most",
    ]);
    expect((within(form).getByLabelText("Value") as HTMLInputElement).name).toBe("orders_fv");
  });

  it("chooses columns with checkboxes and marks the view as stated", () => {
    render(<PageRenderer ctx={ctx(view())} />);
    const form = screen.getByRole("form", { name: "Columns of Orders" }) as HTMLFormElement;
    const boxes = within(form).getAllByRole("checkbox") as HTMLInputElement[];
    expect(boxes.map((b) => [b.value, b.defaultChecked])).toEqual([
      ["order_number", true],
      ["customer", false],
      ["amount", true],
    ]);
    const hidden = [...form.querySelectorAll<HTMLInputElement>('input[type="hidden"]')].map((i) => i.name);
    expect(hidden).not.toContain("orders_col");
    expect(hidden).toContain("orders_v");
  });

  it("offers no saving without a signed-in user, and none on a plain report", () => {
    render(<PageRenderer ctx={ctx(view())} />);
    expect(screen.queryByRole("button", { name: "Save report" })).toBeNull();
    cleanup();
    const plain: Page = { ...page, regions: [{ ...report, type: "report" }] };
    render(<PageRenderer ctx={{ ...ctx(view()), page: plain }} />);
    expect(screen.queryByRole("form", { name: "Filter Orders" })).toBeNull();
    expect(screen.queryByRole("form", { name: "Columns of Orders" })).toBeNull();
  });

  it("saves the current view and resets to the defaults", async () => {
    const save = vi.fn(async (): Promise<ReportSettingsOutcome> => ({ ok: true }));
    const reset = vi.fn(async (): Promise<ReportSettingsOutcome> => ({ ok: true }));
    render(<PageRenderer ctx={ctx(view({ saved: true }), { reportSettings: { save, reset } })} />);
    expect(screen.getByText("Showing your saved report.")).toBeDefined();

    await act(async () => fireEvent.click(screen.getByRole("button", { name: "Save report" })));
    expect(save).toHaveBeenCalledWith("demo", "orders", {
      sort: "-amount",
      filters: [
        { column: "amount", op: "gte", value: "100" },
        { column: "customer", op: "contains", value: "bu" },
      ],
      columns: ["order_number", "amount"],
    });
    expect(screen.getByRole("status").textContent).toBe("Saved. The report opens this way for you.");

    await act(async () => fireEvent.click(screen.getByRole("button", { name: "Reset" })));
    expect(reset).toHaveBeenCalledWith("demo", "orders");
    expect(router.push).toHaveBeenCalledWith("/apps/demo?key=9");
    expect(router.refresh).toHaveBeenCalled();
  });

  it("shows why saving failed, and a notice when saved settings no longer fit", async () => {
    const save = vi.fn(async (): Promise<ReportSettingsOutcome> => ({ ok: false, message: "column `x` is not allowed" }));
    const reset = vi.fn(async (): Promise<ReportSettingsOutcome> => ({ ok: true }));
    const notice = "Your saved settings no longer fit this report, so it shows its defaults.";
    render(<PageRenderer ctx={ctx(view({ notice }), { reportSettings: { save, reset } })} />);
    expect(screen.getByText(notice)).toBeDefined();
    await act(async () => fireEvent.click(screen.getByRole("button", { name: "Save report" })));
    expect(screen.getAllByRole("status").map((s) => s.textContent)).toContain("column `x` is not allowed");
  });
});
