"use client";

import { useActionState, useState } from "react";

import { requeueJobAction } from "@/app/builder/actions";
import { IDLE } from "@/lib/builder/state";

import { ActionFeedback } from "./feedback";

const primary =
  "rounded-md bg-slate-900 px-3 py-1.5 text-sm font-medium text-white hover:bg-slate-700 disabled:opacity-60";
const secondary =
  "rounded-md border border-slate-300 px-3 py-1.5 text-sm font-medium text-slate-800 hover:bg-slate-100 disabled:opacity-60";

/**
 * Queues a dead job again (E02-008, ADR-0049), in two steps so a click alone changes nothing.
 * The confirmation may give the new run another number of attempts. The server checks
 * `jobs:manage` and audits it. It stays mounted whatever the job's status, so the outcome is still
 * shown after the page refreshes with the job queued; the button shows only for a dead job.
 */
export function JobRequeue({ id, maxAttempts, dead }: { id: string; maxAttempts: number; dead: boolean }) {
  const [state, action, pending] = useActionState(requeueJobAction, IDLE);
  const [confirming, setConfirming] = useState(false);
  if (state.status === "ok") return <ActionFeedback state={state} />;
  if (!dead) return null;
  return (
    <div className="flex flex-col gap-2">
      <ActionFeedback state={state} />
      {confirming ? (
        <form action={action} aria-label="Queue the job again" className="flex flex-wrap items-end gap-2">
          <input type="hidden" name="id" value={id} />
          <label className="text-sm text-slate-700">
            Attempts
            <input
              type="number"
              name="max_attempts"
              min={1}
              max={100}
              defaultValue={maxAttempts}
              className="mt-1 block w-20 rounded-md border border-slate-300 px-2 py-1 text-sm"
            />
          </label>
          <button type="submit" className={primary} disabled={pending}>
            {pending ? "Queueing…" : "Confirm"}
          </button>
          <button type="button" className={secondary} onClick={() => setConfirming(false)} disabled={pending}>
            Cancel
          </button>
        </form>
      ) : (
        <button type="button" className={secondary} onClick={() => setConfirming(true)}>
          Queue again…
        </button>
      )}
    </div>
  );
}
