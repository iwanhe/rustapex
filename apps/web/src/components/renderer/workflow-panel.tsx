import type { PageWorkflow } from "@/lib/types";
import { statusLabel, workflowNotice } from "@/lib/workflow-panel";

/**
 * Approval panel under a form page with an open record (E09-004): where the request stands,
 * and — when the server allows it — Submit for approval or Cancel request with a comment.
 * Works without JavaScript (a form posting a Server Action).
 */
export function WorkflowPanel({
  slug,
  path,
  recordKey,
  workflows,
  result,
  action,
}: {
  slug: string;
  path: string;
  recordKey: string;
  workflows: PageWorkflow[];
  result?: string;
  action: (formData: FormData) => Promise<void>;
}) {
  const notice = workflowNotice(result);
  return (
    <section aria-label="Approval" className="mt-6 flex flex-col gap-3" data-testid="workflow-panel">
      {notice && (
        <p
          role={notice.kind === "error" ? "alert" : "status"}
          className={`rounded-md border px-3 py-2 text-sm ${
            notice.kind === "error"
              ? "border-rose-200 bg-rose-50 text-rose-900"
              : "border-emerald-200 bg-emerald-50 text-emerald-900"
          }`}
        >
          {notice.text}
        </p>
      )}
      {workflows.map((wf) => (
        <div key={wf.id} className="rounded-lg border border-slate-200 bg-white p-4">
          <div className="flex flex-wrap items-baseline justify-between gap-2">
            <h2 className="font-medium">{wf.name}</h2>
            <p className="text-sm text-slate-600" data-testid="workflow-status">
              {statusLabel(wf)}
              {wf.submitted_by && wf.status !== null ? ` · submitted by ${wf.submitted_by}` : ""}
            </p>
          </div>
          {(wf.can_submit || wf.can_cancel) && (
            <form action={action} className="mt-3 flex flex-col gap-2">
              <input type="hidden" name="slug" value={slug} />
              <input type="hidden" name="path" value={path} />
              <input type="hidden" name="key" value={recordKey} />
              <input type="hidden" name="workflow" value={wf.id} />
              <label htmlFor={`wf-comment-${wf.id}`} className="text-sm font-medium">
                Comment <span className="font-normal text-slate-500">(optional)</span>
              </label>
              <textarea
                id={`wf-comment-${wf.id}`}
                name="comment"
                maxLength={4000}
                rows={2}
                className="rounded-md border border-slate-300 px-3 py-2 text-sm"
              />
              <div className="flex flex-wrap gap-2">
                {wf.can_submit && (
                  <button
                    type="submit"
                    name="action"
                    value="submit"
                    className="rounded-md bg-primary px-3 py-1.5 text-sm font-medium text-on-primary hover:opacity-90"
                  >
                    Submit for approval
                  </button>
                )}
                {wf.can_cancel && (
                  <button
                    type="submit"
                    name="action"
                    value="cancel"
                    className="rounded-md border border-slate-300 px-3 py-1.5 text-sm hover:bg-slate-100"
                  >
                    Cancel request
                  </button>
                )}
              </div>
            </form>
          )}
        </div>
      ))}
    </section>
  );
}
