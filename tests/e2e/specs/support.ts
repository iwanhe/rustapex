import { expect, type Page } from "@playwright/test";

export const APP = "/apps/purchase-request";
export const REPORT = `${APP}/requests`;
export const FORM = `${APP}/requests/edit`;
/** The server API (for direct calls that bypass the web app). */
export const API = process.env.E2E_API_URL ?? "http://127.0.0.1:8080/api/v1";

/** Password of the demo users andi, hana, rina, fajar and nadia (the one given to setup.sh). */
export function demoPassword(): string {
  const password = process.env.DEMO_PASSWORD;
  if (!password) throw new Error("Set DEMO_PASSWORD to the password given to setup.sh");
  return password;
}

/**
 * Fills and sends the sign-in form on the current page. The form streams in after the page
 * shell (a Suspense boundary), so wait until the final form, the one carrying `next`, is the
 * only one in the document before typing.
 */
export async function submitSignIn(page: Page, username: string, password: string, next: string = REPORT): Promise<void> {
  await expect(page.locator('input[name="username"]')).toHaveCount(1);
  await expect(page.locator('input[name="next"]')).toHaveValue(next);
  const username_ = page.getByLabel("Username");
  const password_ = page.getByLabel("Password");
  await username_.fill(username);
  await password_.fill(password);
  await expect(username_).toHaveValue(username);
  await page.getByRole("button", { name: "Sign in" }).click();
}

/** Signs in through the sign-in page and waits for the page behind it. */
export async function signIn(page: Page, username: string, next: string = REPORT): Promise<void> {
  await page.goto(`/login?${new URLSearchParams({ next }).toString()}`);
  await submitSignIn(page, username, demoPassword(), next);
  await expect(page.getByTestId("signed-in-user")).toHaveText(username);
}

/** Password of the bootstrap administrator (`admin`), from the compose `.env`. */
export function adminPassword(): string {
  const password = process.env.RUSTAPEX_BOOTSTRAP_ADMIN_PASSWORD;
  if (!password) throw new Error("Set RUSTAPEX_BOOTSTRAP_ADMIN_PASSWORD to the bootstrap administrator's password");
  return password;
}

/** Signs in to the Builder as the bootstrap administrator. */
export async function signInAdmin(page: Page, next = "/builder"): Promise<void> {
  const username = process.env.RUSTAPEX_BOOTSTRAP_ADMIN_USERNAME ?? "admin";
  await page.goto(`/login?${new URLSearchParams({ next }).toString()}`);
  await submitSignIn(page, username, adminPassword(), next);
  await expect(page.getByTestId("signed-in-user")).toContainText("ADMIN");
}

export async function signOut(page: Page): Promise<void> {
  await page.getByRole("button", { name: "Sign out" }).click();
  await expect(page).toHaveURL(/\/login/);
}

/** The text of the report's row counter, e.g. "Rows 1–25 of 40". */
export function rowCounter(page: Page) {
  return page.getByRole("navigation", { name: "Purchase Requests pages" }).getByText(/^Rows /);
}

export async function search(page: Page, text: string): Promise<void> {
  await page.getByRole("searchbox", { name: "Search Purchase Requests" }).fill(text);
  await page.getByRole("button", { name: "Search", exact: true }).click();
  await expect(page).toHaveURL(new RegExp(`request_report_q=`));
}

/** Creates a request of `amount` (as typed, e.g. "1.500.000") as the signed-in requester and opens it in the form. */
export async function createAndOpen(page: Page, description: string, amount: string): Promise<void> {
  await page.goto(REPORT);
  await page.getByRole("region", { name: "Purchase Requests" }).getByRole("link", { name: "New Request" }).click();
  await expect(page).toHaveURL(FORM);
  const form = page.getByRole("form", { name: "Request Header" });
  await form.getByLabel("Request Date").fill("2026-12-01");
  await form.getByLabel("Department").selectOption({ label: "Information Technology" });
  await form.getByLabel("Description").fill(description);
  await form.getByLabel("Amount (IDR)").fill(amount);
  await form.getByRole("button", { name: "Save" }).click();
  await expect(page).toHaveURL(REPORT);
  await search(page, description);
  await expect(rowCounter(page)).toHaveText("Rows 1–1 of 1");
  await page.getByRole("link", { name: /^Open / }).click();
  await expect(page).toHaveURL(/key=/);
}
