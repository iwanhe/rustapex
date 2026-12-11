/** Response shapes of the RustAPEX platform and runtime APIs. */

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
  navigation: { type: "side_menu" | "top_menu" | "none" | null; items: NavigationEntry[] } | null;
}

export interface RuntimePageEntry {
  id: string;
  name: string;
  path: string;
  page_number: number;
}

/** Item values by qualified name (`P10_AMOUNT`), formatted for display. */
export type ItemValues = Record<string, string | number | boolean | null>;

/** `GET …/page/state`: the page bound to a record (`key`) or to a new record. */
export interface PageState {
  key: string | null;
  items: ItemValues;
  validation_rules: ClientRule[];
  revision: number;
}

export interface ItemError {
  item: string;
  validation: string;
  message: string;
}

/** Outcome of a page submit, as returned by the server action to the form. */
export type SubmitOutcome =
  | {
      ok: true;
      operation: "create" | "update" | "delete" | "cancel" | "none";
      key: string | null;
      items: ItemValues | null;
      redirect: string | null;
    }
  | { ok: false; errors: ItemError[]; message: string };
