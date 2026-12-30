"use client";

import Link from "next/link";
import { useState, type ReactNode } from "react";

import { issuesByInspectorField, TAB_LABELS, type Editor, type InspectorField, type InspectorTab, type Option } from "@/lib/builder/inspector";
import type { ActionState } from "@/lib/builder/state";

export interface InspectorData {
  /** The selected component (`item:amount`) and its label. */
  ref: string;
  label: string;
  /** What kind of component it is, for the heading (`Number item`). */
  detail: string;
  fields: InspectorField[];
  tabs: InspectorTab[];
  tab: InspectorTab;
  /** Paths of the component (JSON pointer, named form), to sort the server's issues into fields. */
  pointer?: string | string[];
  /** Schema discovery could not be reached: table and column pickers are free text. */
  discoveryNote?: string;
}

interface Props {
  data?: InspectorData;
  canWrite: boolean;
  tabHref: (tab: InspectorTab) => string;
  state: ActionState;
  pending: boolean;
  action: (form: FormData) => void;
  hidden: (op: string, ref?: string) => ReactNode;
}

const input =
  "block w-full rounded-md border border-slate-300 px-2 py-1 text-sm focus:border-orange-500 focus:outline-none focus:ring-1 focus:ring-orange-500 disabled:bg-slate-50 aria-[invalid=true]:border-rose-500";

/**
 * The property inspector (E08-007): the selected component's properties, by tab. Each tab is
 * one form that saves its fields to the draft; the values are checked against the metadata
 * schema before saving, and refused fields show their message next to them.
 */
export function InspectorPanel({ data, canWrite, tabHref, state, pending, action, hidden }: Props) {
  // A new form for every answer of the server: React resets a form after its action, and a
  // select keeps only the default it was first rendered with, so a refused edit would come
  // back with its selects reset instead of showing what was sent.
  const [answer, setAnswer] = useState({ state, n: 0 });
  if (answer.state !== state) setAnswer({ state, n: answer.n + 1 });
  if (!data) {
    return (
      <section aria-labelledby="inspector-title" className="rounded-lg border border-slate-200 bg-white p-4 shadow-sm">
        <h2 id="inspector-title" className="text-base font-semibold">
          Properties
        </h2>
        <p className="mt-2 text-sm text-slate-500">Select a component on the canvas or in the tree to see its properties.</p>
      </section>
    );
  }
  const fields = data.fields.filter((f) => f.tab === data.tab);
  // Issues and sent values belong to this form only when it sent the last edit.
  const ours = state.status === "error" && state.values?.op === "set_properties";
  const sent = ours ? state.values : undefined;
  const errors = ours ? issuesByInspectorField(state.issues, data.fields, data.pointer).fields : {};
  const editable = canWrite && fields.some((f) => f.editor.kind !== "readonly");

  return (
    <section aria-labelledby="inspector-title" className="rounded-lg border border-slate-200 bg-white p-4 shadow-sm">
      <h2 id="inspector-title" className="text-base font-semibold">
        Properties of {data.label}
      </h2>
      <p className="text-xs text-slate-500">{data.detail}</p>
      <nav aria-label="Property groups" className="mt-3 flex flex-wrap gap-1 border-b border-slate-200 pb-2">
        {data.tabs.map((tab) => (
          <Link
            key={tab}
            href={tabHref(tab)}
            scroll={false}
            aria-current={tab === data.tab ? "page" : undefined}
            className={`rounded px-2 py-0.5 text-xs font-medium ${
              tab === data.tab ? "bg-orange-100 text-orange-900" : "text-slate-600 hover:bg-slate-100"
            }`}
          >
            {TAB_LABELS[tab]}
          </Link>
        ))}
      </nav>
      {data.discoveryNote && (data.tab === "source" || data.tab === "general") && (
        <p className="mt-2 text-xs text-amber-800">{data.discoveryNote}</p>
      )}
      <form
        key={`${data.ref}-${data.tab}-${answer.n}`}
        action={action}
        aria-label={`${TAB_LABELS[data.tab]} properties of ${data.label}`}
        className="mt-3 flex flex-col gap-3"
      >
        {hidden("set_properties", data.ref)}
        <input type="hidden" name="tab" value={data.tab} />
        {fields.map((field) => (
          <Field
            key={field.name}
            field={field}
            disabled={!canWrite || pending}
            sent={sent}
            error={errors[field.name]}
          />
        ))}
        {editable && (
          <button
            type="submit"
            disabled={pending}
            className="self-start rounded-md bg-orange-600 px-3 py-1 text-sm font-medium text-white hover:bg-orange-700 disabled:opacity-50"
          >
            Save {TAB_LABELS[data.tab].toLowerCase()}
          </button>
        )}
      </form>
    </section>
  );
}

function Field({
  field,
  disabled,
  sent,
  error,
}: {
  field: InspectorField;
  disabled: boolean;
  sent?: Record<string, string>;
  error?: string;
}) {
  const id = `inspector-${field.name.replace(/\./g, "-")}`;
  const errorId = `${id}-error`;
  const helpId = `${id}-help`;
  const name = `f.${field.name}`;
  const value = sent ? (sent[name] ?? "") : field.value;
  const { editor } = field;
  const help =
    editor.kind === "list"
      ? "Separate with commas. Leave empty for none."
      : editor.kind === "lines"
        ? "One value per line, as value|label."
        : editor.kind === "sort"
          ? "First row sorts first. Leave the column empty to drop a row."
          : editor.kind === "filters"
            ? "All conditions must hold. Compare with a page item or a value."
            : editor.kind === "steps"
              ? "Steps run in order. Fill in the empty row to add one."
              : field.help;
  const describedBy = [help ? helpId : "", error ? errorId : ""].filter(Boolean).join(" ") || undefined;
  const common = {
    id,
    name,
    disabled,
    // Inline checks in the browser; the same rules run again on the server before saving.
    required: field.required && editor.kind !== "checkbox" && editor.kind !== "readonly" ? true : undefined,
    "aria-invalid": error ? true : undefined,
    "aria-describedby": describedBy,
  } as const;

  let control: ReactNode;
  switch (editor.kind) {
    case "readonly":
      control = editor.json ? (
        <pre id={id} className="max-h-48 overflow-auto rounded-md bg-slate-50 p-2 text-xs">
          {value || "—"}
        </pre>
      ) : (
        <p id={id} className="font-mono text-sm text-slate-700">
          {value || "—"}
        </p>
      );
      break;
    case "checkbox":
      control = (
        <input
          {...common}
          type="checkbox"
          defaultChecked={sent ? sent[name] === "on" : value === "true"}
          className="h-4 w-4 rounded border-slate-300"
        />
      );
      break;
    case "select":
      control = (
        <select {...common} defaultValue={value} className={input}>
          {(editor.allowEmpty || value === "") && <option value="">—</option>}
          {editor.options.map((o) => (
            <option key={o.value} value={o.value}>
              {o.label}
            </option>
          ))}
        </select>
      );
      break;
    case "number":
      control = (
        <input
          {...common}
          type="number"
          inputMode={editor.integer ? "numeric" : "decimal"}
          step={editor.integer ? 1 : "any"}
          min={"minimum" in field.spec ? field.spec.minimum : undefined}
          max={"maximum" in field.spec ? field.spec.maximum : undefined}
          defaultValue={value}
          className={input}
        />
      );
      break;
    case "lines":
      control = <textarea {...common} rows={4} defaultValue={value} className={`${input} font-mono`} />;
      break;
    case "text":
      control = editor.multiline ? (
        <textarea {...common} rows={3} defaultValue={value} maxLength={maxLength(field)} className={input} />
      ) : (
        <input
          {...common}
          type="text"
          defaultValue={value}
          maxLength={maxLength(field)}
          pattern={htmlPattern(field)}
          className={input}
        />
      );
      break;
    case "list":
      control = <input {...common} type="text" defaultValue={value} className={`${input} font-mono`} />;
      break;
    case "sort":
    case "columns":
    case "filters":
    case "steps":
      return (
        <fieldset className="flex flex-col gap-1" aria-describedby={describedBy} aria-invalid={error ? true : undefined}>
          <legend className="text-xs font-medium text-slate-700">
            {field.label}
            {field.required && <span className="text-rose-700"> *</span>}
          </legend>
          <RowEditor field={field} editor={editor} disabled={disabled} sent={sent} />
          {help && (
            <p id={helpId} className="text-xs text-slate-500">
              {help}
            </p>
          )}
          {error && (
            <p id={errorId} className="text-xs text-rose-700">
              {error}
            </p>
          )}
        </fieldset>
      );
  }

  const label = (
    <span className="text-xs font-medium text-slate-700">
      {field.label}
      {field.required && editor.kind !== "readonly" && <span className="text-rose-700"> *</span>}
    </span>
  );
  return (
    <div className="flex flex-col gap-1">
      {editor.kind === "checkbox" ? (
        <label htmlFor={id} className="flex items-center gap-2">
          {control}
          {label}
        </label>
      ) : editor.kind === "readonly" ? (
        <div className="flex flex-col gap-1">
          {label}
          {control}
        </div>
      ) : (
        <label htmlFor={id} className="flex flex-col gap-1">
          {label}
          {control}
        </label>
      )}
      {help && (
        <p id={helpId} className="text-xs text-slate-500">
          {help}
        </p>
      )}
      {error && (
        <p id={errorId} className="text-xs text-rose-700">
          {error}
        </p>
      )}
    </div>
  );
}

/**
 * The schema pattern as an HTML `pattern` (which is anchored and uses the `v` flag), or
 * nothing when the browser could not read it; the server checks it either way.
 */
function htmlPattern(field: InspectorField): string | undefined {
  if (field.spec.type !== "string" || !field.spec.pattern) return undefined;
  const pattern = field.spec.pattern.replace(/^\^/, "").replace(/\$$/, "");
  try {
    new RegExp(pattern, "v");
    return pattern;
  } catch {
    return undefined;
  }
}

function maxLength(field: InspectorField): number | undefined {
  return field.spec.type === "string" ? field.spec.maxLength : undefined;
}

// --- row editors (#131) --------------------------------------------------------------------

const small =
  "rounded-md border border-slate-300 px-1.5 py-0.5 text-xs focus:border-orange-500 focus:outline-none focus:ring-1 focus:ring-orange-500 disabled:bg-slate-50";
const rowButton =
  "rounded border border-slate-300 bg-white px-1.5 text-xs hover:bg-slate-100 disabled:cursor-not-allowed disabled:opacity-50";

/** The stored rows of a row editor, or the rows just sent when the edit was refused. */
function rowsOf(field: InspectorField, sent: Record<string, string> | undefined, parts: string[]): Record<string, string>[] {
  const prefix = `f.${field.name}.`;
  if (sent && Object.keys(sent).some((k) => k.startsWith(prefix))) {
    const out: Record<string, string>[] = [];
    for (let i = 0; i < 50; i++) {
      if (!parts.some((p) => `${prefix}${i}.${p}` in sent)) break;
      out.push(Object.fromEntries(parts.map((p) => [p, sent[`${prefix}${i}.${p}`] ?? ""])));
    }
    return out.filter((r) => parts.some((p) => p !== "from" && r[p] !== ""));
  }
  let stored: unknown;
  try {
    stored = field.value ? JSON.parse(field.value) : [];
  } catch {
    stored = [];
  }
  return (Array.isArray(stored) ? stored : []).map((entry: Record<string, unknown>, i) =>
    Object.fromEntries(
      parts.map((p) => {
        if (p === "from") return [p, String(i)];
        const v = entry[p];
        return [p, v === undefined ? "" : v === null ? "null" : String(v)];
      }),
    ),
  );
}

function OptionList({ options, current, empty = "—" }: { options: Option[]; current: string; empty?: string }) {
  const known = options.some((o) => o.value === current);
  return (
    <>
      <option value="">{empty}</option>
      {current !== "" && !known && <option value={current}>{current}</option>}
      {options.map((o) => (
        <option key={o.value} value={o.value}>
          {o.label}
        </option>
      ))}
    </>
  );
}

const names = (list: string[]): Option[] => list.map((n) => ({ value: n, label: n }));

function RowEditor({
  field,
  editor,
  disabled,
  sent,
}: {
  field: InspectorField;
  editor: Editor;
  disabled: boolean;
  sent?: Record<string, string>;
}) {
  const base = `f.${field.name}`;
  const id = (i: number, part: string) => `inspector-${field.name.replace(/\./g, "-")}-${i}-${part}`;

  if (editor.kind === "columns") {
    const chosen = new Set(field.value.split(/[\s,]+/).filter(Boolean));
    const sentAny = sent && Object.keys(sent).some((k) => k.startsWith(`${base}.`));
    return (
      <div className="grid grid-cols-2 gap-x-3 gap-y-0.5">
        <input type="hidden" name={`${base}.mode`} value="columns" />
        {editor.columns.map((column, i) => (
          <label key={column} className="flex items-center gap-1.5 font-mono text-xs">
            <input
              type="checkbox"
              name={`${base}.${i}`}
              value={column}
              disabled={disabled}
              defaultChecked={sentAny ? sent?.[`${base}.${i}`] === column : chosen.has(column)}
              className="h-3.5 w-3.5 rounded border-slate-300"
            />
            {column}
          </label>
        ))}
      </div>
    );
  }

  if (editor.kind === "sort") {
    const list = rowsOf(field, sent, ["column", "direction"]);
    const all = [...list, { column: "", direction: "" }, { column: "", direction: "" }];
    return (
      <div className="flex flex-col gap-1">
        {all.map((row, i) => (
          <div key={i} className="flex items-center gap-1">
            <label htmlFor={id(i, "column")} className="sr-only">
              Sort {i + 1} column
            </label>
            {editor.columns ? (
              <select id={id(i, "column")} name={`${base}.${i}.column`} defaultValue={row.column} disabled={disabled} className={`${small} flex-1 font-mono`}>
                <OptionList options={names(editor.columns)} current={row.column} />
              </select>
            ) : (
              <input id={id(i, "column")} name={`${base}.${i}.column`} defaultValue={row.column} disabled={disabled} className={`${small} flex-1 font-mono`} />
            )}
            <label htmlFor={id(i, "direction")} className="sr-only">
              Sort {i + 1} direction
            </label>
            <select id={id(i, "direction")} name={`${base}.${i}.direction`} defaultValue={row.direction || "asc"} disabled={disabled} className={small}>
              <option value="asc">Ascending</option>
              <option value="desc">Descending</option>
            </select>
          </div>
        ))}
      </div>
    );
  }

  if (editor.kind === "filters") {
    const list = rowsOf(field, sent, ["column", "operator", "bind", "value"]);
    const all = [...list, { column: "", operator: "", bind: "", value: "" }];
    return (
      <div className="flex flex-col gap-2">
        {all.map((row, i) => (
          <div key={i} className="grid grid-cols-2 gap-1 rounded border border-slate-200 p-1.5">
            <label className="flex flex-col text-[11px] text-slate-600">
              Filter {i + 1} column
              {editor.columns ? (
                <select name={`${base}.${i}.column`} defaultValue={row.column} disabled={disabled} className={`${small} font-mono`}>
                  <OptionList options={names(editor.columns)} current={row.column} />
                </select>
              ) : (
                <input name={`${base}.${i}.column`} defaultValue={row.column} disabled={disabled} className={`${small} font-mono`} />
              )}
            </label>
            <label className="flex flex-col text-[11px] text-slate-600">
              Filter {i + 1} condition
              <select name={`${base}.${i}.operator`} defaultValue={row.operator} disabled={disabled} className={small}>
                <OptionList options={editor.operators.map((o) => ({ value: o, label: o.replace(/_/g, " ") }))} current={row.operator} />
              </select>
            </label>
            <label className="flex flex-col text-[11px] text-slate-600">
              Filter {i + 1} page item
              <select name={`${base}.${i}.bind`} defaultValue={row.bind} disabled={disabled} className={small}>
                <OptionList options={editor.binds} current={row.bind} />
              </select>
            </label>
            <label className="flex flex-col text-[11px] text-slate-600">
              Filter {i + 1} value
              <input name={`${base}.${i}.value`} defaultValue={row.value} disabled={disabled} className={small} />
            </label>
          </div>
        ))}
      </div>
    );
  }

  if (editor.kind === "steps") {
    const list = rowsOf(field, sent, ["type", "target", "value", "from"]);
    let stored: { type: string; plugin?: string; action?: string }[] = [];
    try {
      stored = JSON.parse(field.value || "[]");
    } catch {
      stored = [];
    }
    const all = [...list, { type: "", target: "", value: "", from: "" }];
    const last = list.length - 1;
    return (
      <ol className="flex flex-col gap-2">
        {all.map((row, i) => {
          const isNew = i === list.length;
          const plugin = row.type === "plugin" ? stored[Number(row.from)] : undefined;
          return (
            <li key={i} className="rounded border border-slate-200 p-1.5">
              <p className="text-[11px] font-medium text-slate-600">{isNew ? "New step" : `Step ${i + 1}`}</p>
              {plugin ? (
                <>
                  <input type="hidden" name={`${base}.${i}.type`} value="plugin" />
                  <input type="hidden" name={`${base}.${i}.from`} value={row.from} />
                  <p className="font-mono text-xs text-slate-700">
                    plugin {plugin.plugin} · {plugin.action}
                  </p>
                  <p className="text-[11px] text-slate-500">Plugin steps are edited in the metadata.</p>
                </>
              ) : (
                <div className="grid grid-cols-3 gap-1">
                  <label className="flex flex-col text-[11px] text-slate-600">
                    {isNew ? "New step type" : `Step ${i + 1} type`}
                    <select name={`${base}.${i}.type`} defaultValue={row.type} disabled={disabled} className={small}>
                      <OptionList options={editor.types.map((t) => ({ value: t, label: t.replace(/_/g, " ") }))} current={row.type} />
                    </select>
                  </label>
                  <label className="flex flex-col text-[11px] text-slate-600">
                    {isNew ? "New step target" : `Step ${i + 1} target`}
                    <select name={`${base}.${i}.target`} defaultValue={row.target} disabled={disabled} className={small}>
                      <option value="">—</option>
                      {row.target !== "" &&
                        ![...editor.items, ...editor.regions, ...editor.pages].some((o) => o.value === row.target) && (
                          <option value={row.target}>{row.target}</option>
                        )}
                      <optgroup label="Items">
                        {editor.items.map((o) => (
                          <option key={`i-${o.value}`} value={o.value}>
                            {o.label}
                          </option>
                        ))}
                      </optgroup>
                      <optgroup label="Regions">
                        {editor.regions.map((o) => (
                          <option key={`r-${o.value}`} value={o.value}>
                            {o.label}
                          </option>
                        ))}
                      </optgroup>
                      <optgroup label="Pages">
                        {editor.pages.map((o) => (
                          <option key={`p-${o.value}`} value={o.value}>
                            {o.label}
                          </option>
                        ))}
                      </optgroup>
                    </select>
                  </label>
                  <label className="flex flex-col text-[11px] text-slate-600">
                    {isNew ? "New step value" : `Step ${i + 1} value`}
                    <input name={`${base}.${i}.value`} defaultValue={row.value} disabled={disabled} className={small} />
                  </label>
                </div>
              )}
              {!isNew && (
                <div className="mt-1 flex gap-1">
                  <button type="submit" name={`${base}.op`} value={`up:${i}`} disabled={disabled || i === 0} className={rowButton} aria-label={`Move step ${i + 1} up`}>
                    ↑
                  </button>
                  <button
                    type="submit"
                    name={`${base}.op`}
                    value={`down:${i}`}
                    disabled={disabled || i === last}
                    className={rowButton}
                    aria-label={`Move step ${i + 1} down`}
                  >
                    ↓
                  </button>
                  <button
                    type="submit"
                    name={`${base}.op`}
                    value={`remove:${i}`}
                    disabled={disabled || list.length === 1}
                    className={`${rowButton} text-rose-700`}
                    aria-label={`Remove step ${i + 1}`}
                  >
                    Remove
                  </button>
                </div>
              )}
            </li>
          );
        })}
      </ol>
    );
  }
  return null;
}
