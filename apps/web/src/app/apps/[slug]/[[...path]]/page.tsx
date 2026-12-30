import { headers } from "next/headers";
import { notFound, redirect } from "next/navigation";
import { connection } from "next/server";
import { Suspense } from "react";

import { PageRenderer, type ReportView } from "@/components/renderer/page-renderer";
import { RuntimeChrome } from "@/components/renderer/runtime-chrome";
import { WorkflowPanel } from "@/components/renderer/workflow-panel";
import type { FormBinding } from "@/components/renderer/form-region";
import type { GridView } from "@/components/renderer/editable-grid";
import { ErrorPanel } from "@/components/ui/error-panel";
import {
  ApiError,
  getAppShell,
  getGrid,
  getPageState,
  getPageWorkflows,
  getRegionRows,
  getReportSettings,
  getRuntimePage,
  getSession,
  getWorkflowHistory,
} from "@/lib/api";
import type { Page, Region } from "@/lib/metadata.generated";
import type { PageWorkflow } from "@/lib/types";
import { paramPairs, queryOf, reportQuery, statesView, type ReportQuery, type SearchParams } from "@/lib/report-view";
import { querySource, tableSource } from "@/lib/sources";
import { historyView, type HistoryView } from "@/lib/workflow-history";

import {
  resetReportSettingsAction,
  saveGridAction,
  saveReportSettingsAction,
  searchLovAction,
  submitPageAction,
  uploadFileAction,
  workflowAction,
} from "./actions";

/**
 * Runtime UI: renders any published application page from its metadata.
 * `/apps/{slug}` opens the home page; `/apps/{slug}/a/b` opens the page with path `/a/b`.
 * A page with a form is bound to a record with `?key=…` (E04-007), or to a new record; on a
 * page without one, a region with items is a filter form for the page's query reports (#123).
 * Report regions load their rows here, with page, sort and search from the URL (E06-009).
 * Missing apps and pages, sign-in and access are answered with real status codes by the
 * proxy before this page streams (E04-009); the checks here cover the rest.
 */
export default function RuntimePage({ params, searchParams }: PageProps<"/apps/[slug]/[[...path]]">) {
  return (
    <Suspense fallback={<p className="p-8 text-sm text-slate-500">Loading application…</p>}>
      <Runtime params={params} searchParams={searchParams} />
    </Suspense>
  );
}

/** The first region of the page that `matches`, nested ones included. */
function findRegion(regions: Region[] | undefined, matches: (region: Region) => boolean): Region | undefined {
  for (const region of regions ?? []) {
    if (matches(region)) return region;
    const nested = findRegion(region.regions, matches);
    if (nested) return nested;
  }
  return undefined;
}

/**
 * The page's form region with a table source (the server allows at most one), or else its
 * first plain region with items: a filter form whose values the page's query reports read
 * from the page state (#123).
 */
function boundForm(regions: Region[] | undefined): { region: Region; filter: boolean } | undefined {
  const sourced = findRegion(regions, (r) => r.type === "form" && tableSource(r) !== undefined);
  if (sourced) return { region: sourced, filter: false };
  const filter = findRegion(regions, (r) => r.type === "region" && (r.items ?? []).length > 0);
  return filter ? { region: filter, filter: true } : undefined;
}

/** Binds the page's form (if any) to the record `key`, or to a new record (E04-007). */
async function bindForm(
  slug: string,
  page: Page,
  locale: string | null,
  key: string | undefined,
): Promise<FormBinding | undefined> {
  const bound = boundForm(page.regions);
  if (!bound) return undefined;
  const { region, filter } = bound;
  const state = await getPageState(slug, page.path, filter ? undefined : key);
  return {
    regionId: region.id,
    // Every server render is a new binding, so the form starts from the server's values.
    instance: crypto.randomUUID(),
    key: state.key,
    items: state.items,
    rules: state.validation_rules,
    lovs: state.lovs ?? {},
    lovParents: state.lov_parents ?? {},
    files: state.files ?? {},
    filter,
    locale,
    upload: uploadFileAction,
    submit: submitPageAction,
    searchLov: searchLovAction,
  };
}

/** Regions that read rows like a report, nested ones included: reports (#123), and the charts,
 * KPIs and cards of dashboards (schema 1.6, E06-011/E06-014). */
const ROW_REGIONS: ReadonlySet<Region["type"]> = new Set(["report", "interactive_report", "chart", "kpi", "cards"]);

/** Report-like regions with a table or query source, nested ones included. */
function reportRegions(regions: Region[] | undefined): Region[] {
  return (regions ?? []).flatMap((region) => [
    ...(ROW_REGIONS.has(region.type) && (tableSource(region) || querySource(region))
      ? [region]
      : []),
    ...reportRegions(region.regions),
  ]);
}

/**
 * The state an interactive report opens with when the URL does not state its view: the
 * signed-in user's saved settings (E06-013), if any.
 */
async function savedQuery(slug: string, region: Region, search: SearchParams): Promise<ReportQuery | undefined> {
  if (region.type !== "interactive_report" || statesView(region.id, search)) return undefined;
  const settings = await getReportSettings(slug, region.id).catch((error: unknown) => {
    // Settings are a convenience: without them the report shows its defaults.
    if (error instanceof ApiError && (error.status === 401 || error.status === 403)) throw error;
    console.error("report settings failed", region.id, error);
    return null;
  });
  return settings ? queryOf(settings) : undefined;
}

/** Loads each report's rows; a report that fails shows its own message, not the whole page. */
async function loadReports(slug: string, page: Page, search: SearchParams): Promise<Record<string, ReportView>> {
  const params = paramPairs(search);
  const failed = (error: unknown) => {
    // Sign-in and access failures stop the page; anything else stays in the region.
    if (error instanceof ApiError && (error.status === 401 || error.status === 403)) throw error;
    if (!(error instanceof ApiError && error.status === 400)) console.error("report rows failed", error);
    return error instanceof ApiError && error.status === 400 ? error.message : "The rows could not be loaded.";
  };
  const views = await Promise.all(
    reportRegions(page.regions).map(async (region): Promise<[string, ReportView]> => {
      const saved = await savedQuery(slug, region, search);
      if (saved) {
        try {
          return [region.id, { query: saved, params, saved: true, rows: await getRegionRows(slug, region.id, saved) }];
        } catch (error) {
          // Settings saved for an older version of the application may no longer fit: show
          // the defaults and say so.
          if (!(error instanceof ApiError && error.status === 400)) return [region.id, { query: saved, params, error: failed(error) }];
          const notice = "Your saved settings no longer fit this report, so it shows its defaults.";
          try {
            return [region.id, { query: {}, params, notice, rows: await getRegionRows(slug, region.id, {}) }];
          } catch (again) {
            return [region.id, { query: {}, params, notice, error: failed(again) }];
          }
        }
      }
      const query = reportQuery(region.id, search);
      try {
        return [region.id, { query, params, rows: await getRegionRows(slug, region.id, query) }];
      } catch (error) {
        return [region.id, { query, params, error: failed(error) }];
      }
    }),
  );
  return Object.fromEntries(views);
}

async function Runtime({
  params,
  searchParams,
}: {
  params: Promise<{ slug: string; path?: string[] }>;
  searchParams: Promise<Record<string, string | string[] | undefined>>;
}) {
  // Always render per request: metadata changes on publish, and errors must not be prerendered.
  await connection();
  const { slug, path } = await params;
  const pagePath = path && path.length > 0 ? `/${path.map(decodeURIComponent).join("/")}` : "";
  const search = await searchParams;
  const rawKey = search.key;
  const recordKey = typeof rawKey === "string" && rawKey !== "" ? rawKey : undefined;

  let shell, current, session;
  let form: FormBinding | undefined;
  let reports: Record<string, ReportView> | undefined;
  try {
    [shell, current, session] = await Promise.all([
      getAppShell(slug),
      getRuntimePage(slug, pagePath),
      getSession(),
    ]);
    [form, reports] = await Promise.all([
      bindForm(slug, current.page, current.application.settings?.locale ?? null, recordKey),
      loadReports(slug, current.page, search),
    ]);
  } catch (error) {
    if (error instanceof ApiError && error.status === 404) notFound();
    if (error instanceof ApiError && error.code === "authentication_required") {
      // AC-05: protected pages send anonymous visitors to sign-in, then back here.
      const here = `/apps/${encodeURIComponent(slug)}${pagePath.split("/").map(encodeURIComponent).join("/")}`;
      redirect(`/login?${new URLSearchParams({ next: here }).toString()}`);
    }
    if (!(error instanceof ApiError)) console.error("runtime page failed", error);
    return (
      <div className="p-8">
        <ErrorPanel error={error} requestId={(await headers()).get("x-request-id")} />
      </div>
    );
  }

  const app = { ...current.application, inbox_path: shell.application.inbox_path ?? null };
  // The open record's approval trail (E09-007) and its rows in editable grids (E06-010):
  // after the form binding, which opened the record.
  const [histories, grids] = await Promise.all([
    loadHistories(slug, current.page, app.settings?.locale ?? undefined, app.settings?.timezone ?? undefined),
    loadGrids(slug, current.page, session !== null),
  ]);
  const pagePaths = Object.fromEntries(shell.pages.map((p) => [p.id, p.path]));
  // Approval of the open record (E09-004): only in applications with workflows, on a form page
  // bound to a saved record.
  const workflows =
    app.inbox_path && form && !form.filter && form.key
      ? await loadPageWorkflows(slug, current.page.path)
      : [];
  const result = typeof search.workflow === "string" ? search.workflow : undefined;

  return (
    <RuntimeChrome app={app} revision={current.revision} session={session} activePageId={current.page.id}>
      <PageRenderer
        ctx={{
          appSlug: app.slug,
          appName: app.name,
          pagePaths,
          page: current.page,
          form,
          reports,
          locale: app.settings?.locale ?? null,
          histories,
          grids,
          // Signed-in users keep their own settings of interactive reports (E06-013).
          reportSettings: session ? { save: saveReportSettingsAction, reset: resetReportSettingsAction } : undefined,
        }}
      />
      {form?.key && workflows.length > 0 && (
        <WorkflowPanel
          slug={app.slug}
          path={current.page.path}
          recordKey={form.key}
          workflows={workflows}
          result={result}
          action={workflowAction}
        />
      )}
    </RuntimeChrome>
  );
}

/** The workflows of the page's open record; a failure hides the panel instead of the page. */
async function loadPageWorkflows(slug: string, path: string): Promise<PageWorkflow[]> {
  try {
    return (await getPageWorkflows(slug, path)).workflows;
  } catch (error) {
    if (!(error instanceof ApiError && (error.status === 403 || error.status === 404))) {
      console.error("workflow panel failed", error);
    }
    return [];
  }
}

/** Each workflow history region's trail; one that fails shows its own message, not the whole page. */
async function loadHistories(
  slug: string,
  page: Page,
  locale: string | undefined,
  timeZone: string | undefined,
): Promise<Record<string, HistoryView>> {
  const regions = historyRegions(page.regions);
  const views = await Promise.all(
    regions.map(async (region): Promise<[string, HistoryView]> => {
      try {
        return [region.id, historyView(await getWorkflowHistory(slug, page.path, region.id), locale, timeZone)];
      } catch (error) {
        if (!(error instanceof ApiError && (error.status === 403 || error.status === 404))) {
          console.error("workflow history failed", region.id, error);
        }
        return [region.id, { error: "The approval history could not be loaded." }];
      }
    }),
  );
  return Object.fromEntries(views);
}

function historyRegions(regions: Region[] | undefined): Region[] {
  return (regions ?? []).flatMap((r) => [...(r.type === "workflow_history" ? [r] : []), ...historyRegions(r.regions)]);
}

/** Each editable grid's columns and rows; one that fails shows its own message, not the whole page. */
async function loadGrids(slug: string, page: Page, signedIn: boolean): Promise<Record<string, GridView>> {
  const views = await Promise.all(
    gridRegions(page.regions).map(async (region): Promise<[string, GridView]> => {
      try {
        const data = await getGrid(slug, region.id, page.path);
        return [region.id, { data, save: signedIn ? saveGridAction : undefined }];
      } catch (error) {
        if (error instanceof ApiError && error.status === 401) throw error;
        if (!(error instanceof ApiError && (error.status === 403 || error.status === 404))) {
          console.error("grid rows failed", region.id, error);
        }
        return [region.id, { error: "The rows could not be loaded." }];
      }
    }),
  );
  return Object.fromEntries(views);
}

function gridRegions(regions: Region[] | undefined): Region[] {
  return (regions ?? []).flatMap((r) => [...(r.type === "editable_grid" ? [r] : []), ...gridRegions(r.regions)]);
}
