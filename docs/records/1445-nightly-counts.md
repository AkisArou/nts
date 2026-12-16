# December 6 nightly benchmark flags

Run `2026-12-06-6a97a77d3542-f106c9d37e464618bdf6180b6b0d9810` measured compiler `6a97a77d3542d105fca3a418e0556569fc8b50af`. The source is `results/benchmarks/full.md` at `d0c266bd`. The retained report is `~/.cache/nts-scratch/coordinator/full-20261206.md`, SHA-256 `b3a2b2c7e76ba1b2fee8b6d2ca254a4d26c9484e6a08906067a4d62a707587db`.

The report contains 202 distinct throughput comparator flags across 97 row/backend pairs, plus 19 peak-RSS flags across nine rows. The [decision table](nightly-counts-2026-12-06.tsv) includes every flag and the supplemental `str-index-read` C/node control. Duplicate appearances of a row in different report groups agreed and were counted once. Each throughput entry gives the benchmark's own best commit, the nightly backend time and the instruction count as multiples of that best. The flag factor is the nightly backend-to-comparator time ratio divided by its own-best ratio. The full commit and run identifiers, ratios and allowances are in the retained extraction. The peak-RSS entries give the report's change in the ratio of backend peak bytes to comparator peak bytes. Excluded throughput entries name the existing measurement task. Of the 202 flags, 127 are measurement conditions, four have later core counts below the historical best, ten are traced to two code causes, and 61 are covered by existing issues.

## Native count controls

`nts-bench --count` measured net retired user-space instructions per operation on CPU 0. The baseline and target use the archived workload inputs and verified checksums. The corresponding bracket files retain the instruction totals and repetitions. The C and LLVM repeat band is one basis point, from `results/benchmarks/count-bands.json`. A count within that band, or a decrease in instructions, supports a measurement-conditions verdict under the investigation rule. The TSV distinguishes the decreases.

The exact target repeat for dispatch, upcast and str-index-read agreed with the 12-06 core's counts from `3b2968db39da305a93c16040fef3cb83a3569136` within 0.1192 basis points across C and LLVM. The target and its first parent have the same benchmark source digest, `206be8b318bd01a9aaf521ebe2c91ec0d17b2d58bcf5325094d1004e5fc13b81`. Their Git diff contains only generated records. The core receipt identifies its clean checkout and its PASS on `native-counts`. Those raw counts supply the other native target cells. The core could not build event-loop-promises in its separate output directory because Clang could not find a libuv header. Counting the exact target in the stock default build directory completed and measured 0.981106× instructions against the historical best, with both nightly backend times at 1.08362×.

A stock/port control at `1dbce03ab506` covered 22 C and LLVM cells. The emitted C and LLVM IR matched byte for byte. Net instructions per operation differed by at most 0.2197 basis points. The additional bigint LLVM control differed by 0.000202 basis points and emitted identical LLVM IR. Its bracket checksums matched the completed stock Node oracle after the port's Node count failed. The historical control diffs touch the counting harness and benchmark driver paths. The original cases and runtime inputs remained pinned to their historical revisions throughout the measurements.

## First outliers

| Row | Backend | Comparator | Nightly time × | Instructions × | Verdict |
| --- | --- | --- | ---: | ---: | --- |
| dispatch | LLVM | Node | 2.04555 | 0.999975 | Conditions |
| dispatch | LLVM | Bun AOT | 2.05506 | 0.999990 | Conditions |
| dispatch | LLVM | ScriptC | 2.02237 | 0.999978 | Conditions |
| upcast | C | Node, ScriptC | 1.34671 | 1.000002 | Conditions |
| str-index-read | C | Bun AOT | 1.07131 | 1.000009 | Conditions |
| str-index-read | C | Node, supplemental control | 1.25162 | 1.000010 | Conditions |

Json-serialize C rose by about 9.7 basis points against `fded76fbd420`. The later core measured 131,820 instructions per operation against a historical best of about 140,213. The previously filed json-serialize cause first appeared at `13a64688c471`, where the C emitter replaced a checked subscript with a direct index. #1560 owns that mechanism and #1556 owns the separate wall-time investigation. [Prior count and artifact evidence](benchmarks-20261127-slower-rows.md#json-serialize-c-instruction-regression)

All 85 row/best workload trees in the throughput population match the target. The target files come from the clean December 6 core run, and the later comparison files come from the clean December 16 core run. Both passed `native-counts`. The latter measured 124 rows per native backend. Its recorded workload identities match the December 6 core for the affected entries. The step compares against verified's rolling snapshot. For fib and awfy-list that baseline, `d2c82c10c988`, already contains the higher counts. The December 16 core reproduces the December 6 counts within 0.001 basis points, and the owner acceptance registry contains neither row. [Native count baseline rule](../workflow.md#benchmarks)

Release counts used Clang 23.1.5, perf 7.3.4-1 and Corretto 21.0.5. The October 30 ScriptC best used its pinned Node 24.20.0 oracle, and the later arms used their pinned Node 26.13.0 oracle. The strings and json-serialize focused repeats completed their Node oracles. Their earlier native brackets also match direct executions of the exact archived inputs under Node.

## Native decisions

Of the measured native comparisons, 94 were conditions, including the supplemental str-index-read control. Counts fell by more than one basis point in 22 of those comparisons. Four over-band comparisons have later counts below their historical bests at `e9f11566bf88`. Six other comparisons share the native recursive stack check cause below.

| Row | Backend | Comparators | Nightly time × | Instructions × | Later core |
| --- | --- | --- | ---: | ---: | --- |
| json-serialize | C | Bun AOT, ScriptC | 1.10872 | 1.000970 | 5.99% below its historical best count |
| str-compare | C | Bun JIT, ScriptC | 1.15786 | 1.009027 | 24.50% below the historical best count |

## Native recursive stack checks

The first slow commit for fib C and LLVM and awfy-list LLVM is `77fe104820dd`, **Throw a catchable RangeError on native stack exhaustion, checked before each call that can close a cycle**. The first-parent history places the introduction of `nts_stack_check_or_exit` between the historical bests and the December 6 target. Its immediate parent, `501c6bc1a765`, is within the one-basis-point band of the historical bests. The culprit and the December 6 target are both outside that band. Each stock `nts-bench --count` arm used CPU 0, the same count instrument and host tools, and matched the row's checksum. The parent and culprit use identical measurement driver and benchmark case trees.

| Row | Backend | Parent instructions/op | Culprit instructions/op | December 6 stock instructions/op | Boundary change |
| --- | --- | ---: | ---: | ---: | ---: |
| fib | C | 6,356,232.88 | 6,674,039.87 | 6,674,040.07 | +499.99 bp |
| fib | LLVM | 6,356,230.75 | 6,674,039.73 | 6,674,039.93 | +500.00 bp |
| awfy-list | LLVM | 284,079.04 | 287,690.02 | 287,690.03 | +127.11 bp |

The parent's C and LLVM fib bodies recurse directly. The culprit inserts `nts_stack_check_or_exit` before the first recursive call in the non-base branch. The existing check covers the second recursive call at the same stack depth. The culprit's LLVM awfy-list inserts the same guard in `Element.length`, `makeList` and `tail`. The December 6 artifacts retain those guard sites. These checks are the cost of the native overflow behavior introduced in #885. [Stack-check investigation](0885-native-stack-checks.md#where-the-remaining-cost-comes-from)

The existing #1171 task covers this mechanism. Add the exact boundary counts and emitted artifacts to its evidence. For `makeList`, the follow-up should prove the bounded closed-entry depth. For fib's open entry, it should measure whether an entry test and an unchecked body for a proved-small argument pay for the added code size. The overflow fixtures in #885 remain the behavior controls, and the historical-best count bands provide the performance controls.

## JVM timing

Instruction counts for JVM are informational because calibration, JIT compilation and garbage collection affect the brackets. Each paired sitting held the benchmark lock across best, target and best arms. The wrapper assigned CPU 4 and checked CPU 5 before admission. The sealed rows include CPU 5 samples, verified checksums, workload identities, tool pins and replicate spreads. The target sitting used the same release binary bytes as the exact target count.

The controls normalize JVM time to a common Node build. The October 30 ScriptC best used Node 24, so its sitting uses Java as the shared control. Each factor compares two arms within one sitting. The allowance is the greater of 1.05 and the product of the applicable spreads. A paired timing reproduces a slowdown when both JVM backend times and both normalized ratios exceed their allowances with consistent best controls. The table retains the paired results and any inconclusive attempts.

The str-search-defaults best retained the pre-#1032 workload hash. The migration at `90f0e2f624` canonicalizes field order and the explicit `Returned` default. The retained November 26 declaration reproduces the older hash, and its canonical form reproduces the target hash. All three arms have the same captured workload, input bits, timer and entry SHA-256s, and checksums. The bridge receipt identifies all three sealed records by SHA-256.

| Row | Best and sitting | Control | Target/best-before, target/best-after | JVM backend time factors | Paired timing |
| --- | --- | --- | ---: | ---: | --- |
| array-mutations | `1f1c6d675717` | node | 1.8220 / 1.8865 | 1.9531 / 2.0143 | target slower in both comparisons |
| case-convert-greek | `1f1c6d675717` | node | 1.0397 / 1.0858 | 0.9882 / 1.0685 | timing within allowance |
| str-concat-pair | `1f1c6d675717` | node | 1.0030 / 1.0393 | 0.9595 / 1.0212 | timing within allowance |
| uniform-callback-arguments | `1f1c6d675717` | node | 0.7553 / 0.9001 | 0.7228 / 0.8959 | timing within allowance |
| json-stringify-builtin | `312ea438435f` | node | 0.8953 / 0.9833 | 1.0112 / 0.9919 | timing within allowance |
| str-search-defaults | `4de56c302544` | node | 1.0009 / 0.9992 | 0.9979 / 1.0170 | timing within allowance |
| case-convert-unchanged-greek | `653fb5235a07` | node | 1.0305 / 0.9947 | 1.0292 / 0.9821 | timing within allowance |
| erasure-unknown | `653fb5235a07` | node | 0.9814 / 0.9729 | 0.9956 / 0.9951 | timing within allowance |
| tree-teardown | `653fb5235a07` | node | 0.7982 / 0.8107 | 0.9661 / 0.9810 | timing within allowance |
| array-mutations | `69eab94b8c80-cc52e73a` | node | 1.2356 / 1.3088 | 1.1838 / 1.2978 | target slower in both comparisons |
| case-convert-late-change | `6a981d6c7bfd` | node | 1.0027 / 1.0153 | 0.9950 / 1.0232 | timing within allowance |
| generator | `6a981d6c7bfd` | node | 0.9986 / 1.0123 | 0.9752 / 0.9899 | timing within allowance |
| exceptions | `a4f323289c9a` | node | 0.9891 / 1.0519 | 0.9830 / 0.9753 | timing within allowance |
| module-closures | `a4f323289c9a` | node | 1.5023 / 1.5199 | 0.9895 / 0.9805 | timing within allowance |
| printer-erased | `a4f323289c9a` | node | 0.9963 / 0.9910 | 1.0176 / 0.9727 | timing within allowance |
| growth-fixed | `ae4898abff47` | node | 0.9839 / 1.0035 | 0.9503 / 0.9818 | timing within allowance |
| array-mutations | `cad7d13dfbe6` | Java | 1.3502 / 1.3185 | 1.3534 / 1.3544 | inconclusive paired time |
| array-mutations | `cad7d13dfbe6-r1` | Java | 1.2592 / 1.1166 | 1.5103 / 1.5207 | timing within allowance |
| array-mutations | `e4f8d9a9bb70` | node | 1.1596 / 1.4180 | 1.2320 / 1.5123 | inconclusive paired time |
| array-mutations | `e4f8d9a9bb70-r1` | node | 1.5633 / 1.1776 | 1.6188 / 1.2385 | inconclusive paired time |
| objects | `fded76fbd420` | node | 1.0799 / 1.0796 | 0.9979 / 1.0212 | timing within allowance |

The module-closures Node control took about a third less time in the target arm. JVM backend time was 0.99× and 0.98× against the two best arms, while the normalized ratios rose to 1.50× and 1.52× against allowances of 1.60× and 1.58×. The comparator spread makes the normalized ratios weak evidence for that row.

## Array-mutations JVM

All four flagged comparator cells share the primitive array concat regression. The first slow commit is `cc52e73a738b`, **Choose JVM array layouts at their allocation sites**. The first-parent history identifies it as the introduction of the wrapper-to-raw operand copy. At its immediate parent `69eab94b8c80`, the emitted program calls `NtsArrayD.concat` with both wrappers. At the culprit, it takes `NtsArrayD.slice` of each input to materialize a raw array and then calls `NtsRuntime.arrayConcat`. The conversion copies each logical prefix before the concat copies it again. The relevant runtime classes `NtsArrayD`, `NtsRuntime` and `NtsArrays` have identical bytes across the boundary.

Clean CLI pins and the stock benchmark builds independently emitted the same class at each side. The parent class is byte-identical to the November 14 and November 18 bests. The October 30 best has the same array operation bytecode with earlier names for the entry and initializer. The culprit class is byte-identical to the December 6 target. The two boundary counts used the same case input, host tools and checksum. They were 19,734.29 instructions per operation at the parent and 15,657.91 at the culprit, with 870 and 6,512 calibrated repetitions respectively. The instrument counts are informational under the JVM JIT.

In the parent/candidate/parent sitting, candidate JVM time rose 1.184× and 1.298×. Its Node-normalized ratios rose 1.236× and 1.309×. All four factors crossed their own allowances with consistent parent controls. The November 18 best also reproduced a slowdown against both of its controls. The November 14 and October 30 sittings and their retries had higher JVM time on each side. Their normalized results were within or crossed only one side’s allowance. The shared emitted code transition and the direct boundary sitting support the same code verdict for those historical comparisons.

The proposed follow-up is to construct the fresh JVM concat result directly from the operands’ selected storage and logical lengths. A fixture covering growable backing capacity, fixed operands and fresh-result independence would guard the behavior. The array-mutations count, emitted class and locked timing provide the performance controls.

## Ownership and prior investigations

Open tasks retain the comparisons listed against them in the TSV. #1059 covers array-from JVM, bigint C, checksum, clbg-mandelbrot, erasure-stored-unknown, growth-grown, jetstream-gaussian-blur C and plain and default uniform-callback. #805 covers plain case-convert C and LLVM, map-and-set JVM and map-word-counts JVM. #1537 covers the native uniform-callback-arguments flags. This record investigates uniform-callback-arguments JVM.

- **#1208, fixed after December 6.** The same native awfy-bounce regression appears before the target in the November 29 count. On December 9, `28ebe2188d50` restored the counts on both backends by merging straight-line blocks before ownership analysis. Its parent counted 279,481 C and 294,479 LLVM instructions per operation. The recovery counted 147,183 C and 147,182 LLVM instructions per operation. The December 6 row has the same workload. [Closing record](nightly-own-best-2026-11-29.md#awfy-bounce)
- **#1419, conditions.** The December 5 fasta C and LLVM flags had flat counts against the same November 17 ScriptC best and similarly elevated backend times. The retained November 17 best counts and December 6 core counts give factors of 1.000000058 on C and 1.000000050 on LLVM. Nightly backend time rose 1.11657× on C and 1.12221× on LLVM. [Closing record](nightly-own-best-2026-12-05.md)
- The prior comparator verdict for k-nucleotide and nbody used the December 5 timing comparisons. Their exact-best raw counts can still be paired with the December 6 target. K-nucleotide used 0.992001× C and 0.991986× LLVM instructions, and nbody C used 0.999997×. The nbody best comes from #1419’s archived driver port, whose recorded diff covers the measurement driver and its count-band input. The later nbody C regression in #1419 first appears on December 9. [Closing record](nightly-own-best-2026-12-05.md)
- The #1208 exceptions, instanceof and in-narrowing conclusions used different comparator comparisons. #1105 has no bigint verdict. Bigint LLVM and the applicable exceptions, instanceof and in-narrowing cells use December 6 counts and the baselines identified in its report. [November 29 record](nightly-own-best-2026-11-29.md) [November 27 record](benchmarks-20261127-slower-rows.md)

## Nightly measurement conditions

| Run date | Start load, 1/5/15 min | End load, 1/5/15 min |
| --- | --- | --- |
| December 6 | 19.37 / 21.98 / 27.96 | 37.40 / 37.62 / 58.46 |
| December 7 | 18.32 / 22.22 / 21.83 | 28.60 / 53.79 / 49.87 |
| December 10 | 13.67 / 29.49 / 48.90 | 20.58 / 29.89 / 46.39 |
| December 16 | 9.85 / 50.56 / 46.81 | 13.27 / 17.07 / 26.87 |

The December 6 dispatch row started with one-minute load 64.68 and finished at 69.33. Its sibling user counter increased by two ticks over the 81-second row. The night took over four hours. The dispatch LLVM count reproduced across three historical bests despite roughly doubling in elapsed backend time. CPU affinity and the sibling-user guard allowed these rows to be recorded during elevated machine load. The four-night evidence supports a tooling task to identify and retry or withhold timing rows measured under comparable conditions, supported by controls that measure variability under quiet and loaded runs.

The retained December 7 report is `~/.cache/nts-scratch/coordinator/full-1207.md`, SHA-256 `8e975ba8bc0bf8549bfc875a95e4e7b7890c3fe89e68f042ad6a83c04c332448`. The December 10 copy is `~/.cache/nts-scratch/coordinator/full-20261210.md`, SHA-256 `e3b5329fcd448773a14617be3f8ff2c4bb8b1fc10baaf95a1a4443721bc4dddf`.

Run `2026-12-16-e9f11566bf88-de85570cec564b979c3e54035491f17a` measured `e9f11566bf88`. Its report landed at `f7510dc00ab3`. Its retained copy is `~/.cache/nts-scratch/coordinator/full-20261216.md`, SHA-256 `637fbe2ecd35eaba79d65387bfcf446083a0460a90319d4184705d5893e66d25`. #1624, #1581 and #1582 own the December 16 cells.

## Peak RSS

The table retains the 19 peak-RSS flags across nine rows. Its RSS factors express the changes in backend-to-comparator ratios. A separate measurement can compare absolute peak bytes at `6a97a77d` and each applicable best revision on CPUs outside 4–5.

## Evidence

The paths below are relative to `~/.cache/nts-scratch/1445/`. The count
index identifies each retained raw bracket or core row, with its path
and checksum. The control index contains the full-diff SHA-256 and the
output of `git diff --name-only` for each detached measurement control.

| File | SHA-256 |
| --- | --- |
| `flags.tsv` | `c31e6a24037d1efe87b935b8b183ada344ee6c0738ae06946d5ede0e1d291789` |
| `population.tsv` | `53706476fbb22e6e70db284637d7acf522b6ec5cc23fbb043a0b76419edefafb` |
| `workload-trees.tsv` | `62f1227b8228cf62d0c09519ce6581531284dd1881b804a50198e4ac395a89bd` |
| `nightly-load.json` | `9df61c048696f5f24fd55a7a23317a22bb4f325ade285b5f163428c76ba02a65` |
| `count-bands.json` | `e75662156c0d76499b5b57792ca2af7d03def5b70e6a8e862040d4611ea1a3bc` |
| `overlap-verdict.tsv` | `a23317f9fc4eac8bac392126747ca1c6b8c644d5aa2c8d39ec49c477ae483023` |
| `overlap-bigint.tsv` | `e50a9a97e232c1e69054a30e541e4f5a11bc147f783d02a5801bec5db6ad5fce` |
| `control-evidence.tsv` | `dbeea687446328061b2848f87436117abab0c38d0173e9ad088f98f01e981c60` |
| `count-evidence.tsv` | `72975d255156000af0e411c5830db6e538b1bb773f0f26b74c0bbb6ca93cba9d` |
| `later-core-comparisons.tsv` | `d9aa87c37223edfa2c3ff8374ec8d54754ab8447a10d726076595eb9451758ff` |
| `native-stack-boundary.tsv` | `5b47a7c00d87facdf3936baf9124065aa89c7a2f9785a1997ec95cb801e3e5e7` |
| `native-stack-history.txt` | `7f6c5da02b8b562ab5b2eb7ad2f93694e170c1915597008ada1dbdc0fa4d5b3b` |
| `core-counts/3b2968db39da/manifest.json` | `38cdde5026824d34e550c7fcfc6eaca64f9921b00c7fd6d067d4a72cc4640b58` |
| `core-counts/e9f11566bf88/manifest.json` | `d6ddf5f3794ce7623fb29c2c46f5a45011ed9f3f1bd4bb0056402164c9d9aa33` |
| `accepted-native-e9f11566bf88.json` | `c69348a61eda571e9c4dbfaab9b9671a154838d3417e8567f5ff16aa85406937` |
| `fded-json-serialize-oracle.json` | `9c9a4f28bef249e466660beccfa3bc2a38daf67894c6c3f4ffc4fbd4978d2787` |
| `312ea438-strings-oracle.json` | `3ef50d902900411bf19bd40751077197949e311a0af214cfddcbcd57d20bf68e` |
| `sitting-evidence.tsv` | `3c7b2089d5851ff135da599345963c0eb046686213a6ea4532351962c54a89f2` |
| `str-search-defaults-identity-bridge.json` | `922df1c32a18f3d7345c485721070547839cd0b3b8db07cf18325d1ed4ac210f` |
| `array-class-evidence.sha256` | `c077070e8ef9df922bfd876492618722e4459664cf2f6f6e80f039daf29a93ce` |
| `array-boundary.tsv` | `6ac0d77bea053c26a7985b5b73a6e294631beae5ac444137ede0f75e75971053` |
| `open-nightly-load-issues.json` | `5b1bc33eaf1f26638f3bd94bb72b1fd08fea637472091456559bc7c7b1a0793d` |
