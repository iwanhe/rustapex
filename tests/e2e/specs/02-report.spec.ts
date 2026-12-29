import { expect, test } from "@playwright/test";

import { REPORT, rowCounter, search, signIn } from "./support";

test.beforeEach(async ({ page }) => {
  // An approver: she sees every department (row policies limit requesters to their own).
  await signIn(page, "rina");
});

test("the report pages through the 40 demo requests", async ({ page }) => {
  await expect(rowCounter(page)).toHaveText("Rows 1–25 of 40");
  await expect(page.getByRole("row")).toHaveCount(26); // header + 25 rows
  // Newest first.
  await expect(page.getByRole("row").nth(1)).toContainText("PR-00001");

  await page.getByRole("link", { name: "Next" }).click();
  await expect(rowCounter(page)).toHaveText("Rows 26–40 of 40");
  await expect(page.getByRole("row")).toHaveCount(16);
  await page.getByRole("link", { name: "Previous" }).click();
  await expect(rowCounter(page)).toHaveText("Rows 1–25 of 40");
});

test("columns sort and the search box filters", async ({ page }) => {
  const amount = page.getByRole("columnheader", { name: /Amount/ });
  await amount.getByRole("link").click();
  await expect(amount).toHaveAttribute("aria-sort", "ascending");
  await expect(page.getByRole("row").nth(1)).toContainText("Office chairs batch 1");
  await amount.getByRole("link").click();
  await expect(amount).toHaveAttribute("aria-sort", "descending");
  await expect(page.getByRole("row").nth(1)).toContainText("Laptops batch 40");

  await page.goto(REPORT);
  await search(page, "server rack");
  await expect(rowCounter(page)).toHaveText("Rows 1–5 of 5");
  for (const row of await page.getByRole("row").all()) {
    if ((await row.getByRole("cell").count()) > 0) await expect(row).toContainText(/Server rack/);
  }
  await page.getByRole("link", { name: "Clear search" }).click();
  await expect(rowCounter(page)).toHaveText("Rows 1–25 of 40");
});
