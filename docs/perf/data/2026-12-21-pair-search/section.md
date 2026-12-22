## 2026-12-22, item 3 (A pair search, S cell order): before and after

**New figures, measured on 22 Dec 2026 on the whole-number solver** (after #100, #106 and #93). They replace those taken before the rebase, which were against `karen/perf-profile` with its float solver. Before: `d037bd4` (#105). After: `3234776` (#107).

Kevin (24 logical cores, Windows x86-64). Four builds (#93, #103, #105, #107) ran in turn in one session, in the opposite order in the second round. Each cell is the fastest `quiet_ms` of the two rounds; "spread" is how far the slower round was above it. Other jobs used Kevin too, so a change below the spread proves nothing. 2,000, 10,000 and 100,000 bodies were not measured again.

```
physics_bench curve --sizes 1000,20000 --threads 1,0 --solvers order_free --ticks 50 --repeats 5
physics_bench curve --scenes pile,strewn,sparse --sizes 5000,50000 --threads 1,0 --solvers order_free --ticks 30 --repeats 3
physics_bench profile --sizes 20000 --threads 1,0 --ticks 20 --repeats 3
```

Logs: `docs/perf/data/2026-12-22-restack/` (`105-*.log`, `107-*.log`; `run.py` made them). The older logs in the folder of this section are from before the rebase.

The end-state hash is the same in all 44 cases, on 1 and 24 threads. Rows in the default shuffled order.

| Scene | Solver | Threads | Bodies | Before ms | After ms | Change | Spread before / after | Memory asked for per tick, kB | Allocations per tick | Same bits |
|---|---|---:|---:|---:|---:|---:|---:|---:|---:|---|
| pile_asleep | order_free | 1 | 1,000 | 0.021 | 0.020 | -5% | 7% / 12% | 3 to 2 | 16 to 15 | yes |
| pile_asleep | order_free | 1 | 5,000 | 0.411 | 0.366 | -11% | 0% / 16% | 148 to 111 | 205 to 188 | yes |
| pile_asleep | order_free | 1 | 20,000 | 1.28 | 1.24 | -3% | 3% / 2% | 378 to 312 | 313 to 297 | yes |
| pile_asleep | order_free | 1 | 50,000 | 4.35 | 4.13 | -5% | 1% / 11% | 993 to 827 | 717 to 697 | yes |
| pile_asleep | order_free | 24 | 1,000 | 0.021 | 0.020 | -3% | 7% / 0% | 3 to 2 | 23 to 15 | yes |
| pile_asleep | order_free | 24 | 5,000 | 0.759 | 0.425 | -44% | 1% / 59% | 152 to 111 | 633 to 188 | yes |
| pile_asleep | order_free | 24 | 20,000 | 1.49 | 1.36 | -9% | 10% / 2% | 388 to 312 | 1,076 to 298 | yes |
| pile_asleep | order_free | 24 | 50,000 | 4.31 | 4.40 | +2% | 7% / 1% | 1,019 to 827 | 2,661 to 708 | yes |
| pile_awake | order_free | 1 | 1,000 | 4.80 | 4.39 | -8% | 2% / 0% | 339 to 266 | 154 to 134 | yes |
| pile_awake | order_free | 1 | 5,000 | 25.7 | 22.7 | -12% | 5% / 37% | 2,050 to 1,758 | 516 to 533 | yes |
| pile_awake | order_free | 1 | 20,000 | 117 | 96.3 | -18% | 3% / 1% | 8,378 to 6,971 | 1,763 to 1,887 | yes |
| pile_awake | order_free | 1 | 50,000 | 350 | 274 | -22% | 5% / 35% | 19,039 to 17,101 | 4,123 to 4,488 | yes |
| pile_awake | order_free | 24 | 1,000 | 2.83 | 2.80 | -1% | 9% / 1% | 388 to 266 | 2,623 to 134 | yes |
| pile_awake | order_free | 24 | 5,000 | 5.33 | 4.26 | -20% | 7% / 10% | 1,999 to 1,759 | 8,999 to 825 | yes |
| pile_awake | order_free | 24 | 20,000 | 12.3 | 9.63 | -22% | 2% / 1% | 8,169 to 6,976 | 22,492 to 3,101 | yes |
| pile_awake | order_free | 24 | 50,000 | 33.1 | 23.8 | -28% | 1% / 8% | 19,949 to 17,116 | 39,516 to 6,913 | yes |
| mixed | order_free | 1 | 1,000 | 13.8 | 13.5 | -2% | 1% / 0% | 1,089 to 1,051 | 3,551 to 3,554 | yes |
| mixed | order_free | 1 | 20,000 | 364 | 308 | -15% | 6% / 2% | 23,044 to 22,573 | 75,049 to 75,283 | yes |
| mixed | order_free | 24 | 1,000 | 9.21 | 8.72 | -5% | 1% / 6% | 1,139 to 1,051 | 6,082 to 3,554 | yes |
| mixed | order_free | 24 | 20,000 | 41.7 | 36.2 | -13% | 2% / 5% | 23,032 to 22,580 | 97,269 to 76,913 | yes |
| slide | order_free | 1 | 1,000 | 8.51 | 8.20 | -4% | 1% / 0% | 567 to 537 | 1,338 to 1,342 | yes |
| slide | order_free | 1 | 20,000 | 290 | 240 | -18% | 3% / 1% | 15,441 to 14,881 | 24,093 to 23,969 | yes |
| slide | order_free | 24 | 1,000 | 7.17 | 5.41 | -25% | 1% / 4% | 610 to 537 | 3,894 to 1,342 | yes |
| slide | order_free | 24 | 20,000 | 57.7 | 52.2 | -10% | 1% / 5% | 15,439 to 14,874 | 46,360 to 25,512 | yes |
| logs | order_free | 1 | 1,000 | 4.78 | 4.45 | -7% | 2% / 2% | 4,528 to 4,469 | 44,647 to 44,630 | yes |
| logs | order_free | 1 | 20,000 | 109 | 93.9 | -14% | 0% / 3% | 87,775 to 87,181 | 890,770 to 890,863 | yes |
| logs | order_free | 24 | 1,000 | 5.17 | 4.61 | -11% | 1% / 10% | 4,349 to 4,269 | 50,096 to 47,642 | yes |
| logs | order_free | 24 | 20,000 | 67.2 | 64.0 | -5% | 2% / 2% | 87,155 to 86,478 | 960,822 to 941,564 | yes |
| sparse | order_free | 1 | 1,000 | 0.431 | 0.336 | -22% | 1% / 1% | 175 to 164 | 50 to 51 | yes |
| sparse | order_free | 1 | 5,000 | 2.25 | 1.77 | -21% | 1% / 0% | 1,069 to 1,146 | 58 to 102 | yes |
| sparse | order_free | 1 | 20,000 | 10.1 | 7.50 | -26% | 2% / 2% | 4,288 to 4,339 | 130 to 266 | yes |
| sparse | order_free | 1 | 50,000 | 27.0 | 21.6 | -20% | 1% / 1% | 9,655 to 10,506 | 115 to 498 | yes |
| sparse | order_free | 24 | 1,000 | 0.722 | 0.388 | -46% | 0% / 10% | 215 to 164 | 1,932 to 51 | yes |
| sparse | order_free | 24 | 5,000 | 1.76 | 1.30 | -26% | 1% / 4% | 1,029 to 1,146 | 6,187 to 102 | yes |
| sparse | order_free | 24 | 20,000 | 3.11 | 2.07 | -33% | 0% / 6% | 4,056 to 4,339 | 13,078 to 266 | yes |
| sparse | order_free | 24 | 50,000 | 6.63 | 5.33 | -20% | 15% / 1% | 9,763 to 10,506 | 20,613 to 498 | yes |
| strewn | order_free | 1 | 1,000 | 0.106 | 0.092 | -13% | 9% / 1% | 87 to 72 | 82 to 77 | yes |
| strewn | order_free | 1 | 5,000 | 0.446 | 0.400 | -10% | 0% / 12% | 246 to 178 | 126 to 120 | yes |
| strewn | order_free | 1 | 20,000 | 2.24 | 1.98 | -12% | 0% / 0% | 1,012 to 743 | 274 to 270 | yes |
| strewn | order_free | 1 | 50,000 | 5.48 | 5.07 | -7% | 1% / 7% | 2,450 to 1,952 | 487 to 504 | yes |
| strewn | order_free | 24 | 1,000 | 0.289 | 0.212 | -27% | 6% / 8% | 88 to 72 | 250 to 77 | yes |
| strewn | order_free | 24 | 5,000 | 0.827 | 0.692 | -16% | 2% / 2% | 254 to 178 | 889 to 123 | yes |
| strewn | order_free | 24 | 20,000 | 2.44 | 1.92 | -21% | 0% / 3% | 1,058 to 743 | 3,490 to 308 | yes |
| strewn | order_free | 24 | 50,000 | 4.84 | 4.23 | -13% | 6% / 6% | 2,525 to 1,953 | 6,001 to 597 | yes |

Bodies that fit a budget (quiet ms, before to after; interpolated between 1,000, 5,000, 20,000 and 50,000):

| Scene | Threads | 16 ms | 4 ms | 1 ms |
|---|---:|---:|---:|---:|
| pile_asleep | 1 | over 50,000 to over 50,000 | 47,000 to 49,000 | 15,000 to 16,000 |
| pile_asleep | 24 | over 50,000 to over 50,000 | 47,000 to 46,000 | 8,800 to 14,000 |
| pile_awake | 1 | 3,200 to 3,600 | under 1,000 to under 1,000 | under 1,000 to under 1,000 |
| pile_awake | 24 | 25,000 to 33,000 | 2,400 to 3,900 | under 1,000 to under 1,000 |
| mixed | 1 | 1,100 to 1,200 | under 1,000 to under 1,000 | under 1,000 to under 1,000 |
| mixed | 24 | 3,000 to 3,600 | under 1,000 to under 1,000 | under 1,000 to under 1,000 |
| slide | 1 | 1,700 to 1,800 | under 1,000 to under 1,000 | under 1,000 to under 1,000 |
| slide | 24 | 3,200 to 4,200 | under 1,000 to under 1,000 | under 1,000 to under 1,000 |
| logs | 1 | 3,200 to 3,500 | under 1,000 to under 1,000 | under 1,000 to under 1,000 |
| logs | 24 | 3,700 to 4,100 | under 1,000 to under 1,000 | under 1,000 to under 1,000 |
| sparse | 1 | 31,000 to 39,000 | 8,500 to 11,000 | 2,300 to 2,900 |
| sparse | 24 | over 50,000 to over 50,000 | 27,000 to 38,000 | 1,800 to 3,500 |
| strewn | 1 | over 50,000 to over 50,000 | 36,000 to 40,000 | 10,000 to 11,000 |
| strewn | 24 | over 50,000 to over 50,000 | 39,000 to 47,000 | 6,400 to 8,200 |

Where the tick goes, 20,000 bodies, ms, before to after (`profile`, the quietest of three runs a side):

| Scene | Threads | Whole tick | Copy bodies out | Cell order | Choose the active set | Pair search | Solve | Solve: set-up | Free |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| pile_asleep | 1 | 1.87 to 1.69 | 0.28 to 0.28 | 0.00 to 0.00 | 0.73 to 0.72 | 0.35 to 0.18 | 0.34 to 0.33 | 0.01 to 0.01 | 0.00 to 0.00 |
| pile_asleep | 24 | 2.28 to 1.75 | 0.07 to 0.09 | 0.00 to 0.00 | 0.96 to 0.87 | 0.41 to 0.09 | 0.49 to 0.43 | 0.05 to 0.07 | 0.00 to 0.00 |
| pile_awake | 1 | 117 to 93.80 | 0.39 to 0.39 | 0.00 to 0.50 | 0.02 to 0.02 | 21.94 to 9.33 | 93.56 to 82.78 | 0.54 to 0.48 | 0.00 to 0.07 |
| pile_awake | 24 | 12.23 to 9.53 | 0.11 to 0.12 | 0.00 to 0.37 | 0.07 to 0.07 | 3.54 to 1.35 | 8.11 to 7.24 | 0.32 to 0.30 | 0.01 to 0.01 |
| mixed | 1 | 362 to 313 | 0.43 to 0.43 | 0.00 to 0.49 | 0.02 to 0.03 | 19.34 to 10.93 | 340 to 301 | 1.53 to 1.45 | 0.01 to 0.01 |
| mixed | 24 | 42.88 to 39.42 | 0.14 to 0.14 | 0.00 to 0.41 | 0.07 to 0.07 | 3.61 to 1.94 | 38.26 to 35.92 | 0.51 to 0.46 | 0.01 to 0.01 |
| slide | 1 | 306 to 249 | 0.44 to 0.44 | 0.00 to 0.56 | 0.03 to 0.03 | 18.38 to 10.93 | 284 to 235 | 1.00 to 0.97 | 0.01 to 0.02 |
| slide | 24 | 60.09 to 54.97 | 0.14 to 0.13 | 0.00 to 0.42 | 0.07 to 0.07 | 3.23 to 1.85 | 53.90 to 49.92 | 0.40 to 0.39 | 0.01 to 0.02 |
| logs | 1 | 108 to 96.08 | 0.41 to 0.43 | 0.00 to 0.65 | 0.03 to 0.03 | 11.72 to 3.68 | 86.66 to 82.18 | 0.39 to 0.38 | 0.16 to 0.17 |
| logs | 24 | 65.43 to 63.21 | 0.20 to 0.21 | 0.00 to 0.56 | 0.03 to 0.03 | 3.23 to 0.77 | 52.21 to 52.13 | 0.35 to 0.27 | 0.27 to 0.35 |
| sparse | 1 | 9.77 to 7.64 | 0.38 to 0.40 | 0.00 to 0.47 | 0.02 to 0.03 | 4.55 to 1.82 | 4.43 to 4.47 | 0.28 to 0.29 | 0.00 to 0.00 |
| sparse | 24 | 3.01 to 2.09 | 0.12 to 0.11 | 0.00 to 0.39 | 0.07 to 0.07 | 1.79 to 0.51 | 0.70 to 0.72 | 0.30 to 0.30 | 0.00 to 0.00 |
| strewn | 1 | 1.78 to 1.62 | 0.29 to 0.29 | 0.00 to 0.03 | 0.67 to 0.68 | 0.28 to 0.07 | 0.37 to 0.37 | 0.01 to 0.01 | 0.00 to 0.00 |
| strewn | 24 | 2.18 to 1.90 | 0.10 to 0.07 | 0.00 to 0.08 | 0.83 to 0.84 | 0.47 to 0.07 | 0.45 to 0.50 | 0.08 to 0.07 | 0.00 to 0.00 |

Two cases ran again in four more rounds:

| Case, 24 threads | Before: quiet ms of each run | After |
|---|---|---|
| slide, 1,000 bodies | 5.48, 6.08, 6.46, 6.09 | 5.57, 5.41, 5.60, 5.53 |
| pile_awake, 50,000 bodies | 31.6, 33.0, 32.8, 31.4 | 22.1, 22.4, 23.1, 23.3 |

`pile_asleep` at 50,000 bodies on 24 threads does not gain (+2%, inside the spread).

The logs of the two settings (`kevin-threshold-256.log`: from how many bodies on the order is made; `kevin-task-512.log`: the size of the search's tasks) are from before the rebase and were not measured again.
