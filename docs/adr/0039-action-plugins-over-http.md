# ADR-0039: Action plugins are signed HTTP calls, declared in a manifest and granted by an administrator

- Status: Accepted
- Date: 2026-12-30

## Context

Session 27 of Phase 4 covers E12-001 (#69: a plugin manifest, a permission model such as
`outbound_http`, and action plugins first; acceptance: an example WhatsApp/email action plugin works
with its declared permissions only), and two Builder follow-ups: moving components between regions
and renaming ids (#130), and inspector editors for report sort, query builder sources and dynamic
action steps (#131).

The blueprint plans HTTP/webhook plugins first and WASM plugins later. The server already has a
guarded outbound HTTP client (ADR-0028: https only, private addresses refused, no redirects), Standard
Webhooks signatures (ADR-0028) and a job queue with retries (ADR-0026). Dynamic actions run on the
server on submit (ADR-0021), but only `set_value` was allowed there.

## Decision

### Plugins

1. **A manifest declares, an administrator grants.** A plugin is a manifest
   (`schema/plugin/v1/plugin.schema.json`, `manifest_version: 1`): a dotted lowercase `id`, a
   semver `version`, `type: action` (the only type for now), the RustAPEX versions it supports as a
   semver requirement, the `permissions` it asks for, the `hosts` its endpoint may be on (up to 10), and up
   to 50 `actions`, each with up to 20 typed inputs (`string` with a length limit, `number`,
   `boolean`; required or not). Unknown properties are refused. The server checks the manifest
   again in Rust, including that its own version meets the requirement.
2. **Three permissions.** `outbound_http` (the server may call the endpoint; every action plugin
   needs it), `item_values` (inputs may bind page items) and `user_identity` (inputs may bind
   `APP_USER`, and requests carry the user name and email). Without `user_identity` a request
   names no user. On install the administrator grants a subset of what the manifest declares, which
   must include `outbound_http`. An updated manifest that stops declaring a permission takes the
   grant away.
3. **The endpoint is checked twice.** On install and update it must pass the outbound policy and be
   on one of the manifest's hosts (`*.` suffix patterns allowed); the outbound client checks it again
   when it connects. A request the policy refuses is recorded as `refused` and not retried.
4. **Managing plugins is an ADMIN right.** New permission and token scope `plugins:manage`:
   `/api/v1/plugins` (list, install, show, change, enable or disable, remove, rotate the secret,
   invocations) and `rustapex plugin …`. Listing needs a platform role; writes and invocations need
   `plugins:manage`. Installs, changes, removals and secret rotations are audited, never with the
   secret. A server holds at most 50 plugins.

### Calling a plugin

5. **A dynamic action step, after a successful submit.** Schema 1.7 adds the step `plugin`
   (`plugin`, `action`, `inputs`, each input a `bind` or a constant `value`), allowed only in
   `submit` actions, at most 10 per page. It runs after the record is saved, only when the action's
   condition holds on the submitted values. A failure to queue it is logged and does not fail the
   submit: the plugin is a side effect, not part of the transaction.
6. **Publish checks what the server can run.** The plugin must be installed and enabled, offer the
   action and take the inputs (required ones given, constants of the right type), and it must be
   granted what the bound inputs need. So an application cannot be published with a step that would
   send data the administrator did not allow.
7. **The submit checks again.** The plugin may have changed since publish. A step whose plugin is
   disabled or removed, whose action or inputs no longer fit, or that needs a permission no longer
   granted is skipped and logged; nothing is sent. Bound values are coerced to the input types.
8. **Signed requests through the job queue.** Each call is an invocation row and a `plugin.invoke`
   job (8 attempts, about 21 minutes of backoff). The body is
   `{type: "plugin.action", timestamp, data: {plugin, plugin_version, action, inputs, application,
   page, operation, invocation_id, user?}}`, signed with the plugin's own `whsec_` secret as a
   Standard Webhook (`webhook-id` is the invocation id, so the endpoint can deduplicate). Before
   each attempt the server reads the grant again: if a permission the request needs was taken away,
   or the plugin was disabled or removed, the invocation ends as `refused` or `skipped` without a
   request.
9. **Invocations are kept** with status (`pending`, `delivered`, `failed`, `refused`, `skipped`),
   attempts, the last response status and error. They outlive the plugin (no foreign key), so an
   administrator can still see what was sent.

### Builder

10. **Items move into form and static regions.** Drag and drop and the tree's *Move to region*
    form (the keyboard alternative) move an item or a button to another region. Items go into form
    and static regions; an item with a column `source` only into another sourced form region;
    buttons into any region but breadcrumbs, workflow histories, tabs, modals, charts, KPIs and
    cards. The server checks the result like any other edit.
11. **Renames follow their references.** Region ids, item names and button names are edited in the
    inspector. Region ids are unique in the application; item and button names on their page. The
    rename rewrites the references the metadata holds: validations, dynamic action targets and
    steps, cascading list parents, query binds (including `:P10_NAME` in SQL text, matched as a
    whole word), query builder filters, plugin input binds and submit steps that name a button.
    A move or rename is one draft save, so one undo step.
12. **Row editors in the inspector.** A report's sort, a query builder's columns, filters and order,
    and a dynamic action's steps are edited as rows (add, change, reorder, remove) with columns
    from table discovery and binds from the page's items. Steps offered are those the event
    allows. SQL query sources stay read only.

## Consequences

- An example plugin (`examples/plugins/notify`, WhatsApp and email actions, a dependency-free
  Node receiver that verifies signatures) declares `outbound_http` and `item_values` only; the
  server tests show it receives the bound inputs and never the user.
- Migration `20261230000001_plugins` adds `plugins` and `plugin_invocations` and the scope
  `plugins:manage` to API tokens. Schema 1.6 → 1.7 changes nothing but `schema_version`.
- Plugins see only what a page binds, and only over https to hosts their manifest names (a
  development server may allow private hosts, over plain http too, with
  `RUSTAPEX_OUTBOUND_PRIVATE_HOSTS`). A plugin's
  answer is not read beyond its status code, so a plugin cannot change application data.
- WASM plugins, plugins that answer with values for the page, and other plugin types are later
  work.
