"use client";

import Link from "next/link";
import { useActionState, useRef, type DragEvent, type ReactNode, type RefObject } from "react";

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
  canWrite: boolean;
  /** The selected component (`item:amount`), if any. */
  selected?: string;
  palette: PaletteOption[];
  datasources: string[];
  tree: ComponentTree;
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
  const { slug, pageId, base, canWrite, selected, palette, datasources, tree, canvas, designHref, notice, inspector } = props;
  const [state, action, pending] = useActionState(editDraftAction, IDLE);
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

  return (
    <div className="flex flex-col gap-4" {...dropHandlers}>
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

// --- drag and drop (E08-008) -------------------------------------------------------------

type Payload = { kind: "palette"; entry: string } | { kind: "move"; ref: string; list: string };

const ZONE = "[data-drop-accepts]";

/**
 * Drag and drop between the palette and the canvas, and among siblings on the canvas. The
 * canvas frames say what they accept (`data-drop-accepts`, worked out on the server by the
 * same rules as the Add buttons) and which list they sit in (`data-drop-list`). A drop fills
 * the hidden form and submits it as the matching Designer edit, so the server saves and
 * validates it like any other. The Add buttons and the tree's Up and Down buttons do the
 * same from the keyboard.
 */
function useCanvasDrop(enabled: boolean, form: RefObject<HTMLFormElement | null>) {
  const payload = useRef<Payload | null>(null);
  const over = useRef<Element | null>(null);

  const accepts = (zone: Element, p: Payload) => {
    if (p.kind === "palette") return (zone.getAttribute("data-drop-accepts") ?? "").split(" ").includes(p.entry);
    return zone.getAttribute("data-drop-list") === p.list && zone.getAttribute("data-designer-frame") !== p.ref;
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
      else if (frame && list) payload.current = { kind: "move", ref: frame.getAttribute("data-designer-frame") ?? "", list };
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
  const { selected, hrefFor, canWrite, pending, action, hidden } = props;
  const ref = formatRef(node.ref);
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
          <details className="text-xs">
            <summary className={`${button} cursor-pointer list-none text-rose-700`}>Remove…</summary>
            <form action={action} aria-label={`Remove ${node.label}`} className="mt-1 flex items-center gap-2">
              {hidden("remove_component", ref)}
              <span className="text-slate-600">{node.children.length > 0 ? "Removes everything in it." : "Removes it from the draft."}</span>
              <button type="submit" disabled={pending} className={`${button} text-rose-700`}>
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
