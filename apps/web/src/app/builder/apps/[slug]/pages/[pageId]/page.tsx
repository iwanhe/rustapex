import Link from "next/link";
import { notFound } from "next/navigation";
import { connection } from "next/server";
import { Suspense } from "react";

import { AiDialog } from "@/components/builder/ai-dialog";
import { DesignerCanvas } from "@/components/builder/designer-canvas";
import { PageDesigner, type PaletteOption } from "@/components/builder/page-designer";
import { ErrorPanel } from "@/components/ui/error-panel";
import type { InspectorData } from "@/components/builder/inspector-panel";
import { ApiError, getAiStatus, getApplication, getDefinition, getSession, type AiStatus } from "@/lib/api";
import type { Definition } from "@/lib/builder/definition";
import {
  componentIssuePaths,
  componentTree,
  dropZones,
  exists,
  formatRef,
  moveTargets,
  paletteEntries,
  parseRef,
  placement,
  type ComponentRef,
} from "@/lib/builder/design";
import { loadDiscovery } from "@/lib/builder/discovery";
import { inspectorFields, inspectorTabs, parseTab } from "@/lib/builder/inspector";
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
  let ai: AiStatus | null = null;
  try {
    const [data, session] = await Promise.all([getApplication(slug), getSession()]);
    // The server enforces `apps:write` on every save; this only hides controls that would fail.
    canWrite = (session?.platform_roles ?? []).some((r) => r === "ADMIN" || r === "DEVELOPER");
    revision = editableRevision(data.versions);
    if (!revision) notFound();
    // AI status is a nicety: when it cannot be read, the dialog is left out.
    [{ definition, checksum }, ai] = await Promise.all([
      getDefinition(slug, revision.revision),
      canWrite ? getAiStatus().catch(() => null) : null,
    ]);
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
  const node = selected ? findNode(tree, formatRef(selected)) : undefined;
  const label = node?.label;
  const inspector =
    selected && node
      ? await inspectorData(slug, definition, page, selected, node, typeof query.tab === "string" ? query.tab : undefined)
      : undefined;
  const renamedFrom = typeof query.renamed === "string" && /^[A-Za-z][A-Za-z0-9_]{0,62}$/.test(query.renamed) ? query.renamed : undefined;
  const notice =
    query.added === "1" && label
      ? `“${label}” added. Saved to draft r${revision.revision}.`
      : renamedFrom && selected
        ? `Renamed ${renamedFrom} to ${selected.id}; its references follow. Saved to draft r${revision.revision}.`
        : undefined;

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
        <div className="mt-2 flex flex-wrap items-center gap-4 text-sm">
          <Link href={`${here}/preview`} className="font-medium text-orange-700 hover:underline">
            Preview at device widths
          </Link>
          <AiDialog
            slug={slug}
            base={checksum}
            ai={ai}
            canWrite={canWrite}
            datasources={Object.keys(definition.datasources ?? {})}
            page={{ id: page.id, name: page.name }}
          />
        </div>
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
        definition={definition}
        canWrite={canWrite}
        selected={selected ? formatRef(selected) : undefined}
        palette={palette}
        datasources={Object.keys(definition.datasources ?? {})}
        tree={tree}
        moveTargets={selected && canWrite ? moveTargets(definition, page, selected) : []}
        designHref={here}
        notice={notice}
        inspector={inspector}
        canvas={
          <DesignerCanvas
            ctx={{ appSlug: slug, appName: definition.application.name, pagePaths, page }}
            selected={selected}
            hrefFor={(ref) => `${here}?sel=${encodeURIComponent(formatRef(ref))}`}
            zones={canWrite ? dropZones(definition, page) : undefined}
          />
        }
      />
    </div>
  );
}

type Node = ReturnType<typeof componentTree>["regions"][number];

function findNode(tree: ReturnType<typeof componentTree>, ref: string): Node | undefined {
  const walk = (nodes: Node[]): Node | undefined => {
    for (const node of nodes) {
      if (formatRef(node.ref) === ref) return node;
      const found = walk(node.children);
      if (found) return found;
    }
    return undefined;
  };
  return walk([...tree.regions, ...tree.validations, ...tree.actions]);
}

/**
 * The inspector of the selected component (E08-007), with what schema discovery knows about
 * its tables and columns. Discovery needs a reachable datasource; without it the pickers are
 * free text and the server checks the names when the draft is published.
 */
async function inspectorData(
  slug: string,
  definition: Definition,
  page: Definition["pages"][number],
  ref: ComponentRef,
  node: Node,
  requestedTab: string | undefined,
): Promise<InspectorData> {
  const { discovery, failed } = await loadDiscovery(slug, page, ref);
  const fields = inspectorFields(definition, page, ref, discovery);
  const tabs = inspectorTabs(fields);
  const tab = parseTab(requestedTab);
  return {
    ref: formatRef(ref),
    label: node.label,
    detail: node.detail,
    fields,
    tabs,
    tab: tab && tabs.includes(tab) ? tab : tabs[0] ?? "general",
    pointer: componentIssuePaths(definition, page.id, ref),
    discoveryNote: failed ? "Some tables or columns could not be read from the database, so they are typed by hand." : undefined,
  };
}
