import { expect, test } from "@playwright/test";

const BANNER =
  "this is the beta version of typesofants.org. do not expect a perfect experience.";

test.describe("beta", () => {
  test.use({ baseURL: "http://127.0.0.1:3298" });

  test("beta says it's beta, linking to typesofants.org", async ({ page }) => {
    await page.goto("/");

    const banner = page.getByText("this is the beta version of");
    await expect(banner).toHaveText(BANNER);
    await expect(
      banner.getByRole("link", { name: "typesofants.org" }),
    ).toHaveAttribute("href", "https://www.typesofants.org");
  });

  for (const width of [375, 1280]) {
    test(`beta looks the same at ${width}px`, async ({ page }) => {
      await page.setViewportSize({ width, height: 900 });
      await page.goto("/");
      await expect(
        page.locator(".ant-layout:visible .ant").first(),
      ).toBeVisible();

      await expect(page).toHaveScreenshot(`beta-${width}.png`);
    });
  }
});

test("a site that isn't beta has no beta banner", async ({ page }) => {
  await page.goto("/");
  await expect(page.locator("h1")).toContainText("types of ants");

  await expect(page.getByText("this is the beta version of")).toHaveCount(0);
});
