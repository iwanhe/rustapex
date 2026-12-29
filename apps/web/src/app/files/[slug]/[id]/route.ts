import type { NextRequest } from "next/server";

import { ApiError, downloadFile } from "@/lib/api";

/**
 * Download of a file item's file (E06-015) through its signed link. The Rust server checks the
 * link and answers the file with its checked type as an attachment; this route passes the
 * bytes on with the same safe headers, so the browser saves the file and never renders it.
 */
export async function GET(request: NextRequest, ctx: RouteContext<"/files/[slug]/[id]">): Promise<Response> {
  const { slug, id } = await ctx.params;
  const expires = request.nextUrl.searchParams.get("expires") ?? "";
  const signature = request.nextUrl.searchParams.get("signature") ?? "";
  if (!/^\d{1,12}$/.test(expires) || !/^[0-9a-f]{64}$/.test(signature)) {
    return text(400, "The download link is not valid.");
  }
  try {
    const res = await downloadFile(slug, id, expires, signature);
    const headers = new Headers({
      "content-type": res.headers.get("content-type") ?? "application/octet-stream",
      "content-disposition": res.headers.get("content-disposition") ?? "attachment",
      "content-security-policy": "sandbox; default-src 'none'",
      "x-content-type-options": "nosniff",
      "cache-control": "private, no-store",
    });
    const length = res.headers.get("content-length");
    if (length) headers.set("content-length", length);
    return new Response(res.body, { status: 200, headers });
  } catch (error) {
    const status = error instanceof ApiError ? error.status : 500;
    if (status === 403) return text(403, "The download link has expired. Open the page again to get a new one.");
    if (status === 404) return text(404, "The file was not found.");
    if (!(error instanceof ApiError)) console.error("download failed", error);
    return text(status >= 400 ? status : 500, "The file could not be downloaded.");
  }
}

function text(status: number, message: string): Response {
  return new Response(message, {
    status,
    headers: { "content-type": "text/plain; charset=utf-8", "cache-control": "no-store" },
  });
}
