# ADR-0029: Row policies over user attributes, enforced on every path to the data

- Status: Accepted
- Date: 2026-12-29

## Context

E07-012 (#55) asks for declarative row filters bound to session attributes: users must not read
other departments' rows. Until now authorization stopped at pages, regions, items and buttons, so
whoever could open a report saw every row, and whoever could open a form could edit any record.

The runtime reaches application tables in five ways: reports, forms, table lists of values, SQL and
query-builder sources, and workflow actions on a record. A filter that misses one of them is no
filter.

## Decision

1. **Policies are metadata, per table** (schema 1.3, `row_policies`). A policy names a datasource
   and table, `conditions` that must all hold, and `bypass_roles` it does not limit. A condition
   says that a column equals one of the viewer's values: of a user attribute, or their user name.
   When several policies name a table, all of them apply.
2. **User attributes are administered, not declared per user.** The metadata declares names
   (`security.user_attributes`); an administrator sets values per user and application through the
   API or `rustapex app set-attribute`. An attribute may have several values. Setting one grants
   access to rows, so it needs `roles:manage` and is audited (`user_attribute_set`). Values are read
   for every request, like roles.
3. **Closed by default.** No value, or nobody signed in for a user name condition, admits no rows.
   A null column matches nobody. A policy whose column no longer exists is an error, not a pass.
4. **One policy for reading and writing.** A record outside the viewer's rows cannot be read,
   changed, deleted, submitted or cancelled; it is *not found*, the same answer as for a record that
   does not exist. A create or update is checked after the write, in its transaction, against the
   stored row: a record that would lie outside is rolled back and refused with `403`. Column
   defaults and triggers therefore count.
5. **The data layer requires the rules.** `ReportAccess`, `FormAccess`, `LovAccess` and
   `render_query` take them as an argument, so a new caller cannot leave them out unnoticed.
   Policies match the datasource by its connection secret: a second name for the same database does
   not avoid them.
6. **SQL sources are rewritten.** Every reference to a protected table, at any depth, becomes
   `(select * from t as row_source where …) as t` in the parsed statement. The viewer's values are one bound
   JSON array per condition, so the text is the same for every limited viewer (ADR-0008) and its
   description is cached. A reference without a schema is always protected. A `WITH` name equal to a
   protected table is refused. Publishing describes each query in both forms.
7. **The SQL check got stricter.** `TABLE name`, and functions that read tables or run SQL named in
   a string (`table_to_xml`, `schema_to_xml`, `database_to_xml`, `ts_stat`, `ts_rewrite`, `crosstab`,
   `connectby`, `xpath_table`) are refused. They already went around the ban on system catalogues.

Deciding a workflow task is deliberately not limited: the workflow assigns the record to the
approver, whose inbox shows it as submitted.

## Alternatives

- **PostgreSQL row-level security.** Strongest, but it needs a database role or session setting per
  user on tables the application owns, and other databases differ. It can be added underneath.
- **Leaving SQL sources to their author** (`where department = :APP_DEPARTMENT`). One forgotten
  condition leaks, and nothing would notice.

## Consequences

- Views and database functions over a protected table are separate objects: a policy on the table
  does not reach through them. Give the view its own policy.
- Policies belong to one application. Another application over the same table needs its own.
- A protected table in a SQL source is a subquery, so a schema-qualified column
  (`public.t.a`) or `GROUP BY` on the primary key alone no longer works there. Publishing says so.
- Values are compared as text. An index on a `varchar` or `text` column is still used; a number or
  date column needs an expression index on its text for large tables.
- Constraint errors can still reveal that a value exists in a hidden row (a unique number, say).
- Separate read and write policies and other operators came with schema 1.9
  ([ADR-0047](0047-read-and-write-row-policies.md)), with the Builder's Security tab.
