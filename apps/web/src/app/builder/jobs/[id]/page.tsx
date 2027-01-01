import Link from "next/link";
import { notFound } from "next/navigation";
import { connection } from "next/server";
import { Suspense } from "react";

import { JobRequeue } from "@/components/builder/job-requeue";
import { ErrorPanel } from "@/components/ui/error-panel";
import { ApiError, getJob, getSession, listApplications } from "@/lib/api";
import { formatTimestamp } from "@/lib/format";
import { applicationJob, isJobId, payloadText, runsAs } from "@/lib/jobs";

import { signInAgainOn401 } from "../../guard";

export const metadata = { title: "Background job" };

/** One background job with its trail (E02-008): every attempt, and who queued it again. */
export default function JobPage({ params }: PageProps<"/builder/jobs/[id]">) {
  return (
    <div className="flex flex-col gap-6">
      <Link href="/builder/jobs" className="text-sm text-slate-600 hover:underline">
        ← Background jobs
      </Link>
      <Suspense fallback={<p className="text-sm text-slate-500">Loading the job…</p>}>
        <JobDetail params={params} />
      </Suspense>
    </div>
  );
}

async function JobDetail({ params }: { params: Promise<{ id: string }> }) {
  await connection();
  const { id } = await params;
  if (!isJobId(id)) notFound();
  let detail: Awaited<ReturnType<typeof getJob>>;
  try {
    detail = await getJob(id);
  } catch (error) {
    signInAgainOn401(error, `/builder/jobs/${id}`);
    if (error instanceof ApiError && error.status === 404) notFound();
    return <ErrorPanel error={error} />;
  }
  const { job, events } = detail;
  const [apps, session] = await Promise.all([
    listApplications().catch(() => []),
    getSession().catch(() => null),
  ]);
  const application = job.application_id
    ? (apps.find((a) => a.id === job.application_id)?.slug ?? job.application_id)
    : null;
  const canManage = session?.platform_roles.includes("ADMIN") ?? false;
  const name = applicationJob(job);
  return (
    <>
      <div className="flex flex-wrap items-start justify-between gap-4">
        <div>
          <h1 className="text-2xl font-semibold tracking-tight">
            <span className="font-mono">{job.kind}</span>
            {name && <span className="ml-2 text-slate-500">{name}</span>}
          </h1>
          <p className="mt-1 font-mono text-xs text-slate-500">{job.id}</p>
        </div>
        {canManage && <JobRequeue id={job.id} maxAttempts={job.max_attempts} dead={job.status === "dead"} />}
      </div>
      <dl className="grid grid-cols-2 gap-x-6 gap-y-2 rounded-lg border border-slate-200 bg-white p-4 text-sm shadow-sm md:grid-cols-4">
        <Fact label="Status" value={job.status} testId="job-detail-status" />
        <Fact label="Attempts" value={`${job.attempts} / ${job.max_attempts}`} />
        <Fact label="Application" value={application ?? "—"} />
        <Fact label="Runs as" value={runsAs(job) ?? "—"} />
        <Fact label="Created" value={formatTimestamp(job.created_at)} />
        <Fact label="Due" value={formatTimestamp(job.run_at)} />
        <Fact label="Finished" value={formatTimestamp(job.finished_at)} />
        <Fact label="Last error" value={job.last_error ?? "—"} />
      </dl>
      <section aria-labelledby="payload-title" className="flex flex-col gap-2">
        <h2 id="payload-title" className="text-sm font-semibold">
          Payload
        </h2>
        <pre className="overflow-x-auto rounded-lg border border-slate-200 bg-slate-50 p-3 text-xs">
          {payloadText(job.payload)}
        </pre>
      </section>
      <section aria-labelledby="trail-title" className="overflow-x-auto rounded-lg border border-slate-200 bg-white shadow-sm">
        <h2 id="trail-title" className="border-b border-slate-200 px-4 py-3 text-sm font-semibold">
          Trail
        </h2>
        <table className="min-w-full divide-y divide-slate-200 text-sm" data-testid="job-trail">
          <thead className="bg-slate-50 text-left text-slate-600">
            <tr>
              <th scope="col" className="px-4 py-2 font-medium">Time</th>
              <th scope="col" className="px-4 py-2 font-medium">Attempt</th>
              <th scope="col" className="px-4 py-2 font-medium">Event</th>
              <th scope="col" className="px-4 py-2 font-medium">Worker</th>
              <th scope="col" className="px-4 py-2 font-medium">Error</th>
            </tr>
          </thead>
          <tbody className="divide-y divide-slate-100 align-top">
            {events.map((e) => (
              <tr key={e.id}>
                <td className="whitespace-nowrap px-4 py-2 text-slate-600">{formatTimestamp(e.created_at)}</td>
                <td className="px-4 py-2">{e.attempt}</td>
                <td className="px-4 py-2 font-mono text-xs" data-testid="job-event">
                  {e.event}
                </td>
                <td className="px-4 py-2 font-mono text-xs">{e.worker ?? "—"}</td>
                <td className="max-w-md break-words px-4 py-2 text-xs text-slate-700">{e.error ?? "—"}</td>
              </tr>
            ))}
          </tbody>
        </table>
      </section>
    </>
  );
}

function Fact({ label, value, testId }: { label: string; value: string; testId?: string }) {
  return (
    <div>
      <dt className="text-xs font-medium text-slate-500">{label}</dt>
      <dd className="break-words" data-testid={testId}>
        {value}
      </dd>
    </div>
  );
}
