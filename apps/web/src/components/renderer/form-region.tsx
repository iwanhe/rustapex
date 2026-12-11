"use client";

import Link from "next/link";
import { usePathname, useRouter } from "next/navigation";
import { useState, useTransition, type ReactNode, type SelectHTMLAttributes } from "react";

import { isNumberMask, parseMaskedNumber } from "@/lib/format-mask";
import type { Button, Item, Page, Region } from "@/lib/metadata.generated";
import { humanize, qualifiedName, runtimeHref } from "@/lib/naming";
import type { ItemValues, LovEntry, LovPage, LovSearchOutcome, SubmitOutcome } from "@/lib/types";
import { validate, type ClientRule, type ItemValue } from "@/lib/validation";

/** The page state a form region is bound to (from `GET …/page/state`). */
export interface FormBinding {
  /** Id of the form region the state belongs to. */
  regionId: string;
  /** Changes with every server render of the page, so a new binding starts a fresh form. */
  instance: string;
  key: string | null;
  items: ItemValues;
  rules: ClientRule[];
  /** First entries of each table-LOV item, by qualified name (E06-012). */
  lovs: Record<string, LovPage>;
  locale: string | null;
  /** Server Action that submits the page. */
  submit: (slug: string, path: string, button: string, items: ItemValues) => Promise<SubmitOutcome>;
  /** Server Action that searches an item's list of values by label. */
  searchLov: (slug: string, path: string, item: string, search: string) => Promise<LovSearchOutcome>;
}

interface Props {
  region: Region;
  page: Page;
  appSlug: string;
  pagePaths: Record<string, string>;
  binding: FormBinding;
}

type Notice = { kind: "success" | "error"; text: string; details?: string[] } | null;

/** Items the viewer sees, and of those, the ones they may change. */
function shown(item: Item): boolean {
  return !item.hidden && item.type !== "hidden";
}
function editable(item: Item): boolean {
  return shown(item) && !item.read_only && item.type !== "display_only";
}

/**
 * An editable form region (E04-007/E04-011): controls bound to the server-side page state,
 * client-side validation with the server's rules (E04-012) and submit buttons. Hidden,
 * read-only and display-only items are never sent; the server keeps their values.
 */
export function EditableForm({ region, page, appSlug, pagePaths, binding }: Props) {
  const router = useRouter();
  const pathname = usePathname();
  const [values, setValues] = useState<ItemValues>(binding.items);
  const [errors, setErrors] = useState<Record<string, string>>({});
  const [notice, setNotice] = useState<Notice>(null);
  const [pending, startTransition] = useTransition();
  const items = (region.items ?? []).filter(shown);
  const byName = new Map(items.map((item) => [qualifiedName(page, item), item]));

  const setValue = (name: string, value: ItemValue) => {
    setValues((current) => ({ ...current, [name]: value }));
    setErrors((current) => {
      if (!(name in current)) return current;
      const next = { ...current };
      delete next[name];
      return next;
    });
  };

  /** Canonical values for client-side checks: masked numbers are read back to decimals. */
  const canonical = (): Record<string, ItemValue> => {
    const out: Record<string, ItemValue> = {};
    for (const [name, value] of Object.entries(values)) {
      const mask = byName.get(name)?.format_mask;
      out[name] =
        typeof value === "string" && value.trim() !== "" && isNumberMask(mask)
          ? (parseMaskedNumber(mask, value, binding.locale) ?? value)
          : value;
    }
    return out;
  };

  const run = (button: Button) => {
    if (button.action === "delete" && !window.confirm("Delete this record?")) return;
    let payload: ItemValues = {};
    if (button.action === "save" || button.action === "submit") {
      const found = validate(binding.rules, canonical());
      setErrors(found);
      if (Object.keys(found).length > 0) {
        setNotice({ kind: "error", text: "Correct the highlighted items and try again." });
        return;
      }
      payload = Object.fromEntries(
        items.filter(editable).map((item) => {
          const name = qualifiedName(page, item);
          return [name, values[name] ?? null];
        }),
      );
    }
    startTransition(async () => {
      const outcome = await binding.submit(appSlug, page.path, button.name, payload);
      if (!outcome.ok) {
        const itemErrors: Record<string, string> = {};
        const other: string[] = [];
        for (const e of outcome.errors) {
          if (byName.has(e.item)) itemErrors[e.item] = e.message;
          else other.push(e.message);
        }
        setErrors(itemErrors);
        setNotice({ kind: "error", text: outcome.message, details: other });
        return;
      }
      setErrors({});
      if (outcome.items) setValues(outcome.items);
      if (outcome.redirect) {
        router.push(runtimeHref(appSlug, outcome.redirect));
        return;
      }
      if (outcome.operation === "delete" || outcome.operation === "cancel") {
        // Back to a new record: the server binds fresh defaults on the next render.
        if (window.location.search) router.replace(pathname);
        else router.refresh();
        return;
      }
      if (outcome.operation === "create" && outcome.key) {
        // Keep the URL pointing at the record without reloading the form.
        window.history.replaceState(null, "", `${pathname}?key=${encodeURIComponent(outcome.key)}`);
      }
      setNotice({ kind: "success", text: "Saved." });
    });
  };

  return (
    <form
      aria-label={region.title ?? region.id}
      aria-busy={pending}
      noValidate
      onSubmit={(event) => event.preventDefault()}
    >
      {notice && (
        <div
          role={notice.kind === "error" ? "alert" : "status"}
          className={`mb-4 rounded-md border px-3 py-2 text-sm ${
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
      <div className="grid gap-4 sm:grid-cols-2">
        {items.map((item) => {
          const name = qualifiedName(page, item);
          return (
            <Field
              key={item.name}
              item={item}
              name={name}
              value={values[name] ?? null}
              error={errors[name]}
              disabled={pending}
              lov={binding.lovs[name]}
              onSearch={(search) => binding.searchLov(appSlug, page.path, name, search)}
              onChange={(v) => setValue(name, v)}
            />
          );
        })}
      </div>
      <FormButtons
        region={region}
        appSlug={appSlug}
        pagePaths={pagePaths}
        pending={pending}
        bound={binding.key !== null}
        onRun={run}
      />
    </form>
  );
}

function Field({
  item,
  name,
  value,
  error,
  disabled,
  lov,
  onSearch,
  onChange,
}: {
  item: Item;
  name: string;
  value: ItemValue;
  error?: string;
  disabled: boolean;
  /** Table-LOV entries from the page state; static lists come from the metadata. */
  lov?: LovPage;
  onSearch: (search: string) => Promise<LovSearchOutcome>;
  onChange: (value: ItemValue) => void;
}) {
  const label = item.label ?? humanize(item.name);
  const readOnly = !editable(item);
  const describedBy = [error ? `${name}-error` : null, item.help_text ? `${name}-help` : null].filter(Boolean).join(" ");
  const common = {
    id: name,
    name,
    readOnly,
    // `readOnly` has no effect on selects and checkboxes.
    disabled: disabled || (readOnly && ["checkbox", "select", "lov"].includes(item.type)),
    "aria-invalid": error ? true : undefined,
    "aria-required": item.required && !readOnly ? true : undefined,
    "aria-describedby": describedBy || undefined,
    className: `w-full rounded-md border px-3 py-2 text-sm ${
      error ? "border-rose-400" : "border-slate-300"
    } ${readOnly ? "bg-slate-50 text-slate-600" : "bg-white text-slate-900"}`,
  } as const;
  const text = value === null || value === undefined ? "" : String(value);
  const masked = !!item.format_mask;

  let control: ReactNode;
  switch (item.type) {
    case "textarea":
      control = <textarea {...common} rows={3} value={text} onChange={(e) => onChange(e.target.value)} />;
      break;
    case "checkbox":
      control = (
        <input
          {...common}
          type="checkbox"
          className="h-4 w-4"
          checked={value === true}
          onChange={(e) => onChange(e.target.checked)}
        />
      );
      break;
    case "select":
    case "lov": {
      const initial: LovPage =
        item.lov && "static" in item.lov
          ? { entries: item.lov.static, has_more: false }
          : (lov ?? { entries: [], has_more: false });
      control = (
        <ListControl
          common={common}
          label={label}
          text={text}
          initial={initial}
          searchable={!readOnly && initial.has_more}
          onSearch={onSearch}
          onChange={onChange}
        />
      );
      break;
    }
    case "display_only":
      control = (
        <output id={name} className="block py-2 text-sm text-slate-700">
          {text === "" ? "—" : text}
        </output>
      );
      break;
    default: {
      const type = masked ? "text" : item.type === "number" ? "number" : item.type === "date" ? "date" : "text";
      control = (
        <input
          {...common}
          type={type}
          inputMode={item.type === "number" ? "decimal" : undefined}
          value={text}
          onChange={(e) => onChange(e.target.value)}
        />
      );
    }
  }

  return (
    <div className="flex flex-col gap-1" data-item={name}>
      <label htmlFor={name} className="text-sm font-medium text-slate-700">
        {label}
        {item.required && (
          <span className="ml-0.5 text-rose-600" aria-label="required">
            *
          </span>
        )}
      </label>
      {control}
      {error && (
        <p id={`${name}-error`} className="text-xs text-rose-700">
          {error}
        </p>
      )}
      {item.help_text && (
        <p id={`${name}-help`} className="text-xs text-slate-500">
          {item.help_text}
        </p>
      )}
    </div>
  );
}

/**
 * A select whose options come from a static or table list of values. A long table list
 * (`has_more`) gets a search box that asks the server for matching labels; the selected
 * entry always stays in the options.
 */
function ListControl({
  common,
  label,
  text,
  initial,
  searchable,
  onSearch,
  onChange,
}: {
  common: SelectHTMLAttributes<HTMLSelectElement> & { id: string };
  label: string;
  text: string;
  initial: LovPage;
  searchable: boolean;
  onSearch: (search: string) => Promise<LovSearchOutcome>;
  onChange: (value: ItemValue) => void;
}) {
  const [list, setList] = useState<LovPage>(initial);
  const [selected, setSelected] = useState<LovEntry | undefined>(() =>
    initial.entries.find((o) => String(o.value) === text),
  );
  const [search, setSearch] = useState("");
  const [message, setMessage] = useState<string | null>(null);
  const [searching, startSearch] = useTransition();
  const known = list.entries.some((o) => String(o.value) === text);
  // The current value keeps its label when a search no longer lists it.
  const current = !known && text !== "" ? (selected ?? { value: text, label: text }) : undefined;

  const runSearch = () =>
    startSearch(async () => {
      const outcome = await onSearch(search);
      if (!outcome.ok) {
        setMessage(outcome.message);
        return;
      }
      setList(outcome.lov);
      setMessage(
        outcome.lov.entries.length === 0
          ? "No matches."
          : outcome.lov.has_more
            ? `Showing the first ${outcome.lov.entries.length} matches. Type more to narrow the list.`
            : `${outcome.lov.entries.length} matches.`,
      );
    });

  return (
    <div className="flex flex-col gap-2">
      {searchable && (
        <div className="flex gap-2">
          <input
            type="search"
            aria-label={`Search ${label}`}
            aria-controls={common.id}
            value={search}
            maxLength={200}
            disabled={common.disabled || searching}
            onChange={(e) => setSearch(e.target.value)}
            onKeyDown={(e) => {
              if (e.key === "Enter") {
                e.preventDefault();
                runSearch();
              }
            }}
            className="w-full rounded-md border border-slate-300 bg-white px-3 py-1.5 text-sm"
          />
          <button
            type="button"
            onClick={runSearch}
            disabled={common.disabled || searching}
            className="rounded-md border border-slate-300 bg-white px-3 py-1.5 text-sm hover:bg-slate-50 disabled:opacity-50"
          >
            Search
          </button>
        </div>
      )}
      <select
        {...common}
        value={text}
        onChange={(e) => {
          setSelected(list.entries.find((o) => String(o.value) === e.target.value));
          onChange(e.target.value);
        }}
      >
        <option value="">—</option>
        {current && <option value={text}>{current.label}</option>}
        {list.entries.map((entry) => (
          <option key={String(entry.value)} value={String(entry.value)}>
            {entry.label}
          </option>
        ))}
      </select>
      {message && (
        <p role="status" className="text-xs text-slate-500">
          {message}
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

function FormButtons({
  region,
  appSlug,
  pagePaths,
  pending,
  bound,
  onRun,
}: {
  region: Region;
  appSlug: string;
  pagePaths: Record<string, string>;
  pending: boolean;
  /** Whether the form shows an existing record; a new record has nothing to delete. */
  bound: boolean;
  onRun: (button: Button) => void;
}) {
  const buttons = region.buttons ?? [];
  if (buttons.length === 0) return null;
  return (
    <div className="mt-4 flex flex-wrap gap-2">
      {buttons.map((button) => {
        const label = button.label ?? humanize(button.name);
        const className = `inline-flex items-center rounded-md px-3 py-1.5 text-sm font-medium disabled:opacity-50 ${
          buttonStyles[button.style ?? (button.action === "delete" ? "danger" : "secondary")]
        }`;
        if (button.action === "delete" && !bound) return null;
        if (button.action === "navigate") {
          const target = button.target_page ? pagePaths[button.target_page] : undefined;
          return target === undefined ? null : (
            <Link key={button.name} href={runtimeHref(appSlug, target)} className={className} data-button={button.name}>
              {label}
            </Link>
          );
        }
        return (
          <button
            key={button.name}
            type="button"
            className={className}
            disabled={pending}
            data-button={button.name}
            onClick={() => onRun(button)}
          >
            {label}
          </button>
        );
      })}
    </div>
  );
}
