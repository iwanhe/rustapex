/**
 * Status pages for runtime documents (E04-009, ADR-0014).
 *
 * Runtime pages stream: once Next.js has sent the shell, the HTTP status is 200 whatever
 * the page finds out later. So before a runtime document is rendered, the proxy asks the
 * Rust server whether the app and page exist and whether the visitor may open it, and
 * answers 404, 401, 403 or 5xx itself with one of these small pages. They are plain,
 * self-contained HTML: every dynamic value is escaped and nothing comes from metadata.
 *
 * This module has no Next.js imports so it can be unit-tested.
 */

export const REQUEST_ID_HEADER = "x-request-id";

const UUID = /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i;

/** A request id the browser or a load balancer sent, if it is a UUID; otherwise a new one. */
export function requestIdFrom(incoming: string | null | undefined): string {
  return incoming && UUID.test(incoming) ? incoming.toLowerCase() : crypto.randomUUID();
}

/** App slug and page path of a runtime URL (`/apps/shop/orders/edit` → `shop`, `/orders/edit`). */
export function runtimeTarget(pathname: string): { slug: string; path: string } | null {
  const parts = pathname.split("/").filter((p) => p !== "");
  if (parts[0] !== "apps" || parts.length < 2) return null;
  try {
    const [slug, ...rest] = parts.slice(1).map((p) => decodeURIComponent(p));
    return { slug, path: rest.length > 0 ? `/${rest.join("/")}` : "" };
  } catch {
    return null; // malformed percent-encoding
  }
}

/**
 * Whether a request is a document load the gate should check. Client-side navigations
 * (RSC requests), prefetches and Server Actions are left to the page, which handles errors
 * in its own UI; their status codes are not seen by people or crawlers.
 */
export function isDocumentRequest(method: string, headers: { get(name: string): string | null }): boolean {
  if (method !== "GET" && method !== "HEAD") return false;
  return !headers.get("rsc") && !headers.get("next-router-prefetch") && !headers.get("next-action");
}

export type GateStatus = 401 | 403 | 404 | 500 | 503;

/** The status page for an answer of the access check (`unreachable` when there was none). */
export function gateStatus(answer: number | "unreachable"): GateStatus | null {
  if (answer === "unreachable") return 503;
  if (answer >= 200 && answer < 300) return null;
  if (answer === 401 || answer === 403 || answer === 404) return answer;
  // A bad app slug or path is a missing page to the visitor.
  if (answer === 400) return 404;
  if (answer === 502 || answer === 503 || answer === 504) return 503;
  return 500;
}

const copy: Record<GateStatus, { title: string; text: string }> = {
  401: { title: "Sign-in required", text: "This application needs you to sign in." },
  403: {
    title: "Access denied",
    text: "Your account has no role that allows this page. Ask the application's administrator for access.",
  },
  404: { title: "Not found", text: "The application or page does not exist, or it has not been published." },
  500: { title: "Server error", text: "Something went wrong while opening this page. Try again in a moment." },
  503: { title: "Service unavailable", text: "The application server is not reachable. Try again in a moment." },
};

export function escapeHtml(text: string): string {
  return text
    .replaceAll("&", "&amp;")
    .replaceAll("<", "&lt;")
    .replaceAll(">", "&gt;")
    .replaceAll('"', "&quot;")
    .replaceAll("'", "&#39;");
}

/** Where the sign-in page sends the visitor back to; only same-site runtime paths. */
export function signInHref(pathname: string, search: string): string {
  return `/login?${new URLSearchParams({ next: `${pathname}${search}` }).toString()}`;
}

/** The HTML of a status page. `signIn` is the sign-in link for 401 pages. */
export function statusPage(status: GateStatus, requestId: string, signIn?: string): string {
  const { title, text } = copy[status];
  const id = escapeHtml(requestId);
  const login = status === 401 && signIn ? escapeHtml(signIn) : null;
  return `<!DOCTYPE html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<meta name="robots" content="noindex">
${login ? `<meta http-equiv="refresh" content="0;url=${login}">` : ""}
<title>${status} ${title} · RustAPEX</title>
<style>
body{font-family:system-ui,-apple-system,"Segoe UI",sans-serif;margin:0;color:#0f172a;background:#f8fafc}
main{max-width:32rem;margin:0 auto;padding:4rem 1.5rem}
.code{color:#c2410c;font-size:.875rem;font-weight:600}
h1{font-size:1.5rem;margin:.5rem 0}
p{color:#475569;line-height:1.5}
a{color:#c2410c;font-weight:600}
.ref{font-size:.75rem;color:#64748b}
code{font-family:ui-monospace,monospace}
</style>
</head>
<body>
<main>
<p class="code">${status}</p>
<h1>${title}</h1>
<p>${text}</p>
${login ? `<p><a href="${login}">Sign in</a></p>` : `<p><a href="/">Home</a></p>`}
<p class="ref">Request ID: <code data-request-id>${id}</code></p>
</main>
</body>
</html>
`;
}

/** Headers of a status page: no caching, no framing, no scripts or remote content. */
export function statusHeaders(requestId: string): Record<string, string> {
  return {
    "content-type": "text/html; charset=utf-8",
    "cache-control": "no-store",
    "content-security-policy": "default-src 'none'; style-src 'unsafe-inline'; base-uri 'none'; form-action 'none'",
    "x-content-type-options": "nosniff",
    "x-frame-options": "DENY",
    "referrer-policy": "strict-origin-when-cross-origin",
    [REQUEST_ID_HEADER]: requestId,
  };
}
