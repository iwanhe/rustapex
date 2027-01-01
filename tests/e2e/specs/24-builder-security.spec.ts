import { expect, test, type Page } from "@playwright/test";

import { signInAdmin } from "./support";

/** The Builder's confirmation of an action, announced as a status. */
const notice = (page: Page, text: string) => page.getByRole("status").filter({ hasText: text });

test("the Security tab shows and edits row policies and user attributes (E07-015)", async ({ page }) => {
  await signInAdmin(page);

  // The demo: its policies in words, and the users' values of the live version.
  await page.goto("/builder/apps/purchase-request?tab=security");
  const policies = page.getByRole("list", { name: "Row policies" });
  await expect(policies.getByText("own_department_requests")).toBeVisible();
  await expect(policies.getByText("department is one of the user's department").first()).toBeVisible();
  await expect(policies.getByText("Not limited for: APPROVER, FINANCE").first()).toBeVisible();
  await expect(page.getByRole("cell", { name: "andi" }).first()).toBeVisible();
  await expect(page.getByRole("form", { name: "Set a user's values" })).toBeVisible();

  // A new application: declare an attribute, and see a policy refused without a datasource.
  const stamp = Date.now().toString(36);
  const slug = `e2e-security-${stamp}`;
  await page.goto("/builder/new");
  const create = page.getByRole("form", { name: "New application" });
  await create.getByLabel("Name").fill(`E2E Security ${stamp}`);
  await expect(create.getByLabel("Slug")).toHaveValue(slug);
  await create.getByRole("button", { name: "Create application" }).click();
  await expect(page).toHaveURL(`/builder/apps/${slug}?created=1`);

  await page.goto(`/builder/apps/${slug}?tab=security`);
  await expect(page.getByText("No row policies: users see every row their pages show.")).toBeVisible();
  const declare = page.getByRole("form", { name: "Declare an attribute" });
  await declare.getByLabel("New attribute").fill("department");
  await declare.getByRole("button", { name: "Declare" }).click();
  await expect(notice(page, "Attribute department declared. Saved to draft r1.")).toBeVisible();
  await expect(page.getByRole("list", { name: "Declared attributes" })).toContainText("department");
  await expect(page.getByText("Publish the application to give users attribute values.")).toBeVisible();

  await page.getByRole("button", { name: "Add policy" }).click();
  const form = page.getByRole("form", { name: "New policy" });
  await form.getByLabel("Id").fill("own_department");
  await form.getByLabel("Table").fill("assets");
  await form.getByRole("group", { name: "Condition 1" }).getByLabel("Column").fill("department");
  await form.getByRole("button", { name: "Add policy" }).click();
  await expect(page.getByRole("alert").filter({ hasText: "The application has no datasource yet" })).toBeVisible();
});
