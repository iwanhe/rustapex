# Migrating from Oracle APEX

RustAPEX reads an Oracle APEX application export and tells you how each component maps:
`rustapex apex analyze` writes a migration report (E13-002, [ADR-0044](adr/0044-apex-export-analyzer.md)).
The importer that turns an export into a RustAPEX draft comes next (Phase 5 Session 34).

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
Session 35 publishes its JSON Schema as the contract APEX2NEXT reads.

## Real exports

Exports of real applications stay out of this repository: test them locally. The fixtures here
are synthetic.
