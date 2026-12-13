import { headers } from "next/headers";
import { notFound, redirect } from "next/navigation";
import { connection } from "next/server";
import { Suspense } from "react";

import { RuntimeChrome } from "@/components/renderer/runtime-chrome";
import { ErrorPanel } from "@/components/ui/error-panel";
import { ApiError, getAppShell, getInbox, getSession } from "@/lib/api";
import { inboxHref, inboxNotice, recordFields } from "@/lib/inbox";
import type { InboxTask } from "@/lib/types";

import { decideTaskAction } from "./actions";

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
  let shell, tasks, session;
  try {
    [shell, tasks, session] = await Promise.all([getAppShell(slug), getInbox(slug), getSession()]);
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
  const notice = inboxNotice(first(search.done), first(search.error), first(search.key));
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
            className="rounded-md bg-rose-700 px-3 py-1.5 text-sm font-medium text-white hover:bg-rose-800"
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
