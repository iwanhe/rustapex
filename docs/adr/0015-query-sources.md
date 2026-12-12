# ADR-0015: Query sources: validated SQL text and the query builder

- Status: Accepted; decision 4 superseded by [ADR-0022](0022-runtime-query-sources-and-cascading-lists.md)
- Date: 2026-12-11

## Context

Report regions could only read one table (`source: {datasource, table, …}`). Real reports join
tables, filter by a page item (`WHERE dept = :P10_DEPARTMENT`) and compute columns, which is what
APEX developers write as SQL. E03-011 (#9) asks for metadata schema 1.1 with an SQL query source
and a database-neutral query builder, without weakening ADR-0008 (static SQL text and `$n` binds
only) and without breaking 1.0 documents.

Two risks shape the design:

1. SQL text in metadata is code. It is written by builders, not end users, but a typo or a pasted
   statement must not drop a table, lock rows, read server settings or reach system catalogues.
2. Values typed by end users must never become SQL text. Item values reach a query only as
   parameters.

## Decision

1. **Schema 1.1 is additive.** `schema_version` accepts `"1.0"` and `"1.1"`. A region `source`
   is either a table source (unchanged) or a query source `{datasource, query, primary_key?,
   order_by?, page_size?}`; the JSON Schema picks the branch with `if: {required: [query]}`, so
   errors point into the branch instead of a generic `oneOf` failure. Query sources require
   `"1.1"` and are allowed on report and interactive report regions only (forms need a table to
   write to). The 1.0 → 1.1 migration (`rustapex_metadata::upgrade`) validates, then rewrites
   `schema_version` only; meaning and object ids are unchanged.
2. **SQL text: `query: {type: sql, dialect: postgres, statement}`.** The dialect must match the
   datasource type. The statement is parsed with `sqlparser` (PostgreSQL dialect, recursion limit
   50) when the document is validated, and refused unless it is exactly one query with no
   data-modifying CTE, no `SELECT … INTO`, no row locks, no system relations (`pg_*`,
   `information_schema`) and no function from a deny list (`pg_*`, `lo_*`, `dblink*`,
   `set_config`, `current_setting`, sequence functions, `txid_current`, `query_to_xml` and
   friends). Bind variables are `:P{page}_{ITEM}` and must name an item on the same page;
   positional `$n` placeholders are refused. Issues carry the path `…/source/query/statement`.
   The statement in published metadata **is** the allowlist (ADR-0008): the runtime will execute
   only the parser's normalised text of a statement that passed these checks, with binds turned
   into `$n` parameters by `NamedQuery`.
3. **Query builder: `query: {type: query_builder, source: {schema?, table}, select, filters?}`.**
   Filters are `{column, operator, bind | value}`; `is_null`/`is_not_null` take no operand.
   `rustapex_data::render_query` renders it per dialect with quoted identifiers
   (`Dialect::quote_ident`) and every operand as a positional parameter
   (`ParamSource::Item(name)` or `ParamSource::Constant(value)`); constants never appear in the
   SQL text. `contains` renders as `strpos(lower(col::text), lower($n::text)) > 0`, which needs no
   escaping of `%` and `_`. Golden files (`crates/rustapex-data/tests/golden/query`) pin the
   rendered PostgreSQL, and the rendered queries run against a real database in CI.
4. **Not executed yet** (superseded by ADR-0022: query sources run since 0.4.0). Running a query source needs page item values on pages without a form
   (search fields, filters), which arrive with dynamic actions and page item state (Phase 3).
   Until then query sources validate and save as drafts, **publish and rollback refuse them**
   (semantic issue at `…/source/query`), and the report rows endpoint answers 404 for such a
   region. The web renderer shows a query report's declared columns (the builder's `select`) and
   does not fetch rows.

## Consequences

- Builders can write and validate APEX-style SQL reports now, and the format will not change
  when execution lands.
- The deny list is defence in depth, not the security boundary: the datasource account's grants
  are. Operators should run application datasources with a read-only role for reporting schemas.
- `sqlparser` (Apache-2.0) and its small dependency tree join the server build.
- Query sources are not yet checked against the live catalogue on publish (they cannot be
  published). When execution lands, publish should describe the statement (`PREPARE`/describe)
  to verify columns and bind types, and builder constants should be coerced by column type.
- Not covered: SQL-query LOVs, cascading LOVs, `APP_USER`-style application binds, Oracle
  dialect.
