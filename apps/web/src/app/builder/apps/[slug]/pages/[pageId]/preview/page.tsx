import Link from "next/link";
import { notFound } from "next/navigation";
import { connection } from "next/server";
import { Suspense } from "react";

import { ErrorPanel } from "@/components/ui/error-panel";
import { ApiError, getApplication, getDefinition } from "@/lib/api";
import { parseViewport, previewHref, VIEWPORT_NAMES, VIEWPORTS } from "@/lib/builder/preview";
import { editableRevision } from "@/lib/builder/state";

import { signInAgainOn401 } from "../../../../../guard";

/**
 * The Builder's preview of a page (E08-009): the draft page framed at a device width.
 * The framed page is `/preview/{slug}/{pageId}`, which the Rust server only serves to
 * platform roles that may read drafts.
 */
export default function PreviewFramePage({ params, searchParams }: PageProps<"/builder/apps/[slug]/pages/[pageId]/preview">) {
  return (
    <Suspense fallback={<p className="text-sm text-slate-500">Loading…</p>}>
      <PreviewFrame params={params} searchParams={searchParams} />
    </Suspense>
  );
}

async function PreviewFrame({
  params,
  searchParams,
}: {
  params: Promise<{ slug: string; pageId: string }>;
  searchParams: Promise<Record<string, string | string[] | undefined>>;
}) {
  await connection();
  const { slug, pageId } = await params;
  const query = await searchParams;
  const viewport = parseViewport(typeof query.viewport === "string" ? query.viewport : undefined);
  const designHref = `/builder/apps/${encodeURIComponent(slug)}/pages/${encodeURIComponent(pageId)}`;

  let definition;
  let revision;
  try {
    revision = editableRevision((await getApplication(slug)).versions);
    if (!revision) notFound();
    ({ definition } = await getDefinition(slug, revision.revision));
  } catch (error) {
    if (error instanceof ApiError && error.status === 404) notFound();
    signInAgainOn401(error, `${designHref}/preview`);
    return <ErrorPanel error={error} />;
  }
  const page = definition.pages.find((p) => p.id === pageId);
  if (!page) notFound();
  const size = VIEWPORTS[viewport];

  return (
    <div className="flex flex-col gap-4">
      <nav aria-label="Breadcrumb" className="text-sm text-slate-600">
        <Link href={designHref} className="hover:underline">
          ← Page Designer
        </Link>
      </nav>
      <div className="flex flex-wrap items-end justify-between gap-3">
        <div>
          <h1 className="text-2xl font-semibold tracking-tight">
            Preview of page {page.page_number}: {page.name}
          </h1>
          <p className="mt-1 text-xs text-slate-500">
            {revision.status === "draft" ? `Draft r${revision.revision}` : `Live r${revision.revision}`} as the runtime renders it,
            without data. Only Builder users can see this preview.
          </p>
        </div>
        <nav aria-label="Device width" className="flex gap-1">
          {VIEWPORT_NAMES.map((name) => (
            <Link
              key={name}
              href={`${designHref}/preview${name === "desktop" ? "" : `?viewport=${name}`}`}
              aria-current={name === viewport ? "page" : undefined}
              className={`rounded-md border px-3 py-1 text-sm font-medium ${
                name === viewport ? "border-orange-300 bg-orange-50 text-orange-900" : "border-slate-300 bg-white hover:bg-slate-100"
              }`}
            >
              {VIEWPORTS[name].label} <span className="text-xs font-normal text-slate-500">{VIEWPORTS[name].width}px</span>
            </Link>
          ))}
        </nav>
      </div>
      <div className="overflow-x-auto rounded-lg border border-slate-200 bg-slate-100 p-4">
        <iframe
          src={previewHref(slug, page.id)}
          title={`Preview of ${page.name} at ${size.label.toLowerCase()} width`}
          width={size.width}
          height={size.height}
          // No forms, pop-ups or navigation of the Builder from inside the preview.
          sandbox="allow-same-origin allow-scripts"
          referrerPolicy="same-origin"
          className="mx-auto block max-w-none rounded-md border border-slate-300 bg-white shadow-sm"
          data-viewport={viewport}
        />
      </div>
    </div>
  );
}
