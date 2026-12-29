import { readFile } from "node:fs/promises";

import { expect, test, type Page } from "@playwright/test";

import { demoPassword, submitSignIn } from "./support";

const AUDIT = "/builder/audit";

/** Signs in to the Builder's audit page; its header shows the user with their platform roles. */
async function signInToAudit(page: Page, username: string): Promise<void> {
  await page.goto(`/login?${new URLSearchParams({ next: AUDIT }).toString()}`);
  await submitSignIn(page, username, demoPassword(), AUDIT);
  await expect(page).toHaveURL(AUDIT);
  await expect(page.getByTestId("signed-in-user")).toContainText(username);
}

test("an auditor filters the audit trail and exports it as CSV (E07-013)", async ({ page }) => {
  await signInToAudit(page, "nadia");
  await expect(page.getByRole("heading", { name: "Audit trail" })).toBeVisible();
  await expect(page.getByRole("link", { name: "Audit trail" })).toBeVisible();
  await expect(page.getByTestId("audit-table")).toBeVisible();

  // Her own sign-in is in the trail.
  const form = page.getByRole("form", { name: "Filter the audit trail" });
  await form.getByLabel("User").fill("nadia");
  await form.getByLabel("Action").fill("login");
  await form.getByRole("button", { name: "Apply" }).click();
  await expect(page).toHaveURL(/[?&]actor=nadia/);
  const actions = page.getByTestId("audit-action");
  await expect(actions.first()).toHaveText("login");
  for (const text of await actions.allTextContents()) expect(text).toBe("login");
  await page.getByTestId("audit-row").first().getByText("Show").click();
  await expect(page.getByTestId("audit-row").first()).toContainText('"user_agent"');

  // The export carries the same filters.
  const downloading = page.waitForEvent("download");
  await page.getByTestId("audit-export").click();
  const download = await downloading;
  expect(download.suggestedFilename()).toMatch(/^rustapex-audit-\d{8}T\d{6}Z\.csv$/);
  const csv = await readFile(await download.path(), "utf8");
  const lines = csv.split("\r\n").filter((l) => l !== "");
  expect(lines[0]).toBe(
    "created_at,application,actor,actor_id,action,object_type,object_id,ip_address,correlation_id,old_data,new_data,id",
  );
  expect(lines.length).toBeGreaterThan(1);
  for (const line of lines.slice(1)) expect(line).toMatch(/^[^,]+,,nadia,[^,]*,login,security,nadia,/);

  // Exports are audited too.
  await page.goto(`${AUDIT}?action=audit_exported&actor=nadia`);
  await expect(page.getByTestId("audit-action").first()).toHaveText("audit_exported");
});

test("an application user cannot read the audit trail (E07-013)", async ({ page }) => {
  await signInToAudit(page, "rina");
  await expect(page.getByRole("alert").filter({ hasText: "permission" })).toBeVisible();
  await expect(page.getByTestId("audit-table")).toHaveCount(0);
  await expect(page.getByRole("link", { name: "Audit trail" })).toHaveCount(0);
  const res = await page.request.get(`${AUDIT}/export`);
  expect(res.status()).toBe(403);
  expect(res.headers()["content-type"]).toContain("text/plain");
});
