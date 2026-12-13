# Map and JSON benchmark comparisons from 2026-11-27

Issue #1105 follows 58 benchmark cells in 16 cases. The original population is
`~/.cache/nts-scratch/coordinator/nightly-20261127/slower.tsv` (SHA-256
`ede9b78ecee45ac6a7d0dd5e2dc45e481ad56b5181204770086763fced5d65c9`).
The nightly originally published with broken comparison identities.
The table with restored identities at `90f0e2f624` identifies each 11-27 best run.
The follow-up standing comes from the 12-10 table at `f8cbf2f39f64`.
[#1105](https://github.com/AkisArou/nts/issues/1105),
[2026-11-27 run](../../results/benchmarks/runs/2026-11-27-0cd07c4baf18-fd2c4e9c08e84cdb8985aee8fc3a0141.json),
[2026-12-10 run](../../results/benchmarks/runs/2026-12-10-797b0cffee08-84d2a960ce6846898217490d56e4dfe3.json)

The November comparison found 54 comparator changes, one timing-noise flag
and three C cells with the same instruction regression. `json-serialize`
gained 136 instructions per call from its own best. That extra work
first appeared at `13a64688c471`. The C wall-time gap remains open for the
Bun AOT and ScriptC comparisons.
[#1560](https://github.com/AkisArou/nts/issues/1560),
[#1556](https://github.com/AkisArou/nts/issues/1556)

The 11-27 report allowed comparisons across different comparator builds.
Every denominator in the original list had a lower measured time on 11-27
than at the cell's own best. For example, on `map-and-set`, C took
4,609.87 ns at its best and 4,606.47 ns on 11-27. Node went from 9,477.27 ns
on v24.20.0 to 7,110.88 ns on v26.13.0. On `json-stringify-typed`, Bun JIT
kept the same build and went from 1,711,776.50 ns to 777,928.35 ns, while C
went from 388,802.63 ns to 343,243.11 ns.

The 11-16 investigation covers `map-word-counts` on all three backends and
`map-and-set` on JVM. All eight of those cells in the 11-27 list are within
their ratio allowances on 12-10. The 12-06 task assigns its
`map-word-counts` overlap to #1105. The 11-24 task has no case in common.
[#805](https://github.com/AkisArou/nts/issues/805),
[#1445](https://github.com/AkisArou/nts/issues/1445),
[#1059](https://github.com/AkisArou/nts/issues/1059)

The joined raw times, comparator identities and ratios for both views
are in `~/.cache/nts-scratch/1105/cell-history.json` (SHA-256
`d87b725feae880a345c3b297804d3401e812cbf311f065bfe6dc1d83f7502349`).

## Historical artifact and machine observations

The 11-27 compiler is `0cd07c4baf18`. That nightly ran on CPU 4 with
CPU 5 as the reserved sibling and started at a load of 21.45. CPU 5's
user counter rose from 5,753 to 5,888 ticks over the whole run. The row
and trial observations establish the conditions of each comparison. For
example, `json-quote` began at 5.17 on 11-27 and 43.55 in its own-best
run. Its five 11-27 Bun JIT trials had zero sibling user ticks. One of the
five best-run Bun JIT trials had one sibling user tick.

The comparator tool pin identifies the engine or compiler. The timer and
entry SHA-256s identify the inputs to each timed comparator, and the Bun AOT
and ScriptC executable SHA-256s also identify the generated products.
Fifty-seven 11-27 pairs used different comparator artifacts and 28 of those
also changed the tool pin. In 50 of the 57, the faster comparator and the
backend's movement within its allowance together account for the ratio
flag. The remaining comparisons used the original best endpoints and
`0cd07c4baf18`.

For `record-word-counts` on JVM against Bun AOT, the historical Bun pin
moved from `3a9ea0043` to `89452d2ac`, and the AOT executable moved
from `077c5f61f0bd` to `f6d2c9f5127f`. The 12-10 comparison has a
matching Bun pin. Its best and current AOT executables are
`5b0f87d61d8e` and `f6d2c9f5127f`, and the timer hashes start with
`250e5c0b2d18` and `db75523d88d6`. The comparator clock in each
comparison therefore includes a change in measured bytes.

The complete tool and artifact identities, row and trial machine
observations and individual times for each pair are in
`~/.cache/nts-scratch/1105/cell-artifacts.json` (SHA-256
`b6aa304cbde9e9abbb1f99f565c38c04ce7ad960f6e38191be8e384229a69a28`).

## November 27 verdicts

Time factors divide the 11-27 time by the selected best-run time.
The backend allowance is the greater of 1.05 and the product of the
two backend spreads. The ratio allowance is the one in the original
11-27 report. The artifact column records differences in timed bytes.

| Case | Backend / comparator | Best compiler | Ratio 11-27 / best | Change / allowance | Backend time / allowance | Comparator time | Changed identity | Historical verdict |
| --- | --- | --- | ---: | ---: | ---: | ---: | --- | --- |
| `map-and-set` | C / node | `cad7d13dfbe6` | 0.647806 / 0.486414 | 1.33180 / 1.22539 | 0.99926 / 1.13796 | 0.75031 | tool and artifact | Comparator change |
| `map-and-set` | C / Bun JIT | `cad7d13dfbe6` | 0.734739 / 0.573281 | 1.28164 / 1.26261 | 0.99926 / 1.13796 | 0.77968 | tool and artifact | Comparator change |
| `map-and-set` | LLVM / node | `cad7d13dfbe6` | 0.654149 / 0.483229 | 1.35370 / 1.13514 | 1.01569 / 1.05414 | 0.75031 | tool and artifact | Comparator change |
| `map-and-set` | LLVM / Bun JIT | `cad7d13dfbe6` | 0.741933 / 0.569528 | 1.30272 / 1.16961 | 1.01569 / 1.05414 | 0.77968 | tool and artifact | Comparator change |
| `map-and-set` | LLVM / Bun AOT | `cad7d13dfbe6` | 0.599499 / 0.469651 | 1.27648 / 1.22659 | 1.01569 / 1.05414 | 0.79570 | tool and artifact | Comparator change |
| `map-and-set` | LLVM / ScriptC | `cad7d13dfbe6` | 1.11531 / 0.993593 | 1.12250 / 1.08637 | 1.01569 / 1.05414 | 0.90485 | artifact | Comparator change |
| `map-and-set` | JVM / node | `cad7d13dfbe6` | 0.875531 / 0.660206 | 1.32615 / 1.17542 | 0.99502 / 1.09155 | 0.75031 | tool and artifact | Comparator change ([#805](https://github.com/AkisArou/nts/issues/805) covers the 11-16 pairs) |
| `map-and-set` | JVM / Bun JIT | `cad7d13dfbe6` | 0.993023 / 0.778111 | 1.27620 / 1.21112 | 0.99502 / 1.09155 | 0.77968 | tool and artifact | Comparator change ([#805](https://github.com/AkisArou/nts/issues/805) covers the 11-16 pairs) |
| `map-literal-keys` | C / Bun AOT | `900e5e6cf861` | 1.09283 / 0.606208 | 1.80273 / 1.12853 | 0.99518 / 1.05554 | 0.55204 | tool and artifact | Comparator change |
| `map-literal-keys` | LLVM / Bun AOT | `99915c45f187` | 1.14824 / 0.637674 | 1.80067 / 1.21142 | 0.99324 / 1.10000 | 0.55160 | tool and artifact | Comparator change |
| `map-literal-keys` | JVM / Bun AOT | `900e5e6cf861` | 2.58958 / 1.38188 | 1.87395 / 1.19927 | 1.03450 / 1.12171 | 0.55204 | tool and artifact | Comparator change |
| `map-word-counts` | C / node | `b9cd0844fdab` | 0.853204 / 0.528456 | 1.61452 / 1.40865 | 0.91820 / 1.15758 | 0.56871 | tool and artifact | Comparator change ([#805](https://github.com/AkisArou/nts/issues/805) covers the 11-16 pairs) |
| `map-word-counts` | C / Bun AOT | `99915c45f187` | 0.925231 / 0.776003 | 1.19230 / 1.18392 | 0.92663 / 1.14667 | 0.77717 | tool and artifact | Comparator change ([#805](https://github.com/AkisArou/nts/issues/805) covers the 11-16 pairs) |
| `map-word-counts` | LLVM / node | `b9cd0844fdab` | 0.859889 / 0.537050 | 1.60113 / 1.39098 | 0.91058 / 1.14307 | 0.56871 | tool and artifact | Comparator change ([#805](https://github.com/AkisArou/nts/issues/805) covers the 11-16 pairs) |
| `map-word-counts` | LLVM / Bun AOT | `99915c45f187` | 0.932480 / 0.786188 | 1.18608 / 1.16482 | 0.92179 / 1.12817 | 0.77717 | tool and artifact | Comparator change ([#805](https://github.com/AkisArou/nts/issues/805) covers the 11-16 pairs) |
| `map-word-counts` | JVM / node | `900e5e6cf861` | 1.19917 / 0.745682 | 1.60815 / 1.41373 | 0.99117 / 1.08761 | 0.61634 | tool and artifact | Comparator change ([#805](https://github.com/AkisArou/nts/issues/805) covers the 11-16 pairs) |
| `map-word-counts` | JVM / Bun AOT | `99915c45f187` | 1.30040 / 1.02072 | 1.27400 / 1.16226 | 0.99012 / 1.12569 | 0.77717 | tool and artifact | Comparator change ([#805](https://github.com/AkisArou/nts/issues/805) covers the 11-16 pairs) |
| `record-word-counts` | C / Bun AOT | `900e5e6cf861` | 1.46922 / 0.814702 | 1.80339 / 1.10019 | 1.00724 / 1.06570 | 0.55853 | tool and artifact | Comparator change |
| `record-word-counts` | LLVM / Bun AOT | `900e5e6cf861` | 1.50869 / 0.777689 | 1.93997 / 1.09429 | 1.08352 / 1.05998 | 0.55853 | tool and artifact | Comparator change (LLVM count fell 9.61%) |
| `record-word-counts` | JVM / Bun AOT | `900e5e6cf861` | 2.10133 / 1.02372 | 2.05265 / 1.06358 | 1.14646 / 1.05000 | 0.55853 | tool and artifact | Comparator change (JVM median inside repeat spread) |
| `str-map-keys` | C / node | `e6c6bd710cb9` | 1.05565 / 0.699207 | 1.50978 / 1.23933 | 1.00227 / 1.06543 | 0.66385 | tool and artifact | Comparator change |
| `str-map-keys` | LLVM / node | `cad7d13dfbe6` | 1.03893 / 0.689103 | 1.50765 / 1.16934 | 1.01334 / 1.05995 | 0.67213 | tool and artifact | Comparator change |
| `str-map-keys` | JVM / node | `cad7d13dfbe6` | 1.39627 / 0.829135 | 1.68400 / 1.21019 | 1.13187 / 1.09698 | 0.67213 | tool and artifact | Comparator change (JVM median inside repeat spread) |
| `symbol-keyed-map` | C / Bun AOT | `cad7d13dfbe6` | 1.63648 / 0.754860 | 2.16793 / 1.36139 | 1.12005 / 1.23671 | 0.51664 | tool and artifact | Comparator change |
| `symbol-keyed-map` | LLVM / Bun AOT | `cad7d13dfbe6` | 1.86717 / 0.841836 | 2.21797 / 1.64591 | 1.14590 / 1.49517 | 0.51664 | tool and artifact | Comparator change |
| `symbol-keyed-map` | JVM / Bun AOT | `cad7d13dfbe6` | 1.57854 / 0.743580 | 2.12289 / 1.12279 | 1.09678 / 1.05000 | 0.51664 | tool and artifact | Comparator change (JVM median inside repeat spread) |
| `json-build-append` | C / ScriptC | `ae4898abff47` | 0.405331 / 0.353515 | 1.14657 / 1.05975 | 0.99408 / 1.05000 | 0.86700 | artifact | Comparator change |
| `json-build-append` | LLVM / Bun AOT | `653fb5235a07` | 0.541411 / 0.369662 | 1.46461 / 1.14518 | 0.91710 / 1.05210 | 0.62617 | artifact | Comparator change |
| `json-build-join` | C / Bun AOT | `653fb5235a07` | 0.742602 / 0.604981 | 1.22748 / 1.10954 | 0.82470 / 1.05000 | 0.67187 | artifact | Comparator change |
| `json-build-join` | LLVM / Bun AOT | `653fb5235a07` | 0.711788 / 0.607123 | 1.17239 / 1.11238 | 0.78769 / 1.05000 | 0.67187 | artifact | Comparator change |
| `json-parse` | C / Bun JIT | `900e5e6cf861` | 1.41100 / 1.12418 | 1.25513 / 1.21518 | 1.04452 / 1.05000 | 0.83220 | tool and artifact | Comparator change |
| `json-parse` | C / Bun AOT | `653fb5235a07` | 1.19054 / 1.00697 | 1.18231 / 1.06753 | 0.79357 / 1.05000 | 0.67120 | artifact | Comparator change |
| `json-parse` | JVM / Bun JIT | `653fb5235a07` | 0.780579 / 0.586539 | 1.33082 / 1.31098 | 0.84642 / 1.10313 | 0.63602 | artifact | Comparator change |
| `json-parse` | JVM / Bun AOT | `653fb5235a07` | 0.658623 / 0.522278 | 1.26106 / 1.14440 | 0.84642 / 1.10313 | 0.67120 | artifact | Comparator change |
| `json-quote` | LLVM / Bun JIT | `d9941ea0f4e8` | 0.331136 / 0.288003 | 1.14976 / 1.14167 | 0.88903 / 1.05000 | 0.77323 | same | Noise (same comparator bytes, flat LLVM count) |
| `json-serialize` | C / Bun JIT | `fded76fbd420` | 1.06245 / 0.707235 | 1.50226 / 1.34567 | 1.07815 / 1.05000 | 0.71768 | artifact | Regression (+136 instructions/op, `13a64688c471`, [#1560](https://github.com/AkisArou/nts/issues/1560), faster comparator) |
| `json-serialize` | C / Bun AOT | `fded76fbd420` | 0.563895 / 0.400717 | 1.40721 / 1.36932 | 1.07815 / 1.05000 | 0.76616 | artifact | Regression (+136 instructions/op, `13a64688c471`, [#1560](https://github.com/AkisArou/nts/issues/1560), wall time unresolved, [#1556](https://github.com/AkisArou/nts/issues/1556)) |
| `json-serialize` | C / ScriptC | `fded76fbd420` | 0.294605 / 0.247178 | 1.19187 / 1.11836 | 1.07815 / 1.05000 | 0.90458 | artifact | Regression (+136 instructions/op, `13a64688c471`, [#1560](https://github.com/AkisArou/nts/issues/1560), wall time unresolved, [#1556](https://github.com/AkisArou/nts/issues/1556)) |
| `json-serialize` | LLVM / Bun JIT | `fded76fbd420` | 1.00294 / 0.720730 | 1.39156 / 1.33917 | 0.99870 / 1.05000 | 0.71768 | artifact | Comparator change |
| `json-stringify-builtin` | C / Bun JIT | `312ea438435f` | 1.39175 / 1.19467 | 1.16497 / 1.15647 | 0.98349 / 1.05000 | 0.84422 | artifact | Comparator change |
| `json-stringify-builtin` | C / Bun AOT | `312ea438435f` | 2.13675 / 1.80357 | 1.18474 / 1.16578 | 0.98349 / 1.05000 | 0.83014 | artifact | Comparator change |
| `json-stringify-doc` | C / Bun JIT | `cad7d13dfbe6` | 0.455665 / 0.323212 | 1.40980 / 1.39340 | 1.00824 / 1.13870 | 0.71516 | tool and artifact | Comparator change |
| `json-stringify-doc` | JVM / node | `653fb5235a07` | 0.656726 / 0.445495 | 1.47415 / 1.32449 | 0.85646 / 1.16949 | 0.58099 | artifact | Comparator change |
| `json-stringify-doc` | JVM / Bun JIT | `cad7d13dfbe6` | 0.510742 / 0.334760 | 1.52569 / 1.51992 | 1.09112 / 1.24209 | 0.71516 | tool and artifact | Comparator change |
| `json-stringify-fused` | C / node | `653fb5235a07` | 0.552051 / 0.375061 | 1.47190 / 1.27487 | 0.91941 / 1.05160 | 0.62464 | artifact | Comparator change |
| `json-stringify-fused` | C / Bun JIT | `653fb5235a07` | 0.361322 / 0.246204 | 1.46757 / 1.23252 | 0.91941 / 1.05160 | 0.62648 | artifact | Comparator change |
| `json-stringify-fused` | C / Bun AOT | `6a981d6c7bfd` | 0.925691 / 0.792468 | 1.16811 / 1.14671 | 0.91672 / 1.05000 | 0.78479 | artifact | Comparator change |
| `json-stringify-fused` | LLVM / node | `653fb5235a07` | 0.548799 / 0.387174 | 1.41745 / 1.28240 | 0.88539 / 1.05781 | 0.62464 | artifact | Comparator change |
| `json-stringify-fused` | LLVM / Bun JIT | `653fb5235a07` | 0.359194 / 0.254156 | 1.41328 / 1.23979 | 0.88539 / 1.05781 | 0.62648 | artifact | Comparator change |
| `json-stringify-fused` | JVM / node | `653fb5235a07` | 1.11093 / 0.707869 | 1.56940 / 1.35844 | 0.98031 / 1.12054 | 0.62464 | artifact | Comparator change |
| `json-stringify-fused` | JVM / Bun JIT | `653fb5235a07` | 0.727113 / 0.464672 | 1.56479 / 1.31331 | 0.98031 / 1.12054 | 0.62648 | artifact | Comparator change |
| `json-stringify-fused` | JVM / Bun AOT | `653fb5235a07` | 1.86283 / 1.51147 | 1.23246 / 1.19862 | 0.98031 / 1.12054 | 0.79541 | artifact | Comparator change |
| `json-stringify-inline` | C / node | `653fb5235a07` | 0.451727 / 0.278980 | 1.61921 / 1.16912 | 0.88150 / 1.05000 | 0.54440 | artifact | Comparator change |
| `json-stringify-inline` | C / Bun JIT | `653fb5235a07` | 0.439859 / 0.238765 | 1.84223 / 1.31273 | 0.88150 / 1.05000 | 0.47850 | artifact | Comparator change |
| `json-stringify-inline` | LLVM / node | `653fb5235a07` | 0.440285 / 0.281280 | 1.56529 / 1.23805 | 0.85215 / 1.11085 | 0.54440 | artifact | Comparator change |
| `json-stringify-inline` | LLVM / Bun JIT | `653fb5235a07` | 0.428718 / 0.240734 | 1.78088 / 1.39013 | 0.85215 / 1.11085 | 0.47850 | artifact | Comparator change |
| `json-stringify-typed` | C / Bun JIT | `653fb5235a07` | 0.441227 / 0.227134 | 1.94259 / 1.34303 | 0.88282 / 1.06015 | 0.45446 | artifact | Comparator change |
| `json-stringify-typed` | LLVM / Bun JIT | `653fb5235a07` | 0.439053 / 0.234601 | 1.87149 / 1.31557 | 0.85051 / 1.05000 | 0.45446 | artifact | Comparator change |

## Original endpoint counts

The 11-27 arm used `0cd07c4baf18`. The other arm used the original best
compiler listed for each row below. Counts ran through admission on CPU 0,
with CPUs 4 and 5 excluded. Both arms used the case files and counting
drivers from a private checkout of accepted main at `9321106683f7`.
The original case directory, captured sources and transitive workload
inputs matched that checkout byte-for-byte at all five endpoint revisions.
Each workload hash in the table covers its sorted paths and file hashes.
The full comparison is in
`~/.cache/nts-scratch/1105/historical-workload-files.tsv` (SHA-256
`985d8b5016538e6cfc5a9f6f818a186671a16694bb74f5e3e6045620f9a1eddc`).

The October runners refuse `--count`. A scratch-only entry in each old
Rust runner called its own `run_case` and returned the program and arguments
at `measure`, after building the lane. The patch changes only entry wiring
and the handoff to timing. The compiler, runtime and backend build functions
match each pin, with the original embedded runtime and link or `javac`
flags. At `0cd07c4baf18`, the same entry produced the exact C and LLVM
executables, JVM classes and runtime JARs emitted by unpatched `--count` on
all six case/backend pairs. The October wrapper check rebuilt each lane
with its original `main.cpp` or `Bench.java` and compared the workload
objects or classes and runtime against the accepted-wrapper build.

The accepted wrapper warmed and counted the same loop in both arms. The
driver subtracts an equally warmed empty bracket and divides the result by
the fixed number of calls. Native counts use the 1 bp band from the
published 20-run `fib` cohort. The `record-word-counts` LLVM drop also
reproduced with the best run's original Clang 23.1.3. The JVM measurements
used Corretto 21.0.5, fresh processes, the same G1 and heap flags, and three
equal-work pairs with alternating arm order. JVM repeat spread is max/min
in each arm and is informational.

The November `--count` CLI expected a Node result in the old measured-cell
field after compiling and counting the native and JVM lanes. The accepted
Node oracle supplied the checksums separately. Each measured checksum
was checked against the accepted oracle and the official workload. The
two rank slices kept the same `MemoryLow` values, drop-in timestamps and
SHA-256s across the first original November count.

| Case | Backend | Best compiler | Fixed calls | Best instructions/op | 11-27 instructions/op | Best / 11-27 repeat spread | Workload SHA-256 |
| --- | --- | --- | ---: | ---: | ---: | ---: | --- |
| `json-quote` | LLVM | `d9941ea0f4e8` | 4,000 | 51,066.00450 | 51,066.00475 | 1.000000× / 1.000000× | `d6c975ab849f0935b900a6d73beddb1687d88bd18d338e500b2e5b141cec8ee6` |
| `record-word-counts` | LLVM | `900e5e6cf861` | 4,000 | 154,110.00775 | 139,306.00550 | 1.000000× / 1.000000× | `e4be718ed780a80da2bfb47daf4afff15df6dae60d8ce4b2d57e9e71688f4d55` |
| `record-word-counts` | JVM | `900e5e6cf861` | 8,192 | 195,133.90 | 194,915.11 | 1.004152× / 1.005275× | `e4be718ed780a80da2bfb47daf4afff15df6dae60d8ce4b2d57e9e71688f4d55` |
| `str-map-keys` | JVM | `cad7d13dfbe6` | 8,192 | 145,282.53 | 145,259.13 | 1.012660× / 1.004619× | `1aa21770de0e612d72ccf71453f8532b86254baf05e93e8a554ce21afd399790` |
| `symbol-keyed-map` | JVM | `cad7d13dfbe6` | 4,096 | 540,817.27 | 541,534.63 | 1.004144× / 1.004383× | `842f2d75323e53305be57ee71c499645dce096016bf3fa3a8654971972960a01` |
| `json-serialize` | C | `fded76fbd420` | 4,000 | 140,213.00675 | 140,349.00700 | 1.000000× / 1.000000× | `21e2fb871005cb79bdada58ca265146358cd2e01cdc2958f3770201c536bb288` |

`json-quote` used the same Bun JIT pin, entry and timer in both sittings. The
LLVM count is flat, and both clocks ran faster on 11-27. The larger Bun
movement occurred across different load and sibling conditions. The best
row added four sibling user ticks and 331 system ticks, versus zero and two
on 11-27. The measured loss is timing noise in this comparison.

The October pairs with an over-allowance backend clock also changed and
sped up their comparators. Their native count fell and the three JVM
median differences are smaller than the within-arm spreads. The 11-27
`record-word-counts`, `str-map-keys` and `symbol-keyed-map` rows began at
loads 30.62, 23.63 and 17.59, versus 2.09, 7.34 and 2.09 at their best.
Their CPU 5 system counters advanced by 73, 76 and 19 ticks, versus 1,
2 and 3. All five comparator trials for each pair recorded zero sibling
user ticks at both endpoints. The heavier conditions accompanied the
backend wall differences. The changed and faster comparators account
for the ratio flags.

With Clang 23.1.5, the three `json-serialize` C pairs each added about 136
instructions per call on 11-27 (+0.0970%). Repeating both arms with Clang
23.1.3 reproduced the same increase. The published C times were
6.612 µs on 11-27 and 6.133 µs at the best, a 7.81% gap. Those sittings used
different Clang releases. At the best C time, the faster Bun JIT alone would
have crossed its ratio allowance. Bun AOT and ScriptC would have stayed
within theirs even if C time had risen in proportion to the instruction
count. Both flags depend on the unresolved C wall-time gap.
[#1556](https://github.com/AkisArou/nts/issues/1556).

### `json-serialize` C instruction regression

The first slow commit was `13a64688c471` (`Exclude impossible infinities
on taken strict comparisons`). Its parent is `a4a9095da8f7`. The release
bisect used Clang 23.1.5 and the same workload hash as above.

| Compiler | Instructions/op, rounded | Observation |
| --- | ---: | --- |
| `fded76fbd420` | 140,213 | Original best |
| `14afe699598e` | 140,077 | Below the best count |
| `43c1f111452c` | 140,086 | Below the best count |
| `a4a9095da8f7` | 140,065 | Immediate parent |
| `13a64688c471` | 140,349 | First above the best band |
| `d9941ea0f4e8` | 140,349 | 11-24 endpoint reused for bisection |
| `0cd07c4baf18` | 140,349 | 11-27 endpoint |

The range proof replaced the checked `nts_index` call for one subscript
in the general C body with a direct index. The generated driver and runtime
files had matching hashes. The paired 4,000-call replay measured 284 extra
instructions per operation across the boundary. Restoring the checked
access reproduced the parent's emitted C byte-for-byte. Relinking with the
slow pin's runtime and driver brought the control back to 140,065
instructions per operation. All arms returned `40b1fe0000000000`.
The fixture, control and first commit are tracked under #656.
[#1560](https://github.com/AkisArou/nts/issues/1560)

The artifact pass avoided seven of the 11 best-run release builds and
reused `fded76fbd420`. The historical follow-up used nine cold release
builds, including the prepare-only fidelity build and four bisect pins.
The compiler binaries, patch diffs, workload and wrapper fingerprints,
count brackets, admission observations and issue receipts are indexed in
`~/.cache/nts-scratch/1105/historical-proof.sha256` (SHA-256
`6ad2fdc9261ef610d977837d59358a0f1aaf32854ae1b48544167e412682ca63`).

## December 10 follow-up timing

The 12-10 report puts 44 cells inside their ratio allowance. Thirteen show a
ratio loss with backend time inside its allowance. One, `json-serialize` on C
against ScriptC, also exceeds its backend time allowance.

In the 13 ratio-loss cells, 12-10 backend times range from 0.816× to 1.040×
their best-run times, all within their backend allowances. Comparator times
range from 0.548× to 0.858×. All 13 tool pins match. Ten use different timed
artifacts. The quotient of the two timing factors accounts for each ratio loss.

On C against ScriptC, `json-serialize` took 6.767 µs on 12-10, above the
6.133 µs best at `fded76fbd420`. ScriptC went from 24.812 to 24.345 µs.
The first locked A/B/A rebuilt both compilers' products with Clang 23.1.5
and ran at load near 81. A second sitting at load 15.78–18.42 also tested
the original Clang 23.1.3. Each arm used three fresh processes on CPU 4.
The change compares the middle median with the mean of the two control
medians.

| Clang | Before median | Verified median | Before repeat median | Change |
| --- | ---: | ---: | ---: | ---: |
| 23.1.5, first sitting | 6.844 µs | 6.895 µs | 6.830 µs | +0.85% |
| 23.1.3, second sitting | 6.777 µs | 6.816 µs | 6.767 µs | +0.66% |
| 23.1.5, second sitting | 6.780 µs | 6.818 µs | 6.781 µs | +0.55% |

All three changes fall within the 5% backend allowance. The historical
6.133 µs control did not reproduce. With the original Clang, the count
also fell from 140,211.36 to 133,810.01 instructions per operation in
this December comparison. The wall-time attribution is unresolved.
Resolving it requires a reproduced best-arm control and a seeded code
and heap layout interval for this row. [#1556](https://github.com/AkisArou/nts/issues/1556)

The 12-10 counts, oracle receipts, timing samples and admission checks are
indexed by `~/.cache/nts-scratch/1105/evidence.sha256` (SHA-256
`e0f22f22ba489ea4a4b3c1cb3c5a0eda9c4fc2c59d38f3d5674ba03f6b378bcd`).

## December 10 follow-up counts

The release benchmark binaries embed their own compiler revisions. The
replayed counts used cases, drivers and Node tooling from a private checkout
of accepted main at `9321106683f7`. All 54 source and input comparisons
matched byte-for-byte, including the JSON imports listed by the captured
workloads. Each workload hash covers its sorted list of paths and file
SHA-256s. The individual hashes are in
`~/.cache/nts-scratch/1105/workload-files.tsv` (SHA-256
`da07c866c2587598e6fefc3d71893c0090dfe45d566e55129598807f23e0d056`).

Older benchmark binaries expect the Node checksum in the measured cell.
Accepted tooling returns it separately for a filtered count. Where the old
CLI rejected that response, the replay ran the accepted uncounted Node
oracle against the same generated entry and checked its checksum against
the native receipt or the fixed-work Java run.

The original historical launcher reached an old host-column admission
helper that re-raised landing memory protection. The corrected replays
used accepted tooling. Both rank slices had byte-identical before and after
property and drop-in fingerprints across the first corrected count.
[#1553](https://github.com/AkisArou/nts/issues/1553)

The native column band is one basis point (0.01%). One pair stayed within
it and seven fell by more than it. All pairs used matching checksums and
counted on CPU 0. The comparison receipts are indexed in
`~/.cache/nts-scratch/1105/accepted-native-pairs.jsonl` (SHA-256
`68890349b79aacce9e8c919a512eb687d8b55054bc638d3a5e57b38e3fcb3ffc`).

| Case | Backend | Best compiler | Best instructions/op | Verified instructions/op | Change | Workload SHA-256 |
| --- | --- | --- | ---: | ---: | ---: | --- |
| `map-and-set` | C | `6a97a77d3542` | 120,302.72 | 120,302.73 | <0.01% | `608ded259503a79dcebe84d3d3b1534abd52f19eb2d570c5038162d225d6de7d` |
| `json-serialize` | C | `927c10eec4d8` | 140,349.02 | 133,811.59 | -4.66% | `21e2fb871005cb79bdada58ca265146358cd2e01cdc2958f3770201c536bb288` |
| `json-serialize` | C | `fded76fbd420` | 140,213.01 | 133,811.59 | -4.57% | `21e2fb871005cb79bdada58ca265146358cd2e01cdc2958f3770201c536bb288` |
| `json-serialize` | LLVM | `5b2864d6b990` | 140,350.01 | 133,791.05 | -4.67% | `21e2fb871005cb79bdada58ca265146358cd2e01cdc2958f3770201c536bb288` |
| `json-stringify-fused` | C | `653fb5235a07` | 8,029,513.23 | 6,774,466.20 | -15.63% | `80e73541ff5eedf949d407ea294fadef10c13108ee56ad744942ff06b3921f0f` |
| `json-stringify-fused` | LLVM | `653fb5235a07` | 8,025,506.85 | 6,784,461.47 | -15.46% | `80e73541ff5eedf949d407ea294fadef10c13108ee56ad744942ff06b3921f0f` |
| `json-stringify-inline` | C | `653fb5235a07` | 8,487,634.75 | 7,068,939.27 | -16.71% | `cdde504db471654a268527913d35ac0736b0c7696cdb96f43d50fa636db79e95` |
| `json-stringify-inline` | LLVM | `653fb5235a07` | 8,487,629.08 | 7,076,934.20 | -16.62% | `cdde504db471654a268527913d35ac0736b0c7696cdb96f43d50fa636db79e95` |

The JVM controls used the same Java driver and Corretto 21.0.5 for both
arms. Three fresh pairs alternated the order and used equal warmup and
work sizes. Each count subtracts a separate warmed empty bracket. The
repeat spreads are the largest count divided by the smallest in each arm.
The median fell in all four cases. For the ratio verdicts, the JVM times
stayed within their allowances while the comparators took less time.
The samples are in `~/.cache/nts-scratch/1105/counts/jvm-repeat.log`
(SHA-256 `2b47f8661f3833d63fc16c9be43c20539d44fea776accd83216bcdd5d06f6110`).

| Case | Best JVM compiler | Repetitions | Best median instructions/op | Verified median instructions/op | Best / verified repeat spread | Workload SHA-256 |
| --- | --- | ---: | ---: | ---: | ---: | --- |
| `json-stringify-doc` | `653fb5235a07` | 512 | 28,528,990 | 28,025,545 | 1.0037× / 1.0648× | `b46f1061b2d0b80e084614c73b36ff1799936cea6f35f2b90c306f147bfda78e` |
| `json-stringify-fused` | `653fb5235a07` | 512 | 13,802,029 | 13,679,977 | 1.0065× / 1.0180× | `80e73541ff5eedf949d407ea294fadef10c13108ee56ad744942ff06b3921f0f` |
| `record-word-counts` | `6a981d6c7bfd` | 8,192 | 195,522 | 194,601 | 1.0008× / 1.0053× | `e4be718ed780a80da2bfb47daf4afff15df6dae60d8ce4b2d57e9e71688f4d55` |
| `symbol-keyed-map` | `6a981d6c7bfd` | 4,096 | 544,007 | 543,882 | 1.0065× / 1.0322× | `842f2d75323e53305be57ee71c499645dce096016bf3fa3a8654971972960a01` |

## December 10 follow-up standing

Each current/best pair is the backend time divided by the comparator time.
The change is the current ratio divided by the best ratio. The full joined
evidence gives the historical compiler and comparator builds and individual
times. Recovered means the 12-10 comparison falls within its ratio allowance.

| Case | Backend / comparator | 11-27 current / best | 11-27 change / allowance | 12-10 current / best | 12-10 change / allowance | Verdict |
| --- | --- | ---: | ---: | ---: | ---: | --- |
| `map-and-set` | C / node | 0.647806 / 0.486414 | 1.33180 / 1.22539 | 0.568537 / 0.519152 | 1.09513 / 1.12432 | recovered |
| `map-and-set` | C / Bun JIT | 0.734739 / 0.573281 | 1.28164 / 1.26261 | 0.636382 / 0.572234 | 1.11210 / 1.10387 | Comparator timing |
| `map-and-set` | LLVM / node | 0.654149 / 0.483229 | 1.35370 / 1.13514 | 0.553347 / 0.519282 | 1.06560 / 1.13962 | recovered |
| `map-and-set` | LLVM / Bun JIT | 0.741933 / 0.569528 | 1.30272 / 1.16961 | 0.619379 / 0.572378 | 1.08212 / 1.11889 | recovered |
| `map-and-set` | LLVM / Bun AOT | 0.599499 / 0.469651 | 1.27648 / 1.22659 | 0.447259 / 0.424087 | 1.05464 / 1.15539 | recovered |
| `map-and-set` | LLVM / ScriptC | 1.11531 / 0.993593 | 1.12250 / 1.08637 | 0.945543 / 0.955888 | 0.989179 / 1.14781 | recovered |
| `map-and-set` | JVM / node | 0.875531 / 0.660206 | 1.32615 / 1.17542 | 1.02565 / 0.862752 | 1.18882 / 1.53562 | recovered |
| `map-and-set` | JVM / Bun JIT | 0.993023 / 0.778111 | 1.27620 / 1.21112 | 1.14805 / 0.967901 | 1.18612 / 1.21729 | recovered |
| `map-literal-keys` | C / Bun AOT | 1.09283 / 0.606208 | 1.80273 / 1.12853 | 0.894261 / 0.892800 | 1.00164 / 1.05000 | recovered |
| `map-literal-keys` | LLVM / Bun AOT | 1.14824 / 0.637674 | 1.80067 / 1.21142 | 0.900309 / 0.895109 | 1.00581 / 1.05000 | recovered |
| `map-literal-keys` | JVM / Bun AOT | 2.58958 / 1.38188 | 1.87395 / 1.19927 | 2.49159 / 2.40179 | 1.03739 / 1.20078 | recovered |
| `map-word-counts` | C / node | 0.853204 / 0.528456 | 1.61452 / 1.40865 | 0.679077 / 0.702450 | 0.966727 / 1.21167 | recovered |
| `map-word-counts` | C / Bun AOT | 0.925231 / 0.776003 | 1.19230 / 1.18392 | 0.761496 / 0.794054 | 0.958998 / 1.12515 | recovered |
| `map-word-counts` | LLVM / node | 0.859889 / 0.537050 | 1.60113 / 1.39098 | 0.669870 / 0.672653 | 0.995863 / 1.13088 | recovered |
| `map-word-counts` | LLVM / Bun AOT | 0.932480 / 0.786188 | 1.18608 / 1.16482 | 0.751172 / 0.760371 | 0.987901 / 1.05013 | recovered |
| `map-word-counts` | JVM / node | 1.19917 / 0.745682 | 1.60815 / 1.41373 | 1.18777 / 1.04596 | 1.13558 / 1.67355 | recovered |
| `map-word-counts` | JVM / Bun AOT | 1.30040 / 1.02072 | 1.27400 / 1.16226 | 1.33193 / 1.30040 | 1.02425 / 1.13324 | recovered |
| `record-word-counts` | C / Bun AOT | 1.46922 / 0.814702 | 1.80339 / 1.10019 | 1.45615 / 1.33985 | 1.08680 / 1.13492 | recovered |
| `record-word-counts` | LLVM / Bun AOT | 1.50869 / 0.777689 | 1.93997 / 1.09429 | 1.45468 / 1.37315 | 1.05938 / 1.32254 | recovered |
| `record-word-counts` | JVM / Bun AOT | 2.10133 / 1.02372 | 2.05265 / 1.06358 | 2.11229 / 1.74390 | 1.21125 / 1.07153 | Comparator timing |
| `str-map-keys` | C / node | 1.05565 / 0.699207 | 1.50978 / 1.23933 | 0.849885 / 0.946101 | 0.898303 / 1.13880 | recovered |
| `str-map-keys` | LLVM / node | 1.03893 / 0.689103 | 1.50765 / 1.16934 | 0.891454 / 0.950574 | 0.937806 / 1.17011 | recovered |
| `str-map-keys` | JVM / node | 1.39627 / 0.829135 | 1.68400 / 1.21019 | 1.31551 / 1.35909 | 0.967936 / 1.24658 | recovered |
| `symbol-keyed-map` | C / Bun AOT | 1.63648 / 0.754860 | 2.16793 / 1.36139 | 1.26363 / 1.20018 | 1.05287 / 1.38960 | recovered |
| `symbol-keyed-map` | LLVM / Bun AOT | 1.86717 / 0.841836 | 2.21797 / 1.64591 | 1.26039 / 1.18518 | 1.06346 / 1.23901 | recovered |
| `symbol-keyed-map` | JVM / Bun AOT | 1.57854 / 0.743580 | 2.12289 / 1.12279 | 1.62217 / 1.25855 | 1.28892 / 1.05000 | Comparator timing |
| `json-build-append` | C / ScriptC | 0.405331 / 0.353515 | 1.14657 / 1.05975 | 0.351131 / 0.332488 | 1.05607 / 1.24337 | recovered |
| `json-build-append` | LLVM / Bun AOT | 0.541411 / 0.369662 | 1.46461 / 1.14518 | 0.376998 / 0.369662 | 1.01984 / 1.11145 | recovered |
| `json-build-join` | C / Bun AOT | 0.742602 / 0.604981 | 1.22748 / 1.10954 | 0.642093 / 0.604981 | 1.06134 / 1.11630 | recovered |
| `json-build-join` | LLVM / Bun AOT | 0.711788 / 0.607123 | 1.17239 / 1.11238 | 0.650102 / 0.603931 | 1.07645 / 1.15197 | recovered |
| `json-parse` | C / Bun JIT | 1.41100 / 1.12418 | 1.25513 / 1.21518 | 1.16637 / 1.13086 | 1.03140 / 1.28262 | recovered |
| `json-parse` | C / Bun AOT | 1.19054 / 1.00697 | 1.18231 / 1.06753 | 1.12338 / 1.00697 | 1.11561 / 1.11598 | recovered |
| `json-parse` | JVM / Bun JIT | 0.780579 / 0.586539 | 1.33082 / 1.31098 | 0.620833 / 0.586539 | 1.05847 / 1.35993 | recovered |
| `json-parse` | JVM / Bun AOT | 0.658623 / 0.522278 | 1.26106 / 1.14440 | 0.597954 / 0.522278 | 1.14489 / 1.18325 | recovered |
| `json-quote` | LLVM / Bun JIT | 0.331136 / 0.288003 | 1.14976 / 1.14167 | 0.291191 / 0.273011 | 1.06659 / 1.20843 | recovered |
| `json-serialize` | C / Bun JIT | 1.06245 / 0.707235 | 1.50226 / 1.34567 | 0.913799 / 0.690500 | 1.32339 / 1.29805 | Comparator timing |
| `json-serialize` | C / Bun AOT | 0.563895 / 0.400717 | 1.40721 / 1.36932 | 0.466189 / 0.400717 | 1.16339 / 1.18720 | recovered |
| `json-serialize` | C / ScriptC | 0.294605 / 0.247178 | 1.19187 / 1.11836 | 0.277953 / 0.247178 | 1.12450 / 1.05641 | Unresolved wall time (#1556) |
| `json-serialize` | LLVM / Bun JIT | 1.00294 / 0.720730 | 1.39156 / 1.33917 | 0.902065 / 0.694583 | 1.29871 / 1.26707 | Comparator timing |
| `json-stringify-builtin` | C / Bun JIT | 1.39175 / 1.19467 | 1.16497 / 1.15647 | 1.20000 / 1.19467 | 1.00446 / 1.05000 | recovered |
| `json-stringify-builtin` | C / Bun AOT | 2.13675 / 1.80357 | 1.18474 / 1.16578 | 1.82465 / 1.80357 | 1.01169 / 1.05000 | recovered |
| `json-stringify-doc` | C / Bun JIT | 0.455665 / 0.323212 | 1.40980 / 1.39340 | 0.445205 / 0.378209 | 1.17714 / 1.60660 | recovered |
| `json-stringify-doc` | JVM / node | 0.656726 / 0.445495 | 1.47415 / 1.32449 | 0.598312 / 0.445495 | 1.34303 / 1.30019 | Comparator timing |
| `json-stringify-doc` | JVM / Bun JIT | 0.510742 / 0.334760 | 1.52569 / 1.51992 | 0.523054 / 0.356377 | 1.46770 / 1.83990 | recovered |
| `json-stringify-fused` | C / node | 0.552051 / 0.375061 | 1.47190 / 1.27487 | 0.482809 / 0.375061 | 1.28728 / 1.26743 | Comparator timing |
| `json-stringify-fused` | C / Bun JIT | 0.361322 / 0.246204 | 1.46757 / 1.23252 | 0.444979 / 0.246204 | 1.80736 / 2.00888 | recovered |
| `json-stringify-fused` | C / Bun AOT | 0.925691 / 0.792468 | 1.16811 / 1.14671 | 0.773239 / 0.755114 | 1.02400 / 1.39708 | recovered |
| `json-stringify-fused` | LLVM / node | 0.548799 / 0.387174 | 1.41745 / 1.28240 | 0.488393 / 0.387174 | 1.26143 / 1.24904 | Comparator timing |
| `json-stringify-fused` | LLVM / Bun JIT | 0.359194 / 0.254156 | 1.41328 / 1.23979 | 0.450125 / 0.254156 | 1.77106 / 1.97974 | recovered |
| `json-stringify-fused` | JVM / node | 1.11093 / 0.707869 | 1.56940 / 1.35844 | 1.04133 / 0.707869 | 1.47108 / 1.41164 | Comparator timing |
| `json-stringify-fused` | JVM / Bun JIT | 0.727113 / 0.464672 | 1.56479 / 1.31331 | 0.959740 / 0.464672 | 2.06541 / 2.23746 | recovered |
| `json-stringify-fused` | JVM / Bun AOT | 1.86283 / 1.51147 | 1.23246 / 1.19862 | 1.66774 / 1.51147 | 1.10339 / 1.21711 | recovered |
| `json-stringify-inline` | C / node | 0.451727 / 0.278980 | 1.61921 / 1.16912 | 0.434359 / 0.278980 | 1.55696 / 1.19365 | Comparator timing |
| `json-stringify-inline` | C / Bun JIT | 0.439859 / 0.238765 | 1.84223 / 1.31273 | 0.361914 / 0.238765 | 1.51578 / 1.26267 | Comparator timing |
| `json-stringify-inline` | LLVM / node | 0.440285 / 0.281280 | 1.56529 / 1.23805 | 0.418686 / 0.281280 | 1.48850 / 1.25301 | Comparator timing |
| `json-stringify-inline` | LLVM / Bun JIT | 0.428718 / 0.240734 | 1.78088 / 1.39013 | 0.348855 / 0.240734 | 1.44913 / 1.32546 | Comparator timing |
| `json-stringify-typed` | C / Bun JIT | 0.441227 / 0.227134 | 1.94259 / 1.34303 | 0.330309 / 0.227134 | 1.45425 / 1.47534 | recovered |
| `json-stringify-typed` | LLVM / Bun JIT | 0.439053 / 0.234601 | 1.87149 / 1.31557 | 0.340095 / 0.234601 | 1.44967 / 1.45168 | recovered |
