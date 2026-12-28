import type { Region } from "@/lib/metadata.generated";
import type { HistoryView } from "@/lib/workflow-history";

/**
 * The approval trail of the record the page opened (E09-007): who did what, when, with which
 * comment, oldest first. The page loads it (`ctx.histories`); the designer and the preview
 * have none and show what the region is for. Every value is text: nothing from the trail or
 * the metadata is rendered as markup.
 */
export function WorkflowHistoryRegion({ region, view }: { region: Region; view: HistoryView | undefined }) {
  const titleId = `${region.id}-title`;
  let body;
  if (!view) {
    body = <p className="text-sm text-slate-500">The approval history of the open record appears here.</p>;
  } else if (view.error !== undefined) {
    body = (
      <p role="alert" className="text-sm text-rose-700">
        {view.error}
      </p>
    );
  } else if (!view.key) {
    body = <p className="text-sm text-slate-500">Save the record to start its approval history.</p>;
  } else if (!view.lines || view.lines.length === 0) {
    body = <p className="text-sm text-slate-500">Not submitted for approval yet.</p>;
  } else {
    const showRounds = (view.rounds ?? 0) > 1;
    body = (
      <ol className="flex flex-col gap-3" data-testid="workflow-history">
        {view.lines.map((line, index) => (
          <li
            key={`${line.at}-${index}`}
            data-testid="history-entry"
            className="border-l-2 border-slate-200 pl-3 text-sm"
          >
            <p>
              <strong className="font-medium text-slate-900">{line.label}</strong>
              {" by "}
              <span data-testid="history-actor">{line.actor}</span>
              {line.onBehalfOf && ` on behalf of ${line.onBehalfOf}`}
              {" · "}
              <time dateTime={line.at} className="text-slate-500">
                {line.when}
              </time>
              {showRounds && <span className="ml-2 text-xs text-slate-500">{`Round ${line.round}`}</span>}
            </p>
            {line.steps && <p className="text-xs text-slate-500">{line.steps}</p>}
            {line.comment && (
              <p className="mt-1 whitespace-pre-line text-slate-700" data-testid="history-comment">
                {line.comment}
              </p>
            )}
          </li>
        ))}
      </ol>
    );
  }
  return (
    <section
      aria-labelledby={titleId}
      data-region-id={region.id}
      data-region-type="workflow_history"
      className="rounded-lg border border-slate-200 bg-white p-5 shadow-sm"
    >
      <h2 id={titleId} className="mb-3 text-base font-semibold text-slate-900">
        {region.title ?? view?.workflowName ?? "Approval history"}
      </h2>
      {body}
    </section>
  );
}
