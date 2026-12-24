# cache-components

Every page was dynamic: the root layout had `dynamic = "force-dynamic"`, because
the header reads the visitor, the version and the count of ants from
ant-on-the-web, and a build has no backend to read them from. Even `/blog`,
which has nothing of the backend's in it but the header, rendered whole for each
visitor.

## Change tried

`cache-components.patch`, against 5bd3dd6: Next.js's `cacheComponents` and
`partialPrefetching`, with no backend data in the shell and no backend access at
build time. The header's version, count and buttons were holes behind
`<Suspense>`, so the content pages were prerendered into a shell that the server
sends at once and resumes the holes into. The pages that read the visitor or
the backend themselves (home, feed, login, profile, im) kept rendering whole at
request time, with `instant = false`.

## How

Both builds, from the laptop, on antworker002 against beta's ant-on-the-web,
interleaved two rounds of 120, 300 ms apart. `bench.mjs` times each request
whole and to its body's first bytes.

```bash
python3 compare.py cache-components/samples/before.blog.json cache-components/samples/after.blog.json
```

## Results

| page            | before p50 / p90 | after p50 / p90 | p50 change         |
| --------------- | ---------------- | --------------- | ------------------ |
| /blog whole     | 82.1 / 117.3 ms  | 138.7 / 187.9   | +56.6 ms           |
| /blog 1st byte  | 77.9 / 112.4     | 59.3 / 79.8     | -18.6 ms, p<0.0001 |
| / whole         | 164.6 / 220.5    | 230.9 / 309.8   | +66.3 ms           |
| / 1st byte      | 128.3 / 170.6    | 181.6 / 250.9   | +53.3 ms           |

`/blog`'s gzipped answer went from 12.8 KB to 23.8 KB.

The home page, rendered whole at request time in both builds, was 40% slower.
A CPU profile of it on the laptop showed why: with `cacheComponents` on, Next.js
renders every request in stages, each started from a timer
(`app-render-render-utils.ts`' `scheduleTimeout`, `app-render-scheduling.ts`'
`runSubsequentCallback`), through web streams. `processTimers` took 24% of the
busy CPU, against 0.1% without, and GC 4.5% against 1.2%. No option turns the
staging off: it is how `cacheComponents` renders.

The shell's first byte comes 19 ms sooner on `/blog`, but the page is whole 57
ms later, and every page that can't have a shell pays the staging. Reverted.
