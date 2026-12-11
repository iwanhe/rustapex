import Link from "next/link";
import { redirect } from "next/navigation";
import { connection } from "next/server";
import { Suspense } from "react";

import { NewApplicationForm } from "@/components/builder/new-application-form";
import { ErrorPanel } from "@/components/ui/error-panel";
import { getSession } from "@/lib/api";

import { signInAgainOn401 } from "../guard";

export const metadata = { title: "New application" };

export default function NewApplicationPage() {
  return (
    <div className="flex max-w-2xl flex-col gap-6">
      <Link href="/builder" className="text-sm text-slate-600 hover:underline">
        ← Applications
      </Link>
      <div>
        <h1 className="text-2xl font-semibold tracking-tight">New application</h1>
        <p className="mt-1 text-sm text-slate-600">
          The application starts as a draft with a home page and a menu. Nobody can run it until you publish it.
        </p>
      </div>
      <Suspense fallback={<p className="text-sm text-slate-500">Loading…</p>}>
        <NewApplication />
      </Suspense>
    </div>
  );
}

async function NewApplication() {
  await connection();
  let session;
  try {
    session = await getSession();
  } catch (error) {
    signInAgainOn401(error, "/builder/new");
    return <ErrorPanel error={error} />;
  }
  if (!session) redirect(`/login?${new URLSearchParams({ next: "/builder/new" }).toString()}`);
  // The server refuses the create without `apps:write`; this only explains it up front.
  const canWrite = session.platform_roles.some((r) => r === "ADMIN" || r === "DEVELOPER");
  if (!canWrite) {
    return (
      <p role="alert" className="rounded-md border border-amber-200 bg-amber-50 px-3 py-2 text-sm text-amber-900">
        Creating applications needs the ADMIN or DEVELOPER platform role. Ask an administrator for access.
      </p>
    );
  }
  return <NewApplicationForm defaultTimezone={"UTC"} />;
}
