import { describe, expect, it } from "vitest";

import { batchOf, editRows, missingRequired, newRow, placeErrors, type GridData } from "./grid";

const data: GridData = {
  region: "lines",
  master: "7",
  columns: [
    { name: "item", label: "Item", type: "text", required: true, read_only: false, hidden: false, lov: null },
    { name: "quantity", label: "Quantity", type: "number", required: true, read_only: false, hidden: false, lov: null },
    { name: "total", label: "Total", type: "display_only", required: false, read_only: true, hidden: false, lov: null },
  ],
  rows: [
    { key: "1", values: { item: "Laptop", quantity: "2", total: "30" }, version: { item: "Laptop", quantity: "2" } },
    { key: "2", values: { item: "Mouse", quantity: "1", total: "1" }, version: { item: "Mouse", quantity: "1" } },
    { key: "3", values: { item: "Desk", quantity: "1", total: "5" }, version: { item: "Desk", quantity: "1" } },
  ],
  has_more: false,
  max_rows: 50,
  insert: true,
  update: true,
  delete: true,
  lovs: {},
  validation_rules: [
    { id: "item_required", item: "item", type: "required", message: "Item is required." },
    { id: "quantity_required", item: "quantity", type: "required", message: "Quantity is required." },
  ],
};

describe("editable grid batches", () => {
  it("sends only what changed: new rows, changed columns and deleted rows", () => {
    const rows = editRows(data);
    rows[0].values.quantity = "4";
    rows[1].deleted = true;
    const added = newRow(data.columns, "n1");
    added.values.item = "Monitor";
    added.values.quantity = "1";
    const blank = newRow(data.columns, "n2");
    const dropped = newRow(data.columns, "n3");
    dropped.values.item = "Typo";
    dropped.deleted = true;
    const { batch, refs } = batchOf([...rows, added, blank, dropped], data.columns);
    expect(batch).toEqual({
      insert: [{ item: "Monitor", quantity: "1" }],
      update: [{ key: "1", values: { quantity: "4" }, expected: { item: "Laptop", quantity: "2" } }],
      delete: [{ key: "2", expected: { item: "Mouse", quantity: "1" } }],
    });
    expect(refs.get("n1")).toEqual({ change: "insert", index: 0 });
    expect(refs.has("3")).toBe(false);
    expect(refs.has("n2")).toBe(false);
  });

  it("never sends read-only columns, and clears a cell as null", () => {
    const rows = editRows(data);
    rows[0].values.total = "999";
    rows[2].values.item = "";
    const { batch } = batchOf(rows, data.columns);
    expect(batch.update).toEqual([{ key: "3", values: { item: null }, expected: { item: "Desk", quantity: "1" } }]);
  });

  it("checks required columns of new and changed rows only", () => {
    const rows = editRows(data);
    rows[2].values.item = "";
    rows[1].deleted = true;
    rows[1].values.item = "";
    const added = newRow(data.columns, "n1");
    added.values.quantity = "1";
    expect(missingRequired([...rows, added, newRow(data.columns, "n2")], data.columns, data.validation_rules)).toEqual({
      "3": { item: "Item is required." },
      n1: { item: "Item is required." },
    });
  });

  it("puts the server's errors on their rows", () => {
    const refs = new Map([
      ["n1", { change: "insert" as const, index: 0 }],
      ["1", { change: "update" as const, index: 0 }],
    ]);
    expect(
      placeErrors(
        [
          { item: "quantity", message: "Not a number.", row: { change: "insert", index: 0 } },
          { item: "item", message: "Too long.", row: { change: "update", index: 0 } },
          { item: "x", message: "Something else." },
        ],
        refs,
      ),
    ).toEqual({ byRow: { n1: { quantity: "Not a number." }, "1": { item: "Too long." } }, other: ["Something else."] });
  });
});
