import { describe, expect, it } from "vitest";

import { isEmail, validate, type ClientRule } from "./validation";

const rule = (r: Partial<ClientRule> & Pick<ClientRule, "type">): ClientRule => ({
  id: r.type,
  item: "P1_V",
  message: `${r.type} failed`,
  ...r,
});

const check = (r: ClientRule, value: string | number | boolean | null) => validate([r], { P1_V: value }).P1_V;

describe("validate", () => {
  it("required fails on empty values and unticked checkboxes", () => {
    const r = rule({ type: "required" });
    for (const empty of [null, "", "   ", false]) expect(check(r, empty)).toBe("required failed");
    for (const filled of ["x", 0, true]) expect(check(r, filled)).toBeUndefined();
  });

  it("other rules skip empty values", () => {
    expect(check(rule({ type: "min_length", value: "3" }), "")).toBeUndefined();
    expect(check(rule({ type: "email" }), null)).toBeUndefined();
  });

  it("checks lengths in characters at the boundary", () => {
    expect(check(rule({ type: "min_length", value: "3" }), "ab")).toBeDefined();
    expect(check(rule({ type: "min_length", value: "3" }), "日本語")).toBeUndefined();
    expect(check(rule({ type: "max_length", value: "3" }), "abc")).toBeUndefined();
    expect(check(rule({ type: "max_length", value: "3" }), "abcd")).toBeDefined();
  });

  it("compares numbers strictly and ranges inclusively", () => {
    const gt = rule({ type: "greater_than", value: "0" });
    expect(check(gt, "0")).toBeDefined();
    expect(check(gt, "0.01")).toBeUndefined();
    expect(check(rule({ type: "less_than", value: "10" }), "10")).toBeDefined();
    const range = rule({ type: "range", min: "1", max: "10" });
    expect(check(range, "1")).toBeUndefined();
    expect(check(range, "10")).toBeUndefined();
    expect(check(range, "10.5")).toBeDefined();
    expect(check(range, "0.99")).toBeDefined();
  });

  it("compares dates when the parameter is a date", () => {
    const after = rule({ type: "greater_than", value: "2026-01-01" });
    expect(check(after, "2026-01-01")).toBeDefined();
    expect(check(after, "2026-01-02")).toBeUndefined();
    // Not comparable in the browser (not a date): left to the server.
    expect(check(after, "soon")).toBeUndefined();
  });

  it("matches patterns against the whole value", () => {
    const p = rule({ type: "pattern", pattern: "[A-Z]{2}-[0-9]+" });
    expect(check(p, "PR-1")).toBeUndefined();
    expect(check(p, "xPR-1")).toBeDefined();
    expect(check(p, "PR-1x")).toBeDefined();
    expect(check(rule({ type: "pattern", pattern: "a|b" }), "ab")).toBeDefined();
  });

  it("reports the first failing rule per item", () => {
    const errors = validate(
      [rule({ type: "min_length", value: "5", message: "first" }), rule({ type: "pattern", pattern: "\\d+", message: "second" })],
      { P1_V: "ab" },
    );
    expect(errors).toEqual({ P1_V: "first" });
  });
});

describe("isEmail", () => {
  it("accepts plain addresses and rejects the rest", () => {
    for (const ok of ["a@example.com", "first.last+tag@sub.example.co.id"]) expect(isEmail(ok)).toBe(true);
    for (const bad of ["", "plain", "@example.com", "a@", "a@example", "a b@example.com", "a..b@example.com", "a@example.c"]) {
      expect(isEmail(bad)).toBe(false);
    }
  });
});
