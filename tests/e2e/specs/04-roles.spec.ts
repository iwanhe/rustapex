import { expect, test } from "@playwright/test";

import { API, FORM, rowCounter, signIn } from "./support";

for (const user of ["rina", "fajar"]) {
  test(`${user} reads requests but cannot create or change them`, async ({ page }) => {
    await signIn(page, user);
    await expect(rowCounter(page)).toHaveText("Rows 1–25 of 40");
    // Neither the button, the menu entry nor the row links lead to the form page.
    await expect(page.getByRole("link", { name: "New Request" })).toHaveCount(0);
    await expect(page.getByRole("link", { name: /^Open / })).toHaveCount(0);
    // The menu: the report page and the dashboard, plus the approver inbox of an application
    // with workflows (E09-003).
    await expect(page.getByRole("navigation", { name: "Application" }).getByRole("link")).toHaveText([
      "Requests",
      "Dashboard",
      "Inbox",
    ]);

    // Opening the form page directly is refused with a real 403.
    const response = await page.goto(FORM);
    expect(response?.status()).toBe(403);
    await expect(page.getByRole("heading", { name: "Access denied" })).toBeVisible();

    // So is a direct call to the submit endpoint with the user's own session and CSRF token.
    const cookie = (await page.context().cookies()).find((c) => c.name === "__Host-rustapex_session");
    expect(cookie).toBeDefined();
    const headers = { cookie: `${cookie!.name}=${cookie!.value}` };
    const session = await page.request.get(`${API}/auth/session`, { headers });
    expect(session.status()).toBe(200);
    const { csrf_token: csrf } = (await session.json()) as { csrf_token: string };
    const submit = await page.request.post(`${API}/runtime/apps/purchase-request/page/submit`, {
      headers: { ...headers, "x-csrf-token": csrf },
      data: {
        path: "/requests/edit",
        button: "SAVE",
        items: {
          P10_REQUEST_DATE: "2026-12-01",
          P10_DEPARTMENT: "IT",
          P10_DESCRIPTION: "Not allowed",
          P10_AMOUNT: "1",
        },
      },
    });
    expect(submit.status()).toBe(403);
  });
}
