import Link from "next/link";
import { Fragment, type ReactNode } from "react";

import type { Button, Item, Page, Region } from "@/lib/metadata.generated";
import { humanize, qualifiedName, runtimeHref } from "@/lib/naming";
import {
  FILTER_LABELS,
  FILTER_OPS,
  MAX_FILTERS,
  ariaSort,
  cellText,
  nextSort,
  otherPairs,
  queryPairs,
  reportHref,
  resetHref,
  settingsOf,
  type ParamPairs,
  type ReportQuery,
} from "@/lib/report-view";
import { declaredColumns } from "@/lib/sources";
import type { ReportRows } from "@/lib/types";
import type { HistoryView } from "@/lib/workflow-history";

import { namedValues } from "@/lib/dynamic-actions";

import { CardsRegion, ChartRegion, KpiRegion } from "./dashboard-regions";
import { EditableGrid, type GridView } from "./editable-grid";
import { EditableForm, type FormBinding } from "./form-region";
import { ModalLayout, TabsLayout } from "./layout-regions";
import { ActionRegion, PageActions } from "./page-actions";
import { ReportSettingsControls, type ReportSettingsActions } from "./report-settings";
import { WorkflowHistoryRegion } from "./workflow-history-region";

export { runtimeHref };

/**
 * Metadata-driven page renderer.
 *
 * Every region type maps to a component from a fixed allowlist (`componentRegistry`).
 * Metadata can only select and configure these components — it can never inject markup or
 * script: all text is rendered as React text nodes, which are always HTML-escaped.
 */

export interface RenderContext {
  /** Application slug, used to build runtime links. */
  appSlug: string;
  appName: string;
  /** All pages known to the shell, for resolving `navigate` targets by page id. */
  pagePaths: Record<string, string>;
  page: Page;
  /** Page state of the page's form region, when the page is bound (E04-007). */
  form?: FormBinding;
  /** Rows of the page's report, chart, KPI and cards regions, by region id (E06-009). */
  reports?: Record<string, ReportView>;
  /** The application's locale, for number masks of KPI figures (schema 1.6). */
  locale?: string | null;
  /** Saving interactive report settings (E06-013): the runtime, for signed-in users only. */
  reportSettings?: ReportSettingsActions;
  /** The open record's approval trail, by workflow history region id (E09-007). */
  histories?: Record<string, HistoryView>;
  /** Rows of the page's editable grids, by region id (E06-010). */
  grids?: Record<string, GridView>;
  /** Page Designer only (E08-005); the runtime never sets it. */
  designer?: DesignerHooks;
  /**
   * Builder preview only (E08-009): where a link to a page path goes, so the preview's links
   * stay in the preview. The runtime links to `runtimeHref`.
   */
  href?: (path: string) => string;
}

/** The URL of a page path of the application: the runtime's, or the preview's. */
function pageHref(ctx: RenderContext, path: string): string {
  return ctx.href ? ctx.href(path) : runtimeHref(ctx.appSlug, path);
}

/**
 * Designer chrome around the runtime's own output (E08-005): the canvas wraps every region,
 * item and button it renders, and changes nothing inside, so the canvas shows exactly what the
 * runtime shows.
 */
export interface DesignerHooks {
  frame(ref: { kind: "region" | "item" | "button"; id: string }, label: string, node: ReactNode): ReactNode;
}

/** One report region's rows and URL state, loaded by the page before rendering. */
export interface ReportView {
  query: ReportQuery;
  /** The page's search parameters, kept by the report's links. */
  params: ParamPairs;
  /** The query is the user's saved settings (E06-013). */
  saved?: boolean;
  /** Why the report shows something other than what was asked for. */
  notice?: string;
  rows?: ReportRows;
  /** Why the rows could not be loaded. */
  error?: string;
}

type RegionComponent = (props: { region: Region; ctx: RenderContext }) => ReactNode;

export const componentRegistry: Record<Region["type"], RegionComponent> = {
  container: ContainerRegion,
  region: StaticRegion,
  alert: AlertRegion,
  breadcrumb: BreadcrumbRegion,
  form: FormRegion,
  report: ReportRegion,
  interactive_report: ReportRegion,
  workflow_history: HistoryRegion,
  editable_grid: GridRegion,
  chart: ({ region, ctx }) => <ChartRegion region={region} view={ctx.reports?.[region.id]} />,
  kpi: ({ region, ctx }) => <KpiRegion region={region} view={ctx.reports?.[region.id]} locale={ctx.locale} />,
  cards: ({ region, ctx }) => (
    <CardsRegion region={region} view={ctx.reports?.[region.id]} base={pageHref(ctx, ctx.page.path)} />
  ),
  tabs: TabsRegion,
  modal: ModalRegion,
};

/** Whether the page's dynamic actions run (E04-006): the runtime only, not the designer or preview. */
function runsActions(ctx: RenderContext): boolean {
  return (ctx.page.actions ?? []).length > 0 && !ctx.designer && !ctx.href;
}

export function PageRenderer({ ctx }: { ctx: RenderContext }) {
  const article = <PageArticle ctx={ctx} />;
  if (!runsActions(ctx)) return article;
  return (
    <PageActions
      page={ctx.page}
      appSlug={ctx.appSlug}
      pagePaths={ctx.pagePaths}
      initial={ctx.form ? namedValues(ctx.page, ctx.form.items, ctx.form.locale) : {}}
    >
      {article}
    </PageActions>
  );
}

function PageArticle({ ctx }: { ctx: RenderContext }) {
  const { page } = ctx;
  const columns = columnCount(page);
  const regions = page.regions ?? [];
  return (
    <article aria-labelledby="page-title" data-page-id={page.id}>
      <h1 id="page-title" className="mb-6 text-2xl font-semibold tracking-tight text-slate-900">
        {page.name}
      </h1>
      {regions.length === 0 ? (
        <p className="text-sm text-slate-500">This page has no regions yet.</p>
      ) : (
        <div
          className={gridClasses[columns] ?? gridClasses[1]}
          data-layout={page.layout?.type ?? "single_column"}
        >
          {regions.map((region) => (
            <div key={region.id} className={columnClass(region, columns)}>
              <RegionRenderer region={region} ctx={ctx} />
            </div>
          ))}
        </div>
      )}
    </article>
  );
}

export function RegionRenderer({ region, ctx }: { region: Region; ctx: RenderContext }) {
  const Component = componentRegistry[region.type] ?? UnsupportedRegion;
  const node = <Component region={region} ctx={ctx} />;
  if (ctx.designer) return ctx.designer.frame({ kind: "region", id: region.id }, region.title ?? humanize(region.id), node);
  if (!runsActions(ctx)) return node;
  const clickable = (ctx.page.actions ?? []).some((a) => a.event === "click" && a.target === region.id);
  return (
    <ActionRegion id={region.id} clickable={clickable}>
      {node}
    </ActionRegion>
  );
}

function columnCount(page: Page): number {
  switch (page.layout?.type) {
    case "two_column":
      return 2;
    case "three_column":
      return 3;
    default:
      return 1;
  }
}

// Literal class names so Tailwind can see them at build time.
const gridClasses: Record<number, string> = {
  1: "flex flex-col gap-6",
  2: "grid gap-6 md:grid-cols-2",
  3: "grid gap-6 md:grid-cols-3",
};
const columnStartClasses: Record<number, string> = {
  1: "md:col-start-1",
  2: "md:col-start-2",
  3: "md:col-start-3",
};

function columnClass(region: Region, columns: number): string {
  if (columns === 1 || !region.column) return "";
  return columnStartClasses[Math.min(region.column, columns)] ?? "";
}

// --- components ------------------------------------------------------------------------

function Panel({ region, children }: { region: Region; children?: ReactNode }) {
  return (
    <section
      aria-labelledby={region.title ? `${region.id}-title` : undefined}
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

function ContainerRegion({ region, ctx }: { region: Region; ctx: RenderContext }) {
  return (
    <div data-region-id={region.id} data-region-type="container" className="flex flex-col gap-4">
      {region.title && <h2 className="text-lg font-semibold text-slate-900">{region.title}</h2>}
      {(region.regions ?? []).map((child) => (
        <RegionRenderer key={child.id} region={child} ctx={ctx} />
      ))}
      <Buttons region={region} ctx={ctx} />
    </div>
  );
}

/** Child regions, one tab each, labelled by their titles (schema 1.6, E06-014). */
function TabsRegion({ region, ctx }: { region: Region; ctx: RenderContext }) {
  const panels = (region.regions ?? []).map((child) => ({
    id: child.id,
    label: child.title ?? humanize(child.id),
    node: <RegionRenderer region={child} ctx={ctx} />,
  }));
  if (panels.length === 0) return null;
  return <TabsLayout id={region.id} label={region.title ?? humanize(region.id)} panels={panels} />;
}

/**
 * Child regions in a dialog behind a button (schema 1.6, E06-014). The Page Designer shows the
 * children in place, so they can be selected and edited.
 */
function ModalRegion({ region, ctx }: { region: Region; ctx: RenderContext }) {
  const title = region.title ?? humanize(region.id);
  const children = (region.regions ?? []).map((child) => <RegionRenderer key={child.id} region={child} ctx={ctx} />);
  if (ctx.designer) {
    return (
      <Panel region={region}>
        <div className="flex flex-col gap-4">{children}</div>
      </Panel>
    );
  }
  return (
    <ModalLayout id={region.id} title={title} openLabel={region.modal?.open_label ?? title}>
      {children}
    </ModalLayout>
  );
}

function StaticRegion({ region, ctx }: { region: Region; ctx: RenderContext }) {
  // A region with items is a filter form for the page's query reports (#123).
  if ((region.items ?? []).length > 0) return <FormRegion region={region} ctx={ctx} />;
  return (
    <Panel region={region}>
      {region.text && <p className="whitespace-pre-line leading-relaxed text-slate-700">{region.text}</p>}
      <Buttons region={region} ctx={ctx} />
    </Panel>
  );
}

const alertStyles: Record<NonNullable<Region["variant"]>, string> = {
  info: "border-sky-200 bg-sky-50 text-sky-900",
  success: "border-emerald-200 bg-emerald-50 text-emerald-900",
  warning: "border-amber-200 bg-amber-50 text-amber-900",
  danger: "border-rose-200 bg-rose-50 text-rose-900",
};

function AlertRegion({ region, ctx }: { region: Region; ctx: RenderContext }) {
  const variant = region.variant ?? "info";
  return (
    <div
      role={variant === "danger" || variant === "warning" ? "alert" : "status"}
      data-region-id={region.id}
      data-region-type="alert"
      className={`rounded-lg border px-4 py-3 text-sm ${alertStyles[variant]}`}
    >
      {region.title && <p className="font-semibold">{region.title}</p>}
      {region.text && <p>{region.text}</p>}
      <Buttons region={region} ctx={ctx} />
    </div>
  );
}

function BreadcrumbRegion({ region, ctx }: { region: Region; ctx: RenderContext }) {
  const home = pageHref(ctx, "/");
  return (
    <nav aria-label="Breadcrumb" data-region-id={region.id} data-region-type="breadcrumb">
      <ol className="flex items-center gap-2 text-sm text-slate-500">
        <li>
          <Link href={home} className="hover:text-slate-900 hover:underline">
            {ctx.appName}
          </Link>
        </li>
        <li aria-hidden="true">/</li>
        <li aria-current="page" className="font-medium text-slate-900">
          {ctx.page.name}
        </li>
      </ol>
    </nav>
  );
}

function FormRegion({ region, ctx }: { region: Region; ctx: RenderContext }) {
  const text = region.text && <p className="mb-4 whitespace-pre-line leading-relaxed text-slate-700">{region.text}</p>;
  if (ctx.form && ctx.form.regionId === region.id) {
    return (
      <Panel region={region}>
        {text}
        <EditableForm
          // A new binding (another record, or a new record) starts a fresh form.
          key={ctx.form.instance}
          region={region}
          page={ctx.page}
          appSlug={ctx.appSlug}
          pagePaths={ctx.pagePaths}
          binding={ctx.form}
        />
      </Panel>
    );
  }
  const items = (region.items ?? []).filter((item) => !item.hidden && item.type !== "hidden");
  return (
    <Panel region={region}>
      {text}
      <form aria-label={region.title ?? region.id} className="grid gap-4 sm:grid-cols-2">
        {items.map((item) => {
          const field = <ItemField item={item} qualified={qualifiedName(ctx.page, item)} />;
          return (
            <Fragment key={item.name}>
              {ctx.designer
                ? ctx.designer.frame({ kind: "item", id: item.name }, item.label ?? humanize(item.name), field)
                : field}
            </Fragment>
          );
        })}
      </form>
      <Buttons region={region} ctx={ctx} />
    </Panel>
  );
}

function ReportRegion({ region, ctx }: { region: Region; ctx: RenderContext }) {
  const view = ctx.reports?.[region.id];
  const data = view?.rows;
  const columns = data?.columns ?? declaredColumns(region);
  const base = pageHref(ctx, ctx.page.path);
  const params = view?.params ?? [];
  const query = view?.query ?? {};
  const interactive = region.type === "interactive_report";
  // Interactive report links always state the view, so they show it and not saved settings.
  const href = (change: ReportQuery) => reportHref(base, params, region.id, query, change, interactive);
  const name = region.title ?? humanize(region.id);
  const linkPath = region.row_link ? ctx.pagePaths[region.row_link.page] : undefined;
  const linkLabel = region.row_link?.label ?? "Edit";
  const span = Math.max(columns.length + (linkPath !== undefined ? 1 : 0), 1);

  let body: ReactNode;
  if (!view) {
    body = (
      <tr>
        <td colSpan={span} className="px-3 py-6 text-center text-slate-500">
          No data loaded.
        </td>
      </tr>
    );
  } else if (view.error !== undefined || !data) {
    body = (
      <tr>
        <td colSpan={span} role="alert" className="px-3 py-6 text-center text-rose-700">
          {view.error ?? "The rows could not be loaded."}
        </td>
      </tr>
    );
  } else if (data.rows.length === 0) {
    body = (
      <tr>
        <td colSpan={span} className="px-3 py-6 text-center text-slate-500">
          {query.q ? `No rows match “${query.q}”.` : "No rows found."}
        </td>
      </tr>
    );
  } else {
    body = data.rows.map((row, index) => {
      const key = data.keys?.[index] ?? null;
      return (
        <tr key={key ?? index} className="border-t border-slate-100">
          {row.map((value, c) => (
            <td key={columns[c] ?? c} className="px-3 py-2 text-slate-800">
              {cellText(value)}
            </td>
          ))}
          {linkPath !== undefined && (
            <td className="px-3 py-2 text-right">
              {key !== null && (
                <Link
                  href={`${pageHref(ctx, linkPath)}?key=${encodeURIComponent(key)}`}
                  className="font-medium text-slate-900 underline-offset-2 hover:underline"
                  // Each link names its row for screen readers.
                  aria-label={`${linkLabel} ${cellText(row[0])}`}
                >
                  {linkLabel}
                </Link>
              )}
            </td>
          )}
        </tr>
      );
    });
  }

  const first = data && data.rows.length > 0 ? (data.page - 1) * data.page_size + 1 : 0;
  const last = data ? first + data.rows.length - Math.min(data.rows.length, 1) : 0;

  return (
    <Panel region={region}>
      {view && (
        <form method="get" action={base} role="search" className="mb-3 flex flex-wrap items-center gap-2">
          <HiddenPairs pairs={[...otherPairs(params, region.id), ...queryPairs(region.id, { ...query, q: undefined, page: undefined })]} />
          <input
            type="search"
            name={`${region.id}_q`}
            defaultValue={query.q ?? ""}
            maxLength={200}
            aria-label={`Search ${name}`}
            placeholder="Search"
            className="w-64 rounded-md border border-slate-300 px-3 py-1.5 text-sm"
          />
          <button type="submit" className="rounded-md border border-slate-300 bg-white px-3 py-1.5 text-sm hover:bg-slate-50">
            Search
          </button>
          {query.q && (
            <Link href={href({ q: undefined })} className="text-sm text-slate-600 underline-offset-2 hover:underline">
              Clear search
            </Link>
          )}
        </form>
      )}
      {view && interactive && (
        <InteractiveToolbar
          region={region}
          ctx={ctx}
          view={view}
          base={base}
          name={name}
          available={data?.available ?? declaredColumns(region)}
          href={href}
        />
      )}
      <div className="overflow-x-auto">
        <table className="min-w-full divide-y divide-slate-200 text-sm">
          <thead className="bg-slate-50">
            <tr>
              {columns.map((column) => (
                <th
                  key={column}
                  scope="col"
                  aria-sort={view ? ariaSort(query.sort, column) : undefined}
                  className="px-3 py-2 text-left font-medium text-slate-600"
                >
                  {view ? (
                    <Link href={href({ sort: nextSort(query.sort, column) })} className="hover:underline">
                      {humanize(column)}
                      <span aria-hidden="true">
                        {query.sort === column ? " ▲" : query.sort === `-${column}` ? " ▼" : ""}
                      </span>
                    </Link>
                  ) : (
                    humanize(column)
                  )}
                </th>
              ))}
              {linkPath !== undefined && (
                <th scope="col" className="px-3 py-2">
                  <span className="sr-only">Actions</span>
                </th>
              )}
            </tr>
          </thead>
          <tbody>{body}</tbody>
        </table>
      </div>
      {data && data.rows.length > 0 && (
        <nav aria-label={`${name} pages`} className="mt-3 flex items-center justify-between text-sm text-slate-600">
          {/* One text node, so the server HTML reads as one phrase. */}
          <p>{`Rows ${first}–${last}${data.total !== undefined ? ` of ${data.total}` : ""}`}</p>
          <div className="flex gap-2">
            {data.page > 1 ? (
              <Link href={href({ page: data.page - 1 })} rel="prev" className="rounded-md border border-slate-300 px-3 py-1 hover:bg-slate-50">
                Previous
              </Link>
            ) : (
              <span aria-disabled="true" className="rounded-md border border-slate-200 px-3 py-1 text-slate-300">
                Previous
              </span>
            )}
            {data.has_more ? (
              <Link href={href({ page: data.page + 1 })} rel="next" className="rounded-md border border-slate-300 px-3 py-1 hover:bg-slate-50">
                Next
              </Link>
            ) : (
              <span aria-disabled="true" className="rounded-md border border-slate-200 px-3 py-1 text-slate-300">
                Next
              </span>
            )}
          </div>
        </nav>
      )}
      <Buttons region={region} ctx={ctx} />
    </Panel>
  );
}

/** Hidden inputs that carry URL pairs through a GET form. */
function HiddenPairs({ pairs }: { pairs: ParamPairs }) {
  return pairs.map(([name, value], i) => <input key={`${name}-${i}`} type="hidden" name={name} value={value} />);
}

const toolbarButton = "rounded-md border border-slate-300 bg-white px-3 py-1.5 text-sm hover:bg-slate-50";
const toolbarField = "rounded-md border border-slate-300 px-2 py-1.5 text-sm";

/**
 * Column filters, column selection and saved settings of an interactive report (E06-013).
 * Filters and columns are GET forms over the page URL, so they work without script and the
 * view can be shared as a link; saving needs a signed-in user.
 */
function InteractiveToolbar({
  region,
  ctx,
  view,
  base,
  name,
  available,
  href,
}: {
  region: Region;
  ctx: RenderContext;
  view: ReportView;
  base: string;
  name: string;
  available: string[];
  href: (change: ReportQuery) => string;
}) {
  const { query, params } = view;
  const filters = query.filters ?? [];
  const shown = new Set(query.columns ?? available);
  const others = otherPairs(params, region.id);
  return (
    <div className="mb-3 space-y-2">
      {view.notice && (
        <p role="status" className="text-sm text-amber-800">
          {view.notice}
        </p>
      )}
      {view.saved && <p className="text-sm text-slate-600">Showing your saved report.</p>}
      {filters.length > 0 && (
        <ul aria-label={`${name} filters`} className="flex flex-wrap gap-2">
          {filters.map((f, i) => {
            const text = `${humanize(f.column)} ${FILTER_LABELS[f.op]} ${f.value}`;
            return (
              <li key={`${f.column}-${f.op}-${f.value}`} className="flex items-center gap-1 rounded-full bg-slate-100 px-3 py-1 text-sm text-slate-800">
                <span>{text}</span>
                <Link
                  href={href({ filters: filters.filter((_, j) => j !== i) })}
                  aria-label={`Remove filter ${text}`}
                  className="text-slate-500 hover:text-slate-900"
                >
                  <span aria-hidden="true">×</span>
                </Link>
              </li>
            );
          })}
          {filters.length > 1 && (
            <li>
              <Link href={href({ filters: undefined })} className="text-sm text-slate-600 underline-offset-2 hover:underline">
                Clear filters
              </Link>
            </li>
          )}
        </ul>
      )}
      <div className="flex flex-wrap items-start gap-2">
        {filters.length < MAX_FILTERS && available.length > 0 && (
          <details className="rounded-md border border-slate-200 px-3 py-1.5 text-sm">
            <summary className="cursor-pointer text-slate-700">Filter</summary>
            <form method="get" action={base} aria-label={`Filter ${name}`} className="mt-2 flex flex-wrap items-center gap-2">
              <HiddenPairs pairs={[...others, ...queryPairs(region.id, { ...query, page: undefined })]} />
              <select name={`${region.id}_fc`} aria-label="Column" className={toolbarField}>
                {available.map((c) => (
                  <option key={c} value={c}>
                    {humanize(c)}
                  </option>
                ))}
              </select>
              <select name={`${region.id}_fo`} aria-label="Operator" className={toolbarField}>
                {FILTER_OPS.map((op) => (
                  <option key={op} value={op}>
                    {FILTER_LABELS[op]}
                  </option>
                ))}
              </select>
              <input name={`${region.id}_fv`} aria-label="Value" required maxLength={200} className={toolbarField} />
              <button type="submit" className={toolbarButton}>
                Add filter
              </button>
            </form>
          </details>
        )}
        {available.length > 1 && (
          <details className="rounded-md border border-slate-200 px-3 py-1.5 text-sm">
            <summary className="cursor-pointer text-slate-700">Columns</summary>
            <form method="get" action={base} aria-label={`Columns of ${name}`} className="mt-2 space-y-1">
              <HiddenPairs
                pairs={[
                  ...others,
                  ...queryPairs(region.id, { ...query, columns: undefined, page: undefined }),
                  [`${region.id}_v`, "1"],
                ]}
              />
              {available.map((c) => (
                <label key={c} className="flex items-center gap-2">
                  <input type="checkbox" name={`${region.id}_col`} value={c} defaultChecked={shown.has(c)} />
                  {humanize(c)}
                </label>
              ))}
              <button type="submit" className={toolbarButton}>
                Show columns
              </button>
            </form>
          </details>
        )}
        {ctx.reportSettings && (
          <ReportSettingsControls
            slug={ctx.appSlug}
            regionId={region.id}
            name={name}
            settings={settingsOf(query)}
            resetTo={resetHref(base, params, region.id)}
            actions={ctx.reportSettings}
          />
        )}
      </div>
    </div>
  );
}

function HistoryRegion({ region, ctx }: { region: Region; ctx: RenderContext }) {
  return <WorkflowHistoryRegion region={region} view={ctx.histories?.[region.id]} />;
}

function GridRegion({ region, ctx }: { region: Region; ctx: RenderContext }) {
  const view = ctx.grids?.[region.id];
  // The designer and the preview show the grid's columns without rows.
  if (!view?.data) {
    const columns = (region.items ?? []).filter((item) => !item.hidden && item.type !== "hidden");
    return (
      <Panel region={region}>
        {view?.error ? (
          <p role="alert" className="text-sm text-rose-700">
            {view.error}
          </p>
        ) : (
          <table className="w-full text-sm" aria-label={region.title ?? region.id}>
            <thead>
              <tr className="border-b border-slate-200 text-left text-slate-600">
                {columns.map((item) => (
                  <th key={item.name} scope="col" className="px-2 py-2 font-medium">
                    {item.label ?? humanize(item.name)}
                  </th>
                ))}
              </tr>
            </thead>
          </table>
        )}
      </Panel>
    );
  }
  return (
    <Panel region={region}>
      <EditableGrid
        key={view.data.master ?? "new"}
        region={region}
        appSlug={ctx.appSlug}
        pagePath={ctx.page.path}
        data={view.data}
        save={view.save}
      />
    </Panel>
  );
}

function UnsupportedRegion({ region }: { region: Region; ctx: RenderContext }) {
  return (
    <div role="note" data-region-id={region.id} className="rounded border border-dashed border-slate-300 p-3 text-sm text-slate-500">
      Unsupported component type.
    </div>
  );
}

// --- items & buttons -------------------------------------------------------------------

function ItemField({ item, qualified }: { item: Item; qualified: string }) {
  const label = item.label ?? humanize(item.name);
  const common = {
    id: qualified,
    name: qualified,
    disabled: true,
    "aria-describedby": item.help_text ? `${qualified}-help` : undefined,
    className:
      "w-full rounded-md border border-slate-300 bg-slate-50 px-3 py-2 text-sm text-slate-700 disabled:cursor-not-allowed",
  } as const;

  let control: ReactNode;
  switch (item.type) {
    case "textarea":
      control = <textarea {...common} rows={3} />;
      break;
    case "checkbox":
      control = <input {...common} type="checkbox" className="h-4 w-4" />;
      break;
    case "select":
    case "lov":
      control = (
        <select {...common} defaultValue="">
          <option value="">—</option>
          {item.lov && "static" in item.lov &&
            item.lov.static.map((entry) => (
              <option key={String(entry.value)} value={String(entry.value)}>
                {entry.label}
              </option>
            ))}
        </select>
      );
      break;
    case "display_only":
      control = <output id={qualified} className="block py-2 text-sm text-slate-700">—</output>;
      break;
    default:
      control = <input {...common} type={item.type === "number" ? "number" : item.type === "date" ? "date" : "text"} />;
  }

  return (
    <div className="flex flex-col gap-1" data-item={qualified}>
      <label htmlFor={qualified} className="text-sm font-medium text-slate-700">
        {label}
        {item.required && (
          <span className="ml-0.5 text-rose-600" aria-label="required">
            *
          </span>
        )}
      </label>
      {control}
      {item.help_text && (
        <p id={`${qualified}-help`} className="text-xs text-slate-500">
          {item.help_text}
        </p>
      )}
    </div>
  );
}

const buttonStyles: Record<NonNullable<Button["style"]>, string> = {
  primary: "bg-primary text-on-primary hover:opacity-90",
  secondary: "border border-slate-300 bg-white text-slate-800 hover:bg-slate-50",
  danger: "bg-danger text-on-primary hover:opacity-90",
};

function Buttons({ region, ctx }: { region: Region; ctx: RenderContext }) {
  const buttons = region.buttons ?? [];
  if (buttons.length === 0) return null;
  return (
    <div className="mt-4 flex flex-wrap gap-2">
      {buttons.map((button) => {
        const node = <ButtonControl button={button} ctx={ctx} />;
        return (
          <Fragment key={button.name}>
            {ctx.designer ? ctx.designer.frame({ kind: "button", id: button.name }, button.label ?? humanize(button.name), node) : node}
          </Fragment>
        );
      })}
    </div>
  );
}

function ButtonControl({ button, ctx }: { button: Button; ctx: RenderContext }) {
  const label = button.label ?? humanize(button.name);
  const className = `inline-flex items-center rounded-md px-3 py-1.5 text-sm font-medium ${buttonStyles[button.style ?? "secondary"]}`;
  const targetPath = button.action === "navigate" && button.target_page ? ctx.pagePaths[button.target_page] : undefined;
  if (targetPath !== undefined) {
    return (
      <Link href={pageHref(ctx, targetPath)} className={className} data-button={button.name}>
        {label}
      </Link>
    );
  }
  return (
    <button
      type="button"
      disabled
      title="Only the buttons of a form with a data source run actions."
      className={`${className} cursor-not-allowed opacity-50`}
      data-button={button.name}
    >
      {label}
    </button>
  );
}
