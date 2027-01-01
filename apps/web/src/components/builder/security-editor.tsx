"use client";

import { useActionState, useState } from "react";

import { editDraftAction, setAttributeValuesAction } from "@/app/builder/actions";
import type { AttributeList } from "@/lib/api";
import type { Definition } from "@/lib/builder/definition";
import {
  MAX_CONDITIONS,
  OPERATOR_LABELS,
  ROW_OPERATORS,
  accessLabel,
  describeCondition,
  emptyCondition,
  emptyPolicy,
  policyInput,
  takesValues,
  type ConditionInput,
  type PolicyInput,
  type RowOperator,
} from "@/lib/builder/row-policies";
import { IDLE, type ActionState } from "@/lib/builder/state";

import { ActionFeedback } from "./feedback";
import { UndoBar, useUndo } from "./undo";

interface Props {
  slug: string;
  /** Checksum of the version shown; edits are refused when it changed (412). */
  base: string;
  definition: Definition;
  canWrite: boolean;
  /** Attribute values of the published version; `null` before the first publish. */
  attributes: AttributeList | null;
}

const input =
  "block rounded-md border border-slate-300 px-2 py-1 text-sm focus:border-orange-500 focus:outline-none focus:ring-1 focus:ring-orange-500";
const button = "rounded-md border border-slate-300 px-2 py-1 text-xs font-medium hover:bg-slate-100 disabled:opacity-50";
const label = "text-xs font-medium text-slate-700";

/**
 * Security tab (E07-015): row policies (what each limits, its conditions, the roles it does not
 * limit), the user attribute names they compare with, and the users' values of those
 * attributes. Policy and attribute edits are saved to the draft like every Builder edit and
 * are one undo step each; values are set on the published application at once.
 */
export function SecurityEditor({ slug, base, definition, canWrite, attributes }: Props) {
  const [state, action, pending] = useActionState(editDraftAction, IDLE);
  const undo = useUndo(slug, base, definition, canWrite, state.status === "error" ? state : undefined);
  const [open, setOpen] = useState<{ id: string | null; at: ActionState } | null>(null);
  const isOpen = (id: string | null) => open !== null && open.id === id && (open.at === state || state.status === "error");
  const policies = definition.row_policies ?? [];
  const declared = definition.application.security?.user_attributes ?? [];
  const roles = definition.application.security?.roles ?? [];

  const hidden = (op: string) => (
    <>
      <input type="hidden" name="slug" value={slug} />
      <input type="hidden" name="base" value={base} />
      <input type="hidden" name="op" value={op} />
    </>
  );

  return (
    <div className="flex flex-col gap-8" onSubmitCapture={canWrite ? undo.onSubmit : undefined}>
      <section aria-labelledby="policies-title" className="flex flex-col gap-3">
        <div className="flex items-center justify-between">
          <h2 id="policies-title" className="text-lg font-semibold">
            Row policies
          </h2>
          {canWrite && (
            <button type="button" className={button} onClick={() => setOpen(isOpen(null) ? null : { id: null, at: state })}>
              {isOpen(null) ? "Cancel" : "Add policy"}
            </button>
          )}
        </div>
        <p className="text-sm text-slate-600">
          A policy limits which rows of a table users read, change or both, everywhere in the application. Users read
          rows every reading policy admits and change rows every policy admits; a change outside is refused and audited.
        </p>
        {canWrite && (
          <UndoBar history={undo.history} pending={pending} action={action} hidden={(op) => hidden(op)} hint="Undo and redo security changes" />
        )}
        <ActionFeedback state={state} />
        {isOpen(null) && (
          <PolicyForm
            key={`new-${base}`}
            hidden={hidden("save_row_policy")}
            original={null}
            initial={emptyPolicy(definition)}
            definition={definition}
            action={action}
            pending={pending}
          />
        )}
        <ul className="divide-y divide-slate-100 rounded-lg border border-slate-200 bg-white shadow-sm" aria-label="Row policies">
          {policies.length === 0 && <li className="px-3 py-3 text-sm text-slate-500">No row policies: users see every row their pages show.</li>}
          {policies.map((p) => (
            <li key={p.id} className="flex flex-col gap-2 px-3 py-2 text-sm">
              <div className="flex flex-wrap items-center justify-between gap-2">
                <span>
                  <span className="font-medium">{p.id}</span>
                  <span className="ml-2 text-xs text-slate-500">
                    {p.datasource} · {p.schema ? `${p.schema}.` : ""}
                    {p.table} · {accessLabel(p)}
                  </span>
                </span>
                {canWrite && (
                  <span className="flex gap-2">
                    <button
                      type="button"
                      className={button}
                      onClick={() => setOpen(isOpen(p.id) ? null : { id: p.id, at: state })}
                      aria-expanded={isOpen(p.id)}
                    >
                      {isOpen(p.id) ? "Cancel" : "Edit"}
                    </button>
                    <form action={action}>
                      {hidden("remove_row_policy")}
                      <input type="hidden" name="policy_id" value={p.id} />
                      <button type="submit" disabled={pending} className={button} aria-label={`Remove policy ${p.id}`}>
                        Remove
                      </button>
                    </form>
                  </span>
                )}
              </div>
              {p.description && <p className="text-xs text-slate-600">{p.description}</p>}
              <ul className="list-disc pl-5 text-xs text-slate-700" aria-label={`Conditions of ${p.id}`}>
                {p.conditions.map((c, i) => (
                  <li key={i}>{describeCondition(c)}</li>
                ))}
              </ul>
              {p.bypass_roles && <p className="text-xs text-slate-500">Not limited for: {p.bypass_roles.join(", ")}</p>}
              {isOpen(p.id) && (
                <PolicyForm
                  key={`${p.id}-${base}`}
                  hidden={hidden("save_row_policy")}
                  original={p.id}
                  initial={policyInput(p)}
                  definition={definition}
                  action={action}
                  pending={pending}
                />
              )}
            </li>
          ))}
        </ul>
        {roles.length === 0 && policies.length > 0 && (
          <p className="text-xs text-slate-500">Declare roles in the application&apos;s security to let a role bypass a policy.</p>
        )}
      </section>

      <section aria-labelledby="attributes-title" className="flex flex-col gap-3">
        <h2 id="attributes-title" className="text-lg font-semibold">
          User attributes
        </h2>
        <p className="text-sm text-slate-600">
          Names like <code>department</code> that policies compare columns with. Administrators give each user values.
        </p>
        <ul className="flex flex-wrap gap-2" aria-label="Declared attributes">
          {declared.length === 0 && <li className="text-sm text-slate-500">No attributes declared.</li>}
          {declared.map((name) => (
            <li key={name} className="flex items-center gap-1 rounded-md border border-slate-200 bg-white px-2 py-1 text-sm">
              <code>{name}</code>
              {canWrite && (
                <form action={action}>
                  {hidden("remove_user_attribute")}
                  <input type="hidden" name="attribute" value={name} />
                  <button type="submit" disabled={pending} className="text-xs text-slate-500 hover:text-rose-700" aria-label={`Remove attribute ${name}`}>
                    ×
                  </button>
                </form>
              )}
            </li>
          ))}
        </ul>
        {canWrite && (
          <form key={`attr-${base}`} action={action} className="flex items-end gap-2" aria-label="Declare an attribute">
            {hidden("add_user_attribute")}
            <label className={label}>
              New attribute
              <input name="attribute" required maxLength={63} pattern="[a-z][a-z0-9_]*" className={`${input} mt-1 w-44 font-mono`} />
            </label>
            <button type="submit" disabled={pending} className={button}>
              Declare
            </button>
          </form>
        )}
      </section>

      <AttributeValues slug={slug} attributes={attributes} canWrite={canWrite} />
    </div>
  );
}

function PolicyForm({
  hidden,
  original,
  initial,
  definition,
  action,
  pending,
}: {
  hidden: React.ReactNode;
  original: string | null;
  initial: PolicyInput;
  definition: Definition;
  action: (form: FormData) => void;
  pending: boolean;
}) {
  const [conditions, setConditions] = useState<ConditionInput[]>(initial.conditions);
  const datasources = Object.keys(definition.datasources ?? {});
  const declared = definition.application.security?.user_attributes ?? [];
  const roles = definition.application.security?.roles ?? [];
  const update = (i: number, change: Partial<ConditionInput>) =>
    setConditions((cs) => cs.map((c, n) => (n === i ? { ...c, ...change } : c)));

  return (
    <form action={action} className="flex flex-col gap-3 rounded-md border border-slate-200 bg-slate-50 p-3" aria-label={original ? `Edit policy ${original}` : "New policy"}>
      {hidden}
      {original && <input type="hidden" name="original" value={original} />}
      <div className="flex flex-wrap gap-3">
        <label className={label}>
          Id
          <input name="id" required maxLength={63} defaultValue={initial.id} className={`${input} mt-1 w-48 font-mono`} />
        </label>
        <label className={label}>
          Datasource
          <select name="datasource" defaultValue={initial.datasource} className={`${input} mt-1`}>
            {datasources.map((d) => (
              <option key={d} value={d}>
                {d}
              </option>
            ))}
          </select>
        </label>
        <label className={label}>
          Schema (optional)
          <input name="schema" maxLength={63} defaultValue={initial.schema} className={`${input} mt-1 w-32 font-mono`} />
        </label>
        <label className={label}>
          Table
          <input name="table" required maxLength={63} defaultValue={initial.table} className={`${input} mt-1 w-48 font-mono`} />
        </label>
      </div>
      <label className={label}>
        Description (optional)
        <input name="description" maxLength={500} defaultValue={initial.description} className={`${input} mt-1 w-full`} />
      </label>
      <fieldset className="flex flex-wrap gap-4 text-sm">
        <legend className={label}>Limits</legend>
        <label className="flex items-center gap-1">
          <input type="checkbox" name="applies_read" defaultChecked={initial.read} /> Reading
        </label>
        <label className="flex items-center gap-1">
          <input type="checkbox" name="applies_write" defaultChecked={initial.write} /> Writing
        </label>
      </fieldset>
      {roles.length > 0 && (
        <fieldset className="flex flex-wrap gap-4 text-sm">
          <legend className={label}>Not limited for</legend>
          {roles.map((r) => (
            <label key={r} className="flex items-center gap-1">
              <input type="checkbox" name="bypass_role" value={r} defaultChecked={initial.bypassRoles.includes(r)} /> {r}
            </label>
          ))}
        </fieldset>
      )}
      <fieldset className="flex flex-col gap-2">
        <legend className={label}>Conditions (all must hold)</legend>
        {conditions.map((c, i) => (
          <div key={i} className="flex flex-wrap items-end gap-2" role="group" aria-label={`Condition ${i + 1}`}>
            <label className={label}>
              Column
              <input
                name={`c${i}.column`}
                required
                maxLength={63}
                value={c.column}
                onChange={(e) => update(i, { column: e.target.value })}
                className={`${input} mt-1 w-40 font-mono`}
              />
            </label>
            <label className={label}>
              Test
              <select
                name={`c${i}.operator`}
                value={c.operator}
                onChange={(e) => update(i, { operator: e.target.value as RowOperator })}
                className={`${input} mt-1`}
              >
                {ROW_OPERATORS.map((o) => (
                  <option key={o} value={o}>
                    {OPERATOR_LABELS[o]}
                  </option>
                ))}
              </select>
            </label>
            {takesValues(c.operator) && (
              <>
                <label className={label}>
                  Compared with
                  <select
                    name={`c${i}.source`}
                    value={c.source}
                    onChange={(e) => update(i, { source: e.target.value as ConditionInput["source"] })}
                    className={`${input} mt-1`}
                  >
                    <option value="attribute">the user&apos;s attribute</option>
                    <option value="username">the user&apos;s name</option>
                    <option value="values">fixed values</option>
                  </select>
                </label>
                {c.source === "attribute" && (
                  <label className={label}>
                    Attribute
                    <select
                      name={`c${i}.attribute`}
                      value={c.attribute}
                      onChange={(e) => update(i, { attribute: e.target.value })}
                      className={`${input} mt-1`}
                    >
                      {declared.length === 0 && <option value="">declare one below</option>}
                      {declared.map((a) => (
                        <option key={a} value={a}>
                          {a}
                        </option>
                      ))}
                    </select>
                  </label>
                )}
                {c.source === "values" && (
                  <label className={label}>
                    Values (comma or one per line)
                    <textarea
                      name={`c${i}.values`}
                      rows={1}
                      value={c.values}
                      onChange={(e) => update(i, { values: e.target.value })}
                      className={`${input} mt-1 w-56 font-mono`}
                    />
                  </label>
                )}
              </>
            )}
            {conditions.length > 1 && (
              <button type="button" className={button} onClick={() => setConditions((cs) => cs.filter((_, n) => n !== i))}>
                Remove condition
              </button>
            )}
          </div>
        ))}
        {conditions.length < MAX_CONDITIONS && (
          <button
            type="button"
            className={`${button} self-start`}
            onClick={() => setConditions((cs) => [...cs, emptyCondition(definition)])}
          >
            Add condition
          </button>
        )}
      </fieldset>
      <button type="submit" disabled={pending} className={`${button} self-start bg-white`}>
        {original ? "Save policy" : "Add policy"}
      </button>
    </form>
  );
}

function AttributeValues({ slug, attributes, canWrite }: { slug: string; attributes: AttributeList | null; canWrite: boolean }) {
  const [state, action, pending] = useActionState(setAttributeValuesAction, IDLE);
  if (!attributes) {
    return (
      <section aria-labelledby="values-title" className="flex flex-col gap-2">
        <h2 id="values-title" className="text-lg font-semibold">
          Users&apos; values
        </h2>
        <p className="text-sm text-slate-500">Publish the application to give users attribute values.</p>
      </section>
    );
  }
  return (
    <section aria-labelledby="values-title" className="flex flex-col gap-3">
      <h2 id="values-title" className="text-lg font-semibold">
        Users&apos; values
      </h2>
      <p className="text-sm text-slate-600">
        Values of the attributes the live version declares. A user without a value gets no rows from a policy that
        compares with it. Changes apply at once and are audited; they need the permission to manage roles.
      </p>
      <ActionFeedback state={state} />
      <table className="w-full rounded-lg border border-slate-200 bg-white text-sm shadow-sm">
        <thead className="bg-slate-50 text-left text-xs text-slate-500">
          <tr>
            <th className="px-3 py-2 font-medium">User</th>
            <th className="px-3 py-2 font-medium">Attribute</th>
            <th className="px-3 py-2 font-medium">Values</th>
          </tr>
        </thead>
        <tbody className="divide-y divide-slate-100">
          {attributes.attributes.length === 0 && (
            <tr>
              <td colSpan={3} className="px-3 py-3 text-slate-500">
                No values set.
              </td>
            </tr>
          )}
          {attributes.attributes.map((a) => (
            <tr key={`${a.username}-${a.name}`}>
              <td className="px-3 py-2">{a.username}</td>
              <td className="px-3 py-2 font-mono text-xs">{a.name}</td>
              <td className="px-3 py-2">{a.values.join(", ")}</td>
            </tr>
          ))}
        </tbody>
      </table>
      {canWrite && attributes.declared.length > 0 && (
        <form action={action} className="flex flex-wrap items-end gap-2" aria-label="Set a user's values">
          <input type="hidden" name="slug" value={slug} />
          <label className={label}>
            User name
            <input name="username" required maxLength={128} className={`${input} mt-1 w-40`} />
          </label>
          <label className={label}>
            Attribute
            <select name="attribute" className={`${input} mt-1`}>
              {attributes.declared.map((a) => (
                <option key={a} value={a}>
                  {a}
                </option>
              ))}
            </select>
          </label>
          <label className={label}>
            Values (comma separated; empty removes)
            <input name="values" maxLength={20000} className={`${input} mt-1 w-56`} />
          </label>
          <button type="submit" disabled={pending} className={button}>
            Save values
          </button>
        </form>
      )}
    </section>
  );
}
