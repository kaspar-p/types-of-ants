import { expect, Page, test } from "@playwright/test";
import { PAGES } from "./pages";

/**
 * Screens people open the site on, from the smallest phone in use, the iPhone SE, through a
 * tablet both ways up, to a laptop.
 */
const SCREENS = [
  { name: "iPhone SE", width: 375, height: 667 },
  { name: "iPhone", width: 393, height: 852 },
  { name: "iPad mini", width: 768, height: 1024 },
  { name: "iPad on its side", width: 1024, height: 768 },
  { name: "laptop", width: 1280, height: 800 },
];

async function logIn(page: Page) {
  await page.context().addCookies([
    {
      name: "typesofants_auth",
      value: "a-token",
      url: "http://127.0.0.1:3299",
    },
  ]);
}

/** How far the page reaches past the right edge of the screen, in pixels. */
function overflow(page: Page): Promise<number> {
  return page.evaluate(
    () =>
      document.documentElement.scrollWidth -
      document.documentElement.clientWidth,
  );
}

/**
 * Each button or link on screen whose text breaks onto a second line, like "terms of service"
 * with "service" under "terms": a control reads as one thing, so it wraps whole or not at all. A
 * link within a sentence, text beside it in its parent, is part of the sentence and wraps with it.
 */
function brokenControls(page: Page): Promise<string[]> {
  return page.evaluate(() =>
    Array.from(document.querySelectorAll("button, a"))
      .filter(
        (e) =>
          !Array.from(e.parentElement!.childNodes).some(
            (n) => n.nodeType === Node.TEXT_NODE && n.textContent!.trim(),
          ),
      )
      .filter((e) => {
        // The lines its text sits on, from the text alone: a button in a link is a box of its
        // own, on no line of the text's.
        const lines = new Set<number>();
        const walker = document.createTreeWalker(e, NodeFilter.SHOW_TEXT);
        for (let n = walker.nextNode(); n; n = walker.nextNode()) {
          const range = document.createRange();
          range.selectNodeContents(n);
          for (const r of Array.from(range.getClientRects())) {
            if (r.width > 0 && r.height > 0) lines.add(Math.round(r.bottom));
          }
        }
        return lines.size > 1;
      })
      .map((e) => e.textContent!.trim()),
  );
}

/**
 * Each link on screen that can be clicked past what it shows, like "add?" stretched across its
 * column: a click in the blank to its right shouldn't add anything. What a link shows is its
 * text, and the boxes of what it holds that can be seen, like a button or an icon.
 */
function oversizedLinks(page: Page): Promise<string[]> {
  return page.evaluate(() =>
    Array.from(document.querySelectorAll("a"))
      .filter((link) => {
        const box = link.getBoundingClientRect();
        if (box.width === 0 || box.height === 0) return false;

        const shown: DOMRect[] = [];
        const walker = document.createTreeWalker(link, NodeFilter.SHOW_TEXT);
        for (let n = walker.nextNode(); n; n = walker.nextNode()) {
          const range = document.createRange();
          range.selectNodeContents(n);
          shown.push(...Array.from(range.getClientRects()));
        }
        link
          .querySelectorAll("button, img, svg, input")
          .forEach((e) => shown.push(e.getBoundingClientRect()));
        const seen = shown.filter((r) => r.width > 0 && r.height > 0);
        if (seen.length === 0) return false;

        const left = Math.min(...seen.map((r) => r.left));
        const right = Math.max(...seen.map((r) => r.right));
        const top = Math.min(...seen.map((r) => r.top));
        const bottom = Math.max(...seen.map((r) => r.bottom));
        // A line of text is a few pixels taller than its glyphs; anything past that is blank.
        return box.width > right - left + 2 || box.height > bottom - top + 8;
      })
      .map((link) => link.textContent!.trim()),
  );
}

for (const screen of SCREENS) {
  test.describe(`on ${screen.name}`, () => {
    test.use({ viewport: { width: screen.width, height: screen.height } });

    for (const loggedIn of [false, true]) {
      for (const path of PAGES) {
        test(`${path} fits the screen${loggedIn ? ", logged in" : ""}`, async ({
          page,
        }) => {
          if (loggedIn) await logIn(page);
          await page.goto(path);

          expect(await overflow(page)).toBe(0);
          expect(await brokenControls(page)).toEqual([]);
          expect(await oversizedLinks(page)).toEqual([]);
        });
      }
    }

    /**
     * An address, a phone number or the id broken over two lines reads as two things. Its
     * address is as long as real ones, with hyphens a browser may break it at.
     */
    test("the profile's contacts each sit on one line", async ({ page }) => {
      const long = `a-long-address-${screen.width}.on-a-phone@example.com`;
      await logIn(page);
      await page.goto("/profile/");
      await page.getByRole("link", { name: "add?" }).first().click();
      await page.fill('input[name="contact"]', long);
      await page.click('input[value="send one-time code"]');
      await expect(page.getByText("sent!")).toBeVisible();

      const line = await page
        .getByText("created:", { exact: true })
        .boundingBox();
      for (const contact of [long, "+1 (555) 555-0123"]) {
        const text = page.getByText(contact, { exact: true }).first();
        expect((await text.boundingBox())!.height).toBe(line!.height);
      }
      expect(await overflow(page)).toBe(0);
    });

    /**
     * A form's button spans its fields: on a laptop the label and input beside each other, on a
     * phone the input alone, which then spans the form.
     */
    test("the login button is as wide as the fields above it", async ({
      page,
    }) => {
      await page.goto("/login/");
      const login = page.locator("form").first();
      const label = await login.getByText("your password:").boundingBox();
      const input = await login.locator('input[name="password"]').boundingBox();
      const button = await login.locator('input[value="login"]').boundingBox();

      const fieldsLeft = Math.min(label!.x, input!.x);
      const fieldsRight = input!.x + input!.width;
      expect(button!.x + button!.width).toBeCloseTo(fieldsRight, 0);
      expect(button!.x).toBeLessThanOrEqual(fieldsLeft + 4);
    });

    for (const [add, box] of [
      ["add?", "add an email"],
      ["change password?", "enter new password"],
      ["change?", "change username"],
    ]) {
      test(`the profile's ${box} box fits the screen`, async ({ page }) => {
        await logIn(page);
        await page.goto("/profile/");

        await page.getByText(add, { exact: true }).first().click();
        await expect(page.getByText(box)).toBeVisible();

        expect(await overflow(page)).toBe(0);
        expect(await brokenControls(page)).toEqual([]);
        expect(await oversizedLinks(page)).toEqual([]);
      });
    }
  });
}
