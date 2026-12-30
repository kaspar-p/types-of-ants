import assert from "node:assert/strict";
import { ChildProcess, execFileSync, spawn } from "node:child_process";
import {
  copyFileSync,
  mkdirSync,
  mkdtempSync,
  readFileSync,
  writeFileSync,
} from "node:fs";
import { createServer, request, type Server } from "node:https";
import type { AddressInfo } from "node:net";
import { tmpdir } from "node:os";
import { join } from "node:path";
import type { TLSSocket } from "node:tls";
import { after, before, test } from "node:test";

import {
  assertBuilt,
  SERVER,
  STANDALONE,
  startConsul,
  until,
} from "./fixture.ts";

/**
 * The standalone build as a host runs it with an identity: it serves mutual TLS to its
 * tls.callers, ant-gateway here, and calls ant-on-the-web as itself where ant-on-the-web
 * registered https.
 */
const base = 21000 + Math.floor(Math.random() * 400);
const CONSUL_PORT = base;
const PORT = base + 400;
const METRICS_PORT = base + 800;

const root = mkdtempSync(join(tmpdir(), "ca-"));
let consul: ChildProcess;
let frontend: ChildProcess;
let backend: Server;
let output = "";
/** Who called ant-on-the-web, by their certificates' names. */
const backendCallers: string[] = [];

function openssl(...args: string[]) {
  execFileSync("openssl", args, { stdio: "ignore" });
}

/**
 * A certificate naming `name` as ant-notary issues one, its name the DNS name, in a directory like
 * a service's tls/: cert.pem, key.pem and roots.pem.
 */
function issue(name: string): string {
  const dir = join(root, name);
  mkdirSync(dir, { recursive: true });
  openssl(
    "req",
    "-new",
    "-newkey",
    "ec",
    "-pkeyopt",
    "ec_paramgen_curve:P-256",
    "-nodes",
    "-keyout",
    join(dir, "key.pem"),
    "-subj",
    `/CN=${name}`,
    "-out",
    join(dir, "csr.pem"),
  );
  writeFileSync(join(dir, "ext"), `subjectAltName=DNS:${name}\n`);
  openssl(
    "x509",
    "-req",
    "-in",
    join(dir, "csr.pem"),
    "-CA",
    join(root, "ca.pem"),
    "-CAkey",
    join(root, "ca.key"),
    "-set_serial",
    String(Date.now()),
    "-days",
    "1",
    "-extfile",
    join(dir, "ext"),
    "-out",
    join(dir, "cert.pem"),
  );
  copyFileSync(join(root, "ca.pem"), join(dir, "roots.pem"));
  return dir;
}

/** ant-on-the-web serving mutual TLS, answering what the home page asks for. */
async function fakeBackend(): Promise<Server> {
  const dir = issue("service.ant-on-the-web.test");
  const server = createServer(
    {
      cert: readFileSync(join(dir, "cert.pem")),
      key: readFileSync(join(dir, "key.pem")),
      ca: readFileSync(join(dir, "roots.pem")),
      requestCert: true,
      rejectUnauthorized: true,
    },
    (req, res) => {
      backendCallers.push(
        (req.socket as TLSSocket).getPeerCertificate().subjectaltname ?? "",
      );
      const json = (body: unknown) => {
        res.writeHead(200, { "Content-Type": "application/json" });
        res.end(JSON.stringify(body));
      };
      switch ((req.url ?? "").split("?")[0]) {
        case "/api/version":
          res.writeHead(200, { "Content-Type": "text/plain" });
          res.end("675");
          return;
        case "/api/ants/total":
          return json({ total: 0 });
        case "/api/ants/latest-ants":
          return json({ date: 1765400000, ants: [] });
        case "/api/ants/released-ants":
          return json({ ants: [], hasNextPage: false });
        default:
          res.writeHead(401, { "Content-Type": "application/json" });
          res.end(JSON.stringify({ __type: "NotLoggedIn" }));
      }
    },
  );
  await new Promise<void>((ok) => server.listen(0, "127.0.0.1", ok));
  return server;
}

before(async () => {
  assertBuilt();
  openssl(
    "req",
    "-x509",
    "-newkey",
    "ec",
    "-pkeyopt",
    "ec_paramgen_curve:P-256",
    "-nodes",
    "-keyout",
    join(root, "ca.key"),
    "-out",
    join(root, "ca.pem"),
    "-subj",
    "/CN=test root",
    "-days",
    "1",
  );
  consul = await startConsul(CONSUL_PORT);

  backend = await fakeBackend();
  const res = await fetch(
    `http://127.0.0.1:${CONSUL_PORT}/v1/agent/service/register`,
    {
      method: "PUT",
      body: JSON.stringify({
        ID: "ant-on-the-web",
        Name: "ant-on-the-web",
        Address: "127.0.0.1",
        Port: (backend.address() as AddressInfo).port,
        Meta: { role: "test", scheme: "https" },
      }),
    },
  );
  assert.equal(res.status, 200);

  frontend = spawn(process.execPath, [SERVER], {
    cwd: STANDALONE,
    env: {
      NODE_ENV: "production",
      PATH: process.env.PATH,
      HOSTNAME: "127.0.0.1",
      PORT: String(PORT),
      METRICS_PORT: String(METRICS_PORT),
      TYPESOFANTS_ENV: "test",
      ANT_MATCHMAKER_HTTP_PORT: String(CONSUL_PORT),
      VERSION: "test-version",
      // As ant-host-agent sets them for tls.callers ["service.ant-gateway"] in test.
      TYPESOFANTS_TLS_DIR: issue("service.ant-looking-pretty.test"),
      TYPESOFANTS_TLS_CALLERS:
        "service.ant-gateway.test,service.ant-gateway.infra",
    },
    stdio: ["ignore", "pipe", "pipe"],
  });
  frontend.stdout?.on("data", (d) => (output += d.toString()));
  frontend.stderr?.on("data", (d) => (output += d.toString()));
  const monitor = issue("service.ant-monitor.infra");
  await until(
    async () =>
      (await get(METRICS_PORT, "/metrics", monitor).catch(() => undefined))
        ?.status === 200,
    "the frontend",
  );
});

after(() => {
  frontend?.kill();
  consul?.kill();
  backend?.close();
});

/** GETs `path` on `port` over mutual TLS as `identity`'s certificate, or as none. */
function get(
  port: number,
  path: string,
  identity?: string,
): Promise<{ status: number; body: string }> {
  const own = identity
    ? {
        cert: readFileSync(join(identity, "cert.pem")),
        key: readFileSync(join(identity, "key.pem")),
      }
    : {};
  return new Promise((ok, fail) => {
    const req = request(
      {
        host: "127.0.0.1",
        port,
        path,
        ...own,
        ca: readFileSync(join(root, "ca.pem")),
        servername: "service.ant-looking-pretty.test",
        agent: false,
      },
      (res) => {
        let body = "";
        res.on("data", (chunk) => (body += chunk));
        res.on("end", () => ok({ status: res.statusCode ?? 0, body }));
      },
    );
    req.on("error", fail);
    req.end();
  });
}

test("page_returns_200_to_a_caller_calling_ant_on_the_web_as_itself", async () => {
  const res = await get(PORT, "/", issue("service.ant-gateway.infra"));

  assert.equal(res.status, 200, output);
  assert.ok(backendCallers.length > 0, "ant-on-the-web was never called");
  assert.deepEqual(
    new Set(backendCallers),
    new Set(["DNS:service.ant-looking-pretty.test"]),
  );
});

test("page_returns_403_to_a_caller_not_among_its_callers", async () => {
  const res = await get(PORT, "/", issue("service.stranger.test"));

  assert.equal(res.status, 403);
});

test("page_returns_nothing_to_a_caller_without_a_certificate", async () => {
  await assert.rejects(get(PORT, "/"));
});

test("metrics_returns_200_to_ant_monitor", async () => {
  const res = await get(
    METRICS_PORT,
    "/metrics",
    issue("service.ant-monitor.infra"),
  );

  assert.equal(res.status, 200);
  assert.match(res.body, /ant_looking_pretty_/);
});

test("metrics_returns_403_to_the_services_own_callers", async () => {
  const res = await get(
    METRICS_PORT,
    "/metrics",
    issue("service.ant-gateway.infra"),
  );

  assert.equal(res.status, 403);
});
