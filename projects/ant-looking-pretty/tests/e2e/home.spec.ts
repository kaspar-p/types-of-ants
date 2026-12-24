import { expect, Page, test } from "@playwright/test";

/** See the scripts test. */
const SCRIPT_BUDGET_KB = 560;
/** See the HTML test. */
const HTML_BUDGET_KB = 650;

/** An ant in the list, by its name. */
function ant(page: Page, name: string) {
  return page.locator(".ant-list .ant", {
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

/** Each ant's index and the left edge of the column it's in. */
function columnOfEachAnt(page: Page): Promise<Record<number, number>> {
  return page
    .locator(".ant-list .ant")
    .evaluateAll((ants) =>
      Object.fromEntries(
        ants.map((a) => [
          Number(a.getAttribute("data-ant")),
          Math.round(a.getBoundingClientRect().left),
        ]),
      ),
    );
}

for (const [width, columns] of [
  [375, 1],
  [800, 2],
  [1100, 3],
  [1280, 5],
  [1600, 5],
]) {
  test(`home shows every ant once in ${columns} columns at ${width}px`, async ({
    page,
  }) => {
    await page.setViewportSize({ width, height: 900 });
    await page.goto("/");

    await expect(page.locator(".ant-list .ant")).toHaveCount(1296);
    await expect(page.locator(".ant-list .ant:visible")).toHaveCount(1296);
    // Each column starts where the list has always cut it: the ants over its columns.
    const columnOf = await columnOfEachAnt(page);
    const lefts = Array.from(new Set(Object.values(columnOf))).sort(
      (a, b) => a - b,
    );
    expect(lefts.length).toBe(columns);
    const firsts = lefts.map((left) =>
      Math.min(
        ...Object.entries(columnOf)
          .filter(([, l]) => l === left)
          .map(([index]) => Number(index)),
      ),
    );
    expect(firsts).toEqual(
      lefts.map((_, c) => Math.trunc((c * 1296) / columns)),
    );
  });
}

test("opening an ant moves no ant to another column", async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 900 });
  await page.goto("/");
  const before = await columnOfEachAnt(page);

  const red = ant(page, "red ant");
  await red.locator(".ant-name").click();
  await expect(red).toHaveAttribute("data-open");

  expect(await columnOfEachAnt(page)).toEqual(before);
});

/**
 * The scripts the home page loads, uncompressed. Phones parse and compile every byte, so a library
 * pulled into the browser by accident, like all of zod, shows here first.
 */
test(`home loads its scripts in under ${SCRIPT_BUDGET_KB} KB`, async ({
  page,
}) => {
  const sizes: Promise<number>[] = [];
  page.on("response", (res) => {
    if (res.request().resourceType() === "script") {
      sizes.push(res.body().then((b) => b.length));
    }
  });
  await page.goto("/");
  await page.waitForLoadState("networkidle");

  const total = (await Promise.all(sizes)).reduce((a, b) => a + b, 0);
  expect(total / 1024).toBeLessThan(SCRIPT_BUDGET_KB);
});

/**
 * The home page's HTML, uncompressed, its ants included. The browser parses every byte before the
 * list shows, so the list written out once per layout, or its data sent twice, shows here first.
 */
test(`home's HTML is under ${HTML_BUDGET_KB} KB`, async ({ page }) => {
  const res = await page.goto("/");
  const html = await res!.body();
  expect(html.length / 1024).toBeLessThan(HTML_BUDGET_KB);
});

for (const width of [375, 1280]) {
  test(`home looks the same at ${width}px`, async ({ page }) => {
    await page.setViewportSize({ width, height: 900 });
    await page.goto("/");
    await expect(page.locator(".ant-list .ant").first()).toBeVisible();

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

  // As the browser shows times, in its own locale and zone.
  const shown = (iso: string) =>
    page.evaluate((at) => {
      const d = new Date(at);
      return d.toLocaleTimeString() + " " + d.toLocaleDateString();
    }, iso);

  await red.locator(".ant-name").click();
  await expect(red).toHaveAttribute("data-open");
  await expect(red).toContainText(
    `suggested by an anonymous user at ${await shown("2026-01-01T00:00:00Z")}`,
  );
  await expect(red).toContainText(
    `released at ${await shown("2026-02-01T00:00:00Z")} in discovery #1`,
  );
  await expect(red).toContainText("login for more!");

  const someones = ant(page, "red ant 1");
  await someones.locator(".ant-name").click();
  await expect(someones).toContainText("suggested by @someone at");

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
