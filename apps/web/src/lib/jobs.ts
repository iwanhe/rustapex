/**
 * Background jobs in the Builder (E02-008, ADR-0049): the filters the Jobs page sends to
 * `GET /api/v1/jobs`, and how a job is summarised. Pure functions, shared by the pages and
 * their tests.
 */

export type JobStatus = "queued" | "running" | "succeeded" | "dead";

/** One job as the server returns it. */
export interface Job {
  id: string;
  kind: string;
  payload: unknown;
  status: JobStatus;
  attempts: number;
  max_attempts: number;
  run_at: string;
  dedupe_key: string | null;
  locked_by: string | null;
  locked_until: string | null;
  last_error: string | null;
  created_at: string;
  started_at: string | null;
  finished_at: string | null;
  /** The application the job belongs to; `null` for the platform's own jobs. */
  application_id: string | null;
}

/** One entry of a job's trail. */
export interface JobEvent {
  id: number;
  job_id: string;
  attempt: number;
  /** `enqueued`, `started`, `succeeded`, `retry`, `expired`, `dead`, `requeued` or `deferred`. */
  event: string;
  worker: string | null;
  error: string | null;
  created_at: string;
}

export const JOB_STATUSES: readonly JobStatus[] = ["dead", "queued", "running", "succeeded"];

export interface JobFilters {
  /** Omitted: every status. */
  status?: JobStatus;
  kind?: string;
  /** An application's slug. */
  application?: string;
}

const KIND = /^[a-z0-9._-]{1,100}$/;
const SLUG = /^[a-z][a-z0-9-]{0,62}$/;
const UUID = /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i;

/**
 * The filters from a page's search parameters. Without a `status` the page shows dead jobs,
 * the ones that may need someone; `status=all` shows every status. Values that the server
 * would refuse are dropped.
 */
export function jobFilters(params: Record<string, string | string[] | undefined>): JobFilters {
  const one = (name: string): string | undefined => {
    const raw = params[name];
    return typeof raw === "string" ? raw.trim() : undefined;
  };
  const out: JobFilters = {};
  const status = one("status");
  if (status === undefined || status === "") out.status = "dead";
  else if ((JOB_STATUSES as readonly string[]).includes(status)) out.status = status as JobStatus;
  const kind = one("kind");
  if (kind && KIND.test(kind)) out.kind = kind;
  const application = one("application");
  if (application && SLUG.test(application)) out.application = application;
  return out;
}

/** The query string for `GET /api/v1/jobs` (without `?`). */
export function jobsQuery(filters: JobFilters, limit = 100): string {
  const q = new URLSearchParams();
  if (filters.status) q.set("status", filters.status);
  if (filters.kind) q.set("kind", filters.kind);
  if (filters.application) q.set("application", filters.application);
  q.set("limit", String(limit));
  return q.toString();
}

/** The Jobs page's own query string for `filters` (the status always shown, `all` for none). */
export function jobsPageQuery(filters: JobFilters): string {
  const q = new URLSearchParams();
  q.set("status", filters.status ?? "all");
  if (filters.kind) q.set("kind", filters.kind);
  if (filters.application) q.set("application", filters.application);
  return q.toString();
}

/** Whether `id` can be a job id (checked before it goes into a path). */
export function isJobId(id: string): boolean {
  return UUID.test(id);
}

/** The application job's id in the metadata (`app.job` payloads), if any. */
export function applicationJob(job: Job): string | null {
  if (job.kind !== "app.job" || typeof job.payload !== "object" || job.payload === null) return null;
  const name = (job.payload as Record<string, unknown>).job;
  return typeof name === "string" ? name : null;
}

/** Who a run of an application job is: the caller who queued it, or the schedule. */
export function runsAs(job: Job): string | null {
  if (job.kind !== "app.job" || typeof job.payload !== "object" || job.payload === null) return null;
  const runAs = (job.payload as Record<string, unknown>).run_as;
  if (runAs && typeof runAs === "object") {
    const username = (runAs as Record<string, unknown>).username;
    if (typeof username === "string") return username;
  }
  const name = applicationJob(job);
  return name ? `job:${name}` : null;
}

/** The payload as indented JSON text, for display (never as markup). */
export function payloadText(payload: unknown): string {
  try {
    return JSON.stringify(payload, null, 2) ?? "";
  } catch {
    return "";
  }
}
