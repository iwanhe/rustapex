# Metadata Schema

Metadata is the source of truth of every RustAPEX application. This document describes
**schema version 1.0**. The normative definition is the JSON Schema at
[`schema/metadata/v1/application.schema.json`](../schema/metadata/v1/application.schema.json)
(print it with `rustapex schema`; point your editor's YAML/JSON language server at it for
completion).

## Principles

- Stable identifiers (`application.id`, page `id`, region `id`) for object identity; human-readable
  slugs and paths for URLs.
- Explicit `schema_version` in every document.
- JSON Schema validation **plus** semantic validation (uniqueness and references).
- Draft vs published versions, each stored with a canonical form and SHA-256 checksum.
- Environment-specific configuration stays **out** of metadata: datasources reference a secret name.
- **No executable code or raw HTML** in metadata. Every object has `additionalProperties: false`;
  component and action types come from fixed allowlists.

## Hierarchy

```text
Workspace
└── Application ─── Application Version (draft | published | superseded)
    ├── Navigation
    ├── Datasources
    ├── Security (roles)
    └── Page
        ├── Region (component) ─┬─ Item
        │   └── child Regions   └─ Button
        ├── Validation
        └── Dynamic Action
```

## Document

```yaml
schema_version: "1.0"          # required, quoted
application: { … }             # required
datasources: { name: { … } }   # optional
pages: [ … ]                   # required, at least one
```

### `application`

| Field | Type | Notes |
|---|---|---|
| `id` | identifier | Stable key, e.g. `app_purchase_request`. Cannot change after creation. |
| `name` | label | Display name. |
| `slug` | slug | URL segment, e.g. `purchase-request`. Immutable. |
| `version` | semver | Your release number, e.g. `1.0.0`. |
| `description` | text | Optional. |
| `home_page` | page id | Defaults to the first page. |
| `settings` | `{theme, timezone, locale}` | e.g. `Asia/Jakarta`, `id-ID`. |
| `security` | `{authentication, roles[]}` | `authentication` defaults to **true**. Roles are `UPPER_SNAKE`. |
| `navigation` | `{type, items[]}` | `side_menu` \| `top_menu` \| `none`; items `{label, page, icon?}`. |

### `datasources`

```yaml
datasources:
  primary:
    type: postgres
    connection_secret: RUSTAPEX_DB_PRIMARY   # env var / secret name, never a URL
```

`connection_secret` **must start with `RUSTAPEX_DB_`**. The prefix separates secrets an
application may use from platform secrets (`DATABASE_URL`, `RUSTAPEX_BOOTSTRAP_API_TOKEN`), so metadata
can never point an application at the platform database. Applications that name the same secret
share one connection pool.

### `pages[]`

| Field | Type | Notes |
|---|---|---|
| `id` | identifier | Unique in the application. |
| `page_number` | 1–99999 | Unique; used for qualified item names. |
| `name` | label | |
| `path` | `/`, `/requests`, `/requests/edit` | Unique; lowercase segments. |
| `type` | enum | dashboard, report, form, detail, landing, blank, wizard, modal. |
| `layout.type` | enum | single_column (default), two_column, three_column. |
| `authorization.roles` | role[] | Roles must be declared in `application.security.roles`. |
| `regions`, `validations`, `actions` | arrays | See below. |

### Regions (components)

| `type` | Purpose | Requires `source` |
|---|---|---|
| `container` | Groups child `regions` | no |
| `region` | Titled panel with plain `text` | no |
| `alert` | Message with `variant` info/success/warning/danger | no |
| `breadcrumb` | Application › page trail | no |
| `form` | Data entry over a table | **yes** |
| `report` | Tabular data | **yes** |
| `interactive_report` | Report with search/filter/sort | **yes** |

Common fields: `id`, `title`, `text`, `column` (1–3 for multi-column layouts), `authorization`,
`items`, `buttons`, `regions` (containers only).

`source` (table source):

```yaml
source:
  datasource: primary        # must exist in `datasources`
  schema: public             # optional
  table: purchase_requests
  primary_key: id
  columns: [request_number, amount]   # if set, item `source` columns must be listed here
  order_by: [{ column: request_date, direction: desc }]
  page_size: 25
```

SQL text sources (`type: sql` with an explicit dialect) and the cross-database `query_builder`
arrive in schema **1.1** together with SQL validation and allowlisting.

### Items

| Field | Notes |
|---|---|
| `name` | identifier, unique **per page**. Qualified as `P{page_number}_{NAME}`, e.g. `P10_AMOUNT`. |
| `type` | text, textarea, number, date, checkbox, select, hidden, display_only, lov |
| `label`, `help_text` | plain text |
| `source` | column name |
| `default` | string, number, boolean or null |
| `required`, `read_only`, `hidden` | booleans |
| `format_mask` | e.g. `999G999G990` |
| `css_class` | letters, digits, `_`, `-`, spaces only |
| `lov` | `{static: [{value, label}]}` or `{datasource, table, value_column, label_column}` |
| `authorization` | roles |

### Buttons

`name` (`UPPER_SNAKE`, unique per region), `label`, `action` (save, submit, delete, cancel,
navigate), `target_page` (required for `navigate`), `style` (primary, secondary, danger),
`authorization`.

### Validations

```yaml
validations:
  - { id: amount_positive, type: greater_than, item: amount, value: 0, message: Amount must be > 0. }
  - { id: department_required, type: required, item: department }
  - { id: qty_range, type: range, item: qty, min: 1, max: 100 }
```

Types: required, min_length, max_length, greater_than, less_than, range, pattern, email. `item`
must exist on the page.

### Dynamic actions

```yaml
actions:
  - id: finance_threshold
    event: change                # click, change, submit, load, before_save
    target: amount               # item name or region id on this page
    condition: { operator: greater_than, value: 10000000 }
    execute:
      - { type: show, target: finance_approval }
      - { type: set_value, target: approval_level, value: FINANCE }
```

Steps: show, hide, set_value, enable, disable, refresh, navigate (target = page id), submit,
alert, execute_query. Steps that act on something must have a `target`.

## Validation pipeline

1. **Parse** YAML or JSON (`Format::from_path`: `.json` → JSON, otherwise YAML).
2. **Schema** — every structural error is reported with its JSON pointer.
3. **Semantic** — duplicate page ids/numbers/paths, duplicate region ids (application-wide), duplicate
   item names (per page) and button names (per region); unknown pages, datasources, items, regions
   and roles; datasource secrets without the `RUSTAPEX_DB_` prefix; data regions without a source; child regions outside containers.
4. **Canonicalise** — typed round trip → canonical JSON → SHA-256. YAML and JSON forms of the same
   application produce the same checksum.
5. **Catalogue (on publish and rollback)** — every referenced table/view, source column, primary key,
   `order_by` column, item `source` and table-LOV column is checked against the datasource's live
   catalogue. Mismatches are `catalog` issues (422) with exact paths, e.g.
   `/pages/1/regions[request_header]/items[approval_level]/source`. If a datasource cannot be reached
   the publish is refused with 503 `datasource_unavailable` — an unverified version never goes live.
   Drafts can be saved without a reachable datasource.

```bash
$ rustapex app validate examples/*/app.yaml
✔ examples/hello-world/app.yaml — hello v0.0.1 (2 page(s), sha256 2b8713a6a8b9)
✘ bad.yaml — metadata is invalid (1 issue(s))
    [Semantic] /pages/0/regions[f]/source/datasource: unknown datasource `ghost`
```

Semantic checks run only after the document is structurally valid, so a file reports either schema
issues or semantic issues — fix the first batch and validate again.

## Schema versioning

Each document carries `schema_version`. A schema change that rejects previously valid documents or
changes meaning is **breaking** and gets a new version together with a migration that:

- validates the old version,
- upgrades the document,
- preserves object IDs,
- detects and reports breaking changes and migration errors,
- can be rolled back.

```yaml
schema_version: "1.1"
migration: { from: "1.0", to: "1.1" }
```

Additive, optional fields can ship in a minor version. TypeScript types for the web app are
generated from the schema (`npm run gen:types`); CI fails when they are out of date.
