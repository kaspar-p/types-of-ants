"use client";

import { useEffect } from "react";
import {
  onCLS,
  onFCP,
  onINP,
  onLCP,
  onTTFB,
  type CLSMetricWithAttribution,
  type FCPMetricWithAttribution,
  type INPMetricWithAttribution,
  type LCPMetricWithAttribution,
  type TTFBMetricWithAttribution,
} from "web-vitals/attribution";

type Reported = {
  name: string;
  value: number;
  target?: string;
  phases?: Record<string, number>;
};
type BrowserError = {
  kind: "error" | "unhandledrejection";
  message: string;
  source?: string;
};

/** The server takes at most this many errors per beacon, see server/telemetry.ts. */
const MAX_ERRORS = 10;

/** What waits for the page to be hidden, by the page it's about. */
const queued = new Map<
  string,
  { metrics: Reported[]; errors: BrowserError[] }
>();

function flush() {
  queued.forEach(({ metrics, errors }, pathname) => {
    navigator.sendBeacon(
      "/vitals/",
      JSON.stringify({ pathname, metrics, errors }),
    );
  });
  queued.clear();
}

function pending() {
  const pathname = window.location.pathname;
  let entry = queued.get(pathname);
  if (entry === undefined) {
    entry = { metrics: [], errors: [] };
    queued.set(pathname, entry);
  }
  return entry;
}

/**
 * Anything reported while the page is already hidden goes out right away: web-vitals reports LCP
 * and CLS from its own hidden listener, which can run after ours.
 */
function afterQueueing() {
  if (document.visibilityState === "hidden") flush();
}

function report(metric: Reported) {
  pending().metrics.push(metric);
  afterQueueing();
}

function reportError(error: BrowserError) {
  const { errors } = pending();
  // A page stuck in a loop of errors still sends one beacon's worth.
  if (errors.length >= MAX_ERRORS) return;
  errors.push({
    ...error,
    message: error.message.slice(0, 1000),
    source: error.source?.slice(0, 1000),
  });
  afterQueueing();
}

/** Each vital with its parts, and the element that was its culprit, from web-vitals' attribution. */
function start() {
  onTTFB(({ value, attribution: a }: TTFBMetricWithAttribution) => {
    report({
      name: "TTFB",
      value,
      phases: {
        waiting: a.waitingDuration,
        cache: a.cacheDuration,
        dns: a.dnsDuration,
        connection: a.connectionDuration,
        request: a.requestDuration,
      },
    });
    // The document's own size, how much HTML the page took to send.
    const size = (a.navigationEntry as PerformanceNavigationTiming | undefined)
      ?.decodedBodySize;
    if (size) report({ name: "DocumentSize", value: size });
  });
  onFCP(({ value, attribution: a }: FCPMetricWithAttribution) => {
    report({
      name: "FCP",
      value,
      phases: {
        ttfb: a.timeToFirstByte,
        first_byte_to_fcp: a.firstByteToFCP,
      },
    });
  });
  onLCP(({ value, attribution: a }: LCPMetricWithAttribution) => {
    report({
      name: "LCP",
      value,
      target: a.target,
      phases: {
        ttfb: a.timeToFirstByte,
        resource_load_delay: a.resourceLoadDelay,
        resource_load_duration: a.resourceLoadDuration,
        element_render_delay: a.elementRenderDelay,
      },
    });
  });
  onINP(({ value, attribution: a }: INPMetricWithAttribution) => {
    report({
      name: "INP",
      value,
      target: a.interactionTarget,
      phases: {
        input_delay: a.inputDelay,
        processing: a.processingDuration,
        presentation: a.presentationDelay,
      },
    });
  });
  onCLS(({ value, attribution: a }: CLSMetricWithAttribution) => {
    report({ name: "CLS", value, target: a.largestShiftTarget });
  });

  window.addEventListener("error", (event) => {
    reportError({
      kind: "error",
      message: String(event.message),
      source: event.filename
        ? `${event.filename}:${event.lineno}:${event.colno}`
        : undefined,
    });
  });
  window.addEventListener("unhandledrejection", (event) => {
    const reason = event.reason as { message?: unknown } | undefined;
    reportError({
      kind: "unhandledrejection",
      message: String(reason?.message ?? event.reason),
    });
  });

  // LCP, CLS and INP are only final when the visitor leaves, and hidden is the last moment a page
  // reliably runs, on phones too.
  document.addEventListener("visibilitychange", () => {
    if (document.visibilityState === "hidden") flush();
  });
}

/** Once per page load, though React may run effects twice. */
let started = false;

/** Reports how fast each page became usable, and its errors, to ant-looking-pretty's metrics. */
export function WebVitals() {
  useEffect(() => {
    if (started) return;
    started = true;
    start();
  }, []);
  return null;
}
