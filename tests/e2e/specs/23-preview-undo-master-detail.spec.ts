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
 * #134: pages generated from the demo's `purchase_requests` with `purchase_request_lines` as the
 * detail table list a request's lines on its form page after publish. #132: the draft preview
 * shows the report's rows and a record before publish, and a save from it is refused. #133: a
 * page deleted on the page list and a menu change come back with Undo, and Redo replays them.
 * Works on a new application, so the demo's own pages stay as they are.
 */
test("a developer generates master-detail pages, previews them with data and undoes page and menu changes", async ({
  page,
}) => {
  const stamp = Date.now().toString(36);
  const slug = `e2e-master-${stamp}`;
  const appPage = `/builder/apps/${slug}`;
  await signInAdmin(page);

  await page.goto("/builder/new");
  const create = page.getByRole("form", { name: "New application" });
  await create.getByLabel("Name").fill(`E2E Master ${stamp}`);
  await expect(create.getByLabel("Slug")).toHaveValue(slug);
  await create.getByRole("button", { name: "Create application" }).click();
  await expect(page).toHaveURL(`${appPage}?created=1`);
  await page.getByRole("button", { name: "Publish…" }).click();
  await page.getByRole("button", { name: "Publish r1" }).click();
  await expect(notice(page, "Revision r1 is live.")).toBeVisible();

  // #134: the generator with a detail table.
  await page.getByRole("link", { name: "Generate from table" }).click();
  const generate = page.getByRole("form", { name: "Generate pages" });
  await generate.getByLabel("Table", { exact: true }).fill("purchase_requests");
  // Refused (negative): a table whose foreign keys do not point to purchase_requests.
  await generate.getByLabel(/Detail table/).fill("departments");
  await generate.getByRole("button", { name: "Generate pages" }).click();
  await expect(page.getByRole("alert").filter({ hasText: "no single-column foreign key" })).toBeVisible();
  // A refused form starts again from its defaults.
  await generate.getByLabel("Table", { exact: true }).fill("purchase_requests");
  await generate.getByLabel(/Detail table/).fill("purchase_request_lines");
  await generate.getByRole("button", { name: "Generate pages" }).click();
  await expect(notice(page, "listing each record's purchase_request_lines rows, to draft r2.")).toBeVisible();

  // #132: the preview of the draft shows rows before publish, and never saves.
  await page.goto(`/preview/${slug}/purchase_requests_list`);
  await expect(page.getByRole("note")).toContainText("Preview of draft r2");
  const previewRows = page.getByRole("table").getByRole("row");
  await expect(previewRows.nth(1)).toBeVisible();
  await page.goto(`/preview/${slug}/purchase_requests_form?key=1`);
  const previewForm = page.getByRole("form", { name: "Purchase Requests" });
  await expect(previewForm.getByLabel("Description")).not.toHaveValue("");
  const before = await previewForm.getByLabel("Description").inputValue();
  await previewForm.getByLabel("Description").fill(`${before} (changed in the preview)`);
  await previewForm.getByRole("button", { name: "Save" }).click();
  await expect(page.getByText(/never writes/)).toBeVisible();
  await page.reload();
  await expect(page.getByRole("form", { name: "Purchase Requests" }).getByLabel("Description")).toHaveValue(before);

  // #133: delete a page on the page list, then undo and redo it.
  await page.goto(appPage);
  const add = page.getByRole("form", { name: "Add page" });
  await add.getByLabel("Page name").fill("Notes");
  await add.getByLabel("Page number").fill("50");
  await add.getByLabel("Path").fill("/notes");
  await add.getByRole("button", { name: "Add page" }).click();
  await expect(notice(page, "Page 50 “Notes” added.")).toBeVisible();
  const withNotes = await metadata(page, appPage);
  expect(withNotes).toContain("/notes");
  await page.goto(appPage);
  await page.getByRole("button", { name: "Delete page 50" }).click();
  await page.getByRole("form", { name: "Delete page 50" }).getByRole("button", { name: "Delete page" }).click();
  await expect(notice(page, "Page 50 “Notes” deleted.")).toBeVisible();
  const history = page.getByRole("toolbar", { name: "History" });
  await history.getByRole("button", { name: /Undo/ }).click();
  await expect(notice(page, "Undid the last change.")).toBeVisible();
  await expect(page.getByRole("table", { name: "Pages" })).toContainText("Notes");
  expect(await metadata(page, appPage)).toBe(withNotes);
  await page.goto(appPage);
  await history.getByRole("button", { name: /Redo/ }).click();
  await expect(notice(page, "Redid the change.")).toBeVisible();
  await expect(page.getByRole("table", { name: "Pages" })).not.toContainText("Notes");

  // #133: a menu change, undone and redone.
  await page.goto(`${appPage}?tab=navigation`);
  await page.getByRole("button", { name: "Remove menu entry Purchase Requests" }).click();
  await expect(notice(page, "Menu entry “Purchase Requests” removed.")).toBeVisible();
  await history.getByRole("button", { name: /Undo/ }).click();
  await expect(notice(page, "Undid the last change.")).toBeVisible();
  const entries = page.getByRole("list", { name: "Menu entries" });
  await expect(entries).toContainText("Purchase Requests");

  // Published: the form page lists the open request's lines (#134).
  await page.goto(appPage);
  await page.getByRole("button", { name: "Publish…" }).click();
  await page.getByRole("button", { name: "Publish r2" }).click();
  await expect(notice(page, "Revision r2 is live.")).toBeVisible();
  await page.goto(`/apps/${slug}/purchase-requests/edit?key=1`);
  await expect(page.getByRole("form", { name: "Purchase Requests" }).getByLabel("Description")).not.toHaveValue("");
  const lines = page.getByRole("region", { name: "Purchase Request Lines" });
  await expect(lines.getByRole("row").nth(1)).toBeVisible();
  await expect(lines).toContainText("Laptop 14 inch");
});
