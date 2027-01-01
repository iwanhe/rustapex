import Link from "next/link";
import { connection } from "next/server";
import { Suspense } from "react";

import { JobRequeue } from "@/components/builder/job-requeue";
import { ErrorPanel } from "@/components/ui/error-panel";
import { getSession, listApplications, listJobs } from "@/lib/api";
import { formatTimestamp } from "@/lib/format";
import { applicationJob, JOB_STATUSES, jobFilters, jobsPageQuery, jobsQuery, runsAs, type Job, type JobFilters } from "@/lib/jobs";

import { signInAgainOn401 } from "../guard";

export const metadata = { title: "Background jobs" };

/**
 * Background jobs (E02-008, ADR-0049): the platform's and the applications' jobs, dead ones
 * first, for every platform role (`apps:read`). A dead job can be queued again by an ADMIN
 * (`jobs:manage`); the server enforces both and audits the requeue. Payloads and errors are
 * shown as text.
 */
export default function JobsPage({ searchParams }: PageProps<"/builder/jobs">) {
  return (
    <div className="flex flex-col gap-6">
      <div>
        <h1 className="text-2xl font-semibold tracking-tight">Background jobs</h1>
        <p className="mt-1 text-sm text-slate-600">
          Jobs the platform and the applications run in the background, newest first. A dead job failed every attempt
          and runs again only when someone queues it again. Times are UTC.
        </p>
      </div>
      <Suspense fallback={<p className="text-sm text-slate-500">Loading the jobs…</p>}>
        <JobList searchParams={searchParams} />
      </Suspense>
    </div>
  );
}

async function JobList({ searchParams }: { searchParams: Promise<Record<string, string | string[] | undefined>> }) {
  await connection();
  const filters = jobFilters(await searchParams);
  const here = `/builder/jobs?${jobsPageQuery(filters)}`;
  let jobs: Job[];
  try {
    jobs = await listJobs(jobsQuery(filters));
  } catch (error) {
    signInAgainOn401(error, here);
    return <ErrorPanel error={error} />;
  }
  const [apps, session] = await Promise.all([
    listApplications().catch(() => []),
    getSession().catch(() => null),
  ]);
  const slugs = new Map(apps.map((a) => [a.id, a.slug]));
  const canManage = session?.platform_roles.includes("ADMIN") ?? false;
  return (
    <>
      <FilterForm filters={filters} slugs={apps.map((a) => a.slug)} />
      <p className="text-sm text-slate-600" data-testid="jobs-count">
        {jobs.length === 0 ? "No jobs match." : `${jobs.length} job${jobs.length === 1 ? "" : "s"}`}
      </p>
      {jobs.length > 0 && (
        <div className="overflow-x-auto rounded-lg border border-slate-200 bg-white shadow-sm">
          <table className="min-w-full divide-y divide-slate-200 text-sm" data-testid="jobs-table">
            <thead className="bg-slate-50 text-left text-slate-600">
              <tr>
                <th scope="col" className="px-4 py-3 font-medium">Created</th>
                <th scope="col" className="px-4 py-3 font-medium">Job</th>
                <th scope="col" className="px-4 py-3 font-medium">Application</th>
                <th scope="col" className="px-4 py-3 font-medium">Status</th>
                <th scope="col" className="px-4 py-3 font-medium">Attempts</th>
                <th scope="col" className="px-4 py-3 font-medium">Last error</th>
                <th scope="col" className="px-4 py-3">
                  <span className="sr-only">Actions</span>
                </th>
              </tr>
            </thead>
            <tbody className="divide-y divide-slate-100 align-top">
              {jobs.map((job) => (
                <tr key={job.id} data-testid="job-row">
                  <td className="whitespace-nowrap px-4 py-2 text-slate-600">{formatTimestamp(job.created_at)}</td>
                  <td className="px-4 py-2">
                    <Link href={`/builder/jobs/${job.id}`} className="font-mono text-xs hover:underline">
                      {job.kind}
                    </Link>
                    {applicationJob(job) && (
                      <span className="block text-xs text-slate-500">
                        {applicationJob(job)} · runs as {runsAs(job)}
                      </span>
                    )}
                  </td>
                  <td className="px-4 py-2 font-mono text-xs">
                    {job.application_id ? (slugs.get(job.application_id) ?? job.application_id) : "—"}
                  </td>
                  <td className="px-4 py-2" data-testid="job-status">
                    {job.status}
                  </td>
                  <td className="px-4 py-2">
                    {job.attempts} / {job.max_attempts}
                  </td>
                  <td className="max-w-sm break-words px-4 py-2 text-xs text-slate-700">{job.last_error ?? "—"}</td>
                  <td className="px-4 py-2">
                    {canManage && <JobRequeue id={job.id} maxAttempts={job.max_attempts} dead={job.status === "dead"} />}
                  </td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      )}
    </>
  );
}

const input = "mt-1 w-full rounded-md border border-slate-300 px-2 py-1.5 text-sm";

function FilterForm({ filters, slugs }: { filters: JobFilters; slugs: string[] }) {
  return (
    <form
      method="get"
      action="/builder/jobs"
      aria-label="Filter the jobs"
      className="grid grid-cols-2 gap-3 rounded-lg border border-slate-200 bg-white p-4 shadow-sm md:grid-cols-4"
    >
      <label className="text-sm text-slate-700">
        Status
        <select name="status" defaultValue={filters.status ?? "all"} className={input}>
          {JOB_STATUSES.map((s) => (
            <option key={s} value={s}>
              {s}
            </option>
          ))}
          <option value="all">all</option>
        </select>
      </label>
      <label className="text-sm text-slate-700">
        Application
        <select name="application" defaultValue={filters.application ?? ""} className={input}>
          <option value="">All</option>
          {slugs.map((s) => (
            <option key={s} value={s}>
              {s}
            </option>
          ))}
        </select>
      </label>
      <label className="text-sm text-slate-700">
        Kind
        <input name="kind" defaultValue={filters.kind ?? ""} placeholder="e.g. app.job" className={input} />
      </label>
      <div className="flex items-end gap-2">
        <button
          type="submit"
          className="rounded-md bg-slate-900 px-3 py-1.5 text-sm font-medium text-white hover:bg-slate-700"
        >
          Apply
        </button>
        <Link href="/builder/jobs" className="px-1 py-1.5 text-sm text-slate-600 hover:underline">
          Clear
        </Link>
      </div>
    </form>
  );
}
