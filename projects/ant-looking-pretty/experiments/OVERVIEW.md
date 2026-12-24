# Experiments

Each line is one experiment on the home page's time; its directory has how it
was run, its numbers and notes. Experiments run on antworker002 (beta's host, a
Cortex-A53 like prod's): `ship.sh` builds a checkout and copies it there,
`variant.sh` runs it on port 3297 against beta's ant-on-the-web and times 60
requests one after another, and `compare.py` compares a variant's samples to a
baseline's. A variant counts when Mann-Whitney's one-sided p < 0.05 says its
times are lower: it compares ranks, which a GC pause's long tail doesn't skew.

- node-flags: No gain. `--max-semi-space-size=32` or `=64`, `UV_THREADPOOL_SIZE=8`
  and `--no-opt` all measured p50 312-337 ms against the baseline's 318 ms
  (n=30 each): garbage collection is ~20 ms of the ~300 ms the event loop is
  busy per page, and nothing waits on the thread pool.
- list-once: Improvement, p50 304 -> 261 ms (-14%), p90 402 -> 319 ms,
  p < 0.0001 (n=120 each). Each page parsed, transformed and serialized the
  same 1300 released ants again; now an unchanged answer is reused and the list
  goes to the browser as one JSON string.
- no-otel: Improvement, p50 254 -> 250 ms, p90 323 -> 309 ms, mean -9 ms,
  p = 0.0016 (n=240 each). Registering an OpenTelemetry tracer only to time
  requests had Next.js open spans throughout every render; Node.js's own
  `http.server` channels time them now.
- backend-from-memory: Improvement, p50 250 -> 205 ms (-18%), p90 309 ->
  269 ms, p < 0.0001 (n=240 and 120). ant-on-the-web planned and ran the
  released ants' five-table join and serialized ~380 KB on every call, 72-87 ms
  the page waited on idle; it answers from memory now.
- node-http: Improvement, p50 205 -> 176 ms (-14%), p90 271 -> 234 ms,
  p < 0.0001 (n=120 each). fetch spent ~50 ms of CPU per page on undici's
  WebAssembly parser, web streams and Next.js's teed bodies; the server calls
  ant-on-the-web over node:http now.
- cache-components: Regression, reverted. A prerendered shell got `/blog`'s
  first byte 19 ms sooner (p50 78 -> 59 ms, p < 0.0001), but the whole page
  was 57 ms later and the home page 66 ms slower (p50 165 -> 231 ms, n=240
  each): Next.js's `cacheComponents` renders every request in timer-started
  stages through web streams, 24% of the CPU in `processTimers`.
