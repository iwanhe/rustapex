/**
 * Undo and redo for the Page Designer (E08-011, ADR-0020): snapshots of the whole draft,
 * kept in the browser tab.
 *
 * Every Designer edit saves the draft on the server, so a snapshot is the definition the
 * Designer showed before an edit, with its checksum. Undo saves the newest snapshot back as
 * the draft (`restore_definition`), from the version shown now, so the server refuses it with
 * 412 when the draft changed elsewhere in between, and validates it like any other save.
 *
 * The history only follows changes this tab made: before a form is submitted the Designer
 * marks what it is about to do (`mark`), and when the page shows a new version it records the
 * change (`observe`). A new version nobody here marked (another tab, another user, another
 * editor of the Builder) clears both stacks, so undo never writes over someone else's work.
 */

import type { Definition, Edit } from "./definition";

export interface Snapshot {
  checksum: string;
  definition: Definition;
}

export type MarkKind = "edit" | "undo" | "redo";

export interface History {
  undo: Snapshot[];
  redo: Snapshot[];
  /** The version the Designer showed last. */
  last?: Snapshot;
  /** What this tab submitted from `last` and has not seen the result of yet. */
  pending?: { kind: MarkKind; base: string };
}

/** Snapshots kept per stack; the oldest go first. */
export const LIMIT = 50;

export const EMPTY: History = { undo: [], redo: [] };

const push = (stack: Snapshot[], snapshot: Snapshot) => [...stack, snapshot].slice(-LIMIT);

/** Records that this tab is about to submit `kind` from the version with checksum `base`. */
export function mark(history: History, kind: MarkKind, base: string): History {
  return { ...history, pending: { kind, base } };
}

/** Forgets what was submitted, for an edit the server refused. */
export function settle(history: History): History {
  return history.pending ? { undo: history.undo, redo: history.redo, last: history.last } : history;
}

/** Records the version the Designer shows now. */
export function observe(history: History, current: Snapshot): History {
  const { last, pending } = history;
  if (!last) return { undo: [], redo: [], last: current };
  if (last.checksum === current.checksum) return { ...history, last: current };
  if (!pending || pending.base !== last.checksum) return { undo: [], redo: [], last: current };
  switch (pending.kind) {
    case "edit":
      return { undo: push(history.undo, last), redo: [], last: current };
    case "undo":
      return { undo: history.undo.slice(0, -1), redo: push(history.redo, last), last: current };
    case "redo":
      return { undo: push(history.undo, last), redo: history.redo.slice(0, -1), last: current };
  }
}

/** The definition Undo (or Redo) would save, if any. */
export function target(history: History, kind: "undo" | "redo"): Definition | undefined {
  const stack = kind === "undo" ? history.undo : history.redo;
  return stack.at(-1)?.definition;
}

// --- restoring a snapshot (server side) ----------------------------------------------------

/** Largest snapshot accepted for undo and redo, below the Server Action body limit. */
export const MAX_SNAPSHOT = 900_000;

/**
 * The definition an Undo or Redo sends back. It only has to be a document of this
 * application: the server validates it like any other saved draft, and the user may already
 * save any draft they like (`apps:write`).
 */
export function restoreDefinition(current: Definition, value: FormDataEntryValue | null, redo: boolean): Edit {
  const refused = { ok: false, message: `The change could not be ${redo ? "redone" : "undone"}. Reload the page.` } as const;
  if (typeof value !== "string") return refused;
  if (value.length > MAX_SNAPSHOT) return { ok: false, message: "This draft is too large to undo from here." };
  let parsed: unknown;
  try {
    parsed = JSON.parse(value);
  } catch {
    return refused;
  }
  if (typeof parsed !== "object" || parsed === null || Array.isArray(parsed)) return refused;
  const next = parsed as Definition;
  if (typeof next.application !== "object" || next.application === null || next.application.slug !== current.application.slug) {
    return refused;
  }
  return { ok: true, definition: next, message: redo ? "Redid the change." : "Undid the last change." };
}

// --- storage --------------------------------------------------------------------------------

const key = (slug: string) => `rustapex.undo.${slug}`;

function isSnapshot(value: unknown): value is Snapshot {
  if (typeof value !== "object" || value === null) return false;
  const s = value as Record<string, unknown>;
  return typeof s.checksum === "string" && typeof s.definition === "object" && s.definition !== null;
}

/** The history kept for `slug` in this tab; an unreadable entry reads as empty. */
export function load(storage: Pick<Storage, "getItem">, slug: string): History {
  try {
    const raw = storage.getItem(key(slug));
    if (!raw) return EMPTY;
    const value = JSON.parse(raw) as Record<string, unknown>;
    const stack = (v: unknown) => (Array.isArray(v) && v.every(isSnapshot) ? (v as Snapshot[]).slice(-LIMIT) : []);
    const pending = value.pending as History["pending"];
    return {
      undo: stack(value.undo),
      redo: stack(value.redo),
      ...(isSnapshot(value.last) ? { last: value.last } : {}),
      ...(pending && ["edit", "undo", "redo"].includes(pending.kind) && typeof pending.base === "string" ? { pending } : {}),
    };
  } catch {
    return EMPTY;
  }
}

/**
 * Keeps the history for `slug`. When the tab's storage is full the oldest snapshots are
 * dropped until it fits; without storage the history lasts until the page is left.
 */
export function store(storage: Pick<Storage, "setItem">, slug: string, history: History): History {
  let kept = history;
  for (;;) {
    try {
      storage.setItem(key(slug), JSON.stringify(kept));
      return kept;
    } catch {
      if (kept.undo.length === 0 && kept.redo.length === 0) return kept;
      kept = { ...kept, undo: kept.undo.slice(Math.ceil(kept.undo.length / 2)), redo: kept.redo.slice(Math.ceil(kept.redo.length / 2)) };
    }
  }
}
