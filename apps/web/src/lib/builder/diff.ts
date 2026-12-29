/**
 * Differences between two revisions of an application (E08-013).
 *
 * `diffDefinitions` compares the canonical documents object by object: pages by id, regions,
 * validations and dynamic actions by id within their page, items and buttons by name within
 * their page, datasources by name, row policies by id. Each object is compared without its children, so a changed
 * label shows on the item and not on the region and page around it. `diffLines` compares the
 * YAML exports line by line (Myers' algorithm) for the text view.
 */

import type { Definition } from "./definition";

export type ChangeKind = "added" | "changed" | "removed";
export type DiffObject =
  "application" | "navigation" | "datasource" | "page" | "region" | "item" | "button" | "validation" | "action" | "row_policy";

export interface Change {
  kind: ChangeKind;
  object: DiffObject;
  /** The object's id or name. */
  id: string;
  /** Where it is: the page (and region) it belongs to; empty for application-level objects. */
  where: string;
  /** The changed properties, for `changed` (`position` when only its place among siblings moved). */
  fields: string[];
}

interface Entry {
  object: DiffObject;
  id: string;
  where: string;
  value: Record<string, unknown>;
  /** The list it sits in, for objects whose order matters (pages, regions, items, ...). */
  list?: string;
}

type Json = Record<string, unknown>;

function without(value: unknown, ...keys: string[]): Json {
  const copy: Json = { ...(value as Json) };
  for (const key of keys) delete copy[key];
  return copy;
}

/** Every object of the definition, keyed by kind and identity, without its children. */
function entries(definition: Definition): Map<string, Entry> {
  const out = new Map<string, Entry>();
  const put = (key: string, entry: Entry) => out.set(key, entry);
  const app = definition.application as unknown as Json;
  put("application", {
    object: "application",
    id: String(app.slug ?? ""),
    where: "",
    value: without(app, "navigation"),
  });
  if (app.navigation !== undefined) {
    put("navigation", {
      object: "navigation",
      id: "menu",
      where: "",
      value: app.navigation as Json,
    });
  }
  for (const [name, datasource] of Object.entries(definition.datasources ?? {})) {
    put(`datasource:${name}`, {
      object: "datasource",
      id: name,
      where: "",
      value: datasource as unknown as Json,
    });
  }
  for (const policy of definition.row_policies ?? []) {
    put(`row_policy:${policy.id}`, {
      object: "row_policy",
      id: policy.id,
      where: "",
      value: policy as unknown as Json,
    });
  }
  definition.pages.forEach((page) => {
    const pageWhere = `page ${page.id}`;
    put(`page:${page.id}`, {
      object: "page",
      id: page.id,
      where: "",
      value: without(page, "regions", "validations", "actions"),
      list: "pages",
    });
    const walk = (regions: unknown[] | undefined, parent: string) => {
      (regions ?? []).forEach((r) => {
        const region = r as Json;
        const id = String(region.id);
        const where = parent === "" ? pageWhere : `${pageWhere}, region ${parent}`;
        put(`region:${page.id}/${id}`, {
          object: "region",
          id,
          where,
          value: { ...without(region, "items", "buttons", "regions"), parent },
          list: `regions@${page.id}/${parent}`,
        });
        ((region.items as Json[] | undefined) ?? []).forEach((item) => {
          put(`item:${page.id}/${String(item.name)}`, {
            object: "item",
            id: String(item.name),
            where: `${pageWhere}, region ${id}`,
            value: { ...item, parent: id },
            list: `items@${page.id}/${id}`,
          });
        });
        ((region.buttons as Json[] | undefined) ?? []).forEach((button) => {
          put(`button:${page.id}/${String(button.name)}`, {
            object: "button",
            id: String(button.name),
            where: `${pageWhere}, region ${id}`,
            value: { ...button, parent: id },
            list: `buttons@${page.id}/${id}`,
          });
        });
        walk(region.regions as unknown[] | undefined, id);
      });
    };
    walk(page.regions as unknown[] | undefined, "");
    (page.validations ?? []).forEach((v) => {
      put(`validation:${page.id}/${v.id}`, {
        object: "validation",
        id: v.id,
        where: pageWhere,
        value: v as unknown as Json,
        list: `validations@${page.id}`,
      });
    });
    (page.actions ?? []).forEach((a) => {
      put(`action:${page.id}/${a.id}`, {
        object: "action",
        id: a.id,
        where: pageWhere,
        value: a as unknown as Json,
        list: `actions@${page.id}`,
      });
    });
  });
  return out;
}

/** JSON with sorted keys, so two equal objects compare equal whatever their key order. */
function canonical(value: unknown): string {
  if (Array.isArray(value)) return `[${value.map(canonical).join(",")}]`;
  if (value !== null && typeof value === "object") {
    const keys = Object.keys(value as Json).sort();
    return `{${keys.map((k) => `${JSON.stringify(k)}:${canonical((value as Json)[k])}`).join(",")}}`;
  }
  return JSON.stringify(value) ?? "null";
}

function changedFields(before: Json, after: Json): string[] {
  const keys = [...new Set([...Object.keys(before), ...Object.keys(after)])];
  const fields = keys.filter((k) => canonical(before[k]) !== canonical(after[k])).sort();
  // A move to another parent reads as "moved", not as a changed parent.
  return fields.includes("parent") ? ["moved", ...fields.filter((f) => f !== "parent")] : fields;
}

/**
 * Keys of objects whose place among the siblings they share with the other version changed.
 * Adding or removing a sibling alone moves nobody.
 */
function reordered(before: Map<string, Entry>, after: Map<string, Entry>): Set<string> {
  const lists = (map: Map<string, Entry>, other: Map<string, Entry>) => {
    const out = new Map<string, string[]>();
    for (const [key, entry] of map) {
      const peer = other.get(key);
      if (!entry.list || !peer || peer.list !== entry.list) continue;
      out.set(entry.list, [...(out.get(entry.list) ?? []), key]);
    }
    return out;
  };
  const was = lists(before, after);
  const now = lists(after, before);
  const moved = new Set<string>();
  for (const [list, keys] of now) {
    const old = was.get(list) ?? [];
    keys.forEach((key, i) => {
      if (old[i] !== key) moved.add(key);
    });
  }
  return moved;
}

/**
 * The objects added, changed or removed from `from` to `to`, in the order of `to` with removed
 * objects after the rest. Two identical documents give an empty list.
 */
export function diffDefinitions(from: Definition, to: Definition): Change[] {
  const before = entries(from);
  const after = entries(to);
  const moved = reordered(before, after);
  const changes: Change[] = [];
  for (const [key, entry] of after) {
    const old = before.get(key);
    if (!old) {
      changes.push({
        kind: "added",
        object: entry.object,
        id: entry.id,
        where: entry.where,
        fields: [],
      });
      continue;
    }
    const fields = changedFields(old.value, entry.value);
    if (moved.has(key) && !fields.includes("moved")) fields.push("position");
    if (fields.length > 0)
      changes.push({
        kind: "changed",
        object: entry.object,
        id: entry.id,
        where: entry.where,
        fields,
      });
  }
  for (const [key, entry] of before) {
    if (!after.has(key))
      changes.push({
        kind: "removed",
        object: entry.object,
        id: entry.id,
        where: entry.where,
        fields: [],
      });
  }
  return changes;
}

/** Counts per kind of change, for a one-line summary. */
export function summarize(changes: Change[]): Record<ChangeKind, number> {
  const counts: Record<ChangeKind, number> = {
    added: 0,
    changed: 0,
    removed: 0,
  };
  for (const c of changes) counts[c.kind] += 1;
  return counts;
}

export type LineOp = {
  op: "same" | "add" | "remove";
  text: string;
  oldLine?: number;
  newLine?: number;
};

/** Line diff of two texts (Myers' O(ND) algorithm), as a list of kept, added and removed lines. */
export function diffLines(oldText: string, newText: string): LineOp[] {
  const a = splitLines(oldText);
  const b = splitLines(newText);
  const n = a.length;
  const m = b.length;
  const max = n + m;
  const offset = max;
  const v = new Array<number>(2 * max + 2).fill(0);
  const trace: number[][] = [];
  outer: for (let d = 0; d <= max; d++) {
    trace.push(v.slice());
    for (let k = -d; k <= d; k += 2) {
      let x =
        k === -d || (k !== d && v[offset + k - 1] < v[offset + k + 1]) ? v[offset + k + 1] : v[offset + k - 1] + 1;
      let y = x - k;
      while (x < n && y < m && a[x] === b[y]) {
        x++;
        y++;
      }
      v[offset + k] = x;
      if (x >= n && y >= m) {
        trace.push(v.slice());
        break outer;
      }
    }
  }
  // Walk back through the trace to recover the edit script.
  const ops: LineOp[] = [];
  let x = n;
  let y = m;
  for (let d = trace.length - 2; d >= 0 && (x > 0 || y > 0); d--) {
    const vd = trace[d];
    const k = x - y;
    const prevK = k === -d || (k !== d && vd[offset + k - 1] < vd[offset + k + 1]) ? k + 1 : k - 1;
    const prevX = d === 0 ? 0 : vd[offset + prevK];
    const prevY = prevX - prevK;
    while (x > prevX && y > prevY) {
      ops.push({ op: "same", text: a[x - 1], oldLine: x, newLine: y });
      x--;
      y--;
    }
    if (d === 0) break;
    if (x === prevX) {
      ops.push({ op: "add", text: b[y - 1], newLine: y });
      y--;
    } else {
      ops.push({ op: "remove", text: a[x - 1], oldLine: x });
      x--;
    }
  }
  while (x > 0 && y > 0) {
    ops.push({ op: "same", text: a[x - 1], oldLine: x, newLine: y });
    x--;
    y--;
  }
  return ops.reverse();
}

function splitLines(text: string): string[] {
  if (text === "") return [];
  const lines = text.split("\n");
  if (lines[lines.length - 1] === "") lines.pop();
  return lines;
}

export interface Hunk {
  oldStart: number;
  newStart: number;
  lines: LineOp[];
}

/** Groups a line diff into hunks with `context` unchanged lines around each change. */
export function hunks(ops: LineOp[], context = 3): Hunk[] {
  const out: Hunk[] = [];
  const changed = ops.map((o, i) => (o.op === "same" ? -1 : i)).filter((i) => i >= 0);
  if (changed.length === 0) return out;
  let start = Math.max(0, changed[0] - context);
  let end = Math.min(ops.length, changed[0] + context + 1);
  const flush = () => {
    const lines = ops.slice(start, end);
    const first = lines[0];
    out.push({
      oldStart: first.oldLine ?? lineBefore(ops, start, "oldLine") + 1,
      newStart: first.newLine ?? lineBefore(ops, start, "newLine") + 1,
      lines,
    });
  };
  for (const i of changed.slice(1)) {
    if (i - context <= end) {
      end = Math.min(ops.length, i + context + 1);
    } else {
      flush();
      start = Math.max(0, i - context);
      end = Math.min(ops.length, i + context + 1);
    }
  }
  flush();
  return out;
}

function lineBefore(ops: LineOp[], index: number, key: "oldLine" | "newLine"): number {
  for (let i = index - 1; i >= 0; i--) {
    const line = ops[i][key];
    if (line !== undefined) return line;
  }
  return 0;
}
