"use client";

import { BROWSER_URL } from "@/api/zookeeper";
import { refresh } from "@/server/actions";
import { useState } from "react";

/** Retries one failed node of the new engine, by node id. */
export function RetryNodeButton({ nodeId }: { nodeId: string }) {
  const [status, setStatus] = useState<"idle" | "retrying" | "error">("idle");

  return (
    <button
      className="border rounded px-1 bg-gray-100"
      disabled={status === "retrying"}
      onClick={async () => {
        setStatus("retrying");
        const res = await fetch(`${BROWSER_URL}/deployment/retry`, {
          method: "POST",
          headers: { "Content-Type": "application/json" },
          body: JSON.stringify({ nodeId }),
        });
        setStatus(res.ok ? "idle" : "error");
        await refresh();
      }}
    >
      {status === "retrying"
        ? "retrying..."
        : status === "error"
          ? "retry failed, again?"
          : "retry?"}
    </button>
  );
}
