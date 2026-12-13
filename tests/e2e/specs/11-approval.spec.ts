import { expect, test, type Page } from "@playwright/test";

import { APP, FORM, REPORT, rowCounter, search, signIn } from "./support";

/** Creates a request as the signed-in requester and opens it in the form. */
async function createAndOpen(page: Page, description: string, amount: string): Promise<void> {
  await page.goto(REPORT);
  await page.getByRole("region", { name: "Purchase Requests" }).getByRole("link", { name: "New Request" }).click();
  await expect(page).toHaveURL(FORM);
  const form = page.getByRole("form", { name: "Request Header" });
  await form.getByLabel("Request Date").fill("2026-12-01");
  await form.getByLabel("Department").selectOption({ label: "Information Technology" });
  await form.getByLabel("Description").fill(description);
  await form.getByLabel("Amount (IDR)").fill(amount);
  await form.getByRole("button", { name: "Save" }).click();
  await expect(page).toHaveURL(REPORT);
  await search(page, description);
  await expect(rowCounter(page)).toHaveText("Rows 1–1 of 1");
  await page.getByRole("link", { name: /^Open / }).click();
  await expect(page).toHaveURL(/key=/);
}

test("a requester submits from the form and the approver approves in the inbox (E09-003/004)", async ({ browser }) => {
  const description = `E2E approval ${Date.now()}`;
  const requester = await (await browser.newContext()).newPage();
  await signIn(requester, "andi");
  await createAndOpen(requester, description, "1.500.000");

  const panel = requester.getByTestId("workflow-panel");
  await expect(panel.getByTestId("workflow-status")).toHaveText("Not submitted");
  await panel.getByLabel(/Comment/).fill("Please approve before Friday");
  await panel.getByRole("button", { name: "Submit for approval" }).click();
  await expect(panel.getByRole("status")).toHaveText("The request was submitted for approval.");
  await expect(panel.getByTestId("workflow-status")).toHaveText("In approval: Department approval · submitted by andi");
  await expect(panel.getByRole("button", { name: "Submit for approval" })).toHaveCount(0);

  // The approver finds it in her inbox and approves it with a comment.
  const approver = await (await browser.newContext()).newPage();
  await signIn(approver, "rina", `${APP}/inbox`);
  const card = approver.getByTestId("inbox-task").filter({ hasText: description });
  await expect(card).toHaveCount(1);
  await expect(card.getByRole("heading")).toHaveText("Purchase Request Approval · Department approval");
  await card.getByLabel(/Comment/).fill("Within budget");
  await card.getByRole("button", { name: "Approve" }).click();
  await expect(approver.getByRole("status")).toContainText("is approved");
  await expect(approver.getByTestId("inbox-task").filter({ hasText: description })).toHaveCount(0);

  // The requester sees the result; an approved request offers no more actions.
  await requester.reload();
  await expect(panel.getByTestId("workflow-status")).toHaveText("Approved · submitted by andi");
  await expect(panel.getByRole("button")).toHaveCount(0);
});

test("a requester cancels a request in approval and may submit it again (E09-004)", async ({ page }) => {
  const description = `E2E cancel ${Date.now()}`;
  await signIn(page, "andi");
  await createAndOpen(page, description, "2.000.000");
  const panel = page.getByTestId("workflow-panel");
  await panel.getByRole("button", { name: "Submit for approval" }).click();
  await expect(panel.getByRole("button", { name: "Cancel request" })).toBeVisible();

  await panel.getByLabel(/Comment/).fill("Ordered by mistake");
  await panel.getByRole("button", { name: "Cancel request" }).click();
  await expect(panel.getByRole("status")).toHaveText("The request was cancelled.");
  await expect(panel.getByTestId("workflow-status")).toHaveText("Cancelled · submitted by andi");
  await expect(panel.getByRole("button", { name: "Submit for approval" })).toBeVisible();
});
