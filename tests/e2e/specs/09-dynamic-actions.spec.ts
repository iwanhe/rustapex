import { expect, test } from "@playwright/test";

import { FORM, signIn } from "./support";

const NOTICE = "Requests over IDR 50.000.000 are reviewed by Finance before approval.";

test("the finance notice follows the amount (dynamic action)", async ({ page }) => {
  await signIn(page, "andi");
  await page.getByRole("region", { name: "Purchase Requests" }).getByRole("link", { name: "New Request" }).click();
  await expect(page).toHaveURL(FORM);
  const form = page.getByRole("form", { name: "Request Header" });

  // An empty amount does not compare, so the notice starts hidden.
  await expect(page.getByText(NOTICE)).toHaveCount(0);

  await form.getByLabel("Amount (IDR)").fill("75.000.000");
  await expect(page.getByText(NOTICE)).toBeVisible();

  await form.getByLabel("Amount (IDR)").fill("1.500.000");
  await expect(page.getByText(NOTICE)).toHaveCount(0);
});
