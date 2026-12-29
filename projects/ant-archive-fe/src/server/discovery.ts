/** Where an instance of a service answers. */
export type Endpoint = {
  address: string;
  port: number;
  /** `https` for an instance serving mutual TLS, as ant-host-agent registers it. */
  scheme?: string;
  /** Its environment, which its certificate names. */
  role?: string;
};

/** The parts of a Consul health entry a lookup reads. */
type HealthEntry = {
  Node: { Address: string };
  Service: { Address: string; Port: number; Meta?: Record<string, string> };
};

/**
 * Finds services through the host's Consul agent's HTTP API, like ant_library's
 * ServiceDiscovery: only passing instances registered for this environment (`Meta.role`), or for
 * infrastructure, which serves every environment. Each lookup asks the agent, which answers from
 * its local state.
 */
export async function resolve(service: string): Promise<Endpoint | undefined> {
  const port = Number(process.env.ANT_MATCHMAKER_HTTP_PORT);
  const role = process.env.TYPESOFANTS_ENV;
  if (!Number.isInteger(port) || port <= 0 || !role) {
    throw new Error(
      "service discovery needs ANT_MATCHMAKER_HTTP_PORT and TYPESOFANTS_ENV",
    );
  }

  const query = new URLSearchParams({
    passing: "true",
    filter: `Service.Meta.role == "${role}" or Service.Meta.role == "infra"`,
  });
  const res = await fetch(
    `http://127.0.0.1:${port}/v1/health/service/${encodeURIComponent(service)}?${query}`,
    { cache: "no-store" },
  );
  if (!res.ok) {
    throw new Error(
      `Consul's health of ${service} failed with ${res.status}: ${await res.text()}`,
    );
  }

  const entries: HealthEntry[] = await res.json();
  // Any one, picked at random each call: Consul lists instances in the same order to every
  // caller, so taking the first would send them all to one.
  const entry = entries[Math.floor(Math.random() * entries.length)];
  if (!entry) return undefined;
  return {
    // The service's address is only set to override its node's.
    address: entry.Service.Address || entry.Node.Address,
    port: entry.Service.Port,
    scheme: entry.Service.Meta?.scheme,
    role: entry.Service.Meta?.role,
  };
}
