import { describe, expect, it } from "vitest";

import {
  ariaSort,
  cellText,
  isReportSettings,
  nextSort,
  paramPairs,
  queryOf,
  queryPairs,
  reportHref,
  reportQuery,
  resetHref,
  settingsOf,
  statesView,
} from "./report-view";

describe("reportQuery", () => {
  it("reads one region's page, sort and search", () => {
    expect(
      reportQuery("orders", { orders_page: "3", orders_sort: "-amount", orders_q: " budi ", other_page: "9" }),
    ).toEqual({ page: 3, sort: "-amount", q: "budi" });
  });

  it("drops malformed values instead of passing them on", () => {
    expect(
      reportQuery("orders", {
        orders_page: "1; drop table",
        orders_sort: "amount desc",
        orders_q: "   ",
      }),
    ).toEqual({});
    expect(reportQuery("orders", { orders_page: "0" })).toEqual({});
    expect(reportQuery("orders", { orders_page: "1" })).toEqual({});
    expect(reportQuery("orders", { orders_page: "9999999" })).toEqual({});
    expect(reportQuery("orders", { orders_sort: ["a", "b"] })).toEqual({});
    expect(reportQuery("orders", { orders_q: "x".repeat(500) }).q).toHaveLength(200);
  });

  it("reads column filters, the filter form's new filter and shown columns (E06-013)", () => {
    expect(
      reportQuery("orders", {
        orders_f: ["amount:gte:1000", "note:contains:a:b", "amount:gte:1000"],
        orders_fc: "status",
        orders_fo: "eq",
        orders_fv: " DRAFT ",
        orders_col: ["amount", "status", "amount"],
      }),
    ).toEqual({
      filters: [
        { column: "amount", op: "gte", value: "1000" },
        // A value may hold colons.
        { column: "note", op: "contains", value: "a:b" },
        { column: "status", op: "eq", value: "DRAFT" },
      ],
      columns: ["amount", "status"],
    });
  });

  it("drops malformed filters and columns", () => {
    expect(
      reportQuery("orders", {
        orders_f: ["amount:like:1", "x;drop:eq:1", "amount:eq:", "amount:eq", `a:eq:${"x".repeat(201)}`],
        orders_fc: "amount",
        orders_fo: "gte",
        orders_fv: "   ",
        orders_col: ["a b", "pg_sleep(1)"],
      }),
    ).toEqual({});
    const many = Array.from({ length: 15 }, (_, i) => `amount:gte:${i}`);
    expect(reportQuery("orders", { orders_f: many }).filters).toHaveLength(10);
  });
});

describe("URL state", () => {
  const pairs = paramPairs({ key: "7", orders_page: "2", orders_q: "budi", other_f: ["a:eq:1", "b:eq:2"] });

  it("keeps repeated parameters as pairs", () => {
    expect(pairs).toEqual([
      ["key", "7"],
      ["orders_page", "2"],
      ["orders_q", "budi"],
      ["other_f", "a:eq:1"],
      ["other_f", "b:eq:2"],
    ]);
  });

  it("tells whether the URL states a report's view", () => {
    expect(statesView("orders", { orders_v: "1" })).toBe(true);
    expect(statesView("orders", { orders_q: "" })).toBe(true);
    expect(statesView("orders", { other_q: "x", key: "1" })).toBe(false);
  });

  it("changes only this report and keeps the others' repeated parameters", () => {
    expect(reportHref("/apps/shop", pairs, "orders", { page: 2, q: "budi" }, { page: 3 })).toBe(
      "/apps/shop?key=7&other_f=a%3Aeq%3A1&other_f=b%3Aeq%3A2&orders_page=3&orders_q=budi",
    );
  });

  it("starts again at page 1 when anything but the page changes", () => {
    expect(reportHref("/apps/shop", [], "orders", { page: 2, q: "budi" }, { sort: "amount" })).toBe(
      "/apps/shop?orders_sort=amount&orders_q=budi",
    );
    expect(reportHref("/apps/shop", [], "orders", { page: 2, q: "budi" }, { q: undefined })).toBe("/apps/shop");
  });

  it("marks an interactive report's default view so saved settings do not replace it", () => {
    expect(reportHref("/apps/shop", [], "orders", { q: "budi" }, { q: undefined }, true)).toBe("/apps/shop?orders_v=1");
    expect(queryPairs("orders", { sort: "amount" }, true)).toEqual([["orders_sort", "amount"]]);
    expect(resetHref("/apps/shop", pairs, "orders")).toBe(
      "/apps/shop?key=7&other_f=a%3Aeq%3A1&other_f=b%3Aeq%3A2",
    );
  });

  it("writes filters and columns as repeated parameters", () => {
    expect(
      reportHref(
        "/r",
        [],
        "o",
        { filters: [{ column: "amount", op: "gte", value: "a&b" }] },
        { columns: ["amount", "status"] },
      ),
    ).toBe("/r?o_f=amount%3Agte%3Aa%26b&o_col=amount&o_col=status");
  });

  it("encodes search text", () => {
    expect(reportHref("/apps/shop", [], "orders", {}, { q: "a&b=c" })).toBe("/apps/shop?orders_q=a%26b%3Dc");
  });
});

describe("saved settings", () => {
  const query = {
    page: 4,
    sort: "-amount",
    q: "rack",
    filters: [{ column: "amount", op: "gte" as const, value: "10" }],
    columns: ["amount"],
  };

  it("saves everything but the page and reads it back", () => {
    const settings = settingsOf(query);
    expect(settings).toEqual({ sort: "-amount", q: "rack", filters: query.filters, columns: ["amount"] });
    expect(queryOf(settings)).toEqual({ ...query, page: undefined, columns: ["amount"] });
    expect(settingsOf({})).toEqual({});
  });

  it("drops malformed saved values", () => {
    expect(queryOf({ sort: "a b", columns: ["x;y"], filters: [{ column: "a", op: "eq", value: "" }] })).toEqual({});
  });

  it("checks the shape before settings are sent on", () => {
    expect(isReportSettings(settingsOf(query))).toBe(true);
    expect(isReportSettings({})).toBe(true);
    for (const bad of [
      null,
      [],
      "x",
      { page_size: 1 },
      { q: 1 },
      { q: "x".repeat(201) },
      { filters: [{ column: "a", op: "like", value: "1" }] },
      { filters: "a:eq:1" },
      { columns: ["a b"] },
    ]) {
      expect(isReportSettings(bad)).toBe(false);
    }
  });
});

describe("sorting and cells", () => {
  it("sorts ascending first, then descending", () => {
    expect(nextSort(undefined, "amount")).toBe("amount");
    expect(nextSort("amount", "amount")).toBe("-amount");
    expect(nextSort("-amount", "amount")).toBe("amount");
    expect(ariaSort("amount", "amount")).toBe("ascending");
    expect(ariaSort("-amount", "amount")).toBe("descending");
    expect(ariaSort("status", "amount")).toBe("none");
  });

  it("shows empty and boolean cells as text", () => {
    expect([null, "", true, false, 0, "x"].map(cellText)).toEqual(["—", "—", "Yes", "No", "0", "x"]);
  });
});
