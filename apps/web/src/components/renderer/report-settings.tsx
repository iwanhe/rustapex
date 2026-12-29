"use client";

import { useRouter } from "next/navigation";
import { useState, useTransition } from "react";

import type { ReportSettings } from "@/lib/report-view";
import type { ReportSettingsOutcome } from "@/lib/types";

/** Server actions that keep a signed-in user's settings of interactive reports (E06-013). */
export interface ReportSettingsActions {
  save(slug: string, regionId: string, settings: ReportSettings): Promise<ReportSettingsOutcome>;
  reset(slug: string, regionId: string): Promise<ReportSettingsOutcome>;
}

/**
 * *Save report* keeps the report's current search, sort, filters and columns as the user's
 * own view; *Reset* deletes it and shows the report's defaults. The server checks both.
 */
export function ReportSettingsControls({
  slug,
  regionId,
  name,
  settings,
  resetTo,
  actions,
}: {
  slug: string;
  regionId: string;
  name: string;
  /** The report's current state, as it would be saved. */
  settings: ReportSettings;
  /** Where Reset goes: the page without the report's own parameters. */
  resetTo: string;
  actions: ReportSettingsActions;
}) {
  const router = useRouter();
  const [pending, startTransition] = useTransition();
  const [message, setMessage] = useState<{ ok: boolean; text: string } | null>(null);

  const save = () =>
    startTransition(async () => {
      const outcome = await actions.save(slug, regionId, settings);
      setMessage(
        outcome.ok
          ? { ok: true, text: "Saved. The report opens this way for you." }
          : { ok: false, text: outcome.message },
      );
    });
  const reset = () =>
    startTransition(async () => {
      const outcome = await actions.reset(slug, regionId);
      if (!outcome.ok) {
        setMessage({ ok: false, text: outcome.message });
        return;
      }
      setMessage({ ok: true, text: "Reset to the report's defaults." });
      router.push(resetTo);
      router.refresh();
    });

  return (
    <div role="group" aria-label={`${name} settings`} className="flex flex-wrap items-center gap-2">
      <button
        type="button"
        onClick={save}
        disabled={pending}
        className="rounded-md border border-slate-300 bg-white px-3 py-1.5 text-sm hover:bg-slate-50 disabled:opacity-50"
      >
        Save report
      </button>
      <button
        type="button"
        onClick={reset}
        disabled={pending}
        className="rounded-md border border-slate-300 bg-white px-3 py-1.5 text-sm hover:bg-slate-50 disabled:opacity-50"
      >
        Reset
      </button>
      <p role="status" className={message?.ok === false ? "text-sm text-rose-700" : "text-sm text-slate-600"}>
        {message?.text ?? ""}
      </p>
    </div>
  );
}
