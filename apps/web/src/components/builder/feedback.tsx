import type { ActionState } from "@/lib/builder/state";

/**
 * The outcome of the last Builder action: a confirmation, or the error with the server's
 * validation issues by path (E08-010). Announced to screen readers.
 */
export function ActionFeedback({ state }: { state: ActionState }) {
  if (state.status === "idle") return null;
  if (state.status === "ok") {
    return (
      <p role="status" className="rounded-md bg-emerald-50 px-3 py-2 text-sm text-emerald-900">
        {state.message}
      </p>
    );
  }
  return (
    <div role="alert" className="rounded-md border border-rose-200 bg-rose-50 px-3 py-2 text-sm text-rose-900">
      <p className="font-medium">{state.message}</p>
      {state.issues.length > 0 && <IssueList issues={state.issues} />}
      {state.requestId && (
        <p className="mt-1 text-xs text-rose-700">
          Request ID: <code>{state.requestId}</code>
        </p>
      )}
    </div>
  );
}

function IssueList({ issues }: { issues: ActionState["issues"] }) {
  return (
    <ul className="mt-2 list-disc space-y-1 pl-5" aria-label="Errors">
      {issues.map((issue, i) => (
        <li key={`${issue.path}-${i}`}>
          <code className="text-xs text-rose-700">{issue.path || "/"}</code> {issue.message}
        </li>
      ))}
    </ul>
  );
}

/** The Builder's own warnings about the draft: nothing stops a save or a publish. */
export function WarningPanel({ warnings }: { warnings: string[] }) {
  if (warnings.length === 0) return null;
  return (
    <section
      aria-labelledby="warnings-title"
      className="rounded-lg border border-amber-200 bg-amber-50 px-4 py-3 text-sm text-amber-900"
    >
      <h2 id="warnings-title" className="font-semibold">
        Warnings ({warnings.length})
      </h2>
      <ul className="mt-1 list-disc space-y-0.5 pl-5">
        {warnings.map((w) => (
          <li key={w}>{w}</li>
        ))}
      </ul>
    </section>
  );
}
