import Link from "next/link";
import { ReactNode } from "react";
import {
  Code,
  Heading,
  SmallText,
  Strong,
  Text,
  Title,
} from "@/components/Text";

export function Allowed(props: { msg: string; children: ReactNode }) {
  return (
    <div className="m-1 flex text-center">
      <Title>a title</Title>
      <Heading className="m-0">a heading</Heading>
      <p>
        <Text>
          text with <Link href="/">a link</Link>, <Strong>bold</Strong> and{" "}
          <Code>code</Code> in it
        </Text>
      </p>
      <Text color="bad">{props.msg}</Text>
      <SmallText>{`v1.${props.msg}`}</SmallText>
      <div>{props.children}</div>
      <div>{props.msg ? <Text>{props.msg}</Text> : null}</div>
      <div className={["m-1", "p-1"].join(" ")} />
    </div>
  );
}
