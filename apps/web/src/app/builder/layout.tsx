import Link from "next/link";
import { Suspense } from "react";

import { AuditLink, JobsLink, UserMenu } from "./user-menu";

export const metadata = { title: "Builder" };

export default function BuilderLayout({ children }: LayoutProps<"/builder">) {
  return (
    <div className="flex min-h-full flex-1 flex-col">
      <header className="border-b border-slate-200 bg-white">
        <div className="mx-auto flex h-14 w-full max-w-7xl items-center justify-between px-6">
          <Link href="/builder" className="flex items-center gap-2 font-semibold">
            <span className="rounded bg-orange-600 px-1.5 py-0.5 text-xs font-bold text-white">RA</span>
            RustAPEX Builder
          </Link>
          <div className="flex items-center gap-4">
            <Suspense fallback={null}>
              <JobsLink />
            </Suspense>
            <Suspense fallback={null}>
              <AuditLink />
            </Suspense>
            <Suspense fallback={null}>
              <UserMenu />
            </Suspense>
          </div>
        </div>
      </header>
      <main className="mx-auto w-full max-w-7xl flex-1 px-6 py-8">{children}</main>
    </div>
  );
}
