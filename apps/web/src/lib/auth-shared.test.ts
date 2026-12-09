import { describe, expect, it } from "vitest";

import { SESSION_COOKIE, loginErrorMessage, parseSessionCookie, safeNext } from "./auth-shared";

describe("safeNext (open-redirect protection)", () => {
  it("keeps same-site paths", () => {
    expect(safeNext("/apps/purchase/requests?page=2")).toBe("/apps/purchase/requests?page=2");
    expect(safeNext(["/apps/hello", "/other"])).toBe("/apps/hello");
  });

  it("refuses anything that could leave the site", () => {
    for (const bad of [
      undefined,
      null,
      "",
      "https://evil.example",
      "//evil.example",
      "/\\evil.example",
      "/apps\\..\\x",
      "javascript:alert(1)",
      "/apps/\nSet-Cookie:x",
      "apps/hello",
      "/login?next=/login",
      "/" + "a".repeat(2001),
    ]) {
      expect(safeNext(bad)).toBe("/");
    }
  });
});

describe("parseSessionCookie", () => {
  const token = "ab".repeat(32);

  it("reads token and Max-Age", () => {
    expect(
      parseSessionCookie([
        "theme=dark; Path=/",
        `${SESSION_COOKIE}=${token}; Path=/; Secure; HttpOnly; SameSite=Lax; Max-Age=43200`,
      ]),
    ).toEqual({ token, maxAge: 43200 });
  });

  it("rejects missing or malformed tokens", () => {
    expect(parseSessionCookie([])).toBeNull();
    expect(parseSessionCookie([`${SESSION_COOKIE}=; Max-Age=0`])).toBeNull();
    expect(parseSessionCookie([`${SESSION_COOKIE}=<script>; Max-Age=10`])).toBeNull();
  });
});

describe("loginErrorMessage", () => {
  it("never distinguishes unknown users from wrong passwords", () => {
    expect(loginErrorMessage("invalid")).toBe("Invalid username or password.");
    expect(loginErrorMessage(undefined)).toBeNull();
    expect(loginErrorMessage("throttled", "29.2")).toBe("Too many attempts. Try again in 30 seconds.");
    expect(loginErrorMessage("throttled", "x")).toBe("Too many attempts. Try again later.");
    expect(loginErrorMessage("<b>anything</b>")).toBe("Sign-in is unavailable right now. Try again later.");
  });
});
