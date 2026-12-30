"use server";

import { ApiError, getSession, submitPreview } from "@/lib/api";
import type { LovSearchOutcome, SubmitOutcome, UploadOutcome } from "@/lib/types";

/**
 * A submit from the draft preview (#132). The preview never writes: the Rust server refuses
 * every submit sent here with `403 preview_read_only` and audits it, and this action passes
 * that message on. It is bound to the previewed page's id.
 */
export async function submitPreviewAction(
  pageId: string,
  slug: string,
  path: string,
  button: string,
  items: Record<string, string | number | boolean | null>,
): Promise<SubmitOutcome> {
  if (typeof pageId !== "string" || typeof slug !== "string" || typeof button !== "string" || typeof path !== "string") {
    return { ok: false, errors: [], message: "The request is not valid." };
  }
  const session = await getSession().catch(() => null);
  if (!session) {
    return { ok: false, errors: [], message: "Your session has ended. Sign in again." };
  }
  try {
    const message = await submitPreview(slug, pageId, session.csrf_token, { path, button, items });
    return { ok: false, errors: [], message };
  } catch (error) {
    if (error instanceof ApiError) return { ok: false, errors: [], message: error.message };
    return { ok: false, errors: [], message: "The preview does not save data." };
  }
}

/** Lists of values are not searched in the preview: the first entries come with the page. */
export async function searchPreviewLovAction(): Promise<LovSearchOutcome> {
  return { ok: false, message: "Lists cannot be searched in the preview. Publish the draft to use them." };
}

/** The preview never stores files. */
export async function uploadPreviewAction(): Promise<UploadOutcome> {
  return { ok: false, message: "Files cannot be uploaded in the preview." };
}
