# no-otel

telemetry.ts registered an OpenTelemetry tracer only to read the span Next.js
opens around each request (`BaseServer.handleRequest`) for its duration, route
and status. With a tracer registered, Next.js opens spans throughout every
render, its fetches and its components', and the CPU profile of the home page
on antworker002 put ~20 ms of each page in `@opentelemetry/sdk-trace`, plus the
garbage its span objects leave.

## Change

No tracer. Node.js's `http.server.request.start` channel, which telemetry
already watched for each response's size and the request's backend calls,
starts the request's timing, and its response's `close`, after its last byte or
when the visitor left, ends it. The route is `routeOf`'s, from the build's
routes manifest, as the vitals' already were; static files are
`/_next/static`. The metrics' names, labels and the request's log line stay
the same.

## How

```bash
./ship.sh <checkout with the change> no-otel
# on antworker002, against list-once's build, interleaved:
for r in 1 2; do for v in list-once no-otel; do
  DIR=/home/ant/exp/$v bash $v/variant.sh $v-b$r
done; done
python3 compare.py no-otel/samples/list-once.json no-otel/samples/no-otel.json
```

## Results

The first round ran while beta's deploy of 790 was installing on the host
(list-once p90 1049 ms, one no-otel request 27 s) and is left out; the next
four rounds were quiet:

```
baseline n=240 p50=254.3 p90=322.9 mean=271.6 ms
variant  n=240 p50=249.8 p90=308.8 mean=262.3 ms
p50 change -4.5 ms, p=0.0016: improvement
```

Smaller than the profile's ~20 ms suggested: much of the tracer's time was in
the same callbacks the render runs anyway.
