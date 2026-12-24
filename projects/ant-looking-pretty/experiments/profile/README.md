# profile

Tools to read a CPU profile of the home page, which experiments use to find
where the time goes before changing anything.

## Taking one

`variant.sh` passes its arguments to node, so a profile is a variant run with
`--cpu-prof`. A sample every 100 us (the default is 1 ms) sees the short
functions too; the profile is written when the server stops.

```bash
# on antworker002
COUNT=40 DIR=/home/ant/exp/<name> bash /home/ant/exp/<name>/variant.sh prof \
  --cpu-prof --cpu-prof-dir /home/ant/exp/<name>/prof --cpu-prof-interval 100
```

Start-up and the first pages are in it too, so the tools read only its last
`<window>` seconds: about the bench's 40 requests, timed by their `GAP`.

## Reading one

- `symbolicate.mjs <build dir> <in> <out>` names each minified frame by the
  build's source maps: Next.js ships maps for its runtime, which bundles React,
  and the build writes the app's. `<build dir>` is the checkout the standalone
  was built from. The output opens in Chrome DevTools' Performance panel or
  speedscope.
- `flamegraph.py <in> <window_s> <requests> <out.svg>` draws a flame graph of
  CPU per request, idle left out: React's server rendering (Fizz) orange,
  React's RSC (Flight) red-orange, Next.js blue, Node.js green, GC red.
- `profdiff.py <a> <a_window_s> <b> <b_window_s> <requests>` lists each
  function's self and inclusive ms per request in two profiles and their
  difference: what a change, or a part of the page left out, costs.
