import { expect, test } from "@playwright/test";

import { APP, createAndOpen, signIn } from "./support";

test("the request form shows its approval history: actor, action, time and comment (E09-007)", async ({ browser }) => {
  const description = `E2E history ${Date.now()}`;
  const requester = await (await browser.newContext()).newPage();
  await signIn(requester, "andi");
  await createAndOpen(requester, description, "2.500.000");

  const history = requester.getByRole("region", { name: "Approval History" });
  await expect(history).toContainText("Not submitted for approval yet.");

  // Round 1: submitted, then cancelled. Round 2: submitted again.
  const panel = requester.getByTestId("workflow-panel");
  await panel.getByLabel(/Comment/).fill("First try");
  await panel.getByRole("button", { name: "Submit for approval" }).click();
  await expect(panel.getByRole("status")).toHaveText("The request was submitted for approval.");
  await panel.getByLabel(/Comment/).fill("Wrong supplier");
  await panel.getByRole("button", { name: "Cancel request" }).click();
  await expect(panel.getByRole("status")).toHaveText("The request was cancelled.");
  await panel.getByRole("button", { name: "Submit for approval" }).click();
  await expect(panel.getByRole("status")).toHaveText("The request was submitted for approval.");

  // The approver decides in her inbox, with a comment.
  const approver = await (await browser.newContext()).newPage();
  await signIn(approver, "rina", `${APP}/inbox`);
  const card = approver.getByTestId("inbox-task").filter({ hasText: description });
  await card.getByLabel(/Comment/).fill("Supplier is fine now");
  await card.getByRole("button", { name: "Approve" }).click();
  await expect(approver.getByRole("status")).toContainText("is approved");

  await requester.reload();
  const entries = history.getByTestId("history-entry");
  await expect(entries).toHaveCount(4);
  await expect(entries.nth(0)).toContainText("Submitted by andi");
  await expect(entries.nth(0)).toContainText("First try");
  await expect(entries.nth(0)).toContainText("Round 1");
  await expect(entries.nth(1)).toContainText("Cancelled by andi");
  await expect(entries.nth(1)).toContainText("Wrong supplier");
  await expect(entries.nth(2)).toContainText("Submitted by andi");
  await expect(entries.nth(2)).toContainText("Round 2");
  await expect(entries.nth(3)).toContainText("Approved by rina");
  await expect(entries.nth(3)).toContainText("Department approval → Approved");
  await expect(entries.nth(3)).toContainText("Supplier is fine now");
  // Every entry carries a machine-readable timestamp.
  for (const time of await history.locator("time").all()) {
    await expect(time).toHaveAttribute("datetime", /^\d{4}-\d{2}-\d{2}T/);
  }
});
