import assert from "node:assert/strict";
import { test } from "node:test";

import type { Node, Pipeline, ServiceDeployments } from "../../api/zookeeper.ts";
import { byEnvironment, byRecentDeploy, items } from "./model.ts";

let ids = 0;
function node(type: string, fields: Record<string, string>): Node {
  return {
    nodeId: `node-${ids++}`,
    event: { type, ...fields },
    state: { state: "finished" },
    resourceKey: null,
    events: [],
  };
}

const HOST_STEPS = ["artifact_replication", "secret_push", "host_deployment", "deployment_verification"];

/** A wave of hosts: their four steps run in four layers, the wave's hosts side by side. */
function wave(environment: string, hosts: string[]): Node[][] {
  return HOST_STEPS.map((type) =>
    hosts.map((host_id) => node(type, { environment, host_id, service_id: "ant-on-the-web" })),
  );
}

function tail(environment: string): Node[][] {
  const fields = { environment, service_id: "ant-on-the-web" };
  return [
    ...(environment === "prod" ? [[node("observability_alerts", fields)]] : []),
    [node("route_proxy_update", fields)],
    [node("route_dns_update", fields)],
  ];
}

function pipeline(layers: Node[][]): Pipeline {
  return {
    pipelineId: "pipe-test",
    revisionId: "rev-test",
    state: "finished",
    startedAt: "2026-12-29T15:58:15Z",
    finishedAt: "2026-12-29T16:00:14Z",
    layers,
  };
}

const gate = () => [node("environment_gate", { from: "beta", to: "prod" })];

/** The layers of pipe-94c8504427fa, an ant-on-the-web deploy to one beta and two prod hosts. */
const twoProdHosts = () =>
  pipeline([
    ...wave("beta", ["antworker002"]),
    ...tail("beta"),
    gate(),
    ...wave("prod", ["antworker001"]),
    ...wave("prod", ["antworker004"]),
    ...tail("prod"),
  ]);

const rows = (p: Pipeline) => items(p).map((i) => [i.environment, i.type, i.subject]);

test("changes are listed in the order their first step runs, without the beta to prod gate", () => {
  assert.deepEqual(rows(twoProdHosts()), [
    ["beta", "host deploy", "antworker002"],
    ["beta", "route", "beta"],
    ["prod", "host deploy", "antworker001"],
    ["prod", "host deploy", "antworker004"],
    ["prod", "alerts", "ant-on-the-web"],
    ["prod", "route", "prod"],
  ]);
});

test("changes that start together are listed by target", () => {
  const p = pipeline([...wave("prod", ["antworker001"]), ...wave("prod", ["antworker007", "antworker004"])]);

  assert.deepEqual(rows(p), [
    ["prod", "host deploy", "antworker001"],
    ["prod", "host deploy", "antworker004"],
    ["prod", "host deploy", "antworker007"],
  ]);
});

test("changes are grouped by environment, in the order the deployment reaches them", () => {
  const groups = byEnvironment(items(twoProdHosts())).map(([env, list]) => [
    env,
    list.map((i) => i.subject),
  ]);

  assert.deepEqual(groups, [
    ["beta", ["antworker002", "beta"]],
    ["prod", ["antworker001", "antworker004", "ant-on-the-web", "prod"]],
  ]);
});

function service(serviceId: string, finishedAt: string | null): ServiceDeployments {
  const latestFinished = finishedAt
    ? {
        deploymentId: `pipe-${serviceId}`,
        revisionId: `rev-${serviceId}`,
        version: "973-2026-12-30-15-59-f06b10e8",
        state: "finished",
        startedAt: finishedAt,
        finishedAt,
      }
    : null;
  return { serviceId, latestFinished, lastAttempt: null, active: [] };
}

test("services are listed newest deploy first, never deployed ones on top, ties by name", () => {
  const sorted = byRecentDeploy([
    service("ant-host-agent", "2026-12-30T17:51:10Z"),
    service("ant-tunneler", "2026-12-24T19:50:34Z"),
    service("ant-zebra", null),
    service("ant-monitor-fe", "2026-12-30T18:02:36Z"),
    service("ant-data-silo", "2026-12-30T03:19:02Z"),
    service("ant-data-farm", "2026-12-30T03:19:02Z"),
    service("ant-aardvark", null),
  ]);

  assert.deepEqual(
    sorted.map((s) => s.serviceId),
    ["ant-aardvark", "ant-zebra", "ant-monitor-fe", "ant-host-agent", "ant-data-farm", "ant-data-silo", "ant-tunneler"],
  );
});
