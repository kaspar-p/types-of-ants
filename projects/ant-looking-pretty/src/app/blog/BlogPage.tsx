import Link from "next/link";
import { PropsWithChildren } from "react";
import { Strong, Text } from "@/components/Text";

export type BlogPageProps = {
  title: string;
  formattedDate: string;
  href: string;
};

export function BlogPage(props: PropsWithChildren<BlogPageProps>) {
  return (
    <div className="flex flex-row justify-evenly">
      <div></div>
      <div className="w-2xl">
        <div>
          <Text size="2xl">
            <Strong>{props.title}</Strong>
          </Text>
        </div>
        <div>
          <Text>posted {props.formattedDate}</Text>
        </div>
        <Link href={"/blog"}>
          <Text>back to /blog</Text>
        </Link>

        <div className="pt-4">{props.children}</div>
      </div>
      <div></div>
    </div>
  );
}
