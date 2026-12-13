"use server";

import { redirect } from "next/navigation";

import { ApiError, createDelegation, decideTask, getAppShell, getSession, revokeDelegation } from "@/lib/api";
import { delegateName, delegationWindow } from "@/lib/delegation";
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

const SLUG = /^[a-z][a-z0-9-]*$/;

/** The signed-in session, or a redirect to sign-in that returns to the inbox. */
async function sessionOrSignIn(slug: string) {
  const session = await getSession().catch(() => null);
  if (!session) redirect(`/login?${new URLSearchParams({ next: inboxHref(slug) }).toString()}`);
  return session;
}

/**
 * Delegates the viewer's tasks of the application to another user for whole days in the
 * application's time zone (E09-009). The Rust server checks the delegate, the window and
 * overlaps; the result comes back as a short code, never as free text.
 */
export async function createDelegationAction(formData: FormData): Promise<void> {
  const slug = String(formData.get("slug") ?? "");
  if (!SLUG.test(slug)) redirect(inboxHref("-", { delegation: "failed" }));
  const delegate = delegateName(String(formData.get("delegate") ?? ""));
  const comment = String(formData.get("comment") ?? "").trim();
  if (!delegate || comment.length > 4000) redirect(inboxHref(slug, { delegation: "delegation_refused" }));
  const session = await sessionOrSignIn(slug);
  let code = "delegated";
  try {
    const shell = await getAppShell(slug);
    const window = delegationWindow(
      String(formData.get("from") ?? ""),
      String(formData.get("until") ?? ""),
      shell.application.settings?.timezone ?? undefined,
    );
    if (!window) {
      code = "delegation_dates";
    } else {
      await createDelegation(slug, session.csrf_token, { delegate, ...window, comment: comment || null });
    }
  } catch (error) {
    if (!(error instanceof ApiError)) console.error("delegation failed", error);
    code =
      error instanceof ApiError
        ? error.status === 409
          ? "delegation_overlap"
          : error.status === 400 || error.status === 422
            ? "delegation_refused"
            : "failed"
        : "failed";
  }
  redirect(inboxHref(slug, { delegation: code }));
}

/** Ends one of the viewer's delegations now (E09-009). */
export async function revokeDelegationAction(formData: FormData): Promise<void> {
  const slug = String(formData.get("slug") ?? "");
  const id = String(formData.get("delegation_id") ?? "");
  if (!SLUG.test(slug) || !/^[0-9a-f-]{36}$/.test(id)) redirect(inboxHref(slug || "-", { delegation: "failed" }));
  const session = await sessionOrSignIn(slug);
  let code = "revoked";
  try {
    await revokeDelegation(slug, session.csrf_token, id);
  } catch (error) {
    if (!(error instanceof ApiError)) console.error("delegation revoke failed", error);
    code = error instanceof ApiError && error.status === 403 ? "delegation_not_allowed" : "failed";
  }
  redirect(inboxHref(slug, { delegation: code }));
}
