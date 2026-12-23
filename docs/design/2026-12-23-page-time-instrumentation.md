# Where a page's time goes

ant-looking-pretty times each request from the span Next.js opens around it
(`BaseServer.handleRequest`), into `ant_looking_pretty_http_request_duration_seconds`.
Three things kept that number from saying why a page is slow: every request
counted the same, probes and visitors alike; nothing split the server's own work
from its wait on ant-on-the-web; and the buckets were too far apart to read a
quantile from.

## Today

- The uptime probes are ant-just-checking-in's blackbox_exporter, sending its
  default User-Agent, `Blackbox Exporter/<version>`. `prometheus.yml.ctmpl`
  probes www.typesofants.org and each typo domain that redirects to it, every
  30s from each blackbox_exporter, so the home page gets a probe every few
  seconds, each after the server idled since the last.
- A histogram's quantile is interpolated within the bucket it falls in. Buckets
  that double, like 320, 640 and 1280 ms, put a 680 ms page in 640-1280 ms and
  read its p50 as about 0.88 s.
- Backend calls are timed by undici's diagnostics channels, apart from the
  page that made them.

## Plan

### 1. Buckets sqrt(2) apart

ant-library's `metrics::seconds_histogram(from, to)` makes a histogram of
seconds whose buckets are each sqrt(2) above the last, so a quantile is off by
at most that. Every histogram of seconds uses it: HTTP requests, the pool's
held time, ant-archive's shard PUTs and ant-archive-storage's blob PUT phases.
ant-looking-pretty's `REQUEST_BUCKETS` are the same, 5 ms to 10 s.

### 2. Probes apart from visitors

A request whose User-Agent starts with `Blackbox Exporter/` is a `probe`, any
other a `visitor`. `http_requests_total` and `http_request_duration_seconds`
carry it as `client`, and the request's log line says `client=`.

### 3. The server's own time

As Node.js's server reads a request (`http.server.request.start`), telemetry
enters a record of it into an `AsyncLocalStorage`. Next.js's handler, its span
and every fetch it makes run inside that context, so each backend call
(`undici:request:create` to `trailers` or `error`) is added to the request it
was made for. When the request's span ends,
`http_request_outside_backend_seconds` observes its duration less the time one
or more backend calls covered, overlapping calls counted once. The log line
says `backend=` ms.

### 4. Ops

The Frontend row graphs visitors' page time, the server's own time and the
probes' page time, each p50, p90 and p99 by route. The Hosts row graphs the
busiest programs' CPU by host from ant-worker-process-exporter, scraped by the
`services` job once it's deployed.

### 5. The home page's weight

The ant list is written once, in CSS columns (`.ant-columns`), not once per
width. Each width's columns start at the ants `antListHtml` marks
`ant-starts-{columns}`, every length / columns ants, where CSS breaks a column
(`break-before: column`), so each column holds the ants it always did and is as
tall as they are: opening an ant makes only its column longer. Firefox doesn't
force column breaks and balances its columns by height instead. CSS columns are
one width each.

The schemas are zod/mini's, imported as `import * as z from "zod/mini"`: the
form `import { z }` can't be tree-shaken and ships all of zod/mini.

e2e's home tests hold the page to its weight: its HTML under 650 KB and its
scripts under 560 KB, uncompressed.

## Tests

- ant-library's `metrics_returns_200_request_duration_buckets_at_most_sqrt2_apart`,
  and `metrics_returns_200_db_pool_connection_held_seconds` checks the held
  time's buckets too.
- ant-looking-pretty's `page_returns_200_duration_buckets_at_most_sqrt2_apart`,
  `page_returns_200_probes_counted_apart_from_visitors` and
  `page_returns_200_time_outside_backend_calls_by_route`, whose backend answers
  after 400 ms: the page's own time leaves those 400 ms out once, though its
  calls overlap.
- e2e's `home shows every ant once in {n} columns at {width}px`, each column
  starting at the ant it always did, `opening an ant moves no ant to another
  column`, `home's HTML is under 650 KB` and `home loads its scripts in under
  560 KB`.
