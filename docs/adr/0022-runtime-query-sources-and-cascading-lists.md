# ADR-0022: Runtime query sources, query lists of values and cascading lists

- Status: Accepted
- Date: 2026-12-12

## Context

ADR-0015 added query sources (SQL text and the query builder) to metadata schema 1.1 but refused
to publish them, because a query needs item values on pages without a form (filters, search
fields) and the platform had no page state there. Session 15 of Phase 3 closes that gap:

- #123 runs query sources at runtime;
- #124 adds lists of values (LOVs) read from a query;
- #122 adds cascading LOVs, whose entries depend on the value of other items.

ADR-0008 still holds: SQL text is static and every value is a `$n` parameter. ADR-0013 still
holds: the page state lives on the server and the browser cannot change what it may not change.
Iwan's decision for Phase 3 stands: publishing describes statements against the application
datasource, so **a publish fails if that database is unreachable** (503), as table checks already
do (ADR-0014).

## Decision

1. **Describe, never execute, at publish.** Publish and rollback ask the datasource to prepare
   every query source and every query LOV (`Datasource::describe_query`, PostgreSQL: a prepared
   statement that is never executed) and read back its parameter and column types. A statement
   the database refuses, a parameter type the runtime cannot bind, or a column problem is a
   `catalog` issue (422) at `…/source/query` or `…/items[x]/lov/query`. Column problems: a name
   that is not a plain lowercase identifier (`?column?`), and the same name twice. A report
   needs at least one column; a query LOV exactly two, **label first, then value**. Described
   statements are cached with the table catalogue and forgotten on the same notifications.
2. **Binds by name.** `NamedQuery::render_by_name` gives each distinct bind one `$n`, so
   `(:P10_X::text is null or col = :P10_X)` binds one value. PostgreSQL must infer a parameter's
   type from its first use; when it cannot, the refusal says so and suggests a cast
   (`:P10_ITEM::text is null`). Values are coerced to the described parameter types (text,
   integers, numeric, boolean, date, timestamp, uuid); a value that does not fit is a 422 on the
   item.
3. **`:APP_USER` is an application bind.** It is the signed-in username, or null for an anonymous
   page. It is the only application bind; others are refused when the document is validated.
4. **Report rows from a query.** The rows endpoint wraps the statement as
   `select … from (<statement>) as q`, so paging, column sorting and search work as for tables,
   on the described columns. Item binds come from the **page state** of the signed-in user (same
   application revision), over the item defaults. They never come from request parameters: the
   rows endpoint answers 400 for an unknown parameter, so a URL cannot set a filter the page
   state does not hold.
5. **Filter regions.** A page without a sourced form may have a plain `region` with items and a
   submit button with operation `none`. Submitting it validates the items and stores them in the
   page state; nothing is written to a table. `GET page/state` on such a page returns the stored
   values, so a filter survives a reload. The web app renders such a region as a form, and after
   Apply refreshes the page so its reports read again.
6. **Query LOVs.** `lov: {datasource, query}` (SQL or query builder) is read as
   `select … from (<statement>) as q("label","value")`, ordered by label, paged and searched like
   a table LOV (ADR-0014). Its binds follow decision 4. A submitted value must be in the list,
   read with the submitted values of the page.
7. **Cascading table LOVs.** `lov.parents: [{item, column}]` (at most 4) filters a table LOV by
   `column = <value of item>`; a parent without a value matches nothing. A query LOV cascades by
   binding the parent items in its statement. Metadata validation refuses unknown parents, a
   parent on another page, a list that is its own parent, and cycles; publish checks each parent
   column against the catalogue.
8. **Who may change a parent.** The LOV endpoint reads parent values from the page state, and
   accepts `P10_ITEM=value` overrides only for items the viewer may submit on that page (403
   otherwise; 400 for an item that is not a parent of the list or is unknown). `page/state`
   returns `lov_parents` (list → parents) with only those parents, plus the first page of entries
   for table and query lists. On submit, list membership is checked against the merged submitted
   values, so a browser cannot pair a child value with a parent it did not submit.
9. **The browser clears dependents.** When a parent changes, the web app clears every dependent
   list (nearest first, cycle-safe) and reloads its entries with the new parent values; a request
   counter drops stale answers.
10. **`execute_query` stays refused.** A report already reads its query again on page load, after
    a filter submit, or on a `refresh` step; the step would add nothing. Its message now says so.

## Consequences

- Builders can publish APEX-style SQL reports with filters, dropdowns from SQL and dependent
  dropdowns. ADR-0015 decision 4 is superseded.
- A query LOV needs schema 1.1; `lov.parents` works in 1.0 and 1.1. Breaking: applications whose
  query sources referred to a missing table or column, or used an untyped bind, now fail publish
  with a `catalog` issue instead of the generic "not supported yet".
- The datasource account's grants remain the security boundary; describing a statement needs the
  same privileges as running it.
- The demo application is schema 1.1, version 1.3.0, with a "Requests by Department" page that
  uses a filter region, a query LOV and an SQL report.
- Not covered: Oracle dialect (Phase 5), cascading static lists, query LOVs with more than two
  columns (display extras), server-side `refresh` of one region without a page reload.
