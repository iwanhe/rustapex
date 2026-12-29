import type { ClientRule } from "./validation";

/**
 * Editable grids (E06-010, ADR-0037): the rows as the server sent them, the user's edits,
 * and the batch a save sends. The server validates and saves the batch in one transaction;
 * this module only works out what changed.
 */

export type CellValue = string | number | boolean | null;

/** A column of the grid, as `GET …/regions/{id}/grid` describes it. */
export interface GridColumn {
  name: string;
  label: string;
  type: string;
  required: boolean;
  read_only: boolean;
  hidden: boolean;
  format_mask?: string | null;
  help_text?: string | null;
  lov: { static: { value: CellValue; label: string }[] } | { table: true } | null;
}

export interface GridRowData {
  key: string | null;
  values: Record<string, CellValue>;
  /** The row as read, sent back for optimistic locking. */
  version: Record<string, CellValue>;
}

export interface GridData {
  region: string;
  master: string | null;
  columns: GridColumn[];
  rows: GridRowData[];
  has_more: boolean;
  max_rows: number;
  insert: boolean;
  update: boolean;
  delete: boolean;
  lovs: Record<string, { entries: { value: CellValue; label: string }[]; has_more: boolean }>;
  validation_rules: ClientRule[];
}

/** A row on screen: an existing row (with its key) or a new one, perhaps marked for deletion. */
export interface EditRow {
  /** Stable React key. */
  id: string;
  key: string | null;
  values: Record<string, CellValue>;
  /** The values the row was loaded with (empty for a new row). */
  original: Record<string, CellValue>;
  version: Record<string, CellValue>;
  deleted: boolean;
}

export interface GridBatch {
  insert: Record<string, CellValue>[];
  update: { key: string; values: Record<string, CellValue>; expected: Record<string, CellValue> }[];
  delete: { key: string; expected: Record<string, CellValue> }[];
}

/** Where a row of the batch is on screen, by `{change, index}` as the server reports errors. */
export type BatchRef = { change: "insert" | "update" | "delete"; index: number };

export function editRows(data: GridData): EditRow[] {
  return data.rows.map((row, i) => ({
    id: row.key ?? `row-${i}`,
    key: row.key,
    values: { ...row.values },
    original: { ...row.values },
    version: row.version,
    deleted: false,
  }));
}

export function newRow(columns: GridColumn[], id: string): EditRow {
  return {
    id,
    key: null,
    values: Object.fromEntries(columns.map((c) => [c.name, null])),
    original: {},
    version: {},
    deleted: false,
  };
}

const empty = (v: CellValue | undefined) => v === null || v === undefined || v === "";

/** Columns the user can edit. */
export function editableColumns(columns: GridColumn[]): GridColumn[] {
  return columns.filter((c) => !c.read_only && !c.hidden);
}

/**
 * The batch for the rows on screen and where each entry is, so that the server's errors
 * (`{change, index}`) find their row. A new row that is deleted again or left empty is
 * dropped; an existing row sends only the columns that changed.
 */
export function batchOf(rows: EditRow[], columns: GridColumn[]): { batch: GridBatch; refs: Map<string, BatchRef> } {
  const writable = editableColumns(columns).map((c) => c.name);
  const batch: GridBatch = { insert: [], update: [], delete: [] };
  const refs = new Map<string, BatchRef>();
  for (const row of rows) {
    if (row.key === null) {
      if (row.deleted || writable.every((c) => empty(row.values[c]))) continue;
      refs.set(row.id, { change: "insert", index: batch.insert.length });
      batch.insert.push(Object.fromEntries(writable.filter((c) => !empty(row.values[c])).map((c) => [c, row.values[c]])));
    } else if (row.deleted) {
      refs.set(row.id, { change: "delete", index: batch.delete.length });
      batch.delete.push({ key: row.key, expected: row.version });
    } else {
      const changed = writable.filter((c) => (row.values[c] ?? null) !== (row.original[c] ?? null));
      if (changed.length === 0) continue;
      refs.set(row.id, { change: "update", index: batch.update.length });
      batch.update.push({
        key: row.key,
        values: Object.fromEntries(changed.map((c) => [c, empty(row.values[c]) ? null : row.values[c]])),
        expected: row.version,
      });
    }
  }
  return { batch, refs };
}

export function batchSize(batch: GridBatch): number {
  return batch.insert.length + batch.update.length + batch.delete.length;
}

/** Required columns left empty in rows that are kept, as row id → column → message. */
export function missingRequired(
  rows: EditRow[],
  columns: GridColumn[],
  rules: ClientRule[],
): Record<string, Record<string, string>> {
  const out: Record<string, Record<string, string>> = {};
  const required = rules.filter((r) => r.type === "required");
  for (const row of rows) {
    if (row.deleted) continue;
    const isNew = row.key === null;
    if (isNew && editableColumns(columns).every((c) => empty(row.values[c.name]))) continue;
    for (const rule of required) {
      const column = columns.find((c) => c.name === rule.item);
      if (!column || column.read_only) continue;
      const touched = isNew || (row.values[rule.item] ?? null) !== (row.original[rule.item] ?? null);
      if (touched && empty(row.values[rule.item])) {
        (out[row.id] ??= {})[rule.item] = rule.message;
      }
    }
  }
  return out;
}

/** Server errors placed on their rows: row id → column → message; unplaced ones separately. */
export function placeErrors(
  errors: { item: string; message: string; row?: BatchRef }[],
  refs: Map<string, BatchRef>,
): { byRow: Record<string, Record<string, string>>; other: string[] } {
  const byRow: Record<string, Record<string, string>> = {};
  const other: string[] = [];
  for (const e of errors) {
    const id = e.row ? [...refs].find(([, r]) => r.change === e.row?.change && r.index === e.row?.index)?.[0] : undefined;
    if (id) (byRow[id] ??= {})[e.item] = e.message;
    else other.push(e.message);
  }
  return { byRow, other };
}
