# backend-from-memory

With the list's rendering taken out of a build (rendering no list but still
asking for it), the home page's p50 on antworker002 fell only to ~180 ms, and
its backend calls' log lines showed why: released-ants spent 38-52 ms of
`loop_idle`, the frontend waiting with nothing to do, behind a handler of 72-87
ms. Its query planned and ran the released ants' five-table join every call (on
beta's Postgres, `EXPLAIN ANALYZE`: 16.9 ms planning, 23.7 ms executing) and
serialized ~380 KB.

## Change

In ant-on-the-web (5a22400): released-ants, latest-ants and total are answered
from memory, already serialized. A release or a renamed user forgets them, so
they're read again at once; anything else written elsewhere shows within a
request of them being 10 s old, read again in the background while that request
is answered at once. A logged-in visitor's favorites are their own small query,
merged in.

## How

The same frontend build, no-otel's, against beta's ant-on-the-web before and
after the deploy. Not interleaved: the backend is one per environment, so the
two ran a few hours apart, each on a quiet host.

```bash
python3 compare.py backend-from-memory/samples/before.json backend-from-memory/samples/after.json
```

## Results

```
baseline n=240 p50=249.8 p90=308.8 mean=262.3 ms
variant  n=120 p50=205.3 p90=269.2 mean=219.6 ms
p50 change -44.5 ms, p=0.0000: improvement
```
