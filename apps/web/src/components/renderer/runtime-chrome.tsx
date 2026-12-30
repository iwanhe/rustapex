import Link from "next/link";
import type { ReactNode } from "react";

import { signOut } from "@/app/login/actions";
import type { CurrentSession } from "@/lib/api";
import { runtimeHref } from "@/lib/naming";
import { themeStyle } from "@/lib/theme";
import type { AppShell } from "@/lib/types";

/**
 * The runtime frame around a page or the workflow inbox: application name, navigation (side
 * or top menu, plus the inbox for applications with workflows), version, signed-in user and
 * sign-out.
 */
export function RuntimeChrome({
  app,
  revision,
  session,
  activePageId,
  inboxActive = false,
  children,
}: {
  app: AppShell;
  revision: number;
  session: CurrentSession | null;
  activePageId?: string;
  inboxActive?: boolean;
  children: ReactNode;
}) {
  const navItems = app.navigation?.type === "none" ? [] : (app.navigation?.items ?? []);
  const topMenu = app.navigation?.type === "top_menu";
  const linkClass = (active: boolean) =>
    `rounded-md px-3 py-2 text-sm ${active ? "bg-primary font-medium text-on-primary" : "text-slate-700 hover:bg-slate-100"}`;
  const inboxPath = app.inbox_path ?? null;

  const nav = (
    <nav aria-label="Application" className={topMenu ? "flex gap-1" : "flex flex-col gap-1"}>
      {navItems.map((item) => {
        const active = item.page === activePageId;
        return (
          <Link
            key={item.page}
            href={runtimeHref(app.slug, item.path)}
            aria-current={active ? "page" : undefined}
            className={linkClass(active)}
          >
            {item.label}
          </Link>
        );
      })}
      {inboxPath && (
        <Link
          href={runtimeHref(app.slug, inboxPath)}
          aria-current={inboxActive ? "page" : undefined}
          className={linkClass(inboxActive)}
          data-testid="inbox-link"
        >
          Inbox
        </Link>
      )}
    </nav>
  );
  const hasNav = navItems.length > 0 || inboxPath !== null;

  return (
    <div
      className="flex min-h-full flex-1 flex-col"
      data-app={app.slug}
      data-revision={revision}
      data-theme={app.theme?.id ?? "default"}
      style={themeStyle(app.theme)}
    >
      <header className="border-b border-slate-200 bg-white">
        <div className="flex h-14 items-center justify-between gap-6 px-6">
          <Link href={runtimeHref(app.slug, "/")} className="font-semibold">
            {app.name}
          </Link>
          {topMenu && nav}
          <div className="flex items-center gap-4">
            <span className="text-xs text-slate-400">
              v{app.version} · r{revision}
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
        {!topMenu && hasNav && <aside className="w-56 shrink-0 border-r border-slate-200 bg-white p-3">{nav}</aside>}
        <main className="flex-1 p-6 lg:p-8">{children}</main>
      </div>
    </div>
  );
}
