/**
 * Which regions of a page read data when the page is shown: the form bound to a record (or a
 * filter form) and the report-like regions. Shared by the runtime and the Builder's draft
 * preview (#132), so both read the same regions.
 */

import type { Region } from "./metadata.generated";
import { querySource, tableSource } from "./sources";

/** The first region of the page that `matches`, nested ones included. */
function findRegion(regions: Region[] | undefined, matches: (region: Region) => boolean): Region | undefined {
  for (const region of regions ?? []) {
    if (matches(region)) return region;
    const nested = findRegion(region.regions, matches);
    if (nested) return nested;
  }
  return undefined;
}

/**
 * The page's form region with a table source (the server allows at most one), or else its
 * first plain region with items: a filter form whose values the page's query reports read
 * from the page state (#123).
 */
export function boundForm(regions: Region[] | undefined): { region: Region; filter: boolean } | undefined {
  const sourced = findRegion(regions, (r) => r.type === "form" && tableSource(r) !== undefined);
  if (sourced) return { region: sourced, filter: false };
  const filter = findRegion(regions, (r) => r.type === "region" && (r.items ?? []).length > 0);
  return filter ? { region: filter, filter: true } : undefined;
}

/** Regions that read rows like a report, nested ones included: reports (#123), and the charts,
 * KPIs and cards of dashboards (schema 1.6, E06-011/E06-014). */
const ROW_REGIONS: ReadonlySet<Region["type"]> = new Set(["report", "interactive_report", "chart", "kpi", "cards"]);

/** Report-like regions with a table or query source, nested ones included. */
export function reportRegions(regions: Region[] | undefined): Region[] {
  return (regions ?? []).flatMap((region) => [
    ...(ROW_REGIONS.has(region.type) && (tableSource(region) || querySource(region))
      ? [region]
      : []),
    ...reportRegions(region.regions),
  ]);
}

