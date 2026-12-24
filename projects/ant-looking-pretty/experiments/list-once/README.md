# list-once

The released ants are the same on every page until the next release, but each
page parsed ant-on-the-web's ~200 KB answer again, transformed and sorted 1300
ants, handed them to the client component as 1300 objects for React's flight
payload to walk, and built the list's HTML from them.

## Change

- `queries.ts` keeps each endpoint's last body and what it became, and returns
  the same result while the body is the same: a string comparison.
- `AntColumns` hands `AntList` the listed ants as one JSON string, made once
  for each answer, which the flight payload carries as it is.
- `AntList` keeps the last list's parse and HTML, so the server builds them
  once per list, and the browser once.

The page is the same, byte for byte but the payload's string quoting
(476665 bytes before, 476682 after).

## How

```bash
./ship.sh <worktree at 955cbce>/projects/ant-looking-pretty baseline
./ship.sh <checkout with the change> list-once
# on antworker002, interleaved so drift hits both:
for r in 1 2; do for v in baseline list-once; do
  DIR=/home/ant/exp/$v bash $v/variant.sh $v-$r
done; done
python3 compare.py list-once/samples/baseline.json list-once/samples/list-once.json
```

## Results

```
baseline n=120 p50=304.1 p90=401.7 mean=318.7 ms
variant  n=120 p50=261.2 p90=319.0 mean=270.8 ms
p50 change -42.9 ms, p=0.0000: improvement
```
