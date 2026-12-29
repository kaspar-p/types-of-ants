import { Agent, request, type IncomingMessage } from "node:http";
import { request as requestTls } from "node:https";
import { identityAgent } from "ant-library-nodejs/tls";
import { TRANSPORT, type Transport } from "./backend";

/**
 * How long an idle connection to ant-on-the-web stays open. A shorter one than the gap between
 * most visitors' pages has nearly every call pay for a new connection, ~30ms on prod.
 * ant-on-the-web (axum) never closes an idle one itself. identityAgent keeps its own as long.
 */
const KEEP_ALIVE_MS = 60_000;

const agent = new Agent({ keepAlive: true, timeout: KEEP_ALIVE_MS });

/**
 * Calls ant-on-the-web over node:http, or node:https as this process's identity to an instance
 * serving mutual TLS (lib.ts). fetch (undici) parsed its answers in WebAssembly, copied them
 * through web streams and Next.js teed each body to dedupe it: ~50ms of CPU of a home page on the
 * hosts, for an answer node:http's native parser reads in one go.
 */
const send: Transport = (url, init) =>
  new Promise((resolve, reject) => {
    const options = {
      method: init.method ?? "GET",
      headers: init.headers as Record<string, string>,
    };
    const answer = (res: IncomingMessage) => {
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
    };
    const req =
      url.protocol === "https:"
        ? requestTls(
            url,
            {
              ...options,
              agent: identityAgent(),
              // The name its certificate must carry, since an address can lie: discovery finds
              // only instances registered in this process's environment.
              servername: `service.ant-on-the-web.${process.env.TYPESOFANTS_ENV}`,
            },
            answer,
          )
        : request(url, { ...options, agent }, answer);
    req.on("error", reject);
    req.end(init.body as string | undefined);
  });

/** Has backend.ts call ant-on-the-web over node:http, keeping its connections open. */
export function callBackendOverHttp() {
  (globalThis as { [TRANSPORT]?: Transport })[TRANSPORT] = send;
}
