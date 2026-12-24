import { AsyncLocalStorage } from "node:async_hooks";
import { subscribe } from "node:diagnostics_channel";
import { readFileSync } from "node:fs";
import {
  createServer,
  type IncomingMessage,
  Server,
  type ServerResponse,
} from "node:http";
import type { Socket } from "node:net";
import { join } from "node:path";
import { performance } from "node:perf_hooks";
import {
  AlwaysOnSampler,
  NodeTracerProvider,
  type ReadableSpan,
  type Span,
  type SpanProcessor,
} from "@opentelemetry/sdk-trace-node";
import {
  collectDefaultMetrics,
  Counter,
  exponentialBuckets,
  Gauge,
  Histogram,
  Registry,
} from "prom-client";
import * as z from "zod/mini";
import { BackendRecorder, TELEMETRY } from "./backend";
import { log } from "./log";

/**
 * Every metric is named after the service like ant_library's Telemetry, and the HTTP ones are
 * named the same as every Rust service's, so one query covers all of them.
 */
const PREFIX = "ant_looking_pretty_";

/** The span Next.js opens around each request it answers, see next/dist/server/base-server. */
const REQUEST_SPAN = "BaseServer.handleRequest";

/**
 * 5ms to 10s, each bucket sqrt(2) above the last, like ant_library's seconds_histogram. A quantile
 * interpolates within one bucket, so it's off by at most that: doubling buckets made a 680ms page
 * read as 0.88s.
 */
const REQUEST_BUCKETS = exponentialBuckets(
  0.005,
  Math.SQRT2,
  Math.ceil(Math.log2(10 / 0.005) * 2) + 1,
);

/**
 * 0.5ms to 10s, sqrt(2) apart like REQUEST_BUCKETS, for the parts of a backend call: on one host
 * a call's network and its handler can each take a few milliseconds, below REQUEST_BUCKETS' 5ms.
 */
const CALL_BUCKETS = exponentialBuckets(
  0.0005,
  Math.SQRT2,
  Math.ceil(Math.log2(10 / 0.0005) * 2) + 1,
);

/**
 * The uptime probes, ant-just-checking-in's blackbox_exporter, which sends its default User-Agent,
 * "Blackbox-Exporter/<version>". They load the home page every few seconds, each time after the
 * server idled, so their pages are counted apart from visitors'.
 */
const PROBE_USER_AGENT = "Blackbox-Exporter/";

type Client = "probe" | "visitor";

function clientOf(userAgent: string | undefined): Client {
  return userAgent?.startsWith(PROBE_USER_AGENT) ? "probe" : "visitor";
}

/** What a request's telemetry knows about it while it's answered: who asked, and its backend calls. */
type RequestRecord = {
  client: Client;
  /** Each call to ant-on-the-web, from its start to its end, by performance.now(). */
  backendCalls: { start: number; end?: number }[];
};

/**
 * The request a span or backend call belongs to. Node.js reads a request, publishes it, and calls
 * Next.js's handler all in one go, so a record entered then is the one everything that request
 * does sees, its spans and fetches too.
 */
const requests = new AsyncLocalStorage<RequestRecord>();

/** Milliseconds within [from, to] that one or more calls covered, each overlap counted once. */
function coveredMillis(
  calls: RequestRecord["backendCalls"],
  from: number,
  to: number,
): number {
  const spans = calls
    .map(({ start, end }) => [Math.max(start, from), Math.min(end ?? to, to)])
    .filter(([start, end]) => end > start)
    .sort((a, b) => a[0] - b[0]);
  let covered = 0;
  let reached = from;
  for (const [start, end] of spans) {
    if (end <= reached) continue;
    covered += end - Math.max(start, reached);
    reached = end;
  }
  return covered;
}
/** 64 bytes to 1GiB, like ant_library's. */
const RESPONSE_SIZE_BUCKETS = exponentialBuckets(64, 4, 13);

/** Around web.dev's thresholds: FCP is good under 1.8s, LCP under 2.5s, INP under 200ms. */
const VITAL_SECONDS_BUCKETS = [
  0.05, 0.1, 0.2, 0.5, 0.8, 1, 1.8, 2.5, 4, 6, 10, 20,
];
/** A vital's parts are often a few milliseconds. */
const PHASE_SECONDS_BUCKETS = [0.005, 0.01, 0.025, ...VITAL_SECONDS_BUCKETS];
/** CLS is good under 0.1 and poor over 0.25. */
const CLS_BUCKETS = [0.01, 0.05, 0.1, 0.25, 0.5, 1];
/** 1KiB to 64MiB. */
const DOCUMENT_BUCKETS = exponentialBuckets(1024, 4, 9);

/** The parts web-vitals' attribution build splits each vital into, see app/WebVitals.tsx. */
const PHASES: Record<string, readonly string[]> = {
  TTFB: ["waiting", "cache", "dns", "connection", "request"],
  FCP: ["ttfb", "first_byte_to_fcp"],
  LCP: [
    "ttfb",
    "resource_load_delay",
    "resource_load_duration",
    "element_render_delay",
  ],
  INP: ["input_delay", "processing", "presentation"],
  CLS: [],
  DocumentSize: [],
};

/** What the browser beacons to /vitals/, see app/WebVitals.tsx. */
const millis = () => z.number().check(z.nonnegative(), z.lte(1e9));

export const vitalsSchema = z.object({
  pathname: z.string().check(z.maxLength(2048)),
  metrics: z
    .array(
      z
        .object({
          name: z.enum(["TTFB", "FCP", "LCP", "INP", "CLS", "DocumentSize"]),
          value: millis(),
          // The element that was the vital's culprit, as a CSS selector.
          target: z.optional(z.string().check(z.maxLength(300))),
          // Milliseconds, by the vital's own parts.
          phases: z.optional(z.record(z.string(), millis())),
        })
        .check(
          z.refine(
            (m) =>
              Object.keys(m.phases ?? {}).every((p) =>
                PHASES[m.name].includes(p),
              ),
            "a phase the vital doesn't have",
          ),
        ),
    )
    .check(z.maxLength(10)),
  errors: z.optional(
    z
      .array(
        z.object({
          kind: z.enum(["error", "unhandledrejection"]),
          message: z.string().check(z.maxLength(1000)),
          source: z.optional(z.string().check(z.maxLength(1000))),
        }),
      )
      .check(z.maxLength(10)),
  ),
});

type Vitals = z.infer<typeof vitalsSchema>;

/** What Next.js tells onRequestError about the request, see instrumentation.ts. */
export type FailedRequest = { path: string; method: string };
export type FailedRender = {
  routePath: string;
  routeType: string;
  renderSource?: string;
};

/**
 * The app route a browser's path is a page of, like "/im/[profile]" for "/im/someone/". Anything
 * else is "unmatched": a label never takes a path a visitor made up.
 */
export function routeOf(pathname: string, routes: readonly string[]): string {
  const path = pathname.length > 1 ? pathname.replace(/\/+$/, "") : pathname;
  // A page's own path wins over a dynamic route that would also match it.
  const ordered = [...routes].sort(
    (a, b) => Number(a.includes("[")) - Number(b.includes("[")),
  );
  for (const route of ordered) {
    const pattern = route
      .split("/")
      .map((segment) =>
        /^\[[^\]]+\]$/.test(segment)
          ? "[^/]+"
          : segment.replace(/[.*+?^${}()|[\]\\]/g, "\\$&"),
      )
      .join("/");
    if (new RegExp(`^${pattern}$`).test(path)) return route;
  }
  return "unmatched";
}

/** The pages and route handlers this build has, from the manifest next build writes. */
function appRoutes(): string[] {
  try {
    const manifest = JSON.parse(
      readFileSync(
        join(process.cwd(), ".next/app-path-routes-manifest.json"),
        "utf8",
      ),
    ) as Record<string, string>;
    return Object.entries(manifest)
      .filter(([file]) => file.endsWith("/page") || file.endsWith("/route"))
      .map(([, route]) => route)
      .filter((route) => !route.startsWith("/_"));
  } catch (e) {
    log.warn(
      "ant_looking_pretty::telemetry",
      `ANT-ERR-173: no routes manifest, vitals are unmatched: ${e}`,
    );
    return [];
  }
}

/** One line of a string a browser sent, for a log line. */
function oneLine(text: string): string {
  return text.replace(/[\r\n\t]+/g, " ");
}

export class Telemetry implements BackendRecorder {
  readonly registry = new Registry();
  private routes: string[];

  private requests = new Counter({
    name: `${PREFIX}http_requests_total`,
    help: "HTTP requests, by method, matched route, status and client, probe or visitor.",
    labelNames: ["method", "route", "status", "client"],
    registers: [this.registry],
  });
  private duration = new Histogram({
    name: `${PREFIX}http_request_duration_seconds`,
    help: "Seconds to answer an HTTP request, by method, matched route, status and client, probe or visitor.",
    labelNames: ["method", "route", "status", "client"],
    buckets: REQUEST_BUCKETS,
    registers: [this.registry],
  });
  private outsideBackend = new Histogram({
    name: `${PREFIX}http_request_outside_backend_seconds`,
    help:
      "Seconds of answering an HTTP request not spent waiting on ant-on-the-web: the server's own " +
      "work, like rendering. By method, matched route, status and client, probe or visitor.",
    labelNames: ["method", "route", "status", "client"],
    buckets: REQUEST_BUCKETS,
    registers: [this.registry],
  });
  private inFlight = new Gauge({
    name: `${PREFIX}http_requests_in_flight`,
    help: "HTTP requests being answered right now, by method. The route is only known once it's answered.",
    labelNames: ["method"],
    registers: [this.registry],
  });
  private responseSize = new Histogram({
    name: `${PREFIX}http_response_size_bytes`,
    help: "Bytes sent per HTTP response on the wire, headers too, by method, route and status. Static files are /_next/static.",
    labelNames: ["method", "route", "status"],
    buckets: RESPONSE_SIZE_BUCKETS,
    registers: [this.registry],
  });
  private renderErrors = new Counter({
    name: `${PREFIX}render_errors_total`,
    help: "Errors Next.js reported while answering, by route, kind of route and what was rendering.",
    labelNames: ["route", "route_type", "source"],
    registers: [this.registry],
  });
  private backendRequests = new Counter({
    name: `${PREFIX}backend_requests_total`,
    help: "Calls to ant-on-the-web while rendering, by method, path and status.",
    labelNames: ["method", "path", "status"],
    registers: [this.registry],
  });
  private backendDuration = new Histogram({
    name: `${PREFIX}backend_request_duration_seconds`,
    help: "Seconds a call to ant-on-the-web took while rendering, by method, path and status.",
    labelNames: ["method", "path", "status"],
    buckets: REQUEST_BUCKETS,
    registers: [this.registry],
  });
  private backendPhase = new Histogram({
    name: `${PREFIX}backend_request_phase_seconds`,
    help:
      "Seconds of a call to ant-on-the-web, by method, path and phase, one after another: queued " +
      "before its request is written, waiting from then until its headers are read, and " +
      "downloading its body.",
    labelNames: ["method", "path", "phase"],
    buckets: CALL_BUCKETS,
    registers: [this.registry],
  });
  private backendWaiting = new Histogram({
    name: `${PREFIX}backend_request_waiting_seconds`,
    help:
      "Seconds of a call to ant-on-the-web's waiting phase, by method, path and what the event " +
      "loop did meanwhile: busy running JavaScript, when an answer that's arrived waits to be " +
      "read, or idle, waiting on the network and ant-on-the-web.",
    labelNames: ["method", "path", "loop"],
    buckets: CALL_BUCKETS,
    registers: [this.registry],
  });
  private backendHandler = new Histogram({
    name: `${PREFIX}backend_request_handler_seconds`,
    help:
      "Seconds ant-on-the-web's handler took for a call, as its Server-Timing says, by method " +
      "and path. The rest of the call's waiting is the network, the kernel and this event loop.",
    labelNames: ["method", "path"],
    buckets: CALL_BUCKETS,
    registers: [this.registry],
  });
  private backendConnect = new Histogram({
    name: `${PREFIX}backend_connect_seconds`,
    help: "Seconds to open a new connection to ant-on-the-web. Calls on kept-alive connections open none.",
    buckets: REQUEST_BUCKETS,
    registers: [this.registry],
  });
  private vitals: Record<Vitals["metrics"][number]["name"], Histogram> = {
    TTFB: this.vital(
      "web_vital_ttfb_seconds",
      "Time to first byte",
      VITAL_SECONDS_BUCKETS,
    ),
    FCP: this.vital(
      "web_vital_fcp_seconds",
      "First contentful paint",
      VITAL_SECONDS_BUCKETS,
    ),
    LCP: this.vital(
      "web_vital_lcp_seconds",
      "Largest contentful paint",
      VITAL_SECONDS_BUCKETS,
    ),
    INP: this.vital(
      "web_vital_inp_seconds",
      "Interaction to next paint",
      VITAL_SECONDS_BUCKETS,
    ),
    CLS: this.vital(
      "web_vital_cls",
      "Cumulative layout shift, unitless",
      CLS_BUCKETS,
    ),
    DocumentSize: this.vital(
      "web_document_size_bytes",
      "Bytes of the page's HTML document, decoded",
      DOCUMENT_BUCKETS,
    ),
  };
  private vitalPhase = new Histogram({
    name: `${PREFIX}web_vital_phase_seconds`,
    help: "Seconds of each part of a vital, as visitors' browsers measured it, by vital, part and route.",
    labelNames: ["phase", "route", "vital"],
    buckets: PHASE_SECONDS_BUCKETS,
    registers: [this.registry],
  });
  private browserErrors = new Counter({
    name: `${PREFIX}browser_errors_total`,
    help: "Uncaught errors and unhandled rejections in visitors' browsers, by kind and route.",
    labelNames: ["kind", "route"],
    registers: [this.registry],
  });

  constructor(version: string, routes: string[]) {
    this.routes = routes;
    collectDefaultMetrics({ register: this.registry, prefix: PREFIX });
    new Gauge({
      name: `${PREFIX}build_info`,
      help: "The running build.",
      labelNames: ["version"],
      registers: [this.registry],
    }).set({ version }, 1);

    // How busy the event loop was since the last scrape: near 1 is a server that can't keep up,
    // before its lag shows it.
    let last = performance.eventLoopUtilization();
    new Gauge({
      name: `${PREFIX}nodejs_eventloop_utilization_ratio`,
      help: "Share of time the event loop was busy since the last scrape.",
      registers: [this.registry],
      collect() {
        const now = performance.eventLoopUtilization();
        this.set(performance.eventLoopUtilization(now, last).utilization);
        last = now;
      },
    });
  }

  private vital(name: string, what: string, buckets: number[]): Histogram {
    return new Histogram({
      name: `${PREFIX}${name}`,
      help: `${what}, as visitors' browsers measured it, by route.`,
      labelNames: ["route"],
      buckets,
      registers: [this.registry],
    });
  }

  recordBackend(method: string, path: string, status: string, seconds: number) {
    this.backendRequests.inc({ method, path, status });
    this.backendDuration.observe({ method, path, status }, seconds);
  }

  recordBackendPhase(
    method: string,
    path: string,
    phase: "queued" | "waiting" | "download",
    seconds: number,
  ) {
    this.backendPhase.observe({ method, path, phase }, seconds);
  }

  recordBackendWaiting(
    method: string,
    path: string,
    loop: "busy" | "idle",
    seconds: number,
  ) {
    this.backendWaiting.observe({ method, path, loop }, seconds);
  }

  recordBackendHandler(method: string, path: string, seconds: number) {
    this.backendHandler.observe({ method, path }, seconds);
  }

  recordBackendConnect(seconds: number) {
    this.backendConnect.observe(seconds);
  }

  /** A response the server sent, static files too, by the route its path is. */
  recordResponse(method: string, url: string, status: number, bytes: number) {
    const pathname = url.split("?")[0];
    const route = pathname.startsWith("/_next/static/")
      ? "/_next/static"
      : routeOf(pathname, this.routes);
    this.responseSize.observe({ method, route, status: String(status) }, bytes);
  }

  recordRenderError(
    err: unknown,
    request: FailedRequest,
    context: FailedRender,
  ) {
    this.renderErrors.inc({
      route: context.routePath,
      route_type: context.routeType,
      source: context.renderSource ?? "none",
    });
    const digest = (err as { digest?: string })?.digest;
    log.error(
      "ant_looking_pretty",
      `ANT-ERR-175: ${request.method} ${request.path} failed in ${context.routeType} ${context.routePath}` +
        `${context.renderSource ? ` (${context.renderSource})` : ""}: ${oneLine(String(err))}` +
        `${digest ? ` digest=${digest}` : ""}`,
    );
  }

  /** One beacon: its metrics in seconds where the browser measured milliseconds, and errors. */
  recordVitals(vitals: Vitals) {
    const route = routeOf(vitals.pathname, this.routes);
    const culprits: string[] = [];
    for (const { name, value, target, phases } of vitals.metrics) {
      const unitless = name === "CLS" || name === "DocumentSize";
      this.vitals[name].observe({ route }, unitless ? value : value / 1000);
      for (const [phase, millis] of Object.entries(phases ?? {})) {
        this.vitalPhase.observe({ phase, route, vital: name }, millis / 1000);
      }
      if (target !== undefined || phases !== undefined) {
        const parts = Object.entries(phases ?? {})
          .map(([phase, millis]) => `${phase}=${Math.round(millis)}`)
          .join(" ");
        culprits.push(
          `${name}=${unitless ? value : `${Math.round(value)} ms`}` +
            (target ? ` target=${oneLine(target)}` : "") +
            (parts ? ` (${parts})` : ""),
        );
      }
    }
    if (culprits.length > 0) {
      log.info(
        "ant_looking_pretty::vitals",
        `vitals{route=${route} path=${oneLine(vitals.pathname)}}: ${culprits.join(", ")}`,
      );
    }
    for (const { kind, message, source } of vitals.errors ?? []) {
      this.browserErrors.inc({ kind, route });
      log.warn(
        "ant_looking_pretty::browser",
        `browser{route=${route} kind=${kind}}: ${oneLine(message)}` +
          (source ? ` at ${oneLine(source)}` : ""),
      );
    }
  }

  /**
   * Counts, times and logs every request Next.js answers, from the span it opens around it, and
   * how much of that time wasn't spent waiting on ant-on-the-web.
   */
  spanProcessor(): SpanProcessor {
    const isRequest = (span: Span | ReadableSpan) =>
      span.attributes["next.span_type"] === REQUEST_SPAN;
    // A span's request, and when it started by performance.now(), which backend calls are timed by.
    const started = new WeakMap<
      object,
      { record?: RequestRecord; at: number }
    >();
    return {
      onStart: (span) => {
        if (!isRequest(span)) return;
        started.set(span, {
          record: requests.getStore(),
          at: performance.now(),
        });
        this.inFlight.inc({ method: method(span) });
      },
      onEnd: (span) => {
        if (!isRequest(span)) return;
        const start = started.get(span);
        const labels = {
          method: method(span),
          // Next.js sets it to the matched app route, like "/im/[profile]", never the path.
          route: String(span.attributes["http.route"] ?? "unmatched"),
          status: String(span.attributes["http.status_code"] ?? 0),
          // Every request Node.js's server read has a record, see watchNode.
          client: start?.record?.client ?? "unknown",
        };
        const seconds = span.duration[0] + span.duration[1] / 1e9;
        const backendMillis =
          start?.record === undefined
            ? 0
            : coveredMillis(
                start.record.backendCalls,
                start.at,
                start.at + seconds * 1000,
              );
        this.inFlight.dec({ method: labels.method });
        this.requests.inc(labels);
        this.duration.observe(labels, seconds);
        this.outsideBackend.observe(
          labels,
          Math.max(0, seconds - backendMillis / 1000),
        );
        log.info(
          "ant_looking_pretty",
          `request{method=${labels.method} route=${labels.route} uri=${span.attributes["http.target"]} client=${labels.client}}: ` +
            `finished processing request latency=${Math.round(seconds * 1000)} ms ` +
            `backend=${Math.round(backendMillis)} ms status=${labels.status}`,
        );
      },
      forceFlush: () => Promise.resolve(),
      shutdown: () => Promise.resolve(),
    };
  }

  /** `GET /metrics` on its own port: the gateway only routes to the primary port. */
  serve(port: number): Server {
    const server = createServer(async (req, res) => {
      if (req.method !== "GET" || req.url !== "/metrics") {
        res.writeHead(404).end();
        return;
      }
      res.writeHead(200, { "Content-Type": this.registry.contentType });
      res.end(await this.registry.metrics());
    });
    server.listen(port, "0.0.0.0", () =>
      log.info(
        "ant_looking_pretty::telemetry",
        `Serving metrics on 0.0.0.0:${port}`,
      ),
    );
    return server;
  }
}

function method(span: Span | ReadableSpan): string {
  return String(span.attributes["http.method"] ?? "UNKNOWN");
}

type ServerMessage = {
  request: IncomingMessage;
  response: ServerResponse;
  socket: Socket;
  server: Server;
};
type UndiciRequest = { method: string; origin: string; path: string };
type UndiciResponse = { statusCode: number; headers: (Buffer | string)[] };
type EventLoopUtilization = ReturnType<typeof performance.eventLoopUtilization>;

/** One backend call's moments, by performance.now(), and what's known of it so far. */
type UndiciCall = {
  start: number;
  /** The event loop's use when its request was written, to tell what it did while waiting. */
  sent?: { at: number; loop: EventLoopUtilization };
  headers?: number;
  status?: number;
  /** The waiting phase, in milliseconds: the loop busy, and the rest idle. */
  busy?: number;
  idle?: number;
  /** What ant-on-the-web's Server-Timing says its handler took, in milliseconds. */
  handler?: number;
  /** The page's request's record of this call, when it's made while answering one. */
  call: { start: number; end?: number };
};

/** The milliseconds `handler;dur=` says in a response's Server-Timing, like ant_library sends. */
function handlerMillis(headers: (Buffer | string)[]): number | undefined {
  for (let i = 0; i + 1 < headers.length; i += 2) {
    if (String(headers[i]).toLowerCase() !== "server-timing") continue;
    const dur = /(?:^|,)\s*handler;dur=([\d.]+)/.exec(String(headers[i + 1]));
    if (dur !== null) return Number(dur[1]);
  }
  return undefined;
}

/** A backend call's milliseconds in its log line, or `-` when it never got that far. */
function callMillis(ms: number | undefined): string {
  return ms === undefined ? "-" : ms.toFixed(1);
}

/** One line for each backend call, split into its parts, which add up to its latency. */
function logCall(
  request: UndiciRequest,
  call: UndiciCall,
  end: number,
  outcome: string,
) {
  const waitingFrom = call.sent?.at ?? call.start;
  log.info(
    "ant_looking_pretty::backend",
    `${request.method} ${request.origin}${request.path} ${outcome} ` +
      `latency=${callMillis(end - call.start)} ms ` +
      `queued=${callMillis(call.sent && call.sent.at - call.start)} ` +
      `waiting=${callMillis(call.headers && call.headers - waitingFrom)} ` +
      `loop_busy=${callMillis(call.busy)} loop_idle=${callMillis(call.idle)} ` +
      `handler=${callMillis(call.handler)} ` +
      `download=${callMillis(call.headers && end - call.headers)} ms`,
  );
}

type UndiciConnect = { connectParams: { hostname: string; port: string } };

/**
 * Node.js publishes its HTTP server's and fetch's (undici's) progress on diagnostics channels:
 * every response's size, static files too, and each backend call's parts.
 */
function watchNode(telemetry: Telemetry, metricsServer: Server | undefined) {
  // A socket serves one request after another, so a response's bytes are what it adds.
  const written = new WeakMap<ServerResponse, number>();
  subscribe("http.server.request.start", (message) => {
    const { request, response, socket, server } = message as ServerMessage;
    if (server === metricsServer) return;
    written.set(response, socket.bytesWritten);
    // For the rest of reading this request, Next.js's handler included, and all it goes on to do.
    requests.enterWith({
      client: clientOf(request.headers["user-agent"]),
      backendCalls: [],
    });
  });
  subscribe("http.server.response.finish", (message) => {
    const { request, response, socket } = message as ServerMessage;
    const before = written.get(response);
    if (before === undefined) return;
    telemetry.recordResponse(
      request.method ?? "UNKNOWN",
      request.url ?? "",
      response.statusCode,
      socket.bytesWritten - before,
    );
  });

  const calls = new WeakMap<UndiciRequest, UndiciCall>();
  const ended = (request: UndiciRequest, at: number) => {
    const call = calls.get(request)?.call;
    if (call !== undefined) call.end = at;
  };
  const label = (request: UndiciRequest) => ({
    method: request.method,
    path: request.path.split("?")[0],
  });
  subscribe("undici:request:create", (message) => {
    const start = performance.now();
    const call = { start };
    requests.getStore()?.backendCalls.push(call);
    calls.set((message as { request: UndiciRequest }).request, {
      start,
      call,
    });
  });
  subscribe("undici:client:sendHeaders", (message) => {
    const { request } = message as { request: UndiciRequest };
    const call = calls.get(request);
    if (call === undefined) return;
    call.sent = {
      at: performance.now(),
      loop: performance.eventLoopUtilization(),
    };
    const { method, path } = label(request);
    telemetry.recordBackendPhase(
      method,
      path,
      "queued",
      (call.sent.at - call.start) / 1000,
    );
  });
  subscribe("undici:request:error", (message) => {
    const { request, error } = message as {
      request: UndiciRequest;
      error: Error;
    };
    const call = calls.get(request);
    const at = performance.now();
    if (call !== undefined) {
      logCall(
        request,
        call,
        at,
        `status=error error=${oneLine(String(error))}`,
      );
    }
    ended(request, at);
    calls.delete(request);
  });
  subscribe("undici:request:headers", (message) => {
    const { request, response } = message as {
      request: UndiciRequest;
      response: UndiciResponse;
    };
    const call = calls.get(request);
    if (call === undefined) return;
    call.headers = performance.now();
    call.status = response.statusCode;
    const { method, path } = label(request);
    const waiting = call.headers - (call.sent?.at ?? call.start);
    telemetry.recordBackendPhase(method, path, "waiting", waiting / 1000);
    if (call.sent !== undefined) {
      // The JavaScript run since it was sent, this callback's own up to now included.
      const { active } = performance.eventLoopUtilization(call.sent.loop);
      call.busy = Math.min(active, waiting);
      call.idle = waiting - call.busy;
      telemetry.recordBackendWaiting(method, path, "busy", call.busy / 1000);
      telemetry.recordBackendWaiting(method, path, "idle", call.idle / 1000);
    }
    call.handler = handlerMillis(response.headers);
    if (call.handler !== undefined) {
      telemetry.recordBackendHandler(method, path, call.handler / 1000);
    }
  });
  subscribe("undici:request:trailers", (message) => {
    const { request } = message as { request: UndiciRequest };
    const call = calls.get(request);
    if (call?.headers === undefined) return;
    const at = performance.now();
    const { method, path } = label(request);
    telemetry.recordBackendPhase(
      method,
      path,
      "download",
      (at - call.headers) / 1000,
    );
    logCall(request, call, at, `status=${call.status}`);
    ended(request, at);
    calls.delete(request);
  });

  // undici publishes a new connectParams to each, so connections are matched by where they go,
  // oldest first.
  const connecting = new Map<string, number[]>();
  const destination = ({ connectParams }: UndiciConnect) =>
    `${connectParams.hostname}:${connectParams.port}`;
  subscribe("undici:client:beforeConnect", (message) => {
    const key = destination(message as UndiciConnect);
    connecting.set(key, [...(connecting.get(key) ?? []), performance.now()]);
  });
  subscribe("undici:client:connected", (message) => {
    const key = destination(message as UndiciConnect);
    const [start, ...rest] = connecting.get(key) ?? [];
    connecting.set(key, rest);
    if (start !== undefined) {
      telemetry.recordBackendConnect((performance.now() - start) / 1000);
    }
  });
  subscribe("undici:client:connectError", (message) => {
    const key = destination(message as UndiciConnect);
    connecting.set(key, (connecting.get(key) ?? []).slice(1));
  });
}

/**
 * This process's telemetry. Next.js bundles instrumentation and each route on their own, so the
 * one instance lives on globalThis, where backend.ts finds it too.
 */
export function telemetry(): Telemetry {
  const global = globalThis as { [TELEMETRY]?: Telemetry };
  global[TELEMETRY] ??= new Telemetry(
    process.env.VERSION ?? "unknown",
    appRoutes(),
  );
  return global[TELEMETRY];
}

/**
 * Has Next.js's spans and Node.js's channels reach the telemetry, and serves it. Every span is
 * sampled: a visitor's traceparent header saying otherwise would hide their request.
 */
export function startTelemetry() {
  const instance = telemetry();
  new NodeTracerProvider({
    sampler: new AlwaysOnSampler(),
    spanProcessors: [instance.spanProcessor()],
  }).register();

  const port = Number(process.env.METRICS_PORT);
  let metricsServer: Server | undefined;
  if (Number.isInteger(port) && port > 0) {
    metricsServer = instance.serve(port);
  } else {
    log.warn(
      "ant_looking_pretty::telemetry",
      "ANT-ERR-174: no METRICS_PORT, declare ports.metrics in anthill.json; metrics aren't served",
    );
  }
  watchNode(instance, metricsServer);
}
