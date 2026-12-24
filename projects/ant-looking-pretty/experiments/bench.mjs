// Times `count` requests to `url`, one after another with `gap` ms between, after 5 to warm up.
// node bench.mjs <url> <count> <gap> [samples.json]
import { writeFileSync } from "node:fs";
const [url, count, gap, out] = process.argv.slice(2);
for (let i = 0; i < 5; i++) await (await fetch(url)).arrayBuffer();
const took = [];
let bytes = 0;
for (let i = 0; i < Number(count); i++) {
  const start = performance.now();
  const res = await fetch(url, { headers: { "accept-encoding": "gzip" } });
  bytes = (await res.arrayBuffer()).byteLength;
  took.push(performance.now() - start);
  await new Promise((resolve) => setTimeout(resolve, Number(gap)));
}
if (out) writeFileSync(out, JSON.stringify(took));
took.sort((a, b) => a - b);
const q = (p) => took[Math.min(took.length - 1, Math.floor(p * took.length))].toFixed(1);
console.log(`n=${took.length} p50=${q(0.5)} p90=${q(0.9)} min=${q(0)} max=${q(1)} ms bytes=${bytes}`);
