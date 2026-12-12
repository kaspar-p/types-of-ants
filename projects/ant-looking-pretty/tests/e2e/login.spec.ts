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

/** Following a link from another site, like kasparpoland.com's, a logged-in visitor stays one. */
test("logged in, a link from another site arrives logged in", async ({
  page,
}) => {
  await page.goto("/login/");
  await page.fill('input[name="unique"]', "someone");
  await page.fill('input[name="password"]', "a password");
  await page.click('input[value="login"]');
  await expect(page.getByText("login complete, welcome!")).toBeVisible();

  await page.route("http://kasparpoland.test/", (route) =>
    route.fulfill({
      contentType: "text/html",
      body: '<a href="http://127.0.0.1:3299/">types of ants</a>',
    }),
  );
  await page.goto("http://kasparpoland.test/");
  await page.click("text=types of ants");

  await expect(page).toHaveURL("http://127.0.0.1:3299/");
  await expect(page.getByRole("button", { name: "profile" })).toBeVisible();
});
