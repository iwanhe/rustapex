import { expect, test } from "@playwright/test";

import { API, REPORT, demoPassword, signIn, signOut } from "./support";

test("anonymous visitors are sent to sign-in and back", async ({ page }) => {
  await page.goto(REPORT);
  await expect(page).toHaveURL(/\/login\?next=%2Fapps%2Fpurchase-request%2Frequests/);
  await expect(page.getByRole("heading", { name: "Sign in" })).toBeVisible();

  // A wrong password is refused without saying which part was wrong.
  await page.getByLabel("Username").fill("andi");
  await page.getByLabel("Password").fill(`${demoPassword()}-wrong`);
  await page.getByRole("button", { name: "Sign in" }).click();
  await expect(page.getByRole("alert")).toBeVisible();
  await expect(page).toHaveURL(/\/login/);

  await page.getByLabel("Username").fill("andi");
  await page.getByLabel("Password").fill(demoPassword());
  await page.getByRole("button", { name: "Sign in" }).click();
  await expect(page).toHaveURL(REPORT);
  await expect(page.getByRole("heading", { name: "Purchase Requests", level: 1 })).toBeVisible();
});

test("signing out ends the session for good", async ({ page, request }) => {
  await signIn(page, "andi");
  const session = (await page.context().cookies()).find((c) => c.name === "__Host-rustapex_session");
  expect(session, "session cookie").toBeDefined();
  const cookie = `${session!.name}=${session!.value}`;

  await signOut(page);
  await page.goto(REPORT);
  await expect(page).toHaveURL(/\/login/);

  // The old cookie, replayed by hand, no longer opens anything: not the page, not the API.
  const replay = await request.get(REPORT, { headers: { cookie }, maxRedirects: 0 });
  expect(replay.status()).toBe(401);
  const api = await request.get(`${API}/auth/session`, { headers: { cookie } });
  expect(api.status()).toBe(401);
});
