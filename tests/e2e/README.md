# Browser end-to-end tests (E01-009)

Playwright tests that drive the web app in Chromium against a running stack with the
Purchase Request demo set up. CI runs them in the compose job after the smoke test.

```bash
# 1. the stack (see docs/DEPLOYMENT.md) and the demo
docker compose -f deploy/compose/compose.yaml --env-file .env up -d --build --wait
DEMO_PASSWORD='choose-a-long-password' examples/purchase-request/setup.sh
# 2. the tests
cd tests/e2e
npm ci
npx playwright install --with-deps chromium
DEMO_PASSWORD='choose-a-long-password' npx playwright test
```

| Variable | Default | Meaning |
| --- | --- | --- |
| `DEMO_PASSWORD` | (required) | password of the demo users `andi`, `hana`, `rina`, `fajar`, `nadia` |
| `RUSTAPEX_BOOTSTRAP_ADMIN_PASSWORD` | (required for `05-builder` to `08-generator-undo-diff`) | password of the bootstrap administrator, from `.env` |
| `RUSTAPEX_BOOTSTRAP_ADMIN_USERNAME` | `admin` | its user name |
| `E2E_BASE_URL` | `http://localhost:3000` | the web app (keep `localhost`: the session cookie is `Secure`) |
| `E2E_API_URL` | `http://127.0.0.1:8080/api/v1` | the server API, for direct calls |

The specs change the demo data, so they run one at a time in file order, and the request
lifecycle test removes what it creates. Run them against a fresh demo (`docker compose down -v`
first) when a run was interrupted. On failure CI uploads the HTML report with traces and
screenshots as the `playwright-report` artifact.

| Spec | Covers |
| --- | --- |
| `01-sign-in` | redirect to sign-in, wrong password, sign-in, sign-out kills the session |
| `02-report` | paging, sorting, search on the interactive report |
| `03-request-lifecycle` | create with validation errors, update, delete (with confirmation) |
| `04-roles` | `APPROVER` and `FINANCE`: no create/edit links, 403 page, 403 from the API |
| `05-builder` | Builder as `admin`: create an application, duplicate slug refused, add/duplicate/delete pages, publish, edit and publish again, roll back, Metadata tab |
| `06-page-designer` | Page Designer on a draft of the demo: select in the tree and on the canvas, add a text item from the palette (refused with nothing selected), reload, move it, removal of a used item refused, remove it |
| `07-inspector-dnd-preview` | drag a text item from the palette into a form region, edit its label in the inspector and reload, a value the schema refuses, draft preview at desktop/tablet/mobile width, a runtime user (`andi`) gets no draft preview |
| `08-generator-undo-diff` | CRUD generator on a new application: secret outside `RUSTAPEX_DB_*` and unknown table refused, pages from `purchase_requests`; duplicate an item, undo restores the exact metadata, redo, undo; diff r1 vs r2 lists the added pages, regions and items; publish, create a request through the generated form (department list of values), delete it |
| `11-approval` | `andi` submits a saved request from its form with a comment, `rina` approves it in the Inbox, the form then shows it approved with no actions; cancel with a comment and submit again |
| `12-conditional-routing` | above Rp 50,000,000: `rina` approves the department step, `fajar` (finance) sees the task only then and approves it; exactly Rp 50,000,000: `rina` alone approves it and finance never sees it |
| `13-approval-history` | `andi` submits, cancels and submits again with comments, `rina` approves with a comment; the form's *Approval History* lists all four entries with actor, comment, rounds, steps and a timestamp |
| `14-delegation` | `rina` delegates her tasks to `fajar` from the Inbox (an overlapping second delegation is refused), `andi` submits, `fajar` sees the task *On behalf of rina* with its due date and approves it, the history shows *Approved by fajar on behalf of rina*, `rina` revokes |
| `15-email-notification` | `andi` submits a request; within seconds Mailpit holds a plain-text approval request to `rina@example.test` with the key, step, requester, due date and inbox link, and nothing to `andi` (needs the stack's Mailpit; `MAILPIT_URL`, default `http://127.0.0.1:8025`) |
| `16-audit-viewer` | `nadia` (AUDITOR) opens the Builder's audit trail, filters her own sign-ins, opens an entry's details and exports the filtered rows as CSV, which is itself audited; `rina` (application roles only) gets *forbidden* on the page and the export |
| `17-row-policies` | `andi` (IT) creates a request; `hana` (HR) sees HR's seven requests only, does not find or open andi's, and is offered no other department; `rina` (approver) sees it |
