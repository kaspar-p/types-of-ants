// Times `count` requests to `url`, one after another with `gap` ms between, after 5 to warm up:
// each one whole, and to its body's first bytes, which a page that streams shows before the rest.
// node bench.mjs <url> <count> <gap> [samples.json]
import { writeFileSync } from "node:fs";
const [url, count, gap, out] = process.argv.slice(2);
for (let i = 0; i < 5; i++) await (await fetch(url)).arrayBuffer();
const took = [];
const firstBytes = [];
let bytes = 0;
// Every size answered: more than one means some answers weren't the page, like an error's.
const sizes = new Set();
for (let i = 0; i < Number(count); i++) {
  const start = performance.now();
  const res = await fetch(url, { headers: { "accept-encoding": "gzip" } });
  bytes = 0;
  for await (const chunk of res.body) {
    if (bytes === 0) firstBytes.push(performance.now() - start);
    bytes += chunk.byteLength;
  }
  sizes.add(bytes);
  took.push(performance.now() - start);
  await new Promise((resolve) => setTimeout(resolve, Number(gap)));
}
if (out) {
  writeFileSync(out, JSON.stringify(took));
  writeFileSync(out.replace(/\.json$/, ".first-byte.json"), JSON.stringify(firstBytes));
}
const q = (samples, p) => {
  const sorted = [...samples].sort((a, b) => a - b);
  return sorted[Math.min(sorted.length - 1, Math.floor(p * sorted.length))].toFixed(1);
};
console.log(
  `n=${took.length} p50=${q(took, 0.5)} p90=${q(took, 0.9)} min=${q(took, 0)} max=${q(took, 1)} ms` +
    ` first byte p50=${q(firstBytes, 0.5)} p90=${q(firstBytes, 0.9)} ms bytes=${bytes}` +
    (sizes.size > 1 ? ` SIZES DIFFER: ${[...sizes].join(",")}` : ""),
);
