import type { Instrumentation } from "next";

/** Next.js calls this once as the server starts, before it answers anything. */
export async function register() {
  // Only the Node.js server has metrics, the edge runtime has no node:http.
  if (process.env.NEXT_RUNTIME === "nodejs") {
    const { startTelemetry } = await import("./server/telemetry");
    startTelemetry();
    const { keepConnectionsAlive } = await import("./server/connections");
    keepConnectionsAlive();
  }
}

/** Next.js calls this with every error it hits while answering, rendering or not. */
export const onRequestError: Instrumentation.onRequestError = async (
  err,
  request,
  context,
) => {
  if (process.env.NEXT_RUNTIME === "nodejs") {
    const { telemetry } = await import("./server/telemetry");
    telemetry().recordRenderError(err, request, context);
  }
};
