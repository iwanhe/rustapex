"use server";

import { revalidatePath } from "next/cache";
import { redirect } from "next/navigation";

import {
  ApiError,
  createApplication,
  generatePages,
  getApplication,
  getDefinition,
  getSession,
  proposeWithAi,
  publishApplication,
  removeAttribute,
  requeueJob,
  rollbackApplication,
  saveDraft,
  setAttribute,
} from "@/lib/api";
import {
  addNavigationItem,
  addPage,
  deletePage,
  duplicatePage,
  issuesByField,
  moveNavigationItem,
  newApplication,
  removeNavigationItem,
  setHomePage,
  setNavigationType,
  updateNavigationItem,
  updatePage,
  type Definition,
  type Edit,
  type NavigationType,
  type PageType,
} from "@/lib/builder/definition";
import {
  addComponent,
  duplicateComponent,
  formatRef,
  moveComponent,
  moveComponentInto,
  moveComponentTo,
  parseRef,
  removeComponent,
  type ComponentKind,
  type DesignEdit,
} from "@/lib/builder/design";
import { diffDefinitions, diffLines, hunks } from "@/lib/builder/diff";
import { restoreDefinition } from "@/lib/builder/history";
import {
  addUserAttribute,
  policyFromForm,
  removeRowPolicy,
  removeUserAttribute,
  saveRowPolicy,
  splitValues,
} from "@/lib/builder/row-policies";
import { loadDiscovery } from "@/lib/builder/discovery";
import { NO_DISCOVERY, parseTab, setProperties, type Discovery } from "@/lib/builder/inspector";
import {
  editableRevision,
  type ActionState,
  type AiDraftState,
  type GenerateState,
  type NewApplicationState,
} from "@/lib/builder/state";

/**
 * Builder Server Actions (E08-002, E08-003, E08-010). They run on the Next.js server and act
 * as the signed-in user: the session cookie and its CSRF token go to the Rust server, which
 * checks the platform role (`apps:write`) and validates every document. Next.js runs Server
 * Actions only for same-origin POSTs. Every argument comes from the browser, so it is checked
 * before use.
 */

const text = (form: FormData, name: string, max = 500): string => {
  const value = form.get(name);
  return typeof value === "string" ? value.trim().slice(0, max) : "";
};

const SLUG_PARAM = /^[a-z][a-z0-9-]{0,62}$/;
const CHECKSUM = /^[0-9a-f]{64}$/;

const NEW_APP_FIELDS: Record<string, string> = {
  "/application/name": "name",
  "/application/slug": "slug",
  "/application/id": "id",
  "/application/description": "description",
  "/application/settings/theme": "theme",
  "/application/settings/timezone": "timezone",
  "/application/settings/locale": "locale",
};

async function csrfToken(): Promise<string | null> {
  const session = await getSession().catch(() => null);
  return session?.csrf_token ?? null;
}

function failure(error: unknown, fallback: string): ActionState {
  if (error instanceof ApiError) {
    if (error.status === 412) {
      return {
        status: "error",
        message: "Someone else changed this application since you opened it. Reload the page and apply your change again.",
        issues: [],
        requestId: error.requestId,
      };
    }
    return { status: "error", message: error.message, issues: error.issues, requestId: error.requestId };
  }
  console.error(fallback, error);
  return { status: "error", message: fallback, issues: [] };
}

// --- create application (E08-002) ------------------------------------------------------

export async function createApplicationAction(_prev: NewApplicationState, form: FormData): Promise<NewApplicationState> {
  const values = {
    name: text(form, "name", 200),
    slug: text(form, "slug", 100),
    id: text(form, "id", 100),
    description: text(form, "description", 2000),
    theme: text(form, "theme", 100),
    timezone: text(form, "timezone", 100),
    locale: text(form, "locale", 20),
    authentication: form.get("authentication") === "on",
  };
  const token = await csrfToken();
  if (!token) return { status: "error", message: "Your session has ended. Sign in again.", values, fieldErrors: {} };
  try {
    await createApplication(token, newApplication(values));
  } catch (error) {
    if (error instanceof ApiError) {
      // Slug and id messages come from the server: schema issues by path, duplicates as 409.
      const { fields, other } = issuesByField(error.issues, NEW_APP_FIELDS);
      if (error.status === 409) {
        if (/slug/.test(error.message)) fields.slug = error.message;
        else if (/application\.id/.test(error.message)) fields.id = error.message;
      }
      const message =
        other.length > 0
          ? other.map((i) => `${i.path || "/"}: ${i.message}`).join(" ")
          : Object.keys(fields).length > 0
            ? "Some fields need a change."
            : error.message;
      return { status: "error", message, values, fieldErrors: fields, requestId: error.requestId };
    }
    console.error("create application failed", error);
    return { status: "error", message: "The application could not be created. Try again.", values, fieldErrors: {} };
  }
  revalidatePath("/builder");
  redirect(`/builder/apps/${encodeURIComponent(values.slug)}?created=1`);
}

// --- draft edits (E08-003) -------------------------------------------------------------

/** What an edit may need besides the draft: schema discovery for the inspector (#131). */
interface EditContext {
  discovery: Discovery;
}

type Operation = (definition: Definition, form: FormData, ctx: EditContext) => Edit | DesignEdit;

const pageInput = (form: FormData) => ({
  name: text(form, "name", 200),
  page_number: Number(text(form, "page_number", 10)),
  path: text(form, "path", 200),
  type: text(form, "type", 20) as PageType,
});

const navItem = (form: FormData) => {
  const icon = text(form, "icon", 63);
  return { label: text(form, "label", 200), page: text(form, "page", 63), ...(icon ? { icon } : {}) };
};

const index = (form: FormData) => Number(text(form, "index", 6));

// Page Designer (E08-004 … E08-006): the component is named by a reference such as `item:amount`.
const IDENTIFIER = /^[a-z][a-z0-9_]{0,62}$/;
const component = (form: FormData) => parseRef(text(form, "ref", 80));
const stale = { ok: false, message: "That component no longer exists. Reload the page." } as const;

const OPERATIONS: Record<string, Operation> = {
  add_page: (d, f) => addPage(d, pageInput(f), f.get("add_to_navigation") === "on"),
  update_page: (d, f) => updatePage(d, text(f, "page_id", 63), pageInput(f)),
  duplicate_page: (d, f) => duplicatePage(d, text(f, "page_id", 63), pageInput(f)),
  delete_page: (d, f) => deletePage(d, text(f, "page_id", 63)),
  set_home_page: (d, f) => setHomePage(d, text(f, "page_id", 63)),
  add_nav_item: (d, f) => addNavigationItem(d, navItem(f)),
  update_nav_item: (d, f) => updateNavigationItem(d, index(f), navItem(f)),
  remove_nav_item: (d, f) => removeNavigationItem(d, index(f)),
  move_nav_up: (d, f) => moveNavigationItem(d, index(f), -1),
  move_nav_down: (d, f) => moveNavigationItem(d, index(f), 1),
  set_nav_type: (d, f) => setNavigationType(d, text(f, "nav_type", 20) as NavigationType),
  add_component: (d, f) =>
    addComponent(d, text(f, "page_id", 63), {
      kind: text(f, "kind", 20) as ComponentKind,
      type: text(f, "type", 40),
      selection: parseRef(text(f, "sel", 80)),
      datasource: text(f, "datasource", 63) || undefined,
      table: text(f, "table", 63) || undefined,
    }),
  move_component_up: (d, f) => {
    const ref = component(f);
    return ref ? moveComponent(d, text(f, "page_id", 63), ref, -1) : stale;
  },
  move_component_down: (d, f) => {
    const ref = component(f);
    return ref ? moveComponent(d, text(f, "page_id", 63), ref, 1) : stale;
  },
  // Drag and drop on the canvas (E08-008): `ref` takes the place of its sibling `target`.
  move_component_to: (d, f) => {
    const ref = component(f);
    const target = parseRef(text(f, "target", 80));
    return ref && target ? moveComponentTo(d, text(f, "page_id", 63), ref, target) : stale;
  },
  // Keyboard alternative to dragging an item or button into another region (#130).
  move_component_into: (d, f) => {
    const ref = component(f);
    const region = text(f, "region", 63);
    return ref && IDENTIFIER.test(region) ? moveComponentInto(d, text(f, "page_id", 63), ref, region) : stale;
  },
  remove_component: (d, f) => {
    const ref = component(f);
    return ref ? removeComponent(d, text(f, "page_id", 63), ref) : stale;
  },
  duplicate_component: (d, f) => {
    const ref = component(f);
    return ref ? duplicateComponent(d, text(f, "page_id", 63), ref) : stale;
  },
  // Security tab (E07-015): row policies and the attribute names they compare with.
  save_row_policy: (d, f) => saveRowPolicy(d, text(f, "original", 63) || null, policyFromForm(f)),
  remove_row_policy: (d, f) => removeRowPolicy(d, text(f, "policy_id", 63)),
  add_user_attribute: (d, f) => addUserAttribute(d, text(f, "attribute", 63)),
  remove_user_attribute: (d, f) => removeUserAttribute(d, text(f, "attribute", 63)),
  // Undo and redo (E08-011): saves a snapshot the Designer kept back as the draft.
  restore_definition: (d, f) => restoreDefinition(d, f.get("definition"), text(f, "history", 10) === "redo"),
  // Inspector (E08-007): one tab's fields, named `f.<property>`.
  set_properties: (d, f, ctx) => {
    const ref = component(f);
    const tab = parseTab(text(f, "tab", 20));
    if (!ref || !tab) return stale;
    return setProperties(
      d,
      text(f, "page_id", 63),
      ref,
      tab,
      (name) => {
        const value = f.get(name);
        return typeof value === "string" ? value.slice(0, 8000) : undefined;
      },
      ctx.discovery,
    );
  },
};

/**
 * Applies one Builder edit to the draft and saves it. The edit starts from the version the
 * user was looking at (`base`, its checksum): if the draft changed since, nothing is saved.
 * The server validates the saved document; its issues come back to the form.
 */
export async function editDraftAction(_prev: ActionState, form: FormData): Promise<ActionState> {
  const { redirectTo, ...result } = await applyEdit(form);
  // A component added in the Page Designer is selected: its page reloads with `?sel=`.
  if (redirectTo) redirect(redirectTo);
  if (result.status !== "error") return result;
  // React resets a form after its action; give the fields back so a refused edit can be corrected.
  const values: Record<string, string> = {};
  for (const field of ECHOED_FIELDS) {
    const value = text(form, field, 500);
    if (value) values[field] = value;
  }
  // Inspector fields come back as sent (a cleared field included), so the tab shows the refused values.
  for (const [name, value] of form.entries()) {
    if (name.startsWith("f.") && name.length <= 80 && typeof value === "string") values[name] = value.slice(0, 8000);
  }
  return { ...result, values };
}

const ECHOED_FIELDS = [
  "op",
  "page_id",
  "index",
  "name",
  "page_number",
  "path",
  "type",
  "label",
  "page",
  "icon",
  "nav_type",
  "kind",
  "datasource",
  "table",
  "attribute",
];

async function applyEdit(form: FormData): Promise<ActionState & { redirectTo?: string }> {
  const slug = text(form, "slug", 63);
  const base = text(form, "base", 64);
  const operation = OPERATIONS[text(form, "op", 30)];
  if (!SLUG_PARAM.test(slug) || !CHECKSUM.test(base) || !operation) {
    return { status: "error", message: "The request is not valid. Reload the page.", issues: [] };
  }
  const token = await csrfToken();
  if (!token) return { status: "error", message: "Your session has ended. Sign in again.", issues: [] };
  try {
    const { versions } = await getApplication(slug);
    const revision = editableRevision(versions);
    if (!revision) return { status: "error", message: "This application has no version to edit.", issues: [] };
    const current = await getDefinition(slug, revision.revision);
    if (current.checksum !== base) return failure(new ApiError(412, "precondition_failed", ""), "");
    // The inspector's editors depend on the table discovery; build them as the page did.
    let discovery = NO_DISCOVERY;
    const pageForEdit = current.definition.pages.find((p) => p.id === text(form, "page_id", 63));
    const selection = component(form);
    if (text(form, "op", 30) === "set_properties" && pageForEdit && selection) {
      discovery = (await loadDiscovery(slug, pageForEdit, selection)).discovery;
    }
    const edit = operation(current.definition, form, { discovery });
    if (!edit.ok) return { status: "error", message: edit.message, issues: "issues" in edit ? (edit.issues ?? []) : [] };
    const saved = await saveDraft(slug, token, edit.definition, base);
    revalidatePath(`/builder/apps/${encodeURIComponent(slug)}`);
    const pageId = text(form, "page_id", 63);
    if (IDENTIFIER.test(pageId)) revalidatePath(`/builder/apps/${encodeURIComponent(slug)}/pages/${encodeURIComponent(pageId)}`);
    if ("select" in edit && edit.select && text(form, "op", 30) === "add_component" && IDENTIFIER.test(pageId)) {
      const sel = encodeURIComponent(formatRef(edit.select));
      return {
        status: "ok",
        message: edit.message,
        issues: [],
        redirectTo: `/builder/apps/${encodeURIComponent(slug)}/pages/${encodeURIComponent(pageId)}?sel=${sel}&added=1`,
      };
    }
    // A renamed component (#130) is selected by its new name.
    if ("select" in edit && edit.select && text(form, "op", 30) === "set_properties" && IDENTIFIER.test(pageId)) {
      const before = text(form, "ref", 80);
      const after = formatRef(edit.select);
      if (before !== after) {
        const tab = parseTab(text(form, "tab", 20));
        return {
          status: "ok",
          message: edit.message,
          issues: [],
          redirectTo: `/builder/apps/${encodeURIComponent(slug)}/pages/${encodeURIComponent(pageId)}?sel=${encodeURIComponent(after)}${
            tab && tab !== "general" ? `&tab=${tab}` : ""
          }&renamed=${encodeURIComponent(before.slice(before.indexOf(":") + 1))}`,
        };
      }
    }
    return {
      status: "ok",
      message: saved.unchanged ? "Nothing changed." : `${edit.message} Saved to draft r${saved.version.revision}.`,
      issues: [],
    };
  } catch (error) {
    return failure(error, "The change could not be saved. Try again.");
  }
}

// --- publish and rollback (E08-010) ----------------------------------------------------

export async function publishAction(_prev: ActionState, form: FormData): Promise<ActionState> {
  const slug = text(form, "slug", 63);
  const checksum = text(form, "checksum", 64);
  if (!SLUG_PARAM.test(slug) || !CHECKSUM.test(checksum)) {
    return { status: "error", message: "The request is not valid. Reload the page.", issues: [] };
  }
  const token = await csrfToken();
  if (!token) return { status: "error", message: "Your session has ended. Sign in again.", issues: [] };
  let revision: number;
  try {
    revision = (await publishApplication(slug, token, checksum)).version.revision;
  } catch (error) {
    return failure(error, "The draft could not be published. Try again.");
  }
  revalidatePath("/builder");
  // The publish control belongs to the draft, which is gone now: the page confirms instead.
  redirect(`/builder/apps/${encodeURIComponent(slug)}?published=${revision}`);
}

export async function rollbackAction(_prev: ActionState, form: FormData): Promise<ActionState> {
  const slug = text(form, "slug", 63);
  const revision = Number(text(form, "revision", 10));
  if (!SLUG_PARAM.test(slug) || !Number.isInteger(revision) || revision < 1) {
    return { status: "error", message: "The request is not valid. Reload the page.", issues: [] };
  }
  const token = await csrfToken();
  if (!token) return { status: "error", message: "Your session has ended. Sign in again.", issues: [] };
  try {
    const live = await rollbackApplication(slug, token, revision);
    revalidatePath(`/builder/apps/${encodeURIComponent(slug)}`);
    revalidatePath("/builder");
    return { status: "ok", message: `Revision r${live.version.revision} is live again.`, issues: [] };
  } catch (error) {
    return failure(error, "The rollback did not go through. Try again.");
  }
}

// --- background jobs (E02-008) --------------------------------------------------------

const JOB_ID = /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i;

/**
 * Queues a dead job again. The Rust server checks `jobs:manage`, refuses a job that is not
 * dead (409) and writes the audit record (`job_requeued`).
 */
export async function requeueJobAction(_prev: ActionState, form: FormData): Promise<ActionState> {
  const id = text(form, "id", 36);
  const raw = text(form, "max_attempts", 3);
  const maxAttempts = raw === "" ? undefined : Number(raw);
  if (!JOB_ID.test(id) || (maxAttempts !== undefined && (!Number.isInteger(maxAttempts) || maxAttempts < 1 || maxAttempts > 100))) {
    return { status: "error", message: "The request is not valid. Reload the page.", issues: [] };
  }
  const token = await csrfToken();
  if (!token) return { status: "error", message: "Your session has ended. Sign in again.", issues: [] };
  try {
    const job = await requeueJob(id, token, maxAttempts);
    revalidatePath("/builder/jobs");
    revalidatePath(`/builder/jobs/${id}`);
    return {
      status: "ok",
      message: `The job is queued again with ${job.max_attempts} attempt${job.max_attempts === 1 ? "" : "s"}.`,
      issues: [],
    };
  } catch (error) {
    if (error instanceof ApiError && error.status === 403) {
      return {
        status: "error",
        message: "Queueing a job again needs the jobs:manage permission (ADMIN).",
        issues: [],
        requestId: error.requestId,
      };
    }
    return failure(error, "The job could not be queued again. Try again.");
  }
}

// --- CRUD page generator (E08-012) -----------------------------------------------------

const SQL_NAME = /^[a-z_][a-z0-9_]{0,62}$/;
const SECRET = /^RUSTAPEX_DB_[A-Z0-9_]{1,50}$/;

/**
 * Adds a report page and a form page for a table to the draft. The Rust server reads the
 * table, builds the pages, validates the draft and refuses a connection secret outside
 * `RUSTAPEX_DB_*`; the checks here only turn a bad request into a message early.
 */
export async function generatePagesAction(_prev: GenerateState, form: FormData): Promise<GenerateState> {
  const slug = text(form, "slug", 63);
  const base = text(form, "base", 64);
  const datasource = text(form, "datasource", 63);
  // A picked table comes as `schema.table`; a typed one as the table alone, with its schema apart.
  const picked = text(form, "table", 130);
  const [schema, table] = picked.includes(".") ? picked.split(".", 2) : [text(form, "schema", 63), picked];
  const secret = text(form, "connection_secret", 63);
  // The detail table is in the table's schema: a picked `schema.table` keeps only the table.
  const pickedDetail = text(form, "detail", 130);
  const detail = pickedDetail.includes(".") ? pickedDetail.split(".", 2)[1] : pickedDetail;
  if (!SLUG_PARAM.test(slug) || !CHECKSUM.test(base)) {
    return { status: "error", message: "The request is not valid. Reload the page.", issues: [] };
  }
  if (!IDENTIFIER.test(datasource)) {
    return { status: "error", message: "Datasource names are lowercase letters, digits and underscores.", issues: [] };
  }
  if (!SQL_NAME.test(table ?? "") || (schema && !SQL_NAME.test(schema))) {
    return { status: "error", message: "Choose a table: lowercase letters, digits and underscores.", issues: [] };
  }
  if (detail && !SQL_NAME.test(detail)) {
    return { status: "error", message: "Choose a detail table: lowercase letters, digits and underscores.", issues: [] };
  }
  if (secret && !SECRET.test(secret)) {
    return { status: "error", message: "The connection secret must be an environment variable named RUSTAPEX_DB_….", issues: [] };
  }
  const token = await csrfToken();
  if (!token) return { status: "error", message: "Your session has ended. Sign in again.", issues: [] };
  try {
    const result = await generatePages(
      slug,
      token,
      {
        datasource,
        table: table ?? "",
        ...(schema && schema !== "public" ? { schema } : {}),
        ...(secret ? { connection_secret: secret } : {}),
        ...(detail ? { detail } : {}),
      },
      base,
    );
    revalidatePath(`/builder/apps/${encodeURIComponent(slug)}`);
    return {
      status: "ok",
      message: result.detail_region
        ? `Added a report page and a form page for ${table}, listing each record's ${detail} rows, to draft r${result.version.revision}.`
        : `Added a report page and a form page for ${table} to draft r${result.version.revision}.`,
      issues: [],
      reportPage: result.report_page,
      formPage: result.form_page,
      skipped: result.skipped,
    };
  } catch (error) {
    return failure(error, "The pages could not be generated. Try again.");
  }
}

// --- Generate with AI (E08-014, E13) ----------------------------------------------------

/** The server's limits (ADR-0042): checked here too, so a bad request never reaches it. */
const AI_PROMPT_MAX = 4000;
const AI_TABLES_MAX = 20;
/** An approved proposal comes back from the browser as JSON; a definition is far smaller. */
const AI_DOCUMENT_MAX = 4_000_000;

/**
 * Asks AI for a change of the draft and returns it for review, without saving (`save: false`).
 * The Rust server checks `ai:generate` and `apps:write`, validates the result against the
 * schema, the rules and the catalogue, and keeps AI away from datasources, sign-in, row
 * policies, the REST API and plugins. With `page`, only that page may change (E08-014).
 */
export async function proposeAiDraftAction(_prev: AiDraftState, form: FormData): Promise<AiDraftState> {
  const slug = text(form, "slug", 63);
  const base = text(form, "base", 64);
  const page = text(form, "page", 63);
  const datasource = text(form, "datasource", 63);
  const raw = form.get("prompt");
  const prompt = typeof raw === "string" ? raw.trim() : "";
  const tables = text(form, "tables", 2000)
    .split(/[\s,]+/)
    .filter(Boolean);
  const echo = { prompt: prompt.slice(0, AI_PROMPT_MAX) };
  const refuse = (message: string): AiDraftState => ({ status: "error", message, issues: [], ...echo });
  if (!SLUG_PARAM.test(slug) || !CHECKSUM.test(base) || (page && !IDENTIFIER.test(page))) {
    return refuse("The request is not valid. Reload the page.");
  }
  if (!prompt) return refuse("Describe the change you want.");
  if (prompt.length > AI_PROMPT_MAX) return refuse(`Keep the description under ${AI_PROMPT_MAX} characters.`);
  if (tables.length > AI_TABLES_MAX) return refuse(`Name at most ${AI_TABLES_MAX} tables.`);
  if (tables.some((t) => !SQL_NAME.test(t))) {
    return refuse("Table names are lowercase letters, digits and underscores, separated by commas.");
  }
  if (datasource && !IDENTIFIER.test(datasource)) {
    return refuse("Datasource names are lowercase letters, digits and underscores.");
  }
  const token = await csrfToken();
  if (!token) return refuse("Your session has ended. Sign in again.");
  try {
    const proposal = await proposeWithAi(
      slug,
      token,
      {
        prompt,
        ...(tables.length > 0 ? { tables } : {}),
        ...(datasource && tables.length > 0 ? { datasource } : {}),
        ...(page ? { page } : {}),
      },
      base,
    );
    // The diff is against the version the user looked at; the server answered 412 otherwise.
    const { versions } = await getApplication(slug);
    const editable = editableRevision(versions);
    const current = editable ? await getDefinition(slug, editable.revision) : null;
    if (!current || current.checksum !== base) {
      return refuse("Someone else changed this application since you opened it. Reload the page and ask again.");
    }
    const changes = diffDefinitions(current.definition, proposal.document);
    const pretty = (d: unknown) => JSON.stringify(d, null, 2);
    return {
      status: "ok",
      message:
        changes.length === 0
          ? "AI proposed no change to the application. Try describing it differently."
          : `AI proposed ${changes.length} change${changes.length === 1 ? "" : "s"}. Review them, then save them to the draft or discard them.`,
      issues: [],
      ...echo,
      proposal: {
        id: crypto.randomUUID(),
        base,
        document: proposal.document,
        changes,
        hunks: hunks(diffLines(pretty(current.definition), pretty(proposal.document))),
        model: proposal.ai.model,
        attempts: proposal.ai.attempts.length,
      },
    };
  } catch (error) {
    if (error instanceof ApiError) {
      const message =
        error.status === 503
          ? "AI drafts are off on this server. An administrator can turn them on (RUSTAPEX_AI_PROVIDER)."
          : error.status === 403
            ? "You may not ask AI for drafts: it needs the ai:generate permission and apps:write."
            : error.status === 429
              ? "AI is busy with other drafts. Try again in half a minute."
              : error.code === "ai_draft_invalid"
                ? "AI could not produce a valid change in three attempts, so nothing was proposed. The issues are below; try describing it differently."
                : null;
      if (message) return { status: "error", message, issues: error.issues, requestId: error.requestId, ...echo };
    }
    return { ...failure(error, "AI could not be asked. Try again."), ...echo };
  }
}

/**
 * Saves the reviewed proposal to the draft, exactly as shown, with the base checksum the
 * proposal was made from (412 when the draft changed since). The Rust server validates it again,
 * as any draft save; nothing is published.
 */
export async function applyAiDraftAction(_prev: AiDraftState, form: FormData): Promise<AiDraftState> {
  const slug = text(form, "slug", 63);
  const base = text(form, "base", 64);
  const raw = form.get("document");
  const proposalId = text(form, "proposal_id", 36);
  if (!SLUG_PARAM.test(slug) || !CHECKSUM.test(base) || typeof raw !== "string" || raw.length > AI_DOCUMENT_MAX) {
    return { status: "error", message: "The request is not valid. Reload the page.", issues: [] };
  }
  let document: Definition;
  try {
    const parsed: unknown = JSON.parse(raw);
    if (!parsed || typeof parsed !== "object" || Array.isArray(parsed)) throw new Error("not an object");
    document = parsed as Definition;
  } catch {
    return { status: "error", message: "The proposal could not be read. Ask again.", issues: [] };
  }
  const token = await csrfToken();
  if (!token) return { status: "error", message: "Your session has ended. Sign in again.", issues: [] };
  try {
    const saved = await saveDraft(slug, token, document, base);
    revalidatePath(`/builder/apps/${encodeURIComponent(slug)}`, "layout");
    return {
      status: "ok",
      message: `Saved the AI change to draft r${saved.version.revision}. Publish the draft from the application page to run it.`,
      issues: [],
      revision: saved.version.revision,
      proposalId,
    };
  } catch (error) {
    return failure(error, "The change could not be saved. Try again.");
  }
}

// --- user attribute values (E07-012, E07-015) --------------------------------------------

const ATTRIBUTE = /^[a-z][a-z0-9_]{0,62}$/;
const USERNAME = /^[A-Za-z0-9._@-]{1,128}$/;

/**
 * Sets (or, with no values, removes) one user's values of a declared attribute of the
 * published version. The server needs `roles:manage`, audits the change and applies it to the
 * user's next request.
 */
export async function setAttributeValuesAction(_prev: ActionState, form: FormData): Promise<ActionState> {
  const slug = text(form, "slug", 63);
  const name = text(form, "attribute", 63);
  const username = text(form, "username", 128).toLowerCase();
  const values = splitValues(text(form, "values", 20000));
  if (!SLUG_PARAM.test(slug) || !ATTRIBUTE.test(name)) {
    return { status: "error", message: "The request is not valid. Reload the page.", issues: [] };
  }
  if (!USERNAME.test(username)) return { status: "error", message: "Enter the user name.", issues: [] };
  const token = await csrfToken();
  if (!token) return { status: "error", message: "Your session has ended. Sign in again.", issues: [] };
  try {
    if (values.length === 0) {
      await removeAttribute(slug, token, name, username);
    } else {
      await setAttribute(slug, token, name, username, values);
    }
    revalidatePath(`/builder/apps/${encodeURIComponent(slug)}`);
    return {
      status: "ok",
      message:
        values.length === 0
          ? `Removed ${name} of ${username}. It applies to their next request.`
          : `Set ${name} of ${username} to ${values.join(", ")}. It applies to their next request.`,
      issues: [],
    };
  } catch (error) {
    if (error instanceof ApiError && error.status === 403) {
      return {
        status: "error",
        message: "Setting attribute values needs the permission to manage roles.",
        issues: [],
        requestId: error.requestId,
      };
    }
    return failure(error, "The value could not be saved. Try again.");
  }
}
