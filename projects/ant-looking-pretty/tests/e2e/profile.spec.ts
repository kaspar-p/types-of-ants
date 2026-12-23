import { test } from "@playwright/test";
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
