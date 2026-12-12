"use client";

import Link from "next/link";
import type { ReactNode } from "react";

import { issuesByInspectorField, TAB_LABELS, type InspectorField, type InspectorTab } from "@/lib/builder/inspector";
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
        key={`${data.ref}-${data.tab}`}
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
