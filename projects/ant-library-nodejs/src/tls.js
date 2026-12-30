// @ts-check
/**
 * Mutual TLS for a Node.js service, like ant_library's tls and serve modules for the Rust ones
 * (docs/design/2026-12-13-mtls.md). A service's identity is the certificate, key and roots
 * spiffe-helper writes into TYPESOFANTS_TLS_DIR, read again whenever it rewrites them. Plain
 * JavaScript, as Node.js runs next.js from node_modules, where it strips no types.
 */
import { readFileSync, statSync } from "node:fs";
import { createServer as createHttpServer } from "node:http";
import { Agent, createServer as createHttpsServer } from "node:https";
import { join } from "node:path";

/** @typedef {{ cert: Buffer; key: Buffer; ca: Buffer }} Identity */

const FILES = ["cert.pem", "key.pem", "roots.pem"];

/**
 * How long an idle connection to a service stays open. An agent replaced at a renewal closes its
 * idle ones after this.
 */
const KEEP_ALIVE_MS = 60_000;

/** @param {string} level @param {string} message */
function log(level, message) {
  // Shaped like tracing's lines in the Rust services, so ant-lumberjack reads the level.
  process.stderr.write(
    `${new Date().toISOString()} ${level.padStart(5)} ant_library_nodejs::tls: ${message}\n`,
  );
}

/** Where ant-host-agent says the service's identity is. */
function identityDir() {
  const dir = process.env.TYPESOFANTS_TLS_DIR;
  if (!dir) {
    throw new Error(
      "mutual TLS needs TYPESOFANTS_TLS_DIR, the identity's directory",
    );
  }
  return dir;
}

/**
 * `build` of the identity in `dir`, built again once one of its files changed. Each call stats
 * them, which costs microseconds next to a handshake.
 *
 * @template T
 * @param {string} dir
 * @param {(identity: Identity) => T} build
 * @returns {() => T}
 */
function reloading(dir, build) {
  /** @type {{ stamp: string; value: T } | undefined} */
  let built;
  return () => {
    // turbopackIgnore: the files are outside the project, the build has none of them to trace.
    const stamp = FILES.map((file) => {
      const s = statSync(/*turbopackIgnore: true*/ join(dir, file));
      return `${s.mtimeMs}:${s.size}`;
    }).join(",");
    if (built?.stamp !== stamp) {
      const [cert, key, ca] = FILES.map((file) =>
        readFileSync(/*turbopackIgnore: true*/ join(dir, file)),
      );
      built = { stamp, value: build({ cert, key, ca }) };
    }
    return built.value;
  };
}

/** @type {(() => Agent) | undefined} */
let agent;

/**
 * The agent calling services serving mutual TLS as this process's identity, trusting only the
 * roots. A caller gives each request the `servername` the service's certificate must carry,
 * `service.<service>.<role>` for the role it registered, since an address can lie.
 */
export function identityAgent() {
  agent ??= reloading(
    identityDir(),
    (identity) =>
      new Agent({ ...identity, keepAlive: true, timeout: KEEP_ALIVE_MS }),
  );
  return agent();
}

/**
 * The dotted name a certificate carries, its first DNS name, as ant_library::tls::name_of reads
 * it.
 *
 * @param {import("node:tls").PeerCertificate} certificate
 */
function nameOf(certificate) {
  return (certificate.subjectaltname ?? "")
    .split(", ")
    .find((name) => name.startsWith("DNS:"))
    ?.slice("DNS:".length);
}

/**
 * A server answering with `listener`, like ant_library::serve. Over mutual TLS when ant-host-agent
 * names its callers, in TYPESOFANTS_TLS_CALLERS from the project's tls.callers: it presents its
 * identity, the handshake refuses a caller without a certificate from the roots, and a caller
 * whose name isn't among them gets 403. Over plain HTTP without callers, as in ah dev.
 *
 * @param {import("node:http").RequestListener} listener
 * @returns {import("node:http").Server}
 */
export function createServer(listener) {
  const callers = new Set(
    (process.env.TYPESOFANTS_TLS_CALLERS ?? "")
      .split(",")
      .filter((name) => name !== ""),
  );
  if (callers.size === 0) return createHttpServer(listener);
  return serveMtls(listener, callers);
}

/**
 * ant-monitor's identity, global infrastructure: every service's metrics port admits it, and
 * nothing else, as ant_library::identity::monitor_name says.
 */
const MONITOR_NAME = "service.ant-monitor.infra";

/**
 * A metrics server answering with `listener`, like ant_library's Telemetry: over mutual TLS to
 * ant-monitor alone when the service has an identity, whichever role it is, and over plain HTTP
 * without one, as in ah dev.
 *
 * @param {import("node:http").RequestListener} listener
 * @returns {import("node:http").Server}
 */
export function createMetricsServer(listener) {
  if (!process.env.TYPESOFANTS_TLS_DIR) return createHttpServer(listener);
  return serveMtls(listener, new Set([MONITOR_NAME]));
}

/**
 * `listener` over mutual TLS as the process's identity, to `callers` alone.
 *
 * @param {import("node:http").RequestListener} listener
 * @param {Set<string>} callers
 * @returns {import("node:http").Server}
 */
function serveMtls(listener, callers) {
  const identity = reloading(identityDir(), (identity) => identity);
  let serving = identity();
  const server = createHttpsServer(
    { ...serving, requestCert: true, rejectUnauthorized: true },
    (req, res) => {
      const socket = /** @type {import("node:tls").TLSSocket} */ (req.socket);
      const name = nameOf(socket.getPeerCertificate());
      if (name !== undefined && callers.has(name)) {
        listener(req, res);
        return;
      }
      const who = name ?? "a certificate naming no one";
      log(
        "WARN",
        `ANT-ERR-228: refusing ${who}, not among the service's tls.callers`,
      );
      res.writeHead(403, { "content-type": "text/plain" });
      res.end(`${who} may not call this service.`);
    },
  );
  // Ahead of the server's own listener, which starts the connection's handshake with the
  // certificate it has then.
  server.prependListener("connection", () => {
    try {
      const current = identity();
      if (current !== serving) {
        serving = current;
        server.setSecureContext(current);
      }
    } catch (e) {
      // Like a file caught mid-rewrite: the certificate before is good until it expires.
      log(
        "WARN",
        `ANT-ERR-229: serving the identity before, reading its files: ${e}`,
      );
    }
  });
  return server;
}
