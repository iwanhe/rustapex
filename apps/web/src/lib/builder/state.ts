/** Shapes shared by the Builder's Server Actions and the forms that call them. */

import type { VersionInfo } from "../types";
import type { MetadataIssue, NewApplicationInput } from "./definition";

/** Outcome of a Builder action, shown next to the form that sent it. */
export interface ActionState {
  status: "idle" | "ok" | "error";
  message: string;
  /** Server validation findings (schema, semantic, catalogue), by path. */
  issues: MetadataIssue[];
  requestId?: string | null;
  /** The fields sent with a refused edit, so the form can show them again for correction. */
  values?: Record<string, string>;
}

export const IDLE: ActionState = { status: "idle", message: "", issues: [] };

/** The outcome of the CRUD page generator (E08-012): the pages it added, on success. */
export interface GenerateState extends ActionState {
  reportPage?: string;
  formPage?: string;
  skipped?: string[];
}

export interface NewApplicationState {
  status: "idle" | "error";
  message: string;
  values?: NewApplicationInput;
  /** Messages per form field, from the server's issues. */
  fieldErrors: Record<string, string>;
  requestId?: string | null;
}

/**
 * The version Builder edits start from: the open draft, else the live version. Saving an
 * edit of the live version opens a new draft revision.
 */
export function editableRevision(versions: VersionInfo[]): VersionInfo | undefined {
  return versions.find((v) => v.status === "draft") ?? versions.find((v) => v.status === "published");
}
