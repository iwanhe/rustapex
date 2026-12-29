import type { NextRequest } from "next/server";

import { ApiError, exportAudit } from "@/lib/api";
import { auditFilters, auditQuery } from "@/lib/audit";

/**
 * CSV download of the audit trail (E07-013) with the viewer's filters. Acts as the signed-in
 * user: the Rust server checks `audit:read`, caps the export and audits it.
 */
export async function GET(request: NextRequest): Promise<Response> {
  const params = Object.fromEntries(request.nextUrl.searchParams.entries());
  try {
    const res = await exportAudit(auditQuery(auditFilters(params)));
    const headers = new Headers({
      "content-type": "text/csv; charset=utf-8",
      "cache-control": "no-store",
      "x-content-type-options": "nosniff",
    });
    for (const name of ["content-disposition", "x-rustapex-truncated"]) {
      const value = res.headers.get(name);
      if (value) headers.set(name, value);
    }
    return new Response(res.body, { status: 200, headers });
  } catch (error) {
    const status = error instanceof ApiError ? error.status : 500;
    if (status === 401) {
      const next = `/builder/audit?${auditQuery(auditFilters(params))}`;
      return Response.redirect(new URL(`/login?${new URLSearchParams({ error: "expired", next })}`, request.url), 303);
    }
    const message = error instanceof ApiError ? error.message : "export failed";
    return new Response(message, {
      status,
      headers: { "content-type": "text/plain; charset=utf-8", "cache-control": "no-store" },
    });
  }
}
