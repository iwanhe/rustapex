"use client";

import { useActionState, useState } from "react";

import { createApplicationAction } from "@/app/builder/actions";
import { suggestIdentity } from "@/lib/builder/definition";
import type { NewApplicationState } from "@/lib/builder/state";

const INITIAL: NewApplicationState = { status: "idle", message: "", fieldErrors: {} };

const input =
  "mt-1 block w-full rounded-md border border-slate-300 px-3 py-2 text-sm shadow-sm focus:border-orange-500 focus:outline-none focus:ring-1 focus:ring-orange-500 aria-[invalid=true]:border-rose-500";

/**
 * New application dialog (E08-002): name, slug, id, theme, time zone and locale. Slug and id
 * follow the name until they are edited. Every message about slug and id comes from the
 * server, which validates the document and refuses duplicates.
 */
export function NewApplicationForm({ defaultTimezone }: { defaultTimezone: string }) {
  const [state, action, pending] = useActionState(createApplicationAction, INITIAL);
  const values = state.values;
  const [name, setName] = useState(values?.name ?? "");
  const [slug, setSlug] = useState<string | null>(values?.slug ?? null);
  const [id, setId] = useState<string | null>(values?.id ?? null);
  const suggested = suggestIdentity(name);
  const errors = state.fieldErrors;

  const field = (key: string, label: string, control: React.ReactNode, hint?: string) => (
    <div>
      <label htmlFor={`app-${key}`} className="block text-sm font-medium text-slate-800">
        {label}
      </label>
      {control}
      {errors[key] ? (
        <p id={`app-${key}-error`} className="mt-1 text-xs text-rose-700">
          {errors[key]}
        </p>
      ) : (
        hint && <p className="mt-1 text-xs text-slate-500">{hint}</p>
      )}
    </div>
  );
  const described = (key: string) =>
    errors[key] ? { "aria-invalid": true, "aria-describedby": `app-${key}-error` } : {};

  return (
    <form action={action} aria-label="New application" className="flex max-w-xl flex-col gap-4">
      {state.status === "error" && (
        <div role="alert" className="rounded-md border border-rose-200 bg-rose-50 px-3 py-2 text-sm text-rose-900">
          {state.message}
          {state.requestId && (
            <span className="mt-1 block text-xs text-rose-700">
              Request ID: <code>{state.requestId}</code>
            </span>
          )}
        </div>
      )}
      {field(
        "name",
        "Name",
        <input
          id="app-name"
          name="name"
          required
          maxLength={200}
          value={name}
          onChange={(e) => setName(e.target.value)}
          className={input}
          {...described("name")}
        />,
      )}
      <div className="grid gap-4 sm:grid-cols-2">
        {field(
          "slug",
          "Slug",
          <input
            id="app-slug"
            name="slug"
            value={slug ?? suggested.slug}
            onChange={(e) => setSlug(e.target.value)}
            className={`${input} font-mono`}
            {...described("slug")}
          />,
          "Part of the URL: /apps/<slug>. It cannot be changed later.",
        )}
        {field(
          "id",
          "Application id",
          <input
            id="app-id"
            name="id"
            value={id ?? suggested.id}
            onChange={(e) => setId(e.target.value)}
            className={`${input} font-mono`}
            {...described("id")}
          />,
          "Stable identity in exports and imports. It cannot be changed later.",
        )}
      </div>
      {field(
        "description",
        "Description",
        <textarea
          id="app-description"
          name="description"
          rows={2}
          maxLength={2000}
          defaultValue={values?.description ?? ""}
          className={input}
          {...described("description")}
        />,
      )}
      <div className="grid gap-4 sm:grid-cols-3">
        {field(
          "theme",
          "Theme",
          <select id="app-theme" name="theme" defaultValue={values?.theme ?? "default"} className={input}>
            <option value="default">default</option>
          </select>,
        )}
        {field(
          "timezone",
          "Time zone",
          <input
            id="app-timezone"
            name="timezone"
            defaultValue={values?.timezone ?? defaultTimezone}
            className={input}
            {...described("timezone")}
          />,
          "e.g. Asia/Jakarta",
        )}
        {field(
          "locale",
          "Locale",
          <input
            id="app-locale"
            name="locale"
            defaultValue={values?.locale ?? "en"}
            className={input}
            {...described("locale")}
          />,
          "e.g. en or id-ID",
        )}
      </div>
      <label className="flex items-center gap-2 text-sm text-slate-800">
        <input
          type="checkbox"
          name="authentication"
          defaultChecked={values?.authentication ?? true}
          className="h-4 w-4 rounded border-slate-300"
        />
        Users must sign in to open the application
      </label>
      <div className="flex items-center gap-3">
        <button
          type="submit"
          disabled={pending}
          className="rounded-md bg-slate-900 px-4 py-2 text-sm font-medium text-white hover:bg-slate-700 disabled:opacity-60"
        >
          {pending ? "Creating…" : "Create application"}
        </button>
        <span className="text-xs text-slate-500">Creates draft r1 with a home page. Nothing is live until you publish.</span>
      </div>
    </form>
  );
}
