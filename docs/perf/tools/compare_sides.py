#!/usr/bin/env python3
"""Before/after tables from logs in which "RUN before" and "RUN after" lines
stand before the CURVE lines of each run.

    python3 docs/perf/tools/compare_sides.py LOG...

Takes the median `quiet_ms` of each side's runs. A case that stands in more
than one log is taken from the last one named, never mixed: the logs differ in
their number of ticks. Prints the tick times, the bodies that fit 16, 4 and
1 ms, whether the hashes agree, and the steps of a tick from PROFILE lines.
"""
import collections
import math
import statistics
import sys

SCENES = ["pile_asleep", "pile_awake", "mixed", "slide", "logs", "sparse", "strewn"]
quiet = {"before": collections.defaultdict(list), "after": collections.defaultdict(list)}
hashes = collections.defaultdict(set)
steps = collections.defaultdict(lambda: {"before": [], "after": []})
source = {}
for path in sys.argv[1:]:
    side, header = None, None
    for line in open(path, errors="replace"):
        if line.startswith("RUN "):
            side = line.split()[1]
        elif line.startswith("CURVE,scene"):
            header = line.strip().split(",")
        elif line.startswith("PROFILE,scene"):
            step_names = line.strip().split(",")
        elif line.startswith("PROFILE,") and side:
            row = dict(zip(step_names, line.strip().split(",")))
            steps[int(row["bodies"]), int(row["threads"]), SCENES.index(row["scene"])][side].append(row)
        elif line.startswith("CURVE,") and side:
            row = dict(zip(header, line.strip().split(",")))
            key = (row["scene"], int(row["threads"]), int(row["bodies"]))
            if source.get(key) != path:
                source[key] = path
                quiet["before"].pop(key, None)
                quiet["after"].pop(key, None)
            quiet[side][key].append(float(row["quiet_ms"]))
            hashes[path, key[0], key[2]].add(row["hash"])  # one log = one tick count

both = [k for k in quiet["before"] if k in quiet["after"]]
sizes = sorted({k[2] for k in both})
threads = sorted({k[1] for k in both})
ms = lambda v: f"{v:.0f}" if v >= 100 else f"{v:.1f}" if v >= 10 else f"{v:.2f}" if v >= 1 else f"{v:.3f}"


def fit(side, scene, t, budget):
    """Bodies in `budget` ms, on a straight line in log-log between sizes."""
    points = [(n, statistics.median(quiet[side][scene, t, n])) for n in sizes if (scene, t, n) in quiet[side]]
    if points[0][1] > budget:
        return f"under {points[0][0]:,}"
    for (n0, t0), (n1, t1) in reversed(list(zip(points, points[1:]))):
        if t0 <= budget < t1:
            n = n0 * (n1 / n0) ** (math.log(budget / t0) / math.log(t1 / t0))
            digits = 10 ** (len(str(int(n))) - 2)
            return f"{int(n // digits * digits):,}"
    return f"over {points[-1][0]:,}"


for t in threads:
    print(f"\n**{t} thread{'s' if t > 1 else ''}**: quiet ms before → after (change)\n")
    print("| Scene | " + " | ".join(f"{n:,}" for n in sizes) + " |")
    print("|---|" + "---:|" * len(sizes))
    for scene in SCENES:
        cells = []
        for n in sizes:
            if (scene, t, n) not in both:
                cells.append("")
                continue
            b, a = (statistics.median(quiet[s][scene, t, n]) for s in ("before", "after"))
            cells.append(f"{ms(b)} → {ms(a)} ({100 * (a / b - 1):+.0f}%)")
        print(f"| {scene} | " + " | ".join(cells) + " |")

print("\n**Bodies that fit a budget**, before → after\n")
print("| Scene | Threads | 16 ms | 4 ms | 1 ms |")
print("|---|---:|---:|---:|---:|")
for scene in SCENES:
    for t in threads:
        if any((scene, t, n) in both for n in sizes):
            print(f"| {scene} | {t} | " + " | ".join(f"{fit('before', scene, t, b)} → {fit('after', scene, t, b)}" for b in (16.0, 4.0, 1.0)) + " |")

different = [k for k, h in hashes.items() if len(h) > 1]
print(f"\nResult hashes: {len(hashes)} cases, " + (f"DIFFERENT in {different}" if different else "all the same before and after and on every thread count") + ".")

if steps:
    mean = lambda rows, step: ms(statistics.mean(float(r.get(step, 0)) for r in rows))
    print("\n**Steps of a tick**, ms, before → after\n")
    print("| Scene | Bodies | Threads | tick | pair search | cell order (new) | solve |")
    print("|---|---:|---:|---:|---:|---:|---:|")
    for (n, t, scene), v in sorted(steps.items()):
        b, a = v["before"], v["after"]
        pair = lambda step: f"{mean(b, step)} → {mean(a, step)}"
        print(f"| {SCENES[scene]} | {n:,} | {t} | {pair('total_ms')} | {pair('pairs_ms')} | {mean(a, 'order_ms')} | {pair('solve_ms')} |")
