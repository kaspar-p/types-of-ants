import { defineConfig, globalIgnores } from "eslint/config";
import nextVitals from "eslint-config-next/core-web-vitals";
import nextTs from "eslint-config-next/typescript";
import betterTailwindcss from "eslint-plugin-better-tailwindcss";
import text from "./eslint-rules/text.mjs";

/**
 * Classes that style text: its size, weight, font, color and the like. Alignment and wrapping
 * place text, so those stay. Only src/components/Text.tsx styles text, see CLAUDE.md.
 */
const TEXT_STYLE_CLASS =
  "^(.*:)?(text-(?!(left|center|right|justify|start|end|wrap|nowrap)$).*|font-.*|italic|underline|uppercase|lowercase|capitalize|tracking-.*|leading-.*)$";

const textStyleMessage =
  "Text is styled only by the components in src/components/Text.tsx, see CLAUDE.md.";

const joinedTextMessage =
  "Give each of several things its own element, spaced by layout, never text joined by a separator, see CLAUDE.md.";

/** A pipe, middle dot or bullet standing alone between things, rather than in a sentence. */
const SEPARATOR = "(^|\\s)[|\\u00b7\\u2022](\\s|$)";

const eslintConfig = defineConfig([
  ...nextVitals,
  ...nextTs,
  {
    files: ["src/**/*.tsx", "eslint-rules/fixtures/*.tsx"],
    languageOptions: {
      parserOptions: {
        projectService: true,
        tsconfigRootDir: import.meta.dirname,
      },
    },
    plugins: { text, "better-tailwindcss": betterTailwindcss },
    settings: {
      "better-tailwindcss": { entryPoint: "src/app/globals.css" },
    },
    rules: {
      "text/no-text-outside-text": "error",
      "better-tailwindcss/no-restricted-classes": [
        "error",
        {
          restrict: [{ pattern: TEXT_STYLE_CLASS, message: textStyleMessage }],
        },
      ],
      "no-restricted-syntax": [
        "error",
        {
          selector:
            "JSXOpeningElement[name.name=/^(h[1-6]|small|big|b|strong|i|em|u|s|mark|code|kbd|samp|pre|sub|sup|font|option)$/]",
          message: textStyleMessage,
        },
        {
          selector:
            'JSXAttribute[name.name="style"] Property[key.name=/^(color|fontSize|fontWeight|fontStyle|fontFamily)$/]',
          message: textStyleMessage,
        },
        {
          selector:
            ":matches(JSXElement, JSXFragment) > JSXExpressionContainer CallExpression[callee.property.name='join']",
          message: joinedTextMessage,
        },
        {
          selector: `JSXText[value=/${SEPARATOR}/], JSXExpressionContainer > Literal[value=/${SEPARATOR}/]`,
          message: joinedTextMessage,
        },
      ],
    },
  },
  {
    files: ["src/components/Text.tsx"],
    rules: {
      "better-tailwindcss/no-restricted-classes": "off",
      "no-restricted-syntax": "off",
    },
  },
  // Override default ignores of eslint-config-next.
  globalIgnores([
    // Default ignores of eslint-config-next:
    ".next/**",
    "out/**",
    "build/**",
    "next-env.d.ts",
    // Written to break the rules, see eslint-rules/text.test.ts.
    "eslint-rules/fixtures/**",
  ]),
]);

export default eslintConfig;
