#!/usr/bin/env python3
"""Self time by kind of work from a macOS `sample` report of physics_bench.

    ./target/release/examples/physics_bench curve --threads 1 --scenes mixed --sizes 5000 --ticks 400 --repeats 1 --solvers order_free &
    sleep 9; sample $! 10 1 -mayDie -file mixed5000.sample.txt
    python3 docs/perf/tools/sample_by_function.py mixed5000.sample.txt

`sample` names symbols, and a release build inlines a whole solver pass into
one symbol (the rayon helper that runs `solver::relax`), so this cannot split
a pass further. What it adds to the step timers of `physics_bench profile`
is the time inside the allocator and in memset/memmove, wherever it is spent.
Threads that only wait (parked workers, a thread in a join) are left out.
"""
import collections
import re
import sys

LINE = re.compile(r"^([ +!:|]*?)(\d+) (\S.*?)  \(in ([^)]+)\)")
WAITING = ("__psynch_cvwait", "__ulock_wait", "semaphore_wait", "mach_msg", "kevent", "__workq_kernreturn", "swtch_pri", "_pthread_cond_wait")
# First match wins.
KINDS = [
    ("memory: allocator", ("libsystem_malloc", "__rust_alloc", "__rust_dealloc", "__rust_realloc", "madvise", "mmap", "munmap")),
    ("memory: memset, memmove, bzero", ("memset", "memmove", "memcpy", "bzero")),
    ("impact estimate (impact.rs)", ("6impact",)),
    ("pair search (relations.rs, sort, segment distance)", ("close_pairs", "9relations", "5slice4sort", "segment_distance")),
    ("links (link_groups.rs, link_solve.rs)", ("link_groups", "link_solve")),
    ("solver passes (solver.rs relax, pair_push.rs, light_body.rs)", ("pair_push", "light_body", "6solver", "grain_envelope")),
    ("wake (wake.rs)", ("4wake",)),
    ("gather, write back", ("6gather", "4body", "writeback", "write_back")),
    ("clock, benchmark itself", ("mach_absolute_time", "13physics_bench", "clock_gettime")),
]


def self_times(path):
    graph = open(path).read().split("Call graph:")[1].split("Total number in stack")[0]
    nodes = []  # depth, count, symbol, samples of children
    for raw in graph.splitlines():
        m = LINE.match(raw)
        if m:
            nodes.append([len(m.group(1)), int(m.group(2)), m.group(3) + " [" + m.group(4) + "]", 0])
    stack = []
    for node in nodes:
        while stack and stack[-1][0] >= node[0]:
            stack.pop()
        if stack:
            stack[-1][3] += node[1]
        stack.append(node)
    out = collections.Counter()
    for _, count, symbol, children in nodes:
        if count > children:
            out[symbol] += count - children
    return out


def main():
    by_symbol = self_times(sys.argv[1])
    kinds, total, waiting = collections.Counter(), 0, 0
    for symbol, samples in by_symbol.items():
        if any(w in symbol for w in WAITING):
            waiting += samples
            continue
        total += samples
        kinds[next((kind for kind, marks in KINDS if any(m in symbol for m in marks)), "other")] += samples
    print(f"{total} samples at work ({waiting} waiting left out)")
    for kind, n in kinds.most_common():
        print(f"  {100 * n / total:5.1f}%  {n:6}  {kind}")
    print("Largest symbols:")
    shown = [(s, n) for s, n in by_symbol.most_common(14) if not any(w in s for w in WAITING)]
    for symbol, n in shown:
        short = re.sub(r"[A-Z][a-z]?[0-9A-Za-z]*_", "", symbol)[-90:]
        print(f"  {100 * n / total:5.1f}%  {n:6}  ...{short}")


if __name__ == "__main__":
    main()
