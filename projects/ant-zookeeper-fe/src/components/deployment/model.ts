import type { Node, Pipeline, ServiceDeployments } from "@/api/zookeeper";
import { humanize } from "./state.ts";

type Fields = Record<string, string>;

/** What kind of change a node makes, and to what. */
type Kind = {
  /** "host deploy", "route", "log rules", ... */
  type: string;
  /** The bare thing being changed: a host, an environment, a service. */
  subject: string;
  /** The step within a multi-step change, e.g. "replicate". */
  step: string;
  /** Nodes with the same key (within an environment) are steps of one change. */
  key: string;
};

// One entry per DeploymentEvent variant in ant-zookeeper's pipeline/deployment_event.rs. null for
// one that changes nothing: the environment gate only bounds an unwind, and passes as it runs.
const KINDS: Record<string, (e: Fields) => Kind | null> = {
  artifact_replication: (e) => ({ type: "host deploy", subject: e.host_id, step: "replicate", key: `host:${e.host_id}` }),
  secret_push: (e) => ({ type: "host deploy", subject: e.host_id, step: "push secrets", key: `host:${e.host_id}` }),
  host_deployment: (e) => ({ type: "host deploy", subject: e.host_id, step: "deploy", key: `host:${e.host_id}` }),
  deployment_verification: (e) => ({ type: "host deploy", subject: e.host_id, step: "verify", key: `host:${e.host_id}` }),
  route_proxy_update: (e) => ({ type: "route", subject: e.environment, step: "gateway", key: "route" }),
  route_dns_update: (e) => ({ type: "route", subject: e.environment, step: "dns", key: "route" }),
  observability_log_metrics: (e) => ({ type: "log metrics", subject: e.service_id, step: "register", key: "log_metrics" }),
  observability_alerts: (e) => ({ type: "alerts", subject: e.service_id, step: "register", key: "alerts" }),
  database_migration: (e) => ({ type: "migration", subject: e.service_id, step: "migrate", key: `migration:${e.service_id}` }),
  analytics_sync_schema: (e) => ({ type: "analytics schema", subject: e.service_id, step: "sync", key: `analytics:${e.service_id}` }),
  environment_gate: () => null,
};

export function kindOf(node: Node): Kind | null {
  const { type, ...fields } = node.event;
  const known = KINDS[type];
  if (known) return known(fields as Fields);

  // A node type this UI doesn't know yet still gets a readable row.
  const subject = Object.entries(fields)
    .filter(([k]) => k !== "environment")
    .map(([, v]) => v)
    .join(" ");
  return { type: humanize(type), subject, step: humanize(type), key: `${type}:${subject}` };
}

/** One thing a deployment changes (a host, a route, a rules file) and its steps in order. */
export type Item = {
  key: string;
  type: string;
  subject: string;
  environment: string | null;
  steps: Node[];
};

/**
 * Every change, in the order its first step runs: the engine's layers are execution order. Changes
 * that start in one layer run side by side, and list by target so a reload doesn't reorder them.
 */
export function items(pipeline: Pipeline): Item[] {
  const byKey = new Map<string, { item: Item; layer: number }>();
  pipeline.layers.forEach((nodes, layer) => {
    for (const node of nodes) {
      const kind = kindOf(node);
      if (!kind) continue;
      const environment = node.event.environment ?? null;
      const key = `${environment}:${kind.key}`;
      const entry = byKey.get(key) ?? {
        item: { key, type: kind.type, subject: kind.subject, environment, steps: [] },
        layer,
      };
      entry.item.steps.push(node);
      byKey.set(key, entry);
    }
  });
  return [...byKey.values()]
    .sort((a, b) => a.layer - b.layer || a.item.subject.localeCompare(b.item.subject))
    .map((e) => e.item);
}

/** Changes grouped by environment, in the order the pipeline reaches them. */
export function byEnvironment(list: Item[]): [string | null, Item[]][] {
  const groups = new Map<string | null, Item[]>();
  for (const item of list) groups.set(item.environment, [...(groups.get(item.environment) ?? []), item]);
  return [...groups.entries()];
}

const PRIORITY = [
  "failed",
  "unwind_failed",
  "in_progress",
  "executable",
  "unwinding",
  "pending",
  "cancelled",
  "unwound",
  "finished",
];

/** The state that matters most for a group: a failure beats progress beats done. */
export function overallState(nodes: Node[]): string {
  const states: string[] = nodes.map((n) => n.state.state);
  for (const s of PRIORITY) if (states.includes(s)) return s;
  return "pending";
}

export function errorOf(node: Node): string | null {
  return "error" in node.state ? node.state.error : null;
}

/** When its latest attempt started: a retried node runs again, from its newest claim. */
export function startedAt(node: Node): number | undefined {
  const e = node.events.findLast((e) => e.toState === "in_progress");
  return e ? new Date(e.createdAt).getTime() : undefined;
}

export function endedAt(node: Node): number | undefined {
  const s = node.state.state;
  if (s !== "finished" && s !== "failed") return undefined;
  const e = node.events.at(-1);
  return e ? new Date(e.createdAt).getTime() : undefined;
}

export function formatDuration(ms: number): string {
  const s = Math.round(ms / 1000);
  if (s < 60) return `${s}s`;
  const m = Math.floor(s / 60);
  if (m < 60) return `${m}m ${s % 60}s`;
  return `${Math.floor(m / 60)}h ${m % 60}m`;
}

/** First claim to last finish across some nodes. */
export function span(nodes: Node[]): string | undefined {
  const starts = nodes.map(startedAt).filter((t): t is number => t !== undefined);
  const ends = nodes.map(endedAt).filter((t): t is number => t !== undefined);
  if (!starts.length || !ends.length) return undefined;
  return formatDuration(Math.max(...ends) - Math.min(...starts));
}

export const steps = (count: number) => `${count} ${count === 1 ? "step" : "steps"}`;

const lastDeployed = (s: ServiceDeployments) =>
  s.latestFinished?.finishedAt ? new Date(s.latestFinished.finishedAt).getTime() : Infinity;

/** Newest deploy first. A service that never deployed is newer than any, so it sits on top. */
export function byRecentDeploy(services: ServiceDeployments[]): ServiceDeployments[] {
  return services.toSorted(
    (a, b) => lastDeployed(b) - lastDeployed(a) || a.serviceId.localeCompare(b.serviceId),
  );
}
