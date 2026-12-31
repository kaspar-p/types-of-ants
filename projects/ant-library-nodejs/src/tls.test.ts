import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import {
  copyFileSync,
  mkdirSync,
  mkdtempSync,
  readFileSync,
  writeFileSync,
} from "node:fs";
import { get as httpGet, type Server } from "node:http";
import { createServer as createHttpsServer, request } from "node:https";
import type { AddressInfo } from "node:net";
import { tmpdir } from "node:os";
import { join } from "node:path";
import type { TLSSocket } from "node:tls";
import { after, before, test } from "node:test";

import { createMetricsServer, createServer, identityAgent } from "./tls.ts";

const root = mkdtempSync(join(tmpdir(), "ca-"));

function openssl(...args: string[]) {
  execFileSync("openssl", args, { stdio: "ignore" });
}

/**
 * A certificate naming `name` as ant-notary issues one, its name the DNS name, written into
 * `name`'s directory like a service's tls/: cert.pem, key.pem and roots.pem. Issued again, it
 * replaces them, as spiffe-helper does at a renewal.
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

before(() => {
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
  // The process's own identity, which identityAgent presents.
  process.env.TYPESOFANTS_TLS_DIR = issue("service.caller.test");
});

/** `createServer` as service.callee.test with `callers`, listening, answering "served". */
async function serving(callers: string): Promise<number> {
  const own = process.env.TYPESOFANTS_TLS_DIR;
  process.env.TYPESOFANTS_TLS_DIR = issue("service.callee.test");
  process.env.TYPESOFANTS_TLS_CALLERS = callers;
  const server = createServer((_, res) => res.end("served"));
  process.env.TYPESOFANTS_TLS_DIR = own;
  return await listen(server);
}

async function listen(server: Server): Promise<number> {
  await new Promise<void>((ok) => server.listen(0, "127.0.0.1", ok));
  after(() => server.close());
  return (server.address() as AddressInfo).port;
}

type Answer = { status: number; body: string; serial: string };

/**
 * GETs / on `port` requiring service.callee.test's certificate, as `identity`'s certificate, or
 * as none.
 */
function call(port: number, identity?: string): Promise<Answer> {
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
        path: "/",
        ...own,
        ca: readFileSync(join(root, "ca.pem")),
        servername: "service.callee.test",
        agent: false,
      },
      (res) => {
        const serial = (res.socket as TLSSocket).getPeerCertificate()
          .serialNumber;
        let body = "";
        res.on("data", (chunk) => (body += chunk));
        res.on("end", () => ok({ status: res.statusCode ?? 0, body, serial }));
      },
    );
    req.on("error", fail);
    req.end();
  });
}

test("createServer returns 200 to a caller among its callers", async () => {
  const port = await serving("service.caller.test,user.someone");

  const answer = await call(port, issue("user.someone"));

  assert.equal(answer.status, 200);
  assert.equal(answer.body, "served");
});

test("createServer returns 403 to a caller not among its callers", async () => {
  const port = await serving("service.caller.test");

  const answer = await call(port, issue("service.stranger.test"));

  assert.equal(answer.status, 403);
  assert.equal(answer.body, "service.stranger.test may not call this service.");
});

test("createServer refuses a caller without a certificate", async () => {
  const port = await serving("service.caller.test");

  await assert.rejects(call(port));
});

test("createServer serves the certificate written last", async () => {
  const port = await serving("service.caller.test");
  const caller = join(root, "service.caller.test");
  const before = await call(port, caller);

  issue("service.callee.test");
  const renewed = await call(port, caller);

  assert.equal(renewed.status, 200);
  assert.notEqual(renewed.serial, before.serial);
});

/** Publishes the files in `issued` into `tls` with the ant-identity a host runs, built here. */
function publish(issued: string, tls: string) {
  const repo = join(import.meta.dirname, "..", "..", "..");
  execFileSync("cargo", ["build", "-q", "-p", "ant-identity"], {
    cwd: repo,
    stdio: "ignore",
  });
  execFileSync(join(repo, "target", "debug", "ant-identity"), [issued, tls], {
    stdio: "ignore",
  });
}

test("createServer serves the certificate published last", async () => {
  const published = join(root, "published");
  publish(issue("service.callee.test"), published);
  const own = process.env.TYPESOFANTS_TLS_DIR;
  process.env.TYPESOFANTS_TLS_DIR = published;
  process.env.TYPESOFANTS_TLS_CALLERS = "service.caller.test";
  const port = await listen(createServer((_, res) => res.end("served")));
  process.env.TYPESOFANTS_TLS_DIR = own;
  const caller = join(root, "service.caller.test");
  const before = await call(port, caller);

  publish(issue("service.callee.test"), published);
  const renewed = await call(port, caller);

  assert.equal(renewed.status, 200);
  assert.notEqual(renewed.serial, before.serial);
});

test("createServer serves plain HTTP without callers", async () => {
  const port = await serving("");

  const status = await new Promise((ok, fail) =>
    httpGet(`http://127.0.0.1:${port}/`, (res) => {
      res.resume();
      ok(res.statusCode);
    }).on("error", fail),
  );

  assert.equal(status, 200);
});

/** `createMetricsServer` as service.callee.test with `callers`, or without an identity. */
async function servingMetrics(identity: boolean): Promise<number> {
  const own = process.env.TYPESOFANTS_TLS_DIR;
  process.env.TYPESOFANTS_TLS_CALLERS = "service.caller.test";
  if (identity) process.env.TYPESOFANTS_TLS_DIR = issue("service.callee.test");
  else delete process.env.TYPESOFANTS_TLS_DIR;
  const server = createMetricsServer((_, res) => res.end("metrics"));
  process.env.TYPESOFANTS_TLS_DIR = own;
  return await listen(server);
}

test("createMetricsServer returns 200 to ant-monitor", async () => {
  const port = await servingMetrics(true);

  const answer = await call(port, issue("service.ant-monitor.infra"));

  assert.equal(answer.status, 200);
  assert.equal(answer.body, "metrics");
});

test("createMetricsServer returns 403 to the service's own callers", async () => {
  const port = await servingMetrics(true);

  const answer = await call(port, join(root, "service.caller.test"));

  assert.equal(answer.status, 403);
});

test("createMetricsServer serves plain HTTP without an identity", async () => {
  const port = await servingMetrics(false);

  const status = await new Promise((ok, fail) =>
    httpGet(`http://127.0.0.1:${port}/`, (res) => {
      res.resume();
      ok(res.statusCode);
    }).on("error", fail),
  );

  assert.equal(status, 200);
});

/** A server serving mutual TLS as service.callee.test, answering with its caller's serial. */
async function echoing(): Promise<number> {
  const dir = issue("service.callee.test");
  const server = createHttpsServer(
    {
      cert: readFileSync(join(dir, "cert.pem")),
      key: readFileSync(join(dir, "key.pem")),
      ca: readFileSync(join(dir, "roots.pem")),
      requestCert: true,
      rejectUnauthorized: true,
    },
    (req, res) => {
      const caller = (req.socket as TLSSocket).getPeerCertificate();
      res.end(`${caller.subjectaltname} ${caller.serialNumber}`);
    },
  );
  return await listen(server);
}

/** GETs / on `port` through identityAgent, requiring the certificate to name `servername`. */
function callAsIdentity(port: number, servername: string): Promise<string> {
  return new Promise((ok, fail) => {
    const req = request(
      {
        host: "127.0.0.1",
        port,
        path: "/",
        agent: identityAgent(),
        servername,
      },
      (res) => {
        let body = "";
        res.on("data", (chunk) => (body += chunk));
        res.on("end", () => ok(body));
      },
    );
    req.on("error", fail);
    req.end();
  });
}

test("identityAgent calls as the process's identity", async () => {
  const port = await echoing();

  const body = await callAsIdentity(port, "service.callee.test");

  assert.match(body, /^DNS:service\.caller\.test /);
});

/** An address can lie: the certificate has to name the service asked for. */
test("identityAgent refuses a server naming another", async () => {
  const port = await echoing();

  await assert.rejects(callAsIdentity(port, "service.someone-else.test"), {
    code: "ERR_TLS_CERT_ALTNAME_INVALID",
  });
});

test("identityAgent calls as the certificate written last", async () => {
  const port = await echoing();
  const before = await callAsIdentity(port, "service.callee.test");

  issue("service.caller.test");
  const renewed = await callAsIdentity(port, "service.callee.test");

  assert.notEqual(renewed, before);
});
