import Link from "next/link";
import { Text } from "@/components/Text";

export function Refused(props: { msg: string; count: number; list: string[] }) {
  return (
    <div>
      <p>raw text in a paragraph</p>
      <div>{props.msg}</div>
      <span>{props.count}</span>
      <Link href="/">raw text in a link</Link>
      <div>{"a string in braces"}</div>
      <div className="m-1 text-xl">sized</div>
      <div className="md:font-bold">bold</div>
      <div className="text-red-600">red</div>
      <div style={{ color: "gray" }}>gray</div>
      <div>{`v1.${props.count}`}</div>
      <Text>
        <small>small</small> <strong>bold</strong> <code>id</code>
      </Text>
      <h3>a heading</h3>
      <Text>{props.list.join(", ")}</Text>
      <Text>
        <Link href="/a">a</Link> | <Link href="/b">b</Link>
      </Text>
      <Text>
        <Link href="/a">a</Link>
        {" · "}
        <Link href="/b">b</Link>
      </Text>
    </div>
  );
}
