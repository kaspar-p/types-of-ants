import { readdirSync } from "node:fs";
import { join, relative, sep } from "node:path";

/**
 * Every page the site has, from src/app, but those with a part of the path in brackets, and the
 * 404 a path no page has gets.
 */
/** A path no page has, like /ping, which people try. */
export const NOWHERE = "/no-ants-live-here/";

const APP = join(__dirname, "../../src/app");
export const PAGES = readdirSync(APP, { recursive: true, encoding: "utf8" })
  .filter((f) => f.endsWith(`${sep}page.tsx`) || f === "page.tsx")
  .map((f) =>
    relative(APP, join(APP, f, ".."))
      .split(sep)
      .join("/"),
  )
  .filter((dir) => !dir.includes("["))
  .map((dir) => (dir ? `/${dir}/` : "/"))
  .concat(NOWHERE);
