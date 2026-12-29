import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import {
  copyFileSync,
  mkdirSync,
  mkdtempSync,
  readFileSync,
  writeFileSync,
} from "node:fs";
import { createServer as createHttpServer } from "node:http";
import { createServer, type Server } from "node:https";
import type { AddressInfo } from "node:net";
import { tmpdir } from "node:os";
import { join } from "node:path";
import type { TLSSocket } from "node:tls";
import { after, before, test } from "node:test";

import { call } from "./client.ts";
import { startConsul } from "./consul.fixture.ts";

let consul: Awaited<ReturnType<typeof startConsul>>;
const root = mkdtempSync(join(tmpdir(), "ca-"));

function openssl(...args: string[]) {
  execFileSync("openssl", args, { stdio: "ignore" });
}

/**
 * A certificate naming `name` as ant-notary issues one, its name the DNS name, in a directory like
 * a service's tls/: cert.pem, key.pem and roots.pem.
 */
function issue(name: string): string {
  const dir = join(root, name);
  mkdirSync(dir);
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

/** A server serving mutual TLS as `dir`'s identity, answering with its caller's name. */
async function mtlsServer(dir: string): Promise<number> {
  const server: Server = createServer(
    {
      cert: readFileSync(join(dir, "cert.pem")),
      key: readFileSync(join(dir, "key.pem")),
      ca: readFileSync(join(dir, "roots.pem")),
      requestCert: true,
      rejectUnauthorized: true,
    },
    (req, res) => {
      const caller = (req.socket as TLSSocket).getPeerCertificate()
        .subjectaltname;
      res.end(caller);
    },
  );
  await new Promise<void>((ok) => server.listen(0, "127.0.0.1", ok));
  after(() => server.close());
  return (server.address() as AddressInfo).port;
}

before(async () => {
  consul = await startConsul();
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
  process.env.TYPESOFANTS_TLS_DIR = issue("service.ant-archive-fe.prod");
});

after(() => {
  consul.stop();
});

test("call returns 200 as its identity to an https service", async () => {
  const port = await mtlsServer(issue("service.test-callee.prod"));
  await consul.register("test-callee", "127.0.0.1", port, { scheme: "https" });

  const res = await call("test-callee", "/caller", {});

  assert.equal(res.status, 200);
  assert.equal(await res.text(), "DNS:service.ant-archive-fe.prod");
});

/** An address can lie: the certificate has to name the service asked for. */
test("call fails to an https service whose certificate names another", async () => {
  const port = await mtlsServer(issue("service.someone-else.prod"));
  await consul.register("test-impostor", "127.0.0.1", port, {
    scheme: "https",
  });

  await assert.rejects(call("test-impostor", "/caller", {}), {
    code: "ERR_TLS_CERT_ALTNAME_INVALID",
  });
});

test("call returns 200 over plain HTTP to an http service", async () => {
  const server = createHttpServer((req, res) => res.end("anyone"));
  await new Promise<void>((ok) => server.listen(0, "127.0.0.1", ok));
  after(() => server.close());
  const port = (server.address() as AddressInfo).port;
  await consul.register("test-plain", "127.0.0.1", port, { scheme: "http" });

  const res = await call("test-plain", "/caller", {});

  assert.equal(res.status, 200);
  assert.equal(await res.text(), "anyone");
});
