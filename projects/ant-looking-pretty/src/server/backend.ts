import { log } from "./log";

/** Where the server's telemetry waits for backend calls, see telemetry.ts. */
export const TELEMETRY = Symbol.for("ant-looking-pretty.telemetry");

export interface BackendRecorder {
  recordBackend(
    method: string,
    path: string,
    status: string,
    seconds: number,
  ): void;
}

function recorder(): BackendRecorder | undefined {
  return (globalThis as { [TELEMETRY]?: BackendRecorder })[TELEMETRY];
}

/**
 * fetch to ant-on-the-web. On the server each call is timed by its path and logged, the browser's
 * calls go through the gateway and are counted there.
 */
export async function backendFetch(
  url: URL,
  init: RequestInit,
): Promise<Response> {
  const telemetry = recorder();
  if (telemetry === undefined) return await fetch(url, init);

  const method = init.method ?? "GET";
  const start = performance.now();
  let status = "error";
  try {
    const res = await fetch(url, init);
    status = String(res.status);
    return res;
  } finally {
    const millis = performance.now() - start;
    telemetry.recordBackend(method, url.pathname, status, millis / 1000);
    log.info(
      "ant_looking_pretty::backend",
      `${method} ${url} status=${status} latency=${Math.round(millis)} ms`,
    );
  }
}
