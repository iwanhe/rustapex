/**
 * Row policies and user attributes in the Builder (E07-015, ADR-0029, ADR-0047): pure edits of
 * `row_policies` and `application.security.user_attributes`, and the form encoding the
 * Security tab uses. The server validates every saved draft again; these functions refuse, in
 * Builder terms, what it would refuse.
 */

import type { RowCondition, RowPolicy } from "../metadata.generated";

import type { Definition, Edit } from "./definition";

export type { RowCondition, RowPolicy };

export type RowOperator = NonNullable<RowCondition["operator"]>;
export type RowAccess = "read" | "write";
/** What an `in` or `not_in` condition compares with. */
export type ConditionSource = "attribute" | "username" | "values";

export const ROW_OPERATORS: readonly RowOperator[] = ["in", "not_in", "is_null", "is_not_null"];
export const OPERATOR_LABELS: Record<RowOperator, string> = {
  in: "is one of",
  not_in: "is none of",
  is_null: "is empty",
  is_not_null: "is not empty",
};
/** The most conditions a policy may have (the schema's `maxItems`). */
export const MAX_CONDITIONS = 10;

const IDENTIFIER = /^[a-z][a-z0-9_]*$/;
const COLUMN = /^[A-Za-z_][A-Za-z0-9_$]{0,62}$/;
const ROLE = /^[A-Z][A-Z0-9_]{0,62}$/;
const MAX_VALUES = 100;
const MAX_VALUE = 200;

/** The user's entry for one condition, as typed. */
export interface ConditionInput {
  column: string;
  operator: RowOperator;
  source: ConditionSource;
  attribute: string;
  /** Fixed values, one per line or separated by commas. */
  values: string;
}

/** The user's entry for one policy, as typed. */
export interface PolicyInput {
  id: string;
  description: string;
  datasource: string;
  schema: string;
  table: string;
  read: boolean;
  write: boolean;
  bypassRoles: string[];
  conditions: ConditionInput[];
}

export const takesValues = (operator: RowOperator) => operator === "in" || operator === "not_in";

/** What a policy limits, in words. */
export function accessLabel(policy: RowPolicy): string {
  const to: string[] = policy.applies_to ?? [];
  if (to.length === 1) return to[0] === "read" ? "Reading only" : "Writing only";
  return "Reading and writing";
}

/** One condition in words, e.g. `department is one of the user's department`. */
export function describeCondition(c: RowCondition): string {
  const operator = c.operator ?? "in";
  const what = OPERATOR_LABELS[operator];
  if (!takesValues(operator)) return `${c.column} ${what}`;
  if (c.attribute) return `${c.column} ${what} the user's ${c.attribute}`;
  if (c.username) return `${c.column} ${what} the user's name`;
  return `${c.column} ${what} ${(c.values ?? []).join(", ")}`;
}

/** A policy as the form shows it. */
export function policyInput(policy: RowPolicy): PolicyInput {
  const to: string[] = policy.applies_to ?? [];
  return {
    id: policy.id,
    description: policy.description ?? "",
    datasource: policy.datasource,
    schema: policy.schema ?? "",
    table: policy.table,
    read: to.length === 0 || to.includes("read"),
    write: to.length === 0 || to.includes("write"),
    bypassRoles: [...(policy.bypass_roles ?? [])],
    conditions: policy.conditions.map((c) => ({
      column: c.column,
      operator: c.operator ?? "in",
      source: c.attribute ? "attribute" : c.username ? "username" : "values",
      attribute: c.attribute ?? "",
      values: (c.values ?? []).join("\n"),
    })),
  };
}

/** An empty policy for the "add" form: the first datasource, one condition. */
export function emptyPolicy(definition: Definition): PolicyInput {
  return {
    id: "",
    description: "",
    datasource: Object.keys(definition.datasources ?? {})[0] ?? "",
    schema: "",
    table: "",
    read: true,
    write: true,
    bypassRoles: [],
    conditions: [emptyCondition(definition)],
  };
}

export function emptyCondition(definition: Definition): ConditionInput {
  const attribute = definition.application.security?.user_attributes?.[0] ?? "";
  return { column: "", operator: "in", source: attribute ? "attribute" : "values", attribute, values: "" };
}

const text = (form: FormData, name: string, max: number) => {
  const v = form.get(name);
  return typeof v === "string" ? v.trim().slice(0, max) : "";
};

/**
 * Reads a policy from the Security tab's form: `id`, `description`, `datasource`, `schema`,
 * `table`, `applies_read`, `applies_write`, repeated `bypass_role`, and per condition `n`
 * (`c<n>.column`, `c<n>.operator`, `c<n>.source`, `c<n>.attribute`, `c<n>.values`). A
 * condition without a column is left out, so an unused row of the form is not a condition.
 */
export function policyFromForm(form: FormData): PolicyInput {
  const conditions: ConditionInput[] = [];
  for (let n = 0; n < MAX_CONDITIONS; n++) {
    const column = text(form, `c${n}.column`, 63);
    if (!column) continue;
    const operator = text(form, `c${n}.operator`, 20) as RowOperator;
    const source = text(form, `c${n}.source`, 20) as ConditionSource;
    conditions.push({
      column,
      operator: ROW_OPERATORS.includes(operator) ? operator : "in",
      source: ["attribute", "username", "values"].includes(source) ? source : "values",
      attribute: text(form, `c${n}.attribute`, 63),
      values: text(form, `c${n}.values`, MAX_VALUES * (MAX_VALUE + 1)),
    });
  }
  return {
    id: text(form, "id", 63),
    description: text(form, "description", 500),
    datasource: text(form, "datasource", 63),
    schema: text(form, "schema", 63),
    table: text(form, "table", 63),
    read: form.get("applies_read") === "on",
    write: form.get("applies_write") === "on",
    bypassRoles: form
      .getAll("bypass_role")
      .filter((r): r is string => typeof r === "string")
      .map((r) => r.trim())
      .filter(Boolean),
    conditions,
  };
}

/** `a, b\nc` → `["a", "b", "c"]`: trimmed, without blanks or repeats. */
export function splitValues(raw: string): string[] {
  const values = raw
    .split(/[\n,]/)
    .map((v) => v.trim())
    .filter((v) => v.length > 0);
  return [...new Set(values)];
}

type Built = { ok: true; policy: RowPolicy; needs19: boolean } | { ok: false; message: string };

function build(definition: Definition, input: PolicyInput): Built {
  const security = definition.application.security;
  const attributes = new Set<string>(security?.user_attributes ?? []);
  const roles = new Set<string>(security?.roles ?? []);
  if (!IDENTIFIER.test(input.id) || input.id.length > 63) {
    return { ok: false, message: "The policy id must start with a lowercase letter and use only a–z, 0–9 and _." };
  }
  if (Object.keys(definition.datasources ?? {}).length === 0) {
    return { ok: false, message: "The application has no datasource yet: add one before a row policy." };
  }
  if (!(input.datasource in (definition.datasources ?? {}))) {
    return { ok: false, message: `Choose a datasource of the application; "${input.datasource}" is not one.` };
  }
  if (!COLUMN.test(input.table)) return { ok: false, message: "Enter the table the policy protects." };
  if (input.schema && !COLUMN.test(input.schema)) return { ok: false, message: "The schema name is not valid." };
  if (!input.read && !input.write) {
    return { ok: false, message: "Choose what the policy limits: reading, writing or both." };
  }
  for (const role of input.bypassRoles) {
    if (!ROLE.test(role) || !roles.has(role)) {
      return { ok: false, message: `Role ${role} is not declared in the application's security.` };
    }
  }
  if (input.conditions.length === 0) return { ok: false, message: "Add at least one condition." };
  if (input.conditions.length > MAX_CONDITIONS) {
    return { ok: false, message: `A policy has at most ${MAX_CONDITIONS} conditions.` };
  }

  let needs19 = input.read !== input.write;
  const conditions: RowCondition[] = [];
  for (const [i, c] of input.conditions.entries()) {
    const at = `Condition ${i + 1}`;
    if (!COLUMN.test(c.column)) return { ok: false, message: `${at}: enter a column name.` };
    const condition: RowCondition = { column: c.column };
    if (c.operator !== "in") {
      condition.operator = c.operator;
      needs19 = true;
    }
    if (takesValues(c.operator)) {
      if (c.source === "attribute") {
        if (!attributes.has(c.attribute)) {
          return { ok: false, message: `${at}: declare the user attribute "${c.attribute}" first.` };
        }
        condition.attribute = c.attribute;
      } else if (c.source === "username") {
        condition.username = true;
      } else {
        const values = splitValues(c.values);
        if (values.length === 0) return { ok: false, message: `${at}: enter at least one value.` };
        if (values.length > MAX_VALUES) return { ok: false, message: `${at}: at most ${MAX_VALUES} values.` };
        const long = values.find((v) => v.length > MAX_VALUE);
        if (long) return { ok: false, message: `${at}: a value has more than ${MAX_VALUE} characters.` };
        condition.values = values as [string, ...string[]];
        needs19 = true;
      }
    }
    conditions.push(condition);
  }

  const policy: RowPolicy = {
    id: input.id,
    ...(input.description ? { description: input.description } : {}),
    datasource: input.datasource,
    ...(input.schema ? { schema: input.schema } : {}),
    table: input.table,
    ...(input.read !== input.write ? { applies_to: [input.read ? "read" : "write"] as ["read" | "write"] } : {}),
    ...(input.bypassRoles.length > 0 ? { bypass_roles: [...new Set(input.bypassRoles)] as [string, ...string[]] } : {}),
    conditions: conditions as RowPolicy["conditions"],
  };
  return { ok: true, policy, needs19 };
}

const VERSIONS = ["1.0", "1.1", "1.2", "1.3", "1.4", "1.5", "1.6", "1.7", "1.8", "1.9", "1.10", "1.11"];

/**
 * Moves a document older than 1.9 to schema 1.9 as `rustapex_metadata::upgrade` would: the one
 * step that changes data (1.5 → 1.6) resets a `settings.theme` that named no theme. A newer
 * document is left as it is.
 */
function upgradeTo19(definition: Definition): void {
  const at = VERSIONS.indexOf(definition.schema_version);
  if (at < 0 || at >= VERSIONS.indexOf("1.9")) return;
  const settings = definition.application.settings;
  if (at < VERSIONS.indexOf("1.6") && settings?.theme && settings.theme !== "default") {
    settings.theme = "default";
  }
  definition.schema_version = "1.9";
}

/** Whether the document is older than row policies (1.3), which the Builder then moves to 1.9. */
const beforeRowPolicies = (definition: Definition) =>
  VERSIONS.indexOf(definition.schema_version) < VERSIONS.indexOf("1.3");

/**
 * Adds a policy, or replaces the one named `original`. A policy that limits only reading or
 * only writing, or uses another operator or fixed values, needs schema 1.9: the draft is
 * moved there, which changes nothing else in it.
 */
export function saveRowPolicy(definition: Definition, original: string | null, input: PolicyInput): Edit {
  const built = build(definition, input);
  if (!built.ok) return built;
  const next = structuredClone(definition);
  const policies = next.row_policies ?? [];
  const at = original === null ? -1 : policies.findIndex((p) => p.id === original);
  if (original !== null && at < 0) return { ok: false, message: "That policy no longer exists. Reload the page." };
  if (policies.some((p, i) => p.id === built.policy.id && i !== at)) {
    return { ok: false, message: `A policy named ${built.policy.id} already exists.` };
  }
  if (built.needs19 || beforeRowPolicies(next)) upgradeTo19(next);
  if (at >= 0) policies[at] = built.policy;
  else policies.push(built.policy);
  next.row_policies = policies;
  return {
    ok: true,
    definition: next,
    message: at >= 0 ? `Policy ${built.policy.id} updated.` : `Policy ${built.policy.id} added.`,
  };
}

export function removeRowPolicy(definition: Definition, id: string): Edit {
  const policies = definition.row_policies ?? [];
  if (!policies.some((p) => p.id === id)) return { ok: false, message: "That policy no longer exists. Reload the page." };
  const next = structuredClone(definition);
  const rest = policies.filter((p) => p.id !== id);
  if (rest.length > 0) next.row_policies = rest;
  else delete next.row_policies;
  return { ok: true, definition: next, message: `Policy ${id} removed.` };
}

/**
 * Declares a user attribute name (`department`) so policies can compare with it and
 * administrators can give users values.
 */
export function addUserAttribute(definition: Definition, name: string): Edit {
  if (!IDENTIFIER.test(name) || name.length > 63) {
    return { ok: false, message: "An attribute name starts with a lowercase letter and uses only a–z, 0–9 and _." };
  }
  const declared: string[] = definition.application.security?.user_attributes ?? [];
  if (declared.includes(name)) return { ok: false, message: `Attribute ${name} is already declared.` };
  const next = structuredClone(definition);
  if (beforeRowPolicies(next)) upgradeTo19(next);
  const names = [...declared, name] as NonNullable<NonNullable<Definition["application"]["security"]>["user_attributes"]>;
  next.application.security = { ...next.application.security, user_attributes: names };
  return { ok: true, definition: next, message: `Attribute ${name} declared.` };
}

/** Removes a declared attribute name; refused while a policy compares with it. */
export function removeUserAttribute(definition: Definition, name: string): Edit {
  const declared: string[] = definition.application.security?.user_attributes ?? [];
  if (!declared.includes(name)) return { ok: false, message: "That attribute is not declared. Reload the page." };
  const users = (definition.row_policies ?? []).filter((p) => p.conditions.some((c) => c.attribute === name));
  if (users.length > 0) {
    return {
      ok: false,
      message: `Attribute ${name} is used by ${users.map((p) => p.id).join(", ")}. Change those policies first.`,
    };
  }
  const next = structuredClone(definition);
  const rest = declared.filter((a) => a !== name);
  const security = { ...next.application.security };
  if (rest.length > 0) security.user_attributes = rest as typeof security.user_attributes;
  else delete security.user_attributes;
  next.application.security = security;
  return { ok: true, definition: next, message: `Attribute ${name} removed.` };
}
