import { expect, test, type Page } from "@playwright/test";

import { signInAdmin } from "./support";

/** The Builder's confirmation of an action, announced as a status. */
const notice = (page: Page, text: string) => page.getByRole("status").filter({ hasText: text });

/** The YAML of the version the Builder edits, from the Metadata tab. */
async function metadata(page: Page, appPage: string): Promise<string> {
  await page.goto(`${appPage}?tab=metadata`);
  const yaml = page.locator("pre");
  await expect(yaml).toContainText("schema_version");
  return (await yaml.textContent()) ?? "";
}

/**
 * E08-012 AC: a CRUD application generated from the demo's `purchase_requests` table, then
 * published and used to create a record. E08-011 AC: undo restores the exact previous
 * metadata. E08-013 AC: the diff of r1 and r2 lists the added pages, regions and items.
 * Works on a new application, so the demo's own pages stay as they are; the record it
 * creates is deleted again.
 */
test("a developer generates CRUD pages from a table, undoes an edit and compares revisions", async ({ page }) => {
  const stamp = Date.now().toString(36);
  const slug = `e2e-requests-${stamp}`;
  const appPage = `/builder/apps/${slug}`;
  await signInAdmin(page);

  // A new application, published as r1 with only its home page.
  await page.goto("/builder/new");
  const create = page.getByRole("form", { name: "New application" });
  await create.getByLabel("Name").fill(`E2E Requests ${stamp}`);
  await expect(create.getByLabel("Slug")).toHaveValue(slug);
  await create.getByRole("button", { name: "Create application" }).click();
  await expect(page).toHaveURL(`${appPage}?created=1`);
  await page.getByRole("button", { name: "Publish…" }).click();
  await page.getByRole("button", { name: "Publish r1" }).click();
  await expect(notice(page, "Revision r1 is live.")).toBeVisible();

  // #39: the generator, reached from the page list. The application has no datasource yet.
  await page.getByRole("link", { name: "Generate from table" }).click();
  await expect(page.getByRole("heading", { level: 1, name: "Generate pages from a table" })).toBeVisible();
  const generate = page.getByRole("form", { name: "Generate pages" });
  await expect(generate.getByLabel("Connection secret")).toHaveValue("RUSTAPEX_DB_PRIMARY");

  // Refused (negative): a secret outside RUSTAPEX_DB_*, and a table that does not exist.
  await generate.getByLabel("Connection secret").fill("DATABASE_URL");
  await generate.getByLabel("Table", { exact: true }).fill("purchase_requests");
  await generate.getByRole("button", { name: "Generate pages" }).click();
  await expect(page.getByRole("alert").filter({ hasText: "RUSTAPEX_DB_" })).toBeVisible();
  await generate.getByLabel("Connection secret").fill("RUSTAPEX_DB_PRIMARY");
  await generate.getByLabel("Table", { exact: true }).fill("no_such_table");
  await generate.getByRole("button", { name: "Generate pages" }).click();
  await expect(page.getByRole("alert").filter({ hasText: "no_such_table" })).toBeVisible();

  await generate.getByLabel("Table", { exact: true }).fill("purchase_requests");
  await generate.getByRole("button", { name: "Generate pages" }).click();
  await expect(notice(page, "Added a report page and a form page for purchase_requests to draft r2.")).toBeVisible();
  const generated = page.getByRole("region", { name: "Generated pages" });
  await expect(generated.getByRole("link", { name: "Open report page purchase_requests_list" })).toBeVisible();
  await expect(generated.getByRole("link", { name: "Open form page purchase_requests_form" })).toBeVisible();

  // #40: an edit in the Page Designer, then Undo, gives back the exact metadata; Redo replays it.
  const before = await metadata(page, appPage);
  expect(before).toContain("purchase_requests_form");
  expect(before).not.toContain("description_2");
  await page.goto(`${appPage}/pages/purchase_requests_form?sel=item%3Adescription`);
  const history = page.getByRole("toolbar", { name: "History" });
  const undo = history.getByRole("button", { name: /Undo/ });
  const redo = history.getByRole("button", { name: /Redo/ });
  await expect(undo).toBeDisabled();
  await page.getByRole("button", { name: "Duplicate Description" }).click();
  await expect(notice(page, "“Description” duplicated.")).toBeVisible();
  await expect(page.getByRole("navigation", { name: "Component tree" }).getByRole("link", { name: /P11_DESCRIPTION_2/ })).toBeVisible();
  await expect(undo).toBeEnabled();
  await undo.click();
  await expect(notice(page, "Undid the last change.")).toBeVisible();
  await expect(redo).toBeEnabled();
  expect(await metadata(page, appPage)).toBe(before);

  await page.goto(`${appPage}/pages/purchase_requests_form`);
  await expect(redo).toBeEnabled();
  await redo.click();
  await expect(notice(page, "Redid the change.")).toBeVisible();
  expect(await metadata(page, appPage)).toContain("description_2");
  await page.goto(`${appPage}/pages/purchase_requests_form`);
  await expect(undo).toBeEnabled();
  await undo.click();
  await expect(notice(page, "Undid the last change.")).toBeVisible();
  expect(await metadata(page, appPage)).toBe(before);

  // #41: r1 against draft r2 lists the generated pages, regions and items, then the YAML diff.
  await page.goto(`${appPage}/diff?from=1&to=2`);
  const changes = page.getByRole("table", { name: "Changed components" });
  const added = (object: string, id: string) =>
    changes
      .locator('tr[data-change="added"]')
      .filter({ has: page.getByRole("cell", { name: object, exact: true }) })
      .filter({ has: page.getByRole("cell", { name: id, exact: true }) });
  await expect(added("Datasource", "primary")).toHaveCount(1);
  await expect(added("Page", "purchase_requests_list")).toHaveCount(1);
  await expect(added("Page", "purchase_requests_form")).toHaveCount(1);
  await expect(added("Region", "purchase_requests_report")).toHaveCount(1);
  await expect(added("Region", "purchase_requests_detail")).toHaveCount(1);
  await expect(added("Item", "department")).toHaveCount(1);
  await expect(changes.locator('tr[data-change="removed"]')).toHaveCount(0);
  await expect(page.getByLabel("YAML changes from r1 to r2")).toContainText("purchase_requests_list");

  // Publish r2 and use the generated pages: create a request, find it, delete it.
  await page.goto(appPage);
  await page.getByRole("button", { name: "Publish…" }).click();
  await page.getByRole("button", { name: "Publish r2" }).click();
  await expect(notice(page, "Revision r2 is live.")).toBeVisible();

  const list = `/apps/${slug}/purchase-requests`;
  const description = `E2E generated ${stamp}`;
  await page.goto(list);
  await page.getByRole("region", { name: "Purchase Requests" }).getByRole("link", { name: "Create", exact: true }).click();
  await expect(page).toHaveURL(`${list}/edit`);
  const form = page.getByRole("form", { name: "Purchase Requests" });
  // The foreign key to departments is a list of values showing the department names.
  await form.getByLabel("Department").selectOption({ label: "Information Technology" });
  await form.getByLabel("Description").fill(description);
  await form.getByLabel("Amount").fill("1500000");
  await form.getByRole("button", { name: "Save" }).click();
  await expect(page).toHaveURL(list);

  await page.getByRole("searchbox", { name: "Search Purchase Requests" }).fill(description);
  await page.getByRole("button", { name: "Search", exact: true }).click();
  await expect(page).toHaveURL(/purchase_requests_report_q=/);
  const row = page.getByRole("row").nth(1);
  await expect(row).toContainText(description);
  await expect(row).toContainText("IT");
  // The database filled the defaults: the request number and the status.
  await expect(row).toContainText("DRAFT");
  const number = (await row.getByRole("cell").first().textContent())?.trim() ?? "";
  expect(number).toMatch(/^PR-\d{5}$/);

  await row.getByRole("link", { name: `Open ${number}` }).click();
  page.once("dialog", (dialog) => dialog.accept());
  await form.getByRole("button", { name: "Delete" }).click();
  await expect(page).toHaveURL(list);
  await page.getByRole("searchbox", { name: "Search Purchase Requests" }).fill(description);
  await page.getByRole("button", { name: "Search", exact: true }).click();
  await expect(page.getByText(`No rows match “${description}”.`)).toBeVisible();
});
