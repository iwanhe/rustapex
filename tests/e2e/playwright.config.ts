import { defineConfig, devices } from "@playwright/test";

/**
 * Browser end-to-end tests (E01-009) against a running stack with the Purchase Request
 * demo set up (examples/purchase-request/setup.sh). CI runs them in the compose job.
 *
 * The specs share one database and change it, so they run one after another, in file order.
 */
export default defineConfig({
  testDir: "./specs",
  fullyParallel: false,
  workers: 1,
  forbidOnly: !!process.env.CI,
  retries: 0,
  timeout: 60_000,
  expect: { timeout: 10_000 },
  reporter: process.env.CI ? [["list"], ["html", { open: "never" }]] : "list",
  use: {
    // `localhost`, not 127.0.0.1: browsers keep the Secure session cookie on plain-http localhost.
    baseURL: process.env.E2E_BASE_URL ?? "http://localhost:3000",
    trace: "retain-on-failure",
    screenshot: "only-on-failure",
    video: "off",
  },
  projects: [{ name: "chromium", use: { ...devices["Desktop Chrome"] } }],
});
