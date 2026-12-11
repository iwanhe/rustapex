# ADR-0008: SQL safety — static platform SQL, bound parameters, no concatenation

- Status: Accepted
- Date: 2026-12-02

## Context

Metadata-driven applications need dynamic queries (tables, columns, filters chosen in metadata),
which is the classic path to SQL injection.

## Decision

1. Platform queries are static SQL text with `$n` bind parameters. Shared column lists are
   compile-time constants; sqlx's `AssertSqlSafe` is only used to combine such constants.
2. Values are **always** bound, never interpolated.
3. Identifiers that come from metadata (tables, columns) must match `^[a-z_][a-z0-9_]*$` at schema
   level, and in E05 must additionally be verified against the datasource catalogue
   (`describe_table`) and quoted by the adapter.
4. Raw SQL sources (schema 1.1) declare their dialect, are parsed/validated, may only reference
   bind variables, and are allowlisted per application.
5. Cross-database queries use a declarative query builder rendered per adapter.

## Implementation notes (E05-004)

- `rustapex_db::Value` is the only way data reaches a statement; the PostgreSQL adapter binds every
  value with its type. `NULL` is sent with an unspecified type so the server infers it from context.
- `NamedQuery` rewrites `:NAME` bind variables outside literals, quoted identifiers, comments and
  dollar-quoted bodies. Each occurrence gets its own positional parameter so its type is inferred
  from its own context. Positional placeholders in metadata SQL are rejected.
- The adapter is the single place where non-constant SQL text is wrapped in `AssertSqlSafe`; it
  never builds SQL from values.

## Implementation notes (E05-009)

- `Dialect::quote_ident` / `quote_qualified` are the only functions that put a name into SQL text.
  Quoting makes names exact (reserved words, case) and doubles embedded quotes; empty, NUL and
  over-long names are rejected.
- Publish and rollback verify every referenced table and column against the live catalogue
  (cached per datasource secret, invalidated before each verification).

## Consequences

- SQL injection is structurally prevented rather than reviewed for.
- Some APEX-style free-form SQL needs to be adapted to bind variables during migration.
