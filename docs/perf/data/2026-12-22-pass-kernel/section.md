## 22 Dec 2026, item B: the pass kernel, each pair once

Branch `karen/perf-pass-kernel` (commit `f483b52`; the line of 1,000,000 bodies: `2818538`) against the baseline of the section before (`5abca00`, PR #100 with the benchmark). Kevin, the same three commands. Every end state is the one of #100: the branch changes no result. Before and after were measured hours apart; the `default` solver, which the branch does not touch, moved by 0.92 to 1.11 times between the two sessions in 26 of its 32 lines (the others: 0.45 to 1.48), so read anything inside 0.9 to 1.1 as no change. What was built, what it means for the other items and what did not pay: `NOTES.md`, the entry of 22 Dec 2026.

Median ms per tick, order-free solver (quiet ms, the least disturbed repeat, in brackets). "times": #100 over this branch, by quiet ms. "end state": the hash of the end state against #100.

| Scene | Threads | Bodies | float | #100 | this branch | times | end state |
|---|---:|---:|---:|---:|---:|---:|---|
| pile_awake | 1 | 1,000 | 6.77 | 6.92 (6.75) | 4.80 (4.75) | 1.42 | same |
| pile_awake | 24 | 1,000 | 4.65 | 5.45 (5.27) | 3.42 (3.05) | 1.73 | same |
| pile_awake | 1 | 5,000 | 37.9 | 42.3 (36.3) | 25.6 (25.2) | 1.44 | same |
| pile_awake | 24 | 5,000 | 6.70 | 7.54 (7.38) | 6.06 (5.84) | 1.26 | same |
| pile_awake | 1 | 20,000 | 171 | 183 (164) | 181 (132) | 1.24 | same |
| pile_awake | 24 | 20,000 | 17.1 | 18.5 (17.4) | 15.7 (14.7) | 1.19 | same |
| pile_awake | 1 | 100,000 | 1829 | 1545 (1431) | 910 (869) | 1.65 | same |
| pile_awake | 24 | 100,000 | 98.3 | 90.2 (87.9) | 91.8 (90.8) | 0.97 | same |
| mixed | 1 | 1,000 | 10.5 | 24.7 (15.0) | 12.4 (12.3) | 1.22 | same |
| mixed | 24 | 1,000 | 7.38 | 14.0 (10.3) | 11.4 (10.1) | 1.02 | same |
| mixed | 1 | 5,000 | 65.2 | 96.1 (87.4) | 69.0 (67.8) | 1.29 | same |
| mixed | 24 | 5,000 | 12.2 | 19.9 (19.7) | 16.3 (16.0) | 1.23 | same |
| mixed | 1 | 20,000 | 297 | 421 (393) | 337 (328) | 1.20 | same |
| mixed | 24 | 20,000 | 36.9 | 50.0 (49.0) | 39.9 (38.9) | 1.26 | same |
| mixed | 1 | 100,000 | 2798 | 2756 (2596) | 2098 (1869) | 1.39 | same |
| mixed | 24 | 100,000 | 272 | 241 (229) | 214 (204) | 1.12 | same |
| mixed | 1 | 1,000,000 | – | 39962 (39962) | 26680 (26680) | 1.50 | same |
| mixed | 24 | 1,000,000 | – | 3862 (3862) | 2750 (2750) | 1.40 | same |
| slide | 1 | 1,000 | 8.32 | 9.68 (9.37) | 8.23 (8.17) | 1.15 | same |
| slide | 24 | 1,000 | 5.42 | 8.52 (7.17) | 7.75 (6.52) | 1.10 | same |
| slide | 1 | 5,000 | 49.5 | 56.8 (56.0) | 47.9 (47.5) | 1.18 | same |
| slide | 24 | 5,000 | 10.2 | 14.2 (13.9) | 11.8 (11.7) | 1.19 | same |
| slide | 1 | 20,000 | 254 | 337 (321) | 255 (245) | 1.31 | same |
| slide | 24 | 20,000 | 33.3 | 40.4 (39.0) | 33.0 (32.3) | 1.21 | same |
| slide | 1 | 100,000 | 1882 | 2754 (2395) | 1774 (1627) | 1.47 | same |
| slide | 24 | 100,000 | 171 | 250 (237) | 187 (185) | 1.28 | same |
| logs | 1 | 1,000 | 3.85 | 6.23 (5.58) | 4.81 (4.74) | 1.18 | same |
| logs | 24 | 1,000 | 5.79 | 6.67 (6.52) | 5.24 (4.81) | 1.36 | same |
| logs | 1 | 5,000 | 20.7 | 42.2 (39.2) | 24.9 (24.6) | 1.59 | same |
| logs | 24 | 5,000 | 18.4 | 21.0 (20.1) | 18.7 (18.4) | 1.10 | same |
| logs | 1 | 20,000 | 94.9 | 149 (140) | 113 (108) | 1.30 | same |
| logs | 24 | 20,000 | 73.1 | 79.0 (75.8) | 72.1 (70.7) | 1.07 | same |
| logs | 1 | 100,000 | 839 | 1085 (956) | 807 (734) | 1.30 | same |
| logs | 24 | 100,000 | 395 | 391 (383) | 372 (361) | 1.06 | same |
| pile_asleep | 1 | 1,000 | 0.238 | 1.22 (1.21) | 1.30 (1.28) | 0.94 | same |
| pile_asleep | 24 | 1,000 | 0.400 | 1.17 (1.11) | 1.14 (1.06) | 1.06 | same |
| pile_asleep | 1 | 5,000 | 5.92 | 6.57 (6.14) | 5.46 (5.39) | 1.14 | same |
| pile_asleep | 24 | 5,000 | 2.12 | 2.80 (2.56) | 2.73 (2.53) | 1.01 | same |
| pile_asleep | 1 | 20,000 | 30.9 | 31.5 (29.2) | 29.4 (28.1) | 1.04 | same |
| pile_asleep | 24 | 20,000 | 7.77 | 7.78 (7.47) | 8.63 (8.29) | 0.90 | same |
| pile_asleep | 1 | 100,000 | 275 | 220 (196) | 177 (160) | 1.22 | same |
| pile_asleep | 24 | 100,000 | 52.0 | 45.1 (42.6) | 50.5 (41.0) | 1.04 | same |
| sparse | 1 | 1,000 | 0.435 | 0.391 (0.388) | 0.424 (0.421) | 0.92 | same |
| sparse | 24 | 1,000 | 0.771 | 0.832 (0.794) | 0.842 (0.764) | 1.04 | same |
| sparse | 1 | 5,000 | 2.28 | 1.79 (1.77) | 2.16 (2.12) | 0.84 | same |
| sparse | 24 | 5,000 | 1.64 | 1.86 (1.69) | 2.15 (1.93) | 0.88 | same |
| sparse | 1 | 20,000 | 12.6 | 10.6 (10.2) | 11.3 (11.1) | 0.92 | same |
| sparse | 24 | 20,000 | 6.47 | 5.79 (5.50) | 6.06 (5.72) | 0.96 | same |
| sparse | 1 | 100,000 | 73.2 | 60.2 (57.6) | 63.0 (62.2) | 0.93 | same |
| sparse | 24 | 100,000 | 23.7 | 21.1 (20.0) | 24.5 (23.3) | 0.86 | same |
| strewn | 1 | 1,000 | 0.498 | 0.456 (0.396) | 0.468 (0.462) | 0.86 | same |
| strewn | 24 | 1,000 | 0.799 | 0.857 (0.802) | 0.841 (0.783) | 1.02 | same |
| strewn | 1 | 5,000 | 2.60 | 2.15 (2.09) | 2.43 (2.40) | 0.87 | same |
| strewn | 24 | 5,000 | 1.89 | 1.89 (1.67) | 2.53 (2.24) | 0.75 | same |
| strewn | 1 | 20,000 | 13.6 | 14.5 (13.2) | 13.0 (12.8) | 1.03 | same |
| strewn | 24 | 20,000 | 6.51 | 7.74 (7.03) | 6.59 (6.23) | 1.13 | same |
| strewn | 1 | 100,000 | 90.0 | 70.7 (67.8) | 73.2 (71.7) | 0.94 | same |
| strewn | 24 | 100,000 | 25.0 | 26.5 (24.8) | 26.4 (25.1) | 0.99 | same |

Bodies that fit a budget (between the measured sizes 1,000 to 100,000; outside them the line is drawn on).

| Scene | Threads | 16 ms | 4 ms | 1 ms |
|---|---:|---:|---:|---:|
| pile_awake | 1 | 3,200 | under 1,000 | under 1,000 |
| pile_awake | 24 | 20,000 | 1,600 | under 1,000 |
| mixed | 1 | 1,300 | under 1,000 | under 1,000 |
| mixed | 24 | 4,700 | under 1,000 | under 1,000 |
| slide | 1 | 1,800 | under 1,000 | under 1,000 |
| slide | 24 | 7,500 | under 1,000 | under 1,000 |
| logs | 1 | 3,200 | under 1,000 | under 1,000 |
| logs | 24 | 4,100 | under 1,000 | under 1,000 |
| pile_asleep | 1 | 12,000 | 3,500 | under 1,000 |
| pile_asleep | 24 | 35,000 | 7,900 | under 1,000 |
| sparse | 1 | 28,000 | 8,400 | 2,300 |
| sparse | 24 | 61,000 | 11,000 | 1,300 |
| strewn | 1 | 24,000 | 7,500 | 2,100 |
| strewn | 24 | 56,000 | 9,700 | 1,300 |

Where a tick of 20,000 bodies goes (profile run, ms). "passes": the ten solver passes; "ns": per pair and pass, all threads' wall time.

| Scene | Threads | pairs | tick #100 | tick now | passes #100 | passes now | times | ns #100 | ns now | pair search now | set-up + estimate now | rest now |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| pile_awake | 1 | 95,244 | 209 | 114 | 165 | 87.7 | 1.89 | 174 | 92 | 21.6 | 1.55 | 2.21 |
| pile_awake | 24 | 95,244 | 19.8 | 14.7 | 11.6 | 7.31 | 1.58 | 12 | 8 | 3.46 | 1.35 | 1.99 |
| mixed | 1 | 90,691 | 483 | 316 | 391 | 275 | 1.42 | 431 | 303 | 19.0 | 17.8 | 2.87 |
| mixed | 24 | 90,691 | 51.3 | 38.2 | 28.5 | 24.5 | 1.16 | 31 | 27 | 3.61 | 6.61 | 1.87 |
| slide | 1 | 86,101 | 360 | 259 | 308 | 217 | 1.42 | 358 | 252 | 18.1 | 8.97 | 8.17 |
| slide | 24 | 86,101 | 40.0 | 42.6 | 21.4 | 14.1 | 1.52 | 25 | 16 | 3.88 | 4.62 | 8.24 |
| logs | 1 | 25,676 | 143 | 109 | 112 | 85.5 | 1.32 | 438 | 333 | 11.6 | 1.40 | 10.7 |
| logs | 24 | 25,676 | 68.0 | 69.5 | 50.9 | 52.8 | 0.96 | 198 | 206 | 3.42 | 1.33 | 11.4 |
| pile_asleep | 1 | 84,271 | 30.6 | 27.7 | 6.62 | 4.79 | 1.38 | 8 | 6 | 19.7 | 1.51 | 1.65 |
| pile_asleep | 24 | 84,271 | 8.35 | 7.48 | 0.529 | 1.27 | 0.42 | 1 | 2 | 3.17 | 1.40 | 1.65 |
| sparse | 1 | 41 | 12.1 | 11.3 | 2.89 | 3.76 | 0.77 | 7037 | 9165 | 4.56 | 1.32 | 1.61 |
| sparse | 24 | 41 | 5.53 | 5.90 | 0.397 | 0.602 | 0.66 | 969 | 1467 | 2.11 | 1.10 | 1.73 |
| strewn | 1 | 494 | 13.9 | 12.8 | 3.33 | 4.07 | 0.82 | 673 | 825 | 5.73 | 1.32 | 1.73 |
| strewn | 24 | 494 | 6.01 | 5.92 | 0.552 | 1.01 | 0.55 | 112 | 204 | 2.22 | 1.00 | 1.53 |
