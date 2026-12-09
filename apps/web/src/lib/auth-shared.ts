/**
 * Pure helpers for sign-in (no server or browser APIs, so they are unit-testable).
 */

/** Name of the session cookie set by the RustAPEX server (and re-set by the web app). */
export const SESSION_COOKIE = "__Host-rustapex_session";

/**
 * Where to go after sign-in. Only same-site paths are allowed: anything that could leave
 * the site (`//evil`, `/\evil`, `https://…`, control characters) falls back to `/`.
 */
export function safeNext(raw: string | string[] | null | undefined): string {
  const value = Array.isArray(raw) ? raw[0] : raw;
  if (!value || value.length > 2000) return "/";
  if (!value.startsWith("/") || value.startsWith("//") || value.startsWith("/\\")) return "/";
  if (/[\u0000-\u001f\u007f\\]/.test(value)) return "/";
  if (value === "/login" || value.startsWith("/login?") || value.startsWith("/login/")) return "/";
  return value;
}

export interface SessionCookie {
  token: string;
  maxAge: number;
}

/** Extracts the session token and lifetime from the server's `Set-Cookie` headers. */
export function parseSessionCookie(setCookies: string[]): SessionCookie | null {
  for (const header of setCookies) {
    const [pair, ...attributes] = header.split(";").map((part) => part.trim());
    if (!pair?.startsWith(`${SESSION_COOKIE}=`)) continue;
    const token = pair.slice(SESSION_COOKIE.length + 1);
    if (!/^[0-9a-f]{64}$/.test(token)) return null;
    const maxAgeAttr = attributes.find((a) => a.toLowerCase().startsWith("max-age="));
    const maxAge = Number(maxAgeAttr?.split("=")[1]);
    return { token, maxAge: Number.isFinite(maxAge) && maxAge > 0 ? maxAge : 12 * 60 * 60 };
  }
  return null;
}

/** Messages for the sign-in page. Every credential failure shows the same text. */
export function loginErrorMessage(code: string | undefined, retryAfter?: string): string | null {
  switch (code) {
    case undefined:
    case "":
      return null;
    case "invalid":
      return "Invalid username or password.";
    case "throttled": {
      const seconds = Number(retryAfter);
      return Number.isFinite(seconds) && seconds > 0
        ? `Too many attempts. Try again in ${Math.ceil(seconds)} seconds.`
        : "Too many attempts. Try again later.";
    }
    case "expired":
      return "Your session has ended. Sign in again.";
    default:
      return "Sign-in is unavailable right now. Try again later.";
  }
}
