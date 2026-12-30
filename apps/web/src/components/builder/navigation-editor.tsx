"use client";

import { useActionState, useState } from "react";

import { editDraftAction } from "@/app/builder/actions";
import { NAVIGATION_TYPES, type Definition, type NavigationItem, type NavigationType } from "@/lib/builder/definition";
import { IDLE, type ActionState } from "@/lib/builder/state";

import { ActionFeedback } from "./feedback";
import { UndoBar, useUndo } from "./undo";

interface Props {
  slug: string;
  base: string;
  /** The version shown, kept as the undo snapshot of the next change (#133). */
  definition: Definition;
  type: NavigationType;
  items: NavigationItem[];
  pages: { id: string; page_number: number; name: string }[];
  canWrite: boolean;
}

const input =
  "block rounded-md border border-slate-300 px-2 py-1 text-sm focus:border-orange-500 focus:outline-none focus:ring-1 focus:ring-orange-500";
const button = "rounded-md border border-slate-300 px-2 py-1 text-xs font-medium hover:bg-slate-100 disabled:opacity-50";

const TYPE_LABELS: Record<NavigationType, string> = {
  side_menu: "Side menu",
  top_menu: "Top menu",
  none: "No menu",
};

/**
 * Menu editor (E08-003): menu type, entries in order, add, edit, move and remove entries. Each
 * change is one undo step (#133), in the history the Page Designer and the page list share.
 */
export function NavigationEditor({ slug, base, definition, type, items, pages, canWrite }: Props) {
  const [state, action, pending] = useActionState(editDraftAction, IDLE);
  const undo = useUndo(slug, base, definition, canWrite, state.status === "error" ? state : undefined);
  const [editing, setEditing] = useState<{ index: number; at: ActionState } | null>(null);
  const isEditing = (i: number) => editing?.index === i && (editing.at === state || state.status === "error");
  // The fields of a refused edit, shown again for correction.
  const retry = (op: string, index?: number): NavigationItem | undefined => {
    const v = state.status === "error" ? state.values : undefined;
    if (!v || v.op !== op || (index !== undefined && v.index !== String(index))) return undefined;
    return { label: v.label ?? "", page: v.page ?? pages[0]?.id ?? "", ...(v.icon ? { icon: v.icon } : {}) };
  };
  const pageName = (id: string) => {
    const page = pages.find((p) => p.id === id);
    return page ? `${page.page_number} · ${page.name}` : `${id} (missing)`;
  };

  const hidden = (op: string, index?: number) => (
    <>
      <input type="hidden" name="slug" value={slug} />
      <input type="hidden" name="base" value={base} />
      <input type="hidden" name="op" value={op} />
      {index !== undefined && <input type="hidden" name="index" value={index} />}
    </>
  );

  const fields = (defaults: NavigationItem) => (
    <>
      <label className="text-xs font-medium text-slate-700">
        Label
        <input name="label" required maxLength={200} defaultValue={defaults.label} className={`${input} mt-1 w-44`} />
      </label>
      <label className="text-xs font-medium text-slate-700">
        Opens page
        <select name="page" required defaultValue={defaults.page} className={`${input} mt-1`}>
          {pages.map((p) => (
            <option key={p.id} value={p.id}>
              {p.page_number} · {p.name}
            </option>
          ))}
        </select>
      </label>
      <label className="text-xs font-medium text-slate-700">
        Icon (optional)
        <input name="icon" maxLength={63} defaultValue={defaults.icon ?? ""} className={`${input} mt-1 w-32 font-mono`} />
      </label>
    </>
  );

  return (
    <section aria-labelledby="navigation-title" className="flex flex-col gap-3" onSubmitCapture={canWrite ? undo.onSubmit : undefined}>
      <h2 id="navigation-title" className="text-lg font-semibold">
        Menu
      </h2>
      {canWrite && <UndoBar history={undo.history} pending={pending} action={action} hidden={(op) => hidden(op)} hint="Undo and redo menu changes" />}
      <ActionFeedback state={state} />
      {canWrite ? (
        <form key={`type-${base}`} action={action} className="flex items-end gap-3" aria-label="Menu type">
          {hidden("set_nav_type")}
          <label className="text-xs font-medium text-slate-700">
            Menu type
            <select name="nav_type" defaultValue={type} className={`${input} mt-1`}>
              {NAVIGATION_TYPES.map((t) => (
                <option key={t} value={t}>
                  {TYPE_LABELS[t]}
                </option>
              ))}
            </select>
          </label>
          <button type="submit" disabled={pending} className={button}>
            Save menu type
          </button>
        </form>
      ) : (
        <p className="text-sm text-slate-600">Menu type: {TYPE_LABELS[type]}</p>
      )}
      <ol className="divide-y divide-slate-100 rounded-lg border border-slate-200 bg-white shadow-sm" aria-label="Menu entries">
        {items.length === 0 && <li className="px-3 py-3 text-sm text-slate-500">No menu entries.</li>}
        {items.map((item, i) => (
          <li key={`${i}-${item.page}-${item.label}`} className="px-3 py-2 text-sm">
            <div className="flex flex-wrap items-center justify-between gap-2">
              <span>
                <span className="font-medium">{item.label}</span>
                <span className="ml-2 text-xs text-slate-500">→ page {pageName(item.page)}</span>
                {item.icon && <code className="ml-2 text-xs text-slate-400">{item.icon}</code>}
              </span>
              {canWrite && (
                <span className="flex gap-1">
                  <form action={action}>
                    {hidden("move_nav_up", i)}
                    <button type="submit" disabled={pending || i === 0} className={button} aria-label={`Move ${item.label} up`}>
                      ↑
                    </button>
                  </form>
                  <form action={action}>
                    {hidden("move_nav_down", i)}
                    <button type="submit" disabled={pending || i === items.length - 1} className={button} aria-label={`Move ${item.label} down`}>
                      ↓
                    </button>
                  </form>
                  <button
                    type="button"
                    className={button}
                    aria-expanded={isEditing(i)}
                    onClick={() => setEditing(isEditing(i) ? null : { index: i, at: state })}
                    aria-label={`Edit menu entry ${item.label}`}
                  >
                    Edit
                  </button>
                  <form action={action}>
                    {hidden("remove_nav_item", i)}
                    <button type="submit" disabled={pending} className={`${button} text-rose-700`} aria-label={`Remove menu entry ${item.label}`}>
                      Remove
                    </button>
                  </form>
                </span>
              )}
            </div>
            {isEditing(i) && (
              <form action={action} className="mt-2 flex flex-wrap items-end gap-3" aria-label={`Edit menu entry ${item.label}`}>
                {hidden("update_nav_item", i)}
                {fields(retry("update_nav_item", i) ?? item)}
                <button type="submit" disabled={pending} className="rounded-md bg-slate-900 px-3 py-1.5 text-sm font-medium text-white hover:bg-slate-700 disabled:opacity-60">
                  Save entry
                </button>
              </form>
            )}
          </li>
        ))}
      </ol>
      {canWrite && pages.length > 0 && (
        <form
          key={`add-${base}`}
          action={action}
          aria-label="Add menu entry"
          className="flex flex-wrap items-end gap-3 rounded-lg border border-dashed border-slate-300 bg-white p-4"
        >
          {hidden("add_nav_item")}
          {fields(retry("add_nav_item") ?? { label: "", page: pages[0].id })}
          <button type="submit" disabled={pending} className="rounded-md bg-slate-900 px-3 py-1.5 text-sm font-medium text-white hover:bg-slate-700 disabled:opacity-60">
            Add entry
          </button>
        </form>
      )}
    </section>
  );
}
