import type { Region } from "@/lib/metadata.generated";
import type { ReportRows } from "@/lib/types";

/**
 * Chart geometry (schema 1.6, E06-011, ADR-0038). Pure functions from a region's rows to SVG
 * coordinates; the renderer draws them as React elements, so no markup from data is ever
 * written. Values that are not numbers count as 0.
 */

export type ChartOptions = NonNullable<Region["chart"]>;

export interface Series {
  column: string;
  values: number[];
}

export interface ChartData {
  labels: string[];
  series: Series[];
}

/** Drawing area of every chart, in SVG user units. */
export const WIDTH = 640;
export const HEIGHT = 280;
const PAD = { top: 16, right: 16, bottom: 48, left: 56 };

/** Number of a cell: numbers as they are, numeric text parsed, anything else 0. */
export function numberOf(value: string | number | boolean | null | undefined): number {
  if (typeof value === "number") return Number.isFinite(value) ? value : 0;
  if (typeof value === "string" && value.trim() !== "") {
    const n = Number(value);
    return Number.isFinite(n) ? n : 0;
  }
  return 0;
}

/** The labels and series of `chart` from `rows`; `undefined` when a column is missing. */
export function chartData(rows: ReportRows, chart: ChartOptions): ChartData | undefined {
  const index = (column: string) => rows.columns.indexOf(column);
  const label = index(chart.label_column);
  const values = chart.value_columns.map((column) => ({ column, at: index(column) }));
  if (label < 0 || values.some((v) => v.at < 0)) return undefined;
  const limit = chart.max_points ?? 50;
  const shown = rows.rows.slice(0, limit);
  return {
    labels: shown.map((row) => {
      const cell = row[label];
      return cell === null || cell === undefined ? "" : String(cell);
    }),
    series: values.map(({ column, at }) => ({ column, values: shown.map((row) => numberOf(row[at])) })),
  };
}

/** The value axis: from `min` to `max` (0 always included), with up to 5 round ticks. */
export function valueScale(data: ChartData): { min: number; max: number; ticks: number[]; y: (v: number) => number } {
  const all = data.series.flatMap((s) => s.values);
  let min = Math.min(0, ...all);
  let max = Math.max(0, ...all);
  if (min === max) max = min + 1;
  const raw = (max - min) / 4;
  const magnitude = 10 ** Math.floor(Math.log10(raw));
  const step = [1, 2, 2.5, 5, 10].map((m) => m * magnitude).find((s) => s >= raw) ?? raw;
  min = Math.floor(min / step) * step;
  max = Math.ceil(max / step) * step;
  const ticks: number[] = [];
  for (let t = min; t <= max + step / 2; t += step) ticks.push(Number(t.toPrecision(12)));
  const plot = HEIGHT - PAD.top - PAD.bottom;
  const y = (v: number) => PAD.top + plot - ((v - min) / (max - min)) * plot;
  return { min, max, ticks, y };
}

export interface Bar {
  series: number;
  point: number;
  x: number;
  y: number;
  width: number;
  height: number;
  value: number;
}

/** One bar per point and series, side by side within the point's band. */
export function bars(data: ChartData): { bars: Bar[]; bandX: (point: number) => number; band: number } {
  const n = Math.max(data.labels.length, 1);
  const band = (WIDTH - PAD.left - PAD.right) / n;
  const inner = band * 0.8;
  const width = inner / Math.max(data.series.length, 1);
  const scale = valueScale(data);
  const zero = scale.y(0);
  const out: Bar[] = [];
  data.series.forEach((s, si) => {
    s.values.forEach((value, pi) => {
      const top = scale.y(value);
      out.push({
        series: si,
        point: pi,
        x: PAD.left + pi * band + (band - inner) / 2 + si * width,
        y: Math.min(top, zero),
        width,
        height: Math.abs(zero - top),
        value,
      });
    });
  });
  return { bars: out, bandX: (point) => PAD.left + point * band + band / 2, band };
}

/** The polyline of each series, one point per label, centred in its band. */
export function lines(data: ChartData): { series: number; points: [number, number][] }[] {
  const n = Math.max(data.labels.length, 1);
  const band = (WIDTH - PAD.left - PAD.right) / n;
  const scale = valueScale(data);
  return data.series.map((s, si) => ({
    series: si,
    points: s.values.map((v, pi) => [PAD.left + pi * band + band / 2, scale.y(v)] as [number, number]),
  }));
}

export interface Slice {
  point: number;
  value: number;
  share: number;
  path: string;
}

/** Pie slices of the first series; points with a value of 0 or less are left out. */
export function slices(data: ChartData, cx = HEIGHT / 2, cy = HEIGHT / 2, r = HEIGHT / 2 - 8): Slice[] {
  const values = data.series[0]?.values ?? [];
  const total = values.reduce((sum, v) => sum + (v > 0 ? v : 0), 0);
  if (total <= 0) return [];
  let angle = -Math.PI / 2;
  const point = (a: number) => `${(cx + r * Math.cos(a)).toFixed(2)} ${(cy + r * Math.sin(a)).toFixed(2)}`;
  return values.flatMap((value, i) => {
    if (value <= 0) return [];
    const share = value / total;
    const start = angle;
    angle += share * 2 * Math.PI;
    // A whole circle is two half arcs: one arc from a point to itself draws nothing.
    const path =
      share >= 1
        ? `M ${point(start)} A ${r} ${r} 0 1 1 ${point(start + Math.PI)} A ${r} ${r} 0 1 1 ${point(start)} Z`
        : `M ${cx} ${cy} L ${point(start)} A ${r} ${r} 0 ${share > 0.5 ? 1 : 0} 1 ${point(angle)} Z`;
    return [{ point: i, value, share, path }];
  });
}

export const PLOT = { ...PAD, width: WIDTH, height: HEIGHT };
