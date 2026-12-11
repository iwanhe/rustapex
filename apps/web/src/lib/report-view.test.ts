import { describe, expect, it } from "vitest";

import { ariaSort, cellText, nextSort, plainParams, reportHref, reportQuery } from "./report-view";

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
});

describe("reportHref", () => {
  const params = { key: "7", orders_page: "2", orders_q: "budi", other_page: "4" };

  it("keeps other parameters and changes only this report", () => {
    expect(reportHref("/apps/shop", params, "orders", { page: 3 })).toBe(
      "/apps/shop?key=7&orders_page=3&orders_q=budi&other_page=4",
    );
  });

  it("starts again at page 1 when the sort or search changes", () => {
    expect(reportHref("/apps/shop", params, "orders", { sort: "amount" })).toBe(
      "/apps/shop?key=7&orders_q=budi&other_page=4&orders_sort=amount",
    );
    expect(reportHref("/apps/shop", { orders_q: "budi", orders_page: "2" }, "orders", { q: undefined })).toBe(
      "/apps/shop",
    );
  });

  it("encodes search text", () => {
    expect(reportHref("/apps/shop", {}, "orders", { q: "a&b=c" })).toBe("/apps/shop?orders_q=a%26b%3Dc");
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

  it("takes the first of repeated parameters", () => {
    expect(plainParams({ a: ["1", "2"], b: "3", c: undefined })).toEqual({ a: "1", b: "3" });
  });
});
