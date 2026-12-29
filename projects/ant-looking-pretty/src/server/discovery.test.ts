import assert from "node:assert/strict";
import { ChildProcess, spawn } from "node:child_process";
import { mkdtempSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { after, before, test } from "node:test";

import { ServiceDiscovery } from "./discovery.ts";

const HTTP_PORT = 18500 + Math.floor(Math.random() * 400);
const consulUrl = `http://127.0.0.1:${HTTP_PORT}`;
let consul: ChildProcess;

/** A real Consul agent, like the one on every host, so the lookups run against Consul itself. */
before(async () => {
  consul = spawn(
    "consul",
    [
      "agent",
      "-dev",
      "-node",
      "test-node1",
      "-bind",
      "127.0.0.1",
      "-client",
      "127.0.0.1",
      "-http-port",
      String(HTTP_PORT),
      "-serf-lan-port",
      String(HTTP_PORT + 1000),
      "-server-port",
      String(HTTP_PORT + 2000),
      "-dns-port",
      "-1",
      "-grpc-port",
      "-1",
      // Dev mode opens gRPC over TLS on 8503 otherwise, which a second agent can't.
      "-grpc-tls-port",
      "-1",
      "-data-dir",
      mkdtempSync(join(tmpdir(), "consul-")),
    ],
    { stdio: "ignore" },
  );
  for (let attempt = 0; attempt < 100; attempt++) {
    try {
      const res = await fetch(`${consulUrl}/v1/status/leader`);
      if (res.ok && (await res.text()).length > 2) return;
    } catch {
      // Not listening yet.
    }
    await new Promise((resolve) => setTimeout(resolve, 100));
  }
  throw new Error("consul never became ready");
});

/**
 * Every discovery a test opened, closed here even when its test fails, or its watch keeps the
 * process running.
 */
const opened: ServiceDiscovery[] = [];

function discovery(role: string): ServiceDiscovery {
  const sd = new ServiceDiscovery(HTTP_PORT, role);
  opened.push(sd);
  return sd;
}

after(() => {
  opened.forEach((sd) => sd.close());
  consul.kill();
});

let nextId = 0;

/** Registers an instance like ant-host-agent does, its environment in Meta.role. */
async function register(
  service: string,
  role: string,
  address: string,
  port: number,
  meta: Record<string, string> = {},
): Promise<string> {
  const id = `${service}-${nextId++}`;
  const res = await fetch(`${consulUrl}/v1/agent/service/register`, {
    method: "PUT",
    body: JSON.stringify({
      ID: id,
      Name: service,
      Address: address,
      Port: port,
      Meta: { role, ...meta },
    }),
  });
  assert.equal(res.status, 200);
  return id;
}

async function deregister(id: string) {
  const res = await fetch(`${consulUrl}/v1/agent/service/deregister/${id}`, {
    method: "PUT",
  });
  assert.equal(res.status, 200);
}

test("resolve finds the instance of its own environment", async () => {
  await register("web-a", "beta", "10.0.0.2", 3231);
  await register("web-a", "prod", "10.0.0.1", 3231);
  const sd = discovery("prod");

  assert.deepEqual(await sd.resolve("web-a"), {
    address: "10.0.0.1",
    port: 3231,
  });
});

/** connections.ts calls an instance serving mutual TLS over it. */
test("resolve finds the scheme the instance registered", async () => {
  await register("web-tls", "prod", "10.0.0.9", 3231, { scheme: "https" });
  const sd = discovery("prod");

  assert.deepEqual(await sd.resolve("web-tls"), {
    address: "10.0.0.9",
    port: 3231,
    scheme: "https",
  });
});

test("resolve finds infrastructure from every environment", async () => {
  await register("web-b", "infra", "10.0.0.3", 3245);
  const sd = discovery("beta");

  assert.deepEqual(await sd.resolve("web-b"), {
    address: "10.0.0.3",
    port: 3245,
  });
});

/** Without its own address an instance is reached on its node's, as ant-host-agent registers. */
test("resolve uses the node address when the instance has none", async () => {
  await register("web-c", "prod", "", 3231);
  const sd = discovery("prod");

  assert.deepEqual(await sd.resolve("web-c"), {
    address: "127.0.0.1",
    port: 3231,
  });
});

test("resolve finds nothing when only other environments run it", async () => {
  await register("web-d", "beta", "10.0.0.2", 3231);
  const sd = discovery("prod");

  assert.equal(await sd.resolve("web-d"), undefined);
});

/** A redeploy to another host shows up without a restart. */
test("resolve follows an instance that moved", async () => {
  const old = await register("web-e", "prod", "10.0.0.1", 3231);
  const sd = discovery("prod");
  assert.equal((await sd.resolve("web-e"))?.address, "10.0.0.1");

  await register("web-e", "prod", "10.0.0.9", 3231);
  await deregister(old);

  for (let attempt = 0; attempt < 50; attempt++) {
    if ((await sd.resolve("web-e"))?.address === "10.0.0.9") break;
    await new Promise((resolve) => setTimeout(resolve, 100));
  }
  assert.deepEqual(await sd.resolve("web-e"), {
    address: "10.0.0.9",
    port: 3231,
  });
});

/** Where 100 lookups of `service` went, as address:port, sorted. */
async function resolved(
  sd: ServiceDiscovery,
  service: string,
): Promise<string[]> {
  const found = new Set<string>();
  for (let i = 0; i < 100; i++) {
    const endpoint = await sd.resolve(service);
    found.add(`${endpoint?.address}:${endpoint?.port}`);
  }
  return [...found].sort();
}

/**
 * An instance at one of this host's own addresses is called without crossing the network, and
 * isn't lost with another host. 127.0.0.1 is this host's, 10.0.0.x are other hosts'.
 */
test("resolve finds only the instance on its own host when one runs there", async () => {
  await register("web-f", "prod", "127.0.0.1", 3255);
  await register("web-f", "prod", "10.0.0.5", 3255);
  await register("web-f", "prod", "10.0.0.6", 3255);
  const sd = discovery("prod");

  assert.deepEqual(await resolved(sd, "web-f"), ["127.0.0.1:3255"]);
});

/** Several instances on this host share its calls. */
test("resolve finds every instance on its own host", async () => {
  await register("web-g", "prod", "127.0.0.1", 3256);
  await register("web-g", "prod", "127.0.0.1", 3257);
  await register("web-g", "prod", "10.0.0.7", 3256);
  const sd = discovery("prod");

  // Each instance is missed by all 100 with a chance of (1/2)^100, about 8e-31.
  assert.deepEqual(await resolved(sd, "web-g"), [
    "127.0.0.1:3256",
    "127.0.0.1:3257",
  ]);
});

/**
 * Without one on this host, callers spread over the other hosts' instances, with no load balancer
 * between: each lookup picks any one, rather than every caller the first Consul lists.
 */
test("resolve finds every instance on other hosts when none runs on its own", async () => {
  for (const address of ["10.0.0.8", "10.0.0.9", "10.0.0.10"]) {
    await register("web-h", "prod", address, 3255);
  }
  const sd = discovery("prod");

  // Each instance is missed by all 100 with a chance of (2/3)^100, about 2e-18.
  assert.deepEqual(await resolved(sd, "web-h"), [
    "10.0.0.10:3255",
    "10.0.0.8:3255",
    "10.0.0.9:3255",
  ]);
});
