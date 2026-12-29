/**
 * Dynamic actions in the browser (E04-006, ADR-0021).
 *
 * The same state-based rules as the server's evaluator (`crates/rustapex-metadata/src/
 * actions.rs`); both pass the cases in `schema/metadata/v1/dynamic-actions.cases.json`. An
 * action's condition is tested on the current value of its target item, and each state step
 * follows it: `show`/`hide` and `enable`/`disable` while it holds or not, `set_value` while it
 * holds. `change` and `load` actions decide what the page shows; `submit` and `before_save`
 * actions only set values on the server; `click` actions and the `alert`, `navigate`,
 * `refresh` and `submit` steps run here only and change no state.
 *
 * Only allowlisted operations exist: nothing in the metadata is evaluated as code.
 */

import { isNumberMask, parseMaskedNumber } from "./format-mask";
import type { DynamicAction, Item, Page, Region } from "./metadata.generated";
import { qualifiedName } from "./naming";

export type ActionStep = DynamicAction["execute"][number];
export type Json = string | number | boolean | null;
export type Condition = NonNullable<DynamicAction["condition"]>;
export type Phase = "display" | "submit";

export interface Effects {
  /** Items and regions an action shows (`true`) or hides (`false`). */
  shown: Map<string, boolean>;
  /** Items an action enables or disables. */
  enabled: Map<string, boolean>;
  /** Items whose value an action holds, and that value. */
  set: Map<string, Json>;
}

const runs = (phase: Phase, event: DynamicAction["event"]): boolean =>
  event === "change" || event === "load" || (phase === "submit" && (event === "submit" || event === "before_save"));

/** Runs the page's actions for `phase` over `values` (item name → canonical value). */
export function evaluateActions(page: Page, values: Record<string, Json>, phase: Phase = "display"): { effects: Effects; values: Record<string, Json> } {
  const out: Record<string, Json> = { ...values };
  const effects: Effects = { shown: new Map(), enabled: new Map(), set: new Map() };
  for (const action of page.actions ?? []) {
    if (!runs(phase, action.event)) continue;
    const holds = action.condition ? conditionHolds(action.condition, action.target ? out[action.target] : null) : true;
    for (const step of action.execute) {
      const target = step.target;
      if (!target) continue;
      switch (step.type) {
        case "show":
          effects.shown.set(target, holds);
          break;
        case "hide":
          effects.shown.set(target, !holds);
          break;
        case "enable":
          effects.enabled.set(target, holds);
          break;
        case "disable":
          effects.enabled.set(target, !holds);
          break;
        case "set_value":
          if (holds) {
            const value = step.value ?? null;
            out[target] = value;
            effects.set.set(target, value);
          }
          break;
        default:
          break;
      }
    }
  }
  return { effects, values: out };
}

const isBlank = (v: Json | undefined): boolean => v === null || v === undefined || (typeof v === "string" && v.trim() === "");

const PLAIN_NUMBER = /^[+-]?(\d+(\.\d*)?|\.\d+)$/;

function asNumber(v: Json): number | null {
  if (typeof v === "number") return v;
  if (typeof v === "string" && PLAIN_NUMBER.test(v.trim())) return Number(v.trim());
  return null;
}

const asText = (v: Json): string => (typeof v === "string" ? v : String(v));

/** Code point order, as the server compares text. */
function compareText(a: string, b: string): number {
  const x = Array.from(a, (c) => c.codePointAt(0) ?? 0);
  const y = Array.from(b, (c) => c.codePointAt(0) ?? 0);
  for (let i = 0; i < Math.min(x.length, y.length); i++) {
    if (x[i] !== y[i]) return x[i] < y[i] ? -1 : 1;
  }
  return Math.sign(x.length - y.length);
}

function compare(value: Json | undefined, operand: Json | undefined): number | null {
  if (isBlank(value) || isBlank(operand)) return null;
  const a = asNumber(value as Json);
  const b = asNumber(operand as Json);
  if (a !== null && b !== null) return Math.sign(a - b);
  return compareText(asText(value as Json), asText(operand as Json));
}

/** Whether `condition` holds for an item's canonical value (see the module comment). */
export function conditionHolds(condition: Condition, value: Json | undefined): boolean {
  const operand = (condition.value ?? null) as Json;
  switch (condition.operator) {
    case "is_null":
      return isBlank(value);
    case "is_not_null":
      return !isBlank(value);
    case "equals":
      return compare(value, operand) === 0;
    case "not_equals":
      return compare(value, operand) !== 0;
    case "greater_than":
      return compare(value, operand) === 1;
    case "less_than":
      return compare(value, operand) === -1;
    default:
      return false;
  }
}

/** Ids of the regions around the item named `item`, outermost first. */
export function enclosingRegions(page: Page, item: string): string[] {
  const walk = (regions: Region[], path: string[]): string[] | null => {
    for (const region of regions) {
      const here = [...path, region.id];
      if ((region.items ?? []).some((i) => i.name === item)) return here;
      const found = walk(region.regions ?? [], here);
      if (found) return found;
    }
    return null;
  };
  return walk(page.regions ?? [], []) ?? [];
}

export const regionShown = (effects: Effects, region: string): boolean => effects.shown.get(region) ?? true;

/** Whether `item` is shown: its own state and every region around it. */
export function itemShown(page: Page, effects: Effects, item: Item): boolean {
  const own = effects.shown.get(item.name) ?? item.hidden !== true;
  return own && enclosingRegions(page, item.name).every((r) => regionShown(effects, r));
}

/** Whether an action hides the item or a region around it (validations skip it). */
export function hiddenByAction(page: Page, effects: Effects, item: Item): boolean {
  return effects.shown.get(item.name) === false || enclosingRegions(page, item.name).some((r) => effects.shown.get(r) === false);
}

/** Whether the user may change `item` now: not disabled and not held by a `set_value`. */
export const itemEnabled = (effects: Effects, item: string): boolean => (effects.enabled.get(item) ?? true) && !effects.set.has(item);

/** Items a `show` or `hide` of a `change`/`load` action may reveal although the metadata hides them. */
export function revealableItems(page: Page): Set<string> {
  const out = new Set<string>();
  for (const action of page.actions ?? []) {
    if (action.event !== "change" && action.event !== "load") continue;
    for (const step of action.execute) {
      if ((step.type === "show" || step.type === "hide") && step.target) out.add(step.target);
    }
  }
  return out;
}

/** The browser-only steps (`alert`, `navigate`, `refresh`, `submit`) of the actions that fire. */
export type BrowserStep = Extract<ActionStep["type"], "alert" | "navigate" | "refresh" | "submit">;

/**
 * Browser-only steps of the `event` actions bound to `target` (or, for `load`, of every load
 * action) whose condition holds for `values`, in page order.
 */
export function browserSteps(page: Page, event: "change" | "click" | "load", target: string | null, values: Record<string, Json>): ActionStep[] {
  const steps: ActionStep[] = [];
  for (const action of page.actions ?? []) {
    if (action.event !== event) continue;
    if (event !== "load" && action.target !== target) continue;
    if (action.condition && !conditionHolds(action.condition, action.target ? values[action.target] : null)) continue;
    for (const step of action.execute) {
      if (step.type === "alert" || step.type === "navigate" || step.type === "refresh" || step.type === "submit") steps.push(step);
    }
  }
  return steps;
}

/** Every item of the page, in page order. */
export function pageItems(page: Page): Item[] {
  // An editable grid's items are its columns, bound per row: not page items (E06-010).
  const walk = (regions: Region[]): Item[] =>
    regions.flatMap((r) => [...(r.type === "editable_grid" ? [] : (r.items ?? [])), ...walk(r.regions ?? [])]);
  return walk(page.regions ?? []);
}

/**
 * Item name → canonical value, from the form's values by qualified name: masked numbers are
 * read back to decimals (text that does not parse stays as typed, as the server does).
 */
export function namedValues(page: Page, values: Record<string, Json | undefined>, locale: string | null): Record<string, Json> {
  const out: Record<string, Json> = {};
  for (const item of pageItems(page)) {
    const qualified = qualifiedName(page, item);
    if (!(qualified in values)) continue;
    const value = values[qualified] ?? null;
    out[item.name] =
      typeof value === "string" && value.trim() !== "" && isNumberMask(item.format_mask)
        ? (parseMaskedNumber(item.format_mask, value, locale) ?? value)
        : value;
  }
  return out;
}
