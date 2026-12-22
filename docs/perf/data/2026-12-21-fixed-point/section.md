## 21 Dec 2026, after fixed point: the new baseline

Commit `fcde183` (`karen/fixed-point-solvers`, PR #100) with the benchmark merged in (`5abca00`): every step computes in whole numbers. Kevin, the same scenes and commands as above (`curve --sizes 1000,5000,20000,100000 --ticks 30 --repeats 3`, `profile --sizes 1000,20000 --ticks 30 --repeats 3`, and `curve --scenes mixed --sizes 1000000 --ticks 3 --repeats 1 --solvers order_free`). All hashes differ from the float ones, as they must. "float": the tables at the top of this file, measured the day before.

Scenes with unequal masses lost the most against float: one pass costs 174 ns per pair for equal spheres and 358 to 431 ns with mixed masses, where the light bodies' search (`light_body::balance`, 128-bit products) does more than half of the work. Where a dense tick goes is unchanged in kind: the passes are 78 to 86% on one thread and 54 to 75% on 24.

Median ms per tick, order-free solver.

| Scene | Threads | Bodies | float | fixed point (#100) | times |
|---|---:|---:|---:|---:|---:|
| pile_awake | 1 | 1,000 | 6.77 | 6.92 | 1.02 |
| pile_awake | 24 | 1,000 | 4.65 | 5.45 | 1.17 |
| pile_awake | 1 | 5,000 | 37.9 | 42.3 | 1.12 |
| pile_awake | 24 | 5,000 | 6.70 | 7.54 | 1.13 |
| pile_awake | 1 | 20,000 | 171 | 183 | 1.07 |
| pile_awake | 24 | 20,000 | 17.1 | 18.5 | 1.08 |
| pile_awake | 1 | 100,000 | 1829 | 1545 | 0.84 |
| pile_awake | 24 | 100,000 | 98.3 | 90.2 | 0.92 |
| mixed | 1 | 1,000 | 10.5 | 24.7 | 2.35 |
| mixed | 24 | 1,000 | 7.38 | 14.0 | 1.90 |
| mixed | 1 | 5,000 | 65.2 | 96.1 | 1.47 |
| mixed | 24 | 5,000 | 12.2 | 19.9 | 1.63 |
| mixed | 1 | 20,000 | 297 | 421 | 1.42 |
| mixed | 24 | 20,000 | 36.9 | 50.0 | 1.35 |
| mixed | 1 | 100,000 | 2798 | 2756 | 0.98 |
| mixed | 24 | 100,000 | 272 | 241 | 0.88 |
| mixed | 1 | 1,000,000 | – | 39962 | – |
| mixed | 24 | 1,000,000 | – | 3862 | – |
| slide | 1 | 1,000 | 8.32 | 9.68 | 1.16 |
| slide | 24 | 1,000 | 5.42 | 8.52 | 1.57 |
| slide | 1 | 5,000 | 49.5 | 56.8 | 1.15 |
| slide | 24 | 5,000 | 10.2 | 14.2 | 1.40 |
| slide | 1 | 20,000 | 254 | 337 | 1.33 |
| slide | 24 | 20,000 | 33.3 | 40.4 | 1.21 |
| slide | 1 | 100,000 | 1882 | 2754 | 1.46 |
| slide | 24 | 100,000 | 171 | 250 | 1.46 |
| logs | 1 | 1,000 | 3.85 | 6.23 | 1.62 |
| logs | 24 | 1,000 | 5.79 | 6.67 | 1.15 |
| logs | 1 | 5,000 | 20.7 | 42.2 | 2.04 |
| logs | 24 | 5,000 | 18.4 | 21.0 | 1.14 |
| logs | 1 | 20,000 | 94.9 | 149 | 1.57 |
| logs | 24 | 20,000 | 73.1 | 79.0 | 1.08 |
| logs | 1 | 100,000 | 839 | 1085 | 1.29 |
| logs | 24 | 100,000 | 395 | 391 | 0.99 |
| pile_asleep | 1 | 1,000 | 0.238 | 1.22 | 5.14 |
| pile_asleep | 24 | 1,000 | 0.400 | 1.17 | 2.93 |
| pile_asleep | 1 | 5,000 | 5.92 | 6.57 | 1.11 |
| pile_asleep | 24 | 5,000 | 2.12 | 2.80 | 1.32 |
| pile_asleep | 1 | 20,000 | 30.9 | 31.5 | 1.02 |
| pile_asleep | 24 | 20,000 | 7.77 | 7.78 | 1.00 |
| pile_asleep | 1 | 100,000 | 275 | 220 | 0.80 |
| pile_asleep | 24 | 100,000 | 52.0 | 45.1 | 0.87 |
| sparse | 1 | 1,000 | 0.435 | 0.391 | 0.90 |
| sparse | 24 | 1,000 | 0.771 | 0.832 | 1.08 |
| sparse | 1 | 5,000 | 2.28 | 1.79 | 0.79 |
| sparse | 24 | 5,000 | 1.64 | 1.86 | 1.13 |
| sparse | 1 | 20,000 | 12.6 | 10.6 | 0.84 |
| sparse | 24 | 20,000 | 6.47 | 5.79 | 0.90 |
| sparse | 1 | 100,000 | 73.2 | 60.2 | 0.82 |
| sparse | 24 | 100,000 | 23.7 | 21.1 | 0.89 |
| strewn | 1 | 1,000 | 0.498 | 0.456 | 0.92 |
| strewn | 24 | 1,000 | 0.799 | 0.857 | 1.07 |
| strewn | 1 | 5,000 | 2.60 | 2.15 | 0.83 |
| strewn | 24 | 5,000 | 1.89 | 1.89 | 1.00 |
| strewn | 1 | 20,000 | 13.6 | 14.5 | 1.06 |
| strewn | 24 | 20,000 | 6.51 | 7.74 | 1.19 |
| strewn | 1 | 100,000 | 90.0 | 70.7 | 0.79 |
| strewn | 24 | 100,000 | 25.0 | 26.5 | 1.06 |

Bodies that fit a budget (between the measured sizes 1,000 to 100,000; outside them the line is drawn on).

| Scene | Threads | 16 ms | 4 ms | 1 ms |
|---|---:|---:|---:|---:|
| pile_awake | 1 | 2,100 | under 1,000 | under 1,000 |
| pile_awake | 24 | 16,000 | under 1,000 | under 1,000 |
| mixed | 1 | under 1,000 | under 1,000 | under 1,000 |
| mixed | 24 | 1,800 | under 1,000 | under 1,000 |
| slide | 1 | 1,600 | under 1,000 | under 1,000 |
| slide | 24 | 5,800 | under 1,000 | under 1,000 |
| logs | 1 | 2,200 | under 1,000 | under 1,000 |
| logs | 24 | 3,400 | under 1,000 | under 1,000 |
| pile_asleep | 1 | 11,000 | 3,100 | under 1,000 |
| pile_asleep | 24 | 39,000 | 8,100 | under 1,000 |
| sparse | 1 | 29,000 | 9,300 | 2,700 |
| sparse | 24 | 71,000 | 13,000 | 1,400 |
| strewn | 1 | 22,000 | 7,900 | 2,300 |
| strewn | 24 | 52,000 | 10,000 | 1,400 |

Where a tick of 20,000 bodies goes (profile run, ms). "passes": the ten solver passes; "ns": per pair and pass, all threads' wall time.

| Scene | Threads | pairs | tick | pair search | set-up | estimate | passes | ns | rest |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| pile_awake | 1 | 95,244 | 209 | 25.2 | 1.59 | 0.000 | 165 | 174 | 9.40 |
| pile_awake | 24 | 95,244 | 19.8 | 4.06 | 1.39 | 0.000 | 11.6 | 12 | 2.74 |
| mixed | 1 | 90,691 | 483 | 20.4 | 6.48 | 17.3 | 391 | 431 | 2.90 |
| mixed | 24 | 90,691 | 51.3 | 3.97 | 7.94 | 4.93 | 28.5 | 31 | 2.45 |
| slide | 1 | 86,101 | 360 | 19.6 | 5.83 | 7.43 | 308 | 358 | 3.74 |
| slide | 24 | 86,101 | 40.0 | 3.76 | 5.64 | 2.88 | 21.4 | 25 | 4.37 |
| logs | 1 | 25,676 | 143 | 12.4 | 0.989 | 0.000 | 112 | 438 | 16.5 |
| logs | 24 | 25,676 | 68.0 | 2.94 | 1.22 | 0.000 | 50.9 | 198 | 12.2 |
| pile_asleep | 1 | 84,271 | 30.6 | 20.2 | 1.46 | 0.000 | 6.62 | 8 | 2.08 |
| pile_asleep | 24 | 84,271 | 8.35 | 3.90 | 1.43 | 0.000 | 0.529 | 1 | 2.20 |
| sparse | 1 | 41 | 12.1 | 5.61 | 0.993 | 0.000 | 2.89 | 7037 | 2.07 |
| sparse | 24 | 41 | 5.53 | 1.91 | 1.14 | 0.000 | 0.397 | 969 | 1.85 |
| strewn | 1 | 494 | 13.9 | 6.91 | 1.01 | 0.000 | 3.33 | 673 | 2.13 |
| strewn | 24 | 494 | 6.01 | 2.29 | 1.13 | 0.000 | 0.552 | 112 | 1.93 |
