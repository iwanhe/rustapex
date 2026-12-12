import { afterEach, describe, expect, it, vi } from "vitest";

const api = vi.hoisted(() => ({
  generatePages: vi.fn(async () => ({
    slug: "demo",
    version: { revision: 2 },
    report_page: "orders_list",
    form_page: "orders_form",
    skipped: [],
  })),
  getSession: vi.fn(async () => ({ csrf_token: "csrf-1", platform_roles: ["DEVELOPER"] })),
}));
vi.mock("server-only", () => ({}));
vi.mock("next/cache", () => ({ revalidatePath: vi.fn() }));
vi.mock("next/navigation", () => ({ redirect: vi.fn() }));
vi.mock("@/lib/api", async (original) => ({ ...(await original<typeof import("@/lib/api")>()), ...api }));

import { generatePagesAction } from "./actions";

const base = "b".repeat(64);
const form = (fields: Record<string, string>) => {
  const data = new FormData();
  for (const [k, v] of Object.entries({ slug: "demo", base, datasource: "primary", ...fields })) data.set(k, v);
  return data;
};
const idle = { status: "idle" as const, message: "", issues: [] };

afterEach(() => vi.clearAllMocks());

describe("generatePagesAction (E08-012)", () => {
  it("splits a picked schema.table and sends the base checksum and CSRF token", async () => {
    const state = await generatePagesAction(idle, form({ table: "sales.orders" }));
    expect(state).toMatchObject({ status: "ok", reportPage: "orders_list", formPage: "orders_form" });
    expect(api.generatePages).toHaveBeenCalledWith(
      "demo",
      "csrf-1",
      { datasource: "primary", table: "orders", schema: "sales" },
      base,
    );
  });

  it("leaves out the public schema and passes a declared secret on", async () => {
    await generatePagesAction(idle, form({ table: "public.orders", connection_secret: "RUSTAPEX_DB_PRIMARY" }));
    expect(api.generatePages).toHaveBeenCalledWith(
      "demo",
      "csrf-1",
      { datasource: "primary", table: "orders", connection_secret: "RUSTAPEX_DB_PRIMARY" },
      base,
    );
  });

  it.each([
    ["a secret outside RUSTAPEX_DB_*", { table: "orders", connection_secret: "DATABASE_URL" }],
    ["the bootstrap token as secret", { table: "orders", connection_secret: "RUSTAPEX_BOOTSTRAP_API_TOKEN" }],
    ["a table name with SQL in it", { table: "orders;drop table x" }],
    ["an upper-case table name", { table: "Orders" }],
    ["a bad schema", { table: "orders", schema: "a b" }],
    ["a bad datasource", { table: "orders", datasource: "Primary" }],
    ["a missing base checksum", { table: "orders", base: "" }],
    ["a bad slug", { table: "orders", slug: "../x" }],
  ])("refuses %s before calling the server", async (_name, fields) => {
    const state = await generatePagesAction(idle, form(fields));
    expect(state.status).toBe("error");
    expect(api.generatePages).not.toHaveBeenCalled();
  });

  it("explains a stale draft (412) and passes other server errors on", async () => {
    const { ApiError } = await import("@/lib/api");
    api.generatePages.mockRejectedValueOnce(new ApiError(412, "precondition_failed", "stale"));
    expect((await generatePagesAction(idle, form({ table: "orders" }))).message).toMatch(/changed this application/);
    api.generatePages.mockRejectedValueOnce(new ApiError(400, "bad_request", "table public.orders has no primary key"));
    expect((await generatePagesAction(idle, form({ table: "orders" }))).message).toBe(
      "table public.orders has no primary key",
    );
  });

  it("asks to sign in again when the session has no CSRF token", async () => {
    api.getSession.mockResolvedValueOnce(null as never);
    const state = await generatePagesAction(idle, form({ table: "orders" }));
    expect(state.message).toMatch(/Sign in again/);
    expect(api.generatePages).not.toHaveBeenCalled();
  });
});
