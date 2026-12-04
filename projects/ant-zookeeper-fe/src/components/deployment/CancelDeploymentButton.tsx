"use client";

import { BROWSER_URL } from "@/api/zookeeper";
import { refresh } from "@/server/actions";
import { useState } from "react";

/** Cancels a deployment that hasn't ended: its steps that didn't run never will. */
export function CancelDeploymentButton({
  deploymentId,
}: {
  deploymentId: string;
}) {
  const [status, setStatus] = useState<"idle" | "cancelling" | "error">("idle");

  return (
    <button
      className="border rounded px-1 bg-gray-100"
      disabled={status === "cancelling"}
      onClick={async () => {
        if (!confirm(`Cancel ${deploymentId}? Steps that didn't run won't.`)) {
          return;
        }
        setStatus("cancelling");
        const res = await fetch(
          `${BROWSER_URL}/deployment/deployment/${deploymentId}/cancel`,
          { method: "POST" },
        );
        setStatus(res.ok ? "idle" : "error");
        await refresh();
      }}
    >
      {status === "cancelling"
        ? "cancelling..."
        : status === "error"
          ? "cancel failed, again?"
          : "cancel"}
    </button>
  );
}
