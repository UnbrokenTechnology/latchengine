## Item C, sleeping bodies cost nothing (2026-12-22)

Branch `karen/perf-sleeping-bodies`, commit `d7dd51e`, against its base `fc34c77` (`karen/perf-profile`). Kevin (24 logical cores, Windows x86-64), the two builds run in turn in one night (`data/2026-12-22-sleeping-bodies/ab.sh`: three runs of the base, two of the change, the last base run between them). Each cell is the fastest `quiet_ms` of its runs; "spread" is how far the slowest of them was above it. Other jobs were building on Kevin at the same time, so a change below the spread proves nothing.

```
physics_bench curve --sizes 1000,20000 --threads 1,0 --solvers order_free --ticks 50 --repeats 5
physics_bench curve --scenes pile,strewn,sparse --sizes 2000,5000,10000,50000,100000 --threads 1,0 --solvers order_free --ticks 30 --repeats 3
```

The end-state hash of every case is the one from before, on 1 and on 24 threads. What changed: a tick now searches and solves only the bodies near something that moves, and returns at once when nothing does. `pile_asleep` (all asleep; from 2,000 bodies up a few of them stir now and then) and `strewn` (93% asleep) gain. The scenes without sleepers, and `sparse` (2% asleep: the active set is not tried below one still body in eight), are the same within the spread; the +60% of `sparse` at 1,000 bodies on 24 threads is one lucky base run (its spread is 74%).

| Scene | Solver | Threads | Bodies | Before ms | After ms | Change | Spread before / after | Memory asked for per tick, kB | Allocations per tick | Same bits |
|---|---|---:|---:|---:|---:|---:|---:|---:|---:|---|
| pile_asleep | order_free | 1 | 1,000 | 0.144 | 0.016 | -89% | 28% / 6% | 474 to 137 | 54 to 45 | yes |
| pile_asleep | order_free | 1 | 2,000 | 2.14 | 0.141 | -93% | 16% / 2% | 1,426 to 317 | 135 to 140 | yes |
| pile_asleep | order_free | 1 | 5,000 | 5.94 | 0.354 | -94% | 5% / 38% | 4,086 to 1,079 | 173 to 186 | yes |
| pile_asleep | order_free | 1 | 10,000 | 12.5 | 0.999 | -92% | 12% / 11% | 8,219 to 2,177 | 353 to 274 | yes |
| pile_asleep | order_free | 1 | 20,000 | 28.5 | 1.89 | -93% | 1% / 1% | 15,724 to 4,147 | 382 to 274 | yes |
| pile_asleep | order_free | 1 | 50,000 | 73.7 | 5.50 | -93% | 27% / 1% | 38,001 to 9,019 | 982 to 751 | yes |
| pile_asleep | order_free | 1 | 100,000 | 171 | 12.9 | -92% | 10% / 7% | 76,314 to 18,049 | 3,048 to 1,469 | yes |
| pile_asleep | order_free | 24 | 1,000 | 0.310 | 0.016 | -95% | 16% / 1% | 484 to 137 | 644 to 67 | yes |
| pile_asleep | order_free | 24 | 2,000 | 1.58 | 0.256 | -84% | 3% / 11% | 1,490 to 319 | 3,910 to 276 | yes |
| pile_asleep | order_free | 24 | 5,000 | 2.06 | 0.527 | -74% | 13% / 40% | 4,015 to 1,084 | 7,325 to 458 | yes |
| pile_asleep | order_free | 24 | 10,000 | 3.82 | 1.45 | -62% | 7% / 6% | 8,080 to 2,186 | 12,603 to 919 | yes |
| pile_asleep | order_free | 24 | 20,000 | 6.93 | 2.20 | -68% | 19% / 4% | 15,559 to 4,156 | 17,968 to 865 | yes |
| pile_asleep | order_free | 24 | 50,000 | 16.3 | 5.98 | -63% | 8% / 0% | 38,633 to 9,049 | 33,412 to 3,053 | yes |
| pile_asleep | order_free | 24 | 100,000 | 33.2 | 12.2 | -63% | 10% / 2% | 77,527 to 18,098 | 49,387 to 5,662 | yes |
| pile_awake | order_free | 1 | 1,000 | 6.37 | 6.60 | +4% | 3% / 0% | 727 to 727 | 167 to 167 | yes |
| pile_awake | order_free | 1 | 2,000 | 13.3 | 13.5 | +2% | 7% / 17% | 1,452 to 1,452 | 256 to 256 | yes |
| pile_awake | order_free | 1 | 5,000 | 35.2 | 35.1 | -0% | 12% / 26% | 4,147 to 4,147 | 502 to 502 | yes |
| pile_awake | order_free | 1 | 10,000 | 73.2 | 73.4 | +0% | 13% / 0% | 8,338 to 8,338 | 918 to 918 | yes |
| pile_awake | order_free | 1 | 20,000 | 156 | 158 | +1% | 8% / 0% | 16,730 to 16,730 | 1,733 to 1,733 | yes |
| pile_awake | order_free | 1 | 50,000 | 431 | 441 | +2% | 1% / 3% | 38,584 to 38,584 | 4,080 to 4,080 | yes |
| pile_awake | order_free | 1 | 100,000 | 1026 | 1064 | +4% | 12% / 9% | 77,361 to 77,361 | 8,058 to 8,058 | yes |
| pile_awake | order_free | 24 | 1,000 | 4.43 | 3.97 | -10% | 5% / 9% | 774 to 775 | 2,596 to 2,623 | yes |
| pile_awake | order_free | 24 | 2,000 | 5.23 | 5.35 | +2% | 5% / 17% | 1,523 to 1,534 | 3,988 to 4,556 | yes |
| pile_awake | order_free | 24 | 5,000 | 6.19 | 6.84 | +11% | 11% / 8% | 4,095 to 4,113 | 7,403 to 8,987 | yes |
| pile_awake | order_free | 24 | 10,000 | 8.17 | 8.20 | +0% | 27% / 2% | 8,241 to 8,252 | 12,212 to 14,299 | yes |
| pile_awake | order_free | 24 | 20,000 | 15.7 | 15.7 | +0% | 21% / 1% | 16,622 to 16,618 | 21,990 to 21,729 | yes |
| pile_awake | order_free | 24 | 50,000 | 35.7 | 35.5 | -1% | 22% / 1% | 39,444 to 39,438 | 37,220 to 37,396 | yes |
| pile_awake | order_free | 24 | 100,000 | 72.5 | 72.5 | -0% | 40% / 3% | 79,017 to 79,060 | 49,506 to 55,898 | yes |
| mixed | order_free | 1 | 1,000 | 10.1 | 10.2 | +1% | 7% / 0% | 2,025 to 2,025 | 1,901 to 1,901 | yes |
| mixed | order_free | 1 | 20,000 | 249 | 256 | +3% | 13% / 2% | 44,284 to 44,284 | 34,417 to 34,417 | yes |
| mixed | order_free | 24 | 1,000 | 6.70 | 6.46 | -4% | 7% / 6% | 2,073 to 2,073 | 4,401 to 4,381 | yes |
| mixed | order_free | 24 | 20,000 | 32.1 | 31.7 | -1% | 4% / 4% | 44,366 to 44,362 | 55,298 to 55,056 | yes |
| slide | order_free | 1 | 1,000 | 7.19 | 7.33 | +2% | 5% / 7% | 1,781 to 1,781 | 873 to 873 | yes |
| slide | order_free | 1 | 20,000 | 219 | 214 | -2% | 5% / 4% | 41,274 to 41,274 | 15,207 to 15,207 | yes |
| slide | order_free | 24 | 1,000 | 5.14 | 4.74 | -8% | 1% / 9% | 1,823 to 1,824 | 3,364 to 3,405 | yes |
| slide | order_free | 24 | 20,000 | 26.8 | 26.9 | +0% | 20% / 0% | 41,139 to 41,155 | 34,792 to 35,299 | yes |
| logs | order_free | 1 | 1,000 | 3.57 | 3.62 | +1% | 2% / 5% | 4,571 to 4,571 | 44,502 to 44,502 | yes |
| logs | order_free | 1 | 20,000 | 83.8 | 84.3 | +1% | 6% / 1% | 89,803 to 89,803 | 887,536 to 887,536 | yes |
| logs | order_free | 24 | 1,000 | 5.30 | 5.05 | -5% | 3% / 8% | 4,389 to 4,411 | 49,743 to 49,370 | yes |
| logs | order_free | 24 | 20,000 | 67.8 | 69.3 | +2% | 3% / 4% | 89,225 to 89,208 | 955,536 to 957,318 | yes |
| sparse | order_free | 1 | 1,000 | 0.352 | 0.361 | +2% | 7% / 0% | 568 to 568 | 64 to 64 | yes |
| sparse | order_free | 1 | 2,000 | 0.727 | 0.732 | +1% | 4% / 3% | 1,137 to 1,137 | 68 to 68 | yes |
| sparse | order_free | 1 | 5,000 | 1.82 | 1.91 | +5% | 11% / 2% | 3,346 to 3,346 | 75 to 75 | yes |
| sparse | order_free | 1 | 10,000 | 4.52 | 4.67 | +3% | 14% / 3% | 6,688 to 6,688 | 76 to 76 | yes |
| sparse | order_free | 1 | 20,000 | 10.4 | 10.6 | +2% | 7% / 0% | 13,392 to 13,392 | 154 to 154 | yes |
| sparse | order_free | 1 | 50,000 | 27.1 | 27.2 | +0% | 16% / 12% | 30,758 to 30,758 | 133 to 133 | yes |
| sparse | order_free | 1 | 100,000 | 57.6 | 58.6 | +2% | 12% / 14% | 61,521 to 61,521 | 183 to 183 | yes |
| sparse | order_free | 24 | 1,000 | 0.433 | 0.691 | +60% | 74% / 6% | 606 to 608 | 1,834 to 1,937 | yes |
| sparse | order_free | 24 | 2,000 | 0.837 | 0.814 | -3% | 29% / 17% | 1,157 to 1,202 | 1,058 to 3,183 | yes |
| sparse | order_free | 24 | 5,000 | 1.67 | 1.46 | -13% | 70% / 7% | 3,310 to 3,299 | 4,125 to 5,550 | yes |
| sparse | order_free | 24 | 10,000 | 3.05 | 2.91 | -4% | 114% / 3% | 6,607 to 6,563 | 4,681 to 8,269 | yes |
| sparse | order_free | 24 | 20,000 | 5.13 | 5.47 | +7% | 6% / 0% | 13,164 to 13,155 | 12,119 to 12,996 | yes |
| sparse | order_free | 24 | 50,000 | 11.6 | 11.1 | -5% | 76% / 14% | 30,840 to 30,845 | 15,515 to 17,138 | yes |
| sparse | order_free | 24 | 100,000 | 21.0 | 22.4 | +7% | 7% / 4% | 61,652 to 61,651 | 26,787 to 25,966 | yes |
| strewn | order_free | 1 | 1,000 | 0.404 | 0.094 | -77% | 4% / 17% | 650 to 224 | 85 to 98 | yes |
| strewn | order_free | 1 | 2,000 | 0.841 | 0.173 | -79% | 8% / 0% | 1,302 to 434 | 101 to 111 | yes |
| strewn | order_free | 1 | 5,000 | 2.15 | 0.426 | -80% | 3% / 2% | 3,436 to 1,234 | 167 to 147 | yes |
| strewn | order_free | 1 | 10,000 | 5.12 | 1.07 | -79% | 8% / 8% | 6,874 to 2,435 | 261 to 176 | yes |
| strewn | order_free | 1 | 20,000 | 11.9 | 2.86 | -76% | 5% / 1% | 13,743 to 5,005 | 463 to 313 | yes |
| strewn | order_free | 1 | 50,000 | 33.0 | 6.67 | -80% | 11% / 11% | 31,664 to 10,662 | 1,022 to 552 | yes |
| strewn | order_free | 1 | 100,000 | 68.2 | 14.5 | -79% | 1% / 16% | 63,334 to 21,354 | 1,949 to 986 | yes |
| strewn | order_free | 24 | 1,000 | 0.738 | 0.283 | -62% | 3% / 1% | 637 to 225 | 1,969 to 266 | yes |
| strewn | order_free | 24 | 2,000 | 0.991 | 0.261 | -74% | 12% / 86% | 1,290 to 437 | 1,267 to 402 | yes |
| strewn | order_free | 24 | 5,000 | 1.65 | 0.534 | -68% | 124% / 62% | 3,460 to 1,241 | 4,974 to 911 | yes |
| strewn | order_free | 24 | 10,000 | 3.11 | 1.51 | -52% | 172% / 2% | 6,898 to 2,442 | 4,952 to 1,530 | yes |
| strewn | order_free | 24 | 20,000 | 5.73 | 3.07 | -46% | 10% / 0% | 13,808 to 5,050 | 13,378 to 3,502 | yes |
| strewn | order_free | 24 | 50,000 | 13.0 | 6.21 | -52% | 3% / 20% | 32,021 to 10,741 | 21,290 to 6,531 | yes |
| strewn | order_free | 24 | 100,000 | 24.8 | 12.5 | -50% | 60% / 10% | 63,732 to 21,461 | 26,278 to 9,485 | yes |

Bodies that fit a budget (quiet ms, before to after):

| Scene | Threads | 16 ms | 4 ms | 1 ms |
|---|---:|---:|---:|---:|
| pile_asleep | 1 | 12,000 to over 100,000 | 3,500 to 38,000 | 1,600 to 10,000 |
| pile_asleep | 24 | 49,000 to over 100,000 | 11,000 to 35,000 | 1,600 to 7,700 |
| pile_awake | 1 | 2,400 to 2,300 | under 1,000 to under 1,000 | under 1,000 to under 1,000 |
| pile_awake | 24 | 20,000 to 20,000 | under 1,000 to 1,000 | under 1,000 to under 1,000 |
| mixed | 1 | 1,500 to 1,500 | under 1,000 to under 1,000 | under 1,000 to under 1,000 |
| mixed | 24 | 5,300 to 5,500 | under 1,000 to under 1,000 | under 1,000 to under 1,000 |
| slide | 1 | 2,000 to 2,000 | under 1,000 to under 1,000 | under 1,000 to under 1,000 |
| slide | 24 | 7,800 to 8,200 | under 1,000 to under 1,000 | under 1,000 to under 1,000 |
| logs | 1 | 4,200 to 4,100 | 1,100 to 1,100 | under 1,000 to under 1,000 |
| logs | 24 | 3,700 to 3,700 | under 1,000 to under 1,000 | under 1,000 to under 1,000 |
| sparse | 1 | 30,000 to 30,000 | 9,100 to 8,900 | 2,700 to 2,700 |
| sparse | 24 | 73,000 to 72,000 | 14,000 to 14,000 | 2,500 to 2,800 |
| strewn | 1 | 26,000 to over 100,000 | 8,200 to 29,000 | 2,400 to 9,500 |
| strewn | 24 | 62,000 to over 100,000 | 13,000 to 28,000 | 2,000 to 7,600 |

Where the tick of a sleeping world goes now (`physics_bench profile --scenes pile,strewn,sparse --sizes 1000,20000 --ticks 30 --repeats 3`, `after-profile.log`), 20,000 bodies, ms:

| Scene | Threads | Whole tick | Copy bodies out | Choose the active set | Pair search | Solve | Wake, finish, write back, free |
|---|---:|---:|---:|---:|---:|---:|---:|
| pile_asleep | 1 | 2.18 | 0.70 | 0.76 | 0.21 | 0.18 | 0.13 |
| pile_asleep | 24 | 2.51 | 0.70 | 0.91 | 0.27 | 0.28 | 0.24 |
| strewn | 1 | 2.56 | 1.01 | 0.71 | 0.31 | 0.36 | 0.17 |
| strewn | 24 | 2.90 | 0.77 | 0.91 | 0.51 | 0.39 | 0.27 |

What is left is set-up on one thread: copying all bodies out of the world (item D) and choosing the set (a grid over the still bodies, built anew every tick).
