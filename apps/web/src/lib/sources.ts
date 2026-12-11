import type { QuerySource, Region, TableSource } from "./metadata.generated";

/** The region's table source, if it reads from a table. */
export function tableSource(region: Pick<Region, "source">): TableSource | undefined {
  const source = region.source;
  return source && "table" in source ? source : undefined;
}

/** The region's query source (schema 1.1), if it reads from a query. */
export function querySource(region: Pick<Region, "source">): QuerySource | undefined {
  const source = region.source;
  return source && "query" in source ? source : undefined;
}

/** Columns the metadata itself names for a report, before any rows are loaded. */
export function declaredColumns(region: Pick<Region, "source">): string[] {
  const table = tableSource(region);
  if (table) return table.columns ?? [];
  const query = querySource(region)?.query;
  return query?.type === "query_builder" ? query.select : [];
}
