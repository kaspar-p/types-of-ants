// Types mirror ant-zookeeper's routes/deployment.rs and routes/projects.rs.

/** Where ant-zookeeper is reachable from the Next server. */
const SERVER_URL = process.env.ANT_ZOOKEEPER_URL ?? "http://localhost:3235";

/** Where ant-zookeeper is reachable from the browser. */
export const BROWSER_URL =
  process.env.NEXT_PUBLIC_ANT_ZOOKEEPER_URL ?? "http://localhost:3235";

export type Deployment = {
  deploymentId: string;
  revisionId: string;
  /** e.g. "465-2025-11-08-19-12-d19a982", the last segment is the commit. */
  version: string | null;
  state: string;
  /** When its latest attempt started: sealed, or retried since. */
  startedAt: string;
  finishedAt: string | null;
};

export type ServiceDeployments = {
  serviceId: string;
  latestFinished: Deployment | null;
  /** The latest deployment since latestFinished that ended without finishing. */
  lastAttempt: Deployment | null;
  /** Running, or failed and waiting for a retry or a newer revision. */
  active: Deployment[];
};

export type ListDeploymentsResponse = {
  services: ServiceDeployments[];
};

export type NodeState =
  | { state: "pending" }
  | { state: "executable" }
  | { state: "in_progress" }
  | { state: "finished" }
  | { state: "failed"; error: string | null }
  | { state: "cancelled" }
  | { state: "unwound"; error: string | null }
  | { state: "unwind_failed"; error: string | null };

export type NodeEvent = {
  toState: string;
  reason: string;
  createdAt: string;
};

export type Node = {
  nodeId: string;
  /** The deployment event, e.g. { type: "artifact_replication", host_id, service_id, environment }. */
  event: { type: string } & Record<string, string>;
  state: NodeState;
  resourceKey: string | null;
  events: NodeEvent[];
};

export type Pipeline = {
  pipelineId: string;
  revisionId: string;
  state: string;
  /** When its latest attempt started: sealed, or retried since. */
  startedAt: string;
  finishedAt: string | null;
  layers: Node[][];
};

export type DeploymentArtifact = {
  architecture: string;
  buildVersion: string;
  sizeBytes: number;
  fingerprint: string;
};

export type GetDeploymentResponse = {
  serviceId: string;
  version: string | null;
  artifacts: DeploymentArtifact[];
  pipeline: Pipeline;
};

async function get<T>(path: string): Promise<T | undefined> {
  // no-store: the page must always show the current state, never a cached one.
  const res = await fetch(`${SERVER_URL}${path}`, { cache: "no-store" });
  if (res.status === 404) return undefined;
  if (!res.ok) {
    throw new Error(`GET ${path} failed with ${res.status}: ${await res.text()}`);
  }
  return res.json();
}

/** Every service's deployments, and readAt: when they were read, the moment their ages count to. */
export async function listDeployments(): Promise<ListDeploymentsResponse & { readAt: number }> {
  const body = await get<ListDeploymentsResponse>("/deployment/deployments");
  if (!body) throw new Error("GET /deployment/deployments returned 404");
  return { ...body, readAt: Date.now() };
}

export async function getDeployment(
  deploymentId: string,
): Promise<GetDeploymentResponse | undefined> {
  return get(`/deployment/deployment/${encodeURIComponent(deploymentId)}`);
}

/** Split a build version into the part before the commit and the commit itself. */
export function splitVersion(version: string): { prefix: string; commit: string } {
  const i = version.lastIndexOf("-");
  if (i === -1) return { prefix: "", commit: version };
  return { prefix: version.slice(0, i + 1), commit: version.slice(i + 1) };
}
