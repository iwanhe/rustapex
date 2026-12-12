import { expect, test, type Page } from "@playwright/test";

import { signInAdmin } from "./support";

/** The Designer's confirmation of an action, announced as a status. */
const notice = (page: Page, text: string) => page.getByRole("status").filter({ hasText: text });

/**
 * AC-02 (palette, canvas and tree part): a developer adds a Text item to the canvas; it shows
 * on the canvas and in the component tree, and is still there after a reload. Works on a
 * draft of the Purchase Request demo, which the runtime specs before this one do not see.
 */
test("a developer adds, moves and removes a text item in the Page Designer", async ({ page }) => {
  await signInAdmin(page, "/builder/apps/purchase-request");
  await page.getByRole("table", { name: "Pages" }).getByRole("link", { name: "Purchase Request", exact: true }).click();
  await expect(page).toHaveURL("/builder/apps/purchase-request/pages/request_form");
  await expect(page.getByRole("heading", { level: 1, name: "Page 10: Purchase Request" })).toBeVisible();

  const tree = page.getByRole("navigation", { name: "Component tree" });
  const canvas = page.getByRole("region", { name: "Canvas" });
  const addText = page.getByRole("button", { name: "Add text item" });

  // Nothing selected: items have no place yet (negative).
  await expect(addText).toBeDisabled();
  await expect(page.getByText("Select a form region first.").first()).toBeVisible();

  // #34 → #33: selecting in the tree selects on the canvas.
  await tree.getByRole("link", { name: /^Request Header/ }).click();
  await expect(page).toHaveURL(/\?sel=region%3Arequest_header$/);
  await expect(canvas.getByRole("link", { name: "Select region Request Header" })).toHaveAttribute("aria-current", "true");

  // #32: add a Text item from the palette into the selected form region.
  await addText.click();
  await expect(page).toHaveURL(/\?sel=item%3Anew_text(_\d+)?&added=1$/);
  const name = decodeURIComponent(/sel=item%3A([a-z0-9_]+)/.exec(page.url())![1]);
  const qualified = `P10_${name.toUpperCase()}`;
  await expect(notice(page, "“Text” added.")).toBeVisible();
  const node = tree.getByRole("link", { name: new RegExp(`^Text ${qualified} `) });
  await expect(node).toHaveAttribute("aria-current", "true");
  await expect(canvas.getByRole("link", { name: "Select item Text" })).toHaveAttribute("aria-current", "true");
  await expect(canvas.locator(`[data-item="${qualified}"]`)).toBeVisible();

  // Saved to the draft: still there after a reload.
  await page.reload();
  await expect(tree.getByRole("link", { name: new RegExp(`^Text ${qualified} `) })).toHaveAttribute("aria-current", "true");
  await expect(canvas.locator(`[data-item="${qualified}"]`)).toBeVisible();

  // #34: reorder within the tree; the last item cannot move further down.
  await expect(page.getByRole("button", { name: "Move Text down" })).toBeDisabled();
  await page.getByRole("button", { name: "Move Text up" }).click();
  await expect(notice(page, "“Text” moved up.")).toBeVisible();
  await expect(page.getByRole("button", { name: "Move Text down" })).toBeEnabled();

  // An item a validation uses cannot be removed (negative).
  await canvas.getByRole("link", { name: "Select item Amount (IDR)" }).click();
  await expect(tree.getByRole("link", { name: /^Amount \(IDR\)/ })).toHaveAttribute("aria-current", "true");
  await page.getByText("Remove…").click();
  await page.getByRole("button", { name: "Remove Amount (IDR)" }).click();
  await expect(page.getByRole("alert").filter({ hasText: "is still used by validation amount_positive" })).toBeVisible();

  // Remove the added item again.
  await tree.getByRole("link", { name: new RegExp(`^Text ${qualified} `) }).click();
  // Wait for the selection to move: until then "Remove…" still belongs to Amount (IDR).
  await expect(tree.getByRole("link", { name: new RegExp(`^Text ${qualified} `) })).toHaveAttribute("aria-current", "true");
  await page.getByText("Remove…").click();
  await page.getByRole("button", { name: "Remove Text" }).click();
  await expect(notice(page, "“Text” removed.")).toBeVisible();
  await expect(canvas.locator(`[data-item="${qualified}"]`)).toHaveCount(0);
  await expect(tree.getByRole("link", { name: new RegExp(`^Text ${qualified} `) })).toHaveCount(0);
});
