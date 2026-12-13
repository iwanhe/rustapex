"use server";

import { redirect } from "next/navigation";

import { ApiError, getLov, getSession, pageWorkflowAction, submitPage } from "@/lib/api";
import { isWorkflowAction, recordHref } from "@/lib/workflow-panel";
import type { LovSearchOutcome, SubmitOutcome } from "@/lib/types";

/**
 * Submits a runtime page (E04-011). Runs on the Next.js server: it forwards the browser's
 * session cookie and the session's CSRF token to the Rust server, which authorizes the
 * button, binds and validates the items and performs the action. Next.js runs Server
 * Actions only for same-origin POSTs.
 */
export async function submitPageAction(
  slug: string,
  path: string,
  button: string,
  items: Record<string, string | number | boolean | null>,
): Promise<SubmitOutcome> {
  // A Server Action is a public endpoint: check the argument shapes before using them.
  const plain = (v: unknown) => v === null || ["string", "number", "boolean"].includes(typeof v);
  if (
    typeof slug !== "string" ||
    typeof path !== "string" ||
    typeof button !== "string" ||
    typeof items !== "object" ||
    items === null ||
    Array.isArray(items) ||
    !Object.values(items).every(plain)
  ) {
    return { ok: false, errors: [], message: "The request is not valid." };
  }
  const session = await getSession().catch(() => null);
  if (!session) {
    return { ok: false, errors: [], message: "Your session has ended. Sign in again to save." };
  }
  try {
    return await submitPage(slug, session.csrf_token, { path, button, items });
  } catch (error) {
    if (error instanceof ApiError) return { ok: false, errors: [], message: error.message };
    console.error("page submit failed", error);
    return { ok: false, errors: [], message: "The page could not be submitted. Try again." };
  }
}

/**
 * Searches an item's list of values (E06-012), for the current values of the items the list
 * depends on (#122). The Rust server checks that the viewer may see the page and the item,
 * and may change each parent it is given; this action only forwards the session, the search
 * text and those values.
 */
export async function searchLovAction(
  slug: string,
  path: string,
  item: string,
  search: string,
  parents: Record<string, string> = {},
): Promise<LovSearchOutcome> {
  const parentsValid =
    typeof parents === "object" &&
    parents !== null &&
    !Array.isArray(parents) &&
    Object.keys(parents).length <= 20 &&
    Object.entries(parents).every(
      ([name, value]) => /^P[1-9][0-9]*_[A-Z][A-Z0-9_]*$/.test(name) && typeof value === "string" && value.length <= 4000,
    );
  if (
    typeof slug !== "string" ||
    typeof path !== "string" ||
    typeof item !== "string" ||
    typeof search !== "string" ||
    search.length > 200 ||
    !parentsValid
  ) {
    return { ok: false, message: "The search is not valid." };
  }
  try {
    return { ok: true, lov: await getLov(slug, path, item, search.trim(), parents) };
  } catch (error) {
    if (error instanceof ApiError) return { ok: false, message: error.message };
    console.error("list of values search failed", error);
    return { ok: false, message: "The list could not be searched. Try again." };
  }
}

/**
 * Submits the record open on a form page for approval, or cancels its request (E09-004). The
 * Rust server takes the record from the page state, checks the start roles or that the viewer
 * started the request, and audits the action with its comment. The result comes back as a
 * short code in the page URL.
 */
export async function workflowAction(formData: FormData): Promise<void> {
  const slug = String(formData.get("slug") ?? "");
  const path = String(formData.get("path") ?? "");
  const key = String(formData.get("key") ?? "");
  const workflow = String(formData.get("workflow") ?? "");
  const action = String(formData.get("action") ?? "");
  const comment = String(formData.get("comment") ?? "").trim();
  const valid =
    /^[a-z][a-z0-9-]*$/.test(slug) &&
    /^\/[^\s?#]*$/.test(path) &&
    /^[a-z][a-z0-9_]*$/.test(workflow) &&
    isWorkflowAction(action) &&
    key.length > 0 &&
    key.length <= 200;
  if (!valid) redirect("/");
  if (comment.length > 4000) redirect(recordHref(slug, path, key, "comment_too_long"));

  const session = await getSession().catch(() => null);
  if (!session) {
    redirect(`/login?${new URLSearchParams({ next: recordHref(slug, path, key, "") }).toString()}`);
  }
  let result: string;
  try {
    await pageWorkflowAction(slug, session.csrf_token, { path, workflow, action, comment: comment || null });
    result = action === "submit" ? "submitted" : "cancelled";
  } catch (error) {
    if (!(error instanceof ApiError)) console.error("workflow action failed", error);
    result =
      error instanceof ApiError
        ? error.status === 400
          ? "save_first"
          : error.status === 403
            ? "not_allowed"
            : error.status === 409
              ? "conflict"
              : "failed"
        : "failed";
  }
  redirect(recordHref(slug, path, key, result));
}
