"use client";

import Link from "next/link";
import { useActionState } from "react";

import { generatePagesAction } from "@/app/builder/actions";
import type { DiscoveredTable } from "@/lib/api";
import type { GenerateState } from "@/lib/builder/state";

import { ActionFeedback } from "./feedback";

interface Props {
  slug: string;
  /** Checksum of the version shown; the server refuses with 412 when the draft changed since. */
  base: string;
  /** The application's datasources; empty when it has none yet. */
  datasources: string[];
  /** The datasource whose tables are listed. */
  selected: string | null;
  /** Its tables and views, or null when discovery failed (the table is typed instead). */
  tables: DiscoveredTable[] | null;
  /** Why the tables could not be listed. */
  tablesError: string | null;
  canWrite: boolean;
}

const START: GenerateState = { status: "idle", message: "", issues: [] };

const input =
  "block w-full rounded-md border border-slate-300 px-2 py-1 text-sm focus:border-orange-500 focus:outline-none focus:ring-1 focus:ring-orange-500";
const primary =
  "rounded-md bg-orange-600 px-4 py-2 text-sm font-medium text-white hover:bg-orange-700 disabled:opacity-50";

/**
 * CRUD page generator (E08-012): pick a datasource and a table, and the server adds a report
 * page, a form page, a menu entry and lists of values for the foreign keys to the draft.
 */
export function GeneratePagesForm({ slug, base, datasources, selected, tables, tablesError, canWrite }: Props) {
  const [state, action, pending] = useActionState(generatePagesAction, START);
  const here = `/builder/apps/${encodeURIComponent(slug)}`;
  const declare = datasources.length === 0;

  if (!canWrite) {
    return <p className="text-sm text-slate-600">Generating pages needs the ADMIN or DEVELOPER role.</p>;
  }

  return (
    <div className="flex flex-col gap-6">
      {!declare && datasources.length > 1 && (
        <form method="get" className="flex items-end gap-2" aria-label="Choose datasource">
          <label className="flex flex-col gap-1 text-sm">
            <span className="font-medium">Datasource</span>
            <select name="datasource" defaultValue={selected ?? undefined} className={input}>
              {datasources.map((d) => (
                <option key={d} value={d}>
                  {d}
                </option>
              ))}
            </select>
          </label>
          <button type="submit" className="rounded-md border border-slate-300 px-3 py-1 text-sm hover:bg-slate-100">
            Show tables
          </button>
        </form>
      )}

      <form action={action} className="flex max-w-xl flex-col gap-4" aria-label="Generate pages">
        <input type="hidden" name="slug" value={slug} />
        <input type="hidden" name="base" value={base} />
        {declare ? (
          <fieldset className="flex flex-col gap-3 rounded-lg border border-slate-200 p-4">
            <legend className="px-1 text-sm font-semibold">New datasource</legend>
            <p className="text-xs text-slate-500">
              This application has no datasource yet. The generator adds one that connects with the URL in the
              environment variable you name here (it must start with RUSTAPEX_DB_).
            </p>
            <label className="flex flex-col gap-1 text-sm">
              <span className="font-medium">Datasource name</span>
              <input name="datasource" defaultValue="primary" required className={input} />
            </label>
            <label className="flex flex-col gap-1 text-sm">
              <span className="font-medium">Connection secret</span>
              <input name="connection_secret" defaultValue="RUSTAPEX_DB_PRIMARY" required className={input} />
            </label>
          </fieldset>
        ) : (
          <input type="hidden" name="datasource" value={selected ?? ""} />
        )}

        {tables && tables.length > 0 ? (
          <label className="flex flex-col gap-1 text-sm">
            <span className="font-medium">Table</span>
            <select name="table" required className={input}>
              {tables.map((t) => (
                <option key={`${t.schema}.${t.name}`} value={`${t.schema}.${t.name}`}>
                  {t.schema === "public" ? t.name : `${t.schema}.${t.name}`}
                  {t.kind === "view" ? " (view)" : ""}
                </option>
              ))}
            </select>
          </label>
        ) : (
          <>
            {tablesError && <p className="text-xs text-amber-800">{tablesError}</p>}
            {tables && tables.length === 0 && (
              <p className="text-xs text-amber-800">
                The datasource {selected} shows no tables. Type the name instead.
              </p>
            )}
            <label className="flex flex-col gap-1 text-sm">
              <span className="font-medium">Table</span>
              <input name="table" required placeholder="purchase_requests" className={input} />
            </label>
            <label className="flex flex-col gap-1 text-sm">
              <span className="font-medium">Schema</span>
              <input name="schema" placeholder="public" className={input} />
            </label>
          </>
        )}

        {tables && tables.length > 0 ? (
          <label className="flex flex-col gap-1 text-sm">
            <span className="font-medium">Detail table (optional)</span>
            <select name="detail" defaultValue="" className={input}>
              <option value="">None</option>
              {tables
                .filter((t) => t.kind !== "view")
                .map((t) => (
                  <option key={`d-${t.schema}.${t.name}`} value={`${t.schema}.${t.name}`}>
                    {t.schema === "public" ? t.name : `${t.schema}.${t.name}`}
                  </option>
                ))}
            </select>
            <span className="text-xs text-slate-500">
              A table whose foreign key points to the table&apos;s key: the form page lists the open record&apos;s rows of it.
            </span>
          </label>
        ) : (
          <label className="flex flex-col gap-1 text-sm">
            <span className="font-medium">Detail table (optional)</span>
            <input name="detail" placeholder="purchase_request_lines" className={input} />
            <span className="text-xs text-slate-500">
              A table in the same schema whose foreign key points to the table&apos;s key: the form page lists the open
              record&apos;s rows of it.
            </span>
          </label>
        )}

        <div>
          <button type="submit" disabled={pending} className={primary}>
            {pending ? "Generating…" : "Generate pages"}
          </button>
        </div>
      </form>

      <ActionFeedback state={state} />
      {state.status === "ok" && state.reportPage && state.formPage && (
        <section aria-label="Generated pages" className="flex flex-col gap-2 text-sm">
          <ul className="flex flex-col gap-1">
            <li>
              <Link
                className="text-orange-700 hover:underline"
                href={`${here}/pages/${encodeURIComponent(state.reportPage)}`}
              >
                Open report page {state.reportPage}
              </Link>
            </li>
            <li>
              <Link
                className="text-orange-700 hover:underline"
                href={`${here}/pages/${encodeURIComponent(state.formPage)}`}
              >
                Open form page {state.formPage}
              </Link>
            </li>
          </ul>
          {state.skipped && state.skipped.length > 0 && (
            <p className="text-xs text-slate-600">Columns left out: {state.skipped.join("; ")}.</p>
          )}
          <p className="text-xs text-slate-500">Publish the draft from the application page to run the new pages.</p>
        </section>
      )}
    </div>
  );
}
