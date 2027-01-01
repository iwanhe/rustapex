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
    ├── Security (roles, user attributes)
    ├── Row Policy (schema 1.3) ── Condition
    ├── Workflow (schema 1.2) ── Step ── Route
    ├── Job (schema 1.11) ── Process
    └── Page
        ├── Region (component) ─┬─ Item
        │   └── child Regions   └─ Button
        ├── Validation
        └── Dynamic Action
```

## Document

```yaml
schema_version: "1.11"         # required, quoted; "1.0" to "1.10" are still accepted
application: { … }             # required
datasources: { name: { … } }   # optional
pages: [ … ]                   # required, at least one
workflows: [ … ]               # optional, schema 1.2
row_policies: [ … ]            # optional, schema 1.3
rest_api: { resources: [ … ], endpoints: [ … ] }   # optional, schema 1.4
themes: [ … ]                  # optional, schema 1.6
jobs: [ … ]                    # optional, schema 1.11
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
| `settings` | `{theme, timezone, locale}` | `theme` is `default` or (schema 1.6) the id of one of `themes`. e.g. `Asia/Jakarta`, `id-ID`. `timezone` must be an IANA name exactly as the tz database spells it (`Asia/Jakarta`, `UTC`; not `WIB`, `+07:00` or `asia/jakarta`). |
| `security` | `{authentication, roles[], user_attributes[]}` | `authentication` defaults to **true**. Roles are `UPPER_SNAKE`. `user_attributes` (schema 1.3) names what administrators set per user for row policies. |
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

From schema **1.8** a datasource can also be `type: oracle`
([ADR-0041](adr/0041-oracle-adapter.md)). Its secret holds
`oracle://user:password@host:port/service`; the server needs no Oracle Client libraries.

```yaml
datasources:
  ebs:
    type: oracle
    connection_secret: RUSTAPEX_DB_EBS   # oracle://apps_ro:…@ebs-db:1521/EBSPROD
```

An Oracle datasource is **read-only**. Report, interactive report, chart, KPI and cards regions
and lists of values may use it (tables and `query_builder` or `dialect: oracle` queries).
Validation refuses it for form and editable grid regions, workflows, REST resources and REST
endpoints, and the generator and package scripts refuse it. Give it a database user with `READ`
grants only.

Metadata names stay lower case on Oracle too: `table: ap_invoices_all` and `column: invoice_num`
mean the upper-case Oracle names `AP_INVOICES_ALL` and `INVOICE_NUM`, and the runtime returns
those columns in lower case. A table or column created with a quoted mixed-case name cannot be
named in metadata; use a view or a SQL query with an alias. In Oracle SQL text, an alias without
quotes (`select vendor_name name …`) also comes back in lower case. Unconstrained `NUMBER` values
(sums, `count(*)`) come back without trailing zeros (`200`, not `200.00`), and `DATE` columns as
timestamps.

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
| `region` | Titled panel with plain `text`; with `items` a filter region (see below) | no |
| `alert` | Message with `variant` info/success/warning/danger | no |
| `breadcrumb` | Application › page trail | no |
| `form` | Data entry over a table | **yes** |
| `report` | Tabular data | **yes** |
| `interactive_report` | Report with search/filter/sort | **yes** |
| `workflow_history` | Approval trail of the page's record for one `workflow` (schema 1.2) | no |
| `editable_grid` | Rows of a table edited in place and saved in one transaction (schema 1.5) | **yes** (a table) |
| `chart` | Bar, line or pie chart of the source's rows (schema 1.6) | **yes** |
| `kpi` | One figure from the source's first row (schema 1.6) | **yes** |
| `cards` | The source's rows as cards (schema 1.6) | **yes** |
| `tabs` | Child `regions`, one tab each, labelled by their `title` (schema 1.6) | no |
| `modal` | Child `regions` in a dialog opened by a button (schema 1.6) | no |

Common fields: `id`, `title`, `text`, `column` (1–3 for multi-column layouts), `authorization`,
`items`, `buttons`, `regions` (containers, tabs and modals only).

`source` (table source):

```yaml
source:
  datasource: primary        # must exist in `datasources`
  schema: public             # optional
  table: purchase_requests
  primary_key: id
  columns: [request_number, amount]   # if set, item `source` and report `order_by` columns must be listed here
  order_by: [{ column: request_date, direction: desc }]
  page_size: 25
```

A **query source** (schema **1.1**, report, interactive report, chart, KPI and cards regions only) reads from a
query instead of a table ([ADR-0015](adr/0015-query-sources.md)). The query is either SQL text in
an explicit dialect or the cross-database `query_builder`:

```yaml
source:
  datasource: primary
  query:
    type: sql
    dialect: postgres          # must match the datasource type (`oracle` from schema 1.8)
    statement: >
      SELECT r.id, r.request_number, r.amount
        FROM purchase_requests r
       WHERE r.department = :P10_DEPARTMENT
  primary_key: id              # optional; required for a row_link
  order_by: [{ column: amount, direction: desc }]
  page_size: 25
```

```yaml
source:
  datasource: primary
  query:
    type: query_builder
    source: { schema: public, table: purchase_requests }   # schema optional
    select: [id, request_number, department, amount]
    filters:
      - { column: department, operator: equals, bind: P10_DEPARTMENT }
      - { column: amount, operator: greater_than_or_equal, value: 1000000 }
      - { column: cancelled_at, operator: is_null }
```

SQL text is checked when the document is validated:

- exactly one statement, and it must be a query (`SELECT`/`VALUES`/`WITH … SELECT`); DDL, DML,
  data-modifying CTEs, `SELECT … INTO` and row locks (`FOR UPDATE`) are refused;
- system catalogues and functions with side effects or access to server state are refused
  (`pg_*`, `information_schema`, `lo_*`, `dblink*`, `set_config`, `current_setting`, `nextval`,
  `setval`, `currval`, `lastval`, `txid_current`, `query_to_xml`, `cursor_to_xml`, …);
- bind variables are written `:P{page}_{ITEM}` and must name an item on the same page
  (case-insensitive), or are the application bind `:APP_USER` (the signed-in username, null on an
  anonymous page); positional parameters such as `$1` are refused. An unknown bind is a
  semantic issue at `…/source/query/statement`. A bind used twice is one parameter.

Query builder filters take either `bind` (an item on the page) or a constant `value`
(string, number or boolean), except `is_null`/`is_not_null`, which take neither. Operators:
`equals`, `not_equals`, `greater_than`, `greater_than_or_equal`, `less_than`,
`less_than_or_equal`, `contains` (case-insensitive substring), `is_null`, `is_not_null`. A
builder's `primary_key` and `order_by` columns must be in its `select` list. Identifiers are
quoted and every operand is a bind parameter, never SQL text.

On publish and rollback the runtime asks the datasource to **describe** every query (prepared,
never executed; [ADR-0022](adr/0022-runtime-query-sources-and-cascading-lists.md)). A statement
the database refuses, a bind type the runtime cannot bind, a column without a plain lowercase name
(`?column?`) or a column name used twice is a `catalog` issue at `…/source/query`. PostgreSQL must
infer each bind's type from its first use, so write `:P10_DEPARTMENT::text is null or …` rather
than `:P10_DEPARTMENT is null or …`. If the datasource cannot be reached, publish answers 503.

At runtime the report reads `select … from (<statement>) as q`, with paging, sorting and search on
the described columns. Item binds take their values from the signed-in user's **page state** (see
filter regions below), over the item defaults; request parameters never set a bind.

`row_link` (report and interactive report regions only) links every row to a page that has a form
region with a source; the row's primary key opens the record there as `?key=`
([ADR-0014](adr/0014-runtime-data-regions-lov-status-pages.md)):

```yaml
- id: request_report
  type: interactive_report
  source: { datasource: primary, table: purchase_requests, primary_key: id, columns: [request_number, amount] }
  row_link:
    page: request_form   # page id; must have a form region with a source
    label: Open          # optional, default "Edit"
```

At runtime a report shows its rows with paging, column sorting (source columns only) and a search
across the returned columns; the state lives in the page URL as `{region}_page`, `{region}_sort`
and `{region}_q`.

An `interactive_report` adds a toolbar ([ADR-0030](adr/0030-interactive-reports.md)): column
filters (equals, contains, at least, at most; repeated `{region}_f=column:op:value`), a column
chooser (repeated `{region}_col`), and *Save report* / *Reset*, which keep the search, sort,
filters and shown columns as the signed-in user's own view. A page opened without any of the
region's URL parameters shows that saved view. Filters and the chooser offer the source's columns
only.

A **filter region** is a plain `region` with `items` and a `submit` button on a page without a
form region with a source. Submitting it runs the validations and keeps the values in the
signed-in user's page state; nothing is written to a table. Reports and lists on the page bind
those values, and they are still there when the user comes back. The web app reloads the page's
reports after a filter is applied:

```yaml
- id: filters
  type: region
  title: Filters
  items:
    - { name: department, type: select, lov: { datasource: primary, query: { type: sql, dialect: postgres, statement: "select name, code from departments order by name" } } }
  buttons:
    - { name: APPLY, action: submit, label: Apply, style: primary }
- id: department_requests
  type: report
  source:
    datasource: primary
    query:
      type: sql
      dialect: postgres
      statement: >
        select request_number, amount from purchase_requests
         where (:P20_DEPARTMENT::text is null or department = :P20_DEPARTMENT)
```

#### Editable grids (schema 1.5)

An `editable_grid` region edits rows of its table in place: the user changes cells, adds rows and
marks rows for deletion, then saves them together
([ADR-0037](adr/0037-editable-grids-and-file-storage.md)). Its `items` are its **columns**, not
page items: each needs the column it edits as `source`, their names only need to be unique in the
grid, and page validations and dynamic actions cannot name them.

```yaml
- id: request_lines
  type: editable_grid
  title: Lines
  source: { datasource: primary, table: purchase_request_lines, primary_key: id }
  grid:
    parent_column: request_id   # rows of the record the page's form opened; new rows get its key
    insert: true                # default true
    update: true                # default true
    delete: true                # default true
    max_rows: 50                # rows shown and saved at once (default 100, at most 1000)
  items:
    - { name: item, type: text, label: Item, source: item, required: true }
    - { name: quantity, type: number, label: Quantity, source: quantity, format_mask: "999G990" }
    - name: unit
      type: select
      source: unit
      lov: { static: [{ value: PCS, label: Pieces }] }
```

Rules: a table source (not a query); no buttons (the grid has its own save); every column has a
`source`, no two columns edit the same column, and none edits the `parent_column`; columns are not
file items, and their lists of values are static or a table without `parents`. A `parent_column`
needs a form region with a table source on the page; its record is the master. A grid must allow
at least one of insert, update and delete. A save is one transaction: every row is validated
(masks, `required`, lists), locked and checked against the version it was read at; one failing
row saves nothing and the error names its row and column.

#### Dashboards: charts, KPIs and cards (schema 1.6)

`chart`, `kpi` and `cards` regions read their rows like a report: from a table or query source,
under the viewer's authorization and row policies, with page items bound from the page state
([ADR-0038](adr/0038-dashboards-layout-regions-and-themes.md)). They take no items or buttons.
A **query builder** can aggregate for them:

```yaml
- id: requests_by_status
  type: chart
  title: Requests by status
  source:
    datasource: primary
    query:
      type: query_builder
      source: { table: purchase_requests }
      select: [status]                 # every selected column must be in group_by
      group_by: [status]
      aggregates:                      # count, sum, avg, min, max; at most 10
        - { function: count, as: requests }          # count without a column counts rows
        - { function: sum, column: amount, as: total }
    order_by: [{ column: status }]
  chart:
    type: bar                          # bar, line or pie
    label_column: status
    value_columns: [requests, total]   # 1 to 5 series; a pie draws one
    max_points: 20                     # first rows drawn, 1 to 500 (default 50)
- id: approved_amount
  type: kpi
  title: Approved amount
  source: { datasource: primary, query: { type: query_builder, source: { table: purchase_requests },
            select: [], aggregates: [{ function: sum, column: amount, as: total }] } }
  kpi:
    value_column: total
    caption_column: period             # optional, shown under the figure
    format_mask: 999G999G990           # a number mask
- id: recent
  type: cards
  title: Recent
  source: { datasource: primary, table: purchase_requests,
            columns: [request_number, description, status, amount], page_size: 6 }
  cards:
    title_column: request_number
    body_column: description           # optional
    badge_column: status               # optional
    meta_columns: [amount]             # optional, at most 4
```

Every column an options object names must be read by the source: a query builder's output columns
(`select`, then the aggregates' `as`) or a table source's `columns` when listed. A chart reads its
first `max_points` rows and a KPI its first row, in the source's `order_by`; requests cannot page,
filter or sort them. Cards page like a report. `chart`, `kpi`, `cards` and `modal` options belong
to their own region type only.

#### Tabs and modals (schema 1.6)

```yaml
- id: request_tabs
  type: tabs
  title: Requests                      # the tab list's accessible name
  regions:                             # one tab each; every child needs a title, its label
    - { id: recent, type: cards, title: Recent, … }
    - { id: notes, type: region, title: Notes, text: … }
- id: help
  type: modal
  title: About these figures           # required: the dialog's accessible name
  modal: { open_label: About }         # the button's label (default: the title)
  regions:
    - { id: help_text, type: region, text: … }
```

Tabs and modals hold at least one region and take no source, items or buttons; a modal cannot hold
another modal. Child regions keep their own `authorization`.

### Themes (schema 1.6)

A theme is tokens, never CSS. `application.settings.theme` chooses one by id, or `default` for the
built-in look.

```yaml
themes:
  - id: harbor                         # not `default`; unique; at most 20 themes
    name: Harbor
    colors:                            # all eight, each `#rrggbb`
      primary: "#0b5394"               # buttons, the active menu entry, chart series 1
      on_primary: "#ffffff"            # text on primary and danger
      background: "#f4f7fa"
      surface: "#ffffff"               # panels and cards
      text: "#13212e"
      muted: "#4a5867"                 # secondary text
      border: "#cbd5df"
      danger: "#b3261e"                # errors and destructive buttons
    font: system                       # system, serif or monospace
    radius: medium                     # none, small, medium or large
```

Validation checks WCAG 2.2 AA contrast (at least 4.5:1) for every text pair the runtime draws:
`text` and `muted` on `background` and on `surface`, `on_primary` on `primary` and on `danger`,
and `danger` on `surface`.

### Items

| Field | Notes |
|---|---|
| `name` | identifier, unique **per page**. Qualified as `P{page_number}_{NAME}`, e.g. `P10_AMOUNT`. |
| `type` | text, textarea, number, date, checkbox, select, hidden, display_only, lov, file (schema 1.5) |
| `label`, `help_text` | plain text |
| `source` | column name |
| `default` | string, number, boolean or null |
| `required`, `read_only`, `hidden` | booleans |
| `format_mask` | number (`999G999D00`, `9,990.00`, `FM` prefix) or date (`DD-MON-YYYY`, `DD/MM/YYYY HH24:MI`) mask; see below |
| `css_class` | letters, digits, `_`, `-`, spaces only |
| `lov` | `{static: [{value, label}]}`, `{datasource, table, value_column, label_column, parents?}` or (schema 1.1) `{datasource, query}`. Table and query lists are loaded in pages of up to 100 entries ordered by label, with a server search for longer lists; a submitted value must be in the list (validation `lov`, ADR-0014). See *Lists of values* below |
| `file` | file items only (schema 1.5): `{max_size_mb?, accept?}`, see *File items* below |
| `authorization` | roles |

#### File items (schema 1.5)

A `file` item uploads a file; its `source` column stores a **reference** (the stored file's id, a
`uuid` or text column), never the content
([ADR-0037](adr/0037-editable-grids-and-file-storage.md)). It belongs to a form region with a table
source and takes no list of values, default or format mask.

```yaml
- name: attachment
  type: file
  label: Attachment
  source: attachment_id
  file:
    max_size_mb: 5                                   # 1–1024; the server's RUSTAPEX_UPLOAD_MAX_BYTES is the upper bound
    accept: [application/pdf, image/png, image/jpeg] # MIME types or type/*; checked against the content
```

The server finds the type from the file's **content**, not its name. Programs, HTML, SVG, XML and
text with markup are always refused, and `accept` cannot list them (`text/html`, `image/svg+xml`,
`application/*`, `text/*`, `*/*` …). Without `accept`, PDF, PNG, JPEG, GIF, WebP, plain text, CSV
and Office documents are accepted. Downloads use a short-lived signed link and are always saved
as an attachment, never shown in the page.

### Lists of values

A **table list** reads `value_column`/`label_column` from a table. A **query list** (schema 1.1)
reads from a query, SQL text or query builder, whose first column is the label and second the
value; it must have exactly two columns ([ADR-0022](adr/0022-runtime-query-sources-and-cascading-lists.md)):

```yaml
- name: approver
  type: select
  lov:
    datasource: primary
    query:
      type: sql
      dialect: postgres
      statement: >
        select full_name, username from approvers
         where department = :P10_DEPARTMENT and active
```

A **cascading table list** only holds rows whose `column` equals the current value of
each parent item (at most 4); while a parent has no value the list is empty. A query list cascades
by binding the parent items in its statement.

```yaml
- name: cost_center
  type: select
  lov:
    datasource: primary
    table: cost_centers
    value_column: code
    label_column: name
    parents: [{ item: department, column: department_code }]
```

Parents must be items on the same page, a list cannot depend on itself, directly or through other
lists, and publish checks every parent column against the catalogue. When a parent changes in the
browser, every dependent list is cleared and loaded again. The list endpoint reads parent values
from the page state and accepts a changed parent value only for items the viewer may submit; on
submit a value must be in its list for the parent values submitted with it.

### Buttons

`name` (`UPPER_SNAKE`, unique **per page**), `label`, `action` (save, submit, delete, cancel,
navigate), `target_page` (required for `navigate`; for the other actions the page to open after a
successful submit), `style` (primary, secondary, danger), `authorization`. Buttons other than
`navigate` act on the page's form region with a source; a page has at most one such region.

### Format masks

Masks apply at the edge only: values are stored and validated canonically (`1234567.50`,
`2026-12-11`), formatted for display and parsed strictly on submit.

- Numbers: `9` digit, `0` digit shown as leading zero, `G` group and `D` decimal separator from the
  application `settings.locale` (`id-ID` → `1.234.567,50`, `en-US` → `1,234,567.50`), literal `,`
  and `.`, optional `FM` prefix. Only on `number`, `display_only` and `hidden` items.
- Dates: `YYYY`, `MM`, `MON`, `DD`, `HH24`, `MI`, `SS` separated by `-`, `/`, `.`, `:`, `,` or
  spaces. Only on `date`, `display_only` and `hidden` items.

### Validations

```yaml
validations:
  - { id: amount_positive, type: greater_than, item: amount, value: 0, message: Amount must be > 0. }
  - { id: department_required, type: required, item: department }
  - { id: qty_range, type: range, item: qty, min: 1, max: 100 }
```

Types: required, min_length, max_length, greater_than, less_than, range, pattern, email. `item`
must exist on the page. Validations run on the server on every submit and again in the browser for
instant feedback ([ADR-0013](adr/0013-page-submit-pipeline.md)):

- Only `required` fires on an empty value (null, missing or blank text; `false` for checkboxes);
  the other rules skip empty values.
- `min_length`/`max_length`: `value` is a whole number of Unicode characters.
- `greater_than`/`less_than` (strict) and `range` (`min`, `max`, inclusive): numbers compare as
  exact decimals, dates (`YYYY-MM-DD`) as dates; `min` must not be greater than `max`.
- `pattern`: `value` is a regular expression that must match the **whole** value. It uses the
  linear-time Rust `regex` syntax (no backreferences or look-around), at most 500 characters.
- `email`: a pragmatic `local@domain.tld` check.
- `message` is optional; the default message follows `settings.locale` (English, Indonesian).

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
alert, execute_query, plugin (schema 1.7). The runtime runs them as follows ([ADR-0021](adr/0021-dynamic-actions-and-optimistic-locking.md)):

- **State, not toggles.** A `condition` is tested on the value of the action's `target` item (no
  condition: it always holds). `show`/`enable` set the state to *holds*, `hide`/`disable` to *not
  holds*, so the page is the same however often the value changes. `set_value` applies only while
  the condition holds, and the item it sets cannot be edited. Actions run in page order.
- **Comparisons.** A blank value (empty or only spaces) matches nothing: `is_null` and
  `not_equals` hold, `equals`, `greater_than` and the other comparisons do not. Two numbers (or texts that are plain decimal numbers)
  compare as numbers, anything else as text.
- **Where.** `change` and `load` actions run in the browser when the page opens and on every change;
  on submit the server runs them again on the submitted values, refuses (403) an item that is hidden
  or disabled, and skips the validations of items an action hides. `submit` and `before_save`
  actions run on the server on submit. `click` actions run in the browser.
- **Allowed steps per event** (publish refuses others): `change`/`load`: show, hide, enable,
  disable, set_value, alert; `click`: alert, navigate, submit, refresh; `submit`: set_value,
  plugin; `before_save`: set_value. `execute_query` is not supported: a report reads its query again when the page
  loads, after a filter is applied, or on a `refresh` step.
- **Targets.** A `change` action and any action with a `condition` target an item; `click` needs a
  target. `set_value`, `enable` and `disable` target items, `refresh` a region, `navigate` a page;
  `alert` and `submit` take none. `alert` needs its message in `value`, `submit` the name of a
  button that is not `navigate` or `cancel`. `is_null`/`is_not_null` take no `value`; the other
  operators need one.

#### Plugin steps (schema 1.7)

A `plugin` step calls an installed action plugin after the record is saved
([ADR-0039](adr/0039-action-plugins-over-http.md)):

```yaml
actions:
  - id: welcome_message
    event: submit
    target: phone
    condition: { operator: is_not_null }
    execute:
      - type: plugin
        plugin: example.notify          # the plugin's id
        action: send_whatsapp           # one of its actions
        inputs:
          to: { bind: P10_PHONE }       # a page item (needs `item_values`) or APP_USER (`user_identity`)
          text: { value: Thank you, your request was saved. }
```

- Only in `submit` actions, at most 10 per page. The step takes `plugin`, `action` and `inputs`
  and no `target` or `value`; other steps take none of the three. Each input is either a `bind` to
  an item of the page (or `APP_USER`) or a constant `value`.
- The step runs after a successful submit, only when the action's condition holds on the submitted
  values; a plugin that fails does not undo the save.
- Publish checks it against the plugins installed on the server: installed and enabled, the action
  exists, the inputs are ones it takes (required ones given, constants of the right type), and the
  plugin was granted what the bound inputs need.

### Workflows (schema 1.2)

A workflow approves **one row of a table** (its *subject*) through a graph of steps
(E09-001, [ADR-0023](adr/0023-workflow-metadata.md)). It is data only: who approves, where each
decision leads and under which condition are declared, never coded.

```yaml
workflows:
  - id: purchase_approval
    name: Purchase Request Approval
    subject:                       # the row being approved
      datasource: primary
      table: purchase_requests
      primary_key: id
      status_column: status        # optional: set to a step's `status` when it is entered
    start:
      step: department_approval    # an approval step
      roles: [APP_USER]            # who may start (submit); omit = any signed-in user
    steps:
      - id: department_approval
        type: approval
        status: SUBMITTED
        assignee: { role: APPROVER }
        on_approve:                # routes, tried in order; the last one is the default
          - when: { column: amount, operator: greater_than, value: 50000000 }
            next: finance_review
          - next: approved
        on_reject: rejected        # or a single step id
      - id: finance_review
        type: approval
        assignee: { role: FINANCE }
        on_approve: approved
        on_reject: rejected
      - { id: approved, type: terminal, status: APPROVED, outcome: approved }
      - { id: rejected, type: terminal, status: REJECTED, outcome: rejected }
```

| Field | Meaning |
|---|---|
| `subject` | `datasource`, optional `schema`, `table`, `primary_key`; `status_column` if steps carry a `status` |
| `start.step` | First step; must be an approval step |
| `start.roles` | Roles allowed to start an instance (declared in `application.security.roles`) |
| step `type` | `approval` (needs `assignee`, `on_approve`, `on_reject`) or `terminal` (needs `outcome`: `approved` or `rejected`, nothing else) |
| `assignee` | Exactly one of `role` (holders of a declared application role), `users` (platform user names), `column` (a column of the subject row holding a user name) |
| `on_approve` / `on_reject` | A step id, or a list of routes `{when?, next}`. Every route but the last needs `when`; the last has none and is the default, so a decision always leads somewhere |
| `when` | `{column, operator, value?}` on the subject row; operators as for dynamic actions (`equals`, `not_equals`, `greater_than`, `less_than`, `is_null`, `is_not_null`) |
| `status` | Value written to `status_column` when the instance enters the step |
| `sla` | Approval steps only (E09-009): `due_in` (`48h`, `2d`; at most 365 days) sets the task's due date; `escalate_to` (`role` or `users`, not a column) takes the task over once it is overdue. Without `escalate_to` an overdue task is only marked ([ADR-0025](adr/0025-workflow-sla-delegation.md)) |
| `return_status` / `cancel_status` | Values written to `status_column` when an approver returns the request or its initiator cancels it (E09-002) |

Publish checks that the graph can run: unknown or duplicate workflow and step ids, unknown
datasources and undeclared roles, a terminal start step, fields that do not belong to the step
type, routes without a default or with a default before the end, conditions whose `value` does not
fit the operator, a step leading to itself, steps that can never be reached from the start step,
and **loops** (every decision must move the request towards a terminal step, so an instance ends
after at most as many decisions as there are steps). Workflows need `schema_version: "1.2"` and
signed-in users (not `authentication: false`). Returning a request to its initiator and cancelling
it are engine actions (E09-004), not steps. Workflows are never sent to the browser by the runtime
API.

In an application with workflows the runtime path **`/inbox` is reserved** for the approver's inbox
(E09-003): a page may not use it, and the navigation gets an *Inbox* entry for signed-in users.
The inbox lists the open tasks assigned to the viewer — by one of their application roles, by
name, or through the record's assignee column — with the record as submitted (without its status
column).

A **`workflow_history`** region (E09-007) shows the approval trail of the record the page's form
region opened: every submit, approve, reject, return and cancel of every round, oldest first, with
actor, time, steps and comment. It names its workflow and nothing else:

```yaml
- id: approval_history
  type: workflow_history
  title: Approval History
  workflow: purchase_approval
```

Publish refuses an unknown workflow, a missing `workflow`, a `source`, items or buttons, a page
without a form region on the workflow's subject table, `workflow` on any other region type, and
documents older than 1.2. The record key comes from the server-side page state, as for the form;
the viewer needs the page, its form region and the history region's own `authorization`.

### Row policies (schema 1.3)

A row policy limits which rows of a table a viewer can read, create, change, delete, submit or
cancel ([ADR-0029](adr/0029-row-policies.md)). It holds in every report, form, list of values, SQL
or query-builder source and workflow action of the application, without mentioning it there:

```yaml
application:
  security:
    roles: [APP_USER, APPROVER]
    user_attributes: [department]        # values: rustapex app set-attribute <app> <user> department IT

row_policies:
  - id: own_department_requests
    datasource: primary
    table: purchase_requests
    bypass_roles: [APPROVER]             # these roles are not limited by this policy
    conditions:                          # all must hold
      - column: department
        attribute: department            # equals one of the user's values
      # - column: created_by
      #   username: true                 # or: equals the signed-in user's name
```

- A user without a value sees no rows. A null column matches nobody. Several policies on one table
  all apply.
- `schema` is optional; without it every table of that name is protected.
- Values are compared as text.
- **Views and database functions are separate objects**: give a view its own policy.
- Publish refuses unknown datasources, tables, columns, roles and attributes, a condition that
  compares with none or more than one of `attribute`, `username` and `values`, and SQL sources that are not valid once limited, such as a
  `WITH` query named like a protected table.

From schema **1.9** ([ADR-0047](adr/0047-read-and-write-row-policies.md)) a policy can limit only
reading or only writing, and conditions take an operator and fixed values:

```yaml
row_policies:
  - id: own_department_requests        # no applies_to: limits reading and writing, as before
    datasource: primary
    table: purchase_requests
    conditions:
      - column: department
        attribute: department
  - id: change_drafts_only
    datasource: primary
    table: purchase_requests
    applies_to: [write]                  # [read], [write] or both (the default)
    bypass_roles: [APPROVER]
    conditions:
      - column: status
        values: [DRAFT, RETURNED]        # fixed values, the same for everyone
      - column: locked_at
        operator: is_null                # in (default), not_in, is_null, is_not_null
```

- A viewer **reads** the rows every read policy (`read` or both) admits, and **changes** those that
  every read and write policy admits: create, update and delete in forms, editable grids and the REST
  API, and submitting or cancelling a workflow.
- A row outside the read policies is *not found* (`404`), as before. A row the viewer can read but
  not change is refused with `403` and audited as `row_denied`, with the row and what was attempted.
- The stored row is checked after the write, in its transaction: a create or update that would put
  it outside the read or write policies is rolled back, refused and audited the same way. A write
  policy on a status column therefore also stops a form from moving a record out of that status;
  let the workflow's `status_column` do that.
- `in` and `not_in` compare with exactly one of `attribute`, `username: true` and `values`;
  `is_null` and `is_not_null` with none. `not_in` needs a non-null column and at least one value:
  a user without a value for the attribute gets no rows, as with `in`.
- Write policies never limit reports, lists of values or queries.

Policies are never sent to the browser by the runtime API.

### REST API (schema 1.4)

`rest_api.resources` publishes tables as REST resources ([ADR-0031](adr/0031-generated-rest-api.md)).
Nothing else is reachable through the API:

```yaml
rest_api:
  resources:
    - name: purchase_requests            # /api/v1/rest/{app}/purchase_requests[/{key}]
      description: Purchase requests
      source:
        datasource: primary
        table: purchase_requests
        primary_key: id                  # required, and one of `columns`
        columns: [id, request_number, department, description, amount, status]   # required
        order_by: [{ column: request_number, direction: desc }]
      operations: [list, get, create, update]      # also: delete
      read_only_columns: [request_number, status]  # never set by create or update
      authorization: { roles: [APP_USER, APPROVER] }   # required: who may call
      write_authorization: { roles: [APP_USER] }       # optional: who may also change
```

- Callers send a personal API token with the `data:api` scope or use a signed-in session (with its
  CSRF token for changes). Anonymous calls get `401`, even in public applications.
- Row policies apply to every list, read and write.
- Writable columns are the listed ones minus the key, `read_only_columns` and columns the database
  generates. Create requires the ones the database cannot fill.
- `GET /api/v1/rest/{app}/openapi.json` describes the API (OpenAPI 3.1).
- Lists take `page`, `page_size`, `sort`, repeated `filter=column:op:value`, `q`, `columns` and
  `total`, like report rows.
- Publish refuses unknown datasources, tables, columns and roles, a missing key or column list, a
  key or order column outside `columns`, and `write_authorization` without a write operation.
  Resource names may not look like an endpoint version (`v1`).

`rest_api.endpoints` adds custom endpoints over a query
([ADR-0032](adr/0032-custom-rest-endpoints.md)), one per name and version:

```yaml
rest_api:
  endpoints:
    - name: request_totals               # GET /api/v1/rest/{app}/v1/request_totals?status=APPROVED
      version: 1
      description: Requests per department and status
      deprecated: false                  # true: still served, marked deprecated, `Deprecation` header
      source:                            # a query source, as for reports (SQL or query builder)
        datasource: primary
        query:
          type: sql
          dialect: postgres
          statement: >-
            select department, status, count(*) as requests from purchase_requests
             where (:status::text is null or status = :status) group by department, status
        order_by: [{ column: department }]
      parameters:                        # bound by name: `:status`, or `bind: status` in a builder
        - { name: status, type: string, required: false, description: Only this status }
      authorization: { roles: [APPROVER] }
```

- Parameter types: `string`, `integer`, `number`, `boolean`, `date`. An empty value binds `null`;
  `required` ones must be given. Unknown query-string names are refused.
- The list parameters (`page`, `page_size`, `sort`, `filter`, `q`, `columns`, `total`) work as for
  resources and cannot be parameter names; neither can `app_user` (`:APP_USER` is the caller).
- Publish checks that every bind names a parameter, and renders and describes the query as for
  reports.

From schema **1.10** ([ADR-0048](adr/0048-writing-and-process-endpoints.md)) an endpoint can write:
`method: post`, `put` or `delete` runs a `process` instead of a query. Its parameters come from a
JSON object body (a `delete` may send them as the query string):

```yaml
rest_api:
  endpoints:
    - name: new_request                  # POST /api/v1/rest/{app}/v1/new_request
      version: 1
      method: post                       # post creates, put updates, delete deletes
      parameters:
        - { name: department, type: string, required: true }
        - { name: amount, type: number, required: true }
      validations:                       # as on a page; `item` names a parameter (422 on failure)
        - { id: amount_positive, type: greater_than, item: amount, value: 0 }
      process:
        type: write
        datasource: primary
        table: purchase_requests
        primary_key: id
        # key: id                        # put and delete: the parameter with the record's key
        values:                          # column ← parameter, fixed value or the caller's name
          department: { parameter: department }
          amount: { parameter: amount }
          status: { value: DRAFT }
          created_by: { username: true }
      authorization: { roles: [APP_USER] }
    - name: submit_request               # POST …/v1/submit_request {"id": 42, "note": "…"}
      version: 1
      method: post
      parameters:
        - { name: id, type: integer, required: true }
        - { name: note, type: string }
      process: { type: workflow, workflow: purchase_approval, action: submit, key: id, comment: note }
      authorization: { roles: [APP_USER] }
```

- A `write` is a form submit over the listed columns: the endpoint's roles, required parameters and
  `validations` first (nothing is written on `422`), then one transaction with row policies
  (reading and writing) and the audit record. `post` answers `201` with the stored record, `put`
  and `delete` `200`. A record outside the caller's rows is `404`; one they may read but not change,
  or a write that would leave their rows, is `403` and audited as `row_denied`.
- `workflow` submits a record for approval or cancels it, with the workflow panel's checks.
- Unknown body members and values of the wrong type are refused with `400`. The primary key is
  never written: `put` and `delete` name the record with `key`.
- From schema **1.11**, `process: { type: enqueue, job: <id> }` (a `post`) queues an application
  job with the endpoint's parameters, by name, and answers `202` with `{job_id, job, status}`; see
  [Application jobs](#application-jobs-schema-111).
- Publish checks the table and every written column, and that the method fits the process.

### Application jobs (schema 1.11)

Background work an application declares ([ADR-0049](adr/0049-application-jobs.md)): a job runs
its `process` on a `schedule`, or when a writing endpoint queues it. Only the published version's
jobs run; rolling back to a version without a job stops it.

```yaml
jobs:
  - id: daily_snapshot
    description: Writes one snapshot row a day
    schedule: { every: 86400, offset: 68400 }   # seconds; slots from the Unix epoch + offset
    roles: [BATCH]                             # what a scheduled run holds (no user attributes)
    max_attempts: 1                            # 1-10; default 1 scheduled, 3 queued
    process:
      type: write
      operation: create                        # create | update | delete
      datasource: primary
      table: snapshots
      primary_key: id
      values:
        taken_by: { username: true }           # `job:daily_snapshot` in a scheduled run
        kind: { value: daily }
  - id: close_request                          # queued by an `enqueue` endpoint
    roles: [APP_USER]                          # the caller needs one of them
    parameters:
      - { name: id, type: integer, required: true }
      - { name: reason, type: string }
    validations:
      - { id: reason_short, type: max_length, item: reason, value: 200 }
    process:
      type: write
      operation: update
      datasource: primary
      table: purchase_requests
      primary_key: id
      key: id
      values:
        note: { parameter: reason }
  - id: sync_erp
    schedule: { every: 3600 }
    roles: [BATCH]
    process:
      type: plugin                             # an installed action plugin (ADR-0039)
      plugin: example.erp
      action: sync
      inputs:
        company: { value: NTI }                # or { parameter: … } (needs `item_values`)
```

- **Schedules.** `every` is 60 seconds to 30 days; `offset` (shorter than `every`) shifts the slots,
  so `every: 86400, offset: 68400` runs at 19:00 UTC, 02:00 in Jakarta. Every replica queues the
  next slot of each scheduled job once; a run starts at its slot. A scheduled job requires no
  parameter (nobody gives one).
- **Who a run is.** A scheduled run holds the job's `roles` and no user attributes, as the user
  `job:<id>`; row policies apply to it like to any user. A queued run is the endpoint's caller:
  they hold one of the job's roles when they queue it and again when it runs, with their current
  roles and attributes.
- **Processes.** `write` writes one record as a writing endpoint does (row policies, one
  transaction, the audit record); `update` and `delete` need `key`, `create` takes none, `delete`
  writes no values. `workflow` submits a record for approval or cancels it (`action`, `key`,
  `comment`). `plugin` queues one invocation of an installed plugin's action, checked on publish as
  plugin steps are.
- **Failures.** A run that fails is retried with backoff until `max_attempts`, then it is dead and
  audited (`job_dead`). `POST /api/v1/jobs/{id}/requeue`, `rustapex jobs requeue` or the Builder's
  *Jobs* screen queues a dead job again (`jobs:manage`, audited `job_requeued`). `GET /api/v1/jobs?application=<slug>` lists an
  application's jobs.
- **Publish** checks the roles, the schedule, the parameters, validations and every reference of
  the process, the table and written columns of a `write`, and the plugin of a `plugin`.
- An `enqueue` endpoint passes each of its parameters to the job's parameter of the same name and
  type, and requires every parameter the job requires.

## Validation pipeline

1. **Parse** YAML or JSON (`Format::from_path`: `.json` → JSON, otherwise YAML).
2. **Schema** — every structural error is reported with its JSON pointer.
3. **Semantic** — duplicate page ids/numbers/paths, duplicate region ids (application-wide), duplicate
   item names and button names (per page); unknown pages, datasources, items, regions
   and roles; datasource secrets without the `RUSTAPEX_DB_` prefix; data regions without a source; child regions outside containers;
   more than one form region with a source per page; row links on regions that are not reports or
   whose page has no form region with a source; validation parameters that are missing, not
   a number or date, `min > max`, or a pattern that does not compile; format masks that are not
   supported or do not fit the item type; query sources in a 1.0 document, on regions that are
   not reports, or in a dialect the datasource does not speak; SQL text that is not a single safe
   query; unknown bind variables; (schema 1.8) Oracle datasources in a document older than 1.8,
   or used by a form, editable grid, workflow, REST resource or REST endpoint; (schema 1.9)
   `applies_to`, row condition operators and fixed values in a document older than 1.9; (schema
   1.10) writing endpoints in a document older than 1.10, or whose method, process, key, values or
   validations do not fit; (schema 1.11) jobs or `enqueue` processes in a document older than 1.11,
   duplicate job ids, undeclared job roles, schedules or offsets out of range, required parameters
   on a scheduled job, job processes whose references or operation do not fit, and `enqueue`
   endpoints whose parameters do not match the job's; query lists in a 1.0 document or with other than two columns;
   list parents that are not items on the page, are listed twice, or make a list depend on itself; query builder filters
   with a missing or superfluous operand;
   table reports sorted by a column outside their `columns`; a `timezone` that is not an IANA
   name; dynamic actions the runtime cannot run (see above); workflows that could not run (see
   *Workflows*).
4. **Canonicalise** — typed round trip → canonical JSON → SHA-256. YAML and JSON forms of the same
   application produce the same checksum.
5. **Catalogue (on publish and rollback)** — every referenced table/view, source column, primary key,
   `order_by` column, item `source`, table-LOV column and list parent column is checked against
   the datasource's live catalogue, and every query source and query list is described by the
   datasource (columns and bind types, see query sources above). Mismatches are `catalog` issues (422) with exact paths, e.g.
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

The chain lives in `rustapex_metadata::migrate` (E03-010): one step per version (1.0 → 1.1 →
1.2 → … → 1.11), each working on the raw document. `migrate` checks the document in its own version
first and in the latest version last, refuses a chain that changed any `id`, and returns a report
of the applied steps with their breaking changes (none so far). Golden tests
(`crates/rustapex-metadata/tests/golden`) upgrade a document of every older version and compare
it with the expected result. From the command line:

```bash
rustapex app migrate app.yaml            # print the upgraded document, report on stderr
rustapex app migrate --write app.yaml    # rewrite the file (IDs kept; comments and key order not)
rustapex app migrate --check apps/*.yaml # exit 1 when a file is not at the latest version (CI)
```

A newer `schema_version` than the running RustAPEX knows is refused, never downgraded.

Additive, optional fields can ship in a minor version. Schema **1.1** is such a version: it adds
query sources and query lists of values, every 1.0 document is a valid 1.1 document with the same meaning, and the 1.0 → 1.1
migration (`rustapex_metadata::upgrade`) only rewrites `schema_version`. Query sources and query lists require
`schema_version: "1.1"`. Schema **1.2** adds workflows the same way: every older document is a
valid 1.2 document, `upgrade` only rewrites `schema_version`, and workflows and `workflow_history`
regions require `schema_version: "1.2"`. Schema **1.3** adds `row_policies` and `security.user_attributes`
in the same way, schema **1.4** adds `rest_api` (resources and endpoints), and schema **1.5** adds
`editable_grid` regions and `file` items. Schema **1.6** adds `chart`, `kpi`, `cards`, `tabs` and
`modal` regions, aggregate query builders and `themes`; its migration also resets a
`settings.theme` other than `default`, which named nothing before (the look stays the same).
Schema **1.7** adds `plugin` steps to dynamic actions, schema **1.8** Oracle datasources and
schema **1.9** `applies_to`, `operator` and `values` in row policies, schema **1.10** writing
REST endpoints and schema **1.11** application `jobs` and the `enqueue` endpoint process; their
migrations only rewrite `schema_version`. New applications from the Builder start at 1.11. TypeScript types for the web app are
generated from the schema (`npm run gen:types`); CI fails when they are out of date.
