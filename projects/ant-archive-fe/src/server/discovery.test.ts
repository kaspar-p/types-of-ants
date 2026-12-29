import assert from "node:assert/strict";
import { after, before, test } from "node:test";

import { startConsul } from "./consul.fixture.ts";
import { resolve } from "./discovery.ts";

let consul: Awaited<ReturnType<typeof startConsul>>;

before(async () => {
  consul = await startConsul();
});

after(() => {
  consul.stop();
});

/**
 * Callers spread over a service's instances, with no load balancer between: each lookup picks any
 * one, rather than every caller the first Consul lists.
 */
test("resolve finds every instance", async () => {
  const addresses = ["10.0.0.4", "10.0.0.5", "10.0.0.6"];
  for (const address of addresses) {
    await consul.register("ant-archive", address, 3255);
  }

  // Each instance is missed by all 100 with a chance of (2/3)^100, about 2e-18.
  const found = new Set<string | undefined>();
  for (let i = 0; i < 100; i++) {
    found.add((await resolve("ant-archive"))?.address);
  }

  assert.deepEqual([...found].sort(), addresses);
});
