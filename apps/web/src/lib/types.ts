/** Response shapes of the RustAPEX platform and runtime APIs. */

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
  navigation: { type: "side_menu" | "top_menu" | "none" | null; items: NavigationEntry[] } | null;
}

export interface RuntimePageEntry {
  id: string;
  name: string;
  path: string;
  page_number: number;
}
