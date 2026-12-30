/** Response shapes of the RustAPEX platform and runtime APIs. */

import type { Theme } from "@/lib/metadata.generated";

import type { ClientRule } from "./validation";

export type ApplicationStatus = "draft" | "published" | "archived";
export type VersionStatus = "draft" | "published" | "superseded";

export interface ApplicationSummary {
  id: string;
  app_key: string;
  name: string;
  slug: string;
  description: string | null;
  status: ApplicationStatus;
  published_revision: number | null;
  published_version: string | null;
  published_at: string | null;
  draft_revision: number | null;
  created_at: string;
  updated_at: string;
}

export interface VersionInfo {
  revision: number;
  version: string;
  schema_version: string;
  status: VersionStatus;
  checksum: string;
  created_by: string;
  created_at: string;
  updated_at: string;
  published_at: string | null;
}

export interface NavigationEntry {
  label: string;
  page: string;
  path: string;
  icon: string | null;
}

/** Application-level data served by the runtime API. */
export interface AppShell {
  id: string;
  name: string;
  slug: string;
  version: string;
  description: string | null;
  home_path: string | null;
  settings?: { theme?: string; timezone?: string; locale?: string } | null;
  /** The chosen theme's tokens (schema 1.6, E12-002); null for the built-in look. */
  theme?: Theme | null;
  navigation: { type: "side_menu" | "top_menu" | "none" | null; items: NavigationEntry[] } | null;
  /** Path of the workflow inbox (E09-003); set for signed-in viewers of apps with workflows. */
  inbox_path?: string | null;
}

/** An open workflow task the viewer may decide (E09-003). */
export interface InboxTask {
  task_id: string;
  instance_id: string;
  workflow_id: string;
  workflow_name: string;
  step_id: string;
  step_name: string;
  /** Primary key of the record being approved. */
  key: string;
  submitted_by: string;
  submitted_at: string;
  assigned_at: string;
  /** When the step's `sla` makes the task due (E09-009). */
  due_at: string | null;
  overdue: boolean;
  /** The escalation sweep found it overdue (and reassigned it, if the step says so). */
  escalated: boolean;
  /** The delegator whose task this is, when the viewer is their delegate (E09-009). */
  on_behalf_of: string | null;
  /** The record as submitted. */
  record: Record<string, unknown>;
}

/** An approver's tasks handed to another user for a window (E09-009). */
export interface Delegation {
  id: string;
  delegator: string;
  delegate: string;
  starts_at: string;
  ends_at: string;
  comment: string | null;
  /** Whether the viewer gave it or received it. */
  direction: "given" | "received";
  active: boolean;
  revoked: boolean;
}

export type TaskDecision = "approve" | "reject" | "return";

export interface WorkflowOutcome {
  instance: {
    id: string;
    workflow_id: string;
    key: string;
    status: "running" | "approved" | "rejected" | "returned" | "cancelled";
    current_step: string;
    current_step_name: string;
  };
  open_task: { id: string; step_id: string } | null;
  replayed: boolean;
}

export interface RuntimePageEntry {
  id: string;
  name: string;
  path: string;
  page_number: number;
}

/** Item values by qualified name (`P10_AMOUNT`), formatted for display. */
export type ItemValues = Record<string, string | number | boolean | null>;

/** One entry of a list of values: the stored value and the label shown for it. */
export interface LovEntry {
  value: string | number | boolean;
  label: string;
}

/** A bounded page of LOV entries (E06-012); `has_more` means a search narrows the list. */
export interface LovPage {
  entries: LovEntry[];
  has_more: boolean;
}

/** `GET …/page/state`: the page bound to a record (`key`) or to a new record. */
export interface PageState {
  key: string | null;
  items: ItemValues;
  validation_rules: ClientRule[];
  /** First entries of each visible table or query list, by qualified name (E06-012, #124). */
  lovs?: Record<string, LovPage>;
  /** Items whose list depends on other items the viewer can change (#122): item → parents. */
  lov_parents?: Record<string, string[]>;
  /** The file of each visible file item that holds one, by qualified name (E06-015). */
  files?: Record<string, FileLink>;
  revision: number;
}

/** A stored file of a file item, with a short-lived signed download link (E06-015). */
export interface FileLink {
  id: string;
  name: string;
  size: number;
  content_type: string;
  expires: number;
  signature: string;
}

/** Outcome of an upload, as returned by the server action to the form. */
export type UploadOutcome =
  | { ok: true; id: string; name: string; size: number; content_type: string }
  | { ok: false; message: string };

/** Outcome of saving an editable grid's batch (E06-010). */
export type GridSaveOutcome =
  | { ok: true; inserted: number; updated: number; deleted: number }
  | { ok: false; errors: ItemError[]; message: string };

/** `GET …/regions/{id}/rows`: one page of a report region (E06-009). */
export interface ReportRows {
  /** Returned (shown) columns, in the source's order. */
  columns: string[];
  /** Every column the report can show, sort and filter by (E06-013). */
  available?: string[];
  rows: (string | number | boolean | null)[][];
  page: number;
  page_size: number;
  has_more: boolean;
  total?: number;
  /** Primary key of each row, for regions with a row link. */
  keys?: (string | null)[];
}

/** Outcome of saving or resetting an interactive report's settings (E06-013). */
export type ReportSettingsOutcome = { ok: true } | { ok: false; message: string };

/** Outcome of an LOV search, as returned by the server action to the form. */
export type LovSearchOutcome = { ok: true; lov: LovPage } | { ok: false; message: string };

export interface ItemError {
  item: string;
  validation: string;
  message: string;
  /** Editable grids: the batch entry the error belongs to (E06-010). */
  row?: { change: "insert" | "update" | "delete"; index: number };
}

/** Outcome of a page submit, as returned by the server action to the form. */
export type SubmitOutcome =
  | {
      ok: true;
      operation: "create" | "update" | "delete" | "cancel" | "none";
      key: string | null;
      items: ItemValues | null;
      files?: Record<string, FileLink>;
      redirect: string | null;
    }
  | { ok: false; errors: ItemError[]; message: string };

/** A workflow of the record open on a form page (E09-004). */
export interface PageWorkflow {
  id: string;
  name: string;
  status: WorkflowOutcome["instance"]["status"] | null;
  current_step: string | null;
  current_step_name: string | null;
  submitted_by: string | null;
  can_submit: boolean;
  can_cancel: boolean;
}

export type WorkflowAction = "submit" | "cancel";

/** One event of a record's approval trail (E09-007), oldest first. */
export interface WorkflowHistoryEntry {
  /** RFC 3339 timestamp. */
  at: string;
  actor: string;
  /** `submit`, `approve`, `reject`, `return`, `cancel` or `escalate`. */
  action: string;
  comment: string | null;
  /** The delegator a delegate decided for (E09-009). */
  on_behalf_of?: string | null;
  from_step: string | null;
  from_step_name: string | null;
  to_step: string | null;
  to_step_name: string | null;
  /** Each submit starts a new round, counted from 1. */
  round: number;
}

/** The approval trail of the record a page opened, for one `workflow_history` region. */
export interface WorkflowHistory {
  page: string;
  region: string;
  workflow: string;
  workflow_name: string;
  key: string | null;
  entries: WorkflowHistoryEntry[];
}
