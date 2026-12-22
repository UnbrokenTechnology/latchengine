## 2026-12-21, plan item D: buffers kept from tick to tick

**New figures, measured on 22 Dec 2026 on the whole-number solver** (after #100, #106 and #93). They replace those taken before the rebase, which were against `karen/perf-profile` with its float solver. Before: `cf4b98f` (#103). After: `d037bd4` (#105).

Kevin (24 logical cores, Windows x86-64). Four builds (#93, #103, #105, #107) ran in turn in one session, in the opposite order in the second round. Each cell is the fastest `quiet_ms` of the two rounds; "spread" is how far the slower round was above it. Other jobs used Kevin too, so a change below the spread proves nothing. 2,000, 10,000 and 100,000 bodies were not measured again.

```
physics_bench curve --sizes 1000,20000 --threads 1,0 --solvers order_free --ticks 50 --repeats 5
physics_bench curve --scenes pile,strewn,sparse --sizes 5000,50000 --threads 1,0 --solvers order_free --ticks 30 --repeats 3
physics_bench profile --sizes 20000 --threads 1,0 --ticks 20 --repeats 3
```

Logs: `docs/perf/data/2026-12-22-restack/` (`103-*.log`, `105-*.log`; `run.py` made them). The older logs in the folder of this section are from before the rebase.

The end-state hash is the same in all 44 cases, on 1 and 24 threads.

| Scene | Solver | Threads | Bodies | Before ms | After ms | Change | Spread before / after | Memory asked for per tick, kB | Allocations per tick | Same bits |
|---|---|---:|---:|---:|---:|---:|---:|---:|---:|---|
| pile_asleep | order_free | 1 | 1,000 | 0.023 | 0.021 | -9% | 1% / 7% | 230 to 3 | 28 to 16 | yes |
| pile_asleep | order_free | 1 | 5,000 | 0.691 | 0.411 | -41% | 5% / 0% | 1,844 to 148 | 223 to 205 | yes |
| pile_asleep | order_free | 1 | 20,000 | 3.06 | 1.28 | -58% | 9% / 3% | 7,032 to 378 | 333 to 313 | yes |
| pile_asleep | order_free | 1 | 50,000 | 9.56 | 4.35 | -55% | 1% / 1% | 14,929 to 993 | 738 to 717 | yes |
| pile_asleep | order_free | 24 | 1,000 | 0.023 | 0.021 | -7% | 5% / 7% | 230 to 3 | 35 to 23 | yes |
| pile_asleep | order_free | 24 | 5,000 | 1.07 | 0.759 | -29% | 2% / 1% | 1,848 to 152 | 655 to 633 | yes |
| pile_asleep | order_free | 24 | 20,000 | 3.33 | 1.49 | -55% | 18% / 10% | 7,042 to 388 | 1,093 to 1,076 | yes |
| pile_asleep | order_free | 24 | 50,000 | 10.3 | 4.31 | -58% | 3% / 7% | 14,955 to 1,019 | 2,681 to 2,661 | yes |
| pile_awake | order_free | 1 | 1,000 | 4.83 | 4.80 | -1% | 1% / 2% | 917 to 339 | 169 to 154 | yes |
| pile_awake | order_free | 1 | 5,000 | 26.3 | 25.7 | -2% | 1% / 5% | 5,445 to 2,050 | 534 to 516 | yes |
| pile_awake | order_free | 1 | 20,000 | 124 | 117 | -5% | 3% / 3% | 21,957 to 8,378 | 1,783 to 1,763 | yes |
| pile_awake | order_free | 1 | 50,000 | 360 | 350 | -3% | 1% / 5% | 50,299 to 19,039 | 4,144 to 4,123 | yes |
| pile_awake | order_free | 24 | 1,000 | 2.91 | 2.83 | -3% | 8% / 9% | 966 to 388 | 2,649 to 2,623 | yes |
| pile_awake | order_free | 24 | 5,000 | 5.84 | 5.33 | -9% | 4% / 7% | 5,396 to 1,999 | 9,327 to 8,999 | yes |
| pile_awake | order_free | 24 | 20,000 | 16.9 | 12.3 | -27% | 4% / 2% | 21,741 to 8,169 | 23,060 to 22,492 | yes |
| pile_awake | order_free | 24 | 50,000 | 45.0 | 33.1 | -26% | 1% / 1% | 51,206 to 19,949 | 39,235 to 39,516 | yes |
| mixed | order_free | 1 | 1,000 | 13.8 | 13.8 | -0% | 1% / 1% | 1,750 to 1,089 | 3,884 to 3,551 | yes |
| mixed | order_free | 1 | 20,000 | 368 | 364 | -1% | 2% / 6% | 38,284 to 23,044 | 80,891 to 75,049 | yes |
| mixed | order_free | 24 | 1,000 | 9.35 | 9.21 | -2% | 4% / 1% | 1,799 to 1,139 | 6,392 to 6,082 | yes |
| mixed | order_free | 24 | 20,000 | 47.5 | 41.7 | -12% | 0% / 2% | 38,267 to 23,032 | 103,131 to 97,269 | yes |
| slide | order_free | 1 | 1,000 | 8.52 | 8.51 | -0% | 0% / 1% | 1,211 to 567 | 1,523 to 1,338 | yes |
| slide | order_free | 1 | 20,000 | 301 | 290 | -3% | 1% / 3% | 30,380 to 15,441 | 26,624 to 24,093 | yes |
| slide | order_free | 24 | 1,000 | 6.17 | 7.17 | +16% | 2% / 1% | 1,254 to 610 | 4,059 to 3,894 | yes |
| slide | order_free | 24 | 20,000 | 65.4 | 57.7 | -12% | 4% / 1% | 30,382 to 15,439 | 49,195 to 46,360 | yes |
| logs | order_free | 1 | 1,000 | 4.78 | 4.78 | -0% | 3% / 2% | 5,100 to 4,528 | 44,663 to 44,647 | yes |
| logs | order_free | 1 | 20,000 | 118 | 109 | -7% | 8% / 0% | 101,354 to 87,775 | 890,791 to 890,770 | yes |
| logs | order_free | 24 | 1,000 | 4.82 | 5.17 | +7% | 11% / 1% | 4,920 to 4,349 | 50,085 to 50,096 | yes |
| logs | order_free | 24 | 20,000 | 70.9 | 67.2 | -5% | 2% / 2% | 100,755 to 87,155 | 959,867 to 960,822 | yes |
| sparse | order_free | 1 | 1,000 | 0.442 | 0.431 | -2% | 1% / 1% | 753 to 175 | 65 to 50 | yes |
| sparse | order_free | 1 | 5,000 | 2.56 | 2.25 | -12% | 11% / 1% | 4,463 to 1,069 | 76 to 58 | yes |
| sparse | order_free | 1 | 20,000 | 13.8 | 10.1 | -27% | 4% / 2% | 17,866 to 4,288 | 149 to 130 | yes |
| sparse | order_free | 1 | 50,000 | 36.3 | 27.0 | -26% | 1% / 1% | 40,914 to 9,655 | 134 to 115 | yes |
| sparse | order_free | 24 | 1,000 | 0.798 | 0.722 | -10% | 2% / 0% | 793 to 215 | 1,927 to 1,932 | yes |
| sparse | order_free | 24 | 5,000 | 2.11 | 1.76 | -16% | 2% / 1% | 4,424 to 1,029 | 6,277 to 6,187 | yes |
| sparse | order_free | 24 | 20,000 | 7.16 | 3.11 | -57% | 17% / 0% | 17,631 to 4,056 | 13,019 to 13,078 | yes |
| sparse | order_free | 24 | 50,000 | 17.9 | 6.63 | -63% | 10% / 15% | 41,007 to 9,763 | 17,281 to 20,613 | yes |
| strewn | order_free | 1 | 1,000 | 0.111 | 0.106 | -4% | 1% / 9% | 336 to 87 | 96 to 82 | yes |
| strewn | order_free | 1 | 5,000 | 0.751 | 0.446 | -41% | 0% / 0% | 1,979 to 246 | 143 to 126 | yes |
| strewn | order_free | 1 | 20,000 | 4.03 | 2.24 | -44% | 10% / 0% | 8,010 to 1,012 | 293 to 274 | yes |
| strewn | order_free | 1 | 50,000 | 10.5 | 5.48 | -48% | 1% / 1% | 17,096 to 2,450 | 506 to 487 | yes |
| strewn | order_free | 24 | 1,000 | 0.316 | 0.289 | -9% | 1% / 6% | 337 to 88 | 264 to 250 | yes |
| strewn | order_free | 24 | 5,000 | 1.20 | 0.827 | -31% | 1% / 2% | 1,987 to 254 | 908 to 889 | yes |
| strewn | order_free | 24 | 20,000 | 4.25 | 2.44 | -43% | 13% / 0% | 8,055 to 1,058 | 3,490 to 3,490 | yes |
| strewn | order_free | 24 | 50,000 | 10.6 | 4.84 | -54% | 8% / 6% | 17,175 to 2,525 | 6,392 to 6,001 | yes |

Bodies that fit a budget (quiet ms, before to after; interpolated between 1,000, 5,000, 20,000 and 50,000):

| Scene | Threads | 16 ms | 4 ms | 1 ms |
|---|---:|---:|---:|---:|
| pile_asleep | 1 | over 50,000 to over 50,000 | 25,000 to 47,000 | 7,100 to 15,000 |
| pile_asleep | 24 | over 50,000 to over 50,000 | 23,000 to 47,000 | 4,900 to 8,800 |
| pile_awake | 1 | 3,100 to 3,200 | under 1,000 to under 1,000 | under 1,000 to under 1,000 |
| pile_awake | 24 | 19,000 to 25,000 | 2,100 to 2,400 | under 1,000 to under 1,000 |
| mixed | 1 | 1,100 to 1,100 | under 1,000 to under 1,000 | under 1,000 to under 1,000 |
| mixed | 24 | 2,700 to 3,000 | under 1,000 to under 1,000 | under 1,000 to under 1,000 |
| slide | 1 | 1,700 to 1,700 | under 1,000 to under 1,000 | under 1,000 to under 1,000 |
| slide | 24 | 3,400 to 3,200 | under 1,000 to under 1,000 | under 1,000 to under 1,000 |
| logs | 1 | 3,100 to 3,200 | under 1,000 to under 1,000 | under 1,000 to under 1,000 |
| logs | 24 | 3,800 to 3,700 | under 1,000 to under 1,000 | under 1,000 to under 1,000 |
| sparse | 1 | 23,000 to 31,000 | 7,200 to 8,500 | 2,100 to 2,300 |
| sparse | 24 | 45,000 to over 50,000 | 10,000 to 27,000 | 1,500 to 1,800 |
| strewn | 1 | over 50,000 to over 50,000 | 20,000 to 36,000 | 6,300 to 10,000 |
| strewn | 24 | over 50,000 to over 50,000 | 19,000 to 39,000 | 4,000 to 6,400 |

Where the tick goes, 20,000 bodies, ms, before to after (`profile`, the quietest of three runs a side):

| Scene | Threads | Whole tick | Copy bodies out | Cell order | Choose the active set | Pair search | Solve | Solve: set-up | Free |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| pile_asleep | 1 | 3.72 to 1.87 | 1.76 to 0.28 | 0.00 to 0.00 | 0.83 to 0.73 | 0.37 to 0.35 | 0.34 to 0.34 | 0.01 to 0.01 | 0.10 to 0.00 |
| pile_asleep | 24 | 3.90 to 2.28 | 1.34 to 0.07 | 0.00 to 0.00 | 1.02 to 0.96 | 0.36 to 0.41 | 0.48 to 0.49 | 0.09 to 0.05 | 0.12 to 0.00 |
| pile_awake | 1 | 120 to 117 | 1.88 to 0.39 | 0.00 to 0.00 | 0.09 to 0.02 | 21.98 to 21.94 | 93.39 to 93.56 | 1.99 to 0.54 | 0.44 to 0.00 |
| pile_awake | 24 | 15.95 to 12.23 | 1.33 to 0.11 | 0.00 to 0.00 | 0.10 to 0.07 | 3.52 to 3.54 | 9.68 to 8.11 | 1.56 to 0.32 | 0.53 to 0.01 |
| mixed | 1 | 369 to 362 | 1.41 to 0.43 | 0.00 to 0.00 | 0.10 to 0.02 | 18.88 to 19.34 | 347 to 340 | 2.80 to 1.53 | 0.32 to 0.01 |
| mixed | 24 | 48.05 to 42.88 | 1.37 to 0.14 | 0.00 to 0.00 | 0.09 to 0.07 | 3.65 to 3.61 | 41.37 to 38.26 | 1.95 to 0.51 | 0.51 to 0.01 |
| slide | 1 | 301 to 306 | 1.83 to 0.44 | 0.00 to 0.00 | 0.09 to 0.03 | 18.18 to 18.38 | 278 to 284 | 2.32 to 1.00 | 0.33 to 0.01 |
| slide | 24 | 68.44 to 60.09 | 1.44 to 0.14 | 0.00 to 0.00 | 0.10 to 0.07 | 3.76 to 3.23 | 57.34 to 53.90 | 1.91 to 0.40 | 0.62 to 0.01 |
| logs | 1 | 118 to 108 | 1.83 to 0.41 | 0.00 to 0.00 | 0.04 to 0.03 | 11.87 to 11.72 | 92.49 to 86.66 | 1.94 to 0.39 | 0.59 to 0.16 |
| logs | 24 | 75.51 to 65.43 | 1.63 to 0.20 | 0.00 to 0.00 | 0.06 to 0.03 | 3.44 to 3.23 | 57.69 to 52.21 | 1.67 to 0.35 | 0.99 to 0.27 |
| sparse | 1 | 14.03 to 9.77 | 1.36 to 0.38 | 0.00 to 0.00 | 0.12 to 0.02 | 4.90 to 4.55 | 5.79 to 4.43 | 1.15 to 0.28 | 0.31 to 0.00 |
| sparse | 24 | 7.01 to 3.01 | 1.46 to 0.12 | 0.00 to 0.00 | 0.13 to 0.07 | 1.79 to 1.79 | 2.36 to 0.70 | 1.40 to 0.30 | 0.45 to 0.00 |
| strewn | 1 | 3.56 to 1.78 | 1.24 to 0.29 | 0.00 to 0.00 | 0.81 to 0.67 | 0.31 to 0.28 | 0.38 to 0.37 | 0.02 to 0.01 | 0.11 to 0.00 |
| strewn | 24 | 4.50 to 2.18 | 1.34 to 0.10 | 0.00 to 0.00 | 1.10 to 0.83 | 0.45 to 0.47 | 0.63 to 0.45 | 0.08 to 0.08 | 0.16 to 0.00 |

`slide` at 1,000 bodies on 24 threads reads slower in this table, so it ran again in four more rounds: the ranges overlap. `pile_awake` at 50,000 ran again too.

| Case, 24 threads | Before: quiet ms of each run | After |
|---|---|---|
| slide, 1,000 bodies | 6.27, 6.06, 5.84, 6.59 | 5.48, 6.08, 6.46, 6.09 |
| pile_awake, 50,000 bodies | 45.1, 44.5, 44.5, 39.2 | 31.6, 33.0, 32.8, 31.4 |

### Memory kept between ticks

Computed from the sizes of the entries and the pairs in the scene, without room to grow; one set per `RegionResolver`. More than before the rebase, because #106's table of pairs and what its passes find (about 220 bytes per pair) are kept here too. #106 kept those in one pool shared by all resolvers.

| Scene | 20,000 bodies |
|---|---:|
| equal masses (`pile`, 94,000 pairs) | about 32 MB |
| unequal masses in contact (`mixed`, 91,000 pairs) | about 60 MB |

It is given back after 600 ticks in a row that needed less than a quarter of the room for bodies. A world that keeps its bodies and only loses contacts keeps the contact buffers.
