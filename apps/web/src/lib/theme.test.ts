import { describe, expect, it } from "vitest";

import type { Theme } from "@/lib/metadata.generated";
import { isColor, themeStyle } from "@/lib/theme";

const ocean: Theme = {
  id: "ocean",
  name: "Ocean",
  colors: {
    primary: "#0B5394",
    on_primary: "#ffffff",
    background: "#f4f8fb",
    surface: "#ffffff",
    text: "#10202f",
    muted: "#4a5a6a",
    border: "#c7d3de",
    danger: "#b3261e",
  },
  font: "serif",
  radius: "large",
};

describe("themeStyle", () => {
  it("is undefined for the built-in look", () => {
    expect(themeStyle(undefined)).toBeUndefined();
    expect(themeStyle(null)).toBeUndefined();
  });

  it("maps every token to its custom properties", () => {
    const style = themeStyle(ocean) as Record<string, string>;
    expect(style["--app-primary"]).toBe("#0b5394");
    expect(style["--app-on-primary"]).toBe("#ffffff");
    expect(style["--color-white"]).toBe("#ffffff");
    expect(style["--color-slate-50"]).toBe("#f4f8fb");
    expect(style["--color-slate-300"]).toBe("#c7d3de");
    expect(style["--color-slate-500"]).toBe("#4a5a6a");
    expect(style["--color-slate-900"]).toBe("#10202f");
    expect(style["--app-danger"]).toBe("#b3261e");
    expect(style.fontFamily).toContain("Georgia");
    expect(style["--radius-md"]).toBe("0.625rem");
    expect(style.backgroundColor).toBe("#f4f8fb");
    expect(style.color).toBe("#10202f");
  });

  it("drops values that are not colours and tokens it does not know", () => {
    const hostile = {
      ...ocean,
      colors: { ...ocean.colors, primary: "#000000; background: url(https://x)", danger: "red" },
      font: "Comic Sans; color: red",
      radius: "9px",
      css: "body { display: none }",
    } as unknown as Theme;
    const style = themeStyle(hostile) as Record<string, string>;
    expect(style["--app-primary"]).toBeUndefined();
    expect(style["--app-danger"]).toBeUndefined();
    expect(style.fontFamily).toBeUndefined();
    expect(style["--radius-md"]).toBeUndefined();
    expect(Object.values(style).every((v) => !v.includes(";") && !v.includes("url("))).toBe(true);
    expect(Object.keys(style)).not.toContain("css");
  });

  it("accepts only #rrggbb", () => {
    expect(isColor("#0b5394")).toBe(true);
    for (const bad of ["#fff", "0b5394", "#0b5394ff", "rgb(0,0,0)", "", null, 1]) expect(isColor(bad)).toBe(false);
  });
});
