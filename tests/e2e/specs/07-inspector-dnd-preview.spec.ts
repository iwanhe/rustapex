import { expect, test, type Page } from "@playwright/test";

import { signIn, signInAdmin } from "./support";

/** The Designer's confirmation of an action, announced as a status. */
const notice = (page: Page, text: string) => page.getByRole("status").filter({ hasText: text });

const DESIGNER = "/builder/apps/purchase-request/pages/request_form";
const PREVIEW = "/preview/purchase-request/request_form";

/**
 * E08-008 AC-02: a Text item dragged into a form region shows on the canvas and in the tree.
 * E08-007 AC-02: a property edited in the inspector persists after a reload.
 * E08-009: the draft preview renders at the three device widths. Works on a draft of the
 * Purchase Request demo and removes the added item again.
 */
test("a developer drags a text item in, edits it in the inspector and previews the page", async ({ page }) => {
  // Tall enough that palette and drop target are both in view: a drag that has to scroll the
  // page midway is not delivered reliably by the emulated pointer.
  await page.setViewportSize({ width: 1280, height: 1100 });
  await signInAdmin(page, DESIGNER);
  await expect(page.getByRole("heading", { level: 1, name: "Page 10: Purchase Request" })).toBeVisible();

  const tree = page.getByRole("navigation", { name: "Component tree" });
  const canvas = page.getByRole("region", { name: "Canvas" });

  // #36: drag the Text row of the palette onto the Request Header form region.
  await page.locator('[data-palette-entry="item:text"]').dragTo(page.locator('[data-designer-frame="region:request_header"]'));
  await expect(notice(page, "“Text” added.")).toBeVisible();
  await expect(page).toHaveURL(/\?sel=item%3Anew_text(_\d+)?&added=1$/);
  const name = decodeURIComponent(/sel=item%3A([a-z0-9_]+)/.exec(page.url())![1]);
  const qualified = `P10_${name.toUpperCase()}`;
  await expect(canvas.locator(`[data-item="${qualified}"]`)).toBeVisible();
  await expect(tree.getByRole("link", { name: new RegExp(`^Text ${qualified} `) })).toHaveAttribute("aria-current", "true");

  // #35: the inspector shows the selected item; edit its label.
  const general = page.getByRole("form", { name: "General properties of Text" });
  await expect(general).toBeVisible();
  await general.getByLabel("Label", { exact: true }).fill("Delivery note");
  await general.getByRole("button", { name: "Save general" }).click();
  await expect(notice(page, "“Delivery note” updated.")).toBeVisible();

  // Persisted to the draft: still there after a reload.
  await page.reload();
  await expect(page.getByRole("form", { name: "General properties of Delivery note" }).getByLabel("Label", { exact: true })).toHaveValue("Delivery note");
  await expect(tree.getByRole("link", { name: new RegExp(`^Delivery note ${qualified} `) })).toBeVisible();

  // The inspector refuses a value the schema does not allow (negative): the field is marked
  // invalid in the browser, or the server refuses it, and the reload shows no change.
  await page.getByRole("navigation", { name: "Property groups" }).getByRole("link", { name: "Appearance" }).click();
  const appearance = page.getByRole("form", { name: "Appearance properties of Delivery note" });
  const cssClass = appearance.getByLabel("CSS classes");
  await cssClass.fill('"><b>');
  await appearance.getByRole("button", { name: "Save appearance" }).click();
  await expect
    .poll(async () => (await cssClass.evaluate((el: HTMLInputElement) => !el.validity.valid)) || (await cssClass.getAttribute("aria-invalid")) === "true")
    .toBe(true);
  await page.goto(`${DESIGNER}?sel=item%3A${name}&tab=appearance`);
  await expect(page.getByRole("form", { name: "Appearance properties of Delivery note" }).getByLabel("CSS classes")).toHaveValue("");

  // #37: the preview frames the draft at each device width.
  await page.getByRole("link", { name: "Preview at device widths" }).click();
  await expect(page.getByRole("heading", { level: 1, name: "Preview of page 10: Purchase Request" })).toBeVisible();
  for (const [label, width] of [["Desktop", "1280"], ["Tablet", "768"], ["Mobile", "375"]] as const) {
    await page.getByRole("navigation", { name: "Device width" }).getByRole("link", { name: new RegExp(`^${label}`) }).click();
    const frame = page.locator("iframe[data-viewport]");
    await expect(frame).toHaveAttribute("width", width);
    await expect(page.frameLocator("iframe[data-viewport]").getByText("Preview of draft")).toBeVisible();
    await expect(page.frameLocator("iframe[data-viewport]").getByText("Delivery note")).toBeVisible();
  }

  // Remove the added item again.
  await page.goto(`${DESIGNER}?sel=item%3A${name}`);
  await page.getByText("Remove…").click();
  await page.getByRole("button", { name: "Remove Delivery note" }).click();
  await expect(notice(page, "“Delivery note” removed.")).toBeVisible();
  await expect(canvas.locator(`[data-item="${qualified}"]`)).toHaveCount(0);
});

/** E08-009: the draft preview is never shown to a runtime user (negative). */
test("a runtime user cannot open the draft preview", async ({ page }) => {
  await signIn(page, "andi");
  await page.goto(PREVIEW);
  await expect(page.getByRole("alert").filter({ hasText: "no role that allows this" })).toBeVisible();
  await expect(page.getByText("Preview of draft")).toHaveCount(0);
  await expect(page.locator("[data-item]")).toHaveCount(0);
});
