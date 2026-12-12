import { expect, test } from "@playwright/test";

test("a username turned down says why, and stays on login", async ({
  page,
}) => {
  await page.goto("/login/");

  await page.fill('input[name="unique"]', "not valid");
  await page.fill('input[name="password"]', "a password");
  await page.click('input[value="login"]');

  await expect(page.getByText("username invalid")).toBeVisible();
  await expect(page.getByText("login complete, welcome!")).not.toBeVisible();
  await expect(page).toHaveURL(/\/login\/$/);
});
