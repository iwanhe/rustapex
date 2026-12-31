import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";

const document = { application: { id: "demo", name: "Demo", slug: "demo", version: "0.1.0" }, pages: [] };
const { proposeAiDraftAction, applyAiDraftAction } = vi.hoisted(() => ({
  proposeAiDraftAction: vi.fn(async () => ({
    status: "ok" as const,
    message: "AI proposed 1 change. Review them, then save them to the draft or discard them.",
    issues: [],
    prompt: "Add a chart",
    proposal: {
      id: "p-1",
      base: "a".repeat(64),
      document,
      changes: [{ kind: "added" as const, object: "region" as const, id: "by_status", where: "assets", fields: [] }],
      hunks: [{ oldStart: 1, newStart: 1, lines: [{ op: "add" as const, text: '"id": "by_status"' }] }],
      model: "claude-opus-5-6",
      attempts: 1,
    },
  })),
  applyAiDraftAction: vi.fn(async () => ({
    status: "ok" as const,
    message: "Saved the AI change to draft r4.",
    issues: [],
    revision: 4,
    proposalId: "p-1",
  })),
}));
vi.mock("@/app/builder/actions", () => ({ proposeAiDraftAction, applyAiDraftAction }));

import { AiDialog } from "./ai-dialog";

afterEach(() => {
  cleanup();
  vi.clearAllMocks();
});

const base = "a".repeat(64);
const on = { enabled: true, allowed: true, provider: "anthropic", model: "claude-opus-5-6", max_prompt_chars: 4000 };

describe("Generate with AI (E08-014)", () => {
  it("is left out without write access or the ai:generate permission", () => {
    const { container, rerender } = render(
      <AiDialog slug="demo" base={base} ai={on} canWrite={false} datasources={[]} />,
    );
    expect(container.innerHTML).toBe("");
    rerender(<AiDialog slug="demo" base={base} ai={{ ...on, allowed: false }} canWrite datasources={[]} />);
    expect(container.innerHTML).toBe("");
    rerender(<AiDialog slug="demo" base={base} ai={null} canWrite datasources={[]} />);
    expect(container.innerHTML).toBe("");
  });

  it("says when AI is off on the server", () => {
    render(<AiDialog slug="demo" base={base} ai={{ enabled: false, allowed: true }} canWrite datasources={[]} />);
    fireEvent.click(screen.getByRole("button", { name: "Generate with AI" }));
    expect(screen.getByRole("dialog").textContent).toMatch(/off on this server/);
    expect(screen.queryByRole("textbox")).toBeNull();
  });

  it("proposes, shows the diff, and saves only when approved", async () => {
    render(
      <AiDialog
        slug="demo"
        base={base}
        ai={on}
        canWrite
        datasources={["primary"]}
        page={{ id: "assets", name: "Assets" }}
      />,
    );
    fireEvent.click(screen.getByRole("button", { name: "Generate regions with AI" }));
    const dialog = screen.getByRole("dialog", { name: "Generate regions on Assets with AI" });
    expect(dialog.textContent).toMatch("Only page assets may change.");
    fireEvent.change(within(dialog).getByRole("textbox", { name: "What should change?" }), {
      target: { value: "Add a chart" },
    });
    fireEvent.click(within(dialog).getByRole("button", { name: "Propose a change" }));

    const review = await screen.findByRole("region", { name: "Proposed changes" });
    const sent = (proposeAiDraftAction.mock.calls[0] as unknown[])[1] as FormData;
    expect(sent.get("page")).toBe("assets");
    expect(sent.get("base")).toBe(base);
    expect(sent.get("prompt")).toBe("Add a chart");
    expect(within(review).getByRole("table", { name: "Changed components" }).textContent).toMatch("by_status");
    expect(review.textContent).toMatch("claude-opus-5-6");
    expect(applyAiDraftAction).not.toHaveBeenCalled();

    fireEvent.click(within(review).getByRole("button", { name: "Save to draft" }));
    await waitFor(() => expect(applyAiDraftAction).toHaveBeenCalled());
    const approved = (applyAiDraftAction.mock.calls[0] as unknown[])[1] as FormData;
    expect(approved.get("proposal_id")).toBe("p-1");
    expect(JSON.parse(String(approved.get("document")))).toEqual(document);
    expect((await screen.findByRole("status")).textContent).toMatch("Saved the AI change to draft r4.");
    expect(screen.queryByRole("region", { name: "Proposed changes" })).toBeNull();
  });

  it("discards a proposal without saving it", async () => {
    render(<AiDialog slug="demo" base={base} ai={on} canWrite datasources={[]} />);
    fireEvent.click(screen.getByRole("button", { name: "Generate with AI" }));
    fireEvent.change(screen.getByRole("textbox", { name: "What should change?" }), { target: { value: "x" } });
    fireEvent.click(screen.getByRole("button", { name: "Propose a change" }));
    fireEvent.click(await screen.findByRole("button", { name: "Discard" }));
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(applyAiDraftAction).not.toHaveBeenCalled();
  });
});
