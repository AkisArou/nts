# Map and JSON benchmark comparisons from 2026-11-27

Issue #1105 follows 58 benchmark cells in 16 cases. The original population is
`~/.cache/nts-scratch/coordinator/nightly-20261127/slower.tsv` (SHA-256
`ede9b78ecee45ac6a7d0dd5e2dc45e481ad56b5181204770086763fced5d65c9`).
The table at `90f0e2f624` identifies the best run for each 11-27 cell.
The follow-up standing comes from the 12-10 table at `f8cbf2f39f64`.
[#1105](https://github.com/AkisArou/nts/issues/1105),
[2026-11-27 run](../../results/benchmarks/runs/2026-11-27-0cd07c4baf18-fd2c4e9c08e84cdb8985aee8fc3a0141.json),
[2026-12-10 run](../../results/benchmarks/runs/2026-12-10-797b0cffee08-84d2a960ce6846898217490d56e4dfe3.json)

The 11-27 report allowed comparisons across different comparator builds.
Every denominator in the original list had a lower measured time on 11-27
than at the cell's own best. For example, on `map-and-set`, C took
4,609.87 ns at its best and 4,606.47 ns on 11-27. Node went from 9,477.27 ns
on v24.20.0 to 7,110.88 ns on v26.13.0. On `json-stringify-typed`, Bun JIT
kept the same build and went from 1,711,776.50 ns to 777,928.35 ns, while C
went from 388,802.63 ns to 343,243.11 ns.

The 11-16 investigation covers `map-word-counts` on all three backends and
`map-and-set` on JVM. All eight of those cells in the 11-27 list are within
their ratio allowances on 12-10. The 11-24 investigation has no case
in common with this list. [#805](https://github.com/AkisArou/nts/issues/805),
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
also changed the tool pin. In 50 of the 57, backend time stayed within its
allowance and the faster comparator accounted for the ratio flag. This
removed seven of the 11 best-run revisions from the build list. The
remaining comparisons used the original best endpoints and `0cd07c4baf18`.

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
