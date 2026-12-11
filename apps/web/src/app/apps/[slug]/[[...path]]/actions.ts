"use server";

import { ApiError, getSession, submitPage } from "@/lib/api";
import type { SubmitOutcome } from "@/lib/types";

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
