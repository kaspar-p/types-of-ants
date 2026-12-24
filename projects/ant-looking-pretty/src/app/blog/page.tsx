import Link from "next/link";
import { Strong, Text } from "@/components/Text";

export default function Blog() {
  return (
    <div className="flex flex-row justify-evenly">
      <div></div>
      <div className="w-2xl text-left">
        <div>
          <Text size="2xl">
            <Strong>ants on a blog</Strong>
          </Text>
        </div>
        <BlogListEntry
          title="typesofants.org moves to nyc"
          href="/blog/2026/03/12/typesofants.org2nyc"
          formattedDate={"Feb 28 2026 - Mar 12 2026"}
        />
      </div>
      <div></div>
    </div>
  );
}

type BlogListEntryProps = {
  title: string;
  href: string;
  formattedDate: string;
};

function BlogListEntry(props: BlogListEntryProps) {
  return (
    <div>
      <div className="pl-6 flex flex-row flex-wrap gap-x-3">
        <Link href={props.href}>
          <div>
            <Text size="xl">{props.title}</Text>
          </div>
        </Link>
        <div className="place-self-center">
          <Text>{props.formattedDate}</Text>
        </div>
      </div>
    </div>
  );
}
