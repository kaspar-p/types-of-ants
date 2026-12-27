import { expect, test } from "@playwright/test";
import { NOWHERE } from "./pages";

test("a path no page has answers 404 with a page like the others", async ({
  page,
}) => {
  const response = await page.goto(NOWHERE);
  expect(response!.status()).toBe(404);

  // In the site's font, not the sans-serif of Next's own 404.
  const message = page.getByText("404: this page does not exist", {
    exact: true,
  });
  await expect(message).toBeVisible();
  const font = (selector: string) =>
    page
      .locator(selector)
      .first()
      .evaluate((e) => getComputedStyle(e).fontFamily);
  expect(await message.evaluate((e) => getComputedStyle(e).fontFamily)).toBe(
    await font("body"),
  );

  // Under the header, as on the contact page, and the footer on screen without scrolling.
  const header = await page.getByText("ants discovered to date").boundingBox();
  const box = await message.boundingBox();
  expect(box!.y - (header!.y + header!.height)).toBeLessThan(200);
  await expect(page.getByText("typesofants.org since 2022")).toBeInViewport();
});
