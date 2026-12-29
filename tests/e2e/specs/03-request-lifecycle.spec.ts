import { expect, test } from "@playwright/test";

import { FORM, REPORT, rowCounter, search, signIn } from "./support";

test("a requester creates, edits and deletes a purchase request", async ({ page }) => {
  const description = `E2E monitors ${Date.now()}`;
  await signIn(page, "andi");

  // Create: from the report's button to an empty form.
  // (The menu has a "New Request" entry too; use the report's button.)
  await page.getByRole("region", { name: "Purchase Requests" }).getByRole("link", { name: "New Request" }).click();
  await expect(page).toHaveURL(FORM);
  const form = page.getByRole("form", { name: "Request Header" });
  const save = form.getByRole("button", { name: "Save" });

  // Required items and the amount rule are checked before anything is stored.
  await save.click();
  await expect(form.getByRole("alert")).toContainText("Correct the highlighted items");
  await expect(form.getByLabel("Description")).toHaveAttribute("aria-invalid", "true");
  await expect(form.getByLabel("Department")).toHaveAttribute("aria-invalid", "true");
  await form.getByLabel("Request Date").fill("2026-12-01");
  await form.getByLabel("Department").selectOption({ label: "Information Technology" });
  await form.getByLabel("Description").fill(description);
  await form.getByLabel("Amount (IDR)").fill("-5");
  await save.click();
  await expect(form.getByLabel("Amount (IDR)")).toHaveAttribute("aria-invalid", "true");
  await expect(form.getByLabel("Description")).not.toHaveAttribute("aria-invalid", "true");

  await form.getByLabel("Amount (IDR)").fill("1.500.000");
  await save.click();
  await expect(page).toHaveURL(REPORT);

  // The new request is in the report with its number; its row link opens it.
  await search(page, description);
  await expect(rowCounter(page)).toHaveText("Rows 1–1 of 1");
  const row = page.getByRole("row").nth(1);
  await expect(row).toContainText("IT");
  await expect(row).toContainText("DRAFT");
  const number = (await row.getByRole("cell").first().textContent())?.trim() ?? "";
  expect(number).toMatch(/^PR-\d{5}$/);
  await row.getByRole("link", { name: `Open ${number}` }).click();
  await expect(page).toHaveURL(new RegExp(`${FORM}\\?key=\\d+$`));
  await expect(form.getByText(number)).toBeVisible();
  await expect(form.getByLabel("Amount (IDR)")).toHaveValue("1.500.000");

  // Update.
  // andi belongs to IT: no other department is offered (row policy, E07-012).
  await expect(form.getByLabel("Department").locator("option")).toHaveText(["—", "Information Technology"]);
  await form.getByLabel("Amount (IDR)").fill("2.000.000");
  await save.click();
  await expect(page).toHaveURL(REPORT);
  await search(page, description);
  await expect(page.getByRole("row").nth(1)).toContainText("2.000.000");

  // Delete, after the browser's confirmation.
  await page.getByRole("link", { name: `Open ${number}` }).click();
  page.once("dialog", (dialog) => dialog.accept());
  await form.getByRole("button", { name: "Delete" }).click();
  await expect(page).toHaveURL(REPORT);
  await search(page, description);
  await expect(page.getByText(`No rows match “${description}”.`)).toBeVisible();
});
