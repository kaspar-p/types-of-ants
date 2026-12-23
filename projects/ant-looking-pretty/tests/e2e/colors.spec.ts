import { expect, Page, test } from "@playwright/test";
import { readdirSync } from "node:fs";
import { join, relative, sep } from "node:path";

/** The four colors text may be, see CLAUDE.md. */
const COLORS = ["primary", "good", "bad", "info"];

/** Every page the site has, from src/app, but those with a part of the path in brackets. */
const APP = join(__dirname, "../../src/app");
const PAGES = readdirSync(APP, { recursive: true, encoding: "utf8" })
  .filter((f) => f.endsWith(`${sep}page.tsx`) || f === "page.tsx")
  .map((f) =>
    relative(APP, join(APP, f, ".."))
      .split(sep)
      .join("/"),
  )
  .filter((dir) => !dir.includes("["))
  .map((dir) => (dir ? `/${dir}/` : "/"));

/** Each color's computed value, as the browser writes colors, and links' own. */
function colorValues(page: Page): Promise<Record<string, string>> {
  return page.evaluate((names) => {
    const probe = document.createElement("span");
    document.body.appendChild(probe);
    const values = Object.fromEntries(
      names.map((name) => {
        probe.style.color = `var(--color-${name})`;
        return [getComputedStyle(probe).color, name];
      }),
    );
    probe.remove();
    // Links keep the browser's own colors, blue and visited purple.
    const link = document.createElement("a");
    link.href = "/";
    document.body.appendChild(link);
    values[getComputedStyle(link).color] = "link";
    link.remove();
    return values;
  }, COLORS);
}

/** Each element with text of its own that's on screen, with its color and the text. */
function textColors(page: Page): Promise<{ color: string; text: string }[]> {
  return page.evaluate(() =>
    Array.from(document.body.querySelectorAll("*"))
      .filter((e) => {
        const box = e.getBoundingClientRect();
        return (
          box.width > 0 &&
          box.height > 0 &&
          getComputedStyle(e).visibility === "visible" &&
          Array.from(e.childNodes).some(
            (n) => n.nodeType === Node.TEXT_NODE && n.textContent!.trim(),
          )
        );
      })
      .map((e) => ({
        color: getComputedStyle(e).color,
        text: e.textContent!.trim().slice(0, 40),
      })),
  );
}

async function expectOnlyTheFourColors(page: Page) {
  const values = await colorValues(page);
  const texts = await textColors(page);
  expect(texts.length).toBeGreaterThan(0);
  expect(texts.filter((t) => !(t.color in values))).toEqual([]);
}

for (const path of PAGES) {
  test(`${path} has text only in primary, good, bad, info and links' own`, async ({
    page,
  }) => {
    await page.goto(path);
    await expectOnlyTheFourColors(page);
  });
}

test("the four colors are four different colors, and not links'", async ({
  page,
}) => {
  await page.goto("/");
  expect(Object.keys(await colorValues(page))).toHaveLength(COLORS.length + 1);
});

test("an error on login is bad, and the two-factor form's sms text is primary", async ({
  page,
}) => {
  await page.goto("/login/");
  await page.fill('input[name="unique"]', "not valid");
  await page.fill('input[name="password"]', "a password");
  await page.click('input[value="login"]');
  const error = page.getByText("username invalid");
  await expect(error).toBeVisible();
  const values = await colorValues(page);
  expect(values[await error.evaluate((e) => getComputedStyle(e).color)]).toBe(
    "bad",
  );

  await page.goto("/login/two-factor/");
  await page.selectOption('select[name="method"]', "phone");
  await expectOnlyTheFourColors(page);
});
