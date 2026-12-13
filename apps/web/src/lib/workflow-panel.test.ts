import { describe, expect, it } from "vitest";

import { isWorkflowAction, recordHref, statusLabel, workflowNotice } from "./workflow-panel";

describe("isWorkflowAction", () => {
  it("accepts submit and cancel only", () => {
    expect(isWorkflowAction("submit")).toBe(true);
    expect(isWorkflowAction("cancel")).toBe(true);
    for (const bad of ["approve", "Submit", "", "delete"]) expect(isWorkflowAction(bad)).toBe(false);
  });
});

describe("statusLabel", () => {
  it("describes every state", () => {
    expect(statusLabel({ status: null, current_step_name: null })).toBe("Not submitted");
    expect(statusLabel({ status: "running", current_step_name: "Finance review" })).toBe(
      "In approval: Finance review",
    );
    expect(statusLabel({ status: "returned", current_step_name: "department_approval" })).toBe(
      "Returned to the requester",
    );
    expect(statusLabel({ status: "approved", current_step_name: "approved" })).toBe("Approved");
  });
});

describe("recordHref", () => {
  it("returns to the record with a result code", () => {
    expect(recordHref("purchase-request", "/requests/edit", "42", "submitted")).toBe(
      "/apps/purchase-request/requests/edit?key=42&workflow=submitted",
    );
  });
});

describe("workflowNotice", () => {
  it("maps known codes and never echoes the URL", () => {
    expect(workflowNotice("submitted")).toEqual({ kind: "success", text: "The request was submitted for approval." });
    expect(workflowNotice(undefined)).toBeNull();
    expect(workflowNotice("<img onerror=x>")).toEqual({
      kind: "error",
      text: "The action could not be completed. Try again.",
    });
  });
});
