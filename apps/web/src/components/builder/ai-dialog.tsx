"use client";

import { useActionState, useEffect, useId, useRef, useState } from "react";

import { applyAiDraftAction, proposeAiDraftAction } from "@/app/builder/actions";
import type { AiStatus } from "@/lib/api";
import type { AiDraftState } from "@/lib/builder/state";

import { ActionFeedback } from "./feedback";
import { ChangeList, TextDiff } from "./version-diff";

interface Props {
  slug: string;
  /** Checksum of the version shown; the server refuses with 412 when the draft changed since. */
  base: string;
  /** What the server says about AI drafts; null when it could not be asked. */
  ai: AiStatus | null;
  canWrite: boolean;
  /** The application's datasources, for the tables whose structure AI may see. */
  datasources: string[];
  /** Limits the change to one page: the Page Designer's region generation (E08-014). */
  page?: { id: string; name: string };
}

const START: AiDraftState = { status: "idle", message: "", issues: [] };

const input =
  "block w-full rounded-md border border-slate-300 px-2 py-1 text-sm focus:border-orange-500 focus:outline-none focus:ring-1 focus:ring-orange-500";
const primary =
  "rounded-md bg-orange-600 px-3 py-1.5 text-sm font-medium text-white hover:bg-orange-700 disabled:cursor-not-allowed disabled:opacity-50";
const secondary =
  "rounded-md border border-slate-300 px-3 py-1.5 text-sm font-medium text-slate-800 hover:bg-slate-100 disabled:opacity-50";

/**
 * "Generate with AI" (E13, E08-014): describe a change, review what AI proposes as a diff
 * against the draft, then save it to the draft or discard it. Nothing is saved before the user
 * approves, and nothing is ever published. The Rust server asks the model, checks the result and
 * keeps AI away from datasources, sign-in, row policies, the REST API and plugins; with a page,
 * only that page may change.
 */
export function AiDialog({ slug, base, ai, canWrite, datasources, page }: Props) {
  const [open, setOpen] = useState(false);
  const titleId = useId();
  if (!canWrite || !ai?.allowed) return null;
  const label = page ? "Generate regions with AI" : "Generate with AI";
  return (
    <>
      <button type="button" className={secondary} onClick={() => setOpen(true)} aria-haspopup="dialog">
        {label}
      </button>
      {open && (
        <div className="fixed inset-0 z-40 flex items-start justify-center overflow-y-auto bg-slate-900/40 p-4">
          <div
            role="dialog"
            aria-modal="true"
            aria-labelledby={titleId}
            className="w-full max-w-4xl rounded-lg bg-white p-5 shadow-xl"
            onKeyDown={(e) => {
              if (e.key === "Escape") setOpen(false);
            }}
          >
            <div className="flex items-start justify-between gap-4">
              <h2 id={titleId} className="text-lg font-semibold">
                {page ? `Generate regions on ${page.name} with AI` : "Generate with AI"}
              </h2>
              <button type="button" className={secondary} onClick={() => setOpen(false)}>
                Close
              </button>
            </div>
            {ai.enabled ? (
              <AiDraftForm slug={slug} base={base} ai={ai} datasources={datasources} page={page} onClose={() => setOpen(false)} />
            ) : (
              <p className="mt-3 text-sm text-slate-600">
                AI drafts are off on this server. An administrator can turn them on with RUSTAPEX_AI_PROVIDER.
              </p>
            )}
          </div>
        </div>
      )}
    </>
  );
}

function AiDraftForm({
  slug,
  base,
  ai,
  datasources,
  page,
  onClose,
}: Omit<Props, "canWrite" | "ai"> & { ai: AiStatus; onClose: () => void }) {
  const [proposed, propose, proposing] = useActionState(proposeAiDraftAction, START);
  const [applied, apply, applying] = useActionState(applyAiDraftAction, START);
  const prompt = useRef<HTMLTextAreaElement>(null);
  useEffect(() => prompt.current?.focus(), []);
  const proposal = proposed.status === "ok" ? proposed.proposal : undefined;
  const saved = applied.status === "ok" && proposal !== undefined && applied.proposalId === proposal.id;
  const reviewing = proposal && !saved && proposal.changes.length > 0;
  const maxChars = ai.max_prompt_chars ?? 4000;

  return (
    <div className="mt-3 flex flex-col gap-4">
      <form action={propose} className="flex flex-col gap-3" aria-label="Describe the change">
        <input type="hidden" name="slug" value={slug} />
        <input type="hidden" name="base" value={base} />
        {page && <input type="hidden" name="page" value={page.id} />}
        <label className="flex flex-col gap-1 text-sm">
          <span className="font-medium">What should change?</span>
          <textarea
            ref={prompt}
            name="prompt"
            required
            rows={4}
            maxLength={maxChars}
            defaultValue={proposed.prompt ?? ""}
            placeholder={
              page
                ? "Add a chart of assets by status above the list, and a search box"
                : "Add a page that lists locations, with a link from the menu"
            }
            className={input}
          />
        </label>
        <div className="grid gap-3 sm:grid-cols-2">
          <label className="flex flex-col gap-1 text-sm">
            <span className="font-medium">Tables to use (optional)</span>
            <input name="tables" placeholder="assets, locations" className={input} />
            <span className="text-xs text-slate-500">
              AI sees their columns, types and keys, never their rows. At most {ai.max_tables ?? 20}.
            </span>
          </label>
          {datasources.length > 1 && (
            <label className="flex flex-col gap-1 text-sm">
              <span className="font-medium">Datasource of the tables</span>
              <select name="datasource" defaultValue={datasources[0]} className={input}>
                {datasources.map((d) => (
                  <option key={d} value={d}>
                    {d}
                  </option>
                ))}
              </select>
            </label>
          )}
        </div>
        <p className="text-xs text-slate-500">
          {page ? `Only page ${page.id} may change. ` : ""}Sent to {ai.model ?? "the model"} ({ai.provider ?? "AI"}): your
          description, the application&apos;s metadata and the structure of the tables named. AI cannot change datasources,
          sign-in, row policies, the REST API or plugins.
        </p>
        <div>
          <button type="submit" disabled={proposing || applying} className={primary}>
            {proposing ? "Asking AI…" : proposal ? "Ask again" : "Propose a change"}
          </button>
        </div>
      </form>

      {saved ? (
        <>
          <ActionFeedback state={applied} />
          <div>
            <button type="button" className={secondary} onClick={onClose}>
              Done
            </button>
          </div>
        </>
      ) : (
        <>
          <ActionFeedback state={proposed} />
          {applied.status === "error" && <ActionFeedback state={applied} />}
        </>
      )}

      {reviewing && (
        <section aria-label="Proposed changes" className="flex flex-col gap-3">
          <p className="text-xs text-slate-500">
            Proposed by {proposal.model} in {proposal.attempts} attempt{proposal.attempts === 1 ? "" : "s"}, and valid. It is
            not saved yet.
          </p>
          <ChangeList changes={proposal.changes} />
          <details>
            <summary className="cursor-pointer text-sm font-medium text-slate-700">Show the document changes</summary>
            <div className="mt-2">
              <TextDiff hunks={proposal.hunks} label="Document changes" from="draft" to="proposal" />
            </div>
          </details>
          <form action={apply} className="flex flex-wrap gap-2" aria-label="Approve the change">
            <input type="hidden" name="slug" value={slug} />
            <input type="hidden" name="base" value={proposal.base} />
            <input type="hidden" name="proposal_id" value={proposal.id} />
            <input type="hidden" name="document" value={JSON.stringify(proposal.document)} />
            <button type="submit" disabled={applying || proposing} className={primary}>
              {applying ? "Saving…" : "Save to draft"}
            </button>
            <button type="button" className={secondary} onClick={onClose} disabled={applying}>
              Discard
            </button>
          </form>
        </section>
      )}
    </div>
  );
}
