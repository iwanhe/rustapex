import "server-only";

import { cookies, headers } from "next/headers";

import { SESSION_COOKIE, parseSessionCookie, type SessionCookie } from "./auth-shared";
import type { AuditPage } from "./audit";
import type { Definition, MetadataIssue } from "./builder/definition";
import type { GridBatch, GridData } from "./grid";
import type { Job, JobEvent } from "./jobs";
import type { Page } from "./metadata.generated";
import type { ReportQuery, ReportSettings } from "./report-view";
import type {
  AppShell,
  ApplicationSummary,
  InboxTask,
  ItemError,
  LovPage,
  Delegation,
  PageWorkflow,
  WorkflowHistory,
  PageState,
  ReportRows,
  GridSaveOutcome,
  UploadOutcome,
  RuntimePageEntry,
  SubmitOutcome,
  TaskDecision,
  VersionInfo,
  WorkflowAction,
  WorkflowOutcome,
} from "./types";

/**
 * Server-side client for the RustAPEX Rust server.
 *
 * Runs only on the Next.js server. Every call acts as the signed-in browser user: the
 * session cookie is forwarded and the Rust server applies that user's platform role
 * (Builder) or application roles (runtime). The web app holds no credentials of its own.
 */

const baseUrl = () => (process.env.RUSTAPEX_API_URL ?? "http://localhost:8080").replace(/\/$/, "");

export class ApiError extends Error {
  constructor(
    readonly status: number,
    readonly code: string,
    message: string,
    /** The server's `x-request-id` for the failed call, for support. */
    readonly requestId: string | null = null,
    /** Metadata validation findings (`invalid_metadata`, 422), located by path. */
    readonly issues: MetadataIssue[] = [],
  ) {
    super(message);
    this.name = "ApiError";
  }
}

/**
 * Headers that carry the browser's identity to the Rust server: the session cookie (only
 * ours, never other cookies), the client address chain and the user agent. The server
 * believes `X-Forwarded-For` only from proxies listed in `RUSTAPEX_TRUSTED_PROXIES`.
 */
async function forwardedHeaders(withSession: boolean): Promise<Record<string, string>> {
  const incoming = await headers();
  const out: Record<string, string> = {};
  const forwardedFor = incoming.get("x-forwarded-for");
  if (forwardedFor) out["x-forwarded-for"] = forwardedFor;
  const userAgent = incoming.get("user-agent");
  if (userAgent) out["user-agent"] = userAgent;
  // Set by the proxy for runtime pages, so server logs and the error page share one id.
  const requestId = incoming.get("x-request-id");
  if (requestId && /^[0-9a-f-]{36}$/.test(requestId)) out["x-request-id"] = requestId;
  if (withSession) {
    const token = (await cookies()).get(SESSION_COOKIE)?.value;
    if (token && /^[0-9a-f]{64}$/.test(token)) out.cookie = `${SESSION_COOKIE}=${token}`;
  }
  return out;
}

interface RequestInit2 {
  /** Forward the browser's session cookie (Builder, runtime and auth calls). */
  session?: boolean;
  method?: "GET" | "POST" | "PUT" | "DELETE";
  body?: unknown;
  extraHeaders?: Record<string, string>;
}

async function send(path: string, init: RequestInit2 = {}): Promise<Response> {
  const headers: Record<string, string> = {
    accept: "application/json",
    ...(await forwardedHeaders(init.session ?? false)),
    ...init.extraHeaders,
  };
  if (init.body !== undefined) headers["content-type"] = "application/json";

  try {
    return await fetch(`${baseUrl()}${path}`, {
      method: init.method ?? "GET",
      headers,
      body: init.body === undefined ? undefined : JSON.stringify(init.body),
      cache: "no-store",
      redirect: "manual",
    });
  } catch {
    throw new ApiError(
      502,
      "server_unreachable",
      `RustAPEX server is not reachable at ${baseUrl()}`,
      headers["x-request-id"] ?? null,
    );
  }
}

async function failure(res: Response): Promise<ApiError> {
  return failureFrom(res, (await res.json().catch(() => null)) as ErrorBody | null);
}

interface ErrorBody {
  error?: { code?: string; message?: string; items?: ItemError[]; issues?: MetadataIssue[] };
}

function failureFrom(res: Response, body: ErrorBody | null): ApiError {
  return new ApiError(
    res.status,
    body?.error?.code ?? "error",
    body?.error?.message ?? res.statusText,
    res.headers.get("x-request-id"),
    Array.isArray(body?.error?.issues) ? body.error.issues : [],
  );
}

async function request<T>(path: string, init: RequestInit2 = {}): Promise<T> {
  const res = await send(path, init);
  if (!res.ok) {
    throw await failure(res);
  }
  return (await res.json()) as T;
}

const enc = encodeURIComponent;

// --- platform API (builder): needs a platform role ------------------------------------

/** One page of the audit trail (`audit:read`); `query` comes from `auditQuery`. */
export async function listAudit(query: string): Promise<AuditPage> {
  return request<AuditPage>(`/api/v1/audit${query ? `?${query}` : ""}`, { session: true });
}

/**
 * The audit trail as CSV (`audit:read`), at most 10,000 rows. Returns the server's response
 * so the route can stream it with its headers; failures throw like any other call.
 */
export async function exportAudit(query: string): Promise<Response> {
  const res = await send(`/api/v1/audit/export${query ? `?${query}` : ""}`, {
    session: true,
    extraHeaders: { accept: "text/csv" },
  });
  if (!res.ok) throw await failure(res);
  return res;
}

/** Background jobs, newest first (`apps:read`); `query` comes from `jobsQuery`. */
export async function listJobs(query: string): Promise<Job[]> {
  const body = await request<{ jobs: Job[] }>(`/api/v1/jobs${query ? `?${query}` : ""}`, { session: true });
  return body.jobs;
}

/** One job and its trail (`apps:read`). */
export async function getJob(id: string): Promise<{ job: Job; events: JobEvent[] }> {
  return request(`/api/v1/jobs/${enc(id)}`, { session: true });
}

/**
 * Queues a dead job again (`jobs:manage`, audited as `job_requeued`). `maxAttempts` omitted:
 * the job's old budget.
 */
export async function requeueJob(id: string, csrfToken: string, maxAttempts?: number): Promise<Job> {
  const body = await request<{ job: Job }>(`/api/v1/jobs/${enc(id)}/requeue`, {
    method: "POST",
    session: true,
    body: maxAttempts === undefined ? {} : { max_attempts: maxAttempts },
    extraHeaders: { "x-csrf-token": csrfToken },
  });
  return body.job;
}

export async function listApplications(): Promise<ApplicationSummary[]> {
  const body = await request<{ applications: ApplicationSummary[] }>("/api/v1/applications", { session: true });
  return body.applications;
}

export async function getApplication(
  slug: string,
): Promise<{ application: ApplicationSummary; versions: VersionInfo[] }> {
  return request(`/api/v1/applications/${enc(slug)}`, { session: true });
}

/** One user's values of one attribute (E07-012). */
export interface UserAttributeValues {
  username: string;
  name: string;
  values: string[];
}

/** The attribute names the published version declares, and every value set (`apps:read`). */
export interface AttributeList {
  declared: string[];
  attributes: UserAttributeValues[];
}

export async function getAttributes(slug: string): Promise<AttributeList> {
  return request(`/api/v1/applications/${enc(slug)}/attributes`, { session: true });
}

/** Replaces a user's values of an attribute (`roles:manage`); audited by the server. */
export async function setAttribute(
  slug: string,
  csrfToken: string,
  name: string,
  username: string,
  values: string[],
): Promise<UserAttributeValues> {
  return request(`/api/v1/applications/${enc(slug)}/attributes/${enc(name)}/users/${enc(username)}`, {
    method: "PUT",
    session: true,
    body: { values },
    extraHeaders: { "x-csrf-token": csrfToken },
  });
}

/** Removes a user's values of an attribute (`roles:manage`). */
export async function removeAttribute(slug: string, csrfToken: string, name: string, username: string): Promise<void> {
  const res = await send(`/api/v1/applications/${enc(slug)}/attributes/${enc(name)}/users/${enc(username)}`, {
    method: "DELETE",
    session: true,
    extraHeaders: { "x-csrf-token": csrfToken },
  });
  if (!res.ok) throw await failure(res);
}

/** A version's definition with the checksum the server stores for it. */
export interface DefinitionRecord {
  definition: Definition;
  revision: number;
  checksum: string;
}

/** The definition of one revision (`apps:read`), parsed from the JSON export. */
export async function getDefinition(slug: string, revision: number): Promise<DefinitionRecord> {
  const res = await send(`/api/v1/applications/${enc(slug)}/export?format=json&revision=${revision}`, {
    session: true,
  });
  if (!res.ok) throw await failure(res);
  return {
    definition: (await res.json()) as Definition,
    revision: Number(res.headers.get("x-rustapex-revision") ?? revision),
    checksum: res.headers.get("x-rustapex-checksum") ?? "",
  };
}

/** The YAML export of one revision, as the CLI writes it (read-only Metadata tab). */
export async function getDefinitionYaml(slug: string, revision: number): Promise<string> {
  const res = await send(`/api/v1/applications/${enc(slug)}/export?format=yaml&revision=${revision}`, {
    session: true,
    extraHeaders: { accept: "application/yaml" },
  });
  if (!res.ok) throw await failure(res);
  return res.text();
}

/** A table or view of an application datasource (schema discovery, `apps:write`). */
export interface DiscoveredTable {
  schema: string;
  name: string;
  kind: "table" | "view";
}

export interface DiscoveredColumn {
  name: string;
  data_type: string;
  nullable: boolean;
  primary_key: boolean;
  /** The column has a default or is an identity column. */
  has_default?: boolean;
  /** The database computes the column (`generated always as`). */
  generated?: boolean;
  /** The column the single-column foreign key points at, if any. */
  references?: { schema: string; table: string; column: string };
}

/** The tables and views a datasource exposes, for the Inspector's pickers (E08-007). */
export async function listTables(slug: string, datasource: string): Promise<DiscoveredTable[]> {
  const body = await request<{ tables: DiscoveredTable[] }>(
    `/api/v1/applications/${enc(slug)}/datasources/${enc(datasource)}/tables`,
    { session: true },
  );
  return body.tables;
}

/** The columns of one table of a datasource, for the Inspector's pickers (E08-007). */
export async function describeTable(
  slug: string,
  datasource: string,
  table: string,
  schema?: string,
): Promise<DiscoveredColumn[]> {
  const query = schema ? `?schema=${enc(schema)}` : "";
  const body = await request<{ table: { columns: DiscoveredColumn[] } }>(
    `/api/v1/applications/${enc(slug)}/datasources/${enc(datasource)}/tables/${enc(table)}${query}`,
    { session: true },
  );
  return body.table.columns;
}

/** Result of a write: the version the server stored. */
export interface SavedVersion {
  slug: string;
  version: VersionInfo;
  unchanged?: boolean;
}

/** Creates an application from a definition: draft r1 (`apps:write`). */
export async function createApplication(csrfToken: string, definition: Definition): Promise<SavedVersion> {
  return request("/api/v1/applications", {
    method: "POST",
    session: true,
    body: definition,
    extraHeaders: { "x-csrf-token": csrfToken },
  });
}

/**
 * Saves the draft. `baseChecksum` is the checksum of the version the edit started from; the
 * server refuses the save with 412 when the draft changed in the meantime.
 */
export async function saveDraft(
  slug: string,
  csrfToken: string,
  definition: Definition,
  baseChecksum: string,
): Promise<SavedVersion> {
  return request(`/api/v1/applications/${enc(slug)}/draft`, {
    method: "PUT",
    session: true,
    body: definition,
    extraHeaders: { "x-csrf-token": csrfToken, "if-match": `"${baseChecksum}"` },
  });
}

/** Publishes the draft whose checksum the user reviewed (`If-Match`). */
export async function publishApplication(slug: string, csrfToken: string, draftChecksum: string): Promise<SavedVersion> {
  return request(`/api/v1/applications/${enc(slug)}/publish`, {
    method: "POST",
    session: true,
    extraHeaders: { "x-csrf-token": csrfToken, "if-match": `"${draftChecksum}"` },
  });
}

/** What `POST /generate` needs: the datasource, the table, and optionally how to declare it. */
export interface GenerateRequest {
  datasource: string;
  table: string;
  schema?: string;
  connection_secret?: string;
  /** A table (same schema) whose foreign key points to `table`'s key: master-detail (#134). */
  detail?: string;
}

/** The pages the generator added to the draft (E08-012). */
export interface GeneratedPages extends SavedVersion {
  report_page: string;
  form_page: string;
  /** The form page's report of the record's detail rows, when a detail table was given. */
  detail_region?: string | null;
  skipped: string[];
}

/**
 * Adds a report page and a form page for a table to the draft. `baseChecksum` is the checksum of
 * the version the user looked at; the server refuses with 412 when the draft changed since.
 */
export async function generatePages(
  slug: string,
  csrfToken: string,
  body: GenerateRequest,
  baseChecksum: string,
): Promise<GeneratedPages> {
  return request(`/api/v1/applications/${enc(slug)}/generate`, {
    method: "POST",
    session: true,
    body,
    extraHeaders: { "x-csrf-token": csrfToken, "if-match": `"${baseChecksum}"` },
  });
}

/** Whether AI drafts are on (E13, ADR-0042), with which model, and whether the user may ask. */
export interface AiStatus {
  enabled: boolean;
  allowed: boolean;
  provider?: string;
  model?: string;
  max_prompt_chars?: number;
  max_tables?: number;
}

/** `GET /api/v1/ai`; needs a signed-in user (`apps:read`). */
export async function getAiStatus(): Promise<AiStatus> {
  return request("/api/v1/ai", { session: true });
}

/** What `POST /applications/{slug}/ai` takes: the instruction, the tables to describe, the page. */
export interface AiChangeRequest {
  prompt: string;
  tables?: string[];
  datasource?: string;
  schema?: string;
  /** Limits the change to this page (the Page Designer's region generation, E08-014). */
  page?: string;
}

/** A valid AI proposal: the canonical document, not saved. */
export interface AiProposal {
  valid: true;
  saved: boolean;
  checksum: string;
  document: Definition;
  ai: { model: string; attempts: unknown[]; usage: { input_tokens?: number; output_tokens?: number } };
}

/**
 * Asks AI for a change of the editable version and gets the proposal back without saving it
 * (`save: false`), so the user reviews it first. `baseChecksum` is the version the user looked
 * at; the server answers 412 when the draft changed since, before asking the model.
 */
export async function proposeWithAi(
  slug: string,
  csrfToken: string,
  body: AiChangeRequest,
  baseChecksum: string,
): Promise<AiProposal> {
  return request(`/api/v1/applications/${enc(slug)}/ai`, {
    method: "POST",
    session: true,
    body: { ...body, save: false },
    extraHeaders: { "x-csrf-token": csrfToken, "if-match": `"${baseChecksum}"` },
  });
}

/** Makes a superseded revision live again. */
export async function rollbackApplication(slug: string, csrfToken: string, revision: number): Promise<SavedVersion> {
  return request(`/api/v1/applications/${enc(slug)}/rollback`, {
    method: "POST",
    session: true,
    body: { revision },
    extraHeaders: { "x-csrf-token": csrfToken },
  });
}

// --- runtime API ---------------------------------------------------------------------

export async function getAppShell(
  slug: string,
): Promise<{ application: AppShell; pages: RuntimePageEntry[]; revision: number }> {
  return request(`/api/v1/runtime/apps/${enc(slug)}`, { session: true });
}

export async function getRuntimePage(
  slug: string,
  path: string,
): Promise<{ application: AppShell; page: Page; revision: number; checksum: string }> {
  return request(`/api/v1/runtime/apps/${enc(slug)}/page?path=${enc(path)}`, { session: true });
}

/**
 * Binds a page to a record (`key`) or to a new record and reads its item values (E04-007).
 * The server keeps the binding in the session; the browser never sends the key back.
 */
export async function getPageState(slug: string, path: string, key?: string): Promise<PageState> {
  const query = new URLSearchParams({ path });
  if (key) query.set("key", key);
  return request(`/api/v1/runtime/apps/${enc(slug)}/page/state?${query.toString()}`, { session: true });
}

/** The rows endpoints' query for a report's view. */
function rowsQuery(query: ReportQuery): string {
  const params = new URLSearchParams({ total: "true" });
  if (query.page && query.page > 1) params.set("page", String(query.page));
  if (query.sort) params.set("sort", query.sort);
  if (query.q) params.set("q", query.q);
  for (const f of query.filters ?? []) params.append("filter", `${f.column}:${f.op}:${f.value}`);
  if (query.columns?.length) params.set("columns", query.columns.join(","));
  return params.toString();
}

/** One page of a report region's rows, with the total row count. */
export async function getRegionRows(slug: string, regionId: string, query: ReportQuery): Promise<ReportRows> {
  return request(`/api/v1/runtime/apps/${enc(slug)}/regions/${enc(regionId)}/rows?${rowsQuery(query)}`, {
    session: true,
  });
}

const previewPath = (slug: string) => `/api/v1/applications/${enc(slug)}/preview`;

/**
 * Rows of a report-like region of the version the Builder edits, for the draft preview (#132):
 * read with the visitor's session, so the server checks `apps:read` and applies the visitor's
 * own application roles and row policies.
 */
export async function getPreviewRows(slug: string, regionId: string, query: ReportQuery): Promise<ReportRows> {
  return request(`${previewPath(slug)}/regions/${enc(regionId)}/rows?${rowsQuery(query)}`, { session: true });
}

/** The item values of a page of the version the Builder edits, for the draft preview (#132). */
export async function getPreviewState(slug: string, pageId: string, key?: string): Promise<PageState> {
  const query = key ? `?${new URLSearchParams({ key }).toString()}` : "";
  return request(`${previewPath(slug)}/pages/${enc(pageId)}/state${query}`, { session: true });
}

/** Sends a submit from the draft preview, which the server always refuses (#132): its message. */
export async function submitPreview(slug: string, pageId: string, csrfToken: string, body: unknown): Promise<string> {
  const res = await send(`${previewPath(slug)}/pages/${enc(pageId)}/submit`, {
    method: "POST",
    session: true,
    body,
    extraHeaders: { "x-csrf-token": csrfToken },
  });
  const json = (await res.json().catch(() => null)) as ErrorBody | null;
  return json?.error?.message ?? "The preview does not save data.";
}

const settingsPath = (slug: string, regionId: string) =>
  `/api/v1/runtime/apps/${enc(slug)}/regions/${enc(regionId)}/settings`;

/** The signed-in user's saved settings of an interactive report, or null (E06-013). */
export async function getReportSettings(slug: string, regionId: string): Promise<ReportSettings | null> {
  const body = await request<{ settings: ReportSettings | null }>(settingsPath(slug, regionId), { session: true });
  return body.settings;
}

/** Saves the user's settings of an interactive report; the server runs the report to check them. */
export async function putReportSettings(
  slug: string,
  regionId: string,
  csrfToken: string,
  settings: ReportSettings,
): Promise<ReportSettings> {
  const res = await send(settingsPath(slug, regionId), {
    method: "PUT",
    session: true,
    body: { settings },
    extraHeaders: { "x-csrf-token": csrfToken },
  });
  if (!res.ok) throw await failure(res);
  return ((await res.json()) as { settings: ReportSettings }).settings;
}

/** Deletes the user's saved settings of an interactive report. */
export async function deleteReportSettings(slug: string, regionId: string, csrfToken: string): Promise<void> {
  const res = await send(settingsPath(slug, regionId), {
    method: "DELETE",
    session: true,
    extraHeaders: { "x-csrf-token": csrfToken },
  });
  if (!res.ok) throw await failure(res);
}

/** Searches the list of values of a page item (`P2_DEPARTMENT_ID`) by label (E06-012). */
export async function getLov(
  slug: string,
  path: string,
  item: string,
  search: string,
  parents: Record<string, string> = {},
): Promise<LovPage> {
  const params = new URLSearchParams({ path, item });
  if (search) params.set("search", search);
  // Values of the items the list depends on, as the user has them now (#122); the server
  // accepts only the list's own parents that the viewer can change.
  for (const [parent, value] of Object.entries(parents)) params.set(parent, value);
  return request(`/api/v1/runtime/apps/${enc(slug)}/page/lov?${params.toString()}`, { session: true });
}

/**
 * Submits a page with a button (E04-011). Validation failures come back as item errors;
 * any other failure throws an {@link ApiError}.
 */
export async function submitPage(
  slug: string,
  csrfToken: string,
  body: { path: string; button: string; items: Record<string, unknown> },
): Promise<SubmitOutcome> {
  const res = await send(`/api/v1/runtime/apps/${enc(slug)}/page/submit`, {
    method: "POST",
    session: true,
    body,
    extraHeaders: { "x-csrf-token": csrfToken },
  });
  const json = (await res.json().catch(() => null)) as (ErrorBody & Record<string, unknown>) | null;
  if (res.status === 422 && json?.error?.code === "validation_failed") {
    return { ok: false, errors: json.error.items ?? [], message: json.error.message ?? "Some items are not valid." };
  }
  if (!res.ok || json === null) throw failureFrom(res, json);
  return {
    ok: true,
    operation: json.operation as Extract<SubmitOutcome, { ok: true }>["operation"],
    key: (json.key as string | null) ?? null,
    items: (json.items as Extract<SubmitOutcome, { ok: true }>["items"]) ?? null,
    files: (json.files as Extract<SubmitOutcome, { ok: true }>["files"]) ?? {},
    redirect: (json.redirect as string | null) ?? null,
  };
}

// --- editable grids (E06-010) and files (E06-015) ------------------------------------------

const gridPath = (slug: string, regionId: string) =>
  `/api/v1/runtime/apps/${enc(slug)}/regions/${enc(regionId)}/grid`;

/** An editable grid's columns and rows; the master is the record the page state opened. */
export async function getGrid(slug: string, regionId: string, path: string): Promise<GridData> {
  return request(`${gridPath(slug, regionId)}?${new URLSearchParams({ path }).toString()}`, { session: true });
}

/** Saves a grid's batch in one transaction; validation errors come back with their rows. */
export async function saveGrid(
  slug: string,
  regionId: string,
  csrfToken: string,
  body: GridBatch & { path: string },
): Promise<GridSaveOutcome> {
  const res = await send(gridPath(slug, regionId), {
    method: "POST",
    session: true,
    body,
    extraHeaders: { "x-csrf-token": csrfToken },
  });
  const json = (await res.json().catch(() => null)) as (ErrorBody & Record<string, unknown>) | null;
  if (res.status === 422 && json?.error?.code === "validation_failed") {
    return { ok: false, errors: json.error.items ?? [], message: json.error.message ?? "Some rows are not valid." };
  }
  if (!res.ok || json === null) throw failureFrom(res, json);
  return {
    ok: true,
    inserted: Number(json.inserted ?? 0),
    updated: Number(json.updated ?? 0),
    deleted: Number(json.deleted ?? 0),
  };
}

/** Sends a file's bytes for a file item; the server checks its size, type and content. */
export async function uploadFile(
  slug: string,
  csrfToken: string,
  target: { path: string; item: string; name: string },
  bytes: ArrayBuffer,
): Promise<UploadOutcome> {
  const headers: Record<string, string> = {
    accept: "application/json",
    ...(await forwardedHeaders(true)),
    "content-type": "application/octet-stream",
    "x-csrf-token": csrfToken,
  };
  let res: Response;
  try {
    res = await fetch(`${baseUrl()}/api/v1/runtime/apps/${enc(slug)}/files?${new URLSearchParams(target).toString()}`, {
      method: "POST",
      headers,
      body: bytes,
      cache: "no-store",
      redirect: "manual",
    });
  } catch {
    throw new ApiError(502, "server_unreachable", `RustAPEX server is not reachable at ${baseUrl()}`, null);
  }
  const json = (await res.json().catch(() => null)) as (ErrorBody & Record<string, unknown>) | null;
  if (res.status === 422 && json?.error?.code === "validation_failed") {
    return { ok: false, message: json.error.items?.[0]?.message ?? json.error.message ?? "The file was refused." };
  }
  if (!res.ok || json === null) throw failureFrom(res, json);
  return {
    ok: true,
    id: String(json.id),
    name: String(json.name),
    size: Number(json.size),
    content_type: String(json.content_type),
  };
}

/** A stored file through its signed link; the server checks the link, not the session. */
export async function downloadFile(slug: string, id: string, expires: string, signature: string): Promise<Response> {
  const query = new URLSearchParams({ expires, signature });
  const res = await send(`/api/v1/runtime/apps/${enc(slug)}/files/${enc(id)}?${query.toString()}`, {
    extraHeaders: { accept: "*/*" },
  });
  if (!res.ok) throw await failure(res);
  return res;
}

// --- workflow (E09-003) ------------------------------------------------------------------

/** Open tasks the signed-in viewer may decide. */
export async function getInbox(slug: string): Promise<InboxTask[]> {
  const body = await request<{ tasks: InboxTask[] }>(`/api/v1/runtime/apps/${enc(slug)}/inbox`, {
    session: true,
  });
  return body.tasks;
}

/** Approves, rejects or returns a task. The server checks that the viewer is its assignee. */
export async function decideTask(
  slug: string,
  csrfToken: string,
  taskId: string,
  decision: TaskDecision,
  comment: string | null,
): Promise<WorkflowOutcome> {
  return request(`/api/v1/runtime/apps/${enc(slug)}/tasks/${enc(taskId)}/decision`, {
    method: "POST",
    session: true,
    body: { decision, comment },
    extraHeaders: { "x-csrf-token": csrfToken },
  });
}

/** The viewer's delegations in an application, given and received (E09-009). */
export async function getDelegations(slug: string): Promise<Delegation[]> {
  const body = await request<{ delegations: Delegation[] }>(`/api/v1/runtime/apps/${enc(slug)}/delegations`, {
    session: true,
  });
  return body.delegations;
}

/** Hands the viewer's tasks to `delegate` from `starts_at` until `ends_at` (RFC 3339). */
export async function createDelegation(
  slug: string,
  csrfToken: string,
  body: { delegate: string; starts_at: string; ends_at: string; comment: string | null },
): Promise<Delegation> {
  return request(`/api/v1/runtime/apps/${enc(slug)}/delegations`, {
    method: "POST",
    session: true,
    body,
    extraHeaders: { "x-csrf-token": csrfToken },
  });
}

/** Ends one of the viewer's delegations now. */
export async function revokeDelegation(slug: string, csrfToken: string, id: string): Promise<Delegation> {
  return request(`/api/v1/runtime/apps/${enc(slug)}/delegations/${enc(id)}/revoke`, {
    method: "POST",
    session: true,
    body: {},
    extraHeaders: { "x-csrf-token": csrfToken },
  });
}

/** The workflows of the record the viewer has open on a form page (E09-004). */
export async function getPageWorkflows(
  slug: string,
  path: string,
): Promise<{ key: string | null; workflows: PageWorkflow[] }> {
  return request(`/api/v1/runtime/apps/${enc(slug)}/page/workflow?path=${enc(path)}`, { session: true });
}

/** The approval trail of the page's open record for one `workflow_history` region (E09-007). */
export async function getWorkflowHistory(slug: string, path: string, region: string): Promise<WorkflowHistory> {
  return request(
    `/api/v1/runtime/apps/${enc(slug)}/page/workflow/history?path=${enc(path)}&region=${enc(region)}`,
    { session: true },
  );
}

/**
 * Submits the open record for approval or cancels its request. The record is the one the
 * server keeps in the page state; the browser never sends its key.
 */
export async function pageWorkflowAction(
  slug: string,
  csrfToken: string,
  body: { path: string; workflow: string; action: WorkflowAction; comment: string | null },
): Promise<WorkflowOutcome> {
  return request(`/api/v1/runtime/apps/${enc(slug)}/page/workflow`, {
    method: "POST",
    session: true,
    body,
    extraHeaders: { "x-csrf-token": csrfToken },
  });
}

// --- sign-in (E07-003) -----------------------------------------------------------------

export interface SignedInUser {
  username: string;
  display_name: string | null;
}

export type PlatformRole = "ADMIN" | "DEVELOPER" | "AUDITOR";

export interface CurrentSession {
  user: SignedInUser;
  csrf_token: string;
  /** Platform roles (Builder access); empty for runtime-only users. */
  platform_roles: PlatformRole[];
}

/** The signed-in user, or `null` when there is no valid session. */
export async function getSession(): Promise<CurrentSession | null> {
  const token = (await cookies()).get(SESSION_COOKIE)?.value;
  if (!token) return null;
  try {
    return await request<CurrentSession>("/api/v1/auth/session", { session: true });
  } catch (error) {
    if (error instanceof ApiError && error.status === 401) return null;
    throw error;
  }
}

export type LoginResult =
  | { ok: true; cookie: SessionCookie }
  | { ok: false; code: "invalid" | "throttled" | "unavailable"; retryAfter?: string };

/** Signs in against the Rust server. Never forwards an existing session (fixation). */
export async function login(username: string, password: string): Promise<LoginResult> {
  let res: Response;
  try {
    res = await send("/api/v1/auth/login", { method: "POST", body: { username, password } });
  } catch {
    return { ok: false, code: "unavailable" };
  }
  if (res.status === 429) {
    return { ok: false, code: "throttled", retryAfter: res.headers.get("retry-after") ?? undefined };
  }
  if (res.status === 401) return { ok: false, code: "invalid" };
  const cookie = res.ok ? parseSessionCookie(res.headers.getSetCookie()) : null;
  return cookie ? { ok: true, cookie } : { ok: false, code: "unavailable" };
}

/** Ends the session server-side (with its CSRF token). */
export async function logout(csrfToken: string): Promise<void> {
  const res = await send("/api/v1/auth/logout", {
    method: "POST",
    session: true,
    extraHeaders: { "x-csrf-token": csrfToken },
  });
  if (!res.ok) throw await failure(res);
}
