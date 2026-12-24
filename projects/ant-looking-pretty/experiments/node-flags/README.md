# node-flags

Whether Node's options make the home page faster on a Cortex-A53, before any
change to the code.

## How

beta's build (784) copied to antworker002, each run with `variant.sh <name>
<node options...>`, 30 requests one after another with 300 ms between:

```bash
bash variant.sh baseline2
bash variant.sh semi32 --max-semi-space-size=32
bash variant.sh semi64 --max-semi-space-size=64
UV_THREADPOOL_SIZE=8 bash variant.sh uv8
bash variant.sh semi64-noopt --max-semi-space-size=64 --no-opt
```

## Results

| variant | p50 ms | p90 ms | max ms |
| --- | --- | --- | --- |
| baseline2 | 317.7 | 407.3 | 920.0 |
| semi32 | 336.5 | 1199.8 | 1389.0 |
| semi64 | 312.1 | 444.3 | 521.8 |
| uv8 | 332.6 | 383.5 | 417.3 |
| semi64-noopt | 320.2 | 392.0 | 459.4 |

A CPU profile of the same build (`--cpu-prof`, the last 20 s of 30 requests)
says why: the event loop is busy ~300 ms per page, of which garbage collection
is ~20 ms, so a bigger young generation can save at most that, and no request
waits on libuv's thread pool. The time is Next.js's and React's rendering
(~170 ms), undici and Node's streams (~55 ms), OpenTelemetry (~20 ms) and
parsing ant-on-the-web's JSON (~17 ms).
