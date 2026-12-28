import { expect, test } from "@playwright/test";

import { APP, createAndOpen, signIn } from "./support";

const INBOX = `${APP}/inbox`;

test("an approver delegates to a colleague, who approves on their behalf until it is revoked (E09-009)", async ({
  browser,
}) => {
  const description = `E2E delegation ${Date.now()}`;
  const approver = await (await browser.newContext()).newPage();
  await signIn(approver, "rina", INBOX);

  // rina delegates her tasks to fajar for this week (the form's default dates).
  const form = approver.getByRole("form", { name: "New delegation" });
  await form.getByLabel("Delegate to (user name)").fill("fajar");
  await form.getByLabel(/Reason/).fill("On leave");
  await form.getByRole("button", { name: "Delegate my tasks" }).click();
  await expect(approver.getByRole("status")).toHaveText("Your tasks are delegated for the chosen period.");
  const given = approver.getByTestId("delegation").filter({ hasText: "To fajar" });
  await expect(given).toContainText("active");
  await expect(given).toContainText("On leave");
  // A second delegation for the same days overlaps the first.
  await form.getByLabel("Delegate to (user name)").fill("andi");
  await form.getByRole("button", { name: "Delegate my tasks" }).click();
  // Filtered by text: Next.js's route announcer is an alert too.
  await expect(approver.getByRole("alert").filter({ hasText: "overlaps one of your delegations" })).toBeVisible();

  const requester = await (await browser.newContext()).newPage();
  await signIn(requester, "andi");
  await createAndOpen(requester, description, "1.000.000");
  await requester.getByTestId("workflow-panel").getByRole("button", { name: "Submit for approval" }).click();
  await expect(requester.getByTestId("workflow-status")).toContainText("In approval: Department approval");

  // fajar (finance) sees rina's department task, marked, with its due date, and approves it.
  const delegate = await (await browser.newContext()).newPage();
  await signIn(delegate, "fajar", INBOX);
  await expect(delegate.getByTestId("delegation").filter({ hasText: "From rina" })).toBeVisible();
  const card = delegate.getByTestId("inbox-task").filter({ hasText: description });
  await expect(card).toHaveCount(1);
  await expect(card.getByTestId("task-badges")).toContainText("On behalf of rina");
  await expect(card.getByTestId("task-badges")).toContainText("Due ");
  await card.getByLabel(/Comment/).fill("Approved for rina");
  await card.getByRole("button", { name: "Approve" }).click();
  await expect(delegate.getByRole("status")).toContainText("is approved");

  // The request's history shows who decided.
  await requester.reload();
  const history = requester.getByRole("region", { name: "Approval History" });
  await expect(history.getByTestId("history-entry").last()).toContainText("Approved by fajar on behalf of rina");

  // rina revokes; fajar no longer receives her tasks.
  await approver.reload();
  await approver.getByRole("button", { name: "Revoke delegation to fajar" }).click();
  await expect(approver.getByRole("status")).toHaveText("The delegation was revoked.");
  await expect(approver.getByTestId("delegation").filter({ hasText: "To fajar" })).toHaveCount(0);
  await delegate.reload();
  await expect(delegate.getByTestId("delegation").filter({ hasText: "From rina" })).toHaveCount(0);
});
