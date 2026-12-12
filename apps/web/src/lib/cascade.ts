import type { ItemValues } from "./types";

/**
 * Cascading lists of values (#122, ADR-0022). `parents` maps an item (qualified name) to the
 * items its list depends on that the viewer can change, as `GET …/page/state` sends it in
 * `lov_parents`.
 */
export type LovParents = Record<string, string[]>;

/**
 * Items whose list depends on `changed`, directly or through another list, nearest first.
 * When `changed` changes, each of them loses its value and reloads its list.
 */
export function dependents(parents: LovParents, changed: string): string[] {
  const out: string[] = [];
  const queue = [changed];
  while (queue.length > 0) {
    const current = queue.shift() as string;
    for (const [child, of] of Object.entries(parents)) {
      if (of.includes(current) && child !== changed && !out.includes(child)) {
        out.push(child);
        queue.push(child);
      }
    }
  }
  return out;
}

/** The values of `item`'s parents, as the list endpoint takes them (`""` for no value). */
export function parentValues(parents: LovParents, item: string, values: ItemValues): Record<string, string> {
  return Object.fromEntries(
    (parents[item] ?? []).map((parent) => {
      const value = values[parent];
      return [parent, value === null || value === undefined ? "" : String(value)];
    }),
  );
}
