# node-http

## Why

The list's ~80 ms (a CPU profile of no-otel against one rendering no list, see
`../profile`) wasn't where most of the page went. Named by the source maps, a
third of the busy event loop on every page was its calls to ant-on-the-web
through fetch, list or no list, ms of CPU per page:

```
28.2  undici, Node.js's fetch: Request, Response, body mixins
21.2  undici's HTTP parser, llhttp compiled to WebAssembly
11.2  web streams carrying the bodies
 6.2  Next.js's patched fetch, which tees each GET's body to dedupe it
 5.2  TextDecoder
 4.4  queries.ts: reading the text, comparing it, JSON.parse
```

For the ~380 KB of released ants and a handful of KB of the rest, from a backend
that answers them from memory in well under a millisecond.

## Change

On the server, backend.ts calls ant-on-the-web over node:http
(`connections.ts`), whose parser is native, and decodes the body's chunks once
with `Buffer.toString`, answering with the `ok`, `status`, `text` and `json` its
callers read. The browser still uses fetch. The keep-alive agent holds an idle
connection 60 s, as undici's did, and undici is no longer a dependency.
Telemetry times each call from Node.js's `http.client` channels in place of
undici's, with the same metrics and log line; Consul's client is node:http too,
so service discovery's calls are counted with them.

A first version wrapped the body in a `Response`, which is undici's: a profile
of it still had ~11 ms of CPU in undici and `TextDecoder`, and the last change
is its own small step.

The integration tests' fake backend made the 30000 released ants' body anew on
each call, in the tests' own process, which held up its 20 ms version answer
until the ants were sent, before the page rendered them: with fetch's slower
reading this went unseen. Each count's body is made once now.

## How

```bash
./ship.sh <checkout with the change> node-http2
# on antworker002, against no-otel's build and the Response version, interleaved:
for r in 1 2 3; do for v in no-otel2 node-http node-http2; do
  COUNT=40 DIR=/home/ant/exp/$v bash /home/ant/exp/$v/variant.sh f$r
done; done
python3 compare.py node-http/samples/no-otel.json node-http/samples/node-http.json
python3 compare.py node-http/samples/node-http-response.json node-http/samples/node-http.json
```

A profile of each (see `../profile`, the last 20 s of 40 requests): the event
loop busy 216.2 -> 189.9 ms per page, calls' CPU 65 -> 14 ms with the
`Response`.

## Results

Every round was 24-31 ms lower at p50 than no-otel's:

```
baseline n=120 p50=204.6 p90=271.2 mean=219.4 ms
variant  n=120 p50=175.5 p90=234.3 mean=186.1 ms
p50 change -29.1 ms, p=0.0000: improvement
```

Against the version answering with a `Response`, on its own:

```
baseline n=120 p50=178.0 p90=238.1 mean=191.1 ms
variant  n=120 p50=175.5 p90=234.3 mean=186.1 ms
p50 change -2.5 ms, p=0.0789: not significant
```
