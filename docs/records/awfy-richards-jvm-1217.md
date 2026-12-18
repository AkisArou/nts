# December 17 awfy-richards JVM own-best flag

The December 17 JVM slowdown **did not recur in the locked replay**
for [#1667](https://github.com/AkisArou/nts/issues/1667). The
nightly JVM best-of-five time rose by a factor of 1.232×. The geometric
mean of the sitting's paired fresh-process ratios was 0.991×, with a
95% paired interval of 0.977–1.005×. The December 14 best's 1.328 ms
minimum remains unreproduced, leaving the cause of the nightly flag
unresolved.
[#1679 tracks qualification of JVM own-best baselines](https://github.com/AkisArou/nts/issues/1679).

## Archived comparison

The [December 14 best](../../results/benchmarks/runs/2026-12-14-ab4736a5985a-009906f1ad894fb0b334e53115aafd18.json)
at `ab4736a5985a` and the [December 17 run](../../results/benchmarks/runs/2026-12-17-59d398a8f055-e15b9cd79eac48aa9885be367f1aef8d.json)
at `59d398a8f055` use the same workload identity. Both JVM cells
verified checksum `3ff0000000000000`. The current own-best rule
multiplies the archived JVM's 1.026× invocation spread by the target's
1.049× to get its backend allowance of 1.076×. The backend time
rose from 1.328 ms to 1.637 ms, a factor of 1.232×.

| Comparator | JVM/comparator change | Allowance |
| --- | ---: | ---: |
| Node | 1.183× | 1.104× |
| Bun JIT | 1.189× | 1.140× |
| Bun AOT | 1.187× | 1.103× |
| ScriptC | 1.188× | 1.121× |

Against the December 14 cells, Richards C, LLVM and the Java reference
were 1.022×, 1.044× and 1.010× on December 17. Across the 121 other JVM
rows with the same workload identity, verified matching checksums and
eligible timings on both nights, the median time factor was 0.992×.
Twenty exceeded 1.05× and 23 fell below 0.95×.

| Archived run | Session one-minute load, start → end | Richards 1-, 5-, 15-minute load, before → after | Richards free memory, before → after |
| --- | --- | --- | --- |
| December 14 | 21.80 → 80.86 | 17.90 / 55.28 / 49.91 → 10.91 / 47.01 / 47.39 | 24.76 → 24.79 GB |
| December 17 | 13.53 → 40.33 | 19.73 / 26.55 / 34.55 → 21.87 / 25.69 / 33.66 | 20.52 → 16.96 GB |

Both rows passed the reserved-core check. CPU 4 was reserved for
measurement, with the harness's quiet check before the row. CPU 5
gained zero user and nice ticks during each row. Governor and frequency
readings are unavailable in both archives.

## JVM bytes and launch

Both archives identify Corretto 21.0.5.11.1 (OpenJDK 21.0.5+11-LTS).
The launch code in `jvm_case`, `run_driver`, the shared JVM toolchain
wrapper and the timed process driver agrees across the endpoints. Its
effective command is `java -XX:-UsePerfData -XX:+UseG1GC -Xms512m -Xmx512m
-cp <classes>:<classes>/nts-runtime.jar Case`, pinned to CPU 4. The
class directory comes first. The archives retain the JDK version and
the committed source identities used to reconstruct argv.

Both revisions use the same `Bench.java`. Each of five JVM processes
warms up for up to 20,000 calls or 300 ms, then keeps calling the
workload while checking cumulative JIT compilation time. Once 200 ms
of calls pass with the compilation time unchanged, settling is done.
An increase restarts that window. The cap is five seconds from the
start of warm-up.
One probe sets the repetitions to target 100 ms, bounded to
1–50,000,000 calls. The five timed batches share that count, and the
harness takes the minimum across batches and then across processes.
The archive records whether the chosen process reached the warm-up
cap. The calibrated iteration counts are unavailable for both nights.

Thirty-one of 32 non-JAR artifacts match between the retained #1624
best and the December 17 nightly. The archived December 17 row ran
from 06:31:32 to 06:32:42 UTC. Its retained `Program.class`, runtime
JAR and driver artifacts were written at 06:32:00 UTC. In
`nts/gen/Program.class`, the only instruction change after resolving
constant-pool operands is the generated `TaskControlBlock.runTask`
body. On the no-packet path the best loads `NtsValue.NULL_VALUE`, reads
`ref` and casts it to `Packet`. The target writes JVM null directly
with `aconst_null`. Both box the joined value for the erased callback.
The target also changes local slot numbers and branch offsets in this
method. The driver initializes the module and times `Program.work`
through `Bench.measure`.

Seven of 106 JAR entries differ under `nts/rt/`. They are
`Check.class`, `NtsArrayL.class`, `NtsDataView.class`, `NtsEnv.class`,
`NtsMain.class`, `NtsRuntime.class` and `NtsTemplate.class`. The
#1624 method-level traversal from all 148 generated and driver
methods found the same 13 direct runtime roots and 46 reachable
runtime methods at both revisions, with no unresolved runtime method
targets. Only `NtsRuntime.class` is referenced among the changed
entries. The resolved-instruction comparison shows no changes in
those 46 methods. The added `NtsRuntime.arrayConcat` overload for
`NtsTemplate` lies outside that closure.

## Source boundary

The first `runTask` instruction change is `d51f59aeaac5`, the first
commit in [#1373](https://github.com/AkisArou/nts/issues/1373)'s
evolving-local series. Its parent `6931942d3161` emits the same
Richards `Program.class` as the earlier standalone emits at
`ab4736a5985a`, `e9f11566bf88`, `edc85326e65c` and `d0919d0b85d5`.
`d51f59aeaac5` emits the same `Program.class` as the end of the series
at `2d76f5372056` and the nightly revision `59d398a8f055`. The
parent and child runtime JARs are byte-identical in this probe.

The probe used `emit-jvm --main --entry work,module#init` on the
unchanged Richards workload with clean release compilers. Its
normalized `runTask` instruction listings agree with the retained
`nts-bench` outputs at both benchmark endpoints. The whole-class
hashes used to locate the boundary come from the standalone emit.
At that boundary, the compiler gives the unannotated `message`
binding one nullable `Packet` storage type and coerces writes to it.
The `NO_WORK` assignment now lowers to `aconst_null` at the write.
The unchanged erased callback call still receives a boxed value.

## Paired sitting

One unpublished December 18 sitting held `with-lock.sh --wait --key
bench-session` across both A/B comparisons and the direct invocations.
A is `ab4736a5985a` and B is `59d398a8f055`. Both release benchmark
executables were built from their clean source commits and sealed with
their local Cargo dep-info. Each emitted JVM artifact set matched its
retained arm across all 32 generated files and 106 runtime JAR entries.

| Sealed arm | JVM time | JVM spread across five processes | Java reference | One-minute load, before → after |
| --- | ---: | ---: | ---: | --- |
| A1 | 1.508 ms | 1.041× | 0.389 ms | 9.87 → 10.81 |
| B1 | 1.547 ms | 1.117× | 0.388 ms | 14.18 → 16.77 |
| A2 | 1.589 ms | 1.156× | 0.393 ms | 16.48 → 17.10 |
| B2 | 1.480 ms | 1.074× | 0.398 ms | 17.01 → 16.40 |

The sealed B/A factors were 1.026× and 0.932×, within their 1.163×
and 1.241× backend allowances. All four arms passed the reserved-core
check. The same baseline clocked 1.328 ms in the December 14 archive
and 1.508 ms and 1.589 ms in this sitting.

Twenty further pairs started A and then B in that order, with fresh JVM
invocations and the same Java arguments and classpath order. The
geometric mean of the within-pair B/A ratios was **0.991×**. A
50,000-resample paired bootstrap gives a **95% interval of 0.977–1.005×**
for that geometric mean under the sitting's conditions and order.
Individual pairs ranged from 0.913× to 1.052×. All 40 invocations
returned checksum `3ff0000000000000` and settled before the warm-up
cap. A's slowest/fastest invocation factor was 1.136×. One-minute
load ranged from 15.03 to 16.41. CPU 5 accrued zero user or nice time
across the invocation windows. The CPU 4 governor reported `powersave`
and its frequency samples at the invocation boundaries ranged from
0.8 to 5.5 GHz.

The nightly 1.232× factor divides two best-of-five results from
different nights. The sitting's four sealed arms compare the same
kind of minimum for the JVM, with Bun JIT, Bun AOT and ScriptC marked
`NOT_RUN`. The replay collected timing data only. A's fastest direct
invocation was 1.503 ms. With the archived 1.328 ms best still
unreproduced, the timing and interval establish non-reproduction under
the sitting's conditions. An effect of the bytecode change on the
nightly statistic remains unresolved. The sitting yielded no
reproducibly slow endpoint for timing bisection. [#1624](awfy-richards-jvm-1624.md)
observed up to 1.336× spread across invocations of the same best binary,
and the sitting again found a wider spread for that binary than the
original 1.026× archive entry.

## Retained evidence

Class comparison paths are relative to
`~/.cache/nts-scratch/1667/class-comparison/`. The manifest also seals
the runtime disassemblies, method closure, archive digests and raw
class files.

| Path | SHA-256 |
| --- | --- |
| `SHA256SUMS` | `5822a95b31690627bc7ca901b7dfd85ab6a05abc1e606fd2c2066bb8badd9200` |
| `best/generated-jvm-bytecode.txt` | `4eaf4e470ba118ae31897c3a07b8481d7df1d50aec98d75b848b14dd1227f5c8` |
| `nightly/generated-jvm-bytecode.txt` | `7493ea4d09eff471a548dbf0a316489c9e9d057fa7fe6ed49ffdff8a9629793d` |
| `best/runtime-jvm-bytecode.txt` | `d725f21c761fbf9ffedb12d1d7a259278a9d8e1dd4644a8aaf97e243bebc3732` |
| `nightly/runtime-jvm-bytecode.txt` | `375f9c3942f0d20b2efbdf39877d96723293ff3339d1c228df2ffcd3923c0cae` |
| `generated-methods-normalized.diff` | `69252bbfe16cc5a420f1d9e08929959a39bb6b7d042fd4f86e8f6a0cdc6e662e` |
| `best-non-jar.sha256` | `b60050a63b5b8f986bbaccd0723cbf1b44e151dba529237f6f7ca93dd9988bed` |
| `nightly-non-jar.sha256` | `cee93f1bf024a0ac4ed32447bcbbad940cdad15a2f727bc24577eb8cdbdbf9ec` |
| `runtime-jar-diff.tsv` | `65044dda1ea5dbc33183dd37b75ff7197429d996f7d21e5ffd2f0538e2bf33ee` |
| `launch-inputs.diff` | `05591ec80f0e83a6a1127f0417112ecce0118bd8cd29dceeb96cbfe6c247ab8a` |
| `nightly-comparison.tsv` | `bb39b48abd8c1ecffe3c803e97a8394fa5d0cec2da71d4798d02b8548aad1dca` |

Sitting paths are relative to
`~/.cache/nts-scratch/1667/sittings/richards-jvm-paired/`. The sitting's
manifest also seals the invocation and verification scripts, JDK
identity, and unit log.

| Path | SHA-256 |
| --- | --- |
| `SHA256SUMS` | `2651b3e642ff2721aec73eb195f0ed627cd1f2be7436486674dfc607e47f24bd` |
| `paired-summary.tsv` | `bd90c401436dde48bdec72da8afac777407b33337f5d3e5be84d97eb660c17b2` |
| `invocations.jsonl` | `e9d84944fa8153ec26a3fd79e12998fb106b8757f878e567eb9d0dc2c3c7379b` |
| `verified-class-arms.txt` | `0dbadef2218777b54c9f6b1c9344fa97d027f5d9c5551284aacd81fbb8f7ab93` |
| `a-1/2026-12-18-ab4736a5985a-1dc9f564fa764b41bf9b2b9c843fa8a4-sitting.json` | `979edb4106bac40ebe6432ccec492455ae470e8478f9aa321d8b4cc68701f656` |
| `a-1/full.md` | `0edc67fb9950e2aa20ef118192f727fcdee877d71279a59392aa336867c2b810` |
| `b-1/2026-12-18-59d398a8f055-961903a90a6c411d9a6d7f5254b4f2a9-sitting.json` | `a0d72a7ee82f7826f35db31b581ed7f47dc1e43a422f5709954fc02c82ed2f57` |
| `b-1/full.md` | `9769f14b421165c894f637790aa3f13d471dd7823e3b108f61d78f312ac0ce7f` |
| `a-2/2026-12-18-ab4736a5985a-71297d67abcf4ee4bdc0e5cbfe0192c3-sitting.json` | `750c43ec5be5721997dcf1f4e9f843652f2260cfd2e9a721e1593c1eae7ae381` |
| `a-2/full.md` | `86c20d8c72cea729ff9b8dcc89879dbddb2d5b64a408c594fe75f79dc1e0c4bf` |
| `b-2/2026-12-18-59d398a8f055-191ffc706cb742439ca459391f96a2f6-sitting.json` | `bbcedb17f3c185ce2766cf7037d3e80a7b84000eda8b8a2a56ef3b01f059fb07` |
| `b-2/full.md` | `6b2585ba9c49c2e1c9850fa83d35ce45774f786cae52c1aa02f74d1df179a8c9` |

Source boundary paths are relative to
`~/.cache/nts-scratch/1667/source-boundary/`.

| Path | SHA-256 |
| --- | --- |
| `SHA256SUMS` | `01e0e21ab68a5498f3ee091c490e91bf469cdb7a8aefd06602d358ff743aca8b` |
| `runTask-source-boundary.txt` | `f80870eed0b23701dbec363d050f9dd9a6c5cba90534f6fb0fd7161853fc3f8b` |
| `6931942d3161/Program.javap` | `947bb3dadc319152c4664749d00f76c4401273aa08239c8c65af0bdfedbd0a34` |
| `d51f59aeaac5/Program.javap` | `e838cfad0346e6d6ed30c352ef3bc69fc979f1e1bfddf97b062df227370ddb47` |
| `typed-storage-source.diff` | `e76e4ee9cd2e90872779e75cc835a0a2bc68b9bea1a6063d7ac85407fc28edeb` |
