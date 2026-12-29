/**
 * URL state of report regions (E06-009, E06-013). Each report keeps its state in the page URL
 * under its region id, so links can be shared and several reports on one page keep their own:
 *
 * - `orders_page=2`, `orders_sort=-amount`, `orders_q=pending` (every report);
 * - `orders_f=amount:gte:1000` (repeated) column filters and `orders_col=amount` (repeated)
 *   shown columns (interactive reports); the filter form sends a new filter as
 *   `orders_fc` / `orders_fo` / `orders_fv`, which is read as one more filter;
 * - `orders_v=1` marks a URL that states the report's view even when nothing else is set, so
 *   an interactive report shows its defaults there and not the user's saved settings.
 *
 * The Rust server checks every value again (allowlisted columns, operators, typed values).
 */

export type FilterOp = "eq" | "contains" | "gte" | "lte";

export interface ReportFilter {
  column: string;
  op: FilterOp;
  value: string;
}

export interface ReportQuery {
  page?: number;
  sort?: string;
  q?: string;
  /** Column filters (interactive reports). */
  filters?: ReportFilter[];
  /** Shown columns (interactive reports); unset shows them all. */
  columns?: string[];
}

/** An interactive report's settings as the server saves them per user (ADR-0030). */
export interface ReportSettings {
  q?: string;
  sort?: string;
  filters?: ReportFilter[];
  columns?: string[];
}

export type SearchParams = Record<string, string | string[] | undefined>;
/** The page's search parameters in order, repeated ones included. */
export type ParamPairs = [string, string][];

export const FILTER_OPS: readonly FilterOp[] = ["eq", "contains", "gte", "lte"];
/** How each operator reads in the report's toolbar. */
export const FILTER_LABELS: Record<FilterOp, string> = {
  eq: "equals",
  contains: "contains",
  gte: "is at least",
  lte: "is at most",
};

const MAX_PAGE = 100_000;
const MAX_SEARCH = 200;
/** Most filters the web app keeps for one report (the server allows 20). */
export const MAX_FILTERS = 10;
const MAX_COLUMNS = 200;
const COLUMN = /^[A-Za-z_][A-Za-z0-9_]*$/;
const SORT = /^-?[A-Za-z_][A-Za-z0-9_]*$/;

function single(params: SearchParams, name: string): string | undefined {
  const value = params[name];
  return typeof value === "string" ? value : undefined;
}

function all(params: SearchParams, name: string): string[] {
  const value = params[name];
  if (value === undefined) return [];
  return Array.isArray(value) ? value : [value];
}

function isOp(op: string): op is FilterOp {
  return (FILTER_OPS as readonly string[]).includes(op);
}

/** A filter if every part is well-formed; values are trimmed and at most 200 characters. */
export function filterOf(column: string, op: string, value: string): ReportFilter | undefined {
  const v = value.trim();
  if (!COLUMN.test(column) || !isOp(op) || v === "" || v.length > MAX_SEARCH) return undefined;
  return { column, op, value: v };
}

function addFilter(filters: ReportFilter[], f: ReportFilter | undefined) {
  if (!f || filters.length >= MAX_FILTERS) return;
  if (filters.some((g) => g.column === f.column && g.op === f.op && g.value === f.value)) return;
  filters.push(f);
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

  const filters: ReportFilter[] = [];
  for (const raw of all(params, `${regionId}_f`)) {
    const [column, op, ...rest] = raw.split(":");
    if (column !== undefined && op !== undefined && rest.length > 0) addFilter(filters, filterOf(column, op, rest.join(":")));
  }
  const fc = single(params, `${regionId}_fc`);
  const fo = single(params, `${regionId}_fo`);
  const fv = single(params, `${regionId}_fv`);
  if (fc !== undefined && fo !== undefined && fv !== undefined) addFilter(filters, filterOf(fc, fo, fv));
  if (filters.length > 0) query.filters = filters;

  const columns = [...new Set(all(params, `${regionId}_col`).filter((c) => COLUMN.test(c)))].slice(0, MAX_COLUMNS);
  if (columns.length > 0) query.columns = columns;
  return query;
}

/** Whether the URL states this report's view (any of its parameters, the marker included). */
export function statesView(regionId: string, params: SearchParams): boolean {
  return Object.keys(params).some((name) => name.startsWith(`${regionId}_`) && params[name] !== undefined);
}

/** The page's search parameters as ordered pairs, every value of repeated ones kept. */
export function paramPairs(params: SearchParams): ParamPairs {
  const out: ParamPairs = [];
  for (const [name, value] of Object.entries(params)) {
    if (value === undefined) continue;
    for (const v of Array.isArray(value) ? value : [value]) out.push([name, v]);
  }
  return out;
}

/** The pairs without this report's own parameters. */
export function otherPairs(pairs: ParamPairs, regionId: string): ParamPairs {
  return pairs.filter(([name]) => !name.startsWith(`${regionId}_`));
}

/**
 * One report's state as URL pairs, in a fixed order. `marker` adds `_v=1` when nothing else
 * would be written, so the URL still states the view (interactive reports).
 */
export function queryPairs(regionId: string, query: ReportQuery, marker = false): ParamPairs {
  const out: ParamPairs = [];
  if (query.page !== undefined && query.page > 1) out.push([`${regionId}_page`, String(query.page)]);
  if (query.sort) out.push([`${regionId}_sort`, query.sort]);
  if (query.q) out.push([`${regionId}_q`, query.q]);
  for (const f of query.filters ?? []) out.push([`${regionId}_f`, `${f.column}:${f.op}:${f.value}`]);
  for (const c of query.columns ?? []) out.push([`${regionId}_col`, c]);
  if (marker && out.length === 0) out.push([`${regionId}_v`, "1"]);
  return out;
}

function href(base: string, pairs: ParamPairs): string {
  const query = new URLSearchParams(pairs).toString();
  return query ? `${base}?${query}` : base;
}

/**
 * A link to the same page with one report's state changed. Other parameters (other reports,
 * the form's `key`) are kept; a change to anything but the page starts again at page 1.
 * `marker` as in {@link queryPairs}.
 */
export function reportHref(
  base: string,
  pairs: ParamPairs,
  regionId: string,
  query: ReportQuery,
  change: ReportQuery,
  marker = false,
): string {
  const next: ReportQuery = { ...query, ...change };
  if (!("page" in change)) delete next.page;
  return href(base, [...otherPairs(pairs, regionId), ...queryPairs(regionId, next, marker)]);
}

/** A link to the page with the report's own parameters removed (its defaults, or saved settings). */
export function resetHref(base: string, pairs: ParamPairs, regionId: string): string {
  return href(base, otherPairs(pairs, regionId));
}

/** The saved form of a report's state (the page number is not saved). */
export function settingsOf(query: ReportQuery): ReportSettings {
  const s: ReportSettings = {};
  if (query.q) s.q = query.q;
  if (query.sort) s.sort = query.sort;
  if (query.filters?.length) s.filters = query.filters;
  if (query.columns?.length) s.columns = query.columns;
  return s;
}

/** A report's state from saved settings, dropping anything malformed. */
export function queryOf(settings: ReportSettings): ReportQuery {
  const params: SearchParams = {
    r_q: settings.q,
    r_sort: settings.sort,
    r_f: (settings.filters ?? []).map((f) => `${f.column}:${f.op}:${f.value}`),
    r_col: settings.columns ?? [],
  };
  return reportQuery("r", params);
}

/** Whether `settings` has the shape of saved settings (checked before it is sent on). */
export function isReportSettings(value: unknown): value is ReportSettings {
  if (typeof value !== "object" || value === null || Array.isArray(value)) return false;
  const s = value as Record<string, unknown>;
  if (Object.keys(s).some((k) => !["q", "sort", "filters", "columns"].includes(k))) return false;
  const text = (v: unknown, max: number) => v === undefined || (typeof v === "string" && v.length <= max);
  if (!text(s.q, MAX_SEARCH) || !text(s.sort, 1000)) return false;
  if (s.filters !== undefined) {
    if (!Array.isArray(s.filters) || s.filters.length > MAX_FILTERS) return false;
    for (const f of s.filters as unknown[]) {
      if (typeof f !== "object" || f === null) return false;
      const { column, op, value: v } = f as Record<string, unknown>;
      if (typeof column !== "string" || typeof op !== "string" || typeof v !== "string") return false;
      if (!filterOf(column, op, v)) return false;
    }
  }
  if (s.columns !== undefined) {
    if (!Array.isArray(s.columns) || s.columns.length > MAX_COLUMNS) return false;
    if (!(s.columns as unknown[]).every((c) => typeof c === "string" && COLUMN.test(c))) return false;
  }
  return true;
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
