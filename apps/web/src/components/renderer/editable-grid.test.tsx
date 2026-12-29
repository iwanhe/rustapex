import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import type { GridBatch, GridData } from "@/lib/grid";
import type { Region } from "@/lib/metadata.generated";
import type { GridSaveOutcome } from "@/lib/types";

import { EditableGrid } from "./editable-grid";

const router = vi.hoisted(() => ({ refresh: vi.fn() }));
vi.mock("next/navigation", () => ({ useRouter: () => router }));

afterEach(cleanup);
beforeEach(() => router.refresh.mockReset());

const region = { id: "lines", type: "editable_grid", title: "Lines" } as Region;

const data: GridData = {
  region: "lines",
  master: "7",
  columns: [
    { name: "item", label: "Item", type: "text", required: true, read_only: false, hidden: false, lov: null },
    {
      name: "unit",
      label: "Unit",
      type: "select",
      required: false,
      read_only: false,
      hidden: false,
      lov: { static: [{ value: "PCS", label: "Pieces" }] },
    },
  ],
  rows: [{ key: "1", values: { item: "<img src=x onerror=alert(1)>", unit: "PCS" }, version: { item: "x", unit: "PCS" } }],
  has_more: false,
  max_rows: 50,
  insert: true,
  update: true,
  delete: true,
  lovs: {},
  validation_rules: [{ id: "item_required", item: "item", type: "required", message: "Item is required." }],
};

describe("EditableGrid (E06-010)", () => {
  it("renders values as text, never as markup", () => {
    const { container } = render(<EditableGrid region={region} appSlug="demo" pagePath="/edit" data={data} save={vi.fn()} />);
    expect(container.querySelector("img")).toBeNull();
    expect(screen.getByLabelText("Item, row 1")).toHaveProperty("value", "<img src=x onerror=alert(1)>");
  });

  it("checks required cells, then saves the batch and reads the rows again", async () => {
    const save = vi.fn<(slug: string, region: string, path: string, batch: GridBatch) => Promise<GridSaveOutcome>>(
      async () => ({ ok: true, inserted: 1, updated: 0, deleted: 1 }),
    );
    render(<EditableGrid region={region} appSlug="demo" pagePath="/edit" data={data} save={save} />);
    fireEvent.click(screen.getByRole("button", { name: "Add row" }));
    fireEvent.change(screen.getByLabelText("Unit, row 2"), { target: { value: "PCS" } });
    fireEvent.click(screen.getByRole("button", { name: "Save rows" }));
    expect(screen.getByRole("alert").textContent).toContain("Correct the highlighted cells");
    expect(save).not.toHaveBeenCalled();

    fireEvent.change(screen.getByLabelText("Item, row 2"), { target: { value: "Mouse" } });
    fireEvent.click(screen.getByRole("button", { name: "Delete row 1" }));
    fireEvent.click(screen.getByRole("button", { name: "Save rows" }));
    await waitFor(() => expect(router.refresh).toHaveBeenCalled());
    expect(save.mock.calls[0][3]).toEqual({
      insert: [{ item: "Mouse", unit: "PCS" }],
      update: [],
      delete: [{ key: "1", expected: { item: "x", unit: "PCS" } }],
    });
    expect(screen.getByRole("status").textContent).toBe("Saved.");
  });

  it("shows the server's errors on their rows", async () => {
    const save = vi.fn(
      async (): Promise<GridSaveOutcome> => ({
        ok: false,
        message: "some items are not valid",
        errors: [{ item: "item", validation: "invalid_value", message: "Too long.", row: { change: "update", index: 0 } }],
      }),
    );
    render(<EditableGrid region={region} appSlug="demo" pagePath="/edit" data={data} save={save} />);
    fireEvent.change(screen.getByLabelText("Item, row 1"), { target: { value: "Changed" } });
    fireEvent.click(screen.getByRole("button", { name: "Save rows" }));
    await waitFor(() => expect(screen.getByText("Too long.")).toBeTruthy());
    expect(screen.getByLabelText("Item, row 1").getAttribute("aria-invalid")).toBe("true");
  });

  it("is read-only for a viewer who cannot save", () => {
    render(<EditableGrid region={region} appSlug="demo" pagePath="/edit" data={data} />);
    expect(screen.queryByRole("button", { name: "Save rows" })).toBeNull();
    expect(screen.queryByLabelText("Item, row 1")).toBeNull();
    expect(screen.getByText("Pieces")).toBeTruthy();
  });
});
