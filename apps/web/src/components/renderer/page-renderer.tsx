import Link from "next/link";
import type { ReactNode } from "react";

import type { Button, Item, Page, Region } from "@/lib/metadata.generated";
import { humanize, qualifiedName, runtimeHref } from "@/lib/naming";

import { EditableForm, type FormBinding } from "./form-region";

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
};

export function PageRenderer({ ctx }: { ctx: RenderContext }) {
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
  return <Component region={region} ctx={ctx} />;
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

function StaticRegion({ region, ctx }: { region: Region; ctx: RenderContext }) {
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
  const home = runtimeHref(ctx.appSlug, "/");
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
  if (ctx.form && ctx.form.regionId === region.id) {
    return (
      <Panel region={region}>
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
      <form aria-label={region.title ?? region.id} className="grid gap-4 sm:grid-cols-2">
        {items.map((item) => (
          <ItemField key={item.name} item={item} qualified={qualifiedName(ctx.page, item)} />
        ))}
      </form>
      <PendingDataNotice />
      <Buttons region={region} ctx={ctx} />
    </Panel>
  );
}

function ReportRegion({ region, ctx }: { region: Region; ctx: RenderContext }) {
  const columns = region.source?.columns ?? [];
  return (
    <Panel region={region}>
      <div className="overflow-x-auto">
        <table className="min-w-full divide-y divide-slate-200 text-sm">
          <thead className="bg-slate-50">
            <tr>
              {columns.map((column) => (
                <th key={column} scope="col" className="px-3 py-2 text-left font-medium text-slate-600">
                  {humanize(column)}
                </th>
              ))}
            </tr>
          </thead>
          <tbody>
            <tr>
              <td colSpan={Math.max(columns.length, 1)} className="px-3 py-6 text-center text-slate-500">
                No data loaded.
              </td>
            </tr>
          </tbody>
        </table>
      </div>
      <PendingDataNotice />
      <Buttons region={region} ctx={ctx} />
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

function PendingDataNotice() {
  return (
    <p className="mt-3 text-xs text-slate-400">
      Data binding and CRUD arrive in the Runtime MVP (Phase 1).
    </p>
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
  primary: "bg-slate-900 text-white hover:bg-slate-700",
  secondary: "border border-slate-300 bg-white text-slate-800 hover:bg-slate-50",
  danger: "bg-rose-600 text-white hover:bg-rose-500",
};

function Buttons({ region, ctx }: { region: Region; ctx: RenderContext }) {
  const buttons = region.buttons ?? [];
  if (buttons.length === 0) return null;
  return (
    <div className="mt-4 flex flex-wrap gap-2">
      {buttons.map((button) => {
        const label = button.label ?? humanize(button.name);
        const className = `inline-flex items-center rounded-md px-3 py-1.5 text-sm font-medium ${buttonStyles[button.style ?? "secondary"]}`;
        const targetPath = button.action === "navigate" && button.target_page ? ctx.pagePaths[button.target_page] : undefined;
        if (targetPath !== undefined) {
          return (
            <Link key={button.name} href={runtimeHref(ctx.appSlug, targetPath)} className={className} data-button={button.name}>
              {label}
            </Link>
          );
        }
        return (
          <button
            key={button.name}
            type="button"
            disabled
            title="Available in the Runtime MVP (Phase 1)"
            className={`${className} cursor-not-allowed opacity-50`}
            data-button={button.name}
          >
            {label}
          </button>
        );
      })}
    </div>
  );
}
