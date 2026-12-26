import { expect, Page, test } from "@playwright/test";
import { expectApart } from "./layout";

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
  // The welcome shows only until the form moves on to two-factor, logged in by then.
  await expect(page).toHaveURL(/\/login\/two-factor\/?$/);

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

/** Forgot password by email: a code, a new password, and in, without logging in again. */
test("a forgotten password reset by email ends logged in", async ({ page }) => {
  await page.goto("/login/forgot-password/");

  await page.fill('input[name="contact"]', "someone@example.com");
  await page.click('input[value="send one-time code"]');
  await expect(
    page.getByText("enter the one-time code sent to someone@example.com."),
  ).toBeVisible();

  await page.fill('input[name="otp"]', "ant-abcde");
  await page.click('input[value="submit one-time code"]');

  await page.fill('input[name="password1"]', "a new ant password");
  await page.fill('input[name="password2"]', "a new ant password");
  await page.click('input[value="change password"]');

  await expect(page).toHaveURL("http://127.0.0.1:3299/");
  await expect(page.getByRole("button", { name: "profile" })).toBeVisible();
});

test("a wrong one-time code says so, and asks for no password", async ({
  page,
}) => {
  await page.goto("/login/forgot-password/");

  await page.selectOption('select[name="method"]', "phone");
  await page.fill('input[name="contact"]', "+1 (111) 222-3333");
  await page.click('input[value="send one-time code"]');
  await expect(
    page.getByText("enter the one-time code sent to +1 (111) 222-3333."),
  ).toBeVisible();

  await page.fill('input[name="otp"]', "ant-wrong");
  await page.click('input[value="submit one-time code"]');

  await expect(page.getByText("invalid code.")).toBeVisible();
  await expect(page.locator('input[name="password1"]')).not.toBeVisible();
});

/** Forgot password takes either kind of contact, and a phone number shows the sms disclosure. */
test("forgot password offers email and phone", async ({ page }) => {
  await page.goto("/login/forgot-password/");
  const method = page.locator('select[name="method"]');
  const contact = page.locator('input[name="contact"]');
  const disclosure = page.getByText("by providing your phone number");

  await expect(method).toHaveValue("email");
  await expect(contact).toHaveAttribute("placeholder", "email@domain.com");
  await expect(disclosure).toHaveCount(0);

  await method.selectOption("phone");
  await expect(contact).toHaveAttribute("placeholder", "(000) 111-2222");
  await expect(disclosure).toBeVisible();
});

async function logIn(page: Page) {
  await page.goto("/login/");
  await page.fill('input[name="unique"]', "someone");
  await page.fill('input[name="password"]', "a password");
  await page.click('input[value="login"]');
  await expect(page).toHaveURL(/\/login\/two-factor\/?$/);
}

/** The code goes to the primary contact unasked: logging in takes only the code. */
test("login sends the code to the primary contact, and asks only for it", async ({
  page,
}) => {
  await logIn(page);

  await expect(
    page.getByText(
      "we emailed a one-time code to s\u2022\u2022\u2022@example.com.",
    ),
  ).toBeVisible();
  await expect(page.locator('input[name="contact"]')).toHaveCount(0);
  await page.fill('input[name="otp"]', "ant-abcde");
  await page.click('input[value="submit"]');

  await expect(page).toHaveURL("http://127.0.0.1:3299/");
  await expect(page.getByRole("button", { name: "profile" })).toBeVisible();
});

/** A visitor whose primary can't be texted, like a number Twilio refuses, is told and asked where. */
test("a code the primary contact can't get says why, and asks where to send it", async ({
  page,
}) => {
  await page.route("**/api/users/two-factor-code", (route) =>
    route.fulfill({
      status: 400,
      contentType: "application/json",
      body: JSON.stringify({
        __type: "ValidationError",
        errors: [{ msg: "Phone number cannot receive messages" }],
      }),
    }),
  );
  await logIn(page);

  await expect(
    page.getByText(
      "we couldn't send a code to your primary contact: phone number cannot receive messages",
    ),
  ).toBeVisible();
  await expect(page.locator('input[name="contact"]')).toBeVisible();
});

test("a wrong code for the primary contact says so", async ({ page }) => {
  await logIn(page);

  await page.fill('input[name="otp"]', "ant-wrong");
  await page.click('input[value="submit"]');

  await expect(page.getByText("invalid code!")).toBeVisible();
  await expect(page).toHaveURL(/\/login\/two-factor\/?$/);
});

/** Two-factor by another email after the password, ending on the home page logged in. */
test("login with two-factor sent somewhere else ends logged in", async ({
  page,
}) => {
  await logIn(page);
  await page.getByRole("link", { name: "send it somewhere else?" }).click();

  await page.fill('input[name="contact"]', "someone.else@example.com");
  await page.click('input[value="send one-time code"]');
  await page.fill('input[name="otp"]', "ant-abcde");
  await page.click('input[value="submit"]');

  await expect(page).toHaveURL("http://127.0.0.1:3299/");
  await expect(page.getByRole("button", { name: "profile" })).toBeVisible();
});

/** The two-factor page opens logged out, as Twilio's reviewers see it, but sends nothing. */
test("a code sent logged out says so", async ({ page }) => {
  await page.goto("/login/two-factor/");
  await page.selectOption('select[name="method"]', "phone");
  await page.fill('input[name="contact"]', "(222) 333-4444");
  await page.click('input[value="send one-time code"]');

  await expect(
    page.getByText("seems like you aren't logged in."),
  ).toBeVisible();
});

/** Twilio's 10DLC review wants the SMS disclosure on the form that takes the phone number. */
test("two-factor by phone shows the sms disclosure, by email doesn't", async ({
  page,
}) => {
  await page.goto("/login/two-factor/");
  await expect(page.getByRole("option", { name: "email" })).toHaveCount(1);
  await expect(page.getByRole("option", { name: "phone" })).toHaveCount(1);
  const disclosure = page.getByText("by providing your phone number");
  await expect(disclosure).toHaveCount(0);

  await page.selectOption('select[name="method"]', "phone");
  await expect(disclosure).toContainText(
    "you agree to receive sms messages from typesofants.org for authentication purposes.",
  );
  await expect(disclosure).toContainText("message and data rates may apply.");
  await expect(disclosure).toContainText("message frequency varies.");
  await expect(disclosure).toContainText("reply stop to opt out.");
  await expect(
    disclosure.getByRole("link", { name: "privacy policy" }),
  ).toHaveAttribute("href", "/terms/privacy-policy/");
  await expect(
    disclosure.getByRole("link", { name: "sms terms" }),
  ).toHaveAttribute("href", "/terms/terms-of-service/sms/");
  await expect(disclosure).not.toContainText(/[|\u00b7\u2022]/);
  await expectApart(
    disclosure.getByRole("link", { name: "privacy policy" }),
    disclosure.getByRole("link", { name: "sms terms" }),
  );

  await page.selectOption('select[name="method"]', "email");
  await expect(disclosure).toHaveCount(0);
});

/** Twilio's reviewers are sent straight to the phone choice, and may read the page without scripts. */
test("two-factor with ?choice=phone starts on phone, its disclosure in the page as served", async ({
  page,
  request,
}) => {
  const served = await (
    await request.get("/login/two-factor/?choice=phone")
  ).text();
  expect(served).toContain("by providing your phone number");
  expect(served).toContain('href="/terms/terms-of-service/sms/"');

  await page.goto("/login/two-factor/?choice=phone");
  await expect(page.locator('select[name="method"]')).toHaveValue("phone");
  await expect(page.getByText("by providing your phone number")).toBeVisible();
});

test("two-factor without a known choice starts on email", async ({ page }) => {
  for (const path of ["/login/two-factor/", "/login/two-factor/?choice=fax"]) {
    await page.goto(path);
    await expect(page.locator('select[name="method"]')).toHaveValue("email");
    await expect(page.getByText("by providing your phone number")).toHaveCount(
      0,
    );
  }
});
