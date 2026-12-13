import { expect, test, type Browser, type Page } from "@playwright/test";

import { APP, createAndOpen, signIn } from "./support";

const INBOX = `${APP}/inbox`;

async function openAs(browser: Browser, username: string, next?: string): Promise<Page> {
  const page = await (await browser.newContext()).newPage();
  await signIn(page, username, next);
  return page;
}

/** Approves the task for `description` in the signed-in user's inbox. */
async function approve(page: Page, description: string, step: string): Promise<void> {
  await page.goto(INBOX);
  const card = page.getByTestId("inbox-task").filter({ hasText: description });
  await expect(card).toHaveCount(1);
  await expect(card.getByRole("heading")).toHaveText(`Purchase Request Approval · ${step}`);
  await card.getByRole("button", { name: "Approve" }).click();
}

async function submit(page: Page): Promise<void> {
  const panel = page.getByTestId("workflow-panel");
  await panel.getByRole("button", { name: "Submit for approval" }).click();
  await expect(panel.getByTestId("workflow-status")).toHaveText(
    "In approval: Department approval · submitted by andi",
  );
}

test("a request above Rp 50,000,000 needs department approval and then finance review (E09-006)", async ({
  browser,
}) => {
  const description = `E2E finance ${Date.now()}`;
  const requester = await openAs(browser, "andi");
  await createAndOpen(requester, description, "60.000.000");
  await submit(requester);

  // Finance has nothing until the department has approved.
  const finance = await openAs(browser, "fajar", INBOX);
  await expect(finance.getByTestId("inbox-task").filter({ hasText: description })).toHaveCount(0);

  const approver = await openAs(browser, "rina", INBOX);
  await approve(approver, description, "Department approval");
  await expect(approver.getByRole("status")).toContainText("moved on to the next approver");
  await expect(approver.getByTestId("inbox-task").filter({ hasText: description })).toHaveCount(0);

  const panel = requester.getByTestId("workflow-panel");
  await requester.reload();
  await expect(panel.getByTestId("workflow-status")).toHaveText("In approval: Finance review · submitted by andi");

  await approve(finance, description, "Finance review");
  await expect(finance.getByRole("status")).toContainText("is approved");

  await requester.reload();
  await expect(panel.getByTestId("workflow-status")).toHaveText("Approved · submitted by andi");
});

test("a request of exactly Rp 50,000,000 needs department approval only (E09-006)", async ({ browser }) => {
  const description = `E2E limit ${Date.now()}`;
  const requester = await openAs(browser, "andi");
  await createAndOpen(requester, description, "50.000.000");
  await submit(requester);

  const approver = await openAs(browser, "rina", INBOX);
  await approve(approver, description, "Department approval");
  await expect(approver.getByRole("status")).toContainText("is approved");

  await requester.reload();
  await expect(requester.getByTestId("workflow-status")).toHaveText("Approved · submitted by andi");
  const finance = await openAs(browser, "fajar", INBOX);
  await expect(finance.getByTestId("inbox-task").filter({ hasText: description })).toHaveCount(0);
});
