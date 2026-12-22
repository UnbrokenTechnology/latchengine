## Item C, sleeping bodies cost nothing (2026-12-22)

**New figures, measured on 22 Dec 2026 on the whole-number solver** (after #100, #106 and #93). They replace those taken before the rebase, which were against `karen/perf-profile` with its float solver. Before: `199e2bc` (#93). After: `cf4b98f` (#103).

Kevin (24 logical cores, Windows x86-64). Four builds (#93, #103, #105, #107) ran in turn in one session, in the opposite order in the second round. Each cell is the fastest `quiet_ms` of the two rounds; "spread" is how far the slower round was above it. Other jobs used Kevin too, so a change below the spread proves nothing. 2,000, 10,000 and 100,000 bodies were not measured again.

```
physics_bench curve --sizes 1000,20000 --threads 1,0 --solvers order_free --ticks 50 --repeats 5
physics_bench curve --scenes pile,strewn,sparse --sizes 5000,50000 --threads 1,0 --solvers order_free --ticks 30 --repeats 3
physics_bench profile --sizes 20000 --threads 1,0 --ticks 20 --repeats 3
```

Logs: `docs/perf/data/2026-12-22-restack/` (`93-*.log`, `103-*.log`; `run.py` made them). The older logs in the folder of this section are from before the rebase.

The end-state hash of every case is the one from before, on 1 and on 24 threads. What changed: a tick now searches and solves only the bodies near something that moves, and returns at once when nothing does. `pile_asleep` (all asleep; from 2,000 bodies up a few of them stir now and then) and `strewn` (93% asleep) gain. The scenes without sleepers, and `sparse` (2% asleep: the active set is not tried below one still body in eight), show no change that the spread does not explain.

| Scene | Solver | Threads | Bodies | Before ms | After ms | Change | Spread before / after | Memory asked for per tick, kB | Allocations per tick | Same bits |
|---|---|---:|---:|---:|---:|---:|---:|---:|---:|---|
| pile_asleep | order_free | 1 | 1,000 | 0.239 | 0.023 | -90% | 1% / 1% | 610 to 230 | 42 to 28 | yes |
| pile_asleep | order_free | 1 | 5,000 | 5.77 | 0.691 | -88% | 5% / 5% | 5,217 to 1,844 | 224 to 223 | yes |
| pile_asleep | order_free | 1 | 20,000 | 29.7 | 3.06 | -90% | 0% / 9% | 20,979 to 7,032 | 436 to 333 | yes |
| pile_asleep | order_free | 1 | 50,000 | 80.4 | 9.56 | -88% | 1% / 1% | 48,397 to 14,929 | 1,357 to 738 | yes |
| pile_asleep | order_free | 24 | 1,000 | 0.400 | 0.023 | -94% | 5% / 5% | 613 to 230 | 237 to 35 | yes |
| pile_asleep | order_free | 24 | 5,000 | 2.77 | 1.07 | -61% | 7% / 2% | 5,171 to 1,848 | 8,592 to 655 | yes |
| pile_asleep | order_free | 24 | 20,000 | 9.58 | 3.33 | -65% | 1% / 18% | 20,809 to 7,042 | 20,620 to 1,093 | yes |
| pile_asleep | order_free | 24 | 50,000 | 24.2 | 10.3 | -57% | 12% / 3% | 49,040 to 14,955 | 34,360 to 2,681 | yes |
| pile_awake | order_free | 1 | 1,000 | 4.86 | 4.83 | -1% | 0% / 1% | 917 to 917 | 169 to 169 | yes |
| pile_awake | order_free | 1 | 5,000 | 26.3 | 26.3 | -0% | 5% / 1% | 5,445 to 5,445 | 534 to 534 | yes |
| pile_awake | order_free | 1 | 20,000 | 122 | 124 | +2% | 1% / 3% | 21,957 to 21,957 | 1,783 to 1,783 | yes |
| pile_awake | order_free | 1 | 50,000 | 368 | 360 | -2% | 16% / 1% | 50,299 to 50,299 | 4,144 to 4,144 | yes |
| pile_awake | order_free | 24 | 1,000 | 3.07 | 2.91 | -5% | 2% / 8% | 966 to 966 | 2,623 to 2,649 | yes |
| pile_awake | order_free | 24 | 5,000 | 5.93 | 5.84 | -2% | 519% / 4% | 5,394 to 5,396 | 9,236 to 9,327 | yes |
| pile_awake | order_free | 24 | 20,000 | 16.7 | 16.9 | +1% | 7% / 4% | 21,747 to 21,741 | 22,896 to 23,060 | yes |
| pile_awake | order_free | 24 | 50,000 | 39.5 | 45.0 | +14% | 1% / 1% | 51,203 to 51,206 | 39,372 to 39,235 | yes |
| mixed | order_free | 1 | 1,000 | 13.6 | 13.8 | +1% | 0% / 1% | 1,750 to 1,750 | 3,884 to 3,884 | yes |
| mixed | order_free | 1 | 20,000 | 374 | 368 | -2% | 0% / 2% | 38,284 to 38,284 | 80,891 to 80,891 | yes |
| mixed | order_free | 24 | 1,000 | 9.13 | 9.35 | +3% | 2% / 4% | 1,799 to 1,799 | 6,390 to 6,392 | yes |
| mixed | order_free | 24 | 20,000 | 48.5 | 47.5 | -2% | 49% / 0% | 38,274 to 38,267 | 99,652 to 103,131 | yes |
| slide | order_free | 1 | 1,000 | 8.50 | 8.52 | +0% | 24% / 0% | 1,211 to 1,211 | 1,523 to 1,523 | yes |
| slide | order_free | 1 | 20,000 | 305 | 301 | -2% | 2% / 1% | 30,380 to 30,380 | 26,624 to 26,624 | yes |
| slide | order_free | 24 | 1,000 | 7.18 | 6.17 | -14% | 9% / 2% | 1,248 to 1,254 | 3,782 to 4,059 | yes |
| slide | order_free | 24 | 20,000 | 66.0 | 65.4 | -1% | 2% / 4% | 30,378 to 30,382 | 47,482 to 49,195 | yes |
| logs | order_free | 1 | 1,000 | 4.83 | 4.78 | -1% | 2% / 3% | 5,100 to 5,100 | 44,663 to 44,663 | yes |
| logs | order_free | 1 | 20,000 | 113 | 118 | +4% | 1% / 8% | 101,354 to 101,354 | 890,791 to 890,791 | yes |
| logs | order_free | 24 | 1,000 | 5.68 | 4.82 | -15% | 6% / 11% | 4,917 to 4,920 | 49,845 to 50,085 | yes |
| logs | order_free | 24 | 20,000 | 71.5 | 70.9 | -1% | 3% / 2% | 100,754 to 100,755 | 959,490 to 959,867 | yes |
| sparse | order_free | 1 | 1,000 | 0.437 | 0.442 | +1% | 3% / 1% | 753 to 753 | 65 to 65 | yes |
| sparse | order_free | 1 | 5,000 | 2.56 | 2.56 | +0% | 2% / 11% | 4,463 to 4,463 | 76 to 76 | yes |
| sparse | order_free | 1 | 20,000 | 13.7 | 13.8 | +1% | 5% / 4% | 17,866 to 17,866 | 149 to 149 | yes |
| sparse | order_free | 1 | 50,000 | 34.6 | 36.3 | +5% | 11% / 1% | 40,914 to 40,914 | 134 to 134 | yes |
| sparse | order_free | 24 | 1,000 | 0.790 | 0.798 | +1% | 4% / 2% | 792 to 793 | 1,913 to 1,927 | yes |
| sparse | order_free | 24 | 5,000 | 2.04 | 2.11 | +3% | 9% / 2% | 4,421 to 4,424 | 5,911 to 6,277 | yes |
| sparse | order_free | 24 | 20,000 | 7.21 | 7.16 | -1% | 6% / 17% | 17,628 to 17,631 | 12,815 to 13,019 | yes |
| sparse | order_free | 24 | 50,000 | 19.7 | 17.9 | -9% | 0% / 10% | 41,012 to 41,007 | 18,802 to 17,281 | yes |
| strewn | order_free | 1 | 1,000 | 0.486 | 0.111 | -77% | 1% / 1% | 835 to 336 | 81 to 96 | yes |
| strewn | order_free | 1 | 5,000 | 2.77 | 0.751 | -73% | 1% / 0% | 4,557 to 1,979 | 147 to 143 | yes |
| strewn | order_free | 1 | 20,000 | 15.2 | 4.03 | -74% | 2% / 10% | 18,228 to 8,010 | 388 to 293 | yes |
| strewn | order_free | 1 | 50,000 | 39.4 | 10.5 | -73% | 3% / 1% | 41,851 to 17,096 | 802 to 506 | yes |
| strewn | order_free | 24 | 1,000 | 0.856 | 0.316 | -63% | 2% / 1% | 823 to 337 | 2,096 to 264 | yes |
| strewn | order_free | 24 | 5,000 | 2.21 | 1.20 | -46% | 8% / 1% | 4,590 to 1,987 | 6,697 to 908 | yes |
| strewn | order_free | 24 | 20,000 | 8.00 | 4.25 | -47% | 0% / 13% | 18,300 to 8,055 | 14,596 to 3,490 | yes |
| strewn | order_free | 24 | 50,000 | 18.3 | 10.6 | -42% | 15% / 8% | 42,216 to 17,175 | 21,469 to 6,392 | yes |

Bodies that fit a budget (quiet ms, before to after; interpolated between 1,000, 5,000, 20,000 and 50,000):

| Scene | Threads | 16 ms | 4 ms | 1 ms |
|---|---:|---:|---:|---:|
| pile_asleep | 1 | 12,000 to over 50,000 | 4,200 to 25,000 | 2,100 to 7,100 |
| pile_asleep | 24 | 33,000 to over 50,000 | 7,500 to 23,000 | 2,100 to 4,900 |
| pile_awake | 1 | 3,100 to 3,100 | under 1,000 to under 1,000 | under 1,000 to under 1,000 |
| pile_awake | 24 | 19,000 to 19,000 | 1,900 to 2,100 | under 1,000 to under 1,000 |
| mixed | 1 | 1,200 to 1,100 | under 1,000 to under 1,000 | under 1,000 to under 1,000 |
| mixed | 24 | 2,700 to 2,700 | under 1,000 to under 1,000 | under 1,000 to under 1,000 |
| slide | 1 | 1,700 to 1,700 | under 1,000 to under 1,000 | under 1,000 to under 1,000 |
| slide | 24 | 2,900 to 3,400 | under 1,000 to under 1,000 | under 1,000 to under 1,000 |
| logs | 1 | 3,100 to 3,100 | under 1,000 to under 1,000 | under 1,000 to under 1,000 |
| logs | 24 | 3,400 to 3,800 | under 1,000 to under 1,000 | under 1,000 to under 1,000 |
| sparse | 1 | 23,000 to 23,000 | 7,200 to 7,200 | 2,100 to 2,100 |
| sparse | 24 | 41,000 to 45,000 | 10,000 to 10,000 | 1,500 to 1,500 |
| strewn | 1 | 21,000 to over 50,000 | 6,700 to 20,000 | 1,900 to 6,300 |
| strewn | 24 | 43,000 to over 50,000 | 9,500 to 19,000 | 1,300 to 4,000 |

Where the tick goes, 20,000 bodies, ms, before to after (`profile`, the quietest of three runs a side):

| Scene | Threads | Whole tick | Copy bodies out | Cell order | Choose the active set | Pair search | Solve | Solve: set-up | Free |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| pile_asleep | 1 | 30.36 to 3.72 | 2.06 to 1.76 | 0.00 to 0.00 | 0.06 to 0.83 | 19.53 to 0.37 | 7.52 to 0.34 | 2.24 to 0.01 | 0.40 to 0.10 |
| pile_asleep | 24 | 10.16 to 3.90 | 1.48 to 1.34 | 0.00 to 0.00 | 0.10 to 1.02 | 3.89 to 0.36 | 3.17 to 0.48 | 1.57 to 0.09 | 0.52 to 0.12 |
| pile_awake | 1 | 122 to 120 | 2.04 to 1.88 | 0.00 to 0.00 | 0.06 to 0.09 | 21.56 to 21.98 | 96.22 to 93.39 | 2.09 to 1.99 | 0.70 to 0.44 |
| pile_awake | 24 | 16.84 to 15.95 | 1.89 to 1.33 | 0.00 to 0.00 | 0.05 to 0.10 | 3.67 to 3.52 | 9.80 to 9.68 | 2.00 to 1.56 | 0.71 to 0.53 |
| mixed | 1 | 363 to 369 | 1.87 to 1.41 | 0.00 to 0.00 | 0.06 to 0.10 | 18.80 to 18.88 | 340 to 347 | 2.80 to 2.80 | 0.36 to 0.32 |
| mixed | 24 | 47.64 to 48.05 | 1.47 to 1.37 | 0.00 to 0.00 | 0.06 to 0.09 | 3.63 to 3.65 | 40.33 to 41.37 | 1.93 to 1.95 | 0.66 to 0.51 |
| slide | 1 | 310 to 301 | 1.97 to 1.83 | 0.00 to 0.00 | 0.06 to 0.09 | 18.30 to 18.18 | 286 to 278 | 2.55 to 2.32 | 0.51 to 0.33 |
| slide | 24 | 73.84 to 68.44 | 1.99 to 1.44 | 0.00 to 0.00 | 0.05 to 0.10 | 3.89 to 3.76 | 63.69 to 57.34 | 2.04 to 1.91 | 0.66 to 0.62 |
| logs | 1 | 115 to 118 | 1.95 to 1.83 | 0.00 to 0.00 | 0.02 to 0.04 | 11.80 to 11.87 | 89.53 to 92.49 | 2.03 to 1.94 | 0.85 to 0.59 |
| logs | 24 | 74.20 to 75.51 | 1.49 to 1.63 | 0.00 to 0.00 | 0.04 to 0.06 | 3.25 to 3.44 | 57.05 to 57.69 | 1.54 to 1.67 | 1.06 to 0.99 |
| sparse | 1 | 13.98 to 14.03 | 1.40 to 1.36 | 0.00 to 0.00 | 0.06 to 0.12 | 5.04 to 4.90 | 5.68 to 5.79 | 1.17 to 1.15 | 0.30 to 0.31 |
| sparse | 24 | 7.21 to 7.01 | 1.60 to 1.46 | 0.00 to 0.00 | 0.10 to 0.13 | 1.78 to 1.79 | 2.64 to 2.36 | 1.52 to 1.40 | 0.46 to 0.45 |
| strewn | 1 | 15.62 to 3.56 | 1.32 to 1.24 | 0.00 to 0.00 | 0.06 to 0.81 | 6.17 to 0.31 | 6.00 to 0.38 | 1.15 to 0.02 | 0.34 to 0.11 |
| strewn | 24 | 7.68 to 4.50 | 1.33 to 1.34 | 0.00 to 0.00 | 0.05 to 1.10 | 2.20 to 0.45 | 2.76 to 0.63 | 1.32 to 0.08 | 0.34 to 0.16 |

Two cases of this table or of the next pull request's read slower or faster on 24 threads than their neighbours, so they ran again in four more rounds. The ranges overlap: no change in either.

| Case, 24 threads | Before: quiet ms of each run | After |
|---|---|---|
| slide, 1,000 bodies | 5.83, 6.72, 5.81, 6.92 | 6.27, 6.06, 5.84, 6.59 |
| pile_awake, 50,000 bodies | 44.0, 40.1, 44.1, 41.4 | 45.1, 44.5, 44.5, 39.2 |

What is left of a sleeping world's tick is set-up on one thread: copying all bodies out of the world (item D) and choosing the set (a grid over the still bodies, built anew every tick).
