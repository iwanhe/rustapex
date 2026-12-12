import { readFileSync } from "node:fs";
import { resolve } from "node:path";

import { describe, expect, it } from "vitest";

import {
  browserSteps,
  conditionHolds,
  evaluateActions,
  hiddenByAction,
  itemEnabled,
  itemShown,
  regionShown,
  revealableItems,
  type Condition,
  type Json,
  type Phase,
} from "./dynamic-actions";
import type { Item, Page, Region } from "./metadata.generated";

interface Cases {
  conditions: { operator: Condition["operator"]; value?: Json; input: Json; holds: boolean }[];
  pages: {
    name: string;
    page: string;
    phase: Phase;
    values: Record<string, Json>;
    expect: { values: Record<string, Json>; shown?: Record<string, boolean>; enabled?: Record<string, boolean> };
  }[];
  page_definitions: Record<string, Page>;
}

// The cases the Rust evaluator passes too (ADR-0021).
const CASES = JSON.parse(
  readFileSync(resolve(__dirname, "../../../../schema/metadata/v1/dynamic-actions.cases.json"), "utf8"),
) as Cases;

function items(regions: Region[]): Item[] {
  return regions.flatMap((r) => [...(r.items ?? []), ...items(r.regions ?? [])]);
}

describe("shared dynamic action cases", () => {
  it.each(CASES.conditions.map((c) => [`${c.operator} ${JSON.stringify(c.value)} on ${JSON.stringify(c.input)}`, c] as const))(
    "condition %s",
    (_, c) => {
      expect(conditionHolds({ operator: c.operator, value: c.value as Condition["value"] }, c.input)).toBe(c.holds);
    },
  );

  it.each(CASES.pages.map((c) => [c.name, c] as const))("%s", (_, c) => {
    const page = CASES.page_definitions[c.page];
    const { effects, values } = evaluateActions(page, c.values, c.phase);
    expect(values).toEqual(c.expect.values);
    const all = items(page.regions ?? []);
    for (const [target, shown] of Object.entries(c.expect.shown ?? {})) {
      const item = all.find((i) => i.name === target);
      expect(item ? itemShown(page, effects, item) : regionShown(effects, target), `shown ${target}`).toBe(shown);
    }
    for (const [target, enabled] of Object.entries(c.expect.enabled ?? {})) {
      expect(itemEnabled(effects, target), `enabled ${target}`).toBe(enabled);
    }
  });
});

describe("dynamic actions in the browser", () => {
  const purchase = CASES.page_definitions.purchase;

  it("finds the items an action may reveal", () => {
    expect([...revealableItems(purchase)]).toEqual(["finance_approval"]);
  });

  it("only skips validation of items an action hides", () => {
    const page = CASES.page_definitions.chain;
    const receipt = items(page.regions ?? []).find((i) => i.name === "receipt")!;
    const hidden = evaluateActions(page, { kind: "TRAVEL", category: null, receipt: null }).effects;
    expect(hiddenByAction(page, hidden, receipt)).toBe(true);
    const shown = evaluateActions(page, { kind: "OFFICE", category: null, receipt: null }).effects;
    expect(hiddenByAction(page, shown, receipt)).toBe(false);
  });

  it("lists the browser steps of the actions that fire, never state steps", () => {
    expect(browserSteps(purchase, "change", "amount", { amount: "20000000" })).toEqual([
      { type: "alert", value: "Needs finance approval." },
    ]);
    expect(browserSteps(purchase, "change", "amount", { amount: "1" })).toEqual([]);
    expect(browserSteps(purchase, "change", "notes", { amount: "20000000" })).toEqual([]);
    expect(browserSteps(purchase, "click", "notes", {})).toEqual([]);
  });
});
