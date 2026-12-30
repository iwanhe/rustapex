import "server-only";

import { describeTable, listTables } from "@/lib/api";
import type { Page } from "@/lib/metadata.generated";

import type { ComponentRef } from "./design";
import { discoveryNeeds, tableKey, type Discovery } from "./inspector";

/**
 * What schema discovery knows about the tables and columns the inspector of `ref` offers
 * (E08-007, #131), for the Designer page and for the edit that saves the inspector's form, so
 * both build the same editors. Needs a reachable datasource; `failed` says some could not be
 * read (their pickers are free text, and the server checks the names when publishing).
 */
export async function loadDiscovery(slug: string, page: Page, ref: ComponentRef): Promise<{ discovery: Discovery; failed: boolean }> {
  const needs = discoveryNeeds(page, ref);
  const discovery: Discovery = { tables: {}, columns: {} };
  let failed = false;
  await Promise.all([
    ...[...new Set(needs.datasources.concat(needs.tables.map((t) => t.datasource)))].map(async (datasource) => {
      try {
        discovery.tables[datasource] = (await listTables(slug, datasource)).map((t) => t.name);
      } catch {
        failed = true;
      }
    }),
    ...needs.tables.map(async ({ datasource, table, schema }) => {
      try {
        discovery.columns[tableKey(datasource, table, schema)] = (await describeTable(slug, datasource, table, schema)).map((c) => c.name);
      } catch {
        failed = true;
      }
    }),
  ]);
  return { discovery, failed };
}
