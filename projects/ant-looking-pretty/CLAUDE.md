# ant-looking-pretty

## Text

Every piece of text on the site is written in one of the components in
`src/components/Text.tsx`, and nowhere else:

- `Text` for all text, inline, so it sits in paragraphs, buttons and links. Its
  `size` prop is one of the sizes the site already has: `small`, `xl` or `2xl`.
- `SmallText` for the version number in the header.
- `SiteTitle` for the site's name, `Title` for what a page or form is, and
  `Heading` for a section within a page.
- `Strong` for bold and `Code` for an identifier, inside `Text`.
- `Option` for a choice in a select, which can hold only plain text.

Text is one of four colors, set with `Text`'s and `SmallText`'s `color` prop,
and defined in `src/app/globals.css`:

- `primary`, black, all text that isn't one of the below. Text without a color
  is primary.
- `good`, green, something worked.
- `bad`, red, something went wrong.
- `info`, blue, something is loading.

Links keep the browser's own colors, blue and visited purple: text without a
color inside a link is the link's.

Wrap text in an element for layout (`<p><Text>...</Text></p>`), never style it
there. When text needs a look none of the components has, add a component to
`Text.tsx` rather than styling it in place.

Never join several things into one run of text, by `.join(", ")` or by a
separator like `|` or `·` between them. Each thing is its own element, and
layout spaces them, like a flex row or column with a `gap`: the links under the
two-factor form's disclosure, or each email on the profile.

`npm run lint` enforces this, and `make` runs it before building:

- `text/no-text-outside-text` (`eslint-rules/text.mjs`) refuses text outside the
  components, written out or rendered from a string or number value.
- `better-tailwindcss/no-restricted-classes` refuses classes that style text,
  like `text-xl`, `text-red-600` or `font-mono`, outside `Text.tsx`. Alignment,
  like `text-center`, is layout and stays allowed.
- `no-restricted-syntax` refuses tags that style text, like `<h3>`, `<small>` or
  `<strong>`, and inline `color` and font styles, outside `Text.tsx`. It also
  refuses `.join(...)` rendered as text, and a `|`, `·` or `•` standing alone
  between things.

`tests/e2e/colors.spec.ts` checks every page in the browser: each piece of text
on screen is one of the four colors, or a link's.

Changing these components changes what every page looks like. Keep what can be
seen the same unless the change is asked for.
