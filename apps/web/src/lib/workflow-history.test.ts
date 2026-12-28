import { describe, expect, it } from "vitest";

import type { WorkflowHistory } from "./types";
import { actionLabel, formatWhen, historyView } from "./workflow-history";

const history: WorkflowHistory = {
  page: "request_form",
  region: "approval_history",
  workflow: "purchase_approval",
  workflow_name: "Purchase Request Approval",
  key: "42",
  entries: [
    {
      at: "2026-12-13T03:00:00Z",
      actor: "andi",
      action: "submit",
      comment: "Please approve",
      from_step: null,
      from_step_name: null,
      to_step: "department_approval",
      to_step_name: "Department approval",
      round: 1,
    },
    {
      at: "2026-12-13T03:05:00Z",
      actor: "andi",
      action: "cancel",
      comment: null,
      from_step: "department_approval",
      from_step_name: "Department approval",
      to_step: null,
      to_step_name: null,
      round: 1,
    },
    {
      at: "2026-12-13T04:00:00Z",
      actor: "dewi",
      action: "approve",
      comment: null,
      on_behalf_of: "rina",
      from_step: "department_approval",
      from_step_name: "Department approval",
      to_step: "finance_review",
      to_step_name: "Finance review",
      round: 2,
    },
  ],
};

describe("workflow history", () => {
  it("labels every action, and shows an unknown one as it is", () => {
    expect(["submit", "approve", "reject", "return", "cancel", "escalate"].map(actionLabel)).toEqual([
      "Submitted",
      "Approved",
      "Rejected",
      "Returned",
      "Cancelled",
      "Overdue, escalated",
    ]);
    expect(actionLabel("archive")).toBe("archive");
  });

  it("formats times in the application's time zone, and keeps bad input readable", () => {
    expect(formatWhen("2026-12-13T03:00:00Z", "en-GB", "Asia/Jakarta")).toBe("13 Dec 2026, 10:00");
    expect(formatWhen("2026-12-13T03:00:00Z", "en-GB", "Not/A_Zone")).toBe("2026-12-13T03:00:00Z");
  });

  it("turns the trail into lines with steps and rounds", () => {
    const view = historyView(history, "en-GB", "UTC");
    expect(view.workflowName).toBe("Purchase Request Approval");
    expect(view.key).toBe("42");
    expect(view.rounds).toBe(2);
    expect(view.lines?.map((l) => l.onBehalfOf)).toEqual([null, null, "rina"]);
    expect(view.lines?.map((l) => [l.label, l.actor, l.steps, l.comment, l.when])).toEqual([
      ["Submitted", "andi", "Department approval", "Please approve", "13 Dec 2026, 03:00"],
      ["Cancelled", "andi", "Department approval", null, "13 Dec 2026, 03:05"],
      ["Approved", "dewi", "Department approval → Finance review", null, "13 Dec 2026, 04:00"],
    ]);
  });

  it("has no rounds when nothing happened yet", () => {
    const view = historyView({ ...history, key: null, entries: [] });
    expect(view.lines).toEqual([]);
    expect(view.rounds).toBe(0);
    expect(view.key).toBeNull();
  });
});
