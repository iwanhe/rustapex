import { describe, expect, it } from "vitest";

import { bars, chartData, lines, numberOf, slices, valueScale, type ChartOptions } from "@/lib/charts";
import type { ReportRows } from "@/lib/types";

const rows: ReportRows = {
  columns: ["status", "requests", "total"],
  rows: [
    ["OPEN", 2, "200.00"],
    ["APPROVED", 1, "500.00"],
    [null, "x", null],
  ],
  page: 1,
  page_size: 50,
  has_more: false,
};

const bar: ChartOptions = { type: "bar", label_column: "status", value_columns: ["requests", "total"] };

describe("chartData", () => {
  it("reads labels and numeric series; text that is not a number counts as 0", () => {
    expect(chartData(rows, bar)).toEqual({
      labels: ["OPEN", "APPROVED", ""],
      series: [
        { column: "requests", values: [2, 1, 0] },
        { column: "total", values: [200, 500, 0] },
      ],
    });
  });

  it("keeps the first max_points rows", () => {
    expect(chartData(rows, { ...bar, max_points: 1 })?.labels).toEqual(["OPEN"]);
  });

  it("is undefined when the rows lack a column", () => {
    expect(chartData(rows, { ...bar, label_column: "department" })).toBeUndefined();
    expect(chartData(rows, { ...bar, value_columns: ["amount"] })).toBeUndefined();
  });

  it("parses numbers defensively", () => {
    expect(numberOf("12.5")).toBe(12.5);
    expect(numberOf(Infinity)).toBe(0);
    expect(numberOf(true)).toBe(0);
    expect(numberOf(" ")).toBe(0);
  });
});

describe("geometry", () => {
  const data = chartData(rows, bar)!;

  it("scales from 0 to a round maximum", () => {
    const scale = valueScale(data);
    expect(scale.min).toBe(0);
    expect(scale.max).toBe(600);
    expect(scale.ticks).toEqual([0, 200, 400, 600]);
    expect(scale.y(0)).toBeGreaterThan(scale.y(500));
  });

  it("includes negative values below the zero line", () => {
    const scale = valueScale({ labels: ["a", "b"], series: [{ column: "v", values: [-30, 70] }] });
    expect(scale.min).toBeLessThan(0);
    expect(scale.ticks).toContain(0);
  });

  it("draws one bar per point and series, none taller than the plot", () => {
    const { bars: drawn } = bars(data);
    expect(drawn).toHaveLength(6);
    expect(drawn.every((b) => b.height >= 0 && b.y >= 0)).toBe(true);
    const tallest = drawn.reduce((a, b) => (b.height > a.height ? b : a));
    expect(tallest.value).toBe(500);
  });

  it("draws a point per label for each line", () => {
    expect(lines(data).map((l) => l.points.length)).toEqual([3, 3]);
  });

  it("slices the first series and skips empty points", () => {
    const pie = slices({ labels: ["a", "b", "c"], series: [{ column: "v", values: [1, 3, 0] }] });
    expect(pie.map((s) => [s.point, s.share])).toEqual([
      [0, 0.25],
      [1, 0.75],
    ]);
    expect(pie[1].path).toContain(" 1 1 ");
    const whole = slices({ labels: ["a"], series: [{ column: "v", values: [5] }] });
    expect(whole).toHaveLength(1);
    expect(whole[0].path.match(/A /g)).toHaveLength(2);
    expect(slices({ labels: ["a"], series: [{ column: "v", values: [0] }] })).toEqual([]);
  });
});
