import { expect, test, type Page } from "@playwright/test";

import { API, demoPassword, signInAdmin, submitSignIn } from "./support";

/** The signed-in browser's session cookie and CSRF token, for direct API calls. */
async function sessionHeaders(page: Page): Promise<Record<string, string>> {
  const cookie = (await page.context().cookies()).find((c) => c.name === "__Host-rustapex_session");
  expect(cookie).toBeDefined();
  const headers = { cookie: `${cookie!.name}=${cookie!.value}` };
  const session = await page.request.get(`${API}/auth/session`, { headers });
  expect(session.status()).toBe(200);
  const { csrf_token: csrf } = (await session.json()) as { csrf_token: string };
  return { ...headers, "x-csrf-token": csrf };
}

/**
 * A small application (schema 1.11) whose endpoint queues a job that changes a purchase
 * request: with a request that does not exist, the job's one attempt fails and it is dead.
 */
function jobsApp(stamp: string) {
  return {
    schema_version: "1.11",
    application: {
      id: `app_e2e_jobs_${stamp}`,
      name: `E2E Jobs ${stamp}`,
      slug: `e2e-jobs-${stamp}`,
      version: "0.1.0",
      security: { roles: ["APP_USER"] },
    },
    datasources: { primary: { type: "postgres", connection_secret: "RUSTAPEX_DB_PRIMARY" } },
    pages: [{ id: "home", page_number: 1, name: "Home", path: "/", regions: [{ id: "intro", type: "region", text: "Jobs" }] }],
    jobs: [
      {
        id: "rename_request",
        roles: ["APP_USER"],
        max_attempts: 1,
        parameters: [{ name: "id", type: "integer", required: true }],
        process: {
          type: "write",
          operation: "update",
          datasource: "primary",
          table: "purchase_requests",
          primary_key: "id",
          key: "id",
          values: { description: { value: "Renamed by a job" } },
        },
      },
    ],
    rest_api: {
      endpoints: [
        {
          name: "rename_later",
          version: 1,
          method: "post",
          parameters: [{ name: "id", type: "integer", required: true }],
          process: { type: "enqueue", job: "rename_request" },
          authorization: { roles: ["APP_USER"] },
        },
      ],
    },
  };
}

test("an administrator queues a dead application job again from the Builder (E02-008)", async ({ page }) => {
  await signInAdmin(page);
  const headers = await sessionHeaders(page);
  const stamp = Date.now().toString(36);
  const app = jobsApp(stamp);
  const slug = app.application.slug;
  const username = process.env.RUSTAPEX_BOOTSTRAP_ADMIN_USERNAME ?? "admin";

  const created = await page.request.post(`${API}/applications`, { headers, data: app });
  expect(created.status(), await created.text()).toBe(201);
  const published = await page.request.post(`${API}/applications/${slug}/publish`, { headers });
  expect(published.status(), await published.text()).toBe(200);
  const granted = await page.request.put(`${API}/applications/${slug}/roles/APP_USER/users/${username}`, { headers });
  expect(granted.ok(), await granted.text()).toBe(true);

  // The endpoint answers 202 with the job; the server's worker runs it, and it dies.
  const queued = await page.request.post(`${API}/rest/${slug}/v1/rename_later`, { headers, data: { id: 999999999 } });
  expect(queued.status(), await queued.text()).toBe(202);
  const { job_id: id } = (await queued.json()) as { job_id: string };
  await expect
    .poll(async () => ((await (await page.request.get(`${API}/jobs/${id}`, { headers })).json()) as { job: { status: string } }).job.status, {
      timeout: 30_000,
    })
    .toBe("dead");

  // The Jobs page lists the application's dead jobs.
  await page.getByRole("link", { name: "Jobs" }).click();
  await expect(page).toHaveURL("/builder/jobs");
  await expect(page.getByRole("heading", { name: "Background jobs" })).toBeVisible();
  await page.goto(`/builder/jobs?status=dead&application=${slug}`);
  const row = page.getByTestId("job-row");
  await expect(row).toHaveCount(1);
  await expect(row).toContainText("rename_request");
  await expect(row).toContainText(`runs as ${username}`);
  await expect(row.getByTestId("job-status")).toHaveText("dead");

  // Its trail, then the requeue: two steps, with another number of attempts.
  await row.getByRole("link", { name: "app.job" }).click();
  await expect(page).toHaveURL(`/builder/jobs/${id}`);
  await expect(page.getByTestId("job-detail-status")).toHaveText("dead");
  await page.getByRole("button", { name: "Queue again…" }).click();
  const form = page.getByRole("form", { name: "Queue the job again" });
  await form.getByLabel("Attempts").fill("2");
  await form.getByRole("button", { name: "Confirm" }).click();
  await expect(page.getByRole("status").filter({ hasText: "The job is queued again with 2 attempts." })).toBeVisible();
  await page.reload();
  await expect(page.getByTestId("job-event").filter({ hasText: "requeued" })).toHaveCount(1);

  // The requeue is audited.
  await page.goto(`/builder/audit?action=job_requeued&application=${slug}`);
  await expect(page.getByTestId("audit-action").first()).toHaveText("job_requeued");
});

test("an auditor reads the jobs but cannot queue one again (E02-008)", async ({ page }) => {
  await page.goto(`/login?${new URLSearchParams({ next: "/builder/jobs" }).toString()}`);
  await submitSignIn(page, "nadia", demoPassword(), "/builder/jobs");
  await expect(page).toHaveURL("/builder/jobs");
  await expect(page.getByTestId("signed-in-user")).toContainText("nadia");
  await expect(page.getByRole("heading", { name: "Background jobs" })).toBeVisible();
  await page.goto("/builder/jobs?status=all");
  await expect(page.getByTestId("jobs-count")).toBeVisible();
  await expect(page.getByRole("button", { name: "Queue again…" })).toHaveCount(0);
});
