import { afterEach, describe, expect, it, vi } from "vitest";

const base = "b".repeat(64);
const current = {
  schema_version: "1.8",
  application: { id: "demo", name: "Demo", slug: "demo", version: "0.1.0" },
  pages: [{ id: "home", page_number: 1, name: "Home", path: "/" }],
};
const proposed = {
  ...current,
  pages: [{ ...current.pages[0], regions: [{ id: "intro", type: "static", title: "Welcome" }] }],
};

const api = vi.hoisted(() => ({
  proposeWithAi: vi.fn(),
  getApplication: vi.fn(),
  getDefinition: vi.fn(),
  saveDraft: vi.fn(),
  getSession: vi.fn(async () => ({ csrf_token: "csrf-1", platform_roles: ["DEVELOPER"] })),
}));
vi.mock("server-only", () => ({}));
vi.mock("next/cache", () => ({ revalidatePath: vi.fn() }));
vi.mock("next/navigation", () => ({ redirect: vi.fn() }));
vi.mock("@/lib/api", async (original) => ({ ...(await original<typeof import("@/lib/api")>()), ...api }));

import { applyAiDraftAction, proposeAiDraftAction } from "./actions";

const form = (fields: Record<string, string>) => {
  const data = new FormData();
  for (const [k, v] of Object.entries({ slug: "demo", base, ...fields })) data.set(k, v);
  return data;
};
const idle = { status: "idle" as const, message: "", issues: [] };

function serverHas(checksum = base) {
  api.proposeWithAi.mockResolvedValue({
    valid: true,
    saved: false,
    checksum: "c".repeat(64),
    document: proposed,
    ai: { model: "fake", attempts: [{}, {}], usage: {} },
  });
  api.getApplication.mockResolvedValue({ application: {}, versions: [{ revision: 3, status: "draft" }] });
  api.getDefinition.mockResolvedValue({ definition: current, checksum });
}

afterEach(() => vi.clearAllMocks());

describe("proposeAiDraftAction (E08-014)", () => {
  it("asks for a proposal only and shows what it changes against the draft", async () => {
    serverHas();
    const state = await proposeAiDraftAction(
      idle,
      form({ prompt: "  Add a welcome text  ", tables: "orders, customers", page: "home" }),
    );
    expect(api.proposeWithAi).toHaveBeenCalledWith(
      "demo",
      "csrf-1",
      { prompt: "Add a welcome text", tables: ["orders", "customers"], page: "home" },
      base,
    );
    expect(state.status).toBe("ok");
    expect(state.proposal).toMatchObject({ base, model: "fake", attempts: 2, document: proposed });
    expect(state.proposal?.changes).toEqual([
      expect.objectContaining({ kind: "added", object: "region", id: "intro" }),
    ]);
    expect(state.proposal?.hunks.length).toBeGreaterThan(0);
    expect(api.saveDraft).not.toHaveBeenCalled();
  });

  it("does not show a proposal when the draft changed since it was read", async () => {
    serverHas("d".repeat(64));
    const state = await proposeAiDraftAction(idle, form({ prompt: "Add a welcome text" }));
    expect(state.status).toBe("error");
    expect(state.proposal).toBeUndefined();
    expect(state.message).toMatch(/changed this application/);
  });

  it.each([
    ["an empty description", { prompt: "   " }],
    ["a description over 4000 characters", { prompt: "x".repeat(4001) }],
    ["more than 20 tables", { prompt: "x", tables: Array.from({ length: 21 }, (_, i) => `t${i}`).join(",") }],
    ["a table name with SQL in it", { prompt: "x", tables: "orders;drop table x" }],
    ["a bad page id", { prompt: "x", page: "../home" }],
    ["a bad datasource", { prompt: "x", tables: "orders", datasource: "Primary" }],
    ["a missing base checksum", { prompt: "x", base: "" }],
    ["a bad slug", { prompt: "x", slug: "../x" }],
  ])("refuses %s before calling the server", async (_name, fields) => {
    const state = await proposeAiDraftAction(idle, form(fields));
    expect(state.status).toBe("error");
    expect(api.proposeWithAi).not.toHaveBeenCalled();
  });

  it("explains AI off, a missing permission, a busy server and a draft that stayed invalid", async () => {
    const { ApiError } = await import("@/lib/api");
    const cases: [InstanceType<typeof ApiError>, RegExp][] = [
      [new ApiError(503, "ai_unavailable", "off"), /off on this server/],
      [new ApiError(403, "forbidden", "no"), /ai:generate/],
      [new ApiError(429, "too_many_requests", "busy"), /busy/],
      [
        new ApiError(422, "ai_draft_invalid", "still invalid", "req-1", [
          { kind: "semantic", path: "/", message: "only page `home` may change" },
        ]),
        /three attempts/,
      ],
      [new ApiError(412, "precondition_failed", "stale"), /changed this application/],
    ];
    for (const [error, message] of cases) {
      api.proposeWithAi.mockRejectedValueOnce(error);
      const state = await proposeAiDraftAction(idle, form({ prompt: "Add a page" }));
      expect(state.status).toBe("error");
      expect(state.message).toMatch(message);
      expect(state.prompt).toBe("Add a page");
    }
    api.proposeWithAi.mockRejectedValueOnce(
      new ApiError(422, "ai_draft_invalid", "x", null, [{ kind: "semantic", path: "/", message: "only page" }]),
    );
    expect((await proposeAiDraftAction(idle, form({ prompt: "x" }))).issues).toHaveLength(1);
  });

  it("asks to sign in again when the session has no CSRF token", async () => {
    api.getSession.mockResolvedValueOnce(null as never);
    const state = await proposeAiDraftAction(idle, form({ prompt: "x" }));
    expect(state.message).toMatch(/Sign in again/);
    expect(api.proposeWithAi).not.toHaveBeenCalled();
  });
});

describe("applyAiDraftAction (E08-014)", () => {
  it("saves exactly the reviewed document against the checksum it was proposed from", async () => {
    api.saveDraft.mockResolvedValue({ slug: "demo", version: { revision: 4 } });
    const state = await applyAiDraftAction(
      idle,
      form({ document: JSON.stringify(proposed), proposal_id: "p-1" }),
    );
    expect(api.saveDraft).toHaveBeenCalledWith("demo", "csrf-1", proposed, base);
    expect(state).toMatchObject({ status: "ok", revision: 4, proposalId: "p-1" });
  });

  it.each([
    ["a document that is not JSON", { document: "{not json" }],
    ["a document that is a list", { document: "[]" }],
    ["a missing document", {}],
    ["a document that is too large", { document: `"${"x".repeat(4_000_001)}"` }],
    ["a bad base checksum", { document: "{}", base: "x" }],
  ])("refuses %s", async (_name, fields) => {
    const state = await applyAiDraftAction(idle, form(fields as Record<string, string>));
    expect(state.status).toBe("error");
    expect(api.saveDraft).not.toHaveBeenCalled();
  });

  it("explains a draft that changed after the proposal (412)", async () => {
    const { ApiError } = await import("@/lib/api");
    api.saveDraft.mockRejectedValueOnce(new ApiError(412, "precondition_failed", "stale"));
    const state = await applyAiDraftAction(idle, form({ document: JSON.stringify(proposed) }));
    expect(state.message).toMatch(/changed this application/);
  });
});
