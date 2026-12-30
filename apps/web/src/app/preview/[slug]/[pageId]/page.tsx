import type { Metadata } from "next";
import { notFound } from "next/navigation";
import { connection } from "next/server";
import { Suspense } from "react";

import type { FormBinding } from "@/components/renderer/form-region";
import { PageRenderer, type ReportView } from "@/components/renderer/page-renderer";
import { ErrorPanel } from "@/components/ui/error-panel";
import { ApiError, getApplication, getDefinition, getPreviewRows, getPreviewState } from "@/lib/api";
import { previewLinks } from "@/lib/builder/preview";
import { editableRevision } from "@/lib/builder/state";
import type { Page } from "@/lib/metadata.generated";
import { boundForm, reportRegions } from "@/lib/page-data";
import { paramPairs, reportQuery, type SearchParams } from "@/lib/report-view";

import { searchPreviewLovAction, submitPreviewAction, uploadPreviewAction } from "./actions";

export const metadata: Metadata = { title: "Preview", robots: { index: false, follow: false } };

/**
 * The draft preview of one page (E08-009), shown in a frame by the Builder's preview page.
 *
 * It renders the page of the version the Builder edits (the open draft, else the live
 * version) with the runtime renderer, and with data (#132): reports read their rows and a form
 * its record (`?key=`) through the preview endpoints, as the visitor would read them in the
 * runtime (their own application roles and row policies). The definition and the data are
 * read with the visitor's own session, so the Rust server decides who sees a draft: only
 * platform roles with `apps:read` (ADMIN, DEVELOPER, AUDITOR). A runtime user gets the
 * server's 403 and never the draft. The preview never writes: a submit is refused by the
 * server, lists are not searched and files are not uploaded. The runtime itself only ever
 * serves published versions.
 */
export default function PreviewPage({ params, searchParams }: PageProps<"/preview/[slug]/[pageId]">) {
  return (
    <Suspense fallback={<p className="p-6 text-sm text-slate-500">Loading preview…</p>}>
      <Preview params={params} searchParams={searchParams} />
    </Suspense>
  );
}

/** A region's or the form's failure, as text shown in its place. */
function failure(error: unknown): string {
  if (error instanceof ApiError) return error.message;
  console.error("preview data failed", error);
  return "The data could not be loaded.";
}

/** Each report-like region's rows; one that fails shows its own message, not the whole page. */
async function loadReports(slug: string, page: Page, search: SearchParams): Promise<Record<string, ReportView>> {
  const params = paramPairs(search);
  const views = await Promise.all(
    reportRegions(page.regions).map(async (region): Promise<[string, ReportView]> => {
      const query = reportQuery(region.id, search);
      try {
        return [region.id, { query, params, rows: await getPreviewRows(slug, region.id, query) }];
      } catch (error) {
        return [region.id, { query, params, error: failure(error) }];
      }
    }),
  );
  return Object.fromEntries(views);
}

/** The page's form bound to the record `key` (or a new record), read only; none on failure. */
async function bindForm(
  slug: string,
  page: Page,
  locale: string | null,
  key: string | undefined,
): Promise<{ form?: FormBinding; error?: string }> {
  const bound = boundForm(page.regions);
  if (!bound) return {};
  const { region, filter } = bound;
  try {
    const state = await getPreviewState(slug, page.id, filter ? undefined : key);
    return {
      form: {
        regionId: region.id,
        instance: crypto.randomUUID(),
        key: state.key,
        items: state.items,
        rules: state.validation_rules,
        lovs: state.lovs ?? {},
        lovParents: state.lov_parents ?? {},
        files: state.files ?? {},
        filter,
        locale,
        upload: uploadPreviewAction,
        submit: submitPreviewAction.bind(null, page.id),
        searchLov: searchPreviewLovAction,
      },
    };
  } catch (error) {
    return { error: failure(error) };
  }
}

async function Preview({
  params,
  searchParams,
}: {
  params: Promise<{ slug: string; pageId: string }>;
  searchParams: Promise<SearchParams>;
}) {
  await connection();
  const { slug, pageId } = await params;
  const search = await searchParams;
  const rawKey = search.key;
  const recordKey = typeof rawKey === "string" && rawKey !== "" ? rawKey : undefined;
  let definition;
  let revision;
  try {
    revision = editableRevision((await getApplication(slug)).versions);
    if (!revision) notFound();
    ({ definition } = await getDefinition(slug, revision.revision));
  } catch (error) {
    if (error instanceof ApiError && error.status === 404) notFound();
    return (
      <main className="p-6">
        <ErrorPanel error={error} />
      </main>
    );
  }
  const page = definition.pages.find((p) => p.id === pageId);
  if (!page) notFound();
  const pagePaths = Object.fromEntries(definition.pages.map((p) => [p.id, p.path]));
  const locale = definition.application.settings?.locale ?? null;
  const [bound, reports] = await Promise.all([
    bindForm(slug, page, locale, recordKey),
    loadReports(slug, page, search),
  ]);

  return (
    <div className="flex min-h-full flex-col">
      <p
        role="note"
        className="border-b border-amber-200 bg-amber-50 px-4 py-1.5 text-center text-xs font-medium text-amber-900"
      >
        {revision.status === "draft"
          ? `Preview of draft r${revision.revision}. Not live. Data is shown as you would see it; nothing is saved.`
          : `Preview of live r${revision.revision}. Data is shown as you would see it; nothing is saved.`}
      </p>
      {bound.error && (
        <p role="alert" className="border-b border-rose-200 bg-rose-50 px-4 py-1.5 text-center text-xs text-rose-900">
          The form shows no record: {bound.error}
        </p>
      )}
      <main className="mx-auto w-full max-w-6xl flex-1 px-4 py-6 sm:px-6">
        <PageRenderer
          ctx={{
            appSlug: slug,
            appName: definition.application.name,
            pagePaths,
            page,
            form: bound.form,
            reports,
            locale,
            href: previewLinks(slug, definition),
          }}
        />
      </main>
    </div>
  );
}
