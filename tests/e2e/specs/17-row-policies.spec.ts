import { expect, test } from "@playwright/test";

import { FORM, REPORT, createAndOpen, rowCounter, search, signIn } from "./support";

test("a requester works with their own department's requests only (E07-012)", async ({ browser }) => {
  const description = `E2E rows ${Date.now()}`;
  const andi = await (await browser.newContext()).newPage();
  await signIn(andi, "andi");
  await createAndOpen(andi, description, "1.000.000");
  const key = new URL(andi.url()).searchParams.get("key");
  expect(key).toBeTruthy();

  // hana (HR) sees HR's requests, and neither finds nor opens andi's (IT).
  const hana = await (await browser.newContext()).newPage();
  await signIn(hana, "hana");
  await expect(rowCounter(hana)).toHaveText("Rows 1–7 of 7");
  const report = hana.getByRole("region", { name: "Purchase Requests" });
  for (const row of (await report.getByRole("row").all()).slice(1)) await expect(row).toContainText("HR");
  await search(hana, description);
  await expect(hana.getByText(`No rows match “${description}”.`)).toBeVisible();
  await hana.goto(`${FORM}?key=${key}`);
  await expect(hana.getByText(/not found/i).first()).toBeVisible();
  await expect(hana.getByText(description)).toHaveCount(0);

  // Her department list offers HR only.
  await hana.goto(FORM);
  await expect(
    hana.getByRole("form", { name: "Request Header" }).getByLabel("Department").locator("option"),
  ).toHaveText(["—", "Human Resources"]);

  // An approver sees every department.
  const rina = await (await browser.newContext()).newPage();
  await signIn(rina, "rina", REPORT);
  await search(rina, description);
  await expect(rowCounter(rina)).toHaveText("Rows 1–1 of 1");
});
