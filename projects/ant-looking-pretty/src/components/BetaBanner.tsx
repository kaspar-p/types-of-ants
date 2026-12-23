import Link from "next/link";
import { Text } from "./Text";

/** On beta, says so, styled like the footer. Read on the server, where the environment is known. */
export default function BetaBanner() {
  if (process.env.TYPESOFANTS_ENV !== "beta") {
    return null;
  }

  return (
    <div className="bg-slate-100">
      <div className="m-1 p-1 flex flex-row justify-center gap-4">
        <Text>
          this is the beta version of{" "}
          <Link href="https://www.typesofants.org">typesofants.org</Link>. do
          not expect a perfect experience.
        </Text>
      </div>
    </div>
  );
}
