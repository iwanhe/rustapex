import Link from "next/link";
import { connection } from "next/server";
import { Suspense } from "react";

import { runtimeHref } from "@/components/renderer/page-renderer";
import { ErrorPanel } from "@/components/ui/error-panel";
import { StatusBadge } from "@/components/ui/status-badge";
import { listApplications } from "@/lib/api";
import { formatTimestamp } from "@/lib/format";
import type { ApplicationSummary } from "@/lib/types";

import { signInAgainOn401 } from "./guard";

export default function BuilderHome() {
  return (
    <div className="flex flex-col gap-6">
      <div className="flex flex-wrap items-end justify-between gap-4">
        <div>
          <h1 className="text-2xl font-semibold tracking-tight">Applications</h1>
          <p className="mt-1 text-sm text-slate-600">
            Metadata-defined applications in the default workspace. Create one here, or import a definition with{" "}
            <code className="rounded bg-slate-100 px-1 py-0.5 text-xs">rustapex app import</code>.
          </p>
        </div>
        <Link
          href="/builder/new"
          className="rounded-md bg-slate-900 px-4 py-2 text-sm font-medium text-white hover:bg-slate-700"
        >
          New application
        </Link>
      </div>
      <Suspense fallback={<p className="text-sm text-slate-500">Loading applications…</p>}>
        <ApplicationTable />
      </Suspense>
    </div>
  );
}

async function ApplicationTable() {
  // Always render per request: metadata changes on publish, and errors must not be prerendered.
  await connection();
  let apps: ApplicationSummary[];
  try {
    apps = await listApplications();
  } catch (error) {
    signInAgainOn401(error, "/builder");
    return <ErrorPanel error={error} />;
  }
  if (apps.length === 0) {
    return (
      <div className="rounded-lg border border-dashed border-slate-300 bg-white p-8 text-center text-sm text-slate-600">
        No applications yet. Create one with <strong>New application</strong>, or import the sample:{" "}
        <code className="rounded bg-slate-100 px-1 py-0.5 text-xs">
          rustapex app import examples/hello-world/app.yaml --publish
        </code>
      </div>
    );
  }
  return (
    <div className="overflow-hidden rounded-lg border border-slate-200 bg-white shadow-sm">
      <table className="min-w-full divide-y divide-slate-200 text-sm">
        <thead className="bg-slate-50 text-left text-slate-600">
          <tr>
            <th scope="col" className="px-4 py-3 font-medium">Application</th>
            <th scope="col" className="px-4 py-3 font-medium">Status</th>
            <th scope="col" className="px-4 py-3 font-medium">Live</th>
            <th scope="col" className="px-4 py-3 font-medium">Draft</th>
            <th scope="col" className="px-4 py-3 font-medium">Updated</th>
            <th scope="col" className="px-4 py-3"><span className="sr-only">Actions</span></th>
          </tr>
        </thead>
        <tbody className="divide-y divide-slate-100">
          {apps.map((app) => (
            <tr key={app.id}>
              <td className="px-4 py-3">
                <Link href={`/builder/apps/${encodeURIComponent(app.slug)}`} className="font-medium hover:underline">
                  {app.name}
                </Link>
                <div className="font-mono text-xs text-slate-500">{app.slug}</div>
              </td>
              <td className="px-4 py-3"><StatusBadge status={app.status} /></td>
              <td className="px-4 py-3 text-slate-700">
                {app.published_revision ? `r${app.published_revision} · v${app.published_version}` : "—"}
              </td>
              <td className="px-4 py-3 text-slate-700">{app.draft_revision ? `r${app.draft_revision}` : "—"}</td>
              <td className="px-4 py-3 text-slate-600">{formatTimestamp(app.updated_at)}</td>
              <td className="px-4 py-3 text-right">
                {app.status === "published" && (
                  <Link href={runtimeHref(app.slug, "/")} className="text-sm font-medium text-orange-700 hover:underline">
                    Run ↗
                  </Link>
                )}
              </td>
            </tr>
          ))}
        </tbody>
      </table>
    </div>
  );
}
