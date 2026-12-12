"use client";

import { webAction } from "@/server/posts";
import { useRouter } from "next/navigation";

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
      refresh
    </button>
  );
}
