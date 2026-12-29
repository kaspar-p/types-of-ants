// @ts-check
/**
 * Serves a Next.js standalone build, run from its directory in place of the server.js the build
 * writes, which can't ask callers for certificates: through tls.js's createServer, over mutual TLS
 * to the project's tls.callers, or plain HTTP without them. Next.js answers each request as its
 * own server would, through the request handler it gives a custom server. A project's run.sh runs
 * it, and so do its tests of the standalone build.
 */
import { readFileSync } from "node:fs";
import { createRequire } from "node:module";
import { join } from "node:path";

import { createServer } from "./tls.js";

const dir = process.cwd();

// What server.js would set before starting Next.js: its config, which the build wrote here too.
const { config } = JSON.parse(
  readFileSync(join(dir, ".next", "required-server-files.json"), "utf8"),
);
process.env.NODE_ENV = "production";
process.env.__NEXT_PRIVATE_STANDALONE_CONFIG = JSON.stringify(config);

const port = Number(process.env.PORT);
const hostname = process.env.HOSTNAME || "0.0.0.0";

// The build's own Next.js, beside server.js.
const next = createRequire(join(dir, "server.js"))("next");
const app = next({ dev: false, dir, conf: config, hostname, port });
const handle = app.getRequestHandler();
await app.prepare();

const server = createServer((req, res) => handle(req, res));
const keepAliveTimeout = Number(process.env.KEEP_ALIVE_TIMEOUT);
if (Number.isInteger(keepAliveTimeout) && keepAliveTimeout >= 0) {
  server.keepAliveTimeout = keepAliveTimeout;
}
server.listen(port, hostname, () => {
  process.stdout.write(
    `${new Date().toISOString()}  INFO ant_library_nodejs::next: Serving on ${hostname}:${port}\n`,
  );
});

// systemd's stop: no new connections, the requests in flight finish, then Next.js closes.
for (const signal of ["SIGTERM", "SIGINT"]) {
  process.once(signal, () => {
    server.close(async () => {
      await app.close();
      process.exit(0);
    });
    server.closeIdleConnections();
  });
}
