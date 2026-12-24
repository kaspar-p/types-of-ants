"""A flame graph SVG of a .cpuprofile's last <window> seconds, idle left out, each frame's width
its CPU per request. Hover a frame for its name and milliseconds.

python3 flamegraph.py <in.cpuprofile> <window_s> <requests> <out.svg>
"""

import collections
import html
import json
import sys

path, window, requests, out = sys.argv[1], float(sys.argv[2]), int(sys.argv[3]), sys.argv[4]
p = json.load(open(path))
nodes = {n["id"]: n for n in p["nodes"]}
parent = {c: n["id"] for n in p["nodes"] for c in n.get("children", [])}
t = p["startTime"]
stamps = []
for d in p["timeDeltas"]:
    t += d
    stamps.append(t)


def name(f):
    n = f["functionName"] or "(anon)"
    if f["url"] and " " not in n:
        n += f" {f['url'].split('/')[-1]}:{f['lineNumber'] + 1}"
    return n


# Folded stacks, root first, in ms per request.
folded = collections.Counter()
for s, ts, d in zip(p["samples"], stamps, p["timeDeltas"]):
    if ts < stamps[-1] - window * 1e6 or nodes[s]["callFrame"]["functionName"] == "(idle)":
        continue
    stack = []
    nid = s
    while nid is not None:
        stack.append(name(nodes[nid]["callFrame"]))
        nid = parent.get(nid)
    folded[tuple(reversed(stack[:-1]))] += d / 1e3 / requests

tree = lambda: {"ms": 0.0, "kids": collections.defaultdict(tree)}
root = tree()
for stack, ms in folded.items():
    node = root
    node["ms"] += ms
    for f in stack:
        node = node["kids"][f]
        node["ms"] += ms

W, H = 1600, 16
total = root["ms"]
rects = []


def layout(node, x, depth):
    for f, kid in sorted(node["kids"].items(), key=lambda kv: -kv[1]["ms"]):
        w = kid["ms"] / total * W
        if w < 0.5:
            continue
        rects.append((x, depth, w, f, kid["ms"]))
        layout(kid, x, depth + 1)
        x += w


layout(root, 0, 0)
depth = max(r[1] for r in rects) + 1


def color(f):
    if "react-dom-server" in f:
        return "#e8a33d"
    if "react-server-dom" in f:
        return "#d4703a"
    if "next/" in f or "src/server/" in f and "app-render" in f or "stream-ops" in f:
        return "#5b8def"
    if "garbage" in f:
        return "#c94c4c"
    if any(k in f for k in ("node:", "readable", "writable", "task_queues", "buffer", "net:", "zlib", "events")):
        return "#8fae6b"
    return "#b0a99f"


svg = [
    f'<svg xmlns="http://www.w3.org/2000/svg" width="{W}" height="{(depth + 2) * H}" font-family="monospace" font-size="11">',
    f'<text x="4" y="12">{html.escape(path.split("/")[-1])}: {total:.1f} ms CPU per request, idle left out</text>',
]
for x, d, w, f, ms in rects:
    y = (d + 1) * H
    label = html.escape(f)
    svg.append(
        f'<g><title>{label} {ms:.2f} ms ({ms / total * 100:.1f}%)</title>'
        f'<rect x="{x:.1f}" y="{y}" width="{w:.1f}" height="{H - 1}" fill="{color(f)}"/>'
        + (f'<text x="{x + 2:.1f}" y="{y + 11}" clip-path="none">{label[: int(w / 6.6)]}</text>' if w > 30 else "")
        + "</g>"
    )
svg.append("</svg>")
open(out, "w").write("\n".join(svg))
print(f"{out}: {len(rects)} frames, {total:.1f} ms per request")
