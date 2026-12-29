import { expect, test } from "@playwright/test";

import { REPORT, createAndOpen, rowCounter, search, signIn } from "./support";

const PDF = Buffer.from("%PDF-1.7\n1 0 obj << /Type /Catalog >> endobj\n%%EOF\n");

/** Opens the request whose description is `description` from the report. */
async function reopen(page: import("@playwright/test").Page, description: string): Promise<void> {
  await page.goto(REPORT);
  await search(page, description);
  await expect(rowCounter(page)).toHaveText("Rows 1–1 of 1");
  await page.getByRole("link", { name: /^Open / }).click();
  await expect(page).toHaveURL(/key=/);
}

test("a requester edits the request's lines in a grid and saves them together (E06-010)", async ({ page }) => {
  const description = `E2E lines ${Date.now()}`;
  await signIn(page, "andi");
  await createAndOpen(page, description, "2.000.000");

  const lines = page.getByRole("region", { name: "Lines" });
  await expect(lines.getByText("No rows yet.")).toBeVisible();
  const add = lines.getByRole("button", { name: "Add row" });
  const save = lines.getByRole("button", { name: "Save rows" });

  await add.click();
  await lines.getByLabel("Item, row 1").fill("Laptop 14 inch");
  await lines.getByLabel("Quantity, row 1").fill("2");
  await lines.getByLabel("Unit, row 1").selectOption({ label: "Units" });
  await add.click();
  await lines.getByLabel("Quantity, row 2").fill("3");

  // A required cell left empty is caught before anything is sent.
  await save.click();
  await expect(lines.getByRole("alert")).toContainText("Correct the highlighted cells");
  await expect(lines.getByLabel("Item, row 2")).toHaveAttribute("aria-invalid", "true");

  await lines.getByLabel("Item, row 2").fill("Mouse");
  await lines.getByLabel("Unit, row 2").selectOption({ label: "Pieces" });
  await save.click();
  await expect(lines.getByRole("status")).toHaveText("Saved.");

  // The rows were stored together: they come back when the request is opened again.
  await reopen(page, description);
  await expect(lines.getByLabel("Item, row 1")).toHaveValue("Laptop 14 inch");
  await expect(lines.getByLabel("Item, row 2")).toHaveValue("Mouse");

  // Change one row and delete the other in one save.
  await lines.getByLabel("Quantity, row 1").fill("4");
  await lines.getByRole("button", { name: "Delete row 2" }).click();
  await save.click();
  await expect(lines.getByRole("status")).toHaveText("Saved.");
  await reopen(page, description);
  await expect(lines.getByLabel("Quantity, row 1")).toHaveValue("4");
  await expect(lines.getByLabel("Item, row 2")).toHaveCount(0);
});

test("a requester attaches a quotation; HTML is refused whatever its name (E06-015)", async ({ page }) => {
  const description = `E2E attachment ${Date.now()}`;
  await signIn(page, "andi");
  await createAndOpen(page, description, "3.000.000");
  const form = page.getByRole("form", { name: "Request Header" });
  const attachment = form.getByLabel("Attachment");

  // The server reads the content, not the name.
  await attachment.setInputFiles({
    name: "quotation.pdf",
    mimeType: "application/pdf",
    buffer: Buffer.from("<!DOCTYPE html><script>alert(1)</script>"),
  });
  await expect(form.getByText(/cannot be uploaded/)).toBeVisible();

  await attachment.setInputFiles({ name: "Penawaran harga.pdf", mimeType: "application/pdf", buffer: PDF });
  await expect(form.getByText(/Penawaran harga\.pdf.*not saved yet/)).toBeVisible();
  await form.getByRole("button", { name: "Save" }).click();
  await expect(page).toHaveURL(REPORT);

  // Opened again, the attachment is a download link; the file comes back as an attachment.
  await reopen(page, description);
  const link = form.getByRole("link", { name: /Penawaran harga\.pdf/ });
  await expect(link).toBeVisible();
  const download = page.waitForEvent("download");
  await link.click();
  const file = await download;
  expect(file.suggestedFilename()).toBe("Penawaran harga.pdf");
});
