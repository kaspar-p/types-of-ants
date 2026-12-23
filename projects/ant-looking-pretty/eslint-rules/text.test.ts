import assert from "node:assert/strict";
import { join } from "node:path";
import { test } from "node:test";

import { ESLint } from "eslint";

/** The project's own lint config, against files written to break it and to keep it. */
async function lint(fixture: string) {
  const eslint = new ESLint({
    cwd: join(import.meta.dirname, ".."),
    ignore: false,
  });
  const [result] = await eslint.lintFiles([
    join(import.meta.dirname, "fixtures", fixture),
  ]);
  return result.messages.map((m) => `${m.line} ${m.ruleId}`);
}

test("text outside the text components, text styled by classes, and text joined by separators are refused", async () => {
  assert.deepEqual(await lint("refused.tsx"), [
    "7 text/no-text-outside-text",
    "8 text/no-text-outside-text",
    "9 text/no-text-outside-text",
    "10 text/no-text-outside-text",
    "11 text/no-text-outside-text",
    "12 better-tailwindcss/no-restricted-classes",
    "12 text/no-text-outside-text",
    "13 better-tailwindcss/no-restricted-classes",
    "13 text/no-text-outside-text",
    "14 better-tailwindcss/no-restricted-classes",
    "14 text/no-text-outside-text",
    "15 no-restricted-syntax",
    "15 text/no-text-outside-text",
    "16 text/no-text-outside-text",
    "18 no-restricted-syntax",
    "18 no-restricted-syntax",
    "18 no-restricted-syntax",
    "20 no-restricted-syntax",
    "20 text/no-text-outside-text",
    "21 no-restricted-syntax",
    "23 no-restricted-syntax",
    "27 no-restricted-syntax",
  ]);
});

test("text in the text components, links and bold in it, and placing classes, joined or not, are allowed", async () => {
  assert.deepEqual(await lint("allowed.tsx"), []);
});
