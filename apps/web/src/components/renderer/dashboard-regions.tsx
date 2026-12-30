import Link from "next/link";
import type { ReactNode } from "react";

import { PLOT, bars, chartData, lines, slices, valueScale, type ChartData } from "@/lib/charts";
import { formatMaskedNumber } from "@/lib/format-mask";
import type { Region } from "@/lib/metadata.generated";
import { humanize } from "@/lib/naming";
import { cellText, reportHref, type ParamPairs, type ReportQuery } from "@/lib/report-view";
import type { ReportRows } from "@/lib/types";

/**
 * Dashboard regions (schema 1.6, E06-011/E06-014, ADR-0038): charts, KPIs and cards drawn
 * from rows the page loaded like a report's. Everything is React elements and text nodes:
 * labels and values from data are never read as markup, and SVG is built from numbers only.
 */

/** What a dashboard region shows: its rows, or why they are missing. */
export interface DisplayView {
  rows?: ReportRows;
  error?: string;
  query?: ReportQuery;
  params?: ParamPairs;
}

// Literal class names so Tailwind can see them at build time.
const SERIES_FILL = ["fill-primary", "fill-amber-500", "fill-emerald-600", "fill-violet-600", "fill-sky-500"];
const SERIES_STROKE = ["stroke-primary", "stroke-amber-500", "stroke-emerald-600", "stroke-violet-600", "stroke-sky-500"];
const SERIES_SWATCH = ["bg-primary", "bg-amber-500", "bg-emerald-600", "bg-violet-600", "bg-sky-500"];
const SLICE_FILL = [...SERIES_FILL, "fill-rose-400", "fill-teal-500", "fill-slate-400"];
const SLICE_SWATCH = [...SERIES_SWATCH, "bg-rose-400", "bg-teal-500", "bg-slate-400"];

function Shell({ region, children }: { region: Region; children: ReactNode }) {
  return (
    <section
      aria-labelledby={region.title ? `${region.id}-title` : undefined}
      aria-label={region.title ? undefined : humanize(region.id)}
      data-region-id={region.id}
      data-region-type={region.type}
      className="rounded-lg border border-slate-200 bg-white p-5 shadow-sm"
    >
      {region.title && (
        <h2 id={`${region.id}-title`} className="mb-3 text-base font-semibold text-slate-900">
          {region.title}
        </h2>
      )}
      {children}
    </section>
  );
}

function Problem({ view }: { view: DisplayView | undefined }) {
  if (!view) return <p className="text-sm text-slate-500">No data loaded.</p>;
  return (
    <p role="alert" className="text-sm text-rose-700">
      {view.error ?? "The rows could not be loaded."}
    </p>
  );
}

function tick(value: number): string {
  return Math.abs(value) >= 1000 ? value.toLocaleString("en", { notation: "compact" }) : String(value);
}

/** The chart's rows as a table, for screen readers and anyone who wants the figures. */
function DataTable({ data, caption }: { data: ChartData; caption: string }) {
  return (
    <table className="sr-only">
      <caption>{caption}</caption>
      <thead>
        <tr>
          <th scope="col">Label</th>
          {data.series.map((s) => (
            <th key={s.column} scope="col">
              {humanize(s.column)}
            </th>
          ))}
        </tr>
      </thead>
      <tbody>
        {data.labels.map((label, i) => (
          <tr key={i}>
            <th scope="row">{label}</th>
            {data.series.map((s) => (
              <td key={s.column}>{s.values[i]}</td>
            ))}
          </tr>
        ))}
      </tbody>
    </table>
  );
}

function Legend({ names, swatches }: { names: string[]; swatches: string[] }) {
  return (
    <ul className="mt-2 flex flex-wrap gap-x-4 gap-y-1 text-xs text-slate-600" aria-hidden="true">
      {names.map((name, i) => (
        <li key={i} className="flex items-center gap-1.5">
          <span className={`inline-block h-2.5 w-2.5 rounded-sm ${swatches[i % swatches.length]}`} />
          {name}
        </li>
      ))}
    </ul>
  );
}

function Axes({ data }: { data: ChartData }) {
  const scale = valueScale(data);
  return (
    <g className="text-[11px]">
      {scale.ticks.map((t) => (
        <g key={t}>
          <line
            x1={PLOT.left}
            x2={PLOT.width - PLOT.right}
            y1={scale.y(t)}
            y2={scale.y(t)}
            className={t === 0 ? "stroke-slate-400" : "stroke-slate-200"}
          />
          <text x={PLOT.left - 8} y={scale.y(t)} dy="0.32em" textAnchor="end" className="fill-slate-500">
            {tick(t)}
          </text>
        </g>
      ))}
    </g>
  );
}

function XLabels({ data, at }: { data: ChartData; at: (i: number) => number }) {
  // Long axes keep every n-th label so they stay legible.
  const every = Math.ceil(data.labels.length / 12);
  return (
    <g className="text-[11px]">
      {data.labels.map((label, i) =>
        i % every === 0 ? (
          <text key={i} x={at(i)} y={PLOT.height - PLOT.bottom + 18} textAnchor="middle" className="fill-slate-600">
            {label.length > 14 ? `${label.slice(0, 13)}…` : label}
          </text>
        ) : null,
      )}
    </g>
  );
}

export function ChartRegion({ region, view }: { region: Region; view: DisplayView | undefined }) {
  const chart = region.chart;
  const name = region.title ?? humanize(region.id);
  const data = chart && view?.rows ? chartData(view.rows, chart) : undefined;
  if (!chart || !view?.rows || view.error !== undefined) {
    return (
      <Shell region={region}>
        <Problem view={view} />
      </Shell>
    );
  }
  if (!data) {
    return (
      <Shell region={region}>
        <p role="alert" className="text-sm text-rose-700">
          The chart&apos;s columns are not in the rows.
        </p>
      </Shell>
    );
  }
  if (data.labels.length === 0) {
    return (
      <Shell region={region}>
        <p className="text-sm text-slate-500">No rows found.</p>
      </Shell>
    );
  }
  const titleId = `${region.id}-chart-title`;
  const summary = `${humanize(chart.type)} chart of ${data.series.map((s) => humanize(s.column)).join(", ")} by ${humanize(chart.label_column)}, ${data.labels.length} points.`;
  let body: ReactNode;
  let legend: ReactNode;
  if (chart.type === "pie") {
    const pie = slices(data);
    body = (
      <svg viewBox={`0 0 ${PLOT.height} ${PLOT.height}`} className="mx-auto h-56 w-56" role="img" aria-labelledby={titleId}>
        <title id={titleId}>{summary}</title>
        {pie.map((s) => (
          <path key={s.point} d={s.path} className={`${SLICE_FILL[s.point % SLICE_FILL.length]} stroke-white`} strokeWidth={1.5}>
            <title>{`${data.labels[s.point]}: ${s.value} (${Math.round(s.share * 100)}%)`}</title>
          </path>
        ))}
      </svg>
    );
    legend = <Legend names={data.labels} swatches={SLICE_SWATCH} />;
  } else {
    const drawn = bars(data);
    body = (
      <svg viewBox={`0 0 ${PLOT.width} ${PLOT.height}`} className="h-auto w-full" role="img" aria-labelledby={titleId}>
        <title id={titleId}>{summary}</title>
        <Axes data={data} />
        {chart.type === "bar"
          ? drawn.bars.map((b) => (
              <rect key={`${b.series}-${b.point}`} x={b.x} y={b.y} width={Math.max(b.width - 2, 1)} height={b.height} rx={2} className={SERIES_FILL[b.series % SERIES_FILL.length]}>
                <title>{`${data.labels[b.point]} · ${humanize(data.series[b.series].column)}: ${b.value}`}</title>
              </rect>
            ))
          : lines(data).map((l) => (
              <g key={l.series}>
                <polyline
                  points={l.points.map(([x, y]) => `${x.toFixed(2)},${y.toFixed(2)}`).join(" ")}
                  fill="none"
                  strokeWidth={2}
                  className={SERIES_STROKE[l.series % SERIES_STROKE.length]}
                />
                {l.points.map(([x, y], i) => (
                  <circle key={i} cx={x} cy={y} r={3} className={SERIES_FILL[l.series % SERIES_FILL.length]}>
                    <title>{`${data.labels[i]} · ${humanize(data.series[l.series].column)}: ${data.series[l.series].values[i]}`}</title>
                  </circle>
                ))}
              </g>
            ))}
        <XLabels data={data} at={drawn.bandX} />
      </svg>
    );
    legend = data.series.length > 1 ? <Legend names={data.series.map((s) => humanize(s.column))} swatches={SERIES_SWATCH} /> : null;
  }
  return (
    <Shell region={region}>
      <figure data-chart-type={chart.type}>
        {body}
        {legend}
        <DataTable data={data} caption={name} />
      </figure>
    </Shell>
  );
}

export function KpiRegion({ region, view, locale }: { region: Region; view: DisplayView | undefined; locale?: string | null }) {
  const kpi = region.kpi;
  const rows = view?.rows;
  if (!kpi || !rows || view?.error !== undefined) {
    return (
      <Shell region={region}>
        <Problem view={view} />
      </Shell>
    );
  }
  const row = rows.rows[0];
  const at = (column: string | undefined) => (column ? rows.columns.indexOf(column) : -1);
  const value = row && at(kpi.value_column) >= 0 ? row[at(kpi.value_column)] : null;
  const caption = row && at(kpi.caption_column) >= 0 ? row[at(kpi.caption_column)] : null;
  const shown =
    value === null || value === undefined
      ? cellText(null)
      : kpi.format_mask && (typeof value === "number" || typeof value === "string")
        ? formatMaskedNumber(kpi.format_mask, value, locale)
        : cellText(value);
  return (
    <Shell region={region}>
      <p className="text-3xl font-semibold tracking-tight text-slate-900" data-kpi-value>
        {shown}
      </p>
      {caption !== null && caption !== undefined && <p className="mt-1 text-sm text-slate-500">{cellText(caption)}</p>}
    </Shell>
  );
}

export function CardsRegion({ region, view, base }: { region: Region; view: DisplayView | undefined; base: string }) {
  const cards = region.cards;
  const rows = view?.rows;
  if (!cards || !rows || view?.error !== undefined) {
    return (
      <Shell region={region}>
        <Problem view={view} />
      </Shell>
    );
  }
  const at = (column: string) => rows.columns.indexOf(column);
  type Row = ReportRows["rows"][number];
  const raw = (row: Row, column: string | undefined) => (column && at(column) >= 0 ? row[at(column)] : null);
  const text = (row: Row, column: string | undefined) => cellText(raw(row, column));
  const present = (row: Row, column: string | undefined) => {
    const v = raw(row, column);
    return v !== null && v !== undefined && v !== "";
  };
  const href = (page: number) => reportHref(base, view?.params ?? [], region.id, view?.query ?? {}, { page });
  const name = region.title ?? humanize(region.id);
  return (
    <Shell region={region}>
      {rows.rows.length === 0 ? (
        <p className="text-sm text-slate-500">No rows found.</p>
      ) : (
        <ul className="grid gap-3 sm:grid-cols-2 lg:grid-cols-3">
          {rows.rows.map((row, i) => (
            <li key={i} className="flex flex-col gap-1 rounded-md border border-slate-200 bg-white p-4">
              <div className="flex items-start justify-between gap-2">
                <h3 className="font-medium text-slate-900">{text(row, cards.title_column)}</h3>
                {present(row, cards.badge_column) && (
                  <span className="rounded-full bg-slate-100 px-2 py-0.5 text-xs font-medium text-slate-700">
                    {text(row, cards.badge_column)}
                  </span>
                )}
              </div>
              {cards.body_column && <p className="text-sm text-slate-700">{text(row, cards.body_column)}</p>}
              {(cards.meta_columns ?? []).length > 0 && (
                <dl className="mt-1 flex flex-wrap gap-x-4 gap-y-1 text-xs text-slate-500">
                  {(cards.meta_columns ?? []).map((column) => (
                    <div key={column} className="flex gap-1">
                      <dt>{humanize(column)}:</dt>
                      <dd>{text(row, column)}</dd>
                    </div>
                  ))}
                </dl>
              )}
            </li>
          ))}
        </ul>
      )}
      {(rows.page > 1 || rows.has_more) && (
        <nav aria-label={`${name} pages`} className="mt-3 flex justify-end gap-2 text-sm">
          {rows.page > 1 && (
            <Link href={href(rows.page - 1)} rel="prev" className="rounded-md border border-slate-300 px-3 py-1 hover:bg-slate-50">
              Previous
            </Link>
          )}
          {rows.has_more && (
            <Link href={href(rows.page + 1)} rel="next" className="rounded-md border border-slate-300 px-3 py-1 hover:bg-slate-50">
              Next
            </Link>
          )}
        </nav>
      )}
    </Shell>
  );
}
