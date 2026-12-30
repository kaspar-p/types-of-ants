import { ChildProcess, spawn } from "node:child_process";
import { existsSync, mkdtempSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

/** The standalone build, which `npm run test:integration` builds first. */
export const STANDALONE = join(import.meta.dirname, "../../.next/standalone");

/** What serves the standalone build, as .anthill/run.sh runs it on a host. */
export const SERVER = "node_modules/ant-library-nodejs/dist/next.js";

export function assertBuilt() {
  if (!existsSync(join(STANDALONE, SERVER))) {
    throw new Error("no standalone build, run `npm run test:integration`");
  }
}

export async function until(ready: () => Promise<boolean>, what: string) {
  for (let attempt = 0; attempt < 300; attempt++) {
    try {
      if (await ready()) return;
    } catch {
      // Not listening yet.
    }
    await new Promise((resolve) => setTimeout(resolve, 100));
  }
  throw new Error(`${what} never became ready`);
}

/** A real Consul agent, like the one on every host, its HTTP API on `port`, once it has a leader. */
export async function startConsul(port: number): Promise<ChildProcess> {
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
      String(port),
      "-serf-lan-port",
      String(port + 1200),
      "-server-port",
      String(port + 1600),
      "-dns-port",
      "-1",
      "-grpc-port",
      "-1",
      // Dev mode opens gRPC over TLS on 8503 otherwise, which a second agent can't.
      "-grpc-tls-port",
      "-1",
      // Another agent on this machine has the default WAN port.
      "-serf-wan-port",
      "-1",
      "-data-dir",
      mkdtempSync(join(tmpdir(), "consul-")),
    ],
    { stdio: "ignore" },
  );
  await until(async () => {
    const res = await fetch(`http://127.0.0.1:${port}/v1/status/leader`);
    return res.ok && (await res.text()).length > 2;
  }, "consul");
  return consul;
}
