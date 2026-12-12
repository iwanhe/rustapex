import { expect, test } from "@playwright/test";

import { APP, REPORT, signIn } from "./support";

const BY_DEPARTMENT = `${APP}/requests/by-department`;

test("a query report follows the filters kept for the user (ADR-0022)", async ({ page }) => {
  await signIn(page, "andi");
  await page.goto(REPORT);
  await page.getByRole("region", { name: "Purchase Requests" }).getByRole("link", { name: "By Department" }).click();
  await expect(page).toHaveURL(BY_DEPARTMENT);

  const filters = page.getByRole("form", { name: "Filters" });
  const counter = page.getByRole("navigation", { name: "Requests by Department pages" }).getByText(/^Rows /);
  await expect(counter).toHaveText(/^Rows 1–10 of \d+$/);

  // The department list comes from a query on the departments table.
  const department = filters.getByLabel("Department");
  await expect(department.locator("option")).toHaveText([
    "—",
    "Finance",
    "Human Resources",
    "Information Technology",
    "Marketing",
    "Operations",
    "Procurement",
  ]);

  await department.selectOption({ label: "Information Technology" });
  await filters.getByLabel("Status").selectOption({ label: "Approved" });
  await filters.getByRole("button", { name: "Apply" }).click();

  const table = page.getByRole("region", { name: "Requests by Department" });
  await expect(counter).not.toHaveText(/^Rows 1–10 of \d+$/);
  for (const row of await table.getByRole("row").all()) {
    if ((await row.getByRole("cell").count()) > 0) await expect(row).toContainText("APPROVED");
  }

  // The filters are kept for the user: the page opens with them again.
  await page.goto(REPORT);
  await page.goto(BY_DEPARTMENT);
  await expect(filters.getByLabel("Department")).toHaveValue("IT");
  await expect(filters.getByLabel("Status")).toHaveValue("APPROVED");

  await filters.getByLabel("Department").selectOption({ label: "—" });
  await filters.getByLabel("Status").selectOption({ label: "—" });
  await filters.getByRole("button", { name: "Apply" }).click();
  await expect(counter).toHaveText(/^Rows 1–10 of \d+$/);
});
