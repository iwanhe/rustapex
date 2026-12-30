"use client";

import Link from "next/link";
import { useActionState, useState } from "react";

import { editDraftAction } from "@/app/builder/actions";
import { PAGE_TYPES, type Definition, type PageType } from "@/lib/builder/definition";
import { IDLE, type ActionState } from "@/lib/builder/state";

import { ActionFeedback } from "./feedback";
import { UndoBar, useUndo } from "./undo";

export interface PageRow {
  id: string;
  page_number: number;
  name: string;
  path: string;
  type: PageType;
  regions: number;
  inNavigation: boolean;
}

interface Props {
  slug: string;
  /** Checksum of the version shown; edits are refused when it changed (412). */
  base: string;
  /** The version shown, kept as the undo snapshot of the next change (#133). */
  definition: Definition;
  pages: PageRow[];
  homePage: string;
  nextNumber: number;
  canWrite: boolean;
  runtimePrefix: string | null;
}

const input =
  "block w-full rounded-md border border-slate-300 px-2 py-1 text-sm focus:border-orange-500 focus:outline-none focus:ring-1 focus:ring-orange-500";
const button = "rounded-md border border-slate-300 px-2 py-1 text-xs font-medium hover:bg-slate-100 disabled:opacity-50";

type Open = { row: string; mode: "edit" | "duplicate" | "delete"; at: ActionState } | null;

/**
 * Page list and page management (E08-003): number, name, path, type; add, edit, duplicate,
 * delete and choose the home page. Every change is saved to the draft at once and validated
 * by the server. Each change is one undo step (#133), in the history the Page Designer and the
 * menu editor of this application share in this tab.
 */
export function PageManager({ slug, base, definition, pages, homePage, nextNumber, canWrite, runtimePrefix }: Props) {
  const [state, action, pending] = useActionState(editDraftAction, IDLE);
  const undo = useUndo(slug, base, definition, canWrite, state.status === "error" ? state : undefined);
  const [open, setOpen] = useState<Open>(null);
  // A row form stays open after an error (to correct it) and closes after a success.
  const openFor = (row: string, mode: NonNullable<Open>["mode"]) =>
    open !== null && open.row === row && open.mode === mode && (open.at === state || state.status === "error");
  const toggle = (row: string, mode: NonNullable<Open>["mode"]) =>
    setOpen(openFor(row, mode) ? null : { row, mode, at: state });
  // The fields of a refused edit, shown again for correction.
  const retry = (op: string, pageId?: string) => {
    const v = state.status === "error" ? state.values : undefined;
    if (!v || v.op !== op || (pageId !== undefined && v.page_id !== pageId)) return undefined;
    return {
      name: v.name ?? "",
      page_number: Number(v.page_number ?? 0) || nextNumber,
      path: v.path ?? "",
      type: (PAGE_TYPES as readonly string[]).includes(v.type ?? "") ? (v.type as PageType) : "blank",
    };
  };

  const hidden = (op: string, pageId?: string) => (
    <>
      <input type="hidden" name="slug" value={slug} />
      <input type="hidden" name="base" value={base} />
      <input type="hidden" name="op" value={op} />
      {pageId && <input type="hidden" name="page_id" value={pageId} />}
    </>
  );

  return (
    <section aria-labelledby="pages-title" className="flex flex-col gap-3" onSubmitCapture={canWrite ? undo.onSubmit : undefined}>
      <div className="flex items-center justify-between">
        <h2 id="pages-title" className="text-lg font-semibold">
          Pages ({pages.length})
        </h2>
        {canWrite && (
          <Link
            href={`/builder/apps/${encodeURIComponent(slug)}/generate`}
            className="rounded-md border border-slate-300 bg-white px-3 py-1.5 text-sm font-medium hover:bg-slate-100"
          >
            Generate from table
          </Link>
        )}
      </div>
      {canWrite && <UndoBar history={undo.history} pending={pending} action={action} hidden={(op) => hidden(op)} hint="Undo and redo page changes" />}
      <ActionFeedback state={state} />
      <div className="overflow-x-auto rounded-lg border border-slate-200 bg-white shadow-sm">
        <table className="min-w-full divide-y divide-slate-200 text-sm" aria-label="Pages">
          <thead className="bg-slate-50 text-left text-slate-600">
            <tr>
              <th scope="col" className="px-3 py-2 font-medium">No.</th>
              <th scope="col" className="px-3 py-2 font-medium">Name</th>
              <th scope="col" className="px-3 py-2 font-medium">Path</th>
              <th scope="col" className="px-3 py-2 font-medium">Type</th>
              <th scope="col" className="px-3 py-2 font-medium">Regions</th>
              <th scope="col" className="px-3 py-2"><span className="sr-only">Actions</span></th>
            </tr>
          </thead>
          <tbody className="divide-y divide-slate-100">
            {pages.map((page) => (
              <PageRowView
                key={page.id}
                page={page}
                isHome={page.id === homePage}
                canWrite={canWrite}
                pending={pending}
                runtimePrefix={runtimePrefix}
                nextNumber={nextNumber}
                openMode={(["edit", "duplicate", "delete"] as const).find((m) => openFor(page.id, m)) ?? null}
                toggle={(mode) => toggle(page.id, mode)}
                action={action}
                hidden={hidden}
                retry={retry}
                designHref={`/builder/apps/${encodeURIComponent(slug)}/pages/${encodeURIComponent(page.id)}`}
              />
            ))}
          </tbody>
        </table>
      </div>
      {canWrite && (
        <form
          key={base}
          action={action}
          aria-label="Add page"
          className="flex flex-wrap items-end gap-3 rounded-lg border border-dashed border-slate-300 bg-white p-4"
        >
          {hidden("add_page")}
          <PageFields defaults={retry("add_page") ?? { name: "", page_number: nextNumber, path: "", type: "blank" }} prefix="new" />
          <label className="flex items-center gap-2 text-sm">
            <input type="checkbox" name="add_to_navigation" defaultChecked className="h-4 w-4" />
            Add to menu
          </label>
          <button type="submit" disabled={pending} className="rounded-md bg-slate-900 px-3 py-1.5 text-sm font-medium text-white hover:bg-slate-700 disabled:opacity-60">
            Add page
          </button>
        </form>
      )}
    </section>
  );
}

interface PageFieldValues {
  name: string;
  page_number: number;
  path: string;
  type: PageType;
}

function PageFields({ defaults, prefix }: { defaults: PageFieldValues; prefix: string }) {
  return (
    <>
      <label className="text-xs font-medium text-slate-700">
        Page name
        <input name="name" required maxLength={200} defaultValue={defaults.name} className={`${input} mt-1 w-48`} id={`${prefix}-name`} />
      </label>
      <label className="text-xs font-medium text-slate-700">
        Page number
        <input
          name="page_number"
          type="number"
          min={1}
          max={99999}
          required
          defaultValue={defaults.page_number}
          className={`${input} mt-1 w-24`}
        />
      </label>
      <label className="text-xs font-medium text-slate-700">
        Path
        <input name="path" required placeholder="/my-page" defaultValue={defaults.path} className={`${input} mt-1 w-44 font-mono`} />
      </label>
      <label className="text-xs font-medium text-slate-700">
        Page type
        <select name="type" defaultValue={defaults.type} className={`${input} mt-1`}>
          {PAGE_TYPES.map((t) => (
            <option key={t} value={t}>
              {t}
            </option>
          ))}
        </select>
      </label>
    </>
  );
}

function PageRowView({
  page,
  isHome,
  canWrite,
  pending,
  runtimePrefix,
  nextNumber,
  openMode,
  toggle,
  action,
  hidden,
  retry,
  designHref,
}: {
  page: PageRow;
  designHref: string;
  isHome: boolean;
  canWrite: boolean;
  pending: boolean;
  runtimePrefix: string | null;
  nextNumber: number;
  openMode: "edit" | "duplicate" | "delete" | null;
  toggle: (mode: "edit" | "duplicate" | "delete") => void;
  action: (form: FormData) => void;
  hidden: (op: string, pageId?: string) => React.ReactNode;
  retry: (op: string, pageId?: string) => PageFieldValues | undefined;
}) {
  return (
    <>
      <tr>
        <td className="px-3 py-2 font-medium">{page.page_number}</td>
        <td className="px-3 py-2">
          <Link href={designHref} className="font-medium text-slate-900 underline-offset-2 hover:underline" title="Open in the Page Designer">
            {page.name}
          </Link>
          {isHome && <span className="ml-2 rounded bg-slate-100 px-1.5 py-0.5 text-xs text-slate-600">home</span>}
          {!page.inNavigation && <span className="ml-2 text-xs text-slate-400">not in menu</span>}
        </td>
        <td className="px-3 py-2 font-mono text-xs">
          {runtimePrefix ? (
            <a href={`${runtimePrefix}${page.path === "/" ? "" : page.path}`} className="hover:underline">
              {page.path}
            </a>
          ) : (
            page.path
          )}
        </td>
        <td className="px-3 py-2 text-slate-600">{page.type}</td>
        <td className="px-3 py-2 text-slate-600">{page.regions}</td>
        <td className="px-3 py-2">
          {canWrite && (
            <div className="flex flex-wrap justify-end gap-1">
              <button type="button" className={button} aria-expanded={openMode === "edit"} onClick={() => toggle("edit")} aria-label={`Edit page ${page.page_number}`}>
                Edit
              </button>
              <button type="button" className={button} aria-expanded={openMode === "duplicate"} onClick={() => toggle("duplicate")} aria-label={`Duplicate page ${page.page_number}`}>
                Duplicate
              </button>
              {!isHome && (
                <form action={action}>
                  {hidden("set_home_page", page.id)}
                  <button type="submit" disabled={pending} className={button} aria-label={`Make page ${page.page_number} the home page`}>
                    Set home
                  </button>
                </form>
              )}
              <button type="button" className={`${button} text-rose-700`} aria-expanded={openMode === "delete"} onClick={() => toggle("delete")} aria-label={`Delete page ${page.page_number}`}>
                Delete
              </button>
            </div>
          )}
        </td>
      </tr>
      {openMode && (
        <tr className="bg-slate-50">
          <td colSpan={6} className="px-3 py-3">
            {openMode === "delete" ? (
              <form action={action} className="flex flex-wrap items-center gap-3 text-sm" aria-label={`Delete page ${page.page_number}`}>
                {hidden("delete_page", page.id)}
                <span>
                  Delete page {page.page_number} “{page.name}” and its menu entries from the draft?
                </span>
                <button type="submit" disabled={pending} className="rounded-md bg-rose-700 px-3 py-1 text-sm font-medium text-white hover:bg-rose-600 disabled:opacity-60">
                  Delete page
                </button>
                <button type="button" className={button} onClick={() => toggle("delete")}>
                  Keep it
                </button>
              </form>
            ) : (
              <form
                action={action}
                className="flex flex-wrap items-end gap-3"
                aria-label={openMode === "edit" ? `Edit page ${page.page_number}` : `Duplicate page ${page.page_number}`}
              >
                {hidden(openMode === "edit" ? "update_page" : "duplicate_page", page.id)}
                <PageFields
                  prefix={`${openMode}-${page.id}`}
                  defaults={
                    retry(openMode === "edit" ? "update_page" : "duplicate_page", page.id) ??
                    (openMode === "edit"
                      ? page
                      : {
                          name: `${page.name} (copy)`,
                          page_number: nextNumber,
                          path: page.path === "/" ? "/copy" : `${page.path}-copy`,
                          type: page.type,
                        })
                  }
                />
                <button type="submit" disabled={pending} className="rounded-md bg-slate-900 px-3 py-1.5 text-sm font-medium text-white hover:bg-slate-700 disabled:opacity-60">
                  {openMode === "edit" ? "Save page" : "Duplicate"}
                </button>
                <button type="button" className={button} onClick={() => toggle(openMode)}>
                  Cancel
                </button>
              </form>
            )}
          </td>
        </tr>
      )}
    </>
  );
}
