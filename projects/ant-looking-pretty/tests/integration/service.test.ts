import assert from "node:assert/strict";
import { ChildProcess, spawn } from "node:child_process";
import { existsSync, mkdtempSync } from "node:fs";
import { createServer, Server } from "node:http";
import type { AddressInfo } from "node:net";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { after, before, test } from "node:test";

/**
 * The standalone build, run like a host runs it: it finds ant-on-the-web through a real Consul
 * agent, and serves its metrics on METRICS_PORT. `npm run test:integration` builds it first.
 */
const STANDALONE = join(import.meta.dirname, "../../.next/standalone");

const base = 19000 + Math.floor(Math.random() * 400);
const CONSUL_PORT = base;
const PORT = base + 400;
const METRICS_PORT = base + 800;
const site = `http://127.0.0.1:${PORT}`;
const metricsUrl = `http://127.0.0.1:${METRICS_PORT}/metrics`;

let consul: ChildProcess;
let frontend: ChildProcess;
let backend: Server;
let stdout = "";
/** When set, ant-on-the-web answers released ants with a body that isn't JSON. */
let brokenReleasedAnts = false;
/** How long ant-on-the-web takes to answer anything, in milliseconds. */
let backendDelay = 0;
/** How long ant-on-the-web takes to answer one path, in milliseconds, over backendDelay. */
const pathDelays: Record<string, number> = {};
/** How many ants ant-on-the-web says are released. */
let releasedAnts = 2;
/** The handler's milliseconds ant-on-the-web says in Server-Timing, like ant_library does. */
const HANDLER_MILLIS = 7.5;
/** Every request ant-on-the-web got, its path and query. */
const backendRequests: string[] = [];

const ant = (n: number) => ({
  antId: `00000000-0000-0000-0000-00000000000${n}`,
  antName: `ant number ${n}`,
  createdAt: "2026-12-01T00:00:00Z",
  createdByUsername: "nobody",
  favoritedAt: null,
  release: {
    createdAt: "2026-12-01T00:00:00Z",
    createdBy: "nobody",
    releaseNumber: 1,
    releaseLabel: "first",
  },
});

/** Who ant-on-the-web says a visitor with the auth cookie is. */
const LOGGED_IN = {
  userId: "00000000-0000-0000-0000-0000000000aa",
  username: "someone",
  emails: ["someone@example.com"],
  phoneNumbers: ["+15555550123"],
  joined: 1700000000,
  primaryContact: { email: "someone@example.com" },
};

/**
 * Released ants' bodies by their count, each made once. The fake backend shares the tests'
 * event loop: making 30000 ants' body anew held up its other answers ~40ms, where
 * ant-on-the-web answers from memory.
 */
const releasedBodies = new Map<number, string>();
function releasedBody(count: number): string {
  let body = releasedBodies.get(count);
  if (body === undefined) {
    body = JSON.stringify({
      ants: Array.from({ length: count }, (_, n) => ({
        ...ant(n % 10),
        antId: `00000000-0000-0000-0000-${String(n).padStart(12, "0")}`,
        antName: `ant number ${n}`,
        // Like ant-on-the-web's: without it the frontend hashes each name, awaiting each.
        hash: n,
      })),
      hasNextPage: false,
    });
    releasedBodies.set(count, body);
  }
  return body;
}

/** Answers what the pages ask ant-on-the-web for, as an anonymous visitor or LOGGED_IN. */
function fakeBackend(): Promise<Server> {
  const server = createServer(async (req, res) => {
    backendRequests.push(req.url ?? "");
    const path = (req.url ?? "").split("?")[0];
    const delay = backendDelay + (pathDelays[path] ?? 0);
    if (delay > 0) {
      await new Promise((resolve) => setTimeout(resolve, delay));
    }
    res.setHeader("Server-Timing", `handler;dur=${HANDLER_MILLIS}`);
    const json = (status: number, body: unknown) => {
      res.writeHead(status, { "Content-Type": "application/json" });
      res.end(JSON.stringify(body));
    };
    switch (path) {
      case "/api/version":
        res.writeHead(200, { "Content-Type": "text/plain" });
        res.end("675");
        return;
      case "/api/ants/total":
        return json(200, { total: 2 });
      case "/api/ants/latest-ants":
        return json(200, { date: 1765400000, ants: [ant(1), ant(2)] });
      case "/api/ants/released-ants":
        if (brokenReleasedAnts) {
          res.writeHead(200, { "Content-Type": "application/json" });
          res.end("{ not json");
          return;
        }
        res.writeHead(200, { "Content-Type": "application/json" });
        res.end(releasedBody(releasedAnts));
        return;
      case "/api/users/user":
        return /typesofants_auth=/.test(req.headers.cookie ?? "")
          ? json(200, {
              user: LOGGED_IN,
              pendingEmails: [],
              pendingPhoneNumbers: [],
            })
          : json(401, { __type: "NotLoggedIn" });
      default:
        return json(404, {});
    }
  });
  // Like ant-on-the-web (axum): idle connections stay open, with no Keep-Alive hint.
  server.keepAliveTimeout = 0;
  return new Promise((resolve) =>
    server.listen(0, "127.0.0.1", () => resolve(server)),
  );
}

async function until(ready: () => Promise<boolean>, what: string) {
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

before(async () => {
  assert.ok(
    existsSync(join(STANDALONE, "server.js")),
    "no standalone build, run `npm run test:integration`",
  );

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
      String(CONSUL_PORT),
      "-serf-lan-port",
      String(CONSUL_PORT + 1200),
      "-server-port",
      String(CONSUL_PORT + 1600),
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
    const res = await fetch(`http://127.0.0.1:${CONSUL_PORT}/v1/status/leader`);
    return res.ok && (await res.text()).length > 2;
  }, "consul");

  backend = await fakeBackend();
  const res = await fetch(
    `http://127.0.0.1:${CONSUL_PORT}/v1/agent/service/register`,
    {
      method: "PUT",
      body: JSON.stringify({
        ID: "ant-on-the-web",
        Name: "ant-on-the-web",
        Address: "127.0.0.1",
        Port: (backend.address() as AddressInfo).port,
        Meta: { role: "test" },
      }),
    },
  );
  assert.equal(res.status, 200);

  frontend = spawn(process.execPath, ["server.js"], {
    cwd: STANDALONE,
    env: {
      NODE_ENV: "production",
      PATH: process.env.PATH,
      HOSTNAME: "127.0.0.1",
      PORT: String(PORT),
      METRICS_PORT: String(METRICS_PORT),
      TYPESOFANTS_ENV: "test",
      ANT_MATCHMAKER_HTTP_PORT: String(CONSUL_PORT),
      VERSION: "test-version",
    },
    stdio: ["ignore", "pipe", "pipe"],
  });
  frontend.stdout?.on("data", (d) => (stdout += d.toString()));
  frontend.stderr?.on("data", (d) => (stdout += d.toString()));
  await until(async () => (await fetch(metricsUrl)).ok, "the frontend");
});

after(() => {
  frontend?.kill();
  consul?.kill();
  backend?.close();
});

async function metrics(): Promise<string> {
  const res = await fetch(metricsUrl);
  assert.equal(res.status, 200);
  return await res.text();
}

/** The value of one series, by its exact name and labels. */
function sample(text: string, series: string): number | undefined {
  const line = text.split("\n").find((l) => l.startsWith(series + " "));
  return line === undefined ? undefined : Number(line.split(" ")[1]);
}

test("page_returns_200_counted_and_timed_by_route", async () => {
  const res = await fetch(`${site}/`);
  assert.equal(res.status, 200);
  await res.text();

  const text = await metrics();
  const labels = '{method="GET",route="/",status="200",client="visitor"}';
  assert.ok(
    (sample(text, `ant_looking_pretty_http_requests_total${labels}`) ?? 0) >= 1,
    text,
  );
  assert.ok(
    (sample(
      text,
      `ant_looking_pretty_http_request_duration_seconds_count${labels}`,
    ) ?? 0) >= 1,
    text,
  );
});

test("page_returns_200_its_backend_calls_timed_by_path", async () => {
  const res = await fetch(`${site}/`);
  assert.equal(res.status, 200);
  await res.text();

  const text = await metrics();
  for (const [path, status] of [
    ["/api/version", 200],
    ["/api/ants/released-ants", 200],
    ["/api/users/user", 401],
  ]) {
    const labels = `{method="GET",path="${path}",status="${status}"}`;
    assert.ok(
      (sample(
        text,
        `ant_looking_pretty_backend_request_duration_seconds_count${labels}`,
      ) ?? 0) >= 1,
      `${labels} in:\n${text}`,
    );
  }
});

test("page_returns_200_logs_the_request_at_info", async () => {
  const res = await fetch(`${site}/?from=log-test`);
  assert.equal(res.status, 200);
  await res.text();

  // Next.js ends a request's span just after its last byte, so the line can come a moment later.
  const find = () =>
    stdout.split("\n").find((l) => l.includes("uri=/?from=log-test"));
  await until(async () => find() !== undefined, "the request's log line");
  const line = find();
  assert.ok(line, stdout);
  // ant-lumberjack reads a line's level from its second field, like tracing's lines.
  assert.match(line, /^\S+\s+INFO\s/);
  assert.match(line, /route=\/ /);
  assert.match(line, /status=200/);
  assert.match(line, /latency=\d+ ms/);
  assert.match(line, /client=visitor/);
});

/** A histogram's bucket bounds in order, from its `_bucket` series that have all these labels. */
function bucketBounds(text: string, name: string, labels: string[]): number[] {
  return text
    .split("\n")
    .filter((l) => l.startsWith(`${name}_bucket{`))
    .filter((l) => labels.every((label) => l.includes(label)))
    .map((l) => l.split('le="')[1].split('"')[0])
    .filter((le) => le !== "+Inf")
    .map(Number);
}

/**
 * A quantile interpolates within one bucket: with bounds at most sqrt(2) apart, a 680ms page reads
 * as at most 905ms. Doubling buckets read it as 0.88s.
 */
test("page_returns_200_duration_buckets_at_most_sqrt2_apart", async () => {
  const res = await fetch(`${site}/`);
  assert.equal(res.status, 200);
  await res.text();

  const text = await metrics();
  const page = ['route="/"', 'status="200"', 'client="visitor"'];
  for (const [name, labels] of [
    ["ant_looking_pretty_http_request_duration_seconds", page],
    ["ant_looking_pretty_http_request_outside_backend_seconds", page],
    [
      "ant_looking_pretty_backend_request_duration_seconds",
      ['path="/api/version"', 'status="200"'],
    ],
  ] as const) {
    const bounds = bucketBounds(text, name, [...labels]);
    assert.ok(bounds.length > 1, `no buckets for ${name} in:\n${text}`);
    assert.ok(
      bounds[0] <= 0.005 && bounds[bounds.length - 1] >= 10,
      `${name}: ${bounds}`,
    );
    for (let i = 1; i < bounds.length; i++) {
      assert.ok(
        bounds[i] / bounds[i - 1] <= Math.SQRT2 + 1e-9,
        `${name}: ${bounds}`,
      );
    }
  }
});

/** The uptime probes load the home page every few seconds, after idling: apart from visitors. */
test("page_returns_200_probes_counted_apart_from_visitors", async () => {
  const series = (client: string) =>
    `ant_looking_pretty_http_requests_total{method="GET",route="/",status="200",client="${client}"}`;
  const before = await metrics();

  const probe = await fetch(`${site}/`, {
    headers: { "User-Agent": "Blackbox-Exporter/0.28.0" },
  });
  assert.equal(probe.status, 200);
  await probe.text();
  const visitor = await fetch(`${site}/`, {
    headers: { "User-Agent": "Mozilla/5.0 (Macintosh)" },
  });
  assert.equal(visitor.status, 200);
  await visitor.text();

  const text = await metrics();
  for (const client of ["probe", "visitor"]) {
    assert.equal(
      (sample(text, series(client)) ?? 0) -
        (sample(before, series(client)) ?? 0),
      1,
      `${client} in:\n${text}`,
    );
  }
});

/**
 * A page's time outside its calls to ant-on-the-web is the server's own work, rendering: the part
 * that's slow when the page is too big for the host's CPU, not the backend.
 */
test("page_returns_200_time_outside_backend_calls_by_route", async () => {
  const labels = '{method="GET",route="/",status="200",client="visitor"}';
  const total = (text: string) =>
    sample(
      text,
      `ant_looking_pretty_http_request_duration_seconds_sum${labels}`,
    ) ?? 0;
  const outside = (text: string) =>
    sample(
      text,
      `ant_looking_pretty_http_request_outside_backend_seconds_sum${labels}`,
    ) ?? 0;
  const count = (text: string) =>
    sample(
      text,
      `ant_looking_pretty_http_request_outside_backend_seconds_count${labels}`,
    ) ?? 0;
  const before = await metrics();

  backendDelay = 400;
  try {
    const res = await fetch(`${site}/`);
    assert.equal(res.status, 200);
    await res.text();
  } finally {
    backendDelay = 0;
  }
  // Next.js ends a request's span just after its last byte.
  await until(
    async () => count(await metrics()) > count(before),
    "the page's span",
  );

  const text = await metrics();
  const took = total(text) - total(before);
  const own = outside(text) - outside(before);
  assert.equal(count(text) - count(before), 1, text);
  assert.ok(took >= 0.4, `took ${took}s`);
  // Its backend calls overlap: the 400ms is taken out once, not once per call.
  assert.ok(
    own > 0 && own <= took - 0.38,
    `took ${took}s, ${own}s outside backend calls`,
  );
});

/** A scanner's paths never become labels, or one scan could make thousands of series. */
test("page_returns_404_unknown_path_not_a_label", async () => {
  const res = await fetch(`${site}/.git/HEAD`);
  assert.equal(res.status, 404);
  await res.text();

  const text = await metrics();
  assert.ok(!text.includes(".git"), text);
});

test("vitals_returns_204_recorded_in_seconds_by_route", async () => {
  const res = await fetch(`${site}/vitals/`, {
    method: "POST",
    // sendBeacon sends a string as text/plain.
    headers: { "Content-Type": "text/plain;charset=UTF-8" },
    body: JSON.stringify({
      pathname: "/im/someone/",
      metrics: [
        { name: "LCP", value: 2100 },
        { name: "CLS", value: 0.02 },
        { name: "DocumentSize", value: 1301822 },
      ],
    }),
  });
  assert.equal(res.status, 204);

  const text = await metrics();
  const route = '{route="/im/[profile]"}';
  assert.equal(
    sample(text, `ant_looking_pretty_web_vital_lcp_seconds_count${route}`),
    1,
    text,
  );
  assert.equal(
    sample(text, `ant_looking_pretty_web_vital_lcp_seconds_sum${route}`),
    2.1,
    text,
  );
  assert.equal(
    sample(
      text,
      `ant_looking_pretty_web_vital_lcp_seconds_bucket{le="2.5",route="/im/[profile]"}`,
    ),
    1,
    text,
  );
  assert.equal(
    sample(text, `ant_looking_pretty_web_vital_cls_sum${route}`),
    0.02,
    text,
  );
  assert.equal(
    sample(text, `ant_looking_pretty_web_document_size_bytes_sum${route}`),
    1301822,
    text,
  );
});

test("vitals_returns_204_unknown_page_recorded_as_unmatched", async () => {
  const res = await fetch(`${site}/vitals/`, {
    method: "POST",
    body: JSON.stringify({
      pathname: "/wp-admin/install.php",
      metrics: [{ name: "FCP", value: 300 }],
    }),
  });
  assert.equal(res.status, 204);

  const text = await metrics();
  assert.ok(!text.includes("wp-admin"), text);
  assert.ok(
    (sample(
      text,
      `ant_looking_pretty_web_vital_fcp_seconds_count{route="unmatched"}`,
    ) ?? 0) >= 1,
    text,
  );
});

test("vitals_returns_400_unknown_metric", async () => {
  const res = await fetch(`${site}/vitals/`, {
    method: "POST",
    body: JSON.stringify({
      pathname: "/",
      metrics: [{ name: "made_up", value: 1 }],
    }),
  });
  assert.equal(res.status, 400);
  assert.ok(!(await metrics()).includes("made_up"));
});

test("vitals_returns_400_not_json", async () => {
  const res = await fetch(`${site}/vitals/`, { method: "POST", body: "{" });
  assert.equal(res.status, 400);
});

test("metrics_returns_200_build_and_event_loop", async () => {
  const text = await metrics();
  assert.equal(
    sample(text, 'ant_looking_pretty_build_info{version="test-version"}'),
    1,
    text,
  );
  assert.ok(
    text.includes("ant_looking_pretty_nodejs_eventloop_lag_p99_seconds"),
    text,
  );
  assert.ok(text.includes("ant_looking_pretty_http_requests_in_flight"), text);
});

test("page_returns_500_render_error_counted_by_route_and_logged", async () => {
  brokenReleasedAnts = true;
  try {
    const res = await fetch(`${site}/?from=render-error-test`);
    assert.equal(res.status, 500);
    await res.text();
  } finally {
    brokenReleasedAnts = false;
  }

  const text = await metrics();
  assert.ok(
    (sample(
      text,
      'ant_looking_pretty_render_errors_total{route="/",route_type="render",source="react-server-components"}',
    ) ?? 0) >= 1,
    text,
  );
  const line = stdout
    .split("\n")
    .find(
      (l) =>
        l.includes("ANT-ERR-175") && l.includes("/?from=render-error-test"),
    );
  assert.ok(line, stdout);
  assert.match(line, /^\S+\s+ERROR\s/);
});

test("vitals_returns_204_phases_recorded_and_culprits_logged", async () => {
  const res = await fetch(`${site}/vitals/`, {
    method: "POST",
    body: JSON.stringify({
      pathname: "/login/",
      metrics: [
        {
          name: "INP",
          value: 304,
          target: "div.flex>div.w-10/12",
          phases: { input_delay: 4, processing: 250, presentation: 50 },
        },
        {
          name: "LCP",
          value: 532,
          target: "h1.mb-0",
          phases: {
            ttfb: 53,
            resource_load_delay: 0,
            resource_load_duration: 0,
            element_render_delay: 479,
          },
        },
      ],
    }),
  });
  assert.equal(res.status, 204);

  const text = await metrics();
  const series = (vital: string, phase: string) =>
    `ant_looking_pretty_web_vital_phase_seconds_sum{phase="${phase}",route="/login",vital="${vital}"}`;
  assert.equal(sample(text, series("INP", "processing")), 0.25, text);
  assert.equal(
    sample(text, series("LCP", "element_render_delay")),
    0.479,
    text,
  );
  // Selectors are any string a page makes, so they're logged, never labels.
  assert.ok(!text.includes("w-10/12"), text);
  const line = stdout
    .split("\n")
    .find((l) => l.includes("div.flex>div.w-10/12"));
  assert.ok(line, stdout);
  assert.match(line, /^\S+\s+INFO\s/);
  assert.match(line, /route=\/login/);
});

test("vitals_returns_400_unknown_phase", async () => {
  const res = await fetch(`${site}/vitals/`, {
    method: "POST",
    body: JSON.stringify({
      pathname: "/",
      metrics: [{ name: "CLS", value: 0.1, phases: { made_up: 1 } }],
    }),
  });
  assert.equal(res.status, 400);
  assert.ok(!(await metrics()).includes("made_up"));
});

test("vitals_returns_204_browser_errors_counted_by_route_and_logged", async () => {
  const res = await fetch(`${site}/vitals/`, {
    method: "POST",
    body: JSON.stringify({
      pathname: "/feed/",
      metrics: [],
      errors: [
        {
          kind: "error",
          message: "TypeError: ant.release is undefined",
          source: "/_next/static/chunks/app.js:1:200",
        },
        { kind: "unhandledrejection", message: "Failed to fetch" },
      ],
    }),
  });
  assert.equal(res.status, 204);

  const text = await metrics();
  assert.equal(
    sample(
      text,
      'ant_looking_pretty_browser_errors_total{kind="error",route="/feed"}',
    ),
    1,
    text,
  );
  assert.equal(
    sample(
      text,
      'ant_looking_pretty_browser_errors_total{kind="unhandledrejection",route="/feed"}',
    ),
    1,
    text,
  );
  const line = stdout
    .split("\n")
    .find((l) => l.includes("ant.release is undefined"));
  assert.ok(line, stdout);
  assert.match(line, /^\S+\s+WARN\s/);
  assert.match(line, /app\.js:1:200/);
});

test("page_returns_200_backend_calls_split_into_queued_waiting_and_download", async () => {
  const res = await fetch(`${site}/`);
  assert.equal(res.status, 200);
  await res.text();

  const text = await metrics();
  for (const phase of ["queued", "waiting", "download"]) {
    const series = `ant_looking_pretty_backend_request_phase_seconds_count{method="GET",path="/api/ants/released-ants",phase="${phase}"}`;
    assert.ok((sample(text, series) ?? 0) >= 1, `${series} in:\n${text}`);
  }
  assert.ok(
    (sample(text, "ant_looking_pretty_backend_connect_seconds_count") ?? 0) >=
      1,
    text,
  );
});

test("static_returns_200_counted_with_its_size", async () => {
  const page = await (await fetch(`${site}/`)).text();
  const script = page.match(/\/_next\/static\/[^"]+\.js/)?.[0];
  assert.ok(script, page);
  // Uncompressed, so the body's length is what crossed the wire.
  const res = await fetch(`${site}${script}`, {
    headers: { "Accept-Encoding": "identity" },
  });
  assert.equal(res.status, 200);
  const bytes = (await res.arrayBuffer()).byteLength;

  const text = await metrics();
  const labels = '{method="GET",route="/_next/static",status="200"}';
  assert.ok(
    (sample(
      text,
      `ant_looking_pretty_http_response_size_bytes_count${labels}`,
    ) ?? 0) >= 1,
    text,
  );
  // On the wire: the body and its headers.
  assert.ok(
    (sample(text, `ant_looking_pretty_http_response_size_bytes_sum${labels}`) ??
      0) >= bytes,
    text,
  );
  assert.ok(
    (sample(
      text,
      'ant_looking_pretty_http_response_size_bytes_count{method="GET",route="/",status="200"}',
    ) ?? 0) >= 1,
    text,
  );
  assert.ok(!text.includes('route="/metrics"'), text);
});

test("metrics_returns_200_event_loop_utilization", async () => {
  const text = await metrics();
  const utilization = sample(
    text,
    "ant_looking_pretty_nodejs_eventloop_utilization_ratio",
  );
  assert.ok(
    utilization !== undefined && utilization >= 0 && utilization <= 1,
    text,
  );
});

/** Each thing a page shows is asked for once, even when two components show it. */
test("page_returns_200_each_backend_path_asked_once", async () => {
  backendRequests.length = 0;
  const res = await fetch(`${site}/`);
  assert.equal(res.status, 200);
  await res.text();

  const paths = backendRequests.map((url) => url.split("?")[0]).sort();
  assert.deepEqual(paths, [
    "/api/ants/latest-ants",
    "/api/ants/released-ants",
    "/api/ants/total",
    "/api/users/user",
    "/api/version",
  ]);
  // Every released ant comes in one response.
  assert.ok(
    backendRequests.includes("/api/ants/released-ants"),
    String(backendRequests),
  );
});

/** A page waits for ant-on-the-web about once, not once per call one after another. */
test("page_returns_200_its_backend_calls_overlap", async () => {
  backendDelay = 200;
  try {
    // Warm, so the page's own first compile isn't in the time.
    await (await fetch(`${site}/`)).text();
    const start = performance.now();
    const res = await fetch(`${site}/`);
    assert.equal(res.status, 200);
    await res.text();
    const millis = performance.now() - start;
    assert.ok(
      millis < 450,
      `the page took ${Math.round(millis)}ms with 200ms calls`,
    );
  } finally {
    backendDelay = 0;
  }
});

/**
 * Pages come seconds apart, and a new connection to ant-on-the-web costs prod ~30ms: one page's
 * connections are still open for the next, past fetch's own 4s keep-alive.
 */
test("page_returns_200_reusing_backend_connections_seconds_later", async () => {
  const connects = async () =>
    (await metrics())
      .split("\n")
      .filter((l) =>
        l.startsWith("ant_looking_pretty_backend_connect_seconds_count"),
      )
      .reduce((total, l) => total + Number(l.split(" ")[1]), 0);
  await (await fetch(`${site}/`)).text();
  const opened = await connects();

  await new Promise((resolve) => setTimeout(resolve, 5000));
  const res = await fetch(`${site}/`);
  assert.equal(res.status, 200);
  await res.text();

  assert.equal(await connects(), opened);
});

/** A user's emails and phone numbers are theirs: the server's logs never have them. */
test("profile_returns_200_without_logging_the_users_contacts", async () => {
  const res = await fetch(`${site}/profile/`, {
    headers: { Cookie: "typesofants_auth=a-token" },
  });
  assert.equal(res.status, 200);
  const page = await res.text();
  assert.ok(page.includes("someone"), "the profile shows its user");

  // What the render logged arrives with it, or a moment after.
  await new Promise((resolve) => setTimeout(resolve, 200));
  assert.ok(!stdout.includes("someone@example.com"), stdout);
  assert.ok(!stdout.includes("+15555550123"), stdout);
});

/**
 * Every build names its server actions anew, so a tab opened before a deploy calls actions the
 * new server doesn't have, gets a 404, and its page never updates. The site has none.
 */
test("build_has_no_server_actions_a_deploy_would_break", async () => {
  const { readFileSync } = await import("node:fs");
  const manifest = JSON.parse(
    readFileSync(
      join(STANDALONE, ".next/server/server-reference-manifest.json"),
      "utf8",
    ),
  );
  assert.deepEqual(Object.keys(manifest.node), []);
  assert.deepEqual(Object.keys(manifest.edge), []);
});

/** A backend call's sums and counts, as the series of `name` for GET `path` with `labels`. */
function callSeries(name: string, path: string, labels = "") {
  const all = `{method="GET",path="${path}"${labels}}`;
  return {
    sum: (text: string) => sample(text, `${name}_sum${all}`) ?? 0,
    count: (text: string) => sample(text, `${name}_count${all}`) ?? 0,
  };
}

/**
 * The event loop reads a response only when it's done with the JavaScript it's running: while
 * it's busy, an answer that's arrived waits. Every moment of a call's wait is one or the other.
 */
test("page_returns_200_backend_wait_split_into_event_loop_busy_and_idle", async () => {
  const name = `ant_looking_pretty_backend_request_waiting_seconds`;
  const waiting = callSeries(
    `ant_looking_pretty_backend_request_phase_seconds`,
    "/api/version",
    ',phase="waiting"',
  );
  const busy = callSeries(name, "/api/version", ',loop="busy"');
  const idle = callSeries(name, "/api/version", ',loop="idle"');
  const before = await metrics();

  backendDelay = 400;
  try {
    const res = await fetch(`${site}/`);
    assert.equal(res.status, 200);
    await res.text();
  } finally {
    backendDelay = 0;
  }

  const text = await metrics();
  const delta = (s: { sum: (t: string) => number }) =>
    s.sum(text) - s.sum(before);
  assert.equal(waiting.count(text) - waiting.count(before), 1, text);
  assert.equal(busy.count(text) - busy.count(before), 1, text);
  assert.ok(
    Math.abs(delta(busy) + delta(idle) - delta(waiting)) < 1e-3,
    `busy ${delta(busy)}s and idle ${delta(idle)}s of waiting ${delta(waiting)}s`,
  );
  // Nothing else was rendering: the loop sat idle, waiting on ant-on-the-web.
  assert.ok(delta(idle) >= 0.38, `idle ${delta(idle)}s`);
});

test("page_returns_200_backend_wait_behind_rendering_counted_as_loop_busy", async () => {
  const busy = callSeries(
    `ant_looking_pretty_backend_request_waiting_seconds`,
    "/api/version",
    ',loop="busy"',
  );
  const before = await metrics();

  // Released ants come back at once and take long to render, the version comes back meanwhile.
  releasedAnts = 30000;
  releasedBody(releasedAnts);
  pathDelays["/api/version"] = 20;
  try {
    const res = await fetch(`${site}/`);
    assert.equal(res.status, 200);
    await res.text();
  } finally {
    releasedAnts = 2;
    delete pathDelays["/api/version"];
  }

  const text = await metrics();
  const took = busy.sum(text) - busy.sum(before);
  // React renders in pieces of ~20ms and reads what's arrived between them, so the version waits
  // out whichever piece it arrived during.
  assert.ok(took >= 0.005, `busy ${took}s`);
});

test("page_returns_200_backend_calls_timed_as_the_backend_says", async () => {
  const handler = callSeries(
    `ant_looking_pretty_backend_request_handler_seconds`,
    "/api/ants/total",
  );
  const before = await metrics();

  const res = await fetch(`${site}/`);
  assert.equal(res.status, 200);
  await res.text();

  const text = await metrics();
  const calls = handler.count(text) - handler.count(before);
  assert.equal(calls, 1, text);
  assert.ok(
    Math.abs(handler.sum(text) - handler.sum(before) - HANDLER_MILLIS / 1000) <
      1e-9,
    text,
  );
});

test("page_returns_200_logs_each_backend_call_split_into_its_parts", async () => {
  const res = await fetch(`${site}/?from=backend-log-test`);
  assert.equal(res.status, 200);
  await res.text();

  const find = () =>
    stdout
      .split("\n")
      .find(
        (l) =>
          l.includes("ant_looking_pretty::backend") &&
          l.includes("/api/ants/latest-ants"),
      );
  await until(async () => find() !== undefined, "a backend call's log line");
  const line = find() ?? "";
  const ms = "\\d+\\.\\d";
  assert.match(
    line,
    new RegExp(
      `GET http://127\\.0\\.0\\.1:\\d+/api/ants/latest-ants status=200 latency=${ms} ms ` +
        `queued=${ms} waiting=${ms} loop_busy=${ms} loop_idle=${ms} handler=7\\.5 download=${ms} ms$`,
    ),
  );
});
