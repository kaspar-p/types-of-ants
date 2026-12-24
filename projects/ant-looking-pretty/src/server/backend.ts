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

/** Where the server's own transport to ant-on-the-web waits, see connections.ts. */
export const TRANSPORT = Symbol.for("ant-looking-pretty.transport");

/** What callers read of an answer: fetch's Response has it, and so does connections.ts's. */
export type BackendResponse = Pick<Response, "ok" | "status" | "text" | "json">;

export type Transport = (
  url: URL,
  init: RequestInit,
) => Promise<BackendResponse>;

function transport(): Transport {
  return (globalThis as { [TRANSPORT]?: Transport })[TRANSPORT] ?? fetch;
}

function recorder(): BackendRecorder | undefined {
  return (globalThis as { [TELEMETRY]?: BackendRecorder })[TELEMETRY];
}

/**
 * Calls ant-on-the-web, over node:http on the server (connections.ts) and fetch in the browser.
 * On the server each call is timed by its path, and telemetry.ts logs it split into its parts;
 * the browser's calls go through the gateway and are counted there.
 */
export async function backendFetch(
  url: URL,
  init: RequestInit,
): Promise<BackendResponse> {
  const telemetry = recorder();
  const send = transport();
  if (telemetry === undefined) return await send(url, init);

  const method = init.method ?? "GET";
  const start = performance.now();
  let status = "error";
  try {
    const res = await send(url, init);
    status = String(res.status);
    return res;
  } finally {
    const millis = performance.now() - start;
    telemetry.recordBackend(method, url.pathname, status, millis / 1000);
  }
}
