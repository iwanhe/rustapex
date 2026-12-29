import { expect, test, type Page } from "@playwright/test";

import { REPORT, signIn } from "./support";

/** The Purchase Requests report region. */
const report = (page: Page) => page.getByRole("region", { name: "Purchase Requests" });

/** The department cell (third shown column) of every data row. */
async function departments(page: Page): Promise<string[]> {
  const rows = (await report(page).getByRole("row").all()).slice(1);
  return Promise.all(rows.map((row) => row.getByRole("cell").nth(2).innerText()));
}

test("a user filters, chooses columns and keeps the view as their own (E06-013)", async ({ browser }) => {
  const fajar = await (await browser.newContext()).newPage();
  await signIn(fajar, "fajar");
  try {
    // A column filter, from the toolbar's Filter form.
    await report(fajar).getByText("Filter", { exact: true }).click();
    const filter = fajar.getByRole("form", { name: "Filter Purchase Requests" });
    await filter.getByLabel("Column").selectOption({ label: "Department" });
    await filter.getByLabel("Operator").selectOption({ label: "equals" });
    await filter.getByLabel("Value").fill("IT");
    await filter.getByRole("button", { name: "Add filter" }).click();
    // The form sends the new filter as its three fields; links write it as `_f`.
    await expect(fajar).toHaveURL(/request_report_fc=department&request_report_fo=eq&request_report_fv=IT/);
    await expect(fajar.getByRole("list", { name: "Purchase Requests filters" })).toContainText("Department equals IT");
    expect(new Set(await departments(fajar))).toEqual(new Set(["IT"]));

    // Hide the description column.
    await report(fajar).getByText("Columns", { exact: true }).click();
    const columns = fajar.getByRole("form", { name: "Columns of Purchase Requests" });
    await columns.getByLabel("Description").uncheck();
    await columns.getByRole("button", { name: "Show columns" }).click();
    await expect(report(fajar).getByRole("columnheader", { name: /Description/ })).toHaveCount(0);
    await expect(report(fajar).getByRole("columnheader", { name: /Amount/ })).toBeVisible();

    // Save: opening the report again shows the saved view.
    await fajar.getByRole("button", { name: "Save report" }).click();
    await expect(fajar.getByText("Saved. The report opens this way for you.")).toBeVisible();
    await fajar.goto(REPORT);
    await expect(fajar.getByText("Showing your saved report.")).toBeVisible();
    await expect(fajar.getByRole("list", { name: "Purchase Requests filters" })).toContainText("Department equals IT");
    await expect(report(fajar).getByRole("columnheader", { name: /Description/ })).toHaveCount(0);
    expect(new Set(await departments(fajar))).toEqual(new Set(["IT"]));

    // Removing the filter shows every department, not the saved view again.
    await fajar.getByRole("link", { name: "Remove filter Department equals IT" }).click();
    await expect(fajar).toHaveURL(/request_report_/);
    await expect(fajar.getByRole("list", { name: "Purchase Requests filters" })).toHaveCount(0);
    expect(new Set(await departments(fajar)).size).toBeGreaterThan(1);

    // The settings are fajar's own: rina sees the report's defaults.
    const rina = await (await browser.newContext()).newPage();
    await signIn(rina, "rina");
    await expect(rina.getByText("Showing your saved report.")).toHaveCount(0);
    await expect(report(rina).getByRole("columnheader", { name: /Description/ })).toBeVisible();
    await expect(rina.getByRole("list", { name: "Purchase Requests filters" })).toHaveCount(0);

    // Reset: back to the defaults, and they stay.
    await fajar.goto(REPORT);
    await expect(fajar.getByText("Showing your saved report.")).toBeVisible();
    await fajar.getByRole("button", { name: "Reset" }).click();
    await expect(report(fajar).getByRole("columnheader", { name: /Description/ })).toBeVisible();
    await fajar.goto(REPORT);
    await expect(report(fajar).getByRole("columnheader", { name: /Description/ })).toBeVisible();
    await expect(fajar.getByText("Showing your saved report.")).toHaveCount(0);
  } finally {
    // Leave no saved view behind for later runs.
    await fajar.goto(REPORT);
    const reset = fajar.getByRole("button", { name: "Reset" });
    if (await fajar.getByText("Showing your saved report.").isVisible()) await reset.click();
  }
});
