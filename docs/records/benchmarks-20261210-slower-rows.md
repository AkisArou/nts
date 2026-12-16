# December 10 benchmark flags for closure merge and uniform callback arguments

The December 10 nightly ran compiler `797b0cffee08c7a824995a8866e688f3e01e69b1`. Its report, `results/benchmarks/full.md`, landed at `f8cbf2f39f64`. The investigation covers all 14 flagged comparator cells for `closure-merge` on C, LLVM and JVM and `uniform-callback-arguments` on C and LLVM. The scope follows the existing assignment of the JVM callback cell to #1445. [Decision table](benchmarks-20261210-slower-rows.tsv) [#1445](https://github.com/AkisArou/nts/issues/1445)

The published run recorded load of 13.67 / 29.49 / 48.90 at the start and 20.58 / 29.89 / 46.39 at the end on CPU 4. The 5-minute load across `closure-merge` was 24.64–24.92 and across `uniform-callback-arguments` was 37.92–40.23. The file `~/.cache/nts-scratch/coordinator/full-20261210.md` is byte-identical to the landed report and has SHA-256 `e3b5329fcd448773a14617be3f8ff2c4bb8b1fc10baaf95a1a4443721bc4dddf`. The December 6 investigation documents the load pattern. #1628 owns timing qualification for these nights. [December 6 investigation](1445-nightly-counts.md#nightly-measurement-conditions) [#1628](https://github.com/AkisArou/nts/issues/1628)

## Measurement

Each revision used its own release build of `nts-bench --count` through the `perf-count` admission key. The benchmarks counted net retired user-space instructions per operation on CPU 0. We divided the work bracket minus its warmed empty bracket by the number of work repetitions. The C and LLVM column allowance is one basis point, or 0.01%, from the 20-run cohort in `results/benchmarks/count-bands.json`. JVM retired instructions are sensitive to JIT tiering and are shown as observations. The same row's Node oracle and counted backends agreed on its checksum at each revision.

The historical match is per flagged comparator in the nightly report. For `closure-merge`, December 7 compiler `8a7ae08b7f7b` supplies the C and LLVM Bun AOT bests. November 18 compiler `1f1c6d675717` supplies the LLVM/node best and all four JVM bests. December 5 compiler `5b2864d6b990` supplies both native callback bests. Each historical row's workload identity matches the nightly record. All arms use seed 5. The main comparison is `5079fa7ba999`, where the callback fixture changes comments and IR assertions while retaining the same executable source.

## Instruction counts

Counts are instructions per operation. The decision TSV retains the individual comparator flags and their nightly backend time factors.

| Row and backend | Historical best | December 10 | Main at `5079fa7ba999` |
| --- | ---: | ---: | ---: |
| `closure-merge` C | 8,226.00 at `8a7ae08b7f7b` | 8,226.00 | 8,226.00 |
| `closure-merge` LLVM | 8,226.00 at `1f1c6d675717` | 8,226.00 | 8,226.00 |
| `closure-merge` LLVM | 8,225.88 at `8a7ae08b7f7b` | 8,226.00 | 8,226.00 |
| `closure-merge` JVM | 87,224.01 at `1f1c6d675717` | 73,806.01 | 72,471.49 |
| `uniform-callback-arguments` C | 29,749.93 at `5b2864d6b990` | 29,750.00 | 10,685.88 |
| `uniform-callback-arguments` LLVM | 31,794.00 at `5b2864d6b990` | 31,794.00 | 10,681.00 |

### Closure merge

The nightly and December 7 builds emitted identical specialized C and LLVM IR for this row. All three native comparisons are within 0.15 basis points of their historical bests. Main still counts about 8,226 instructions per operation on each native backend.

The published JVM backend time rose from 2,648.24 to 2,928.83 ns/op across all four comparators. JVM count repeats ranged from 62,357 to 87,224 at the November 18 best and from 72,357 to 73,807 at the nightly revision. The emitted program classes match byte for byte. The benchmark driver instruction listings and the executed `NtsRuntime.toInt32` body match. The two driver class files that differ contain the same code with shifted source line numbers. The successful best brackets warmed for 44 and 91 operations. The two completed nightly controls warmed for 1,381 and 1,477. The count arms warmed under different JIT regimes. The timing comparison needs its own warmup evidence.

The older runner's JVM-only repeat captured the JVM bracket and then failed its Node oracle count. The complete retry used the same compiler and included the successful Node checksum control. Both attempts remain in the evidence.

### Uniform callback arguments

The nightly's backend times were 1.21340× and 1.09925× the December 5 best, respectively. Their native counts moved by about +0.024 and +0.0003 basis points. The focused count agrees with the exact nightly core result. The retained C executables place `work` at `0x9680` at the December 5 best and `0x99a0` at the nightly revision, moving its entry from 0 to 32 bytes modulo 64. Flat retired instruction counts leave code-layout effects on elapsed time possible. Load is another candidate.

The owner accepted the later C increase from around 29,750 to 31,783 instructions per operation when `d5eb116541` changed the erased `NtsValue` payload to a single 64-bit field. Both the December 5 best and the December 10 compiler precede that change in the first-parent history. [#1402 owner decision](https://github.com/AkisArou/nts/issues/1402#issuecomment-7546238095)

The current main counts are 10,685.88 on C and 10,681.00 on LLVM, 64.08% and 66.41% below the historical best counts, respectively. The emitted C now allocates the input array with `nts_desc_double` and passes the loaded numbers directly to the typed callback entries. The nightly used `__nts_desc_NtsValue` storage and called the erased entries. [#1504 implementation](https://github.com/AkisArou/nts/commit/5079fa7ba9991e8abe3d3962f3009e5737dcdcad)

The first nightly invocation got a nonpositive net instruction count on the extra JVM callback lane. A fresh invocation completed and reproduced both in-scope native counts. The decision table uses the completed invocation for those cells.

## Sealed paired timings

The stock runner timed the nightly between two copies of each own-best arm under the `bench-session` lock on CPU 4. Each arm ran its exact release `nts-bench`, which emitted these workloads using its linked compiler crates. Each arm’s receipt pins `nts-bench`, `nts` and both dep-info files by SHA-256. The table gives the five-process minimum and maximum in ns/op, with medians in parentheses where the seal retains the individual process results. Each process takes its best of five timed trials. The nts backend cells retain the minimum and spread. The raw seals preserve comparator versions, checksums and row load samples. All nine seals passed the stock CPU 5 qualification. The table gives that sibling's observed user and nice tick changes.

A flag reproduced when both the backend-time factor and the within-arm comparator-ratio factor exceeded their allowances against both best arms. The backend allowance is the greater of 1.05 and the product of the two backend spreads. The ratio allowance is the greater of 1.05 and the product of all four backend and comparator spreads. Spreads are max/min.

### Uniform callback arguments, December 5 best

| Observation | Best before | Nightly | Best after |
| --- | --- | --- | --- |
| Before load | 83.50 / 46.87 / 46.04 | 89.83 / 59.58 / 50.71 | 56.15 / 55.83 / 50.00 |
| After load | 96.56 / 59.24 / 50.45 | 58.77 / 56.33 / 50.13 | 35.18 / 50.52 / 48.46 |
| CPU 5 user / nice ticks | 14 / 0 | 2 / 0 | 0 / 0 |

| Time (ns/op) | Best before | Nightly | Best after |
| --- | --- | --- | --- |
| nts C | 827.82–829.36 | 922.17–928.44 | 818.67–831.66 |
| nts LLVM | 931.08–941.56 | 927.97–934.19 | 907.09–911.83 |
| nts JVM | 4,445.55–4,691.80 | 4,022.29–4,114.48 | 3,220.10–3,323.82 |
| node | 6,220.73–6,701.88 (6,267.83) | 6,236.68–6,310.61 (6,294.14) | 5,940.25–6,162.59 (6,094.09) |
| Bun JIT | 1,387.98–1,403.33 (1,394.71) | 1,375.19–1,384.54 (1,377.87) | 1,334.55–1,341.20 (1,337.91) |
| Bun AOT | 1,228.24–1,249.85 (1,230.40) | 1,213.68–1,228.04 (1,225.07) | 1,155.38–1,190.46 (1,177.31) |
| ScriptC | 31,437.10–31,953.27 (31,573.83) | 31,035.41–31,696.90 (31,354.04) | 30,206.51–31,334.79 (30,464.82) |

The sealed C executables place `work` at `0x9680` / `0x99a0` / `0x9680`, or 0 / 32 / 0 bytes modulo 64 in A1–B–A2 order.

### Closure merge, December 7 best

| Observation | Best before | Nightly | Best after |
| --- | --- | --- | --- |
| Before load | 36.35 / 50.27 / 48.40 | 27.40 / 44.62 / 46.56 | 26.09 / 41.13 / 45.23 |
| After load | 26.92 / 45.11 / 46.73 | 27.23 / 41.60 / 45.40 | 19.98 / 37.15 / 43.65 |
| CPU 5 user / nice ticks | 1 / 0 | 3 / 0 | 0 / 0 |

| Time (ns/op) | Best before | Nightly | Best after |
| --- | --- | --- | --- |
| nts C | 494.85–499.98 | 499.83–507.60 | 509.31–516.46 |
| nts LLVM | 491.02–497.66 | 509.07–510.40 | 489.08–494.79 |
| nts JVM | 2,795.31–2,864.58 | 2,878.66–2,954.93 | 2,806.93–2,834.20 |
| node | 22,215.81–22,620.72 (22,489.70) | 21,973.90–22,537.44 (22,051.38) | 21,306.11–21,718.76 (21,676.64) |
| Bun JIT | 4,676.82–4,804.98 (4,777.00) | 4,776.65–4,905.03 (4,782.52) | 4,543.13–4,600.16 (4,589.39) |
| Bun AOT | 2,673.16–2,686.48 (2,684.03) | 2,762.54–2,772.84 (2,768.82) | 2,576.94–2,730.24 (2,674.52) |
| ScriptC | 18,429.40–18,847.33 (18,615.66) | 18,290.36–18,939.88 (18,806.25) | 18,504.18–18,794.09 (18,522.47) |

### Closure merge, November 18 best

The November arms used the sitting port of `1f1c6d675717` retained at `refs/cited/17138426e26cec00a453628bea24bace5c9d59e8`. The stock-versus-port control verified the specialized LLVM IR, JVM program and driver classes, runtime jar and workload checksums before timing. The port’s JVM instruction-count calibration did not yield a positive net count. Direct runs of the two byte-identical JVM drivers confirmed the checksum.

| Observation | Best before | Nightly | Best after |
| --- | --- | --- | --- |
| Before load | 19.80 / 32.95 / 41.66 | 33.81 / 33.84 / 41.29 | 60.21 / 42.32 / 43.49 |
| After load | 32.75 / 33.64 / 41.27 | 56.73 / 40.73 / 43.00 | 78.64 / 52.21 / 46.84 |
| CPU 5 user / nice ticks | 0 / 0 | 0 / 0 | 0 / 0 |

| Time (ns/op) | Best before | Nightly | Best after |
| --- | --- | --- | --- |
| nts C | 501.87–505.66 | 512.07–517.49 | 519.25–590.11 |
| nts LLVM | 497.09–502.01 | 516.22–522.57 | 516.05–519.67 |
| nts JVM | 2,875.33–2,937.73 | 2,949.44–3,240.10 | 3,019.82–3,137.69 |
| node | 22,946.56–25,137.71 (23,291.82) | 22,900.55–43,124.43 (35,683.67) | 23,303.84–27,949.58 (24,041.13) |
| Bun JIT | 4,851.80–5,055.97 (4,947.14) | 5,303.08–9,293.52 (7,539.54) | 4,889.27–5,130.49 (4,982.30) |
| Bun AOT | 2,749.37–2,815.14 (2,779.22) | 2,782.54–2,884.44 (2,815.85) | 2,797.04–2,970.66 (2,830.65) |
| ScriptC | 19,135.56–19,291.88 (19,243.70) | 19,270.29–19,410.96 (19,286.84) | 19,230.42–19,356.23 (19,306.15) |

### Cell decisions

| Set | Backend | Comparator | A1 time / allowance | A1 ratio / allowance | A2 time / allowance | A2 ratio / allowance | Timing verdict |
| --- | --- | --- | --- | --- | --- | --- | --- |
| closure-dec07 | C | Bun AOT | 1.01006 / 1.05000 | 0.97738 / 1.05000 | 0.98139 / 1.05000 | 0.91546 / 1.09514 | not reproduced under paired timing |
| closure-nov18 | LLVM | node | 1.03850 / 1.05000 | 1.04059 / 2.10897 | 1.00033 / 1.05000 | 1.01795 / 2.30228 | not reproduced under paired timing |
| closure-dec07 | LLVM | Bun AOT | 1.03676 / 1.05000 | 1.00322 / 1.05000 | 1.04088 / 1.05000 | 0.97095 / 1.07866 | not reproduced under paired timing |
| closure-nov18 | JVM | node | 1.02578 / 1.12239 | 1.02784 / 2.31541 | 0.97669 / 1.14142 | 0.99389 / 2.57794 | open (warmup not comparable) |
| closure-nov18 | JVM | Bun JIT | 1.02578 / 1.12239 | 0.93848 / 2.04973 | 0.97669 / 1.14142 | 0.90048 / 2.09901 | open (warmup not comparable) |
| closure-nov18 | JVM | Bun AOT | 1.02578 / 1.12239 | 1.01355 / 1.19132 | 0.97669 / 1.14142 | 0.98178 / 1.25667 | open (warmup not comparable) |
| closure-nov18 | JVM | ScriptC | 1.02578 / 1.12239 | 1.01860 / 1.13982 | 0.97669 / 1.14142 | 0.97467 / 1.15728 | open (warmup not comparable) |
| callback-dec05 | C | node | 1.11397 / 1.05000 | 1.11113 / 1.09957 | 1.12642 / 1.05000 | 1.07288 / 1.07363 | not reproduced under paired timing |
| callback-dec05 | C | Bun JIT | 1.11397 / 1.05000 | 1.12434 / 1.05000 | 1.12642 / 1.05000 | 1.09313 / 1.05000 | reproduced |
| callback-dec05 | C | Bun AOT | 1.11397 / 1.05000 | 1.12734 / 1.05000 | 1.12642 / 1.05000 | 1.07231 / 1.06629 | reproduced |
| callback-dec05 | C | ScriptC | 1.11397 / 1.05000 | 1.12839 / 1.05000 | 1.12642 / 1.05000 | 1.09633 / 1.08359 | reproduced |
| callback-dec05 | LLVM | node | 0.99666 / 1.05000 | 0.99412 / 1.10977 | 1.02302 / 1.05000 | 0.97440 / 1.06228 | not reproduced under paired timing |
| callback-dec05 | LLVM | Bun AOT | 0.99666 / 1.05000 | 1.00862 / 1.05000 | 1.02302 / 1.05000 | 0.97388 / 1.05502 | not reproduced under paired timing |
| callback-dec05 | LLVM | ScriptC | 0.99666 / 1.05000 | 1.00956 / 1.05680 | 1.02302 / 1.05000 | 0.99570 / 1.07213 | not reproduced under paired timing |

The sealed C callback loss reproduced against Bun JIT, Bun AOT and ScriptC. Code layout remains the candidate mechanism under #1641. The native counts stayed inside their historical bands. #1628 owns load qualification for the archived flags. [#1641](https://github.com/AkisArou/nts/issues/1641) [#1628](https://github.com/AkisArou/nts/issues/1628)

The C callback backend rose 11.40% and 12.64% against the two best arms. Its second node ratio factor was 1.07288 against an allowance of 1.07363.

### Iteration-length replay

Each replay is an observation control. The decision table labels its availability and caveats. An initial native rebuild with post-loop output changed the compiler's timed-loop instruction listing. The accepted native replay used the original executable and read its volatile accumulator at a hardware breakpoint after the last clock read. GDB stopped at entry before the warmup to install that breakpoint and verified the inferior's CPU 4 affinity. The stock and replay native source and instruction listings are identical. The JVM replay used the arm's driver, program classes and compiler flags, with warmup and settle counters in untimed loops and length output after timing. Its source diffs, stock and replay instruction listings, and the per-process observations are in the replay receipts. The time check compares the replay minimum with the decision minimum in both directions using the 1.05 floor and the product of the two spreads. An excess means the replay perturbed timing and its lengths carry that caveat.

| Control set | Arm | Backend | Warmup ops | Settle ops | Probe / ops per trial × trials | Replay factor / allowance | Check |
| --- | --- | --- | --- | --- | --- | --- | --- |
| callback-dec05 | A1 | C | 1 | 0 | 1 / 14,457–92,764 × 5 | 1.0100 / 1.0500 | CPU 5 activity |
| callback-dec05 | A1 | LLVM | 1 | 0 | 1 / 7,678–91,491 × 5 | 1.0027 / 1.0500 | within allowance |
| callback-dec05 | A1 | JVM | 20,001 | 43,416–172,275 | 1 / 14,947–27,700 × 5 | 0.9900 / 1.1228 | within allowance |
| callback-dec05 | A2 | C | 1 | 0 | 1 / 75,357–101,936 × 5 | 1.0322 / 1.0500 | CPU 5 activity |
| callback-dec05 | A2 | LLVM | 1 | 0 | 1 / 76,103–94,876 × 5 | 1.0420 / 1.0500 | within allowance |
| callback-dec05 | A2 | JVM | 20,001 | 43,051–178,269 | 1 / 14,997–28,901 × 5 | 1.3099 / 1.0889 | timing perturbed, CPU 5 activity |
| callback-dec05 | B | C | 1 | 0 | 1 / 15,552–105,820 × 5 | 1.0091 / 1.0500 | within allowance |
| callback-dec05 | B | LLVM | 1 | 0 | 1 / 75,131–95,693 × 5 | 1.0118 / 1.0500 | within allowance |
| callback-dec05 | B | JVM | 20,001 | 43,655–169,787 | 1 / 14,446–26,378 × 5 | 1.0482 / 1.0811 | within allowance |
| closure-dec07 | A1 | C | 1 | 0 | 1 / 44,802–62,735 × 5 | 1.0318 / 1.0500 | within allowance |
| closure-dec07 | A1 | LLVM | 1 | 0 | 1 / 26,427–80,971 × 5 | 1.0367 / 1.0500 | within allowance |
| closure-dec07 | A1 | JVM | 20,001 | 60,091–194,516 | 1 / 18,957–33,134 × 5 | 1.0611 / 1.0500 | timing perturbed, CPU 5 activity |
| closure-dec07 | A2 | C | 1 | 0 | 1 / 21,240–45,004 × 5 | 1.0029 / 1.0500 | within allowance |
| closure-dec07 | A2 | LLVM | 1 | 0 | 1 / 44,365–73,046 × 5 | 1.0553 / 1.0500 | timing perturbed |
| closure-dec07 | A2 | JVM | 20,001 | 195,608–196,605 | 1 / 21,390–23,419 × 5 | 1.0544 / 1.0500 | timing perturbed |
| closure-dec07 | B | C | 1 | 0 | 1 / 44,563–139,082 × 5 | 1.0261 / 1.0500 | within allowance |
| closure-dec07 | B | LLVM | 1 | 0 | 1 / 43,610–44,903 × 5 | 1.0151 / 1.0500 | within allowance |
| closure-dec07 | B | JVM | 20,001 | 183,567–196,387 | 1 / 19,634–25,354 × 5 | 1.0410 / 1.0500 | CPU 5 activity |
| closure-nov18 | A1 | C | 1 | 0 | 1 / 43,478–46,360 × 5 | 1.0291 / 1.0500 | within allowance |
| closure-nov18 | A1 | LLVM | 1 | 0 | 1 / 43,591–57,836 × 5 | 1.0445 / 1.0500 | within allowance |
| closure-nov18 | A1 | JVM | 20,001 | 59,194–235,315 | 1 / 21,177–33,557 × 5 | 1.0356 / 1.3422 | within allowance |
| closure-nov18 | A2 | C | 1 | 0 | 1 / 44,052–122,399 × 5 | 0.9897 / 1.1515 | CPU 5 activity |
| closure-nov18 | A2 | LLVM | 1 | 0 | 1 / 44,130–45,829 × 5 | 0.9950 / 1.0500 | CPU 5 activity |
| closure-nov18 | A2 | JVM | 20,001 | 194,195–197,380 | 1 / 20,942–22,568 × 5 | 0.9808 / 1.0529 | within allowance |
| closure-nov18 | B | C | 1 | 0 | 1 / 42,517–66,401 × 5 | 0.9969 / 1.0500 | within allowance |
| closure-nov18 | B | LLVM | 1 | 0 | 1 / 42,973–134,048 × 5 | 0.9903 / 1.0500 | within allowance |
| closure-nov18 | B | JVM | 20,001 | 194,337–196,862 | 1 / 18,946–24,545 × 5 | 1.0074 / 1.1200 | within allowance |

The in-scope JVM replays each completed 20,001 initial warmup operations, including the checksum. Settling ranged over 59,194–235,315 / 194,337–196,862 / 194,195–197,380 operations in A1–B–A2 order, and calibrated trials ran 21,177–33,557 / 18,946–24,545 / 20,942–22,568 operations. Two A1 launches settled after fewer than 61,000 operations, while every nightly and A2 launch took more than 194,000. The four JVM timing flags stay open because the controls leave comparable warmup across both best arms unestablished.

4 replay controls exceeded the timing allowance. Their lengths are observations of the perturbed replays.

### Provisional observations

The earlier scratch driver retained 546 samples, arm setups, summaries and a hash index. It timed seven processes and selected their median. The stock decision runner selects the minimum of five. The scratch driver emitted iteration lengths only for JVM, where its separate timer warmed 60,000 operations and measured 150,000 operations in each process. The C callback/node result on these same scratch launches depends on the summary statistic.

| Scratch statistic | Best arm | Backend factor / allowance | C-to-node factor / allowance |
| --- | --- | --- | --- |
| first-five minimum | A1 | 1.08963 / 1.05000 | 1.09880 / 1.09456 |
| first-five minimum | A2 | 1.10410 / 1.05000 | 1.09589 / 1.06983 |
| seven-process median | A1 | 1.09205 / 1.05000 | 1.09653 / 1.10024 |
| seven-process median | A2 | 1.10727 / 1.05000 | 1.10258 / 1.07408 |

The separate alignment control requested 64-byte alignment for both `work` entries. The C entries moved from `0x9680` to `0x96c0` at the best and from `0x99a0` to `0x99c0` at the nightly. The relative instruction listings matched. The seven-process medians were 773.08 / 859.28 / 776.64 ns/op at stock addresses and 775.95 / 772.89 / 775.71 ns/op with matched alignment. This observation is provisional. The sealed decision sittings used stock layout. [#1641](https://github.com/AkisArou/nts/issues/1641)

## Evidence

Raw counts, instrument output, provenance, emitted-code controls and their individual SHA-256 digests are indexed by `~/.cache/nts-scratch/1537/evidence.sha256`. The index's SHA-256 is `769242505743fab9728f1ca2358edbe2a6a51adbc0f2d8dcfb3e499e7d00c284`. Raw instruction brackets are under `counts/<arm>/build/count/`, and the normalized counts and checksums are in `normalized-counts.tsv` in the same kept scratch directory.

Sealed JSON, rendered reports, release binaries and November port checks are indexed in `~/.cache/nts-scratch/1537/sealed/official.sha256` (SHA-256 `d0a205d35cc09e582dc4fe4205ac2a175c0b08dbe2dd926ece7c5411a08b7c56`).

Independent replay control, source diffs and instruction listings are indexed in `~/.cache/nts-scratch/1537/sealed/observations.sha256` (SHA-256 `b465e7d34ed5edd3dc4152dab1eb1b5456da4a20429e13c07a484068ec334ac0`).

Provisional scratch timing and alignment samples are indexed in `~/.cache/nts-scratch/1537/timing/evidence.sha256` (SHA-256 `03cabef0860a8d49cd88208493f1a9cdeacbe969d3ae6d005a57ac19c0b5c89a`).

Scratch statistic sensitivity results are indexed in `~/.cache/nts-scratch/1537/review-round2/evidence.sha256` (SHA-256 `e886daa6a55aa3e119ca0e7cf9950b1054b2f11b82e48811f71152f904ab7da1`).

Historical count warmups and executable symbols are indexed in `~/.cache/nts-scratch/1537/review/timing-controls.sha256` (SHA-256 `04c895ddcb5c5f14ff58b9a1ca883576bea6965d93f0c18988d2f652c7bdfc77`).

The sealed arm directories are under `~/.cache/nts-scratch/1537/`. Each holds its run JSON and `full.md`. The sibling `.receipt` binds both compiler binaries by SHA-256.

| Arm directory | Sealed JSON SHA-256 | full.md SHA-256 |
| --- | --- | --- |
| sittings/stock-closure-dec07-A1 | `612eea62641ff6e5b27c6bfe650a9b16dd054ce598500d313379426a1bf124e5` | `d03c0331b2c996b4ae44453b660cee6561b39384c149663f6b406dd6f1108ec0` |
| sittings/stock-closure-dec07-B | `5b7bb05ea8a367cb650b784bd00abe909b7c0d78bef0fe0ffab2859c34d7512a` | `cd96efcf69017f8c048f8b746e39db787930f5d17b2bb19aaafc9876c347419c` |
| sittings/stock-closure-dec07-A2 | `5c62267e4e7a4c1b86821e8423b22fa9288fe0b0ed1969faba08ee6fea21d2f0` | `4719fa41fa6b06f8c957aa335f64710d2cf0365d0a339bbae9d5ffaa619b95f0` |
| sittings/stock-closure-nov18-A1 | `655c2ea5f4542996eba95ac3bdc3fdb39a27e2fd89586c288e0a2f3b79c70f55` | `9dcb5a14bd6bb2fa025652cd5b2fc57070f57c15631b6ca0a577dbd151e2edbe` |
| sittings/stock-closure-nov18-B | `172c9ae977c32996df248ab840c687e8ec100c2bff249a536475e179fa5b7ee4` | `7d577b878412d523aa6d027fcc53128caf43da404e1640fe713621007f2b56df` |
| sittings/stock-closure-nov18-A2 | `955c4a53d02718fe4b36b53660705210f6c7499bf47da422fe3627865cba0b38` | `aee8eb419755c4eb0a8d25ea5557bc1fd7f0e7288bff9c92453d60ce941e3bda` |
| sittings/stock-callback-dec05-A1 | `5ac8cd21fc70507b3508057cb608179f0ad25ec1f23dc417f7c0838b510956d6` | `4a033fa26e6479cdd01b4cc607a3394d8001b8ce030a8a86829d8a459bf7d7da` |
| sittings/stock-callback-dec05-B | `3c30eef5c1e26c4c2f498528c71823095b1d9242c4aaf993f917eaefec8f4eb5` | `37e87a54e826f86407180eea1c627cf605a018e992df5e1e642947763ab3f9da` |
| sittings/stock-callback-dec05-A2 | `ac374eb6478552ca6821db6309d8a2707c6cf4d58f0fc82b9505d221812b6e56` | `5f97b97fa1ff246f5361dc54725d0acff1f7cc8426f08f6f5c7d93cc96d59069` |
