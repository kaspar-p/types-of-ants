import Consul from "consul";
import { networkInterfaces } from "node:os";
import { log } from "./log.ts";

/** Where an instance of a service answers. */
export type Endpoint = {
  address: string;
  port: number;
  /** `https` for an instance serving mutual TLS, as ant-host-agent registers it. */
  scheme?: string;
};

/** The parts of a Consul health entry a lookup reads. */
type HealthEntry = {
  Node: { Address: string };
  Service: { Address: string; Port: number; Meta?: Record<string, string> };
};

function endpoints(entries: HealthEntry[]): Endpoint[] {
  return entries.map((entry) => ({
    // The service's address is only set to override its node's.
    address: entry.Service.Address || entry.Node.Address,
    port: entry.Service.Port,
    ...(entry.Service.Meta?.scheme && { scheme: entry.Service.Meta.scheme }),
  }));
}

/** This host's own addresses: an instance at one of them runs here. */
function ownAddresses(): Set<string> {
  return new Set(
    Object.values(networkInterfaces())
      .flat()
      .map((nic) => nic?.address)
      .filter((address) => address !== undefined),
  );
}

/** Any one of `endpoints` at random, preferring those on this host. */
export function pick(
  endpoints: Endpoint[],
  own: Set<string>,
): Endpoint | undefined {
  const here = endpoints.filter((e) => own.has(e.address));
  const pool = here.length > 0 ? here : endpoints;
  return pool[Math.floor(Math.random() * pool.length)];
}

/**
 * Finds services through the host's Consul agent, like ant_library's ServiceDiscovery: only passing
 * instances registered for this environment (`Meta.role`), or for infrastructure, which serves
 * every environment. A service's instances are watched after its first lookup, so a redeploy to
 * another host shows up without a restart.
 */
export class ServiceDiscovery {
  private consul: Consul;
  private filter: string;
  private cache = new Map<string, Endpoint[]>();
  private watches: ReturnType<Consul["watch"]>[] = [];
  private own = ownAddresses();

  constructor(consulHttpPort: number, role: string) {
    this.consul = new Consul({ host: "127.0.0.1", port: consulHttpPort });
    this.filter = `Service.Meta.role == "${role}" or Service.Meta.role == "infra"`;
  }

  /**
   * One passing instance of `service`: one on this host if any runs here, which a call reaches
   * without crossing the network, and otherwise any other. Picked at random each call: Consul
   * lists instances in the same order to every caller, so taking the first would send them all
   * to one.
   */
  async resolve(service: string): Promise<Endpoint | undefined> {
    let found = this.cache.get(service);
    if (found === undefined) {
      const options = { service, passing: true, filter: this.filter };
      found = endpoints(await this.consul.health.service(options));
      this.cache.set(service, found);
      this.watch(service);
    }
    return pick(found, this.own);
  }

  /** Stops watching, so the process can exit. */
  close() {
    this.watches.forEach((watch) => watch.end());
    this.watches = [];
  }

  private watch(service: string) {
    const watch = this.consul.watch({
      method: this.consul.health.service,
      options: { service, passing: "true", filter: this.filter },
    });
    watch.on("change", (entries: HealthEntry[]) => {
      this.cache.set(service, endpoints(entries));
    });
    watch.on("error", (e: Error) => {
      // The watch retries with backoff, lookups keep the last instances meanwhile.
      log.error(
        "ant_looking_pretty::discovery",
        `ANT-ERR-165: watching ${service} in Consul: ${e}`,
      );
    });
    this.watches.push(watch);
  }
}

let shared: ServiceDiscovery | undefined;

/** This process's discovery, through the host's agent, for the environment it was deployed for. */
export function discovery(): ServiceDiscovery {
  if (shared === undefined) {
    const port = Number(process.env.ANT_MATCHMAKER_HTTP_PORT);
    const role = process.env.TYPESOFANTS_ENV;
    if (!Number.isInteger(port) || port <= 0 || !role) {
      throw new Error(
        "service discovery needs ANT_MATCHMAKER_HTTP_PORT and TYPESOFANTS_ENV",
      );
    }
    shared = new ServiceDiscovery(port, role);
  }
  return shared;
}
