// Names a .cpuprofile's minified frames by the build's source maps, so a flame graph (speedscope,
// Chrome DevTools) reads React's and Next.js's own function names and files.
// node symbolicate.mjs <build dir> <in.cpuprofile> <out.cpuprofile>
// <build dir> is the checkout the profiled standalone was built from: its .next/ and
// node_modules/ hold the maps, which the standalone copy leaves out.
import { readFileSync, writeFileSync, existsSync } from "node:fs";
import { SourceMap } from "node:module";
import { join } from "node:path";

const [build, input, output] = process.argv.slice(2);
const profile = JSON.parse(readFileSync(input, "utf8"));

// A frame's url is where the standalone ran, like file:///home/ant/exp/<name>/.next/...; the
// same file in the build is found by what follows .next/ or node_modules/.
function local(url) {
  const at = url.search(/\/(\.next|node_modules)\//);
  if (at === -1) return undefined;
  const path = join(build, url.slice(at + 1));
  return existsSync(path + ".map") ? path : undefined;
}

const maps = new Map();
function mapOf(path) {
  if (!maps.has(path)) {
    const raw = JSON.parse(readFileSync(path + ".map", "utf8"));
    maps.set(path, { map: new SourceMap(raw), raw });
  }
  return maps.get(path);
}

// The original's lines, from the map's sourcesContent, to read a function's name off its line.
function sourceLines({ raw }, source) {
  const sections = raw.sections ?? [{ map: raw }];
  for (const { map } of sections) {
    const i = (map.sources ?? []).indexOf(source);
    if (i !== -1 && map.sourcesContent?.[i])
      return map.sourcesContent[i].split("\n");
  }
  return undefined;
}

function nameAt(lines, line) {
  for (let l = line; l >= Math.max(0, line - 3); l--) {
    const m =
      /(?:function\s+([\w$]+)|([\w$]+)\s*[:=]\s*(?:async\s*)?(?:function\b|\())/.exec(
        lines[l] ?? "",
      );
    if (m) return m[1] ?? m[2];
  }
  return undefined;
}

let named = 0;
for (const node of profile.nodes) {
  const frame = node.callFrame;
  if (!frame.url || frame.lineNumber < 0) continue;
  const path = local(frame.url);
  if (path === undefined) continue;
  const mapped = mapOf(path);
  // V8 places a function at its parameters; the name, when mapped, sits just before.
  let entry;
  for (let back = 0; back <= 12 && !entry?.name; back++) {
    const e = mapped.map.findEntry(frame.lineNumber, frame.columnNumber - back);
    if (back === 0) entry = e;
    else if (e?.name) entry = e;
  }
  if (!entry?.originalSource) continue;
  const lines = sourceLines(mapped, entry.originalSource);
  const name =
    entry.name ??
    (lines && nameAt(lines, entry.originalLine)) ??
    frame.functionName;
  const file = entry.originalSource
    .replace(/^.*node_modules\//, "")
    .replace(/^.*\/src\//, "src/");
  frame.functionName = `${name || "(anon)"} ${file}:${entry.originalLine + 1}`;
  named++;
}
writeFileSync(output, JSON.stringify(profile));
console.error(`named ${named} of ${profile.nodes.length} frames`);
