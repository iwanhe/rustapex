"use client";

import { useActionState, useState } from "react";

import { publishAction, rollbackAction } from "@/app/builder/actions";
import { StatusBadge } from "@/components/ui/status-badge";
import { IDLE } from "@/lib/builder/state";
import { formatTimestamp } from "@/lib/format";
import type { VersionInfo } from "@/lib/types";

import { ActionFeedback } from "./feedback";
import { CompareForm, defaultPair } from "./version-diff";

const primary =
  "rounded-md bg-slate-900 px-4 py-2 text-sm font-medium text-white hover:bg-slate-700 disabled:opacity-60";
const secondary =
  "rounded-md border border-slate-300 px-4 py-2 text-sm font-medium text-slate-800 hover:bg-slate-100 disabled:opacity-60";

/**
 * Publish control (E08-010): two steps, so a click alone never changes the live application.
 * The confirmation sends the checksum of the draft the user reviewed; when the draft changed
 * in between, the server refuses it (412) and nothing goes live.
 */
export function PublishControl({ slug, draft, live }: { slug: string; draft: VersionInfo; live: VersionInfo | null }) {
  const [state, action, pending] = useActionState(publishAction, IDLE);
  const [confirming, setConfirming] = useState(false);
  const showConfirm = confirming && state.status !== "ok";
  return (
    <section
      aria-labelledby="publish-title"
      className="flex flex-col gap-3 rounded-lg border border-orange-200 bg-orange-50 px-4 py-3"
    >
      <div className="flex flex-wrap items-center justify-between gap-3">
        <div>
          <h2 id="publish-title" className="text-sm font-semibold">
            Draft r{draft.revision} is not live yet
          </h2>
          <p className="text-sm text-slate-700">
            {live ? `Users see r${live.revision} (v${live.version}) until you publish.` : "Nobody can run the application until you publish it."}
          </p>
        </div>
        {!showConfirm && (
          <button type="button" className={primary} onClick={() => setConfirming(true)}>
            Publish…
          </button>
        )}
      </div>
      {showConfirm && (
        <form action={action} className="flex flex-wrap items-center gap-3" aria-label="Confirm publish">
          <input type="hidden" name="slug" value={slug} />
          <input type="hidden" name="checksum" value={draft.checksum} />
          <p className="text-sm text-slate-800">
            Publish draft r{draft.revision} (v{draft.version}) and make it live for every user?
          </p>
          <button type="submit" disabled={pending} className={primary}>
            {pending ? "Publishing…" : `Publish r${draft.revision}`}
          </button>
          <button type="button" disabled={pending} className={secondary} onClick={() => setConfirming(false)}>
            Cancel
          </button>
        </form>
      )}
      <ActionFeedback state={state} />
    </section>
  );
}

/**
 * Version history (E08-010) with a rollback for each superseded revision. A rollback makes
 * that revision live again; the draft, if any, stays as it is.
 */
export function VersionHistory({ slug, versions, canWrite }: { slug: string; versions: VersionInfo[]; canWrite: boolean }) {
  const [state, action, pending] = useActionState(rollbackAction, IDLE);
  const [confirming, setConfirming] = useState<number | null>(null);
  const pair = defaultPair(versions);
  return (
    <section aria-labelledby="versions-title" className="flex flex-col gap-3">
      <ActionFeedback state={state} />
      {pair && <CompareForm slug={slug} versions={versions} from={pair.from} to={pair.to} />}
      <div className="overflow-x-auto rounded-lg border border-slate-200 bg-white shadow-sm">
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
              <th scope="col" className="px-4 py-2"><span className="sr-only">Actions</span></th>
            </tr>
          </thead>
          <tbody className="divide-y divide-slate-100">
            {versions.map((v) => (
              <tr key={v.revision}>
                <td className="px-4 py-2 font-medium">r{v.revision}</td>
                <td className="px-4 py-2">{v.version}</td>
                <td className="px-4 py-2">
                  <StatusBadge status={v.status} />
                </td>
                <td className="px-4 py-2 font-mono text-xs text-slate-500" title={v.checksum}>
                  {v.checksum.slice(0, 12)}
                </td>
                <td className="px-4 py-2 text-slate-600">{formatTimestamp(v.updated_at)}</td>
                <td className="px-4 py-2 text-slate-600">{formatTimestamp(v.published_at)}</td>
                <td className="px-4 py-2 text-right">
                  {canWrite && v.status === "superseded" && confirming !== v.revision && (
                    <button
                      type="button"
                      className="text-sm font-medium text-orange-700 hover:underline"
                      onClick={() => setConfirming(v.revision)}
                      aria-label={`Roll back to r${v.revision}`}
                    >
                      Roll back…
                    </button>
                  )}
                  {canWrite && v.status === "superseded" && confirming === v.revision && (
                    <form action={action} className="flex items-center justify-end gap-2" aria-label={`Confirm rollback to r${v.revision}`}>
                      <input type="hidden" name="slug" value={slug} />
                      <input type="hidden" name="revision" value={v.revision} />
                      <span className="text-xs text-slate-700">Make r{v.revision} live again?</span>
                      <button
                        type="submit"
                        disabled={pending}
                        className="rounded-md bg-slate-900 px-2 py-1 text-xs font-medium text-white hover:bg-slate-700 disabled:opacity-60"
                      >
                        Roll back to r{v.revision}
                      </button>
                      <button
                        type="button"
                        disabled={pending}
                        className="rounded-md border border-slate-300 px-2 py-1 text-xs font-medium hover:bg-slate-100"
                        onClick={() => setConfirming(null)}
                      >
                        Cancel
                      </button>
                    </form>
                  )}
                </td>
              </tr>
            ))}
          </tbody>
        </table>
      </div>
    </section>
  );
}
