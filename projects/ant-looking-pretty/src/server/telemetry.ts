import { readFileSync } from "node:fs";
import { createServer, Server } from "node:http";
import { join } from "node:path";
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
import { z } from "zod";
import { BackendRecorder, TELEMETRY } from "./backend";
import { log } from "./log";

/**
 * Every metric is named after the service like ant_library's Telemetry, and the HTTP ones are
 * named the same as every Rust service's, so one query covers all of them.
 */
const PREFIX = "ant_looking_pretty_";

/** The span Next.js opens around each request it answers, see next/dist/server/base-server. */
const REQUEST_SPAN = "BaseServer.handleRequest";

/** 5ms to about 10s, like ant_library's. */
const REQUEST_BUCKETS = exponentialBuckets(0.005, 2, 12);

/** Around web.dev's thresholds: FCP is good under 1.8s, LCP under 2.5s, INP under 200ms. */
const VITAL_SECONDS_BUCKETS = [
  0.05, 0.1, 0.2, 0.5, 0.8, 1, 1.8, 2.5, 4, 6, 10, 20,
];
/** CLS is good under 0.1 and poor over 0.25. */
const CLS_BUCKETS = [0.01, 0.05, 0.1, 0.25, 0.5, 1];
/** 1KiB to 64MiB. */
const DOCUMENT_BUCKETS = exponentialBuckets(1024, 4, 9);

/** What the browser beacons to /vitals/, see app/WebVitals.tsx. */
export const vitalsSchema = z.object({
  pathname: z.string().max(2048),
  metrics: z
    .array(
      z.object({
        name: z.enum(["TTFB", "FCP", "LCP", "INP", "CLS", "DocumentSize"]),
        value: z.number().nonnegative().max(1e9),
      }),
    )
    .max(10),
});

type Vitals = z.infer<typeof vitalsSchema>;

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

/** The pages this build has, from the manifest next build writes next to the server. */
function pageRoutes(): string[] {
  try {
    const manifest = JSON.parse(
      readFileSync(
        join(process.cwd(), ".next/app-path-routes-manifest.json"),
        "utf8",
      ),
    ) as Record<string, string>;
    return Object.entries(manifest)
      .filter(([file]) => file.endsWith("/page"))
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

export class Telemetry implements BackendRecorder {
  readonly registry = new Registry();
  private routes: string[];

  private requests = new Counter({
    name: `${PREFIX}http_requests_total`,
    help: "HTTP requests, by method, matched route and status.",
    labelNames: ["method", "route", "status"],
    registers: [this.registry],
  });
  private duration = new Histogram({
    name: `${PREFIX}http_request_duration_seconds`,
    help: "Seconds to answer an HTTP request, by method, matched route and status.",
    labelNames: ["method", "route", "status"],
    buckets: REQUEST_BUCKETS,
    registers: [this.registry],
  });
  private inFlight = new Gauge({
    name: `${PREFIX}http_requests_in_flight`,
    help: "HTTP requests being answered right now, by method. The route is only known once it's answered.",
    labelNames: ["method"],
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

  constructor(version: string, routes: string[]) {
    this.routes = routes;
    collectDefaultMetrics({ register: this.registry, prefix: PREFIX });
    new Gauge({
      name: `${PREFIX}build_info`,
      help: "The running build.",
      labelNames: ["version"],
      registers: [this.registry],
    }).set({ version }, 1);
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

  /** One beacon's metrics, in seconds where the browser measured milliseconds. */
  recordVitals(vitals: Vitals) {
    const route = routeOf(vitals.pathname, this.routes);
    for (const { name, value } of vitals.metrics) {
      const scaled =
        name === "CLS" || name === "DocumentSize" ? value : value / 1000;
      this.vitals[name].observe({ route }, scaled);
    }
  }

  /** Counts, times and logs every request Next.js answers, from the span it opens around it. */
  spanProcessor(): SpanProcessor {
    const isRequest = (span: Span | ReadableSpan) =>
      span.attributes["next.span_type"] === REQUEST_SPAN;
    return {
      onStart: (span) => {
        if (isRequest(span)) this.inFlight.inc({ method: method(span) });
      },
      onEnd: (span) => {
        if (!isRequest(span)) return;
        const labels = {
          method: method(span),
          // Next.js sets it to the matched app route, like "/im/[profile]", never the path.
          route: String(span.attributes["http.route"] ?? "unmatched"),
          status: String(span.attributes["http.status_code"] ?? 0),
        };
        const seconds = span.duration[0] + span.duration[1] / 1e9;
        this.inFlight.dec({ method: labels.method });
        this.requests.inc(labels);
        this.duration.observe(labels, seconds);
        log.info(
          "ant_looking_pretty",
          `request{method=${labels.method} route=${labels.route} uri=${span.attributes["http.target"]}}: ` +
            `finished processing request latency=${Math.round(seconds * 1000)} ms status=${labels.status}`,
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

/**
 * This process's telemetry. Next.js bundles instrumentation and each route on their own, so the
 * one instance lives on globalThis, where backend.ts finds it too.
 */
export function telemetry(): Telemetry {
  const global = globalThis as { [TELEMETRY]?: Telemetry };
  global[TELEMETRY] ??= new Telemetry(
    process.env.VERSION ?? "unknown",
    pageRoutes(),
  );
  return global[TELEMETRY];
}

/**
 * Has Next.js's spans reach the telemetry, and serves it. Every span is sampled: a visitor's
 * traceparent header saying otherwise would hide their request.
 */
export function startTelemetry() {
  const instance = telemetry();
  new NodeTracerProvider({
    sampler: new AlwaysOnSampler(),
    spanProcessors: [instance.spanProcessor()],
  }).register();

  const port = Number(process.env.METRICS_PORT);
  if (Number.isInteger(port) && port > 0) {
    instance.serve(port);
  } else {
    log.warn(
      "ant_looking_pretty::telemetry",
      "ANT-ERR-174: no METRICS_PORT, declare ports.metrics in anthill.json; metrics aren't served",
    );
  }
}
