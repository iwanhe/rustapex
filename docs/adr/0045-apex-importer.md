# ADR-0045: The APEX importer writes a draft that always validates and lists what it left out

- Status: Accepted
- Date: 2026-12-31

## Context

Session 34 of Phase 5 covers E13-003 (#76): convert the supported objects of an APEX export
(pages, regions, items, lists of values, buttons, authorization schemes as roles) to a RustAPEX
draft, with SQL rewritten to bind variables where possible. Its acceptance: the imported
application validates and runs for the supported objects. Phase 5's acceptance asks, in CI,
that the application imported from the sample export validates and its pages open. The plan
fixed that PL/SQL is not converted, that imported queries run on an Oracle datasource, and that
Oracle datasources are read-only ([ADR-0041](0041-oracle-adapter.md)). The analyzer
([ADR-0044](0044-apex-export-analyzer.md)) already reads the export.

## Decision

1. **Same parser, a document out.** `rustapex_apex::import` takes the analyzer's calls and builds
   a metadata document of the current schema version; `rustapex apex import <export>` writes it
   as YAML or JSON (`-o`), and lists every component left out or changed on stderr (`--notes`
   writes them as JSON). Creating the application stays `rustapex app import`, so the server's
   validation, permissions and audit apply as for any draft. Nothing is published.
2. **One datasource.** By default the queries run on `apex`, an Oracle datasource whose
   connection URL is in `RUSTAPEX_DB_APEX` (the APEX parsing schema, read-only). With
   `--datasource-type postgres` (for tables moved to PostgreSQL) forms are kept; on Oracle they
   are left out, because Oracle datasources are read-only.
3. **What is imported.** Pages (number, name, a path from the alias, modal pages, the scheme
   that guards them); interactive and classic reports over SQL or a table; charts, from their
   series query and the column names of its `SELECT`; static content as plain text; help text as
   an info alert; breadcrumbs; forms over a table with their primary key (PostgreSQL only);
   items of the types RustAPEX has, with labels, static defaults, required flags (from
   `ITEM_NOT_NULL`) and lists of values (shared table, SQL and static LOVs, inline SQL and
   `STATIC:` lists); buttons that save, delete, submit or open a page; regular-expression
   validations; dynamic actions made of show, hide, enable, disable, refresh, submit and alert
   steps on change, click or page load; the navigation menu; ACL roles and authorization
   schemes as roles. Item names lose their `P{page}_` prefix, so `P10_LOCATION` is `location`
   on page 10 and its bind is still `:P10_LOCATION`.
4. **SQL to binds.** `:P10_ITEM` stays when it names an item of the page; `&ITEM.` and
   `v('ITEM')` / `nv('ITEM')` become binds; `:APP_USER`, `&APP_USER.` and `v('APP_USER')` become
   `:APP_USER`; `#OWNER#.` is dropped (the datasource names the schema). String literals and
   comments are left alone. SQL that reads other pages' items or application items, uses another
   substitution string, or calls the APEX API is not imported, and its component is listed.
5. **Always valid.** The document is validated with the same code as `app validate`. While it
   does not validate, the smallest component an issue points into (an item, button, validation,
   dynamic action, region, menu entry or list of values) is left out and listed with the issue.
   So the result is a valid draft, and the list says exactly what did not make it.
6. **Never converted.** PL/SQL processes, validations, sources, defaults and dynamic content,
   JavaScript, plug-ins, and region and item types RustAPEX does not have are listed as left out.
   A public page needs sign-in in RustAPEX, and that is listed as changed.

## Consequences

- An imported application runs its reports, charts and lists of values on the APEX schema right
  away, read-only; writing needs the tables in PostgreSQL and an import with
  `--datasource-type postgres`. CI publishes the imported sample against Oracle Database 23ai
  Free and 21c XE and opens its pages.
- Session 35 gives the migration report a JSON Schema for APEX2NEXT; the importer's notes may
  join it.
- Users, passwords and session state are not in an export; the roles exist, and users are
  assigned to them in RustAPEX.
