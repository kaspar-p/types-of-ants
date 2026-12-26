import { Text } from "@/components/Text";

/** A link that runs `onClick` in place of going anywhere. */
export function ActionLink(props: { label: string; onClick: () => void }) {
  return (
    <a
      // Never followed, so never visited, and blue like any link. React refuses a javascript: URL.
      href="#"
      // As wide as its text: in a column, it would stretch across it, and clicks beside it count.
      className="w-fit"
      onClick={(e) => {
        e.preventDefault();
        props.onClick();
      }}
    >
      <Text>{props.label}</Text>
    </a>
  );
}
