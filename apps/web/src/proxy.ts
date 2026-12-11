import { NextResponse, type NextRequest } from "next/server";

import { SESSION_COOKIE } from "./lib/auth-shared";

/**
 * Sign-in gate for the Builder (E07-010, ADR-0012).
 *
 * The Builder is for signed-in users with a platform role. This proxy only checks that a
 * session cookie is present and sends everyone else to `/login?next=…`; the Rust server
 * decides on every API call whether the session is valid and which platform role it has
 * (401 → sign in again, 403 → the account needs a role). The runtime (`/apps/...`) is not
 * gated here: each application declares whether it needs sign-in.
 */
export function proxy(request: NextRequest) {
  const target = signInRedirect(
    request.nextUrl.pathname,
    request.nextUrl.search,
    request.cookies.get(SESSION_COOKIE)?.value,
  );
  return target ? NextResponse.redirect(new URL(target, request.url)) : NextResponse.next();
}

/** Where to send a Builder request without a well-formed session cookie, or `null` to let it through. */
export function signInRedirect(pathname: string, search: string, sessionCookie: string | undefined): string | null {
  if (sessionCookie && /^[0-9a-f]{64}$/.test(sessionCookie)) return null;
  return `/login?${new URLSearchParams({ next: `${pathname}${search}` }).toString()}`;
}

export const config = {
  matcher: ["/builder", "/builder/:path*"],
};
