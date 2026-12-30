import { expect, test, type Page } from "@playwright/test";

import { signInAdmin } from "./support";

/** The Designer's confirmation of an action, announced as a status. */
const notice = (page: Page, text: string) => page.getByRole("status").filter({ hasText: text });

/** The digits of a formatted amount, as a number (both sides carry the same decimals). */
const digits = (text: string | null) => Number((text ?? "").replace(/\D/g, ""));

/**
 * #130: an item moves to another region from the keyboard and by drag and drop, keeps its
 * properties and value, and a rename makes its validation follow (one undo step each).
 * #131: a report's sort, edited in the inspector, orders the published report; dynamic action
 * steps are added, refused at the field, and reordered. Works on a new application generated
 * from the demo's `purchase_requests` table, so the demo's own pages stay as they are.
 */
test("a developer moves and renames components and edits sort and steps in the inspector", async ({ page }) => {
  // Tall enough that the whole form page and the region added at its end are in view: a drag
  // that has to scroll the page midway is not delivered reliably by the emulated pointer.
  await page.setViewportSize({ width: 1280, height: 2400 });
  const stamp = Date.now().toString(36);
  const slug = `e2e-designer-${stamp}`;
  const appPage = `/builder/apps/${slug}`;
  await signInAdmin(page);

  await page.goto("/builder/new");
  const create = page.getByRole("form", { name: "New application" });
  await create.getByLabel("Name").fill(`E2E Designer ${stamp}`);
  await expect(create.getByLabel("Slug")).toHaveValue(slug);
  await create.getByRole("button", { name: "Create application" }).click();
  await expect(page).toHaveURL(`${appPage}?created=1`);
  await page.getByRole("button", { name: "Publish…" }).click();
  await page.getByRole("button", { name: "Publish r1" }).click();
  await expect(notice(page, "Revision r1 is live.")).toBeVisible();
  await page.getByRole("link", { name: "Generate from table" }).click();
  const generate = page.getByRole("form", { name: "Generate pages" });
  await generate.getByLabel("Table", { exact: true }).fill("purchase_requests");
  await generate.getByRole("button", { name: "Generate pages" }).click();
  await expect(notice(page, "Added a report page and a form page for purchase_requests to draft r2.")).toBeVisible();

  const groups = page.getByRole("navigation", { name: "Property groups" });
  const tree = page.getByRole("navigation", { name: "Component tree" });

  // #131: the report's sort, chosen from its own columns.
  await page.goto(`${appPage}/pages/purchase_requests_list?sel=region%3Apurchase_requests_report&tab=source`);
  const source = page.getByRole("form", { name: /^Source properties of / });
  await source.getByLabel("Sort 1 column").selectOption("amount");
  await source.getByLabel("Sort 1 direction").selectOption("desc");
  await source.getByRole("button", { name: "Save source" }).click();
  await expect(notice(page, "updated.")).toBeVisible();
  await page.reload();
  await expect(page.getByRole("form", { name: /^Source properties of / }).getByLabel("Sort 1 column")).toHaveValue("amount");
  await expect(page.getByRole("form", { name: /^Source properties of / }).getByLabel("Sort 1 direction")).toHaveValue("desc");

  // #131: dynamic action steps on the form page.
  const formDesigner = `${appPage}/pages/purchase_requests_form`;
  await page.goto(`${formDesigner}?sel=item%3Adescription`);
  await page.getByRole("button", { name: "Add dynamic action on change" }).click();
  await expect(page).toHaveURL(/sel=action%3Aon_change/);
  await groups.getByRole("link", { name: "Advanced" }).click();
  const advanced = page.getByRole("form", { name: /^Advanced properties of On change of description/ });
  await expect(advanced.getByLabel("Step 1 type")).toHaveValue("alert");
  // Refused at the field (negative): a value is set on an item, not a region.
  await advanced.getByLabel("New step type").selectOption("set_value");
  await advanced.getByLabel("New step target").selectOption("purchase_requests_detail");
  await advanced.getByRole("button", { name: "Save advanced" }).click();
  await expect(advanced.getByText("Step 2: set value targets an item; purchase_requests_detail is not one.")).toBeVisible();
  await advanced.getByLabel("Step 2 target").selectOption("amount");
  await advanced.getByRole("button", { name: "Save advanced" }).click();
  await expect(notice(page, "updated.")).toBeVisible();
  await page.getByRole("form", { name: /^Advanced properties of / }).getByRole("button", { name: "Move step 2 up" }).click();
  // The notice of the save before reads the same, so wait for the saved order itself.
  const steps = page.getByRole("form", { name: /^Advanced properties of / });
  await expect(async () => {
    await page.reload();
    await expect(steps.getByLabel("Step 1 type")).toHaveValue("set_value", { timeout: 2_000 });
  }).toPass();
  await expect(steps.getByLabel("Step 1 target")).toHaveValue("amount");
  await expect(steps.getByLabel("Step 2 type")).toHaveValue("alert");

  // #130: a static region with a text item that has a default value.
  await page.goto(formDesigner);
  await page.getByRole("button", { name: "Add static region" }).click();
  await expect(notice(page, "“New region” added.")).toBeVisible();
  await page.getByRole("button", { name: "Add text item" }).click();
  await expect(notice(page, "“Text” added.")).toBeVisible();
  await expect(page).toHaveURL(/sel=item%3Anew_text&added=1$/);
  await groups.getByRole("link", { name: "Source" }).click();
  const itemSource = page.getByRole("form", { name: "Source properties of Text" });
  await itemSource.getByLabel("Default").fill("Leave at the door");
  await itemSource.getByRole("button", { name: "Save source" }).click();
  await expect(notice(page, "“Text” updated.")).toBeVisible();

  // A column of the form's record cannot leave the form (negative): no move is offered.
  await page.goto(`${formDesigner}?sel=item%3Adescription`);
  await expect(page.getByRole("form", { name: "Move Description to another region" })).toHaveCount(0);

  // From the keyboard: into the form region.
  await page.goto(`${formDesigner}?sel=item%3Anew_text`);
  const move = page.getByRole("form", { name: "Move Text to another region" });
  await move.getByLabel("Region to move Text to").selectOption("purchase_requests_detail");
  await move.getByRole("button", { name: "Move to region" }).click();
  await expect(notice(page, "“Text” moved into")).toBeVisible();
  const inForm = page.locator('[data-designer-frame="region:purchase_requests_detail"] [data-designer-frame="item:new_text"]');
  await expect(inForm).toHaveCount(1);
  await page.reload();
  await expect(inForm).toHaveCount(1);

  // By drag and drop: back onto the static region.
  await page.locator('[data-designer-frame="item:new_text"]').dragTo(page.locator('[data-designer-frame="region:region"]'));
  await expect(notice(page, "“Text” moved into “New region”.")).toBeVisible();
  await expect(page.locator('[data-designer-frame="region:region"] [data-designer-frame="item:new_text"]')).toHaveCount(1);

  // And into the form again, where the runtime fills it in (a plain region's items are live
  // only as a filter form, on a page without a form).
  await page.goto(`${formDesigner}?sel=item%3Anew_text`);
  await move.getByLabel("Region to move Text to").selectOption("purchase_requests_detail");
  await move.getByRole("button", { name: "Move to region" }).click();
  await expect(notice(page, "“Text” moved into “Purchase Requests”.")).toBeVisible();
  await expect(inForm).toHaveCount(1);

  // A validation on the item, then a rename: the validation follows.
  await page.goto(`${formDesigner}?sel=item%3Anew_text`);
  await page.getByRole("button", { name: "Add required validation" }).click();
  await expect(tree.getByRole("link", { name: /^Required on new_text/ })).toBeVisible();
  await page.goto(`${formDesigner}?sel=item%3Anew_text`);
  const general = page.getByRole("form", { name: "General properties of Text" });
  // Refused (negative): the name is taken.
  await general.getByLabel("Name").fill("description");
  await general.getByRole("button", { name: "Save general" }).click();
  await expect(general.getByText("An item named description is already on this page.")).toBeVisible();
  await general.getByLabel("Name").fill("delivery_note");
  await general.getByRole("button", { name: "Save general" }).click();
  await expect(page).toHaveURL(/sel=item%3Adelivery_note&renamed=new_text$/);
  await expect(notice(page, "Renamed new_text to delivery_note")).toBeVisible();
  await expect(tree.getByRole("link", { name: /^Required on delivery_note/ })).toBeVisible();

  // One undo step: the old name and its validation come back; redo renames again.
  const history = page.getByRole("toolbar", { name: "History" });
  await history.getByRole("button", { name: /Undo/ }).click();
  await expect(notice(page, "Undid the last change.")).toBeVisible();
  await expect(tree.getByRole("link", { name: /^Required on new_text/ })).toBeVisible();
  await history.getByRole("button", { name: /Redo/ }).click();
  await expect(notice(page, "Redid the change.")).toBeVisible();
  await expect(tree.getByRole("link", { name: /^Required on delivery_note/ })).toBeVisible();

  // Published: the report is sorted by amount, highest first, and the moved item keeps its value.
  await page.goto(appPage);
  await page.getByRole("button", { name: "Publish…" }).click();
  await page.getByRole("button", { name: "Publish r2" }).click();
  await expect(notice(page, "Revision r2 is live.")).toBeVisible();

  await page.goto(`/apps/${slug}/purchase-requests`);
  const report = page.getByRole("table");
  // Read the headers and cells only once the report has its rows (reading does not wait).
  await expect(report.getByRole("columnheader", { name: /^Amount/ })).toBeVisible();
  await expect(report.getByRole("row").nth(2)).toBeVisible();
  const headers = await report.getByRole("columnheader").allTextContents();
  const amount = headers.findIndex((h) => h.trim().startsWith("Amount"));
  expect(amount).toBeGreaterThanOrEqual(0);
  const rows = report.getByRole("row");
  await expect(rows.nth(2)).toBeVisible();
  const first = digits(await rows.nth(1).getByRole("cell").nth(amount).textContent());
  const second = digits(await rows.nth(2).getByRole("cell").nth(amount).textContent());
  expect(first).toBeGreaterThanOrEqual(second);

  await page.goto(`/apps/${slug}/purchase-requests/edit`);
  const form = page.getByRole("form", { name: "Purchase Requests" });
  await expect(form.getByLabel("Text")).toHaveValue("Leave at the door");
  await expect(form.getByLabel("Text")).toBeEnabled();
});
