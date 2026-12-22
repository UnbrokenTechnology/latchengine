#!/usr/bin/env python3
"""Before/after table from `physics_bench curve` logs.

    python3 docs/perf/tools/compare.py BEFORE.log[,BEFORE2.log] AFTER.log[,AFTER2.log]

Several logs of one side (runs taken in turn: before, after, before, after)
are joined by the fastest `quiet_ms` of each case; the spread between them
is shown, so a change smaller than it proves nothing. Says for every case
whether the end-state hash is the same.
"""
import sys

from summarize import SCENES, fit, ms, num


def read(paths):
    cases = {}
    for path in paths.split(","):
        header = None
        for line in open(path, errors="replace"):
            at = line.find("CURVE,")
            if at < 0:
                continue
            parts = line[at:].split("#")[0].strip().split(",")
            if parts[1] == "scene":
                header = parts
            elif header and len(parts) == len(header):
                r = dict(zip(header, parts))
                cases.setdefault((r["scene"], r["solver"], int(r["threads"]), int(r["bodies"])), []).append(r)
    return cases


def quiet(rows):
    return min(float(r["quiet_ms"]) for r in rows)


def spread(rows):
    return 100 * (max(float(r["quiet_ms"]) for r in rows) / quiet(rows) - 1)


before, after = (read(p) for p in sys.argv[1:3])
keys = sorted(before.keys() & after.keys(), key=lambda k: (k[1] != "order_free", SCENES.index(k[0]), k[2], k[3]))
print("| Scene | Solver | Threads | Bodies | Before ms | After ms | Change | Spread before / after | Memory asked for per tick, kB | Allocations per tick | Same bits |")
print("|---|---|---:|---:|---:|---:|---:|---:|---:|---:|---|")
for k in keys:
    b, a = before[k], after[k]
    same = len({r["hash"] for r in b + a}) == 1
    change = 100 * (quiet(a) / quiet(b) - 1)
    print(f"| {k[0]} | {k[1]} | {k[2]} | {num(k[3])} | {ms(quiet(b))} | {ms(quiet(a))} | {change:+.0f}% | {spread(b):.0f}% / {spread(a):.0f}%"
          f" | {num(float(b[0]['alloc_kb_per_tick']))} to {num(float(a[0]['alloc_kb_per_tick']))}"
          f" | {num(float(b[0]['allocs_per_tick']))} to {num(float(a[0]['allocs_per_tick']))} | {'yes' if same else 'NO'} |")

print("\nBodies that fit a budget (quiet ms, before to after):\n\n| Scene | Threads | 16 ms | 4 ms | 1 ms |\n|---|---:|---:|---:|---:|")
for scene, solver, threads in dict.fromkeys(k[:3] for k in keys if k[1] == "order_free"):
    def points(side):
        return [(k[3], quiet(side[k])) for k in keys if k[:3] == (scene, solver, threads)]
    cells = [f"{fit(points(before), t)} to {fit(points(after), t)}" for t in (16.0, 4.0, 1.0)]
    print(f"| {scene} | {threads} | " + " | ".join(cells) + " |")
