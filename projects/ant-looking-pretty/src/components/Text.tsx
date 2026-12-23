import { PropsWithChildren } from "react";

/**
 * The only components text is written in, see CLAUDE.md. The linter refuses text anywhere
 * else, and text sizes, weights and colors as classes anywhere but here.
 */

/** The four colors text may be, defined in globals.css. */
const COLORS = {
  primary: "text-primary",
  good: "text-good",
  bad: "text-bad",
  info: "text-info",
} as const;

export type TextColor = keyof typeof COLORS;

/** The sizes text has besides the body's, each one the site already had somewhere. */
const SIZES = {
  small: "text-[smaller]",
  xl: "text-xl",
  "2xl": "text-2xl",
} as const;

export type TextSize = keyof typeof SIZES;

/** Without a color, text is its surroundings': primary, or the browser's own in a link. */
type TextProps = PropsWithChildren<{ color?: TextColor }>;

function classes(...names: (string | undefined)[]) {
  return names.filter(Boolean).join(" ") || undefined;
}

/** Headings place themselves with spacing and alignment classes, never typography's. */
type HeadingProps = PropsWithChildren<{ className?: string }>;

export function Text(props: TextProps & { size?: TextSize }) {
  return (
    <span
      className={classes(
        props.color && COLORS[props.color],
        props.size && SIZES[props.size],
      )}
    >
      {props.children}
    </span>
  );
}

export function SmallText(props: TextProps) {
  return (
    <span
      className={classes(
        "text-xs font-mono",
        props.color && COLORS[props.color],
      )}
    >
      {props.children}
    </span>
  );
}

/** The site's name, once, in the header. */
export function SiteTitle(props: HeadingProps) {
  return <h1 className={props.className}>{props.children}</h1>;
}

/** What a page or a form is. */
export function Title(props: HeadingProps) {
  return <h2 className={props.className}>{props.children}</h2>;
}

/** A section within a page. */
export function Heading(props: HeadingProps) {
  return <h3 className={props.className}>{props.children}</h3>;
}

/** A choice in a select, which holds only plain text, so no Text inside. */
export function Option(props: PropsWithChildren<{ value: string }>) {
  return <option value={props.value}>{props.children}</option>;
}

/** Bold, within Text. */
export function Strong(props: PropsWithChildren) {
  return <strong>{props.children}</strong>;
}

/** An identifier to copy, like a user's id, within Text. */
export function Code(props: PropsWithChildren) {
  return <code className="bg-slate-200">{props.children}</code>;
}
