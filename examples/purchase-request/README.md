# Purchase Request — reference application

The Phase 1 acceptance demo (E04-014): a small but real business application built only from
metadata (`app.yaml`) on top of an ordinary PostgreSQL table (`schema.sql`).

| Capability | Where |
| --- | --- |
| Sign-in, sessions, CSRF, sign-out | every page (`security.authentication: true`) |
| Application roles and page/button authorization | `APP_USER`, `APPROVER`, `FINANCE` |
| Navigation that only shows what the viewer may open | `navigation` |
| Interactive report: paging (25 rows), sorting, search, column filters, column chooser, view saved per user, row links | page `request_list` |
| Form bound to a table: create, update, delete, audit | page `request_form` |
| Server-side validation, required items, format mask | `validations`, `required`, `format_mask` |
| Table list of values (values outside the list are refused) | item `department` |
| Dynamic action: a large amount shows the finance notice (Phase 3) | action `finance_threshold` |
| Optimistic locking: a save over someone else's change is refused (Phase 3) | every update and delete |
| Report over a SQL query, filtered by values kept for each user (Phase 3) | page `requests_by_department` |
| List of values from a SQL query (Phase 3) | item `department` on `requests_by_department` |
| Approval workflow: submit, inbox, approve / reject / return, finance review above Rp 50,000,000, history, due date, delegation (Phase 3) | `workflows`, region `approval_history`, `/inbox` |
| Row policies: a requester sees and changes only their own department's requests, in every report, form, list, query and workflow action (Phase 3) | `row_policies`, `security.user_attributes` |
| Approval request emails, caught by the stack's Mailpit (Phase 3) | job `mail.approval_request` |
| REST API with an OpenAPI document, under the same roles and row policies; the status stays the workflow's (Phase 3) | `rest_api`, `/api/v1/rest/purchase-request` |
| Custom endpoint: requests and amounts per department and status, by status and date (Phase 3) | endpoint `request_totals`, `/v1/request_totals` |
| Editable grid: the request's lines added, changed and deleted inline, saved in one transaction (Phase 4) | region `request_lines`, table `purchase_request_lines` |
| File item: a PDF or picture attachment checked by content and size, downloaded with a signed link (Phase 4) | item `attachment`, column `attachment_id` |
| Dashboard: KPIs and bar and pie charts from aggregate queries, cards in tabs, a dialog, all under the row policies (Phase 4) | page `dashboard` |
| Theme: colour, font and radius tokens checked for contrast (Phase 4) | `themes`, `application.settings.theme` |

## Run it

On the Docker Compose stack (see `docs/DEPLOYMENT.md`), with `RUSTAPEX_DB_PRIMARY` in `.env`
pointing at the stack's database:

```bash
docker compose -f deploy/compose/compose.yaml --env-file .env up -d --build --wait
DEMO_PASSWORD='choose-a-long-password' examples/purchase-request/setup.sh
```

`setup.sh` creates the tables and 40 sample requests, imports and publishes the application,
creates the users `andi`, `hana`, `rina`, `fajar` and `nadia` with `DEMO_PASSWORD` (at least 12 characters,
and it must not contain a user name) and `@example.test` addresses, and assigns their roles: `nadia`
is an AUDITOR (platform role) with no application role. `andi` belongs to the department IT and
`hana` to HR (`rustapex app set-attribute`). It is safe
to run again. Emails land in the stack's Mailpit: <http://127.0.0.1:8025>.

Open <http://localhost:3000/apps/purchase-request>.

## Walkthrough

1. Sign in as **andi** (`APP_USER`). The report lists 40 requests, newest first, 25 per page.
   Sort by a column, search for `server rack`, page to the second page. Add the filter
   *Department equals IT*, hide *Description* under *Columns* and press *Save report*: the report
   opens this way for you until you press *Reset*.
2. Press **New Request**. Leave the description empty and enter `-5` as amount, then **Save**: each
   item shows its error and nothing is stored. Pick a department, fix the values, **Save**: the
   request gets the next number (`PR-00041`) and you are back on the report. While you type an
   amount over 50.000.000 the finance notice shows under the form; it hides again below that.
3. Open the new request with its row link, change the amount, **Save**. Then **Delete** it.
   Each change is in `audit_logs` with `andi` as actor. Open the same request in two tabs and save
   both: the second save is refused (409) and asks you to reload, and the refusal is audited as
   `conflict`.
4. Back on the report as **andi**, press **By Department**. Pick *Information Technology* and
   *Approved*, then **Apply**: the report below shows only those requests. Its rows come from a
   SQL query whose bind variables (`:P20_DEPARTMENT`, `:P20_STATUS`) are bound from the values the
   server keeps for you, never from the URL. Leave the page and come back: the filters are still
   set. The department list comes from a query too.
5. Sign out, sign in as **rina** (`APPROVER`). The report is there, but without the **New Request**
   button, the **New Request** menu entry, the **By Department** button and the row links. Opening
   `/apps/purchase-request/requests/edit` directly answers **403** and is audited as
   `access_denied`; so is a direct API call to the submit endpoint.
6. As **andi**, open a request and press **Submit for approval**. Within seconds Mailpit
   (<http://127.0.0.1:8025>) shows a plain-text approval request to `rina@example.test`. Sign in
   as **rina**, open **Inbox** and approve it. Above Rp 50,000,000, **fajar** gets the finance
   review next, by email and in his inbox. The request's form shows its approval history.
7. Sign in as **nadia** at <http://localhost:3000/builder/audit>: the audit trail shows the
   sign-ins, saves and approval decisions above. Filter by user, action, application or date and
   press **Export CSV**. rina cannot open it.
8. Sign in as **hana**: the same report shows HR's requests only, and the link to one of andi's
   requests answers *not found*. rina and fajar see every department.
9. As **andi**, open a saved request. Under **Lines**, press **Add row**, fill in an item, a
   quantity and a unit, change a quantity in another row and press **Delete** on a third, then
   **Save rows**: all of it is saved in one transaction, or nothing when a row is not valid (the
   error shows on its cell). Choose a PDF under **Attachment** and **Save**: opened again, the
   request offers the file as a download. A file named `.pdf` that is really HTML or a program is
   refused, and so is one over 5 MB.
10. As **hana**, open **Dashboard**. The KPIs, the bar chart and the pie chart count HR's
    requests only; as **rina** the pie shows every department. Switch between the **Recent** and
    **Notes** tabs with the mouse or the arrow keys, and open **About these figures**: the dialog
    keeps the focus until you close it or press Escape. The blue buttons and menu come from the
    `harbor` theme; set `settings.theme: default` and publish again to see the built-in look.
11. Sign out: the old session cookie no longer works.

The same scenario runs in CI as an API test (`crates/rustapex-server/tests/purchase_request.rs`)
and in the browser (`tests/e2e`).

## What it does not show yet

These are known limits, not configuration you can switch on:

- **Separate read and write policies.** A row policy covers reading and writing alike: whoever sees
  a request of their department may also edit it.
- **Save vs. submit.** Both buttons would run the same pipeline; the demo has only **Save**.
- **Cascading lists of values.** The demo has no list that depends on another item; the
  runtime supports them (`lov.parents`, see `docs/METADATA-SCHEMA.md`).
