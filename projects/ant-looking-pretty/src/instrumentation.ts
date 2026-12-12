/** Next.js calls this once as the server starts, before it answers anything. */
export async function register() {
  // Only the Node.js server has metrics, the edge runtime has no node:http.
  if (process.env.NEXT_RUNTIME === "nodejs") {
    const { startTelemetry } = await import("./server/telemetry");
    startTelemetry();
  }
}
