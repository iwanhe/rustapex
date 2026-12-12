import { describe, expect, it } from "vitest";

import { dependents, parentValues } from "./cascade";

const parents = {
  P10_COST_CENTER: ["P10_DEPARTMENT"],
  P10_PROJECT: ["P10_COST_CENTER", "P10_YEAR"],
  P10_OWNER: ["P10_DEPARTMENT"],
};

describe("cascading lists", () => {
  it("finds every list below a changed item, nearest first", () => {
    expect(dependents(parents, "P10_DEPARTMENT")).toEqual(["P10_COST_CENTER", "P10_OWNER", "P10_PROJECT"]);
    expect(dependents(parents, "P10_YEAR")).toEqual(["P10_PROJECT"]);
    expect(dependents(parents, "P10_PROJECT")).toEqual([]);
  });

  it("stops at a circle instead of looping", () => {
    expect(dependents({ P10_A: ["P10_B"], P10_B: ["P10_A"] }, "P10_A")).toEqual(["P10_B"]);
  });

  it("passes each parent's value as text, empty for none", () => {
    expect(parentValues(parents, "P10_PROJECT", { P10_COST_CENTER: 7, P10_YEAR: null })).toEqual({
      P10_COST_CENTER: "7",
      P10_YEAR: "",
    });
    expect(parentValues(parents, "P10_DEPARTMENT", {})).toEqual({});
  });
});
