import Link from "next/link";
import { notFound } from "next/navigation";
import { connection } from "next/server";
import { Suspense } from "react";

import { PageRenderer, runtimeHref } from "@/components/renderer/page-renderer";
import { ErrorPanel } from "@/components/ui/error-panel";
import { ApiError, getAppShell, getRuntimePage } from "@/lib/api";

/**
 * Runtime UI: renders any published application page from its metadata.
 * `/apps/{slug}` opens the home page; `/apps/{slug}/a/b` opens the page with path `/a/b`.
 */
export default function RuntimePage({ params }: PageProps<"/apps/[slug]/[[...path]]">) {
  return (
    <Suspense fallback={<p className="p-8 text-sm text-slate-500">Loading application…</p>}>
      <Runtime params={params} />
    </Suspense>
  );
}

async function Runtime({ params }: { params: Promise<{ slug: string; path?: string[] }> }) {
  // Always render per request: metadata changes on publish, and errors must not be prerendered.
  await connection();
  const { slug, path } = await params;
  const pagePath = path && path.length > 0 ? `/${path.map(decodeURIComponent).join("/")}` : "";

  let shell, current;
  try {
    [shell, current] = await Promise.all([getAppShell(slug), getRuntimePage(slug, pagePath)]);
  } catch (error) {
    if (error instanceof ApiError && error.status === 404) notFound();
    if (error instanceof ApiError && error.code === "authentication_required") {
      return <SignInRequired message={error.message} />;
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
          <span className="text-xs text-slate-400">
            v{app.version} · r{current.revision}
          </span>
        </div>
      </header>
      <div className="flex flex-1">
        {!topMenu && navItems.length > 0 && (
          <aside className="w-56 shrink-0 border-r border-slate-200 bg-white p-3">{nav}</aside>
        )}
        <main className="flex-1 p-6 lg:p-8">
          <PageRenderer
            ctx={{ appSlug: app.slug, appName: app.name, pagePaths, page: current.page }}
          />
        </main>
      </div>
    </div>
  );
}

function SignInRequired({ message }: { message: string }) {
  return (
    <main className="mx-auto flex w-full max-w-lg flex-1 flex-col justify-center gap-3 px-6 py-16">
      <h1 className="text-2xl font-semibold">Sign-in required</h1>
      <p className="text-slate-600">{message}</p>
      <Link href="/" className="text-sm font-medium text-orange-700 hover:underline">
        ← Back
      </Link>
    </main>
  );
}
