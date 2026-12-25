// The site's spacing, in one place so every page keeps the same rhythm. Compact, like
// ant-zookeeper-fe: an expert's UI, as much on screen as reads.

/** A page: its header and sections, top to bottom. */
export const page = "flex flex-col gap-4 p-2";

/** A section: its heading, then what it shows. */
export const section = "flex flex-col gap-2";

/** A section's heading, with a note beside it. */
export const heading = "flex flex-row flex-wrap items-baseline gap-2";

/** A bordered card: its parts, top to bottom. */
export const card = "flex flex-col gap-2 p-3 border rounded-2xl";

/** Items side by side, like labels, chips and buttons. */
export const row = "flex flex-row flex-wrap items-center gap-2";

/** The parts of one name, like a key's folders and a slash between each. */
export const path = "flex flex-row flex-wrap items-center gap-1";

/** A button, or a link that looks like one. */
export const button =
  "border border-black rounded px-1.5 py-0.5 text-sm leading-tight text-black no-underline bg-gray-100 hover:bg-gray-200 cursor-pointer";

/** A button that can't be pressed now. */
export const buttonDisabled =
  "border border-gray-300 rounded px-1.5 py-0.5 text-sm leading-tight text-gray-400 no-underline";

/** A boxed value, like a size or a strategy. */
export const value = "border rounded-md px-1 py-0.5";

/** A table's grid: its columns' gaps and its edges. */
export const table = "gap-x-4 px-2";

/** A table's header row. */
export const tableHeader = "min-h-7 py-0.5 font-bold";

/** A table's row below its header. */
export const tableRow = "min-h-7 py-0.5 border-t border-gray-200";
