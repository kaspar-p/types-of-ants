import { defineConfig, devices } from "@playwright/test";

/** The browser tests, against the site tests/e2e/site.ts runs. `npm run test:e2e`. */
export default defineConfig({
  testDir: "tests/e2e",
  fullyParallel: true,
  forbidOnly: !!process.env.CI,
  reporter: [["list"]],
  use: {
    baseURL: "http://127.0.0.1:3299",
    // Dates render the same on every machine.
    timezoneId: "UTC",
    locale: "en-US",
    trace: "retain-on-failure",
  },
  expect: {
    toHaveScreenshot: { animations: "disabled" },
  },
  projects: [{ name: "chromium", use: { ...devices["Desktop Chrome"] } }],
  webServer: [
    {
      command: "node tests/e2e/site.ts",
      url: "http://127.0.0.1:3299/blog/",
      reuseExistingServer: false,
      timeout: 60_000,
      stdout: "ignore",
    },
    // The same site as beta, see beta.spec.ts.
    {
      command: "node tests/e2e/site.ts beta 3298",
      url: "http://127.0.0.1:3298/blog/",
      reuseExistingServer: false,
      timeout: 60_000,
      stdout: "ignore",
    },
  ],
});
