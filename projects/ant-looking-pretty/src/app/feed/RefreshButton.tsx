"use client";

import { webAction } from "@/server/posts";
import { useRouter } from "next/navigation";
import { Text } from "@/components/Text";

/** Renders the feed again on the server, without an action a deploy would rename. */
export function RefreshButton() {
  const { refresh } = useRouter();
  return (
    <button
      id="feed-refresh"
      onClick={() => {
        webAction({
          action: "click",
          targetType: "button",
          target: "feed-refresh",
        });
        refresh();
      }}
    >
      <Text>refresh</Text>
    </button>
  );
}
