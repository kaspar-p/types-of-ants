import { expect, test } from "@playwright/test";

test("a suggestion shows in the feed right away", async ({ page }) => {
  await page.goto("/feed/");
  const name = `ant suggested at ${Date.now()}`;

  await page.fill('input[name="ant"]', name);
  await page.click('input[value="submit ant suggestion"]');

  await expect(page.getByText("thanks!")).toBeVisible();
  await expect(page.getByText(name)).toBeVisible();
});
