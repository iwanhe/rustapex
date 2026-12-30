"use client";

import Link from "next/link";
import { usePathname, useRouter } from "next/navigation";
import { useEffect, useRef, useState, useTransition, type ReactNode, type SelectHTMLAttributes } from "react";

import {
  browserSteps,
  evaluateActions,
  hiddenByAction,
  itemEnabled,
  itemShown,
  namedValues,
  pageItems,
  type ActionStep,
} from "@/lib/dynamic-actions";
import { dependents, parentValues, type LovParents } from "@/lib/cascade";
import type { Button, Item, Page, Region } from "@/lib/metadata.generated";
import { humanize, qualifiedName, runtimeHref } from "@/lib/naming";
import type { FileLink, ItemValues, LovEntry, LovPage, LovSearchOutcome, SubmitOutcome, UploadOutcome } from "@/lib/types";
import { validate, type ClientRule, type ItemValue } from "@/lib/validation";

import { usePageActions } from "./page-actions";

/** The page state a form region is bound to (from `GET …/page/state`). */
export interface FormBinding {
  /** Id of the form region the state belongs to. */
  regionId: string;
  /** Changes with every server render of the page, so a new binding starts a fresh form. */
  instance: string;
  key: string | null;
  items: ItemValues;
  rules: ClientRule[];
  /** First entries of each table or query list, by qualified name (E06-012, #124). */
  lovs: Record<string, LovPage>;
  /** Items whose list follows other items the user can change (#122): item → parents. */
  lovParents?: LovParents;
  /**
   * A form without a data source (#123): its values stay in the page state, where the page's
   * query reports read them, so a submit reloads the page instead of saving a record.
   */
  filter?: boolean;
  locale: string | null;
  /** The file of each file item that holds one, with its signed link (E06-015). */
  files?: Record<string, FileLink>;
  /** Server Action that uploads a file for a file item (E06-015). */
  upload?: (formData: FormData) => Promise<UploadOutcome>;
  /** Server Action that submits the page. */
  submit: (slug: string, path: string, button: string, items: ItemValues) => Promise<SubmitOutcome>;
  /** Server Action that searches an item's list of values by label, for its parents' values. */
  searchLov: (
    slug: string,
    path: string,
    item: string,
    search: string,
    parents?: Record<string, string>,
  ) => Promise<LovSearchOutcome>;
}

interface Props {
  region: Region;
  page: Page;
  appSlug: string;
  pagePaths: Record<string, string>;
  binding: FormBinding;
}

type Notice = { kind: "success" | "error"; text: string; details?: string[] } | null;

/** Items the user may ever change; whether they may *now* is up to the dynamic actions. */
function editable(item: Item): boolean {
  return !item.read_only && item.type !== "display_only" && item.type !== "hidden";
}

/**
 * An editable form region (E04-007/E04-011): controls bound to the server-side page state,
 * client-side validation with the server's rules (E04-012) and submit buttons. The page's
 * dynamic actions (E04-006, ADR-0021) run on every change: they show, hide, enable, disable
 * and set items, and the server runs the same rules again on submit. Hidden, read-only,
 * display-only, disabled and action-set items are never sent; the server keeps their values.
 */
export function EditableForm({ region, page, appSlug, pagePaths, binding }: Props) {
  const router = useRouter();
  const pathname = usePathname();
  const [values, setValues] = useState<ItemValues>(binding.items);
  // Lists reloaded for new parent values (#122), each with a version that resets its control.
  const [lists, setLists] = useState<Record<string, { lov: LovPage; version: number }>>({});
  const lovParents = binding.lovParents ?? {};
  const latestReload = useRef<Record<string, number>>({});
  const [errors, setErrors] = useState<Record<string, string>>({});
  const [notice, setNotice] = useState<Notice>(null);
  // Uploaded files not saved yet, by qualified name: shown by their name until the save.
  const [uploads, setUploads] = useState<Record<string, { name: string; size: number }>>({});
  const [files, setFiles] = useState<Record<string, FileLink>>(binding.files ?? {});
  const [pending, startTransition] = useTransition();
  const actions = usePageActions();
  const all = pageItems(page);
  const byQualified = new Map(all.map((item) => [qualifiedName(page, item), item]));

  // The page's dynamic actions over the current values (item name → canonical value).
  const named = namedValues(page, values, binding.locale);
  const { effects, values: derived } = evaluateActions(page, named);
  const items = (region.items ?? []).filter((item) => item.type !== "hidden" && itemShown(page, effects, item));
  const byName = new Map(items.map((item) => [qualifiedName(page, item), item]));
  const changeable = (item: Item) => editable(item) && itemEnabled(effects, item.name);
  const upload = binding.upload;
  const shownValue = (item: Item, name: string): ItemValue =>
    effects.set.has(item.name) ? (derived[item.name] ?? null) : (values[name] ?? null);

  // Regions the actions show or hide live outside the form.
  useEffect(() => {
    actions?.report(effects.shown);
  });

  // Alerts of `load` actions, once.
  const loaded = useRef(false);
  useEffect(() => {
    if (loaded.current || !actions) return;
    loaded.current = true;
    actions.run(browserSteps(page, "load", null, named));
  });

  /** Reloads the lists of `children` for the parent values in `next` (#122). */
  const reloadLists = (children: string[], next: ItemValues) => {
    for (const child of children) {
      // Only the newest reload of a list counts when answers arrive out of order.
      const request = (latestReload.current[child] ?? 0) + 1;
      latestReload.current[child] = request;
      void binding
        .searchLov(appSlug, page.path, child, "", parentValues(lovParents, child, next))
        .then((outcome) => {
          if (latestReload.current[child] !== request) return;
          const lov = outcome.ok ? outcome.lov : { entries: [], has_more: false };
          setLists((current) => ({ ...current, [child]: { lov, version: (current[child]?.version ?? 0) + 1 } }));
        });
    }
  };

  const setValue = (item: Item, name: string, value: ItemValue) => {
    const next = { ...values, [name]: value };
    // A list that depends on this item no longer fits: clear its value and reload it.
    const children = value === values[name] ? [] : dependents(lovParents, name);
    for (const child of children) next[child] = null;
    setValues(next);
    if (children.length > 0) reloadLists(children, next);
    setErrors((current) => {
      if (!(name in current)) return current;
      const rest = { ...current };
      delete rest[name];
      return rest;
    });
    const steps: ActionStep[] = browserSteps(page, "change", item.name, evaluateActions(page, namedValues(page, next, binding.locale)).values);
    if (steps.length > 0) actions?.run(steps);
  };

  const run = (button: Button) => {
    if (button.action === "delete" && !window.confirm("Delete this record?")) return;
    let payload: ItemValues = {};
    if (button.action === "save" || button.action === "submit") {
      // Rules of items the actions hide do not apply: the user cannot see them.
      const rules = binding.rules.filter((rule) => {
        const item = byQualified.get(rule.item);
        return !item || !hiddenByAction(page, effects, item);
      });
      const canonical = Object.fromEntries(
        all.filter((item) => item.name in derived).map((item) => [qualifiedName(page, item), derived[item.name]]),
      );
      const found = validate(rules, canonical);
      setErrors(found);
      if (Object.keys(found).length > 0) {
        setNotice({ kind: "error", text: "Correct the highlighted items and try again." });
        return;
      }
      payload = Object.fromEntries(
        items.filter(changeable).map((item) => {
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
      if (outcome.files) {
        setFiles(outcome.files);
        setUploads({});
      }
      if (binding.filter && outcome.operation === "none" && !outcome.redirect) {
        // The page's reports read the new values from the page state: render the page again,
        // from its first page of rows.
        if (window.location.search) router.replace(pathname);
        else router.refresh();
        return;
      }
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

  // `submit` steps of dynamic actions run this form's buttons.
  useEffect(() => {
    if (!actions) return;
    actions.registerSubmit((name) => {
      const button = findButton(page, name);
      if (button) run(button);
    });
    return () => actions.registerSubmit(null);
  });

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
          const clickable = (page.actions ?? []).some((a) => a.event === "click" && a.target === item.name);
          const reloaded = lists[name];
          const field = (
            <Field
              key={reloaded ? `${item.name}#${reloaded.version}` : item.name}
              item={item}
              name={name}
              value={shownValue(item, name)}
              error={errors[name]}
              disabled={pending}
              readOnly={!changeable(item)}
              lov={reloaded?.lov ?? binding.lovs[name]}
              file={
                item.type === "file"
                  ? {
                      appSlug,
                      stored: values[name] === files[name]?.id ? files[name] : undefined,
                      uploaded: uploads[name],
                      onUpload: upload
                        ? async (file: File) => {
                            const data = new FormData();
                            data.set("slug", appSlug);
                            data.set("path", page.path);
                            data.set("item", name);
                            data.set("file", file);
                            const outcome = await upload(data);
                            if (!outcome.ok) {
                              setErrors((current) => ({ ...current, [name]: outcome.message }));
                              return;
                            }
                            setUploads((current) => ({ ...current, [name]: { name: outcome.name, size: outcome.size } }));
                            setValue(item, name, outcome.id);
                          }
                        : undefined,
                    }
                  : undefined
              }
              onSearch={(search) =>
                binding.searchLov(appSlug, page.path, name, search, parentValues(lovParents, name, values))
              }
              onChange={(v) => setValue(item, name, v)}
            />
          );
          return clickable && actions ? (
            <div key={item.name} data-action-item={name} onClick={() => actions.click(item.name, derived)}>
              {field}
            </div>
          ) : (
            field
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

function findButton(page: Page, name: string): Button | undefined {
  const walk = (regions: Region[]): Button | undefined => {
    for (const r of regions) {
      const found = (r.buttons ?? []).find((b) => b.name === name) ?? walk(r.regions ?? []);
      if (found) return found;
    }
    return undefined;
  };
  return walk(page.regions ?? []);
}

function Field({
  item,
  name,
  value,
  error,
  disabled,
  readOnly,
  lov,
  file,
  onSearch,
  onChange,
}: {
  item: Item;
  name: string;
  value: ItemValue;
  error?: string;
  disabled: boolean;
  /** Not changeable now: read-only or display-only, or disabled or set by a dynamic action. */
  readOnly: boolean;
  /** Table or query list entries from the page state; static lists come from the metadata. */
  lov?: LovPage;
  /** File items (E06-015): the stored file, a new upload and how to upload. */
  file?: FileProps;
  onSearch: (search: string) => Promise<LovSearchOutcome>;
  onChange: (value: ItemValue) => void;
}) {
  const label = item.label ?? humanize(item.name);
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
    case "file":
      control = (
        <FileControl
          id={name}
          item={item}
          file={file}
          readOnly={readOnly}
          disabled={disabled}
          describedBy={describedBy || undefined}
          invalid={!!error}
          onClear={() => onChange(null)}
          hasValue={text !== ""}
        />
      );
      break;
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
  primary: "bg-primary text-on-primary hover:opacity-90",
  secondary: "border border-slate-300 bg-white text-slate-800 hover:bg-slate-50",
  danger: "bg-danger text-on-primary hover:opacity-90",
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

interface FileProps {
  appSlug: string;
  /** The stored file the item holds, with its signed link. */
  stored?: FileLink;
  /** A file uploaded in this form and not saved yet. */
  uploaded?: { name: string; size: number };
  onUpload?: (file: File) => Promise<void>;
}

/** A file's size for people: `840 KB`, `2.4 MB`. */
export function fileSize(bytes: number): string {
  if (bytes < 1024 * 1024) return `${Math.max(1, Math.ceil(bytes / 1024))} KB`;
  return `${(Math.round((bytes / (1024 * 1024)) * 10) / 10).toString()} MB`;
}

/** The download address of a stored file, through the web app (`/files/{slug}/{id}`). */
export function fileHref(appSlug: string, file: FileLink): string {
  const query = new URLSearchParams({ expires: String(file.expires), signature: file.signature });
  return `/files/${encodeURIComponent(appSlug)}/${encodeURIComponent(file.id)}?${query.toString()}`;
}

/**
 * A file item (E06-015): the stored file as a download link, or the file just uploaded, and a
 * file chooser. The browser's `accept` only filters the chooser; the server checks the
 * content, the type and the size of every upload.
 */
function FileControl({
  id,
  item,
  file,
  readOnly,
  disabled,
  describedBy,
  invalid,
  hasValue,
  onClear,
}: {
  id: string;
  item: Item;
  file?: FileProps;
  readOnly: boolean;
  disabled: boolean;
  describedBy?: string;
  invalid: boolean;
  hasValue: boolean;
  onClear: () => void;
}) {
  const [busy, setBusy] = useState(false);
  const accept = (item.file?.accept ?? []).join(",") || undefined;
  const current = file?.uploaded ? (
    <span className="text-sm text-slate-700">
      {file.uploaded.name} <span className="text-slate-500">({fileSize(file.uploaded.size)}, not saved yet)</span>
    </span>
  ) : file?.stored ? (
    <a
      href={fileHref(file.appSlug, file.stored)}
      download={file.stored.name}
      rel="noopener"
      className="text-sm text-sky-700 underline hover:text-sky-900"
    >
      {file.stored.name} <span className="text-slate-500">({fileSize(file.stored.size)})</span>
    </a>
  ) : (
    <span className="text-sm text-slate-500">{hasValue ? "A file is attached." : "No file."}</span>
  );
  return (
    <div className="flex flex-col gap-2" data-file-item={id}>
      {current}
      {!readOnly && file?.onUpload && (
        <div className="flex items-center gap-3">
          <input
            id={id}
            type="file"
            accept={accept}
            disabled={disabled || busy}
            aria-invalid={invalid || undefined}
            aria-describedby={describedBy}
            aria-busy={busy}
            className="text-sm text-slate-700 file:mr-3 file:rounded-md file:border file:border-slate-300 file:bg-white file:px-3 file:py-1.5 file:text-sm"
            onChange={(event) => {
              const chosen = event.target.files?.[0];
              event.target.value = "";
              if (!chosen || !file.onUpload) return;
              setBusy(true);
              void file.onUpload(chosen).finally(() => setBusy(false));
            }}
          />
          {hasValue && (
            <button
              type="button"
              disabled={disabled || busy}
              onClick={onClear}
              className="text-sm text-rose-700 hover:underline disabled:opacity-50"
            >
              Remove
            </button>
          )}
        </div>
      )}
    </div>
  );
}
