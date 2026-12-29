/**
 * Audit viewer (E07-013): the filters the Builder page sends to `GET /api/v1/audit` and its
 * CSV export, and how an entry is summarised. Pure functions, shared by the page, the export
 * route and their tests.
 */

/** One audit row as the server returns it. */
export interface AuditEntry {
  id: string;
  created_at: string;
  /** Application slug; `null` for platform and security events. */
  application: string | null;
  actor: string;
  actor_id: string | null;
  action: string;
  object_type: string;
  object_id: string | null;
  old_data: unknown;
  new_data: unknown;
  ip_address: string | null;
  correlation_id: string | null;
}

export interface AuditPage {
  entries: AuditEntry[];
  /** Pass as `before` for the next (older) page; `null` on the last page. */
  next_before: string | null;
}

/** Filter names, in the order the form shows them. */
export const AUDIT_FILTERS = ["application", "actor", "action", "object_type", "from", "to"] as const;
export type AuditFilter = (typeof AUDIT_FILTERS)[number];
export type AuditFilters = Partial<Record<AuditFilter, string>>;

const DATE = /^\d{4}-\d{2}-\d{2}$/;
const UUID = /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i;

/**
 * The known filters from a page's search parameters, trimmed and capped. Anything else (and
 * repeated values) is dropped, so the server never sees unknown parameters; dates that are not
 * `YYYY-MM-DD` are dropped too.
 */
export function auditFilters(params: Record<string, string | string[] | undefined>): AuditFilters {
  const out: AuditFilters = {};
  for (const name of AUDIT_FILTERS) {
    const raw = params[name];
    if (typeof raw !== "string") continue;
    const value = raw.trim().slice(0, 200);
    if (!value) continue;
    if ((name === "from" || name === "to") && !DATE.test(value)) continue;
    out[name] = value;
  }
  return out;
}

/** The `before` cursor from the search parameters, when it is an entry id. */
export function auditCursor(params: Record<string, string | string[] | undefined>): string | null {
  const raw = params.before;
  return typeof raw === "string" && UUID.test(raw) ? raw : null;
}

/** A query string (without `?`) for the filters, plus `before` when given. */
export function auditQuery(filters: AuditFilters, before: string | null = null): string {
  const q = new URLSearchParams();
  for (const name of AUDIT_FILTERS) {
    const v = filters[name];
    if (v) q.set(name, v);
  }
  if (before) q.set("before", before);
  return q.toString();
}

/** The object an entry is about, for the table: `type id`, or the type alone. */
export function auditObject(entry: AuditEntry): string {
  return entry.object_id ? `${entry.object_type} ${entry.object_id}` : entry.object_type;
}

/**
 * Old and new data as indented JSON text for the detail view; rendered as text, never as
 * markup. `null` when the entry carries none.
 */
export function auditData(value: unknown): string | null {
  if (value === null || value === undefined) return null;
  return JSON.stringify(value, null, 2);
}
