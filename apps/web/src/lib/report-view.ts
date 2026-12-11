/**
 * URL state of report regions (E06-009). Each report keeps its page, sort and search in
 * the page URL under its region id (`request_report_page=2`, `request_report_sort=-amount`,
 * `request_report_q=pending`), so links can be shared and several reports on one page keep
 * their own state. The Rust server checks every value again (allowlisted columns, bounds).
 */

export interface ReportQuery {
  page?: number;
  sort?: string;
  q?: string;
}

export type SearchParams = Record<string, string | string[] | undefined>;

const MAX_PAGE = 100_000;
const MAX_SEARCH = 200;
const SORT = /^-?[A-Za-z_][A-Za-z0-9_]*$/;

function single(params: SearchParams, name: string): string | undefined {
  const value = params[name];
  return typeof value === "string" ? value : undefined;
}

/** Reads one report's state from the page's search parameters, dropping anything malformed. */
export function reportQuery(regionId: string, params: SearchParams): ReportQuery {
  const query: ReportQuery = {};
  const page = single(params, `${regionId}_page`);
  if (page && /^\d{1,6}$/.test(page)) {
    const n = Number(page);
    if (n > 1 && n <= MAX_PAGE) query.page = n;
  }
  const sort = single(params, `${regionId}_sort`);
  if (sort && SORT.test(sort)) query.sort = sort;
  const q = single(params, `${regionId}_q`)?.trim();
  if (q) query.q = q.slice(0, MAX_SEARCH);
  return query;
}

/** The page's other search parameters, as single values (repeated ones keep their first). */
export function plainParams(params: SearchParams): Record<string, string> {
  const out: Record<string, string> = {};
  for (const [name, value] of Object.entries(params)) {
    const v = Array.isArray(value) ? value[0] : value;
    if (v !== undefined) out[name] = v;
  }
  return out;
}

/**
 * A link to the same page with one report's state changed. Other parameters (other
 * reports, the form's `key`) are kept; a changed sort or search starts again at page 1.
 */
export function reportHref(
  base: string,
  params: Record<string, string>,
  regionId: string,
  change: ReportQuery,
): string {
  const next = new URLSearchParams(params);
  const set = (name: string, value: string | undefined) => {
    if (value === undefined || value === "") next.delete(`${regionId}_${name}`);
    else next.set(`${regionId}_${name}`, value);
  };
  if ("sort" in change) set("sort", change.sort);
  if ("q" in change) set("q", change.q);
  const page = "page" in change ? change.page : "sort" in change || "q" in change ? 1 : undefined;
  if (page !== undefined) set("page", page > 1 ? String(page) : undefined);
  const query = next.toString();
  return query ? `${base}?${query}` : base;
}

/** The sort a column header switches to: ascending first, then descending. */
export function nextSort(current: string | undefined, column: string): string {
  return current === column ? `-${column}` : column;
}

/** `aria-sort` of a column header. */
export function ariaSort(current: string | undefined, column: string): "ascending" | "descending" | "none" {
  if (current === column) return "ascending";
  if (current === `-${column}`) return "descending";
  return "none";
}

/** A cell value as text; empty cells read as an em dash. */
export function cellText(value: string | number | boolean | null | undefined): string {
  if (value === null || value === undefined || value === "") return "—";
  if (typeof value === "boolean") return value ? "Yes" : "No";
  return String(value);
}
