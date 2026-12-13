/**
 * Pure helpers for the workflow panel of a form page (E09-004): no server or browser APIs, so
 * they are unit-testable.
 */
import type { PageWorkflow, WorkflowAction } from "./types";

export function isWorkflowAction(value: string): value is WorkflowAction {
  return value === "submit" || value === "cancel";
}

/** How a request stands, in words. */
export function statusLabel(workflow: Pick<PageWorkflow, "status" | "current_step_name">): string {
  switch (workflow.status) {
    case null:
      return "Not submitted";
    case "running":
      return workflow.current_step_name ? `In approval: ${workflow.current_step_name}` : "In approval";
    case "approved":
      return "Approved";
    case "rejected":
      return "Rejected";
    case "returned":
      return "Returned to the requester";
    case "cancelled":
      return "Cancelled";
    default:
      return "Unknown";
  }
}

/** The page URL to return to after an action, keeping the record and adding a result code. */
export function recordHref(slug: string, path: string, key: string, result: string): string {
  const base = `/apps/${encodeURIComponent(slug)}${path === "/" ? "" : path}`;
  return `${base}?${new URLSearchParams({ key, workflow: result }).toString()}`;
}

/** The notice after a submit or cancel. Only known codes produce text. */
export function workflowNotice(code: string | undefined): { kind: "success" | "error"; text: string } | null {
  switch (code) {
    case undefined:
    case "":
      return null;
    case "submitted":
      return { kind: "success", text: "The request was submitted for approval." };
    case "cancelled":
      return { kind: "success", text: "The request was cancelled." };
    case "save_first":
      return { kind: "error", text: "Save the record before submitting it for approval." };
    case "not_allowed":
      return { kind: "error", text: "You are not allowed to do this." };
    case "conflict":
      return { kind: "error", text: "The request changed in the meantime. Reload the page and try again." };
    case "comment_too_long":
      return { kind: "error", text: "A comment may have at most 4000 characters." };
    default:
      return { kind: "error", text: "The action could not be completed. Try again." };
  }
}
