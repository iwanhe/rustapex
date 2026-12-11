import { describe, expect, it } from "vitest";

import { declaredColumns, querySource, tableSource } from "./sources";

const table = { source: { datasource: "primary", table: "orders", columns: ["order_number", "amount"] } };
const builder = {
  source: {
    datasource: "primary",
    query: { type: "query_builder" as const, source: { table: "orders" }, select: ["id", "total"] as [string, ...string[]] },
  },
};
const sql = {
  source: { datasource: "primary", query: { type: "sql" as const, dialect: "postgres" as const, statement: "select 1" } },
};

describe("region sources", () => {
  it("tells table and query sources apart", () => {
    expect(tableSource(table)?.table).toBe("orders");
    expect(querySource(table)).toBeUndefined();
    expect(tableSource(builder)).toBeUndefined();
    expect(querySource(sql)?.query.type).toBe("sql");
    expect(tableSource({})).toBeUndefined();
    expect(querySource({})).toBeUndefined();
  });

  it("names declared report columns", () => {
    expect(declaredColumns(table)).toEqual(["order_number", "amount"]);
    expect(declaredColumns(builder)).toEqual(["id", "total"]);
    expect(declaredColumns(sql)).toEqual([]);
    expect(declaredColumns({ source: { datasource: "primary", table: "orders" } })).toEqual([]);
  });
});
