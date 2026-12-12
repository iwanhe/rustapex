import { NextResponse, type NextRequest } from "next/server";

import { SESSION_COOKIE } from "./lib/auth-shared";
import {
  REQUEST_ID_HEADER,
  gateStatus,
  isDocumentRequest,
  requestIdFrom,
  runtimeTarget,
  signInHref,
  statusHeaders,
  statusPage,
} from "./lib/runtime-gate";

/**
 * Request gate in front of the web app.
 *
 * - Builder (E07-010, ADR-0012) and its draft preview (E08-009): signed-in users only.
 *   This only checks that a session cookie is present and sends everyone else to
 *   `/login?next=…`; the Rust server decides on every API call whether the session is valid
 *   and which platform role it has (drafts need `apps:read`, which runtime users never have).
 * - Runtime documents (E04-009, ADR-0014): the page streams, so its status would always be
 *   200. Before rendering, the Rust server's access check answers whether the app and page
 *   exist and whether this visitor may open it; 404, 401, 403 and server errors are
 *   answered here with a real status code and the request id. Authorization stays on the
 *   Rust server: this gate only reads its answer.
 */
export async function proxy(request: NextRequest) {
  const { pathname, search } = request.nextUrl;
  // The draft preview (E08-009) is Builder content: the same sign-in gate.
  if (pathname === "/builder" || pathname.startsWith("/builder/") || pathname.startsWith("/preview/")) {
    const target = signInRedirect(pathname, search, request.cookies.get(SESSION_COOKIE)?.value);
    return target ? NextResponse.redirect(new URL(target, request.url)) : NextResponse.next();
  }
  return runtimeGate(request);
}

/** Where to send a Builder request without a well-formed session cookie, or `null` to let it through. */
export function signInRedirect(pathname: string, search: string, sessionCookie: string | undefined): string | null {
  if (sessionCookie && /^[0-9a-f]{64}$/.test(sessionCookie)) return null;
  return `/login?${new URLSearchParams({ next: `${pathname}${search}` }).toString()}`;
}

const apiUrl = () => (process.env.RUSTAPEX_API_URL ?? "http://localhost:8080").replace(/\/$/, "");

async function runtimeGate(request: NextRequest) {
  const requestId = requestIdFrom(request.headers.get(REQUEST_ID_HEADER));
  const forwarded = new Headers(request.headers);
  forwarded.set(REQUEST_ID_HEADER, requestId);
  const pass = () => {
    const res = NextResponse.next({ request: { headers: forwarded } });
    res.headers.set(REQUEST_ID_HEADER, requestId);
    return res;
  };
  if (!isDocumentRequest(request.method, request.headers)) return pass();

  const { pathname, search } = request.nextUrl;
  const target = runtimeTarget(pathname);
  const status = target ? gateStatus(await checkAccess(request, target, requestId)) : 404;
  if (status === null) return pass();
  const body = request.method === "HEAD" ? null : statusPage(status, requestId, signInHref(pathname, search));
  return new NextResponse(body, { status, headers: statusHeaders(requestId) });
}

/** The status of the Rust server's access check for this visitor, or `unreachable`. */
async function checkAccess(
  request: NextRequest,
  target: { slug: string; path: string },
  requestId: string,
): Promise<number | "unreachable"> {
  const headers: Record<string, string> = { accept: "application/json", [REQUEST_ID_HEADER]: requestId };
  const token = request.cookies.get(SESSION_COOKIE)?.value;
  if (token && /^[0-9a-f]{64}$/.test(token)) headers.cookie = `${SESSION_COOKIE}=${token}`;
  const forwardedFor = request.headers.get("x-forwarded-for");
  if (forwardedFor) headers["x-forwarded-for"] = forwardedFor;
  const userAgent = request.headers.get("user-agent");
  if (userAgent) headers["user-agent"] = userAgent;
  const query = new URLSearchParams({ path: target.path });
  try {
    const res = await fetch(
      `${apiUrl()}/api/v1/runtime/apps/${encodeURIComponent(target.slug)}/access?${query.toString()}`,
      { headers, cache: "no-store", redirect: "manual", signal: AbortSignal.timeout(5000) },
    );
    return res.status;
  } catch (error) {
    console.error("runtime access check failed", { requestId, error: String(error) });
    return "unreachable";
  }
}

export const config = {
  matcher: ["/builder", "/builder/:path*", "/preview/:path*", "/apps/:path*"],
};
