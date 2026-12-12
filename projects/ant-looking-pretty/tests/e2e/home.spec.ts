import { expect, Page, test } from "@playwright/test";

/** An ant in the list for this width, by its name. Every layout has a copy, one is shown. */
function ant(page: Page, name: string) {
  return page.locator(".ant-layout:visible .ant", {
    has: page.locator(".ant-name", { hasText: new RegExp(`^${name}$`) }),
  });
}

/** What went wrong on the page: uncaught exceptions and console errors. */
function errors(page: Page): string[] {
  const seen: string[] = [];
  page.on("pageerror", (e) => seen.push(e.message));
  page.on("console", (m) => m.type() === "error" && seen.push(m.text()));
  return seen;
}

for (const [width, columns] of [
  [375, 1],
  [800, 2],
  [1100, 3],
  [1280, 5],
  [1600, 5],
]) {
  test(`home shows every ant in ${columns} columns at ${width}px`, async ({
    page,
  }) => {
    await page.setViewportSize({ width, height: 900 });
    await page.goto("/");

    await expect(page.locator(".ant-layout:visible .ant-column")).toHaveCount(
      columns,
    );
    await expect(page.locator(".ant-layout:visible .ant")).toHaveCount(1296);
  });
}

for (const width of [375, 1280]) {
  test(`home looks the same at ${width}px`, async ({ page }) => {
    await page.setViewportSize({ width, height: 900 });
    await page.goto("/");
    await expect(
      page.locator(".ant-layout:visible .ant").first(),
    ).toBeVisible();

    await expect(page).toHaveScreenshot(`home-${width}.png`);
  });
}

test("home loads without errors or anything moving", async ({ page }) => {
  const seen = errors(page);
  await page.goto("/");
  await page.waitForLoadState("networkidle");

  const shifted = await page.evaluate(
    () =>
      new Promise<number>((resolve) => {
        let total = 0;
        new PerformanceObserver((list) => {
          for (const e of list.getEntries() as unknown as {
            value: number;
            hadRecentInput: boolean;
          }[]) {
            if (!e.hadRecentInput) total += e.value;
          }
        }).observe({ type: "layout-shift", buffered: true });
        setTimeout(() => resolve(total), 500);
      }),
  );
  expect(shifted).toBe(0);
  expect(seen).toEqual([]);
});

test("pressing an ant opens its details, and again closes them", async ({
  page,
}) => {
  await page.goto("/");
  const red = ant(page, "red ant");

  await red.locator(".ant-name").click();
  await expect(red).toHaveAttribute("data-open");
  await expect(red).toContainText("suggested by an anonymous user at");
  await expect(red).toContainText("login for more!");

  await red.locator(".ant-name").click();
  await expect(red).not.toHaveAttribute("data-open");
  await expect(red).not.toContainText("suggested by");
});

test("logged in, a heart favorites an ant and its details say when", async ({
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
  await page.goto("/");
  const tsa = ant(page, "tsa agent ant 8");
  const heart = tsa.locator(".ant-heart");
  await expect(heart).not.toHaveAttribute("data-liked");

  await heart.click();
  await expect(heart).toHaveAttribute("data-liked");
  await tsa.locator(".ant-name").click();
  await expect(tsa).toContainText("favorited at");

  await heart.click();
  await expect(heart).not.toHaveAttribute("data-liked");
  await expect(tsa).toContainText("not your favorite :(");
});

test("the banner scrolls, and stops while hovered", async ({ page }) => {
  await page.goto("/");
  const marquee = page.locator(".rfm-marquee").first();
  const x = () =>
    marquee.evaluate((e) => new DOMMatrix(getComputedStyle(e).transform).m41);

  const start = await x();
  await expect.poll(x).not.toBe(start);

  await page.locator(".rfm-marquee-container").hover();
  await expect(marquee).toHaveCSS("animation-play-state", "paused");
  await page.mouse.move(0, 0);
  await expect(marquee).toHaveCSS("animation-play-state", "running");
});
