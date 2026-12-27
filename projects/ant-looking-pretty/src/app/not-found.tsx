import { Text } from "@/components/Text";

/** What a path no page has shows, in place of Next's own 404, laid out like the contact page. */
export default function NotFound() {
  return (
    <div className="h-full flex flex-col items-center justify-center">
      <div>
        <Text>404: this page does not exist</Text>
      </div>
    </div>
  );
}
