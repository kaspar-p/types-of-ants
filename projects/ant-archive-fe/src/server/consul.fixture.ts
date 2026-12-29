import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { mkdtempSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

/**
 * A real Consul agent, like the one on every host, so lookups run against Consul itself. Points
 * service discovery at it in prod.
 */
export async function startConsul(): Promise<{
  register: (
    service: string,
    address: string,
    port: number,
    meta?: Record<string, string>,
  ) => Promise<void>;
  stop: () => void;
}> {
  const httpPort = 18500 + Math.floor(Math.random() * 400);
  const consulUrl = `http://127.0.0.1:${httpPort}`;
  process.env.ANT_MATCHMAKER_HTTP_PORT = String(httpPort);
  process.env.TYPESOFANTS_ENV = "prod";
  const consul = spawn(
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
      String(httpPort),
      "-serf-lan-port",
      String(httpPort + 1000),
      "-server-port",
      String(httpPort + 2000),
      // Off, like ant-library-test's consul.hcl: their fixed ports would collide with another
      // test file's agent.
      "-serf-wan-port",
      "-1",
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

  let nextId = 0;
  /** Registers an instance like ant-host-agent does, its environment in Meta.role. */
  const register = async (
    service: string,
    address: string,
    port: number,
    meta: Record<string, string> = {},
  ) => {
    const res = await fetch(`${consulUrl}/v1/agent/service/register`, {
      method: "PUT",
      body: JSON.stringify({
        ID: `${service}-${nextId++}`,
        Name: service,
        Address: address,
        Port: port,
        Meta: { role: "prod", ...meta },
      }),
    });
    assert.equal(res.status, 200);
  };

  for (let attempt = 0; attempt < 100; attempt++) {
    try {
      const res = await fetch(`${consulUrl}/v1/status/leader`);
      if (res.ok && (await res.text()).length > 2) {
        return { register, stop: () => consul.kill() };
      }
    } catch {
      // Not listening yet.
    }
    await new Promise((resolve) => setTimeout(resolve, 100));
  }
  consul.kill();
  throw new Error("consul never became ready");
}
