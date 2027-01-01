import Link from "next/link";
import { notFound } from "next/navigation";
import { connection } from "next/server";
import { Suspense } from "react";

import { AiDialog } from "@/components/builder/ai-dialog";
import { WarningPanel } from "@/components/builder/feedback";
import { PublishControl, VersionHistory } from "@/components/builder/lifecycle";
import { NavigationEditor } from "@/components/builder/navigation-editor";
import { PageManager, type PageRow } from "@/components/builder/page-manager";
import { SecurityEditor } from "@/components/builder/security-editor";
import { runtimeHref } from "@/components/renderer/page-renderer";
import { ErrorPanel } from "@/components/ui/error-panel";
import { StatusBadge } from "@/components/ui/status-badge";
import {
  ApiError,
  getAiStatus,
  getApplication,
  getAttributes,
  getDefinition,
  getDefinitionYaml,
  getSession,
  type AttributeList,
} from "@/lib/api";
import { draftWarnings, homePageId, nextPageNumber, type PageType } from "@/lib/builder/definition";
import { editableRevision } from "@/lib/builder/state";

import { signInAgainOn401 } from "../../guard";

const TABS = [
  { id: "pages", label: "Pages" },
  { id: "navigation", label: "Menu" },
  { id: "security", label: "Security" },
  { id: "history", label: "Versions" },
  { id: "metadata", label: "Metadata" },
] as const;
type Tab = (typeof TABS)[number]["id"];

export default function ApplicationPage({ params, searchParams }: PageProps<"/builder/apps/[slug]">) {
  return (
    <div className="flex flex-col gap-6">
      <Link href="/builder" className="text-sm text-slate-600 hover:underline">
        ← Applications
      </Link>
      <Suspense fallback={<p className="text-sm text-slate-500">Loading…</p>}>
        <ApplicationDetail params={params} searchParams={searchParams} />
      </Suspense>
    </div>
  );
}

async function ApplicationDetail({
  params,
  searchParams,
}: {
  params: Promise<{ slug: string }>;
  searchParams: Promise<Record<string, string | string[] | undefined>>;
}) {
  // Always render per request: the draft changes with every Builder edit.
  await connection();
  const { slug } = await params;
  const query = await searchParams;
  const tab: Tab = TABS.some((t) => t.id === query.tab) ? (query.tab as Tab) : "pages";
  const created = query.created === "1";
  const published = typeof query.published === "string" ? Number(query.published) : null;
  const here = `/builder/apps/${encodeURIComponent(slug)}`;

  let data;
  let session;
  try {
    [data, session] = await Promise.all([getApplication(slug), getSession()]);
  } catch (error) {
    if (error instanceof ApiError && error.status === 404) notFound();
    signInAgainOn401(error, here);
    return <ErrorPanel error={error} />;
  }
  const { application: app, versions } = data;
  // The server enforces `apps:write` on every save; this only hides controls that would fail.
  const canWrite = (session?.platform_roles ?? []).some((r) => r === "ADMIN" || r === "DEVELOPER");
  const draft = versions.find((v) => v.status === "draft") ?? null;
  const live = versions.find((v) => v.status === "published") ?? null;
  const editable = editableRevision(versions);

  let body: React.ReactNode = null;
  if (tab === "history") {
    body = <VersionHistory slug={app.slug} versions={versions} canWrite={canWrite} />;
  } else if (editable) {
    try {
      body = await tabBody(tab, app.slug, editable.revision, canWrite, live !== null);
    } catch (error) {
      signInAgainOn401(error, here);
      body = <ErrorPanel error={error} />;
    }
  }

  return (
    <>
      <div className="flex flex-wrap items-start justify-between gap-4">
        <div>
          <div className="flex items-center gap-3">
            <h1 className="text-2xl font-semibold tracking-tight">{app.name}</h1>
            <StatusBadge status={app.status} />
          </div>
          <p className="mt-1 font-mono text-xs text-slate-500">
            {app.slug} · {app.app_key}
          </p>
          {app.description && <p className="mt-2 max-w-2xl text-sm text-slate-600">{app.description}</p>}
        </div>
        {live && (
          <Link
            href={runtimeHref(app.slug, "/")}
            className="rounded-md border border-slate-300 bg-white px-4 py-2 text-sm font-medium hover:bg-slate-100"
          >
            Run application
          </Link>
        )}
      </div>

      {created && (
        <p role="status" className="rounded-md bg-emerald-50 px-3 py-2 text-sm text-emerald-900">
          Application created as draft r{draft?.revision ?? 1}. Add pages, then publish it.
        </p>
      )}
      {published !== null && live?.revision === published && (
        <p role="status" className="rounded-md bg-emerald-50 px-3 py-2 text-sm text-emerald-900">
          Revision r{published} is live.
        </p>
      )}
      {canWrite && draft && <PublishControl key={draft.checksum} slug={app.slug} draft={draft} live={live} />}

      <nav aria-label="Application sections" className="border-b border-slate-200">
        <ul className="-mb-px flex gap-4 text-sm">
          {TABS.map((t) => (
            <li key={t.id}>
              <Link
                href={t.id === "pages" ? here : `${here}?tab=${t.id}`}
                aria-current={t.id === tab ? "page" : undefined}
                className={`inline-block border-b-2 px-1 pb-2 font-medium ${
                  t.id === tab ? "border-orange-600 text-slate-900" : "border-transparent text-slate-500 hover:text-slate-800"
                }`}
              >
                {t.label}
              </Link>
            </li>
          ))}
        </ul>
      </nav>

      {editable && tab !== "history" && (
        <p className="text-xs text-slate-500">
          {editable.status === "draft"
            ? `Showing draft r${editable.revision}. Changes are saved to this draft and checked by the server at once.`
            : `Showing live r${editable.revision}. Your first change opens a new draft; users keep seeing r${editable.revision} until you publish.`}
        </p>
      )}
      {body}
    </>
  );
}

async function tabBody(tab: Exclude<Tab, "history">, slug: string, revision: number, canWrite: boolean, isLive: boolean) {
  if (tab === "metadata") {
    const yaml = await getDefinitionYaml(slug, revision);
    return (
      <section aria-labelledby="metadata-title" className="flex flex-col gap-2">
        <h2 id="metadata-title" className="text-lg font-semibold">
          Metadata (r{revision}, read-only)
        </h2>
        <pre className="max-h-[70vh] overflow-auto rounded-lg border border-slate-200 bg-slate-950 p-4 text-xs leading-relaxed text-slate-100">
          <code>{yaml}</code>
        </pre>
        <p className="text-xs text-slate-500">
          Export with{" "}
          <code className="rounded bg-slate-100 px-1 py-0.5">rustapex app export {slug} -o apps/{slug}/app.yaml</code>
        </p>
      </section>
    );
  }
  // AI status is a nicety: when it cannot be read, the dialog is left out.
  const [{ definition, checksum }, ai] = await Promise.all([
    getDefinition(slug, revision),
    tab === "pages" && canWrite ? getAiStatus().catch(() => null) : null,
  ]);
  const menu = definition.application.navigation;
  const pages = definition.pages.map((p) => ({ id: p.id, page_number: p.page_number, name: p.name }));
  const warnings = draftWarnings(definition);
  if (tab === "security") {
    // Values belong to the published application; a user without `apps:read` there sees none.
    let attributes: AttributeList | null = null;
    if (isLive) attributes = await getAttributes(slug).catch(() => null);
    return (
      <>
        <WarningPanel warnings={warnings} />
        <SecurityEditor slug={slug} base={checksum} definition={definition} canWrite={canWrite} attributes={attributes} />
      </>
    );
  }
  if (tab === "navigation") {
    return (
      <>
        <WarningPanel warnings={warnings} />
        <NavigationEditor
          slug={slug}
          base={checksum}
          definition={definition}
          type={menu?.type ?? "side_menu"}
          items={menu?.items ?? []}
          pages={pages}
          canWrite={canWrite}
        />
      </>
    );
  }
  const inMenu = new Set((menu?.items ?? []).map((i) => i.page));
  const rows: PageRow[] = definition.pages.map((p) => ({
    id: p.id,
    page_number: p.page_number,
    name: p.name,
    path: p.path,
    type: (p.type ?? "blank") as PageType,
    regions: (p.regions ?? []).length,
    inNavigation: inMenu.has(p.id),
  }));
  return (
    <>
      <WarningPanel warnings={warnings} />
      {ai?.allowed && (
        <div className="flex flex-wrap items-center gap-3">
          <AiDialog
            slug={slug}
            base={checksum}
            ai={ai}
            canWrite={canWrite}
            datasources={Object.keys(definition.datasources ?? {})}
          />
          <span className="text-xs text-slate-500">
            Describe a change; you review it as a diff before it is saved to the draft.
          </span>
        </div>
      )}
      <PageManager
        slug={slug}
        base={checksum}
        definition={definition}
        pages={rows}
        homePage={homePageId(definition)}
        nextNumber={nextPageNumber(definition)}
        canWrite={canWrite}
        runtimePrefix={isLive ? runtimeHref(slug, "/") : null}
      />
    </>
  );
}
