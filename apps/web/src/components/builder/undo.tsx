"use client";

/**
 * Undo and redo in the Builder (E08-011, #133, ADR-0020): the Page Designer, the page list and
 * the menu editor of one application share one snapshot history per browser tab
 * (`lib/builder/history`), so a page deleted on the page list can be undone there or in the
 * Designer, and the other way round.
 */

import { useCallback, useEffect, useMemo, useSyncExternalStore, type FormEvent, type ReactNode } from "react";

import type { Definition } from "@/lib/builder/definition";
import { load, mark, observe, settle, store, target, type History, type MarkKind } from "@/lib/builder/history";

const button =
  "rounded-md border border-slate-300 bg-white px-2 py-0.5 text-xs font-medium hover:bg-slate-100 disabled:cursor-not-allowed disabled:opacity-50";

/** The tab's storage for the undo history; none when the browser refuses it. */
function tabStorage(): Storage | undefined {
  try {
    return window.sessionStorage;
  } catch {
    return undefined;
  }
}

const NO_STORAGE: Pick<Storage, "getItem" | "setItem"> = { getItem: () => null, setItem: () => {} };

/** Tells the Designer that the stored history changed (sessionStorage sends no event in its own tab). */
const historyListeners = new Set<() => void>();
const subscribeHistory = (listener: () => void) => {
  historyListeners.add(listener);
  return () => historyListeners.delete(listener);
};

/**
 * The undo history of this application in this tab (`lib/builder/history`), kept in the
 * tab's storage and read after hydration, so Undo and Redo stay disabled until then. Every
 * form submitted inside the Designer marks the edit it is about to make; the version the page
 * shows next records it.
 */
export function useUndo(slug: string, base: string, definition: Definition, enabled: boolean, refused?: unknown) {
  const storage = useCallback(() => tabStorage() ?? NO_STORAGE, []);
  const raw = useSyncExternalStore(
    subscribeHistory,
    () => storage().getItem(`rustapex.undo.${slug}`),
    () => null,
  );
  const history = useMemo(() => load({ getItem: () => raw }, slug), [raw, slug]);
  const update = useCallback(
    (change: (h: History) => History) => {
      const s = storage();
      store(s, slug, change(load(s, slug)));
      for (const listener of historyListeners) listener();
    },
    [storage, slug],
  );

  useEffect(() => {
    if (enabled) update((h) => observe(h, { checksum: base, definition }));
  }, [enabled, update, base, definition]);

  useEffect(() => {
    if (enabled && refused) update(settle);
  }, [enabled, update, refused]);

  const onSubmit = (e: FormEvent<HTMLElement>) => {
    if (!(e.target instanceof HTMLFormElement) || e.target.getAttribute("method")?.toLowerCase() === "get") return;
    const kind = (e.target.getAttribute("data-history") as MarkKind | null) ?? "edit";
    update((h) => mark(h, kind, base));
  };
  return { history, onSubmit };
}


export function UndoBar({
  history,
  pending,
  action,
  hidden,
  note = "",
  hint = "Ctrl+Z undo · Ctrl+Shift+Z redo",
}: {
  history: History;
  pending: boolean;
  action: (form: FormData) => void;
  hidden: (op: string) => ReactNode;
  note?: string;
  /** What the shortcuts do here. */
  hint?: string;
}) {
  const step = (kind: "undo" | "redo") => {
    const definition = target(history, kind);
    return (
      <form action={action} data-history={kind}>
        {hidden("restore_definition")}
        <input type="hidden" name="history" value={kind} />
        <input type="hidden" name="definition" value={definition ? JSON.stringify(definition) : ""} />
        <button
          type="submit"
          disabled={pending || !definition}
          aria-keyshortcuts={kind === "undo" ? "Control+Z Meta+Z" : "Control+Shift+Z Meta+Shift+Z Control+Y"}
          title={kind === "undo" ? "Undo (Ctrl+Z)" : "Redo (Ctrl+Shift+Z)"}
          className={button}
        >
          {kind === "undo" ? "↶ Undo" : "↷ Redo"}
        </button>
      </form>
    );
  };
  return (
    <div role="toolbar" aria-label="History" className="flex flex-wrap items-center gap-2 text-xs text-slate-500">
      {step("undo")}
      {step("redo")}
      <span>{hint}</span>
      <span role="status" className="text-slate-700">
        {note}
      </span>
    </div>
  );
}

