import { describe, expect, it } from "vitest";

import { isNumberMask, maskSeparators, parseMaskedNumber, separatorsFor } from "./format-mask";

describe("number masks", () => {
  it("recognises number masks", () => {
    expect(isNumberMask("999G999G990D00")).toBe(true);
    expect(isNumberMask("FM9,990.00")).toBe(true);
    expect(isNumberMask("DD-MON-YYYY")).toBe(false);
    expect(isNumberMask(undefined)).toBe(false);
  });

  it("takes separators from the locale for G and D only", () => {
    expect(separatorsFor("id-ID")).toEqual({ group: ".", decimal: "," });
    expect(separatorsFor("en-US")).toEqual({ group: ",", decimal: "." });
    expect(separatorsFor(undefined)).toEqual({ group: ",", decimal: "." });
    expect(maskSeparators("9,990.00", "id-ID")).toEqual({ group: ",", decimal: "." });
  });

  it("reads masked input as canonical decimal text", () => {
    expect(parseMaskedNumber("999G999G990D00", "1.234.567,50", "id-ID")).toBe("1234567.50");
    expect(parseMaskedNumber("999G999G990D00", "1,234,567.50", "en")).toBe("1234567.50");
    expect(parseMaskedNumber("999G990", "-12", "id-ID")).toBe("-12");
    expect(parseMaskedNumber("999G990D00", "1,5x", "id-ID")).toBeNull();
    expect(parseMaskedNumber("999G990D00", "1,2,3", "id-ID")).toBeNull();
    expect(parseMaskedNumber("999G990D00", "", "id-ID")).toBeNull();
  });
});
