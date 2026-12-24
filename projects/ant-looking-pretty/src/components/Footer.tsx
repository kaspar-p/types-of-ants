import Link from "next/link";
import { Text } from "./Text";

export default function Footer() {
  return (
    <div className="bg-slate-100">
      <div className="m-1 p-1 flex flex-row flex-wrap justify-between gap-x-4 gap-y-1">
        <div className="flex flex-row flex-wrap justify-evenly gap-x-4 gap-y-1">
          <Text>typesofants.org since 2022</Text>
          <Link href="/contact">
            <Text>contact</Text>
          </Link>
        </div>
        <div className="flex flex-row flex-wrap justify-evenly gap-x-4 gap-y-1">
          <Link key={1} href="/terms/terms-of-service">
            <Text>terms of service</Text>
          </Link>
          <Link key={2} href="/terms/privacy-policy">
            <Text>privacy policy</Text>
          </Link>
        </div>
      </div>
    </div>
  );
}
