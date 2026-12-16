# December 16 awfy-richards JVM timing

The verdict for [#1624](https://github.com/AkisArou/nts/issues/1624) is
**measurement conditions**. The December 16 nightly reported a 1.344×
JVM time increase. The locked replay's target was 1.213–1.268× slower than
the two best arms, within the spread allowance for each comparison. The
best binary varied by as much as 1.336× across its own invocations, and
the two revisions emitted byte-identical Richards code and used
byte-identical runtime classes along its call paths.

## Timing decision

The [December 14 best](../../results/benchmarks/runs/2026-12-14-ab4736a5985a-009906f1ad894fb0b334e53115aafd18.json)
measured `ab4736a5985a`. The [December 16 nightly](../../results/benchmarks/runs/2026-12-16-e9f11566bf88-de85570cec564b979c3e54035491f17a.json)
measured `e9f11566bf88`. Its target/best JVM ratio crossed the backend
allowance and all four comparator allowances. C and LLVM time factors
were 1.034× and 1.069×. The archived best row's one-minute load fell
from 17.90 to 10.91, while the target row's rose from 61.14 to 187.26.
The target session header records a five-minute load of 50.56 at
startup. The row remained eligible for own-best because its reserved
core check passed.

One unpublished sitting ran best → target → best on CPU 4 under one
`with-lock.sh --wait --key bench-session` acquisition, with CPU 5 idle
by the benchmark check. Each arm used its exact clean source revision
and a plain release build from the same pool tree. The three sealed runs
agree on the workload, machine, harness, toolchain and comparator
provenance. Corretto 21.0.5 ran each JVM arm. Every column verified
checksum `3ff0000000000000`. The Bun AOT and ScriptC executable hashes
also agree across arms.

The backend allowance is the greater of 1.05× and the product of the
two JVM spreads. For comparator ratios, the allowance also includes
both comparator spreads. Each ratio compares JVM time with the
comparator from the same arm.

| Comparison | Best JVM (ms) | Target JVM (ms) | Target/best | Backend allowance | JVM/comparator change | Decision |
| --- | ---: | ---: | ---: | ---: | ---: | --- |
| Archived nightlies | 1.328 | 1.785 | 1.344× | 1.090× | 1.265–1.288× | Crosses backend and all four comparator allowances |
| Sitting, first best arm | 1.431 | 1.814 | 1.268× | 1.294× | 1.184–1.240× | Within both allowances for all four comparators |
| Sitting, second best arm | 1.496 | 1.814 | 1.213× | 1.441× | 1.212–1.244× | Within both allowances for all four comparators |

Within the sitting, C was 0.980–0.993× and LLVM was 1.002–1.019×
the corresponding best-arm time. The Java reference was 0.391–0.402 ms
across the three arms. JVM spreads within the best, target and repeated
best arms were 1.199×, 1.079× and 1.336×.

One-minute load moved from 28.07 to 19.67, 18.59 to 29.06, and 29.67
to 36.57 across the three sitting arms. The quiet-CPU wait in
`with-lock.sh` checks CPUs 4–5 and leaves whole-machine load
unbounded. This sitting also ran under load. It establishes the
observed timing spread under those conditions and provides no
controlled estimate of the effect of host load alone. [#1628 tracks
qualification of loaded nightly rows](https://github.com/AkisArou/nts/issues/1628).

## JVM code identity

All 32 non-JAR files in each JVM build match byte for byte, including
the benchmark driver, scheduler, `Packet` and `TaskControlBlock`.
The driver calls `Program`'s module initializer directly, then times
`Program.work` through `Bench.measure`. The runtime JAR differs in
four entries only, `Check.class`, `NtsDataView.class`, `NtsEnv.class`
and `NtsMain.class`, all under `nts/rt/`.

The method-level audit starts at all 148 driver and generated methods.
Its 13 direct runtime roots are the initializers of `NtsRuntime` and
`NtsValue`, `NtsRuntime`'s `arrayFill`, `arrayFillRef`,
`assertionFailed`, `bounds`, `refused`, `toInt32`, `uncaught`
and `unreachable`, and `NtsValue`'s `ofObject`, `strictEq` and
`unprintable`. Following bytecode calls, type and member references
and runtime initializers reaches 46 runtime members, including the cold
diagnostic paths, with zero unresolved runtime method targets and zero
references to the four changed classes. The audit output lists all 46
members. Class-level `jdeps` includes `NtsEnv` and `NtsDataView`
through other methods of the generic runtime classes. Those methods
are outside the method-level closure. The inspected executable path
therefore supplies no code boundary for first-parent timing bisection.

## Retained evidence

Paths in the table are relative to
`~/.cache/nts-scratch/1624/sittings/richards-best-target-best/`. The
manifest also seals each arm's rendered report, log, disassembly inputs
and provenance, including its HEAD, binary SHA-256 and committed source
digest checked by the benchmark runner.

| Path | SHA-256 |
| --- | --- |
| `best-1/2026-12-16-ab4736a5985a-7db5bba9c51e4abf8a1432e10d58e1b9-sitting.json` | `de779fe07249802b86f5597fe3a439c7c614ba367a4d4b44510cc6137169d90b` |
| `target/2026-12-16-e9f11566bf88-6750466ec1054d17a3c23abc1a8711de-sitting.json` | `f2191650f3edd569323b10d94a5d1923498105b00070e9f9fb85c9c7a86bf2b2` |
| `best-2/2026-12-16-ab4736a5985a-a33761938a6e4d8a9cba29c270262074-sitting.json` | `0aace8918095caf97977b259b0b13b2020c35267e83efc6ac449123cd808577a` |
| `comparison.json` | `8028d5a9bb607d94b9b2950b35f9d34741a71f7d9edf26abcb82d48c73e2022b` |
| `best-1-jvm.sha256`, `best-2-jvm.sha256` | `2a5c85b56168f8cb5869d9a0f9ef5fd1a8b31df3633e2155e793debee34ad1fa` |
| `target-jvm.sha256` | `2b8ab54446e9243df8d81cf8b7636be524d3699ccac36df58024da2ea9220261` |
| `runtime-jar-diff.tsv` | `25f415bcadd59c4411f2703a52bd0e533fcf8858d00ad3f9a12825e89be88eb5` |
| `runtime-method-audit.py` | `62275de5cd21cf4a160d93637705d348fbd41cae31649f84bd2f0867c8bf5c67` |
| `runtime-method-audit.txt` | `755c248e26d131242c87f9304ca3de342f08674b0ede62e42fae62fc30e34909` |
| `SHA256SUMS` | `f3fcbad962ddbab36f7f0e110e601cd9ee0d76162e763c9379d23993e901a493` |

The archived report copy is
`~/.cache/nts-scratch/coordinator/full-20261216.md`,
SHA-256 `637fbe2ecd35eaba79d65387bfcf446083a0460a90319d4184705d5893e66d25`.
