import { expect, test } from "@playwright/test";

import { APP, signIn } from "./support";

const DASHBOARD = `${APP}/dashboard`;

test("the dashboard draws charts, KPIs, cards in tabs and a dialog from the viewer's rows (E06-011, E06-014)", async ({
  browser,
}) => {
  // hana works in HR: every figure only counts HR's requests (row policies, E07-012).
  const hana = await (await browser.newContext()).newPage();
  await signIn(hana, "hana", DASHBOARD);
  await expect(hana.getByRole("heading", { level: 1, name: "Dashboard" })).toBeVisible();
  await expect(hana.getByRole("region", { name: "Waiting for approval" }).locator("[data-kpi-value]")).toHaveText(/^\d+$/);
  // The demo data has no approved HR request: a sum over no rows shows a dash, not 0.
  await expect(hana.getByRole("region", { name: "Approved amount (IDR)" }).locator("[data-kpi-value]")).toHaveText(/^([\d.]+|—)$/);

  const byStatus = hana.getByRole("region", { name: "Requests by status" });
  await expect(byStatus.getByRole("img")).toBeVisible();
  await expect(byStatus.locator("svg rect")).not.toHaveCount(0);

  const byDepartment = hana.getByRole("region", { name: "Amount by department" });
  await expect(byDepartment.locator("figure[data-chart-type=pie] path")).toHaveCount(1);
  await expect(byDepartment.getByRole("rowheader")).toHaveText(["HR"]);

  // Cards in the first tab; the second tab shows its own region.
  const tabs = hana.getByRole("tablist", { name: "Requests" });
  await expect(tabs.getByRole("tab", { name: "Recent" })).toHaveAttribute("aria-selected", "true");
  const recent = hana.getByRole("region", { name: "Recent" });
  await expect(recent.getByRole("listitem").first()).toContainText("HR");
  await tabs.getByRole("tab", { name: "Notes" }).click();
  await expect(hana.getByText("Figures follow your row policies")).toBeVisible();
  await expect(recent).toBeHidden();

  // The dialog opens, takes focus and closes with Escape.
  await hana.getByRole("button", { name: "About these figures" }).click();
  const dialog = hana.getByRole("dialog", { name: "About these figures" });
  await expect(dialog).toBeVisible();
  await expect(dialog.getByRole("button", { name: "Close" })).toBeFocused();
  await hana.keyboard.press("Escape");
  await expect(dialog).toHaveCount(0);

  // An approver bypasses the department policy and sees every department.
  const rina = await (await browser.newContext()).newPage();
  await signIn(rina, "rina", DASHBOARD);
  const all = rina.getByRole("region", { name: "Amount by department" }).getByRole("rowheader");
  await expect(all).toHaveCount(6);
  // IT has approved requests: the figure is a sum with Indonesian grouping (999G999G999G990).
  await expect(rina.getByRole("region", { name: "Approved amount (IDR)" }).locator("[data-kpi-value]")).toHaveText(/^\d{1,3}(\.\d{3})+$/);
});

test("the runtime takes the chosen theme's tokens (E12-002)", async ({ page }) => {
  await signIn(page, "hana", DASHBOARD);
  await expect(page.locator("[data-app=purchase-request]")).toHaveAttribute("data-theme", "harbor");
  const active = page.getByRole("navigation", { name: "Application" }).getByRole("link", { name: "Dashboard" });
  await expect(active).toHaveAttribute("aria-current", "page");
  await expect(active).toHaveCSS("background-color", "rgb(11, 83, 148)");
  await expect(active).toHaveCSS("color", "rgb(255, 255, 255)");
});
