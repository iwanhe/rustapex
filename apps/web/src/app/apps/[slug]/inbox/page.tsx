import { headers } from "next/headers";
import { notFound, redirect } from "next/navigation";
import { connection } from "next/server";
import { Suspense } from "react";

import { RuntimeChrome } from "@/components/renderer/runtime-chrome";
import { ErrorPanel } from "@/components/ui/error-panel";
import { ApiError, getAppShell, getDelegations, getInbox, getSession } from "@/lib/api";
import { addDays, delegationNotice, todayIn } from "@/lib/delegation";
import { inboxHref, inboxNotice, recordFields } from "@/lib/inbox";
import type { Delegation, InboxTask } from "@/lib/types";

import { createDelegationAction, decideTaskAction, revokeDelegationAction } from "./actions";

/**
 * Workflow inbox (E09-003): the open approval tasks of the signed-in user in this
 * application, with approve, reject and return. The Rust server lists only tasks assigned to
 * the viewer (by role or by name) and refuses decisions on anyone else's.
 */
export default function InboxPage({ params, searchParams }: PageProps<"/apps/[slug]/inbox">) {
  return (
    <Suspense fallback={<p className="p-8 text-sm text-slate-500">Loading inbox…</p>}>
      <Inbox params={params} searchParams={searchParams} />
    </Suspense>
  );
}

const first = (v: string | string[] | undefined) => (Array.isArray(v) ? v[0] : v);

async function Inbox({
  params,
  searchParams,
}: {
  params: Promise<{ slug: string }>;
  searchParams: Promise<Record<string, string | string[] | undefined>>;
}) {
  await connection();
  const { slug } = await params;
  const search = await searchParams;
  let shell, tasks, session, delegations;
  try {
    [shell, tasks, session, delegations] = await Promise.all([
      getAppShell(slug),
      getInbox(slug),
      getSession(),
      getDelegations(slug),
    ]);
  } catch (error) {
    if (error instanceof ApiError && error.status === 404) notFound();
    if (error instanceof ApiError && error.code === "authentication_required") {
      redirect(`/login?${new URLSearchParams({ next: inboxHref(slug) }).toString()}`);
    }
    if (!(error instanceof ApiError)) console.error("inbox failed", error);
    return (
      <div className="p-8">
        <ErrorPanel error={error} requestId={(await headers()).get("x-request-id")} />
      </div>
    );
  }
  const app = shell.application;
  const notice =
    inboxNotice(first(search.done), first(search.error), first(search.key)) ?? delegationNotice(first(search.delegation));
  const locale = app.settings?.locale ?? undefined;
  const timeZone = app.settings?.timezone ?? undefined;
  const when = (iso: string) => {
    try {
      return new Intl.DateTimeFormat(locale, { dateStyle: "medium", timeStyle: "short", timeZone }).format(
        new Date(iso),
      );
    } catch {
      return iso;
    }
  };

  return (
    <RuntimeChrome app={app} revision={shell.revision} session={session} inboxActive>
      <div className="mx-auto flex max-w-4xl flex-col gap-4">
        <div>
          <h1 className="text-xl font-semibold">Inbox</h1>
          <p className="text-sm text-slate-500">
            {tasks.length === 0
              ? "Nothing is waiting for your approval."
              : `${tasks.length} ${tasks.length === 1 ? "task is" : "tasks are"} waiting for your decision.`}
          </p>
        </div>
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
        {tasks.map((task) => (
          <TaskCard key={task.task_id} slug={app.slug} task={task} when={when} />
        ))}
        <Delegations slug={app.slug} delegations={delegations} when={when} today={todayIn(timeZone)} />
      </div>
    </RuntimeChrome>
  );
}

function TaskCard({ slug, task, when }: { slug: string; task: InboxTask; when: (iso: string) => string }) {
  const commentId = `comment-${task.task_id}`;
  return (
    <article
      className="rounded-lg border border-slate-200 bg-white p-4"
      data-testid="inbox-task"
      aria-labelledby={`task-${task.task_id}`}
    >
      <header className="flex flex-wrap items-baseline justify-between gap-2">
        <h2 id={`task-${task.task_id}`} className="font-medium">
          {task.workflow_name} · {task.step_name}
        </h2>
        <p className="text-xs text-slate-500">
          Request {task.key} · submitted by {task.submitted_by} · {when(task.submitted_at)}
        </p>
      </header>
      {(task.on_behalf_of || task.due_at || task.escalated) && (
        <p className="mt-2 flex flex-wrap items-center gap-2 text-xs" data-testid="task-badges">
          {task.on_behalf_of && (
            <span className="rounded-full bg-indigo-50 px-2 py-0.5 text-indigo-800">On behalf of {task.on_behalf_of}</span>
          )}
          {task.overdue ? (
            <span className="rounded-full bg-rose-50 px-2 py-0.5 font-medium text-rose-800">
              Overdue{task.due_at ? ` since ${when(task.due_at)}` : ""}
            </span>
          ) : (
            task.due_at && <span className="rounded-full bg-slate-100 px-2 py-0.5 text-slate-700">Due {when(task.due_at)}</span>
          )}
          {task.escalated && <span className="rounded-full bg-amber-50 px-2 py-0.5 text-amber-800">Escalated</span>}
        </p>
      )}
      <dl className="mt-3 grid grid-cols-1 gap-x-6 gap-y-1 text-sm sm:grid-cols-2">
        {recordFields(task.record).map(([name, value]) => (
          <div key={name} className="flex gap-2">
            <dt className="w-36 shrink-0 capitalize text-slate-500">{name}</dt>
            <dd className="break-words">{value}</dd>
          </div>
        ))}
      </dl>
      <form action={decideTaskAction} className="mt-4 flex flex-col gap-2">
        <input type="hidden" name="slug" value={slug} />
        <input type="hidden" name="task_id" value={task.task_id} />
        <input type="hidden" name="key" value={task.key} />
        <label htmlFor={commentId} className="text-sm font-medium">
          Comment <span className="font-normal text-slate-500">(optional)</span>
        </label>
        <textarea
          id={commentId}
          name="comment"
          maxLength={4000}
          rows={2}
          className="rounded-md border border-slate-300 px-3 py-2 text-sm"
        />
        <div className="flex flex-wrap gap-2">
          <button
            type="submit"
            name="decision"
            value="approve"
            className="rounded-md bg-emerald-700 px-3 py-1.5 text-sm font-medium text-white hover:bg-emerald-800"
          >
            Approve
          </button>
          <button
            type="submit"
            name="decision"
            value="reject"
            className="rounded-md bg-danger px-3 py-1.5 text-sm font-medium text-on-primary hover:opacity-90"
          >
            Reject
          </button>
          <button
            type="submit"
            name="decision"
            value="return"
            className="rounded-md border border-slate-300 px-3 py-1.5 text-sm hover:bg-slate-100"
          >
            Return to requester
          </button>
        </div>
      </form>
    </article>
  );
}

/**
 * Delegation (E09-009): the viewer hands their tasks to another user for whole days, and sees
 * what they gave and received. The Rust server checks the delegate, the dates and overlaps.
 */
function Delegations({
  slug,
  delegations,
  when,
  today,
}: {
  slug: string;
  delegations: Delegation[];
  when: (iso: string) => string;
  today: string;
}) {
  return (
    <section aria-labelledby="delegation-title" className="mt-4 rounded-lg border border-slate-200 bg-white p-4">
      <h2 id="delegation-title" className="font-medium">
        Delegation
      </h2>
      <p className="mt-1 text-sm text-slate-500">
        While you are away, someone else can decide your tasks. They act on your behalf; the history shows both names.
      </p>
      {delegations.length > 0 && (
        <ul className="mt-3 flex flex-col gap-2" data-testid="delegations">
          {delegations.map((d) => (
            <li key={d.id} className="flex flex-wrap items-center justify-between gap-2 text-sm" data-testid="delegation">
              <span>
                {d.direction === "given" ? `To ${d.delegate}` : `From ${d.delegator}`}
                {` · ${when(d.starts_at)} – ${when(d.ends_at)}`}
                {d.active ? " · active" : " · scheduled"}
                {d.comment ? ` · ${d.comment}` : ""}
              </span>
              {d.direction === "given" && (
                <form action={revokeDelegationAction}>
                  <input type="hidden" name="slug" value={slug} />
                  <input type="hidden" name="delegation_id" value={d.id} />
                  <button type="submit" className="rounded-md border border-slate-300 px-2 py-1 text-xs hover:bg-slate-100">
                    {`Revoke delegation to ${d.delegate}`}
                  </button>
                </form>
              )}
            </li>
          ))}
        </ul>
      )}
      <form action={createDelegationAction} aria-label="New delegation" className="mt-4 grid gap-3 sm:grid-cols-2">
        <input type="hidden" name="slug" value={slug} />
        <label className="flex flex-col gap-1 text-sm">
          <span className="font-medium">Delegate to (user name)</span>
          <input name="delegate" required maxLength={200} autoComplete="off" className="rounded-md border border-slate-300 px-3 py-1.5" />
        </label>
        <label className="flex flex-col gap-1 text-sm">
          <span className="font-medium">
            Reason <span className="font-normal text-slate-500">(optional)</span>
          </span>
          <input name="comment" maxLength={4000} className="rounded-md border border-slate-300 px-3 py-1.5" />
        </label>
        <label className="flex flex-col gap-1 text-sm">
          <span className="font-medium">From</span>
          <input type="date" name="from" required defaultValue={today} className="rounded-md border border-slate-300 px-3 py-1.5" />
        </label>
        <label className="flex flex-col gap-1 text-sm">
          <span className="font-medium">Until (inclusive)</span>
          <input
            type="date"
            name="until"
            required
            defaultValue={addDays(today, 6)}
            className="rounded-md border border-slate-300 px-3 py-1.5"
          />
        </label>
        <div className="sm:col-span-2">
          <button type="submit" className="rounded-md bg-primary px-3 py-1.5 text-sm font-medium text-on-primary hover:opacity-90">
            Delegate my tasks
          </button>
        </div>
      </form>
    </section>
  );
}
