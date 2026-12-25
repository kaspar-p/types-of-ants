import Link from "next/link";
import * as styles from "./styles";

/**
 * Pages only go forward, by the listing's next token: "first" starts again. `href` makes a link to
 * the page with that token, or the first without one.
 */
export function Pager({
  isFirst,
  nextToken,
  href,
  noun,
}: {
  isFirst: boolean;
  nextToken: string | null;
  href: (nextToken: string | undefined) => string;
  noun: string;
}) {
  if (isFirst && !nextToken) return null;

  return (
    <div className={styles.row}>
      {isFirst ? (
        <span className={styles.buttonDisabled}>first</span>
      ) : (
        <Link href={href(undefined)} className={styles.button}>
          first
        </Link>
      )}
      {nextToken ? (
        <Link href={href(nextToken)} className={styles.button}>
          next 100 {noun}
        </Link>
      ) : (
        <span className={styles.buttonDisabled}>last page</span>
      )}
    </div>
  );
}
