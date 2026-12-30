"use client";

import { useRouter } from "next/navigation";
import { useRef, useState, useTransition } from "react";

import {
  batchOf,
  batchSize,
  editRows,
  editableColumns,
  missingRequired,
  newRow,
  placeErrors,
  type CellValue,
  type EditRow,
  type GridBatch,
  type GridColumn,
  type GridData,
} from "@/lib/grid";
import type { Region } from "@/lib/metadata.generated";
import type { GridSaveOutcome } from "@/lib/types";

/** An editable grid's rows as loaded with the page, and how to save them (E06-010). */
export interface GridView {
  data?: GridData;
  /** Why the rows could not be loaded. */
  error?: string;
  /** Server Action that saves the batch; absent for viewers who cannot save. */
  save?: (slug: string, regionId: string, path: string, batch: GridBatch) => Promise<GridSaveOutcome>;
}

type Notice = { kind: "success" | "error"; text: string; details?: string[] } | null;

/**
 * Rows of a table edited in place (E06-010, ADR-0037): change cells, add rows, mark rows for
 * deletion, then save them together. The server validates every row and saves the batch in
 * one transaction, or nothing; its errors are shown on their rows and cells. Every value is
 * rendered as text: metadata never becomes markup.
 */
export function EditableGrid({
  region,
  appSlug,
  pagePath,
  data,
  save,
}: {
  region: Region;
  appSlug: string;
  pagePath: string;
  data: GridData;
  save?: GridView["save"];
}) {
  const router = useRouter();
  const [rows, setRows] = useState<EditRow[]>(() => editRows(data));
  const [errors, setErrors] = useState<Record<string, Record<string, string>>>({});
  const [notice, setNotice] = useState<Notice>(null);
  // Rows read again after a save (a new server render) replace the edited ones; the notice
  // stays, so the user sees that the save worked.
  const [loaded, setLoaded] = useState(data);
  if (loaded !== data) {
    setLoaded(data);
    setRows(editRows(data));
    setErrors({});
  }
  const [pending, startTransition] = useTransition();
  const counter = useRef(0);
  const columns = data.columns.filter((c) => !c.hidden);
  const editable = new Set(editableColumns(data.columns).map((c) => c.name));
  const name = region.title ?? region.id;
  const canSave = !!save && (data.insert || data.update || data.delete);
  const { batch } = batchOf(rows, data.columns);
  const dirty = batchSize(batch) > 0;

  const change = (id: string, column: string, value: CellValue) => {
    setRows((current) => current.map((r) => (r.id === id ? { ...r, values: { ...r.values, [column]: value } } : r)));
    setErrors((current) => {
      if (!current[id]?.[column]) return current;
      const row = { ...current[id] };
      delete row[column];
      return { ...current, [id]: row };
    });
  };

  const add = () => {
    counter.current += 1;
    setRows((current) => [...current, newRow(data.columns, `new-${counter.current}`)]);
  };

  const toggleDelete = (id: string) =>
    setRows((current) =>
      current.flatMap((r) => {
        if (r.id !== id) return [r];
        // A new row that is removed simply goes away.
        if (r.key === null) return [];
        return [{ ...r, deleted: !r.deleted }];
      }),
    );

  const onSave = () => {
    if (!save) return;
    const missing = missingRequired(rows, data.columns, data.validation_rules);
    if (Object.keys(missing).length > 0) {
      setErrors(missing);
      setNotice({ kind: "error", text: "Correct the highlighted cells and try again." });
      return;
    }
    const { batch, refs } = batchOf(rows, data.columns);
    if (batchSize(batch) > data.max_rows) {
      setNotice({ kind: "error", text: `Save at most ${String(data.max_rows)} changed rows at once.` });
      return;
    }
    startTransition(async () => {
      const outcome = await save(appSlug, region.id, pagePath, batch);
      if (!outcome.ok) {
        const placed = placeErrors(outcome.errors, refs);
        setErrors(placed.byRow);
        setNotice({ kind: "error", text: outcome.message, details: placed.other });
        return;
      }
      setErrors({});
      setNotice({ kind: "success", text: "Saved." });
      // Read the rows again: new keys, values set by the database, new versions.
      router.refresh();
    });
  };

  return (
    <div data-grid={region.id} aria-busy={pending}>
      {notice && (
        <div
          role={notice.kind === "error" ? "alert" : "status"}
          className={`mb-3 rounded-md border px-3 py-2 text-sm ${
            notice.kind === "error" ? "border-rose-200 bg-rose-50 text-rose-900" : "border-emerald-200 bg-emerald-50 text-emerald-900"
          }`}
        >
          <p>{notice.text}</p>
          {notice.details && notice.details.length > 0 && (
            <ul className="mt-1 list-disc pl-5">
              {notice.details.map((d) => (
                <li key={d}>{d}</li>
              ))}
            </ul>
          )}
        </div>
      )}
      {data.master === null && !data.insert && rows.length === 0 ? (
        <p className="text-sm text-slate-500">Save the record first, then add its rows here.</p>
      ) : (
        <div className="overflow-x-auto">
          <table className="w-full border-collapse text-sm" aria-label={name}>
            <thead>
              <tr className="border-b border-slate-200 text-left text-slate-600">
                {columns.map((c) => (
                  <th key={c.name} scope="col" className="px-2 py-2 font-medium">
                    {c.label}
                    {c.required && editable.has(c.name) && (
                      <span className="ml-0.5 text-rose-600" aria-label="required">
                        *
                      </span>
                    )}
                  </th>
                ))}
                {data.delete && <th scope="col" className="w-20 px-2 py-2"><span className="sr-only">Delete</span></th>}
              </tr>
            </thead>
            <tbody>
              {rows.length === 0 && (
                <tr>
                  <td colSpan={columns.length + 1} className="px-2 py-3 text-slate-500">
                    No rows yet.
                  </td>
                </tr>
              )}
              {rows.map((row, i) => {
                const canEdit = !row.deleted && (row.key === null ? data.insert : data.update);
                return (
                  <tr
                    key={row.id}
                    data-row={row.key ?? "new"}
                    className={`border-b border-slate-100 ${row.deleted ? "bg-rose-50/60 text-slate-400 line-through" : ""}`}
                  >
                    {columns.map((c) => (
                      <td key={c.name} className="px-2 py-1.5 align-top">
                        <Cell
                          column={c}
                          id={`${region.id}-${String(i)}-${c.name}`}
                          rowLabel={`${c.label}, row ${String(i + 1)}`}
                          value={row.values[c.name] ?? null}
                          lov={data.lovs[c.name]?.entries}
                          editable={canEdit && editable.has(c.name) && !!save}
                          disabled={pending}
                          error={errors[row.id]?.[c.name]}
                          onChange={(v) => change(row.id, c.name, v)}
                        />
                      </td>
                    ))}
                    {data.delete && (
                      <td className="px-2 py-1.5 text-right align-top">
                        {save && (row.key !== null || data.insert) && (
                          <button
                            type="button"
                            disabled={pending}
                            onClick={() => toggleDelete(row.id)}
                            aria-label={`${row.deleted ? "Undo deleting" : "Delete"} row ${String(i + 1)}`}
                            className="text-xs text-rose-700 no-underline hover:underline disabled:opacity-50"
                          >
                            {row.deleted ? "Undo" : "Delete"}
                          </button>
                        )}
                      </td>
                    )}
                  </tr>
                );
              })}
            </tbody>
          </table>
        </div>
      )}
      {data.has_more && (
        <p className="mt-2 text-xs text-slate-500">Only the first {data.max_rows} rows are shown.</p>
      )}
      {canSave && (
        <div className="mt-3 flex items-center gap-3">
          {data.insert && (
            <button
              type="button"
              onClick={add}
              disabled={pending || rows.length >= data.max_rows}
              className="rounded-md border border-slate-300 bg-white px-3 py-1.5 text-sm text-slate-700 hover:bg-slate-50 disabled:opacity-50"
            >
              Add row
            </button>
          )}
          <button
            type="button"
            onClick={onSave}
            disabled={pending || !dirty}
            className="rounded-md bg-primary px-3 py-1.5 text-sm font-medium text-on-primary hover:opacity-90 disabled:opacity-50"
          >
            {pending ? "Saving…" : "Save rows"}
          </button>
        </div>
      )}
      {!save && data.master === null && (
        <p className="mt-2 text-xs text-slate-500">Save the record first, then add its rows here.</p>
      )}
    </div>
  );
}

function Cell({
  column,
  id,
  rowLabel,
  value,
  lov,
  editable,
  disabled,
  error,
  onChange,
}: {
  column: GridColumn;
  id: string;
  rowLabel: string;
  value: CellValue;
  lov?: { value: CellValue; label: string }[];
  editable: boolean;
  disabled: boolean;
  error?: string;
  onChange: (value: CellValue) => void;
}) {
  const entries = column.lov && "static" in column.lov ? column.lov.static : (lov ?? []);
  const text = value === null ? "" : String(value);
  if (!editable) {
    const label = entries.find((e) => String(e.value) === text)?.label ?? text;
    return <span>{label === "" ? "—" : label}</span>;
  }
  const className = `w-full min-w-24 rounded-md border px-2 py-1 text-sm ${error ? "border-rose-400" : "border-slate-300"}`;
  const common = {
    id,
    "aria-label": rowLabel,
    "aria-invalid": error ? true : undefined,
    "aria-describedby": error ? `${id}-error` : undefined,
    disabled,
    className,
  } as const;
  let control;
  if (column.lov) {
    control = (
      <select {...common} value={text} onChange={(e) => onChange(e.target.value === "" ? null : e.target.value)}>
        <option value="">—</option>
        {entries.map((e) => (
          <option key={String(e.value)} value={String(e.value)}>
            {e.label}
          </option>
        ))}
      </select>
    );
  } else if (column.type === "checkbox") {
    control = (
      <input {...common} type="checkbox" className="h-4 w-4" checked={value === true} onChange={(e) => onChange(e.target.checked)} />
    );
  } else {
    const masked = !!column.format_mask;
    const type = masked ? "text" : column.type === "number" ? "number" : column.type === "date" ? "date" : "text";
    control = (
      <input
        {...common}
        type={type}
        inputMode={column.type === "number" ? "decimal" : undefined}
        value={text}
        onChange={(e) => onChange(e.target.value)}
      />
    );
  }
  return (
    <div className="flex flex-col gap-0.5">
      {control}
      {error && (
        <p id={`${id}-error`} className="text-xs text-rose-700 no-underline">
          {error}
        </p>
      )}
    </div>
  );
}
