import { Agent, request } from "node:http";
import { TRANSPORT, type Transport } from "./backend";

/**
 * How long an idle connection to ant-on-the-web stays open. A shorter one than the gap between
 * most visitors' pages has nearly every call pay for a new connection, ~30ms on prod.
 * ant-on-the-web (axum) never closes an idle one itself.
 */
const KEEP_ALIVE_MS = 60_000;

const agent = new Agent({ keepAlive: true, timeout: KEEP_ALIVE_MS });

/**
 * Calls ant-on-the-web over node:http. fetch (undici) parsed its answers in WebAssembly, copied
 * them through web streams and Next.js teed each body to dedupe it: ~50ms of CPU of a home page
 * on the hosts, for an answer node:http's native parser reads in one go.
 */
const send: Transport = (url, init) =>
  new Promise((resolve, reject) => {
    const req = request(
      url,
      {
        agent,
        method: init.method ?? "GET",
        headers: init.headers as Record<string, string>,
      },
      (res) => {
        const chunks: Buffer[] = [];
        res.on("data", (chunk: Buffer) => chunks.push(chunk));
        res.on("error", reject);
        res.on("end", () => {
          // Decoded once, natively: a Response would decode it again with TextDecoder.
          const text = Buffer.concat(chunks).toString("utf8");
          const status = res.statusCode ?? 0;
          resolve({
            ok: status >= 200 && status < 300,
            status,
            text: async () => text,
            json: async () => JSON.parse(text),
          });
        });
      },
    );
    req.on("error", reject);
    req.end(init.body as string | undefined);
  });

/** Has backend.ts call ant-on-the-web over node:http, keeping its connections open. */
export function callBackendOverHttp() {
  (globalThis as { [TRANSPORT]?: Transport })[TRANSPORT] = send;
}
