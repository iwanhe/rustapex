import "server-only";

import type { Page } from "./metadata.generated";
import type { AppShell, ApplicationSummary, RuntimePageEntry, VersionInfo } from "./types";

/**
 * Server-side client for the RustAPEX Rust server.
 *
 * Runs only on the Next.js server: the admin token never reaches the browser.
 */

const baseUrl = () => (process.env.RUSTAPEX_API_URL ?? "http://localhost:8080").replace(/\/$/, "");

export class ApiError extends Error {
  constructor(
    readonly status: number,
    readonly code: string,
    message: string,
  ) {
    super(message);
    this.name = "ApiError";
  }
}

async function request<T>(path: string, init: { admin?: boolean } = {}): Promise<T> {
  const headers: Record<string, string> = { accept: "application/json" };
  if (init.admin) {
    const token = process.env.RUSTAPEX_ADMIN_TOKEN;
    if (!token) {
      throw new ApiError(503, "admin_token_missing", "RUSTAPEX_ADMIN_TOKEN is not configured for the web app");
    }
    headers.authorization = `Bearer ${token}`;
  }

  let res: Response;
  try {
    res = await fetch(`${baseUrl()}${path}`, { headers, cache: "no-store" });
  } catch {
    throw new ApiError(502, "server_unreachable", `RustAPEX server is not reachable at ${baseUrl()}`);
  }
  if (!res.ok) {
    const body = (await res.json().catch(() => null)) as { error?: { code?: string; message?: string } } | null;
    throw new ApiError(res.status, body?.error?.code ?? "error", body?.error?.message ?? res.statusText);
  }
  return (await res.json()) as T;
}

const enc = encodeURIComponent;

// --- platform API (builder) ----------------------------------------------------------

export async function listApplications(): Promise<ApplicationSummary[]> {
  const body = await request<{ applications: ApplicationSummary[] }>("/api/v1/applications", { admin: true });
  return body.applications;
}

export async function getApplication(
  slug: string,
): Promise<{ application: ApplicationSummary; versions: VersionInfo[] }> {
  return request(`/api/v1/applications/${enc(slug)}`, { admin: true });
}

// --- runtime API ---------------------------------------------------------------------

export async function getAppShell(
  slug: string,
): Promise<{ application: AppShell; pages: RuntimePageEntry[]; revision: number }> {
  return request(`/api/v1/runtime/apps/${enc(slug)}`);
}

export async function getRuntimePage(
  slug: string,
  path: string,
): Promise<{ application: AppShell; page: Page; revision: number; checksum: string }> {
  return request(`/api/v1/runtime/apps/${enc(slug)}/page?path=${enc(path)}`);
}
