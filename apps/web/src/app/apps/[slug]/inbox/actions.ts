"use server";

import { redirect } from "next/navigation";

import { ApiError, decideTask, getSession } from "@/lib/api";
import { inboxHref, isTaskDecision } from "@/lib/inbox";

/**
 * Decides a workflow task from the inbox (E09-003). Runs on the Next.js server with the
 * session's CSRF token; the Rust server checks that the viewer is the task's assignee. The
 * result comes back as a short code in the inbox URL, never as free text.
 */
export async function decideTaskAction(formData: FormData): Promise<void> {
  const slug = String(formData.get("slug") ?? "");
  const taskId = String(formData.get("task_id") ?? "");
  const key = String(formData.get("key") ?? "");
  const decision = String(formData.get("decision") ?? "");
  const comment = String(formData.get("comment") ?? "").trim();
  if (!/^[a-z][a-z0-9-]*$/.test(slug) || !/^[0-9a-f-]{36}$/.test(taskId) || !isTaskDecision(decision)) {
    redirect(inboxHref(slug || "-", { error: "invalid" }));
  }
  if (comment.length > 4000) redirect(inboxHref(slug, { error: "comment_too_long" }));

  const session = await getSession().catch(() => null);
  if (!session) {
    redirect(`/login?${new URLSearchParams({ next: inboxHref(slug) }).toString()}`);
  }
  let done: string;
  try {
    const outcome = await decideTask(slug, session.csrf_token, taskId, decision, comment || null);
    done = outcome.instance.status === "running" ? "forwarded" : outcome.instance.status;
  } catch (error) {
    if (!(error instanceof ApiError)) console.error("task decision failed", error);
    const code =
      error instanceof ApiError
        ? error.status === 403
          ? "not_assigned"
          : error.status === 409
            ? "already_decided"
            : error.status === 404
              ? "not_found"
              : "failed"
        : "failed";
    redirect(inboxHref(slug, { error: code }));
  }
  redirect(inboxHref(slug, { done, key: key.slice(0, 200) }));
}
