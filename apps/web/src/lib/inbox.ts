/**
 * Pure helpers for the workflow inbox (E09-003): no server or browser APIs, so they are
 * unit-testable.
 */
import type { TaskDecision } from "./types";

export const TASK_DECISIONS: readonly TaskDecision[] = ["approve", "reject", "return"];

export function isTaskDecision(value: string): value is TaskDecision {
  return (TASK_DECISIONS as readonly string[]).includes(value);
}

/** The inbox URL of an application, with an optional result notice. */
export function inboxHref(slug: string, notice: Record<string, string> = {}): string {
  const query = new URLSearchParams(notice).toString();
  return `/apps/${encodeURIComponent(slug)}/inbox${query ? `?${query}` : ""}`;
}

/** The notice shown after a decision. Only known codes produce text. */
export function inboxNotice(
  done: string | undefined,
  error: string | undefined,
  key: string | undefined,
): { kind: "success" | "error"; text: string } | null {
  const record = key ? `Request ${key}` : "The request";
  switch (done) {
    case "approved":
      return { kind: "success", text: `${record} is approved.` };
    case "rejected":
      return { kind: "success", text: `${record} is rejected.` };
    case "returned":
      return { kind: "success", text: `${record} was returned to its requester.` };
    case "forwarded":
      return { kind: "success", text: `${record} is approved for this step and moved on to the next approver.` };
    default:
      break;
  }
  switch (error) {
    case undefined:
    case "":
      return null;
    case "not_assigned":
      return { kind: "error", text: "This task is not assigned to you." };
    case "already_decided":
      return { kind: "error", text: "This task was already decided." };
    case "not_found":
      return { kind: "error", text: "This task no longer exists." };
    case "comment_too_long":
      return { kind: "error", text: "A comment may have at most 4000 characters." };
    case "invalid":
      return { kind: "error", text: "The request is not valid." };
    default:
      return { kind: "error", text: "The decision could not be saved. Try again." };
  }
}

/** Record fields to show for a task, in their order, as text. */
export function recordFields(record: Record<string, unknown>, max = 12): [string, string][] {
  return Object.entries(record)
    .slice(0, max)
    .map(([name, value]) => [
      name.replace(/_/g, " "),
      value === null || value === undefined ? "—" : typeof value === "object" ? JSON.stringify(value) : String(value),
    ]);
}
