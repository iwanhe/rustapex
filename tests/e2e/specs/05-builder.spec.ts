import { expect, test, type Page } from "@playwright/test";

import { signInAdmin } from "./support";

/** The Builder's confirmation of an action, announced as a status. */
const notice = (page: Page, text: string) => page.getByRole("status").filter({ hasText: text });

test("an administrator builds, publishes and rolls back an application in the Builder", async ({ page }) => {
  const stamp = Date.now().toString(36);
  const name = `E2E Inventory ${stamp}`;
  const slug = `e2e-inventory-${stamp}`;
  const appPage = `/builder/apps/${slug}`;
  await signInAdmin(page);

  // #30 Create: slug and id follow the name; the app starts as draft r1 with a home page.
  await page.getByRole("link", { name: "New application" }).click();
  await expect(page).toHaveURL("/builder/new");
  const create = page.getByRole("form", { name: "New application" });
  await create.getByLabel("Name").fill(name);
  await expect(create.getByLabel("Slug")).toHaveValue(slug);
  await expect(create.getByLabel("Application id")).toHaveValue(`app_${slug.replaceAll("-", "_")}`);
  await create.getByLabel("Time zone").fill("Asia/Jakarta");
  await create.getByRole("button", { name: "Create application" }).click();
  await expect(page).toHaveURL(`${appPage}?created=1`);
  await expect(page.getByText("Application created as draft r1.")).toBeVisible();
  const pages = page.getByRole("table", { name: "Pages" });
  await expect(pages.getByRole("row")).toHaveCount(2);
  await expect(pages.getByRole("row").nth(1)).toContainText("Home");

  // The same slug again: the server's message lands on the Slug field.
  await page.goto("/builder/new");
  await create.getByLabel("Name").fill(name);
  await create.getByLabel("Application id").fill(`app_other_${stamp.replaceAll("-", "_")}`);
  await create.getByRole("button", { name: "Create application" }).click();
  await expect(create.getByLabel("Slug")).toHaveAttribute("aria-invalid", "true");
  await expect(create.getByText(`an application with slug \`${slug}\` already exists`)).toBeVisible();
  await expect(create.getByLabel("Name")).toHaveValue(name);

  // #31 Pages: add, refuse a duplicate path, duplicate, delete.
  await page.goto(appPage);
  const add = page.getByRole("form", { name: "Add page" });
  await add.getByLabel("Page name").fill("Stock");
  await expect(add.getByLabel("Page number")).toHaveValue("2");
  await add.getByLabel("Path").fill("/stock");
  await add.getByRole("button", { name: "Add page" }).click();
  await expect(notice(page, "Page 2 “Stock” added. Saved to draft r1.")).toBeVisible();
  await expect(pages.getByRole("row")).toHaveCount(3);

  await add.getByLabel("Page name").fill("Stock again");
  await add.getByLabel("Path").fill("/stock");
  await add.getByRole("button", { name: "Add page" }).click();
  await expect(page.getByRole("alert").filter({ hasText: "The path /stock is already used by “Stock”." })).toBeVisible();
  // The refused input stays in the form for correction.
  await expect(add.getByLabel("Page name")).toHaveValue("Stock again");

  await page.getByRole("button", { name: "Duplicate page 2" }).click();
  const copy = page.getByRole("form", { name: "Duplicate page 2" });
  await expect(copy.getByLabel("Page number")).toHaveValue("3");
  await copy.getByRole("button", { name: "Duplicate" }).click();
  await expect(notice(page, "Page 2 copied to page 3 “Stock (copy)”. Saved to draft r1.")).toBeVisible();
  await expect(pages.getByRole("row")).toHaveCount(4);

  await page.getByRole("button", { name: "Delete page 3" }).click();
  await page.getByRole("form", { name: "Delete page 3" }).getByRole("button", { name: "Delete page" }).click();
  await expect(notice(page, "Page 3 “Stock (copy)” deleted. Saved to draft r1.")).toBeVisible();
  await expect(pages.getByRole("row")).toHaveCount(3);

  // The menu lists the new page.
  await page.getByRole("link", { name: "Menu", exact: true }).click();
  await expect(page.getByRole("list", { name: "Menu entries" }).getByRole("listitem")).toHaveCount(2);

  // #38 Publish in two steps; the runtime shows the page.
  await page.getByRole("button", { name: "Publish…" }).click();
  await page.getByRole("button", { name: "Publish r1" }).click();
  await expect(notice(page, "Revision r1 is live.")).toBeVisible();
  await page.goto(`/apps/${slug}/stock`);
  await expect(page.getByRole("heading", { level: 1, name: "Stock", exact: true })).toBeVisible();

  // An edit of the live version opens draft r2; publish it.
  await page.goto(appPage);
  await expect(page.getByText("Showing live r1.")).toBeVisible();
  await page.getByRole("button", { name: "Edit page 2" }).click();
  const edit = page.getByRole("form", { name: "Edit page 2" });
  await edit.getByLabel("Page name").fill("Stock Levels");
  await edit.getByRole("button", { name: "Save page" }).click();
  await expect(notice(page, "Page 2 “Stock Levels” saved. Saved to draft r2.")).toBeVisible();
  await page.getByRole("button", { name: "Publish…" }).click();
  await page.getByRole("button", { name: "Publish r2" }).click();
  await expect(notice(page, "Revision r2 is live.")).toBeVisible();
  await page.goto(`/apps/${slug}/stock`);
  await expect(page.getByRole("heading", { level: 1, name: "Stock Levels", exact: true })).toBeVisible();

  // Roll back to r1 from the version history.
  await page.goto(`${appPage}?tab=history`);
  await page.getByRole("button", { name: "Roll back to r1" }).click();
  await page.getByRole("form", { name: "Confirm rollback to r1" }).getByRole("button", { name: "Roll back to r1" }).click();
  await expect(notice(page, "Revision r1 is live again.")).toBeVisible();
  await page.goto(`/apps/${slug}/stock`);
  await expect(page.getByRole("heading", { level: 1, name: "Stock", exact: true })).toBeVisible();

  // The Metadata tab shows the YAML of the version being edited.
  await page.goto(`${appPage}?tab=metadata`);
  await expect(page.getByRole("heading", { name: /^Metadata \(r1, read-only\)$/ })).toBeVisible();
  await expect(page.locator("pre")).toContainText(`slug: ${slug}`);
});
