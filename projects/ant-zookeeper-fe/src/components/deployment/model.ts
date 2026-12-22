import { Node, Pipeline } from "@/api/zookeeper";
import { humanize } from "./state";

type Fields = Record<string, string>;

/** What kind of change a node makes, to what, through which system. */
type Kind = {
  /** "host deploy", "route", "log rules", ... */
  type: string;
  /** The bare thing being changed: a host, an environment, a service. */
  subject: string;
  /** The step within a multi-step change, e.g. "replicate". */
  step: string;
  /** The system the change goes through. */
  via: string;
  /** Nodes with the same key (within an environment) are steps of one change. */
  key: string;
};

// One entry per DeploymentEvent variant in ant-zookeeper's pipeline/deployment_event.rs.
const KINDS: Record<string, (e: Fields) => Kind> = {
  artifact_replication: (e) => ({ type: "host deploy", subject: e.host_id, step: "replicate", via: "ant-host-agent", key: `host:${e.host_id}` }),
  secret_push: (e) => ({ type: "host deploy", subject: e.host_id, step: "push secrets", via: "ant-host-agent", key: `host:${e.host_id}` }),
  host_deployment: (e) => ({ type: "host deploy", subject: e.host_id, step: "deploy", via: "ant-host-agent", key: `host:${e.host_id}` }),
  deployment_verification: (e) => ({ type: "host deploy", subject: e.host_id, step: "verify", via: "ant-host-agent", key: `host:${e.host_id}` }),
  route_proxy_update: (e) => ({ type: "route", subject: e.environment, step: "gateway", via: "ant-gateway-config", key: "route" }),
  route_dns_update: (e) => ({ type: "route", subject: e.environment, step: "dns", via: "cloudflare", key: "route" }),
  observability_log_metrics: (e) => ({ type: "log metrics", subject: e.environment, step: "register", via: "ant-lumberjack", key: "log_metrics" }),
  observability_alerts: (e) => ({ type: "alerts", subject: e.environment, step: "register", via: "ant-monitor", key: "alerts" }),
  database_migration: (e) => ({ type: "migration", subject: e.service_id, step: "migrate", via: "postgres", key: `migration:${e.service_id}` }),
  environment_gate: (e) => ({ type: "promote", subject: `${e.from} → ${e.to}`, step: "promote", via: "ant-zookeeper", key: "gate" }),
};

export function kindOf(node: Node): Kind {
  const { type, ...fields } = node.event;
  const known = KINDS[type];
  if (known) return known(fields as Fields);

  // A node type this UI doesn't know yet still gets a readable row.
  const subject = Object.entries(fields)
    .filter(([k]) => k !== "environment")
    .map(([, v]) => v)
    .join(" ");
  return { type: humanize(type), subject, step: humanize(type), via: "other", key: `${type}:${subject}` };
}

/** One thing a deployment changes (a host, a route, a rules file) and its steps in order. */
export type Item = {
  key: string;
  type: string;
  subject: string;
  via: string;
  environment: string | null;
  steps: Node[];
};

/** Every change in execution order: the engine's layers already are. */
export function items(pipeline: Pipeline): Item[] {
  const byKey = new Map<string, Item>();
  for (const node of pipeline.layers.flat()) {
    const kind = kindOf(node);
    const environment = node.event.environment ?? null;
    const key = `${environment}:${kind.key}`;
    const item = byKey.get(key) ?? {
      key,
      type: kind.type,
      subject: kind.subject,
      via: kind.via,
      environment,
      steps: [],
    };
    item.steps.push(node);
    byKey.set(key, item);
  }
  return [...byKey.values()];
}

/** Changes grouped by the system they go through, in the order the pipeline reaches them. */
export function byVia(list: Item[]): [string, Item[]][] {
  const sections = new Map<string, Item[]>();
  for (const item of list) sections.set(item.via, [...(sections.get(item.via) ?? []), item]);
  return [...sections.entries()];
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
