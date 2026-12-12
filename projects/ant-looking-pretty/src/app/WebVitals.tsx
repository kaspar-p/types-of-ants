"use client";

import { useReportWebVitals } from "next/web-vitals";

type Reported = { name: string; value: number };

const REPORTED = new Set(["TTFB", "FCP", "LCP", "INP", "CLS"]);

/** Metrics wait here by the page they're about, and go out together as the page is hidden. */
const queued = new Map<string, Reported[]>();
let listening = false;

function flush() {
  queued.forEach((metrics, pathname) => {
    navigator.sendBeacon("/vitals/", JSON.stringify({ pathname, metrics }));
  });
  queued.clear();
}

function enqueue(metric: Reported) {
  const pathname = window.location.pathname;
  queued.set(pathname, [...(queued.get(pathname) ?? []), metric]);
  if (!listening) {
    listening = true;
    // LCP, CLS and INP are only final when the visitor leaves, and hidden is the last moment a
    // page reliably runs, on phones too.
    document.addEventListener("visibilitychange", () => {
      if (document.visibilityState === "hidden") flush();
    });
  }
  // web-vitals reports LCP and CLS from its own hidden listener, which can run after ours.
  if (document.visibilityState === "hidden") flush();
}

/** Outside the component, so it's the same function every render and reports once. */
function report(metric: Reported) {
  if (!REPORTED.has(metric.name)) return;
  enqueue({ name: metric.name, value: metric.value });
  if (metric.name === "TTFB") {
    // The document's own size, how much HTML the page took to send.
    const [navigation] = performance.getEntriesByType(
      "navigation",
    ) as PerformanceNavigationTiming[];
    if (navigation?.decodedBodySize) {
      enqueue({ name: "DocumentSize", value: navigation.decodedBodySize });
    }
  }
}

/** Reports how fast each page became usable to ant-looking-pretty's metrics, see app/vitals. */
export function WebVitals() {
  useReportWebVitals(report);
  return null;
}
