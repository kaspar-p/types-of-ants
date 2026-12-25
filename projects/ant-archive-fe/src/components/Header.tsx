import Link from "next/link";
import { RefreshCounter } from "./RefreshCounter";

/** Every page's top: the site's name, back to the start, and when it last refreshed. */
export function Header() {
  return (
    <header className="flex flex-col gap-2">
      <h1 className="m-0">
        <Link href="/" className="text-black no-underline">
          ant-archive-fe.typesofants.org
        </Link>
      </h1>
      <RefreshCounter />
    </header>
  );
}
