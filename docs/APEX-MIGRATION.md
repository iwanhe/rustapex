# Migrating from Oracle APEX

RustAPEX reads an Oracle APEX application export, tells you how each component maps, and turns
it into a RustAPEX draft: `rustapex apex analyze` writes a migration report (E13-002,
[ADR-0044](adr/0044-apex-export-analyzer.md)) and `rustapex apex import` writes the application
(E13-003, [ADR-0045](adr/0045-apex-importer.md)).

```bash
# One file, as APEX exports it (App Builder > Export, or SQLcl `apex export`)
rustapex apex analyze f100.sql                         # Markdown on stdout
rustapex apex analyze f100.sql --format json -o report.json
# A split export: unzip it, then point at the directory
rustapex apex analyze f100/ --fail-on unsupported --fail-on security-review
```

Nothing in the export runs: the analyzer reads the `wwv_flow_imp*.create_*` calls and their
literal arguments only, and needs no database or server. Try it with the synthetic sample in
[`examples/apex/f100.sql`](../examples/apex/f100.sql).

## Categories

| Category | Meaning | Examples |
| --- | --- | --- |
| `supported` | Becomes a RustAPEX component as it is | interactive and classic reports, charts, cards, text, select, date, hidden items, required validations, form processing, show/hide/refresh steps, table and SQL lists of values, ACL roles |
| `with_changes` | Becomes a component after a change | binds of other pages or application items, `v('…')`, `#OWNER#`, forms and grids (they write to PostgreSQL; Oracle datasources are read-only), modal pages, static HTML (shown as text), radio groups, rich text, page JavaScript and CSS (dropped), themes and templates |
| `manual` | A developer converts it; PL/SQL is never converted | PL/SQL processes, validations, sources, defaults and dynamic content, application processes, SQL that calls the APEX API, queries built by PL/SQL functions, automations and workflows |
| `unsupported` | RustAPEX has nothing to map it to | JavaScript dynamic actions, plug-ins, maps, calendars, trees, color pickers, REST data sources, static files |
| `security_review` | Check before going live (on top of the component's own category) | public pages, output not escaped, substitution strings (`&ITEM.`) in SQL or PL/SQL, dynamic SQL, every authorization and authentication scheme |

## The report

The JSON report (`format: "rustapex-apex-analysis"`, `version: 1`) holds the application (id,
name, alias, APEX release, owner, number of pages), the files read, counts per category and per
kind of component (`by_object`), and one finding per component:

```json
{
  "category": "with_changes",
  "object": "region",
  "apex_type": "NATIVE_IR",
  "name": "Assets",
  "page": 10,
  "target": "region:interactive_report",
  "message": "becomes an interactive report; binds :G_DEPARTMENT are not items of this page; …",
  "file": "f100.sql",
  "line": 205
}
```

It has no timestamps and no SQL text: running it twice on the same export gives the same bytes.

## The contract for APEX2NEXT and other readers

The JSON report is the contract between the analyzer and the tools that read it, such as
APEX2NEXT ([ADR-0046](adr/0046-migration-report-contract.md)):

- **Schema:** [`schema/apex-analysis/v1/report.schema.json`](../schema/apex-analysis/v1/report.schema.json)
  (JSON Schema draft 2020-12), also printed by `rustapex apex schema`.
- **Example:** [`examples/apex/f100.report.json`](../examples/apex/f100.report.json), the report
  of the synthetic sample export; a test keeps it equal to what the analyzer writes.
- **Check:** `rustapex apex check report.json` validates a report against the schema and checks
  that the counts are those of the findings and that every finding names a file that was read.
  It lists every problem with its JSON path and exits with status 1.

| Field | Meaning |
| --- | --- |
| `format`, `version` | Always `"rustapex-apex-analysis"` and `1`. Check both first. |
| `generator` | What wrote the report, e.g. `rustapex 0.6.0`. |
| `application` | `id`, `name`, `alias`, `apex_release`, `owner` and `pages` (required), as the export gives them. |
| `source` | `files` read (relative, in order) and `calls`, the number of `create_*` calls found. |
| `summary` | Counts per category and `total`, of the findings listed. |
| `by_object` | The same counts per kind of component. |
| `findings[]` | `category`, `object` (kind), `name`, `message`, `file`, `line` (required); `apex_type`, `page`, `target` when known. |

`target` is the RustAPEX component a finding becomes: a kind and its type (`region:chart`,
`item:select`, `button:save`, `dynamic_action:refresh`, `page:modal`) or a place in the
application (`application.security.roles`, `application.navigation`, `plugins`).

Versioning: within version 1 fields may be added, never removed, renamed or given another
meaning. Readers ignore fields they do not know and treat a kind of component they do not know as
`other`. A breaking change becomes version 2 with a schema of its own.

A reader in another language can validate with any JSON Schema 2020-12 validator; for the
checks the schema cannot express, run `rustapex apex check` in its CI.

## Importing

```bash
# Queries run on the APEX schema itself, read-only (an Oracle datasource):
export RUSTAPEX_DB_APEX=oracle://apex_reader:…@db-host:1521/ORCLPDB1
rustapex apex import f100.sql -o apps/assets/app.yaml --notes import-notes.json
rustapex app validate apps/assets/app.yaml
rustapex app import apps/assets/app.yaml          # creates the draft; publish when ready

# Tables moved to PostgreSQL: forms are kept too
rustapex apex import f100.sql --datasource-type postgres --connection-secret RUSTAPEX_DB_ASSETS
```

The draft always validates: what could not be imported is left out and listed, with the reason
(on stderr, and as JSON with `--notes`). What is imported:

| APEX | RustAPEX |
| --- | --- |
| Page (number, name, alias, dialog mode, authorization scheme) | page with the same number, a path from the alias, `type: modal`, the scheme as a role |
| Interactive report, classic report (SQL or table) | `interactive_report`, `report` with a SQL query (`dialect: oracle` or `postgres`) or a table source |
| Chart (JET), from its series query | `chart` with `label_column` and `value_columns` from the query's column names |
| Static content, help text, breadcrumb | `region` with plain text (HTML is not rendered), info `alert`, `breadcrumb` |
| Form over a table | `form` with its primary key, on PostgreSQL only (Oracle datasources are read-only) |
| Items | text, textarea, number, date, select (radio groups too), lov, checkbox, hidden, display only; labels, static defaults, required |
| Lists of values | table, SQL and static LOVs, inline SQL and `STATIC:` lists |
| Buttons | save, delete, submit, navigate (to an imported page) |
| Validations | `ITEM_NOT_NULL` as required items, `REGULAR_EXPRESSION` as pattern validations |
| Dynamic actions | show, hide, enable, disable, refresh, submit and alert steps on change, click or page load |
| Navigation menu, ACL roles, authorization schemes | application menu and roles |

SQL is rewritten to RustAPEX binds: `:P10_ITEM` stays, `&P10_ITEM.` and `v('P10_ITEM')` become
`:P10_ITEM`, `v('APP_USER')` becomes `:APP_USER`, `#OWNER#.` is dropped. Item names lose their
page prefix (`P10_LOCATION` is `location` on page 10, still bound as `:P10_LOCATION`). SQL that
reads another page's items or application items, or calls the APEX API, is left out. PL/SQL,
JavaScript and plug-ins are never converted.

## Real exports

Exports of real applications stay out of this repository: test them locally. The fixtures here
are synthetic.
