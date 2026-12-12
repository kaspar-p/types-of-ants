import { Agent, setGlobalDispatcher } from "undici";

/**
 * How long the server's fetch keeps an idle connection open. fetch's own 4s is shorter than the
 * gap between most visitors' pages, so nearly every call to ant-on-the-web paid for a new
 * connection, ~30ms on prod. ant-on-the-web (axum) never closes an idle one itself.
 */
const KEEP_ALIVE_MS = 60_000;

/** Keeps the server's connections, to ant-on-the-web and Consul, open between pages. */
export function keepConnectionsAlive() {
  setGlobalDispatcher(
    new Agent({
      keepAliveTimeout: KEEP_ALIVE_MS,
      keepAliveMaxTimeout: KEEP_ALIVE_MS,
    }),
  );
}
