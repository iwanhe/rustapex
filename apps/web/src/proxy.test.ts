import { NextRequest } from "next/server";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { SESSION_COOKIE } from "./lib/auth-shared";
import { proxy, signInRedirect } from "./proxy";

const token = "ab".repeat(32);

describe("builder sign-in gate", () => {
  it("lets requests with a session cookie through (the server checks it)", () => {
    expect(signInRedirect("/builder", "", token)).toBeNull();
    expect(signInRedirect("/builder/apps/hello", "?x=1", token)).toBeNull();
  });

  it("sends everyone else to sign-in and back", () => {
    expect(signInRedirect("/builder", "", undefined)).toBe("/login?next=%2Fbuilder");
    expect(signInRedirect("/builder/apps/hello", "?tab=versions", undefined)).toBe(
      "/login?next=%2Fbuilder%2Fapps%2Fhello%3Ftab%3Dversions",
    );
  });

  it("guards the draft preview like the Builder (E08-009)", async () => {
    const res = await proxy(new NextRequest(new URL("http://web.test/preview/demo/home")));
    expect(res.status).toBe(307);
    expect(res.headers.get("location")).toBe("http://web.test/login?next=%2Fpreview%2Fdemo%2Fhome");
    const signedIn = await proxy(
      new NextRequest(new URL("http://web.test/preview/demo/home"), { headers: { cookie: `${SESSION_COOKIE}=${token}` } }),
    );
    expect(signedIn.headers.get("location")).toBeNull();
  });

  it("ignores malformed cookies and Basic credentials", () => {
    expect(signInRedirect("/builder", "", "")).not.toBeNull();
    expect(signInRedirect("/builder", "", "not-a-session")).not.toBeNull();
    expect(signInRedirect("/builder", "", `${token}0`)).not.toBeNull();
    expect(signInRedirect("/builder", "", token.toUpperCase())).not.toBeNull();
  });
});

describe("runtime gate (E04-009)", () => {
  const token = "a".repeat(64);
  const fetchMock = vi.fn<typeof fetch>();
  beforeEach(() => {
    fetchMock.mockReset();
    vi.stubGlobal("fetch", fetchMock);
  });
  afterEach(() => {
    vi.unstubAllGlobals();
  });

  const get = (url: string, init: { method?: string; headers?: Record<string, string> } = {}) =>
    proxy(new NextRequest(new URL(url, "http://web.test"), { method: init.method ?? "GET", headers: init.headers }));

  it("lets an allowed page through with a request id", async () => {
    fetchMock.mockResolvedValue(new Response(null, { status: 204 }));
    const res = await get("/apps/shop/orders/edit?key=4", { headers: { cookie: `${SESSION_COOKIE}=${token}` } });
    expect(res.status).toBe(200);
    expect(res.headers.get("x-middleware-next")).toBe("1");
    const id = res.headers.get("x-request-id");
    expect(id).toMatch(/^[0-9a-f-]{36}$/);
    const [url, init] = fetchMock.mock.calls[0];
    expect(String(url)).toBe("http://localhost:8080/api/v1/runtime/apps/shop/access?path=%2Forders%2Fedit");
    const sent = init?.headers as Record<string, string>;
    expect(sent.cookie).toBe(`${SESSION_COOKIE}=${token}`);
    expect(sent["x-request-id"]).toBe(id);
  });

  it("answers missing apps and pages with 404", async () => {
    fetchMock.mockResolvedValue(new Response(null, { status: 404 }));
    const res = await get("/apps/unknown");
    expect(res.status).toBe(404);
    const html = await res.text();
    expect(html).toContain("<h1>Not found</h1>");
    expect(html).toContain(res.headers.get("x-request-id"));
    expect(res.headers.get("cache-control")).toBe("no-store");
  });

  it("answers anonymous visitors of a protected app with 401 and a way to sign in", async () => {
    fetchMock.mockResolvedValue(new Response(null, { status: 401 }));
    const res = await get("/apps/purchases/requests?x=1");
    expect(res.status).toBe(401);
    const html = await res.text();
    expect(html).toContain('href="/login?next=%2Fapps%2Fpurchases%2Frequests%3Fx%3D1"');
    expect(html).toContain('http-equiv="refresh"');
  });

  it("answers 403 and server errors with their own pages", async () => {
    fetchMock.mockResolvedValueOnce(new Response(null, { status: 403 }));
    expect((await get("/apps/purchases")).status).toBe(403);
    fetchMock.mockResolvedValueOnce(new Response(null, { status: 500 }));
    expect((await get("/apps/purchases")).status).toBe(500);
    fetchMock.mockRejectedValueOnce(new TypeError("fetch failed"));
    const down = await get("/apps/purchases", { headers: { "x-request-id": "3F2504E0-4F89-41D3-9A0C-0305E82C3301" } });
    expect(down.status).toBe(503);
    expect(await down.text()).toContain("3f2504e0-4f89-41d3-9a0c-0305e82c3301");
  });

  it("sends no body for HEAD requests", async () => {
    fetchMock.mockResolvedValue(new Response(null, { status: 404 }));
    const res = await get("/apps/unknown", { method: "HEAD" });
    expect(res.status).toBe(404);
    expect(res.body).toBeNull();
  });

  it("leaves client navigations, prefetches and actions to the page", async () => {
    const kinds: Record<string, string>[] = [{ rsc: "1" }, { "next-router-prefetch": "1" }, { "next-action": "abc" }];
    for (const headers of kinds) {
      const res = await get("/apps/shop", { headers });
      expect(res.headers.get("x-middleware-next")).toBe("1");
    }
    expect((await get("/apps/shop", { method: "POST" })).headers.get("x-middleware-next")).toBe("1");
    expect(fetchMock).not.toHaveBeenCalled();
  });

  it("does not ask the server about malformed paths or forward foreign cookies", async () => {
    const bad = await get("/apps/%E0%A4%A");
    expect(bad.status).toBe(404);
    expect(fetchMock).not.toHaveBeenCalled();

    fetchMock.mockResolvedValue(new Response(null, { status: 204 }));
    await get("/apps/shop", { headers: { cookie: `other=secret; ${SESSION_COOKIE}=forged` } });
    expect((fetchMock.mock.calls[0][1]?.headers as Record<string, string>).cookie).toBeUndefined();
  });
});
