/**
 * Pure helpers for the workflow history region (E09-007): no server or browser APIs, so they
 * are unit-testable. The page formats timestamps on the server with the application's locale
 * and time zone, so the region shows the same text everywhere.
 */
import type { WorkflowHistory } from "./types";

/** One line of the trail, ready to show. */
export interface HistoryLine {
  at: string;
  /** `at` in the application's locale and time zone. */
  when: string;
  actor: string;
  /** The delegator the actor decided for (E09-009). */
  onBehalfOf: string | null;
  action: string;
  label: string;
  comment: string | null;
  /** "Department approval → Finance review", or the one step there is. */
  steps: string | null;
  round: number;
}

/** What a `workflow_history` region shows, loaded by the page before rendering. */
export interface HistoryView {
  workflowName?: string;
  /** The record the page opened; null when none is open. */
  key?: string | null;
  lines?: HistoryLine[];
  /** More than one round (the record was submitted again after a return or cancel). */
  rounds?: number;
  /** Why the trail could not be loaded. */
  error?: string;
}

const LABELS: Record<string, string> = {
  submit: "Submitted",
  approve: "Approved",
  reject: "Rejected",
  return: "Returned",
  cancel: "Cancelled",
  escalate: "Overdue, escalated",
};

/** The past-tense label of an action; an unknown action is shown as it is. */
export function actionLabel(action: string): string {
  return LABELS[action] ?? action;
}

export function formatWhen(iso: string, locale?: string, timeZone?: string): string {
  try {
    return new Intl.DateTimeFormat(locale, { dateStyle: "medium", timeStyle: "short", timeZone }).format(new Date(iso));
  } catch {
    return iso;
  }
}

function stepsText(from: string | null, to: string | null): string | null {
  if (from && to) return `${from} → ${to}`;
  return to ?? from ?? null;
}

export function historyView(history: WorkflowHistory, locale?: string, timeZone?: string): HistoryView {
  const lines = history.entries.map((e) => ({
    at: e.at,
    when: formatWhen(e.at, locale, timeZone),
    actor: e.actor,
    onBehalfOf: e.on_behalf_of ?? null,
    action: e.action,
    label: actionLabel(e.action),
    comment: e.comment,
    steps: stepsText(e.from_step_name, e.to_step_name),
    round: e.round,
  }));
  return {
    workflowName: history.workflow_name,
    key: history.key,
    lines,
    rounds: lines.reduce((max, l) => Math.max(max, l.round), 0),
  };
}
