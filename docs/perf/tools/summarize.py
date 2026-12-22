#!/usr/bin/env python3
"""Tables from the lines `physics_bench` prints.

    python3 docs/perf/tools/summarize.py docs/perf/data > docs/perf/RESULTS.md

Reads every `*.log` in the folder (the file name's first word is the
machine: `kevin-...`, `mac-...`), keeps the CURVE, PROFILE and ROLLBACK
lines, and prints markdown: ms per tick by scene and body count, the body
count that fits 16, 4 and 1 ms, the share of each step of the tick, and the
cost of rollback. Nothing here measures; it only arranges.
"""
import collections
import glob
import math
import os
import sys

BUDGETS = [16.0, 4.0, 1.0]
SCENES = ["pile_asleep", "pile_awake", "mixed", "slide", "logs", "sparse", "strewn"]


def read(folder):
    rows = collections.defaultdict(list)
    for path in sorted(glob.glob(os.path.join(folder, "*.log"))):
        name = os.path.basename(path)[:-4]
        machine = name.split("-")[0]
        header = {}
        for line in open(path, errors="replace"):
            # Two output streams can run into each other on one line.
            start = min((line.find(k + ",") for k in ("CURVE", "PROFILE", "ROLLBACK") if k + "," in line), default=-1)
            if start < 0:
                continue
            parts = line[start:].split("#")[0].strip().split(",")
            kind = parts[0]
            if parts[1] == "scene":
                header[kind] = parts
                continue
            if kind not in header or len(parts) != len(header[kind]):
                continue
            row = dict(zip(header[kind], parts))
            row["machine"], row["file"] = machine, name
            rows[kind].append(row)
    return rows


def num(n):
    return f"{int(n):,}"


def ms(v):
    v = float(v)
    return f"{v:.3f}" if v < 1 else f"{v:.2f}" if v < 10 else f"{v:.1f}" if v < 100 else f"{v:.0f}"


def fit(points, budget):
    """Bodies at which the line through the measured (bodies, ms) points
    crosses `budget`, on log-log axes between the two sizes around it."""
    points = sorted(points)
    if not points:
        return "no data"
    if all(t <= budget for _, t in points):
        return f"over {num(points[-1][0])}"
    if points[0][1] > budget:
        return f"under {num(points[0][0])}"
    for (n0, t0), (n1, t1) in zip(points, points[1:]):
        if t0 <= budget < t1:
            if t0 <= 0:
                return num(n0)
            slope = math.log(t1 / t0) / math.log(n1 / n0)
            n = n0 * (budget / t0) ** (1 / slope)
            digits = max(0, int(math.log10(n)) - 1)
            return num(round(n, -digits))
    return "not monotone"


def curve(rows, machine, file_filter, value="median_ms"):
    out = collections.defaultdict(dict)
    for r in rows:
        if r["machine"] == machine and file_filter(r["file"]):
            out[(r["scene"], r["solver"], int(r["threads"]))][int(r["bodies"])] = r
    return out


def print_curve(rows, machine, title, file_filter):
    data = curve(rows, machine, file_filter)
    if not data:
        return
    sizes = sorted({n for d in data.values() for n in d})
    print(f"\n### {title}\n")
    print("Median ms per tick (the worst single tick in brackets).\n")
    print("| Scene | Solver | Threads | " + " | ".join(num(n) for n in sizes) + " |")
    print("|---|---|---:|" + "---:|" * len(sizes))
    for key in sorted(data, key=lambda k: (SCENES.index(k[0]) if k[0] in SCENES else 99, k[1] != "order_free", k[2])):
        cells = []
        for n in sizes:
            r = data[key].get(n)
            cells.append(f"{ms(r['median_ms'])} ({ms(r['worst_ms'])})" if r else "")
        print(f"| {key[0]} | {key[1]} | {key[2]} | " + " | ".join(cells) + " |")
    print(f"\n### {title}: bodies that fit a budget\n")
    print("From the medians, on a straight line between the two measured sizes around the budget (log-log).\n")
    print("| Scene | Solver | Threads | 16 ms | 4 ms | 1 ms |")
    print("|---|---|---:|---:|---:|---:|")
    for key in sorted(data, key=lambda k: (SCENES.index(k[0]) if k[0] in SCENES else 99, k[1] != "order_free", k[2])):
        points = [(n, float(r["median_ms"])) for n, r in data[key].items()]
        print(f"| {key[0]} | {key[1]} | {key[2]} | " + " | ".join(fit(points, b) for b in BUDGETS) + " |")
    print(f"\n### {title}: noise and memory\n")
    print("Noise: how far the slowest repeat of a tick is above the fastest, middle tick. Quiet: the fastest repeat of each tick, middle tick.\n")
    print("| Scene | Solver | Threads | Bodies | Pairs | Asleep | Speed | Median ms | Quiet ms | Noise % | Allocated kB/tick | Allocations/tick |")
    print("|---|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|")
    for key in sorted(data, key=lambda k: (SCENES.index(k[0]) if k[0] in SCENES else 99, k[1] != "order_free", k[2])):
        for n in sizes:
            r = data[key].get(n)
            if r and n in (1000, 20000, 100000):
                print(
                    f"| {key[0]} | {key[1]} | {key[2]} | {num(n)} | {num(r['pairs'])} | {num(r['asleep'])} | {r.get('speed', '')} | {ms(r['median_ms'])} | {ms(r['quiet_ms'])} | {r['noise_pct']} | {num(float(r['alloc_kb_per_tick']))} | {num(r['allocs_per_tick'])} |"
                )


STEPS = [
    ("gather_ms", "copy bodies out of the world"),
    ("order_ms", "put bodies in cell order"),
    ("links_ms", "links: group, free motion"),
    ("still_scan_ms", "anything awake?"),
    ("pairs_ms", "pair search"),
    ("solve_ms", "solve (estimate + passes)"),
    ("wake_ms", "wake sleepers"),
    ("finish_ms", "final state per body"),
    ("stats_ms", "count for stats"),
    ("write_back_ms", "write back to the world"),
    ("drop_ms", "free the tick's vectors"),
]
PARTS = [
    ("solve_setup_ms", "set-up (allocate and fill pass states)"),
    ("solve_estimate_ms", "impact estimate"),
    ("solve_first_last_ms", "first + last pass"),
    ("solve_middle_ms", "the passes between"),
]


def print_profile(rows, machine):
    rows = [r for r in rows if r["machine"] == machine]
    if not rows:
        return
    print(f"\n### Where a tick goes ({machine})\n")
    print("Share of the tick per step, order-free solver; the fastest repeat of each tick, middle tick. The last four columns split the solve (measured by running it again with fewer passes).\n")
    names = [s[1] for s in STEPS] + [p[1] for p in PARTS]
    print("| Scene | Bodies | Threads | Tick ms | " + " | ".join(names) + " |")
    print("|---|---:|---:|---:|" + "---:|" * len(names))
    order = lambda r: (SCENES.index(r["scene"]) if r["scene"] in SCENES else 99, int(r["bodies"]), int(r["threads"]))
    for r in sorted(rows, key=order):
        total = float(r["total_ms"]) or 1e-9
        solve = float(r["solve_ms"]) or 1e-9
        split = sum(float(r[p[0]]) for p in PARTS) or 1e-9
        cells = [f"{100 * float(r.get(s[0], 0)) / total:.1f}%" for s in STEPS]
        # The parts were timed in separate runs: scale them to the solve's share.
        cells += [f"{100 * float(r[p[0]]) / split * solve / total:.1f}%" for p in PARTS]
        print(f"| {r['scene']} | {num(r['bodies'])} | {r['threads']} | {ms(r['total_ms'])} | " + " | ".join(cells) + " |")
    print(f"\n### Cost per pair and pass ({machine}, 1 thread)\n")
    print("Nanoseconds of one middle pass per pair, and of the pair search per body: flat lines mean the cost is arithmetic, rising ones mean memory.\n")
    print("| Scene | Bodies | Pairs per body | ns per pair per pass | Pair search ns per body | Everything else ns per body |")
    print("|---|---:|---:|---:|---:|---:|")
    for r in sorted(rows, key=order):
        if r["threads"] != "1" or 2 * int(r["pairs"]) < int(r["bodies"]):
            continue
        passes = max(int(r["iterations"]) - 2, 1)
        bodies, pairs = int(r["bodies"]), int(r["pairs"])
        other = float(r["total_ms"]) - float(r["solve_ms"]) - float(r["pairs_ms"])
        print(
            f"| {r['scene']} | {num(bodies)} | {pairs / bodies:.1f} | {1e6 * float(r['solve_middle_ms']) / passes / pairs:.0f} | {1e6 * float(r['pairs_ms']) / bodies:.0f} | {1e6 * other / bodies:.0f} |"
        )


def print_rollback(rows, machine):
    rows = [r for r in rows if r["machine"] == machine]
    if not rows:
        return
    print(f"\n### Rollback ({machine})\n")
    print("Through `Game`: a step with nothing late, keeping one tick of history, going back 1 and 16 ticks, and a step that first runs 1, 4 and 16 ticks again, in ms. The last column is the step that is 16 late, in steps on time: 17 would be the ticks alone.\n")
    print("| Scene | Bodies | Threads | Tick | Step | Keep a tick | Kept kB | Back 1 | Back 16 | Late by 1 | by 4 | by 16 | by 16, in steps |")
    print("|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|")
    order = lambda r: (SCENES.index(r["scene"]) if r["scene"] in SCENES else 99, int(r["bodies"]), int(r["threads"]))
    for r in sorted(rows, key=order):
        step, late16 = float(r["step_ms"]), float(r["late16_ms"])
        print(
            f"| {r['scene']} | {num(r['bodies'])} | {r['threads']} | {ms(r['tick_ms'])} | {ms(r['step_ms'])} | {ms(r['keep_ms'])} | {num(float(r['kept_kb_per_tick']))} | {ms(r['back1_ms'])} | {ms(r['back16_ms'])} | {ms(r['late1_ms'])} | {ms(r['late4_ms'])} | {ms(late16)} | {late16 / step:.1f} |"
        )


def print_order(rows, machine):
    """Shuffled against spatial row order, from runs of the same length."""
    base, spatial = {}, {}
    for r in rows:
        if r["machine"] != machine or r["solver"] != "order_free":
            continue
        key = (r["scene"], int(r["bodies"]), int(r["threads"]))
        if "spatial" in r["file"]:
            spatial[key] = r
        elif "threads" in r["file"] or "curve-big" in r["file"]:
            base[key] = r
    both = sorted((k for k in spatial if k in base), key=lambda k: (k[1], k[2], SCENES.index(k[0]) if k[0] in SCENES else 99))
    if not both:
        return
    print(f"\n### Row order: shuffled against spatial ({machine})\n")
    print("The same ticks with rows created in a shuffled order and cell by cell; quiet ms. Runs of other sessions differ by 3 to 16% on their own.\n")
    print("| Bodies | Threads | Scene | Shuffled | Spatial | Change | Same result bits |")
    print("|---:|---:|---|---:|---:|---:|---|")
    for k in both:
        a, b = float(base[k]["quiet_ms"]), float(spatial[k]["quiet_ms"])
        same = "yes" if base[k]["hash"] == spatial[k]["hash"] else "NO"
        print(f"| {num(k[1])} | {k[2]} | {k[0]} | {ms(a)} | {ms(b)} | {100 * (b - a) / a:+.0f}% | {same} |")


def print_machines(rows):
    """End states of the same runs on two machines."""
    kevin = {(r["scene"], r["bodies"]): r["hash"] for r in rows if r["file"] == "kevin-threads" and r["solver"] == "order_free"}
    mac = {(r["scene"], r["bodies"]): r["hash"] for r in rows if r["file"] == "mac-curve" and r["solver"] == "order_free"}
    both = sorted(k for k in kevin if k in mac)
    if not both:
        return
    print("\n### The same bits on both machines\n")
    print("End state after the warm-up and 33 ticks, order-free solver: hash on Kevin (x86-64, Windows) and on the Mac (arm64, macOS).\n")
    print("| Scene | Bodies | Kevin | Mac | Same |")
    print("|---|---:|---|---|---|")
    for k in both:
        print(f"| {k[0]} | {num(k[1])} | `{kevin[k]}` | `{mac[k]}` | {'yes' if kevin[k] == mac[k] else 'NO'} |")


def main():
    folder = sys.argv[1] if len(sys.argv) > 1 else "docs/perf/data"
    rows = read(folder)
    print("# Physics cost: the measured tables\n")
    print("Made by `docs/perf/tools/summarize.py` from the logs in `docs/perf/data/`. Do not edit; run it again. What the scenes are, how to run them and what the numbers mean: `README.md` beside this file.")
    plain = lambda f: "curve" in f
    print_curve(rows["CURVE"], "kevin", "Kevin (24 logical cores, Windows x86-64)", plain)
    print_curve(rows["CURVE"], "mac", "Mac (M1 Max, 10 cores, macOS arm64)", plain)
    print_curve(rows["CURVE"], "kevin", "Kevin, rows in spatial order", lambda f: "spatial" in f)
    print_curve(rows["CURVE"], "kevin", "Kevin, by thread count", lambda f: "threads" in f)
    print_order(rows["CURVE"], "kevin")
    print_machines(rows["CURVE"])
    for machine in ("kevin", "mac"):
        print_profile(rows["PROFILE"], machine)
    for machine in ("kevin", "mac"):
        print_rollback(rows["ROLLBACK"], machine)
    # What each finished item of the plan changed: its own folder of logs, and
    # its before/after section (tables by compare.py).
    for section in sorted(glob.glob(os.path.join(folder, "*", "section.md"))):
        print("\n" + open(section).read().rstrip())


if __name__ == "__main__":
    main()
