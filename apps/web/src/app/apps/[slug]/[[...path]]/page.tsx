import Link from "next/link";
import { headers } from "next/headers";
import { notFound, redirect } from "next/navigation";
import { connection } from "next/server";
import { Suspense } from "react";

import { PageRenderer, runtimeHref, type ReportView } from "@/components/renderer/page-renderer";
import type { FormBinding } from "@/components/renderer/form-region";
import { ErrorPanel } from "@/components/ui/error-panel";
import { signOut } from "@/app/login/actions";
import { ApiError, getAppShell, getPageState, getRegionRows, getRuntimePage, getSession } from "@/lib/api";
import type { Page, Region } from "@/lib/metadata.generated";
import { plainParams, reportQuery, type SearchParams } from "@/lib/report-view";
import { querySource, tableSource } from "@/lib/sources";

import { searchLovAction, submitPageAction } from "./actions";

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
    filter,
    locale,
    submit: submitPageAction,
    searchLov: searchLovAction,
  };
}

/** Report regions with a table or query source (#123), nested ones included. */
function reportRegions(regions: Region[] | undefined): Region[] {
  return (regions ?? []).flatMap((region) => [
    ...((region.type === "report" || region.type === "interactive_report") && (tableSource(region) || querySource(region))
      ? [region]
      : []),
    ...reportRegions(region.regions),
  ]);
}

/** Loads each report's rows; a report that fails shows its own message, not the whole page. */
async function loadReports(slug: string, page: Page, search: SearchParams): Promise<Record<string, ReportView>> {
  const params = plainParams(search);
  const views = await Promise.all(
    reportRegions(page.regions).map(async (region): Promise<[string, ReportView]> => {
      const query = reportQuery(region.id, search);
      try {
        return [region.id, { query, params, rows: await getRegionRows(slug, region.id, query) }];
      } catch (error) {
        // Sign-in and access failures stop the page; anything else stays in the region.
        if (error instanceof ApiError && (error.status === 401 || error.status === 403)) throw error;
        const message =
          error instanceof ApiError && error.status === 400 ? error.message : "The rows could not be loaded.";
        if (!(error instanceof ApiError && error.status === 400)) console.error("report rows failed", region.id, error);
        return [region.id, { query, params, error: message }];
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

  const app = current.application;
  const pagePaths = Object.fromEntries(shell.pages.map((p) => [p.id, p.path]));
  const navItems = app.navigation?.type === "none" ? [] : (app.navigation?.items ?? []);
  const topMenu = app.navigation?.type === "top_menu";

  const nav = (
    <nav aria-label="Application" className={topMenu ? "flex gap-1" : "flex flex-col gap-1"}>
      {navItems.map((item) => {
        const active = item.page === current.page.id;
        return (
          <Link
            key={item.page}
            href={runtimeHref(app.slug, item.path)}
            aria-current={active ? "page" : undefined}
            className={`rounded-md px-3 py-2 text-sm ${active ? "bg-slate-900 font-medium text-white" : "text-slate-700 hover:bg-slate-100"}`}
          >
            {item.label}
          </Link>
        );
      })}
    </nav>
  );

  return (
    <div className="flex min-h-full flex-1 flex-col" data-app={app.slug} data-revision={current.revision}>
      <header className="border-b border-slate-200 bg-white">
        <div className="flex h-14 items-center justify-between gap-6 px-6">
          <Link href={runtimeHref(app.slug, "/")} className="font-semibold">
            {app.name}
          </Link>
          {topMenu && nav}
          <div className="flex items-center gap-4">
            <span className="text-xs text-slate-400">
              v{app.version} · r{current.revision}
            </span>
            {session && (
              <form action={signOut} className="flex items-center gap-2 text-sm">
                <span className="text-slate-600" data-testid="signed-in-user">
                  {session.user.display_name ?? session.user.username}
                </span>
                <button type="submit" className="rounded-md border border-slate-300 px-2 py-1 hover:bg-slate-100">
                  Sign out
                </button>
              </form>
            )}
          </div>
        </div>
      </header>
      <div className="flex flex-1">
        {!topMenu && navItems.length > 0 && (
          <aside className="w-56 shrink-0 border-r border-slate-200 bg-white p-3">{nav}</aside>
        )}
        <main className="flex-1 p-6 lg:p-8">
          <PageRenderer
            ctx={{ appSlug: app.slug, appName: app.name, pagePaths, page: current.page, form, reports }}
          />
        </main>
      </div>
    </div>
  );
}
