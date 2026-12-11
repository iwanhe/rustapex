import { describe, expect, it } from "vitest";

import { escapeHtml, gateStatus, requestIdFrom, runtimeTarget, statusPage } from "./runtime-gate";

describe("runtimeTarget", () => {
  it("splits the app slug and the page path", () => {
    expect(runtimeTarget("/apps/shop")).toEqual({ slug: "shop", path: "" });
    expect(runtimeTarget("/apps/shop/")).toEqual({ slug: "shop", path: "" });
    expect(runtimeTarget("/apps/shop/orders/edit")).toEqual({ slug: "shop", path: "/orders/edit" });
    expect(runtimeTarget("/apps/shop/a%20b")).toEqual({ slug: "shop", path: "/a b" });
  });

  it("refuses paths that are not runtime pages", () => {
    expect(runtimeTarget("/apps")).toBeNull();
    expect(runtimeTarget("/builder/apps/shop")).toBeNull();
    expect(runtimeTarget("/apps/%E0%A4%A")).toBeNull();
  });
});

describe("gateStatus", () => {
  it("passes allowed pages and maps the rest to a status page", () => {
    expect(gateStatus(204)).toBeNull();
    expect(gateStatus(200)).toBeNull();
    expect([401, 403, 404].map(gateStatus)).toEqual([401, 403, 404]);
    expect(gateStatus(400)).toBe(404);
    expect(gateStatus(503)).toBe(503);
    expect(gateStatus("unreachable")).toBe(503);
    expect(gateStatus(500)).toBe(500);
    expect(gateStatus(302)).toBe(500);
  });
});

describe("statusPage", () => {
  it("shows the request id and escapes it", () => {
    const html = statusPage(500, '"><script>alert(1)</script>');
    expect(html).not.toContain("<script>");
    expect(html).toContain("&quot;&gt;&lt;script&gt;");
    expect(html).toContain("<h1>Server error</h1>");
  });

  it("links to sign-in only on 401 pages", () => {
    const login = "/login?next=%2Fapps%2Fx";
    expect(statusPage(401, "id", login)).toContain(`<a href="${escapeHtml(login)}">Sign in</a>`);
    expect(statusPage(403, "id", login)).not.toContain("/login");
  });
});

describe("requestIdFrom", () => {
  it("keeps a UUID and replaces anything else", () => {
    const id = "3f2504e0-4f89-41d3-9a0c-0305e82c3301";
    expect(requestIdFrom(id)).toBe(id);
    expect(requestIdFrom("evil\r\nset-cookie: x")).not.toContain("evil");
    expect(requestIdFrom(null)).toMatch(/^[0-9a-f-]{36}$/);
  });
});
