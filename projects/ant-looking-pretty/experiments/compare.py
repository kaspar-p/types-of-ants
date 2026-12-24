"""Whether a variant's page times are lower than a baseline's, by a one-sided Mann-Whitney U test.

python3 compare.py <baseline samples.json> <variant samples.json>

Page times aren't normal: a GC or another request now and then makes a long tail, so the test
compares ranks rather than means. p < 0.05 counts as an improvement.
"""

import json
import math
import statistics
import sys


def mann_whitney_less(a: list[float], b: list[float]) -> tuple[float, float]:
    """U for b, and the one-sided p that b's values are lower than a's (normal approximation,
    tie-corrected), fine from about 20 samples each."""
    pooled = sorted([(v, 0) for v in a] + [(v, 1) for v in b])
    ranks = [0.0] * len(pooled)
    ties = 0.0
    i = 0
    while i < len(pooled):
        j = i
        while j + 1 < len(pooled) and pooled[j + 1][0] == pooled[i][0]:
            j += 1
        for k in range(i, j + 1):
            ranks[k] = (i + j) / 2 + 1
        t = j - i + 1
        ties += t**3 - t
        i = j + 1
    n1, n2 = len(a), len(b)
    rank_b = sum(r for r, (_, group) in zip(ranks, pooled) if group == 1)
    u_b = rank_b - n2 * (n2 + 1) / 2
    n = n1 + n2
    mean = n1 * n2 / 2
    sd = math.sqrt(n1 * n2 / 12 * ((n + 1) - ties / (n * (n - 1))))
    z = (u_b - mean + 0.5) / sd
    return u_b, 0.5 * (1 + math.erf(z / math.sqrt(2)))


def quantile(values: list[float], q: float) -> float:
    ordered = sorted(values)
    return ordered[min(len(ordered) - 1, int(q * len(ordered)))]


def main() -> None:
    baseline = json.load(open(sys.argv[1]))
    variant = json.load(open(sys.argv[2]))
    _, p = mann_whitney_less(baseline, variant)
    for name, values in (("baseline", baseline), ("variant", variant)):
        print(
            f"{name:8s} n={len(values)} p50={quantile(values, 0.5):.1f} "
            f"p90={quantile(values, 0.9):.1f} mean={statistics.mean(values):.1f} ms"
        )
    change = quantile(variant, 0.5) - quantile(baseline, 0.5)
    verdict = "improvement" if p < 0.05 else "not significant"
    print(f"p50 change {change:+.1f} ms, p={p:.4f}: {verdict}")


if __name__ == "__main__":
    main()
