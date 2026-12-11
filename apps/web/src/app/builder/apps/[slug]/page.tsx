import Link from "next/link";
import { notFound } from "next/navigation";
import { connection } from "next/server";
import { Suspense } from "react";

import { runtimeHref } from "@/components/renderer/page-renderer";
import { ErrorPanel } from "@/components/ui/error-panel";
import { StatusBadge } from "@/components/ui/status-badge";
import { ApiError, getApplication } from "@/lib/api";
import { formatTimestamp } from "@/lib/format";

import { signInAgainOn401 } from "../../guard";

export default function ApplicationPage({ params }: PageProps<"/builder/apps/[slug]">) {
  return (
    <div className="flex flex-col gap-6">
      <Link href="/builder" className="text-sm text-slate-600 hover:underline">
        ← Applications
      </Link>
      <Suspense fallback={<p className="text-sm text-slate-500">Loading…</p>}>
        <ApplicationDetail params={params} />
      </Suspense>
    </div>
  );
}

async function ApplicationDetail({ params }: { params: Promise<{ slug: string }> }) {
  // Always render per request: metadata changes on publish, and errors must not be prerendered.
  await connection();
  const { slug } = await params;
  let data;
  try {
    data = await getApplication(slug);
  } catch (error) {
    if (error instanceof ApiError && error.status === 404) notFound();
    signInAgainOn401(error, `/builder/apps/${encodeURIComponent(slug)}`);
    return <ErrorPanel error={error} />;
  }
  const { application: app, versions } = data;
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
        {app.status === "published" && (
          <Link
            href={runtimeHref(app.slug, "/")}
            className="rounded-md bg-slate-900 px-4 py-2 text-sm font-medium text-white hover:bg-slate-700"
          >
            Run application
          </Link>
        )}
      </div>

      <section aria-labelledby="versions-title" className="rounded-lg border border-slate-200 bg-white shadow-sm">
        <h2 id="versions-title" className="border-b border-slate-200 px-4 py-3 text-sm font-semibold">
          Version history
        </h2>
        <table className="min-w-full divide-y divide-slate-200 text-sm">
          <thead className="bg-slate-50 text-left text-slate-600">
            <tr>
              <th scope="col" className="px-4 py-2 font-medium">Revision</th>
              <th scope="col" className="px-4 py-2 font-medium">Version</th>
              <th scope="col" className="px-4 py-2 font-medium">Status</th>
              <th scope="col" className="px-4 py-2 font-medium">Checksum</th>
              <th scope="col" className="px-4 py-2 font-medium">Saved</th>
              <th scope="col" className="px-4 py-2 font-medium">Published</th>
            </tr>
          </thead>
          <tbody className="divide-y divide-slate-100">
            {versions.map((v) => (
              <tr key={v.revision}>
                <td className="px-4 py-2 font-medium">r{v.revision}</td>
                <td className="px-4 py-2">{v.version}</td>
                <td className="px-4 py-2"><StatusBadge status={v.status} /></td>
                <td className="px-4 py-2 font-mono text-xs text-slate-500" title={v.checksum}>
                  {v.checksum.slice(0, 12)}
                </td>
                <td className="px-4 py-2 text-slate-600">{formatTimestamp(v.updated_at)}</td>
                <td className="px-4 py-2 text-slate-600">{formatTimestamp(v.published_at)}</td>
              </tr>
            ))}
          </tbody>
        </table>
      </section>

      <p className="text-xs text-slate-500">
        Export:{" "}
        <code className="rounded bg-slate-100 px-1 py-0.5">rustapex app export {app.slug} -o apps/{app.slug}/app.yaml</code>
      </p>
    </>
  );
}
