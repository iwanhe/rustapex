import Link from "next/link";
import { notFound } from "next/navigation";
import { connection } from "next/server";
import { Suspense } from "react";

import { DesignerCanvas } from "@/components/builder/designer-canvas";
import { PageDesigner, type PaletteOption } from "@/components/builder/page-designer";
import { ErrorPanel } from "@/components/ui/error-panel";
import { ApiError, getApplication, getDefinition, getSession } from "@/lib/api";
import { componentTree, exists, formatRef, paletteEntries, parseRef, placement } from "@/lib/builder/design";
import { editableRevision } from "@/lib/builder/state";

import { signInAgainOn401 } from "../../../../guard";

export default function DesignerPage({ params, searchParams }: PageProps<"/builder/apps/[slug]/pages/[pageId]">) {
  return (
    <Suspense fallback={<p className="text-sm text-slate-500">Loading…</p>}>
      <Designer params={params} searchParams={searchParams} />
    </Suspense>
  );
}

async function Designer({
  params,
  searchParams,
}: {
  params: Promise<{ slug: string; pageId: string }>;
  searchParams: Promise<Record<string, string | string[] | undefined>>;
}) {
  // Always render per request: the draft changes with every Designer edit.
  await connection();
  const { slug, pageId } = await params;
  const query = await searchParams;
  const appHref = `/builder/apps/${encodeURIComponent(slug)}`;
  const here = `${appHref}/pages/${encodeURIComponent(pageId)}`;

  let definition;
  let checksum;
  let revision;
  let canWrite;
  try {
    const [data, session] = await Promise.all([getApplication(slug), getSession()]);
    // The server enforces `apps:write` on every save; this only hides controls that would fail.
    canWrite = (session?.platform_roles ?? []).some((r) => r === "ADMIN" || r === "DEVELOPER");
    revision = editableRevision(data.versions);
    if (!revision) notFound();
    ({ definition, checksum } = await getDefinition(slug, revision.revision));
  } catch (error) {
    if (error instanceof ApiError && error.status === 404) notFound();
    signInAgainOn401(error, here);
    return <ErrorPanel error={error} />;
  }
  const page = definition.pages.find((p) => p.id === pageId);
  if (!page) notFound();

  // A selection that no longer exists (removed, or a stale link) selects nothing.
  const requested = parseRef(typeof query.sel === "string" ? query.sel : undefined);
  const selected = exists(page, requested) ? requested : undefined;
  const palette: PaletteOption[] = paletteEntries().map((entry) => ({
    ...entry,
    placement: placement(definition, page, entry, selected),
  }));
  const tree = componentTree(page);
  const pagePaths = Object.fromEntries(definition.pages.map((p) => [p.id, p.path]));
  const label = selected ? findLabel(tree, formatRef(selected)) : undefined;
  const notice = query.added === "1" && label ? `“${label}” added. Saved to draft r${revision.revision}.` : undefined;

  return (
    <div className="flex flex-col gap-4">
      <nav aria-label="Breadcrumb" className="text-sm text-slate-600">
        <Link href={appHref} className="hover:underline">
          ← {definition.application.name}
        </Link>
      </nav>
      <div>
        <h1 className="text-2xl font-semibold tracking-tight">
          Page {page.page_number}: {page.name}
        </h1>
        <p className="mt-1 text-xs text-slate-500">
          {revision.status === "draft"
            ? `Page Designer · draft r${revision.revision}. Changes are saved to this draft and checked by the server at once.`
            : `Page Designer · live r${revision.revision}. Your first change opens a new draft.`}
        </p>
      </div>
      <PageDesigner
        slug={slug}
        pageId={page.id}
        base={checksum}
        canWrite={canWrite}
        selected={selected ? formatRef(selected) : undefined}
        palette={palette}
        datasources={Object.keys(definition.datasources ?? {})}
        tree={tree}
        designHref={here}
        notice={notice}
        canvas={
          <DesignerCanvas
            ctx={{ appSlug: slug, appName: definition.application.name, pagePaths, page }}
            selected={selected}
            hrefFor={(ref) => `${here}?sel=${encodeURIComponent(formatRef(ref))}`}
          />
        }
      />
    </div>
  );
}

function findLabel(tree: ReturnType<typeof componentTree>, ref: string): string | undefined {
  const walk = (nodes: ReturnType<typeof componentTree>["regions"]): string | undefined => {
    for (const node of nodes) {
      if (formatRef(node.ref) === ref) return node.label;
      const found = walk(node.children);
      if (found) return found;
    }
    return undefined;
  };
  return walk([...tree.regions, ...tree.validations, ...tree.actions]);
}
