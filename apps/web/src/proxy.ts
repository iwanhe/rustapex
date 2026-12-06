import { NextResponse, type NextRequest } from "next/server";

/**
 * Interim protection for the Builder (ADR-0009).
 *
 * Until epic E07 delivers sign-in and RBAC, the Builder is gated by HTTP Basic auth with
 * user `admin` and the password in `RUSTAPEX_BUILDER_PASSWORD`. Without that variable the
 * Builder is disabled. The runtime (`/apps/...`) is not affected.
 */
export function proxy(request: NextRequest) {
  const password = process.env.RUSTAPEX_BUILDER_PASSWORD;
  if (!password) {
    return new NextResponse("Builder is disabled: set RUSTAPEX_BUILDER_PASSWORD to enable it.\n", {
      status: 503,
      headers: { "content-type": "text/plain; charset=utf-8" },
    });
  }
  if (isAuthorized(request.headers.get("authorization"), password)) {
    return NextResponse.next();
  }
  return new NextResponse("Authentication required.\n", {
    status: 401,
    headers: {
      "www-authenticate": 'Basic realm="RustAPEX Builder", charset="UTF-8"',
      "content-type": "text/plain; charset=utf-8",
    },
  });
}

export function isAuthorized(header: string | null, password: string): boolean {
  if (!header?.startsWith("Basic ")) return false;
  let decoded: string;
  try {
    decoded = atob(header.slice(6).trim());
  } catch {
    return false;
  }
  const separator = decoded.indexOf(":");
  if (separator < 0) return false;
  const user = decoded.slice(0, separator);
  const pass = decoded.slice(separator + 1);
  return constantTimeEqual(user, "admin") && constantTimeEqual(pass, password);
}

function constantTimeEqual(a: string, b: string): boolean {
  const x = new TextEncoder().encode(a);
  const y = new TextEncoder().encode(b);
  let diff = x.length ^ y.length;
  for (let i = 0; i < Math.max(x.length, y.length); i++) {
    diff |= (x[i] ?? 0) ^ (y[i] ?? 0);
  }
  return diff === 0;
}

export const config = {
  matcher: ["/builder", "/builder/:path*"],
};
