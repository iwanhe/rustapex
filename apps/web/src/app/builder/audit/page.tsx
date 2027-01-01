import Link from "next/link";
import { connection } from "next/server";
import { Suspense } from "react";

import { ErrorPanel } from "@/components/ui/error-panel";
import { listApplications, listAudit } from "@/lib/api";
import {
  auditCursor,
  auditData,
  auditFilters,
  auditObject,
  auditQuery,
  type AuditEntry,
  type AuditFilters,
} from "@/lib/audit";
import { formatTimestamp } from "@/lib/format";

import { signInAgainOn401 } from "../guard";

export const metadata = { title: "Audit trail" };

/** Actions the platform records, offered as suggestions in the action filter. */
const KNOWN_ACTIONS = [
  "login",
  "login_failed",
  "logout",
  "access_denied",
  "session_revoked",
  "user_create",
  "user_disable",
  "user_enable",
  "user_password_reset",
  "platform_role_grant",
  "platform_role_revoke",
  "api_token_create",
  "api_token_revoke",
  "role_assign",
  "role_unassign",
  "user_attribute_set",
  "create",
  "update",
  "delete",
  "publish",
  "rollback",
  "archive",
  "commit_failed",
  "conflict",
  "workflow_submit",
  "workflow_approve",
  "workflow_reject",
  "workflow_return",
  "workflow_cancel",
  "workflow_escalate",
  "workflow_delegate",
  "workflow_delegation_revoke",
  "webhook_created",
  "webhook_updated",
  "webhook_deleted",
  "webhook_secret_rotated",
  "job_dead",
  "job_enqueued",
  "job_requeued",
  "audit_exported",
];

/**
 * The audit trail (E07-013), newest first, for users with `audit:read` (ADMIN, AUDITOR).
 * Filters travel in the URL; the server enforces the permission. Data is shown as text.
 */
export default function AuditPage({ searchParams }: PageProps<"/builder/audit">) {
  return (
    <div className="flex flex-col gap-6">
      <div>
        <h1 className="text-2xl font-semibold tracking-tight">Audit trail</h1>
        <p className="mt-1 text-sm text-slate-600">
          Sign-ins, access denials, metadata changes, data changes, workflow decisions and administration, newest
          first. Times are UTC.
        </p>
      </div>
      <Suspense fallback={<p className="text-sm text-slate-500">Loading the audit trail…</p>}>
        <Trail searchParams={searchParams} />
      </Suspense>
    </div>
  );
}

async function Trail({ searchParams }: { searchParams: Promise<Record<string, string | string[] | undefined>> }) {
  await connection();
  const params = await searchParams;
  const filters = auditFilters(params);
  const before = auditCursor(params);
  const here = `/builder/audit${auditQuery(filters, before) ? `?${auditQuery(filters, before)}` : ""}`;

  let page;
  try {
    page = await listAudit(auditQuery(filters, before));
  } catch (error) {
    signInAgainOn401(error, here);
    return <ErrorPanel error={error} />;
  }
  const slugs = await listApplications()
    .then((apps) => apps.map((a) => a.slug))
    .catch(() => [] as string[]);
  const query = auditQuery(filters);

  return (
    <>
      <FilterForm filters={filters} slugs={slugs} />
      <div className="flex flex-wrap items-center justify-between gap-3 text-sm">
        <span className="text-slate-600" data-testid="audit-count">
          {page.entries.length === 0
            ? "No entries match."
            : `${page.entries.length} entr${page.entries.length === 1 ? "y" : "ies"}${before ? " (older page)" : ""}`}
        </span>
        <a
          href={`/builder/audit/export${query ? `?${query}` : ""}`}
          className="rounded-md border border-slate-300 bg-white px-3 py-1.5 font-medium hover:bg-slate-50"
          data-testid="audit-export"
          download
        >
          Export CSV
        </a>
      </div>
      {page.entries.length > 0 && <AuditTable entries={page.entries} />}
      <nav aria-label="Pages" className="flex gap-4 text-sm">
        {before && (
          <Link href={`/builder/audit${query ? `?${query}` : ""}`} className="hover:underline">
            ← Newest
          </Link>
        )}
        {page.next_before && (
          <Link href={`/builder/audit?${auditQuery(filters, page.next_before)}`} className="hover:underline">
            Older entries →
          </Link>
        )}
      </nav>
    </>
  );
}

const input = "mt-1 w-full rounded-md border border-slate-300 px-2 py-1.5 text-sm";

function FilterForm({ filters, slugs }: { filters: AuditFilters; slugs: string[] }) {
  return (
    <form
      method="get"
      action="/builder/audit"
      aria-label="Filter the audit trail"
      className="grid grid-cols-2 gap-3 rounded-lg border border-slate-200 bg-white p-4 shadow-sm md:grid-cols-7"
    >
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
        User
        <input name="actor" defaultValue={filters.actor ?? ""} placeholder="username" className={input} />
      </label>
      <label className="text-sm text-slate-700">
        Action
        <input
          name="action"
          list="audit-actions"
          defaultValue={filters.action ?? ""}
          placeholder="e.g. login_failed"
          className={input}
        />
        <datalist id="audit-actions">
          {KNOWN_ACTIONS.map((a) => (
            <option key={a} value={a} />
          ))}
        </datalist>
      </label>
      <label className="text-sm text-slate-700">
        Object type
        <input name="object_type" defaultValue={filters.object_type ?? ""} placeholder="e.g. security" className={input} />
      </label>
      <label className="text-sm text-slate-700">
        From
        <input type="date" name="from" defaultValue={filters.from ?? ""} className={input} />
      </label>
      <label className="text-sm text-slate-700">
        To
        <input type="date" name="to" defaultValue={filters.to ?? ""} className={input} />
      </label>
      <div className="flex items-end gap-2">
        <button
          type="submit"
          className="rounded-md bg-slate-900 px-3 py-1.5 text-sm font-medium text-white hover:bg-slate-700"
        >
          Apply
        </button>
        <Link href="/builder/audit" className="px-1 py-1.5 text-sm text-slate-600 hover:underline">
          Clear
        </Link>
      </div>
    </form>
  );
}

function AuditTable({ entries }: { entries: AuditEntry[] }) {
  return (
    <div className="overflow-x-auto rounded-lg border border-slate-200 bg-white shadow-sm">
      <table className="min-w-full divide-y divide-slate-200 text-sm" data-testid="audit-table">
        <thead className="bg-slate-50 text-left text-slate-600">
          <tr>
            <th scope="col" className="px-4 py-3 font-medium">Time</th>
            <th scope="col" className="px-4 py-3 font-medium">Application</th>
            <th scope="col" className="px-4 py-3 font-medium">User</th>
            <th scope="col" className="px-4 py-3 font-medium">Action</th>
            <th scope="col" className="px-4 py-3 font-medium">Object</th>
            <th scope="col" className="px-4 py-3 font-medium">IP address</th>
            <th scope="col" className="px-4 py-3 font-medium">Details</th>
          </tr>
        </thead>
        <tbody className="divide-y divide-slate-100 align-top">
          {entries.map((e) => (
            <tr key={e.id} data-testid="audit-row">
              <td className="whitespace-nowrap px-4 py-2 text-slate-600">{formatTimestamp(e.created_at)}</td>
              <td className="px-4 py-2 font-mono text-xs">{e.application ?? "—"}</td>
              <td className="px-4 py-2">{e.actor}</td>
              <td className="px-4 py-2 font-mono text-xs" data-testid="audit-action">
                {e.action}
              </td>
              <td className="max-w-xs break-all px-4 py-2 font-mono text-xs">{auditObject(e)}</td>
              <td className="px-4 py-2 font-mono text-xs">{e.ip_address ?? "—"}</td>
              <td className="px-4 py-2">
                <Details entry={e} />
              </td>
            </tr>
          ))}
        </tbody>
      </table>
    </div>
  );
}

function Details({ entry }: { entry: AuditEntry }) {
  const before = auditData(entry.old_data);
  const after = auditData(entry.new_data);
  return (
    <details>
      <summary className="cursor-pointer text-slate-600 hover:text-slate-900">Show</summary>
      <dl className="mt-2 grid gap-1 text-xs text-slate-700">
        <div>
          <dt className="inline font-medium">Entry: </dt>
          <dd className="inline font-mono">{entry.id}</dd>
        </div>
        {entry.correlation_id && (
          <div>
            <dt className="inline font-medium">Request ID: </dt>
            <dd className="inline font-mono">{entry.correlation_id}</dd>
          </div>
        )}
        {entry.actor_id && (
          <div>
            <dt className="inline font-medium">User ID: </dt>
            <dd className="inline font-mono">{entry.actor_id}</dd>
          </div>
        )}
        {before && (
          <div>
            <dt className="font-medium">Before</dt>
            <dd>
              <pre className="mt-1 max-h-64 max-w-md overflow-auto rounded bg-slate-50 p-2">{before}</pre>
            </dd>
          </div>
        )}
        {after && (
          <div>
            <dt className="font-medium">After</dt>
            <dd>
              <pre className="mt-1 max-h-64 max-w-md overflow-auto rounded bg-slate-50 p-2">{after}</pre>
            </dd>
          </div>
        )}
      </dl>
    </details>
  );
}
