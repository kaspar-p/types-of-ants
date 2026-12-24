import { BrowserContext, expect, Page, test } from "@playwright/test";
import { expectApart } from "./layout";

test("the profile shows each email and phone number apart", async ({
  page,
  context,
}) => {
  await context.addCookies([
    {
      name: "typesofants_auth",
      value: "a-token",
      url: "http://127.0.0.1:3299",
    },
  ]);
  await page.goto("/profile/");

  await expectApart(
    page.getByText("someone@example.com", { exact: true }),
    page.getByText("someone.else@example.com", { exact: true }),
  );
  await expectApart(
    page.getByText("+1 (555) 555-0123", { exact: true }),
    page.getByText("+1 (555) 555-0199", { exact: true }),
  );
});

async function logIn(context: BrowserContext) {
  await context.addCookies([
    {
      name: "typesofants_auth",
      value: "a-token",
      url: "http://127.0.0.1:3299",
    },
  ]);
}

/** The row on the profile of one contact, with its links. */
function rowOf(page: Page, contact: string) {
  return page
    .locator("span.flex-row")
    .filter({ has: page.getByText(contact, { exact: true }) })
    .last();
}

/** Tests share one site, so each adds a contact nobody else does. */
async function addEmail(page: Page, email: string) {
  await page.goto("/profile/");
  await page.getByRole("link", { name: "add?" }).first().click();
  await page.fill('input[name="contact"]', email);
  await page.click('input[value="send one-time code"]');
  await expect(page.getByText("sent!")).toBeVisible();
}

test("an added email is pending until its code is entered", async ({
  page,
  context,
}) => {
  await logIn(context);
  await addEmail(page, "pending@example.com");

  const row = rowOf(page, "pending@example.com");
  await expect(row.getByText("(pending)")).toBeVisible();

  await page.fill('input[name="otp"]', "ant-abcde");
  await page.click('input[value="add email"]');

  await expect(page.getByText("email added!")).toBeVisible();
  await expect(row.getByText("(pending)")).not.toBeVisible();
  await expect(row.getByRole("link", { name: "remove" })).toBeVisible();
});

test("a wrong code leaves the email pending and says so", async ({
  page,
  context,
}) => {
  await logIn(context);
  await addEmail(page, "wrong-code@example.com");

  await page.fill('input[name="otp"]', "ant-wrong");
  await page.click('input[value="add email"]');

  await expect(page.getByText("invalid code!")).toBeVisible();
  await expect(
    rowOf(page, "wrong-code@example.com").getByText("(pending)"),
  ).toBeVisible();
});

test("a pending email's code can be entered after a reload", async ({
  page,
  context,
}) => {
  await logIn(context);
  await addEmail(page, "reloaded@example.com");

  await page.reload();
  await rowOf(page, "reloaded@example.com")
    .getByRole("link", { name: "enter code" })
    .click();
  await page.fill('input[name="otp"]', "ant-abcde");
  await page.click('input[value="add email"]');

  await expect(page.getByText("email added!")).toBeVisible();
});

test("a removed email leaves the profile", async ({ page, context }) => {
  await logIn(context);
  await addEmail(page, "removed@example.com");
  await page.fill('input[name="otp"]', "ant-abcde");
  await page.click('input[value="add email"]');
  await expect(page.getByText("email added!")).toBeVisible();

  await rowOf(page, "removed@example.com")
    .getByRole("link", { name: "remove" })
    .click();

  await expect(
    page.getByText("removed@example.com", { exact: true }),
  ).not.toBeVisible();
});

/** A pending contact's row, its address, "(pending)" and its link, is as tall as a verified one's. */
test("a pending contact's row fits on one line", async ({ page, context }) => {
  await logIn(context);
  await addEmail(page, "a.rather-long.pending.address@example.com");

  const pending = await rowOf(
    page,
    "a.rather-long.pending.address@example.com",
  ).boundingBox();
  const verified = await rowOf(page, "someone@example.com").boundingBox();

  expect(pending!.height).toBeLessThanOrEqual(verified!.height);
});

test("the profile's emails and phone numbers line up", async ({
  page,
  context,
}) => {
  await logIn(context);
  await page.goto("/profile/");

  const email = await page
    .getByText("someone@example.com", { exact: true })
    .boundingBox();
  const phone = await page
    .getByText("+1 (555) 555-0123", { exact: true })
    .boundingBox();

  expect(phone!.x).toBe(email!.x);
});

test("entering a pending email's code shows the whole email", async ({
  page,
  context,
}) => {
  await logIn(context);
  await addEmail(page, "shown-whole-in-the-box@example.com");

  await page.reload();
  await rowOf(page, "shown-whole-in-the-box@example.com")
    .getByRole("link", { name: "enter code" })
    .click();

  const shown = page
    .locator("form")
    .getByText("shown-whole-in-the-box@example.com", { exact: true });
  await expect(shown).toBeVisible();
  const label = await page
    .locator("form")
    .getByText("email:", { exact: true })
    .boundingBox();
  expect((await shown.boundingBox())!.height).toBe(label!.height);
});

/** The box's text, like the sms terms, sits under the profile and leaves it as wide as it was. */
test("adding a phone number leaves the profile as wide", async ({
  page,
  context,
}) => {
  await logIn(context);
  await page.goto("/profile/");
  const changePassword = page.getByRole("button", { name: "change password?" });
  const before = await changePassword.boundingBox();

  await page.getByRole("link", { name: "add?" }).last().click();
  await expect(page.getByRole("link", { name: "sms terms" })).toBeVisible();

  const after = await changePassword.boundingBox();
  expect(after!.width).toBe(before!.width);
});

/** Like "change?", the link that opened the box closes it. */
test("clicking add? again closes the box", async ({ page, context }) => {
  await logIn(context);
  await page.goto("/profile/");
  const add = page.getByRole("link", { name: "add?" }).first();

  await add.click();
  await expect(page.getByText("add an email")).toBeVisible();
  await add.click();

  await expect(page.getByText("add an email")).not.toBeVisible();
});

test("clicking the other add? swaps the box", async ({ page, context }) => {
  await logIn(context);
  await page.goto("/profile/");

  await page.getByRole("link", { name: "add?" }).first().click();
  await page.getByRole("link", { name: "add?" }).last().click();

  await expect(page.getByText("add a phone number")).toBeVisible();
  await expect(page.getByText("add an email")).not.toBeVisible();
});

test("adding a phone number shows the sms terms", async ({ page, context }) => {
  await logIn(context);
  await page.goto("/profile/");
  await page.getByRole("link", { name: "add?" }).last().click();

  await expect(page.getByRole("link", { name: "sms terms" })).toBeVisible();
});
