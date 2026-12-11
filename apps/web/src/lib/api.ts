import "server-only";

import { cookies, headers } from "next/headers";

import { SESSION_COOKIE, parseSessionCookie, type SessionCookie } from "./auth-shared";
import type { Page } from "./metadata.generated";
import type {
  AppShell,
  ApplicationSummary,
  ItemError,
  LovPage,
  PageState,
  ReportRows,
  RuntimePageEntry,
  SubmitOutcome,
  VersionInfo,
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
  method?: "GET" | "POST";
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
  error?: { code?: string; message?: string; items?: ItemError[] };
}

function failureFrom(res: Response, body: ErrorBody | null): ApiError {
  return new ApiError(
    res.status,
    body?.error?.code ?? "error",
    body?.error?.message ?? res.statusText,
    res.headers.get("x-request-id"),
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

export async function listApplications(): Promise<ApplicationSummary[]> {
  const body = await request<{ applications: ApplicationSummary[] }>("/api/v1/applications", { session: true });
  return body.applications;
}

export async function getApplication(
  slug: string,
): Promise<{ application: ApplicationSummary; versions: VersionInfo[] }> {
  return request(`/api/v1/applications/${enc(slug)}`, { session: true });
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

/** Report view parameters from the page URL (E06-009). */
export interface ReportQuery {
  page?: number;
  sort?: string;
  q?: string;
}

/** One page of a report region's rows, with the total row count. */
export async function getRegionRows(slug: string, regionId: string, query: ReportQuery): Promise<ReportRows> {
  const params = new URLSearchParams({ total: "true" });
  if (query.page && query.page > 1) params.set("page", String(query.page));
  if (query.sort) params.set("sort", query.sort);
  if (query.q) params.set("q", query.q);
  return request(`/api/v1/runtime/apps/${enc(slug)}/regions/${enc(regionId)}/rows?${params.toString()}`, {
    session: true,
  });
}

/** Searches the list of values of a page item (`P2_DEPARTMENT_ID`) by label (E06-012). */
export async function getLov(slug: string, path: string, item: string, search: string): Promise<LovPage> {
  const params = new URLSearchParams({ path, item });
  if (search) params.set("search", search);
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
    redirect: (json.redirect as string | null) ?? null,
  };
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
