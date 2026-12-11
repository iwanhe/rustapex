import Link from "next/link";
import { notFound, redirect } from "next/navigation";
import { connection } from "next/server";
import { Suspense } from "react";

import { PageRenderer, runtimeHref } from "@/components/renderer/page-renderer";
import type { FormBinding } from "@/components/renderer/form-region";
import { ErrorPanel } from "@/components/ui/error-panel";
import { signOut } from "@/app/login/actions";
import { ApiError, getAppShell, getPageState, getRuntimePage, getSession } from "@/lib/api";
import type { Page, Region } from "@/lib/metadata.generated";

import { submitPageAction } from "./actions";

/**
 * Runtime UI: renders any published application page from its metadata.
 * `/apps/{slug}` opens the home page; `/apps/{slug}/a/b` opens the page with path `/a/b`.
 * A page with a form is bound to a record with `?key=…` (E04-007), or to a new record.
 */
export default function RuntimePage({ params, searchParams }: PageProps<"/apps/[slug]/[[...path]]">) {
  return (
    <Suspense fallback={<p className="p-8 text-sm text-slate-500">Loading application…</p>}>
      <Runtime params={params} searchParams={searchParams} />
    </Suspense>
  );
}

/** The page's form region with a table source (the server allows at most one). */
function boundForm(regions: Region[] | undefined): Region | undefined {
  for (const region of regions ?? []) {
    if (region.type === "form" && region.source) return region;
    const nested = boundForm(region.regions);
    if (nested) return nested;
  }
  return undefined;
}

/** Binds the page's form (if any) to the record `key`, or to a new record (E04-007). */
async function bindForm(
  slug: string,
  page: Page,
  locale: string | null,
  key: string | undefined,
): Promise<FormBinding | undefined> {
  const region = boundForm(page.regions);
  if (!region) return undefined;
  const state = await getPageState(slug, page.path, key);
  return {
    regionId: region.id,
    // Every server render is a new binding, so the form starts from the server's values.
    instance: crypto.randomUUID(),
    key: state.key,
    items: state.items,
    rules: state.validation_rules,
    locale,
    submit: submitPageAction,
  };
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
  const rawKey = (await searchParams).key;
  const recordKey = typeof rawKey === "string" && rawKey !== "" ? rawKey : undefined;

  let shell, current, session;
  let form: FormBinding | undefined;
  try {
    [shell, current, session] = await Promise.all([
      getAppShell(slug),
      getRuntimePage(slug, pagePath),
      getSession(),
    ]);
    form = await bindForm(slug, current.page, current.application.settings?.locale ?? null, recordKey);
  } catch (error) {
    if (error instanceof ApiError && error.status === 404) notFound();
    if (error instanceof ApiError && error.code === "authentication_required") {
      // AC-05: protected pages send anonymous visitors to sign-in, then back here.
      const here = `/apps/${encodeURIComponent(slug)}${pagePath.split("/").map(encodeURIComponent).join("/")}`;
      redirect(`/login?${new URLSearchParams({ next: here }).toString()}`);
    }
    return (
      <div className="p-8">
        <ErrorPanel error={error} />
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
            ctx={{ appSlug: app.slug, appName: app.name, pagePaths, page: current.page, form }}
          />
        </main>
      </div>
    </div>
  );
}
