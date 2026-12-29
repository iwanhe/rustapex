"use server";

import { redirect } from "next/navigation";

import {
  ApiError,
  deleteReportSettings,
  getLov,
  getSession,
  pageWorkflowAction,
  putReportSettings,
  saveGrid,
  submitPage,
  uploadFile,
} from "@/lib/api";
import type { CellValue, GridBatch } from "@/lib/grid";
import { isReportSettings, type ReportSettings } from "@/lib/report-view";
import { isWorkflowAction, recordHref } from "@/lib/workflow-panel";
import type { GridSaveOutcome, LovSearchOutcome, ReportSettingsOutcome, SubmitOutcome, UploadOutcome } from "@/lib/types";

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

const REGION_ID = /^[a-z][a-z0-9_]{0,99}$/;

/**
 * Saves the signed-in user's settings of an interactive report (E06-013). The Rust server
 * checks that the viewer may see the report and runs it once with the settings before it
 * stores them; this action checks the argument shapes and forwards the session.
 */
export async function saveReportSettingsAction(
  slug: string,
  regionId: string,
  settings: ReportSettings,
): Promise<ReportSettingsOutcome> {
  if (typeof slug !== "string" || typeof regionId !== "string" || !REGION_ID.test(regionId) || !isReportSettings(settings)) {
    return { ok: false, message: "The settings are not valid." };
  }
  const session = await getSession().catch(() => null);
  if (!session) return { ok: false, message: "Your session has ended. Sign in again to save." };
  try {
    await putReportSettings(slug, regionId, session.csrf_token, settings);
    return { ok: true };
  } catch (error) {
    if (error instanceof ApiError) return { ok: false, message: error.message };
    console.error("report settings save failed", error);
    return { ok: false, message: "The settings could not be saved. Try again." };
  }
}

/** Deletes the user's saved settings of an interactive report, so it shows its defaults. */
export async function resetReportSettingsAction(slug: string, regionId: string): Promise<ReportSettingsOutcome> {
  if (typeof slug !== "string" || typeof regionId !== "string" || !REGION_ID.test(regionId)) {
    return { ok: false, message: "The request is not valid." };
  }
  const session = await getSession().catch(() => null);
  if (!session) return { ok: false, message: "Your session has ended. Sign in again." };
  try {
    await deleteReportSettings(slug, regionId, session.csrf_token);
    return { ok: true };
  } catch (error) {
    if (error instanceof ApiError) return { ok: false, message: error.message };
    console.error("report settings reset failed", error);
    return { ok: false, message: "The settings could not be reset. Try again." };
  }
}

const isCell = (v: unknown): v is CellValue => v === null || ["string", "number", "boolean"].includes(typeof v);
const isCells = (v: unknown): v is Record<string, CellValue> =>
  typeof v === "object" && v !== null && !Array.isArray(v) && Object.values(v).every(isCell);

/**
 * Saves an editable grid's changed rows (E06-010). The Rust server authorizes the page and
 * the grid, finds the master record in the session's page state, validates every row and
 * saves the batch in one transaction; this action only checks the shapes and forwards it.
 */
export async function saveGridAction(
  slug: string,
  regionId: string,
  path: string,
  batch: GridBatch,
): Promise<GridSaveOutcome> {
  const rowsOk =
    typeof batch === "object" &&
    batch !== null &&
    Array.isArray(batch.insert) &&
    batch.insert.every(isCells) &&
    Array.isArray(batch.update) &&
    batch.update.every((u) => typeof u?.key === "string" && isCells(u.values) && isCells(u.expected)) &&
    Array.isArray(batch.delete) &&
    batch.delete.every((d) => typeof d?.key === "string" && isCells(d.expected));
  if (typeof slug !== "string" || typeof regionId !== "string" || typeof path !== "string" || !rowsOk) {
    return { ok: false, errors: [], message: "The request is not valid." };
  }
  const session = await getSession().catch(() => null);
  if (!session) return { ok: false, errors: [], message: "Your session has ended. Sign in again to save." };
  try {
    return await saveGrid(slug, regionId, session.csrf_token, {
      path,
      insert: batch.insert,
      update: batch.update.map((u) => ({ key: u.key, values: u.values, expected: u.expected })),
      delete: batch.delete.map((d) => ({ key: d.key, expected: d.expected })),
    });
  } catch (error) {
    if (error instanceof ApiError) return { ok: false, errors: [], message: error.message };
    console.error("grid save failed", error);
    return { ok: false, errors: [], message: "The rows could not be saved. Try again." };
  }
}

/**
 * Uploads a file for a file item (E06-015). The Rust server checks that the viewer may change
 * the item, the size, and the type from the file's content; this action only forwards the
 * bytes with the session. The upload is attached to the record when the page is saved.
 */
export async function uploadFileAction(formData: FormData): Promise<UploadOutcome> {
  const [slug, path, item, file] = ["slug", "path", "item", "file"].map((k) => formData.get(k));
  if (typeof slug !== "string" || typeof path !== "string" || typeof item !== "string" || !(file instanceof File)) {
    return { ok: false, message: "The request is not valid." };
  }
  const session = await getSession().catch(() => null);
  if (!session) return { ok: false, message: "Your session has ended. Sign in again to upload." };
  try {
    return await uploadFile(slug, session.csrf_token, { path, item, name: file.name }, await file.arrayBuffer());
  } catch (error) {
    if (error instanceof ApiError) return { ok: false, message: error.message };
    console.error("upload failed", error);
    return { ok: false, message: "The file could not be uploaded. Try again." };
  }
}
