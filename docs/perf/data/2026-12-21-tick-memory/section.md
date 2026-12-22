## 2026-12-21, plan item D: buffers kept from tick to tick

Before: `fc34c77`. After: `46956d0`. Kevin, 24 logical cores, Windows x86-64, runs taken in turn (before, after, before, after) in one session; "spread" is between the two rounds of a side, and a change inside it proves nothing. Logs: `data/2026-12-21-tick-memory/`.

- `physics_bench -- curve --solvers order_free --sizes 100,1000,5000,20000 --ticks 30 --repeats 3`
- `physics_bench -- curve --solvers order_free --scenes pile,mixed,slide,sparse,strewn --sizes 100000 --ticks 15 --repeats 2`

The end-state hash is the same in all 68 cases, on 1 and 24 threads. The Mac (arm64) gives the same hashes at 100, 1,000 and 5,000 bodies (`after-mac.log`).

| Scene | Solver | Threads | Bodies | Before ms | After ms | Change | Spread before / after | Memory asked for per tick, kB | Allocations per tick | Same bits |
|---|---|---:|---:|---:|---:|---:|---:|---:|---:|---|
| pile_asleep | order_free | 1 | 100 | 0.015 | 0.013 | -13% | 3% / 2% | 43 to 1 | 31 to 20 | yes |
| pile_asleep | order_free | 1 | 1,000 | 0.200 | 0.129 | -35% | 24% / 20% | 524 to 131 | 68 to 54 | yes |
| pile_asleep | order_free | 1 | 5,000 | 5.55 | 5.43 | -2% | 15% / 0% | 4,086 to 1,808 | 173 to 156 | yes |
| pile_asleep | order_free | 1 | 20,000 | 29.5 | 25.7 | -13% | 23% / 10% | 16,453 to 7,344 | 560 to 541 | yes |
| pile_asleep | order_free | 1 | 100,000 | 188 | 231 | +23% | 20% / 30% | 76,375 to 34,156 | 4,005 to 3,984 | yes |
| pile_asleep | order_free | 24 | 100 | 0.055 | 0.037 | -33% | 8% / 6% | 43 to 1 | 31 to 20 | yes |
| pile_asleep | order_free | 24 | 1,000 | 0.409 | 0.328 | -20% | 5% / 5% | 539 to 147 | 1,021 to 1,024 | yes |
| pile_asleep | order_free | 24 | 5,000 | 2.12 | 2.22 | +5% | 6% / 2% | 4,023 to 1,748 | 8,236 to 8,440 | yes |
| pile_asleep | order_free | 24 | 20,000 | 8.19 | 4.53 | -45% | 0% / 9% | 16,265 to 7,162 | 19,748 to 20,111 | yes |
| pile_asleep | order_free | 24 | 100,000 | 36.9 | 27.2 | -26% | 15% / 29% | 77,565 to 35,359 | 50,895 to 51,504 | yes |
| pile_awake | order_free | 1 | 100 | 0.323 | 0.404 | +25% | 29% / 1% | 75 to 33 | 106 to 95 | yes |
| pile_awake | order_free | 1 | 1,000 | 6.56 | 6.34 | -3% | 2% / 2% | 725 to 332 | 167 to 153 | yes |
| pile_awake | order_free | 1 | 5,000 | 36.9 | 35.3 | -4% | 18% / 0% | 4,147 to 1,870 | 502 to 485 | yes |
| pile_awake | order_free | 1 | 20,000 | 169 | 157 | -7% | 2% / 6% | 16,694 to 7,585 | 1,724 to 1,705 | yes |
| pile_awake | order_free | 1 | 100,000 | 1359 | 1349 | -1% | 15% / 2% | 77,261 to 35,043 | 8,073 to 8,052 | yes |
| pile_awake | order_free | 24 | 100 | 0.346 | 0.530 | +53% | 61% / 2% | 79 to 37 | 365 to 354 | yes |
| pile_awake | order_free | 24 | 1,000 | 4.58 | 3.82 | -16% | 2% / 17% | 770 to 379 | 2,548 to 2,606 | yes |
| pile_awake | order_free | 24 | 5,000 | 6.47 | 6.52 | +1% | 2% / 0% | 4,107 to 1,831 | 8,313 to 8,613 | yes |
| pile_awake | order_free | 24 | 20,000 | 16.6 | 13.6 | -18% | 63% / 4% | 16,553 to 7,446 | 21,604 to 21,959 | yes |
| pile_awake | order_free | 24 | 100,000 | 76.6 | 67.0 | -13% | 5% / 9% | 78,878 to 36,651 | 52,887 to 53,578 | yes |
| mixed | order_free | 1 | 100 | 0.157 | 0.155 | -2% | 1% / 0% | 115 to 35 | 166 to 121 | yes |
| mixed | order_free | 1 | 1,000 | 10.5 | 10.4 | -1% | 1% / 3% | 2,026 to 410 | 1,898 to 469 | yes |
| mixed | order_free | 1 | 5,000 | 56.9 | 54.2 | -5% | 21% / 10% | 10,766 to 2,182 | 8,661 to 1,878 | yes |
| mixed | order_free | 1 | 20,000 | 281 | 259 | -8% | 4% / 15% | 44,245 to 8,668 | 34,378 to 6,634 | yes |
| mixed | order_free | 1 | 100,000 | 1779 | 1786 | +0% | 17% / 19% | 217,624 to 43,033 | 160,364 to 28,684 | yes |
| mixed | order_free | 24 | 100 | 0.228 | 0.344 | +50% | 76% / 8% | 120 to 40 | 437 to 392 | yes |
| mixed | order_free | 24 | 1,000 | 7.06 | 6.73 | -5% | 4% / 10% | 2,073 to 458 | 4,279 to 2,943 | yes |
| mixed | order_free | 24 | 5,000 | 12.1 | 10.2 | -15% | 5% / 4% | 10,811 to 2,224 | 17,782 to 10,525 | yes |
| mixed | order_free | 24 | 20,000 | 33.4 | 23.6 | -29% | 2% / 3% | 44,326 to 8,746 | 55,073 to 28,301 | yes |
| mixed | order_free | 24 | 100,000 | 180 | 143 | -20% | 8% / 8% | 216,929 to 42,340 | 205,450 to 77,721 | yes |
| slide | order_free | 1 | 100 | 0.306 | 0.297 | -3% | 2% / 0% | 133 to 38 | 172 to 130 | yes |
| slide | order_free | 1 | 1,000 | 7.62 | 7.46 | -2% | 7% / 2% | 1,790 to 387 | 882 to 432 | yes |
| slide | order_free | 1 | 5,000 | 44.3 | 42.9 | -3% | 5% / 5% | 9,827 to 2,177 | 3,714 to 1,816 | yes |
| slide | order_free | 1 | 20,000 | 248 | 211 | -15% | 0% / 17% | 41,232 to 8,739 | 15,211 to 6,490 | yes |
| slide | order_free | 1 | 100,000 | 1780 | 1955 | +10% | 16% / 0% | 210,598 to 42,877 | 79,506 to 28,218 | yes |
| slide | order_free | 24 | 100 | 0.557 | 0.508 | -9% | 1% / 0% | 137 to 43 | 444 to 401 | yes |
| slide | order_free | 24 | 1,000 | 5.13 | 4.99 | -3% | 4% / 5% | 1,832 to 429 | 3,364 to 2,909 | yes |
| slide | order_free | 24 | 5,000 | 9.65 | 8.21 | -15% | 5% / 3% | 9,814 to 2,161 | 12,719 to 10,248 | yes |
| slide | order_free | 24 | 20,000 | 27.0 | 19.4 | -28% | 8% / 3% | 41,093 to 8,604 | 36,911 to 28,061 | yes |
| slide | order_free | 24 | 100,000 | 158 | 128 | -19% | 13% / 6% | 209,897 to 42,161 | 128,202 to 74,514 | yes |
| logs | order_free | 1 | 100 | 0.344 | 0.373 | +9% | 30% / 18% | 419 to 377 | 4,476 to 4,464 | yes |
| logs | order_free | 1 | 1,000 | 3.73 | 3.65 | -2% | 27% / 2% | 4,556 to 4,163 | 44,501 to 44,486 | yes |
| logs | order_free | 1 | 5,000 | 18.9 | 18.7 | -1% | 2% / 3% | 22,393 to 20,116 | 222,080 to 222,062 | yes |
| logs | order_free | 1 | 20,000 | 87.1 | 82.3 | -5% | 8% / 11% | 89,793 to 80,684 | 887,536 to 887,516 | yes |
| logs | order_free | 24 | 100 | 0.922 | 1.04 | +13% | 18% / 4% | 428 to 386 | 4,935 to 4,923 | yes |
| logs | order_free | 24 | 1,000 | 5.67 | 5.73 | +1% | 1% / 1% | 4,388 to 3,992 | 49,863 to 49,748 | yes |
| logs | order_free | 24 | 5,000 | 18.4 | 18.8 | +2% | 2% / 1% | 22,184 to 19,908 | 244,652 to 244,767 | yes |
| logs | order_free | 24 | 20,000 | 69.6 | 70.1 | +1% | 1% / 0% | 89,303 to 80,127 | 952,590 to 953,504 | yes |
| sparse | order_free | 1 | 100 | 0.040 | 0.034 | -14% | 0% / 15% | 62 to 20 | 49 to 38 | yes |
| sparse | order_free | 1 | 1,000 | 0.359 | 0.348 | -3% | 6% / 8% | 569 to 175 | 60 to 46 | yes |
| sparse | order_free | 1 | 5,000 | 1.86 | 1.93 | +4% | 19% / 0% | 3,346 to 1,068 | 75 to 58 | yes |
| sparse | order_free | 1 | 20,000 | 10.5 | 9.52 | -10% | 4% / 2% | 13,384 to 4,275 | 114 to 95 | yes |
| sparse | order_free | 1 | 100,000 | 59.4 | 54.5 | -8% | 16% / 11% | 61,471 to 19,253 | 99 to 78 | yes |
| sparse | order_free | 24 | 100 | 0.154 | 0.043 | -72% | 3% / 151% | 65 to 21 | 250 to 147 | yes |
| sparse | order_free | 24 | 1,000 | 0.783 | 0.674 | -14% | 3% / 0% | 607 to 204 | 1,865 to 1,296 | yes |
| sparse | order_free | 24 | 5,000 | 1.54 | 1.25 | -19% | 31% / 13% | 3,302 to 1,019 | 5,845 to 4,493 | yes |
| sparse | order_free | 24 | 20,000 | 5.30 | 2.77 | -48% | 1% / 6% | 13,140 to 4,056 | 12,169 to 11,867 | yes |
| sparse | order_free | 24 | 100,000 | 21.9 | 10.9 | -50% | 0% / 13% | 61,602 to 19,375 | 26,805 to 26,286 | yes |
| strewn | order_free | 1 | 100 | 0.038 | 0.036 | -5% | 1% / 6% | 63 to 21 | 53 to 42 | yes |
| strewn | order_free | 1 | 1,000 | 0.409 | 0.408 | -0% | 5% / 10% | 650 to 257 | 86 to 72 | yes |
| strewn | order_free | 1 | 5,000 | 2.18 | 2.06 | -6% | 3% / 6% | 3,436 to 1,159 | 167 to 150 | yes |
| strewn | order_free | 1 | 20,000 | 12.9 | 9.50 | -26% | 2% / 30% | 13,740 to 4,630 | 462 to 443 | yes |
| strewn | order_free | 1 | 100,000 | 77.3 | 70.8 | -8% | 7% / 7% | 63,277 to 21,058 | 1,436 to 1,415 | yes |
| strewn | order_free | 24 | 100 | 0.163 | 0.054 | -67% | 5% / 209% | 67 to 24 | 259 to 167 | yes |
| strewn | order_free | 24 | 1,000 | 0.790 | 0.767 | -3% | 1% / 2% | 637 to 243 | 2,038 to 1,912 | yes |
| strewn | order_free | 24 | 5,000 | 1.71 | 1.48 | -13% | 1% / 5% | 3,470 to 1,184 | 6,697 to 4,943 | yes |
| strewn | order_free | 24 | 20,000 | 5.76 | 3.20 | -44% | 2% / 8% | 13,805 to 4,692 | 14,353 to 13,300 | yes |
| strewn | order_free | 24 | 100,000 | 25.4 | 13.6 | -46% | 1% / 10% | 63,761 to 21,496 | 30,645 to 28,300 | yes |

Some cases above came out slower inside a wide spread, so they were run again, in turn, with more repeats (`before-again-*`, `after-again-*`; quiet ms of every run):

| Case | Before | After |
|---|---|---|
| pile_awake, 100 bodies, 1 thread | 0.303 to 0.310 (8 runs) | 0.305 to 0.310 (6 runs) |
| pile_awake, 100, 24 threads | 0.348 to 0.469 (8) | 0.428 to 0.456 (6) |
| mixed, 100, 24 threads | 0.301 to 0.319 (3) | 0.301 (1) |
| logs, 100, 1 thread | 0.334 to 0.351 (8) | 0.337 to 0.348 (6) |
| logs, 100, 24 threads | 0.402 to 0.908 (8) | 0.404 to 0.888 (6) |
| pile_asleep, 100,000, 1 thread | 168 to 177 (4) | 160 to 164 (3) |
| slide, 100,000, 1 thread | 1459 to 1681 (4) | 1594 to 1695 (3) |

None is slower beyond the spread of its own runs. For `slide` at 100,000 on one thread the ranges overlap, but both ends are higher after: a few percent more is not ruled out.

### Bodies that fit a budget, before to after

Between measured sizes the number is interpolated.

| Scene | Threads | 16 ms | 4 ms | 1 ms |
|---|---:|---:|---:|---:|
| pile_asleep | 1 | 12,000 to 13,000 | 4,300 to 4,400 | 2,200 to 2,400 |
| pile_asleep | 24 | 41,000 to 62,000 | 9,600 to 16,000 | 2,400 to 2,600 |
| pile_awake | 1 | 2,300 to 2,400 | 680 to 680 | 240 to 210 |
| pile_awake | 24 | 19,000 to 24,000 | 890 to 1,100 | 260 to 210 |
| mixed | 1 | 1,500 to 1,500 | 590 to 590 | 280 to 280 |
| mixed | 24 | 7,300 to 10,000 | 680 to 670 | 270 to 230 |
| slide | 1 | 2,000 to 2,000 | 630 to 640 | 230 to 240 |
| slide | 24 | 9,900 to 15,000 | 770 to 800 | 180 to 200 |
| logs | 1 | 4,200 to 4,300 | 1,100 to 1,100 | 280 to 270 |
| logs | 24 | 4,100 to 4,000 | 640 to 620 | 110 to under 100 |
| sparse | 1 | 30,000 to 32,000 | 9,200 to 9,400 | 2,700 to 2,700 |
| sparse | 24 | 70,000 to over 100,000 | 15,000 to 31,000 | 1,800 to 2,800 |
| strewn | 1 | 24,000 to 30,000 | 8,000 to 9,100 | 2,400 to 2,400 |
| strewn | 24 | 61,000 to over 100,000 | 13,000 to 26,000 | 1,600 to 1,900 |

### Where the time went (20,000 bodies, 24 threads, ms, before to after)

`physics_bench --features tick_profile -- profile --sizes 20000 --ticks 30 --repeats 3`. A single run per side.

| Scene | Tick | Gather | Solve: set-up | Solve: impact estimate | Free at the end |
|---|---:|---:|---:|---:|---:|
| pile_asleep | 7.26 to 4.74 | 0.85 to 0.10 | 1.34 to 0.32 | 0.00 to 0.00 | 0.24 to 0.00 |
| pile_awake | 14.62 to 12.54 | 0.77 to 0.10 | 1.25 to 0.31 | 0.00 to 0.00 | 0.25 to 0.00 |
| mixed | 34.40 to 24.45 | 0.87 to 0.13 | 4.74 to 0.41 | 6.26 to 5.09 | 0.45 to 0.01 |
| slide | 27.82 to 19.39 | 0.88 to 0.13 | 4.56 to 0.31 | 2.42 to 2.48 | 0.35 to 0.00 |
| logs | 70.91 to 71.39 | 0.93 to 0.21 | 1.41 to 0.51 | 0.00 to 0.00 | 0.93 to 0.56 |
| sparse | 5.68 to 3.12 | 0.87 to 0.11 | 0.95 to 0.47 | 0.00 to 0.00 | 0.26 to 0.00 |
| strewn | 6.26 to 3.63 | 0.79 to 0.10 | 1.06 to 0.47 | 0.00 to 0.00 | 0.26 to 0.00 |

### Memory kept between ticks

Computed from the sizes of the entries and the pairs in the scene, with the eighth of room to grow; one set per `RegionResolver`.

| Scene | 20,000 bodies | 100,000 bodies |
|---|---:|---:|
| equal masses (`pile`) | about 9 MB | about 43 MB |
| unequal masses in contact (`mixed`) | about 36 MB | about 181 MB |

The tick needed this memory before too, but gave it back each time. It is given back now after 600 ticks in a row that needed less than a quarter of the room for bodies. A world that keeps its bodies and only loses contacts keeps the contact buffers.
