import type { Metadata } from "next";
import { notFound } from "next/navigation";
import { connection } from "next/server";
import { Suspense } from "react";

import { PageRenderer } from "@/components/renderer/page-renderer";
import { ErrorPanel } from "@/components/ui/error-panel";
import { ApiError, getApplication, getDefinition } from "@/lib/api";
import { previewLinks } from "@/lib/builder/preview";
import { editableRevision } from "@/lib/builder/state";

export const metadata: Metadata = { title: "Preview", robots: { index: false, follow: false } };

/**
 * The draft preview of one page (E08-009), shown in a frame by the Builder's preview page.
 *
 * It renders the page of the version the Builder edits (the open draft, else the live
 * version) with the runtime renderer and no data: the layout as it will run. The definition
 * is read with the visitor's own session, so the Rust server decides who sees a draft: only
 * platform roles with `apps:read` (ADMIN, DEVELOPER, AUDITOR). A runtime user gets the
 * server's 403 and never the draft. The runtime itself only ever serves published versions.
 */
export default function PreviewPage({ params }: PageProps<"/preview/[slug]/[pageId]">) {
  return (
    <Suspense fallback={<p className="p-6 text-sm text-slate-500">Loading preview…</p>}>
      <Preview params={params} />
    </Suspense>
  );
}

async function Preview({ params }: { params: Promise<{ slug: string; pageId: string }> }) {
  await connection();
  const { slug, pageId } = await params;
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

  return (
    <div className="flex min-h-full flex-col">
      <p
        role="note"
        className="border-b border-amber-200 bg-amber-50 px-4 py-1.5 text-center text-xs font-medium text-amber-900"
      >
        {revision.status === "draft"
          ? `Preview of draft r${revision.revision}. Not live; data is not loaded.`
          : `Preview of live r${revision.revision}. Data is not loaded.`}
      </p>
      <main className="mx-auto w-full max-w-6xl flex-1 px-4 py-6 sm:px-6">
        <PageRenderer
          ctx={{
            appSlug: slug,
            appName: definition.application.name,
            pagePaths,
            page,
            href: previewLinks(slug, definition),
          }}
        />
      </main>
    </div>
  );
}
