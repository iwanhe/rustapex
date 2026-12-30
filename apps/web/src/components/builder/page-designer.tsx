"use client";

import Link from "next/link";
import {
  useActionState,
  useCallback,
  useEffect,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
  useSyncExternalStore,
  type DragEvent,
  type FormEvent,
  type ReactNode,
  type RefObject,
} from "react";

import { editDraftAction } from "@/app/builder/actions";
import {
  formatRef,
  PALETTE_CATEGORIES,
  type ComponentRef,
  type ComponentTree,
  type PaletteEntry,
  type Placement,
  type TreeNode,
} from "@/lib/builder/design";
import type { Definition } from "@/lib/builder/definition";
import { load, mark, observe, settle, store, target, type History, type MarkKind } from "@/lib/builder/history";
import type { InspectorTab } from "@/lib/builder/inspector";
import { IDLE } from "@/lib/builder/state";

import { ActionFeedback } from "./feedback";
import { InspectorPanel, type InspectorData } from "./inspector-panel";

export type PaletteOption = PaletteEntry & { placement: Placement };

interface Props {
  slug: string;
  pageId: string;
  /** Checksum of the version shown; edits are refused when it changed (412). */
  base: string;
  /** The version shown, kept for undo (E08-011). */
  definition: Definition;
  canWrite: boolean;
  /** The selected component (`item:amount`), if any. */
  selected?: string;
  palette: PaletteOption[];
  datasources: string[];
  tree: ComponentTree;
  /** The regions the selected item or button may be moved into (#130). */
  moveTargets?: { id: string; label: string }[];
  /** The canvas, rendered on the server by the runtime renderer. */
  canvas: ReactNode;
  /** The Designer URL of this page, without a selection. */
  designHref: string;
  /** Confirmation of the component just added (after the redirect that selects it). */
  notice?: string;
  /** The selected component's properties (E08-007). */
  inspector?: InspectorData;
}

const button = "rounded-md border border-slate-300 bg-white px-2 py-0.5 text-xs font-medium hover:bg-slate-100 disabled:cursor-not-allowed disabled:opacity-50";
const input =
  "block w-full rounded-md border border-slate-300 px-2 py-1 text-sm focus:border-orange-500 focus:outline-none focus:ring-1 focus:ring-orange-500";

function addName(entry: PaletteEntry): string {
  const label = entry.label.toLowerCase();
  if (entry.kind === "item") return `Add ${label} item`;
  if (entry.kind === "region" && entry.type !== "region") return `Add ${label} region`;
  return `Add ${label}`;
}

/**
 * The Page Designer (E08-004 … E08-006): the component palette and the component tree beside
 * the canvas. Selecting a component in the tree or on the canvas selects it in both (the
 * selection is the `?sel=` of the URL). Adding, moving and removing save the draft at once;
 * the server validates every save.
 */
export function PageDesigner(props: Props) {
  const { slug, pageId, base, definition, canWrite, selected, palette, datasources, tree, canvas, designHref, notice, inspector } =
    props;
  const moveTargets = props.moveTargets ?? [];
  const [state, action, pending] = useActionState(editDraftAction, IDLE);
  const undo = useUndo(slug, base, definition, canWrite, state.status === "error" ? state : undefined);
  const hrefFor = (ref: ComponentRef) => `${designHref}?sel=${encodeURIComponent(formatRef(ref))}`;
  const tabHref = (tab: InspectorTab) =>
    `${designHref}?sel=${encodeURIComponent(selected ?? "")}${tab === "general" ? "" : `&tab=${tab}`}`;
  // The inspector shows its own issues next to the fields they are about.
  const feedback = { ...state, issues: state.issues.filter((i) => i.kind !== "inspector") };

  const hidden = (op: string, ref?: string) => (
    <>
      <input type="hidden" name="slug" value={slug} />
      <input type="hidden" name="base" value={base} />
      <input type="hidden" name="op" value={op} />
      <input type="hidden" name="page_id" value={pageId} />
      {selected && <input type="hidden" name="sel" value={selected} />}
      {ref && <input type="hidden" name="ref" value={ref} />}
    </>
  );

  const dropForm = useRef<HTMLFormElement>(null);
  const dropHandlers = useCanvasDrop(canWrite, dropForm);
  const root = useRef<HTMLDivElement>(null);
  const shortcutForm = useRef<HTMLFormElement>(null);
  const [shortcutNote, setShortcutNote] = useState("");
  useShortcuts(canWrite && !pending, root, shortcutForm, undo.history, selected, setShortcutNote);

  return (
    <div ref={root} className="flex flex-col gap-4" onSubmitCapture={canWrite ? undo.onSubmit : undefined} {...dropHandlers}>
      {canWrite && (
        <>
          <UndoBar history={undo.history} pending={pending} action={action} hidden={hidden} note={shortcutNote} />
          <form ref={shortcutForm} action={action} hidden aria-hidden="true">
            <input type="hidden" name="slug" value={slug} />
            <input type="hidden" name="base" value={base} />
            <input type="hidden" name="page_id" value={pageId} />
            {/* Filled in by a keyboard shortcut. */}
            <input type="hidden" name="op" defaultValue="" />
            <input type="hidden" name="ref" defaultValue="" />
            <input type="hidden" name="history" defaultValue="" />
            <input type="hidden" name="definition" defaultValue="" />
          </form>
        </>
      )}
      {canWrite && (
        <form ref={dropForm} action={action} hidden aria-hidden="true">
          <input type="hidden" name="slug" value={slug} />
          <input type="hidden" name="base" value={base} />
          <input type="hidden" name="page_id" value={pageId} />
          {/* Filled in on drop. */}
          <input type="hidden" name="op" defaultValue="" />
          <input type="hidden" name="kind" defaultValue="" />
          <input type="hidden" name="type" defaultValue="" />
          <input type="hidden" name="sel" defaultValue="" />
          <input type="hidden" name="ref" defaultValue="" />
          <input type="hidden" name="target" defaultValue="" />
        </form>
      )}
      {state.status === "idle" && notice ? (
        <p role="status" className="rounded-md bg-emerald-50 px-3 py-2 text-sm text-emerald-900">
          {notice}
        </p>
      ) : (
        <ActionFeedback state={feedback} />
      )}
      <div className="grid items-start gap-6 lg:grid-cols-[16rem_minmax(0,1fr)] xl:grid-cols-[16rem_minmax(0,1fr)_19rem]">
        <div className="flex flex-col gap-6">
          {canWrite && (
            <Palette entries={palette} datasources={datasources} pending={pending} action={action} hidden={hidden} />
          )}
          <Tree
            tree={tree}
            moveTargets={moveTargets}
            selected={selected}
            hrefFor={hrefFor}
            canWrite={canWrite}
            pending={pending}
            action={action}
            hidden={hidden}
          />
        </div>
        <div className="min-w-0">{canvas}</div>
        <div className="lg:col-span-2 xl:col-span-1">
          <InspectorPanel
            data={inspector}
            canWrite={canWrite}
            tabHref={tabHref}
            state={state}
            pending={pending}
            action={action}
            hidden={hidden}
          />
        </div>
      </div>
    </div>
  );
}

// --- undo, redo and shortcuts (E08-011) ----------------------------------------------------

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
function useUndo(slug: string, base: string, definition: Definition, enabled: boolean, refused?: unknown) {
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

  const onSubmit = (e: FormEvent<HTMLDivElement>) => {
    if (!(e.target instanceof HTMLFormElement) || e.target.getAttribute("method")?.toLowerCase() === "get") return;
    const kind = (e.target.getAttribute("data-history") as MarkKind | null) ?? "edit";
    update((h) => mark(h, kind, base));
  };
  return { history, onSubmit };
}

/** True when keys typed at `target` belong to a field. */
function typing(target: EventTarget | null): boolean {
  if (!(target instanceof HTMLElement)) return false;
  return target.isContentEditable || ["INPUT", "TEXTAREA", "SELECT"].includes(target.tagName);
}

/**
 * Keyboard shortcuts of the Designer: Ctrl+Z (Cmd+Z on a Mac) undoes, Ctrl+Shift+Z or Ctrl+Y
 * redoes, Delete removes the selected component, Ctrl+D duplicates it and Ctrl+S saves the
 * inspector tab being edited. Every edit is saved at once, so Ctrl+S elsewhere only says so.
 * Inside a field only Ctrl+S applies, so the field keeps its own undo and Delete.
 */
function useShortcuts(
  enabled: boolean,
  root: RefObject<HTMLDivElement | null>,
  form: RefObject<HTMLFormElement | null>,
  history: History,
  selected: string | undefined,
  say: (note: string) => void,
) {
  // The listener is attached once and reads the latest state from a ref that is updated during
  // the commit (layout effect). Re-attaching it in a passive effect after every save left a
  // short gap after the page looked ready again in which a shortcut was lost.
  const latest = useRef({ enabled, history, selected, say });
  useLayoutEffect(() => {
    latest.current = { enabled, history, selected, say };
  });
  useEffect(() => {
    const submit = (fields: Record<string, string>, kind: MarkKind = "edit") => {
      const f = form.current;
      if (!f) return;
      for (const name of ["op", "ref", "history", "definition"]) {
        const input = f.elements.namedItem(name) as HTMLInputElement | null;
        if (input) input.value = fields[name] ?? "";
      }
      f.setAttribute("data-history", kind);
      f.requestSubmit();
    };
    const restore = (kind: "undo" | "redo") => {
      const { history, say } = latest.current;
      const definition = target(history, kind);
      if (!definition) return say(kind === "undo" ? "Nothing to undo." : "Nothing to redo.");
      submit({ op: "restore_definition", history: kind, definition: JSON.stringify(definition) }, kind);
    };
    const onKey = (e: KeyboardEvent) => {
      const { enabled, selected, say } = latest.current;
      // Shortcuts wait while an edit is being saved.
      if (!enabled || e.defaultPrevented || e.altKey) return;
      const mod = e.ctrlKey || e.metaKey;
      const key = e.key.toLowerCase();
      if (mod && key === "s") {
        e.preventDefault();
        const active = document.activeElement?.closest("form");
        const op = (active?.elements.namedItem("op") as HTMLInputElement | null)?.value;
        if (active && root.current?.contains(active) && op === "set_properties") active.requestSubmit();
        else say("All changes are saved.");
        return;
      }
      if (typing(e.target)) return;
      if (mod && key === "z") {
        e.preventDefault();
        restore(e.shiftKey ? "redo" : "undo");
      } else if (mod && key === "y") {
        e.preventDefault();
        restore("redo");
      } else if (mod && key === "d" && selected) {
        e.preventDefault();
        submit({ op: "duplicate_component", ref: selected });
      } else if (!mod && (key === "delete" || key === "backspace") && selected) {
        e.preventDefault();
        submit({ op: "remove_component", ref: selected });
      }
    };
    document.addEventListener("keydown", onKey);
    return () => document.removeEventListener("keydown", onKey);
  }, [root, form]);
}

function UndoBar({
  history,
  pending,
  action,
  hidden,
  note,
}: {
  history: History;
  pending: boolean;
  action: (form: FormData) => void;
  hidden: (op: string) => ReactNode;
  note: string;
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
      <span>Ctrl+Z undo · Ctrl+Shift+Z redo · Delete removes · Ctrl+D duplicates · Ctrl+S saves</span>
      <span role="status" className="text-slate-700">
        {note}
      </span>
    </div>
  );
}

// --- drag and drop (E08-008) -------------------------------------------------------------

type Payload = { kind: "palette"; entry: string } | { kind: "move"; ref: string; list: string; into: string[] };

const ZONE = "[data-drop-accepts]";

/**
 * Drag and drop between the palette and the canvas, among siblings on the canvas, and of
 * items and buttons into other regions (#130). The canvas frames say what they accept
 * (`data-drop-accepts`, worked out on the server by the same rules as the Add buttons), which
 * list they sit in (`data-drop-list`) and, for items and buttons, which regions they may move
 * into (`data-move-into`). A drop fills the hidden form and submits it as the matching
 * Designer edit, so the server saves and validates it like any other. The Add buttons, the
 * tree's Up and Down buttons and its Move to region form do the same from the keyboard.
 */
function useCanvasDrop(enabled: boolean, form: RefObject<HTMLFormElement | null>) {
  const payload = useRef<Payload | null>(null);
  const over = useRef<Element | null>(null);

  const accepts = (zone: Element, p: Payload) => {
    if (p.kind === "palette") return (zone.getAttribute("data-drop-accepts") ?? "").split(" ").includes(p.entry);
    const frame = zone.getAttribute("data-designer-frame") ?? "";
    if (frame === p.ref) return false;
    const list = zone.getAttribute("data-drop-list") ?? "";
    if (list === p.list) return true;
    // Into another region (#130): onto the region, or onto an item or button of the same kind in it.
    const kind = p.ref.slice(0, p.ref.indexOf(":"));
    if (frame.startsWith("region:")) return p.into.includes(frame.slice("region:".length));
    const [listKind, region] = list.split("@");
    return listKind === `${kind}s` && p.into.includes(region);
  };
  /** The innermost zone around `target` that takes the payload. */
  const zoneFor = (target: EventTarget | null): Element | null => {
    const p = payload.current;
    if (!p || !(target instanceof Element)) return null;
    for (let zone = target.closest(ZONE); zone; zone = zone.parentElement?.closest(ZONE) ?? null) {
      if (accepts(zone, p)) return zone;
    }
    return null;
  };
  const clear = () => {
    for (const el of document.querySelectorAll("[data-drop-zone],[data-drop-target]")) {
      el.removeAttribute("data-drop-zone");
      el.removeAttribute("data-drop-target");
    }
    over.current = null;
  };
  const submit = (fields: Record<string, string>) => {
    const f = form.current;
    if (!f) return;
    for (const name of ["op", "kind", "type", "sel", "ref", "target"]) {
      const input = f.elements.namedItem(name) as HTMLInputElement | null;
      if (input) input.value = fields[name] ?? "";
    }
    f.requestSubmit();
  };

  const handlers = {
    onDragStart: (e: DragEvent) => {
      if (!(e.target instanceof Element)) return;
      const row = e.target.closest("[data-palette-entry]");
      const frame = row ? null : e.target.closest("[data-designer-frame]");
      const list = frame?.getAttribute("data-drop-list");
      if (row) payload.current = { kind: "palette", entry: row.getAttribute("data-palette-entry") ?? "" };
      else if (frame && list) {
        const into = (frame.getAttribute("data-move-into") ?? "").split(" ").filter(Boolean);
        payload.current = { kind: "move", ref: frame.getAttribute("data-designer-frame") ?? "", list, into };
      }
      else return;
      e.dataTransfer.setData("text/plain", row?.textContent ?? payload.current.kind);
      e.dataTransfer.effectAllowed = row ? "copy" : "move";
      for (const zone of document.querySelectorAll(ZONE)) {
        if (accepts(zone, payload.current)) zone.setAttribute("data-drop-zone", "");
      }
    },
    onDragOver: (e: DragEvent) => {
      const zone = zoneFor(e.target);
      if (!zone) return;
      e.preventDefault();
      e.dataTransfer.dropEffect = payload.current?.kind === "palette" ? "copy" : "move";
      if (over.current !== zone) {
        over.current?.removeAttribute("data-drop-target");
        zone.setAttribute("data-drop-target", "");
        over.current = zone;
      }
    },
    onDrop: (e: DragEvent) => {
      const zone = zoneFor(e.target);
      const p = payload.current;
      clear();
      payload.current = null;
      if (!zone || !p) return;
      e.preventDefault();
      const frame = zone.getAttribute("data-designer-frame") ?? "";
      if (p.kind === "palette") {
        const [kind, type] = p.entry.split(":");
        submit({ op: "add_component", kind, type, sel: frame });
      } else {
        submit({ op: "move_component_to", ref: p.ref, target: frame });
      }
    },
    onDragEnd: () => {
      clear();
      payload.current = null;
    },
  };
  return enabled ? handlers : {};
}

// --- palette (E08-004) ------------------------------------------------------------------

function Palette({
  entries,
  datasources,
  pending,
  action,
  hidden,
}: {
  entries: PaletteOption[];
  datasources: string[];
  pending: boolean;
  action: (form: FormData) => void;
  hidden: (op: string) => ReactNode;
}) {
  return (
    <section aria-labelledby="palette-title" className="rounded-lg border border-slate-200 bg-white p-4 shadow-sm">
      <h2 id="palette-title" className="text-base font-semibold">
        Components
      </h2>
      <p className="mt-1 text-xs text-slate-500">New components go next to the selection.</p>
      {PALETTE_CATEGORIES.map((category) => {
        const list = entries.filter((e) => e.category === category);
        if (list.length === 0) return null;
        const headingId = `palette-${category.toLowerCase()}`;
        return (
          <div key={category} className="mt-4">
            <h3 id={headingId} className="text-xs font-semibold uppercase tracking-wide text-slate-500">
              {category}
            </h3>
            <ul aria-labelledby={headingId} className="mt-1 flex flex-col">
              {list.map((entry) => (
                <PaletteRow
                  key={`${entry.kind}:${entry.type}`}
                  entry={entry}
                  datasources={datasources}
                  pending={pending}
                  action={action}
                  hidden={hidden}
                />
              ))}
            </ul>
          </div>
        );
      })}
    </section>
  );
}

function PaletteRow({
  entry,
  datasources,
  pending,
  action,
  hidden,
}: {
  entry: PaletteOption;
  datasources: string[];
  pending: boolean;
  action: (form: FormData) => void;
  hidden: (op: string) => ReactNode;
}) {
  const reasonId = `palette-${entry.kind}-${entry.type}-reason`;
  const fields = (
    <>
      {hidden("add_component")}
      <input type="hidden" name="kind" value={entry.kind} />
      <input type="hidden" name="type" value={entry.type} />
    </>
  );
  const reason = !entry.placement.ok && (
    <p id={reasonId} className="text-xs text-slate-500">
      {entry.placement.reason}
    </p>
  );

  if (entry.needsSource && entry.placement.ok) {
    return (
      <li className="border-t border-slate-100 py-1.5 first:border-t-0">
        <details>
          <summary className="cursor-pointer text-sm">{entry.label}</summary>
          <form action={action} aria-label={addName(entry)} className="mt-2 flex flex-col gap-2 text-sm">
            {fields}
            <label className="flex flex-col gap-1">
              <span className="text-xs font-medium text-slate-700">Datasource</span>
              <select name="datasource" className={input} defaultValue={datasources[0]}>
                {datasources.map((d) => (
                  <option key={d} value={d}>
                    {d}
                  </option>
                ))}
              </select>
            </label>
            <label className="flex flex-col gap-1">
              <span className="text-xs font-medium text-slate-700">Table</span>
              <input name="table" required maxLength={63} pattern="[a-z_][a-z0-9_]*" className={`${input} font-mono`} />
            </label>
            <button type="submit" disabled={pending} className={`${button} self-start`}>
              Add
            </button>
          </form>
        </details>
      </li>
    );
  }

  return (
    <li
      className="flex items-start justify-between gap-2 border-t border-slate-100 py-1.5 first:border-t-0"
      // Data regions need a table chosen first, so they are added with the form only.
      draggable={!entry.needsSource}
      data-palette-entry={entry.needsSource ? undefined : `${entry.kind}:${entry.type}`}
      title={entry.needsSource ? undefined : "Drag onto the canvas, or use Add"}
    >
      <div className={entry.needsSource ? undefined : "cursor-grab"}>
        <span className="text-sm">{entry.label}</span>
        {reason}
      </div>
      <form action={action}>
        {fields}
        <button
          type="submit"
          disabled={pending || !entry.placement.ok}
          aria-label={addName(entry)}
          aria-describedby={entry.placement.ok ? undefined : reasonId}
          title={entry.placement.ok ? `Add ${entry.placement.into}` : undefined}
          className={button}
        >
          Add
        </button>
      </form>
    </li>
  );
}

// --- component tree (E08-006) -----------------------------------------------------------

interface TreeProps {
  tree: ComponentTree;
  moveTargets: { id: string; label: string }[];
  selected?: string;
  hrefFor: (ref: ComponentRef) => string;
  canWrite: boolean;
  pending: boolean;
  action: (form: FormData) => void;
  hidden: (op: string, ref?: string) => ReactNode;
}

function Tree(props: TreeProps) {
  const { tree } = props;
  const empty = tree.regions.length === 0 && tree.validations.length === 0 && tree.actions.length === 0;
  return (
    <nav aria-labelledby="tree-title" className="rounded-lg border border-slate-200 bg-white p-4 shadow-sm">
      <h2 id="tree-title" className="text-base font-semibold">
        Component tree
      </h2>
      {empty ? (
        <p className="mt-2 text-sm text-slate-500">This page has no components yet.</p>
      ) : (
        <>
          <TreeGroup title="Regions" nodes={tree.regions} {...props} />
          <TreeGroup title="Validations" nodes={tree.validations} {...props} />
          <TreeGroup title="Dynamic actions" nodes={tree.actions} {...props} />
        </>
      )}
    </nav>
  );
}

function TreeGroup({ title, nodes, ...props }: TreeProps & { title: string; nodes: TreeNode[] }) {
  if (nodes.length === 0) return null;
  const id = `tree-${title.toLowerCase().replace(/ /g, "-")}`;
  return (
    <div className="mt-3">
      <h3 id={id} className="text-xs font-semibold uppercase tracking-wide text-slate-500">
        {title}
      </h3>
      <ul aria-labelledby={id} className="mt-1 flex flex-col gap-0.5">
        {nodes.map((node) => (
          <TreeItem key={formatRef(node.ref)} node={node} {...props} />
        ))}
      </ul>
    </div>
  );
}

function TreeItem({ node, ...props }: TreeProps & { node: TreeNode }) {
  const { selected, hrefFor, canWrite, pending, action, hidden, moveTargets } = props;
  const ref = formatRef(node.ref);
  const moveId = `move-${ref.replace(/[^A-Za-z0-9_]/g, "-")}`;
  const isSelected = ref === selected;
  return (
    <li>
      <Link
        href={hrefFor(node.ref)}
        scroll={false}
        aria-current={isSelected ? "true" : undefined}
        className={`block rounded px-2 py-1 text-sm ${isSelected ? "bg-orange-50 font-medium text-orange-900 ring-1 ring-orange-300" : "hover:bg-slate-100"}`}
      >
        {node.label}{" "}
        <span className="text-xs font-normal text-slate-500">{node.detail}</span>
      </Link>
      {isSelected && canWrite && (
        <div className="ml-2 mt-1 flex flex-wrap items-center gap-1">
          <form action={action}>
            {hidden("move_component_up", ref)}
            <button type="submit" disabled={pending || node.index === 0} className={button} aria-label={`Move ${node.label} up`}>
              ↑ Up
            </button>
          </form>
          <form action={action}>
            {hidden("move_component_down", ref)}
            <button
              type="submit"
              disabled={pending || node.index === node.siblings - 1}
              className={button}
              aria-label={`Move ${node.label} down`}
            >
              ↓ Down
            </button>
          </form>
          <form action={action}>
            {hidden("duplicate_component", ref)}
            <button
              type="submit"
              disabled={pending}
              className={button}
              aria-label={`Duplicate ${node.label}`}
              aria-keyshortcuts="Control+D Meta+D"
            >
              Duplicate
            </button>
          </form>
          {moveTargets.length > 0 && (
            <form action={action} aria-label={`Move ${node.label} to another region`} className="flex items-center gap-1">
              {hidden("move_component_into", ref)}
              <label htmlFor={moveId} className="sr-only">
                Region to move {node.label} to
              </label>
              <select id={moveId} name="region" disabled={pending} className="rounded-md border border-slate-300 px-1 py-0.5 text-xs">
                {moveTargets.map((t) => (
                  <option key={t.id} value={t.id}>
                    {t.label}
                  </option>
                ))}
              </select>
              <button type="submit" disabled={pending} className={button}>
                Move to region
              </button>
            </form>
          )}
          <details className="text-xs">
            <summary className={`${button} cursor-pointer list-none text-rose-700`}>Remove…</summary>
            <form action={action} aria-label={`Remove ${node.label}`} className="mt-1 flex items-center gap-2">
              {hidden("remove_component", ref)}
              <span className="text-slate-600">{node.children.length > 0 ? "Removes everything in it." : "Removes it from the draft."}</span>
              <button type="submit" disabled={pending} className={`${button} text-rose-700`} aria-keyshortcuts="Delete">
                Remove {node.label}
              </button>
            </form>
          </details>
        </div>
      )}
      {node.children.length > 0 && (
        <ul className="ml-3 mt-0.5 flex flex-col gap-0.5 border-l border-slate-200 pl-2">
          {node.children.map((child) => (
            <TreeItem key={formatRef(child.ref)} node={child} {...props} />
          ))}
        </ul>
      )}
    </li>
  );
}
