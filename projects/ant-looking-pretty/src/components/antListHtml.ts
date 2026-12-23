/** What the ant list knows about each ant, see AntColumns. */
export type ListedAnt = {
  antId: string;
  name: string;
  by: string;
  createdAt: string;
  releasedAt: string;
  release: number;
  favoritedAt: number | null;
};

/**
 * How many columns each screen width shows, see globals.css: one up to 768px, two up to 992px,
 * three up to 1200px, five beyond.
 */
const COLUMNS = [1, 2, 3, 5];

/**
 * The classes of the ants that start a column, for each width: the list cuts its ants into
 * columns where it always has, every length / columns ants, and CSS breaks a column before each.
 */
function columnStarts(count: number): Map<number, string[]> {
  const starts = new Map<number, string[]>();
  for (const columns of COLUMNS) {
    for (let c = 1; c < columns; c++) {
      const index = Math.trunc((c * count) / columns);
      starts.set(index, [
        ...(starts.get(index) ?? []),
        `ant-starts-${columns}`,
      ]);
    }
  }
  return starts;
}

function escape(text: string): string {
  return text
    .replaceAll("&", "&amp;")
    .replaceAll("<", "&lt;")
    .replaceAll(">", "&gt;")
    .replaceAll('"', "&quot;");
}

/** Lucide's info and heart icons, drawn once and used by every ant. Styled in globals.css. */
const ICONS =
  '<svg width="0" height="0" style="position:absolute" aria-hidden="true"><defs>' +
  '<g id="ant-info"><circle cx="12" cy="12" r="10"></circle><path d="M12 16v-4"></path><path d="M12 8h.01"></path></g>' +
  '<g id="ant-heart"><path d="M2 9.5a5.5 5.5 0 0 1 9.591-3.676.56.56 0 0 0 .818 0A5.49 5.49 0 0 1 22 9.5c0 2.29-1.5 4-3 5.5l-5.492 5.313a2 2 0 0 1-3 .019L5 15c-1.5-1.5-3-3.2-3-5.5"></path></g>' +
  "</defs></svg>";

function antHtml(
  ant: ListedAnt,
  index: number,
  canLike: boolean,
  starts: string[],
): string {
  const heart = canLike
    ? `<svg class="ant-icon ant-heart" viewBox="0 0 24 24" data-heart="${index}"${ant.favoritedAt ? " data-liked" : ""}><use href="#ant-heart"></use></svg>`
    : "";
  return (
    `<div class="${["ant", ...starts].join(" ")}" data-ant="${index}"><div class="ant-row"><div class="ant-name">${escape(ant.name)}</div>` +
    `<div class="ant-icons"><svg class="ant-icon ant-info" viewBox="0 0 24 24"><use href="#ant-info"></use></svg>${heart}</div></div></div>`
  );
}

/**
 * The list's HTML: every ant once, in CSS columns as many as the screen's width has, each column
 * starting where it always has, so it lays out right without JavaScript. Built the same on the
 * server and in the browser, from the ants alone, so it's never sent twice.
 */
export function antListHtml(ants: ListedAnt[], canLike: boolean): string {
  const starts = columnStarts(ants.length);
  // Last, so the list shows once all of it has arrived, see .ant-list in globals.css.
  return (
    ICONS +
    '<div class="ant-columns">' +
    ants
      .map((ant, i) => antHtml(ant, i, canLike, starts.get(i) ?? []))
      .join("") +
    "</div>" +
    '<div class="ant-list-end"></div>'
  );
}
