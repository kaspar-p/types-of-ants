# profdiff.py <a.cpuprofile> <a_window_s> <b.cpuprofile> <b_window_s> <requests>
# Self and inclusive ms per request per function in each profile's last window, and a - b.
import json, sys, collections
def load(path, window, requests):
    p = json.load(open(path)); nodes = {n['id']: n for n in p['nodes']}
    parent = {c: n['id'] for n in p['nodes'] for c in n.get('children', [])}
    t = p['startTime']; stamps = []
    for d in p['timeDeltas']: t += d; stamps.append(t)
    end = stamps[-1]; selfc = collections.Counter(); incl = collections.Counter()
    key = lambda f: (f['functionName'] or '(anon)', f['url'].split('/')[-1], f['lineNumber'], f['columnNumber'])
    for s, ts, d in zip(p['samples'], stamps, p['timeDeltas']):
        if ts < end - window * 1e6: continue
        selfc[key(nodes[s]['callFrame'])] += d / 1e3 / requests
        seen = set(); nid = s
        while nid is not None:
            k = key(nodes[nid]['callFrame'])
            if k not in seen: seen.add(k); incl[k] += d / 1e3 / requests
            nid = parent.get(nid)
    return selfc, incl
a_self, a_incl = load(sys.argv[1], float(sys.argv[2]), int(sys.argv[5]))
b_self, b_incl = load(sys.argv[3], float(sys.argv[4]), int(sys.argv[5]))
busy = lambda c: sum(v for k, v in c.items() if k[0] != '(idle)')
print(f'busy ms/request: a={busy(a_self):.1f} b={busy(b_self):.1f} diff={busy(a_self)-busy(b_self):.1f}')
print('--- self time a-b, ms/request')
for k in sorted(set(a_self) | set(b_self), key=lambda k: -(a_self[k] - b_self[k]))[:30]:
    print(f'{a_self[k]-b_self[k]:7.2f} (a {a_self[k]:6.2f})  {k[0][:38]:38s} {k[1][:40]}:{k[2]}:{k[3]}')
print('--- inclusive a-b, ms/request')
for k in sorted(set(a_incl) | set(b_incl), key=lambda k: -(a_incl[k] - b_incl[k]))[:45]:
    print(f'{a_incl[k]-b_incl[k]:7.2f} (a {a_incl[k]:6.2f})  {k[0][:38]:38s} {k[1][:40]}:{k[2]}:{k[3]}')
