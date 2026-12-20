# December 17 str-append-loop C own-best flag

The C slowdown reproduced in the locked sitting and persisted at verified
`6ec08d586bad`. Compared with the two bracketing runs of the December 14
best, target C took **1.095×** as long and verified C took **1.161×** as
long. LLVM took 1.020× and 1.040×, respectively. Fixed-work profiling
found more front-end zero-delivery cycles per complete C call. A
branch-aligned relink of the same inputs closed the row-level cycle gap. [#1724 tracks the native alignment fix](https://github.com/AkisArou/nts/issues/1724).

The earliest retained timing flag is `e9f11566bf88` on December 16.
The retained timing boundary is the 106-commit first-parent interval
after the December 14 best `ab4736a5985a` through `e9f11566bf88`. The
layout control establishes a row-level effect on the December 17 target
and verified pins. The historical onset remains unresolved.

## Nightly flag

The archived [December 14 best](../../results/benchmarks/runs/2026-12-14-ab4736a5985a-009906f1ad894fb0b334e53115aafd18.json),
[December 16 run](../../results/benchmarks/runs/2026-12-16-e9f11566bf88-de85570cec564b979c3e54035491f17a.json)
and [December 17 run](../../results/benchmarks/runs/2026-12-17-59d398a8f055-e15b9cd79eac48aa9885be367f1aef8d.json)
share the same workload identity. All three C cells verified checksum
`41d913b379000000`. The nightly C backend was 1.172× its best on December 16
and 1.113× on December 17, above its allowances of 1.088× and 1.080×.
LLVM's corresponding time factors were 1.050× and 1.000×. On December 17
C's time was 0.338× Node's and 1.445× Bun AOT's. The December 14 row's
one-minute load rose from 23.46 to 143.11, compared with 39.69 to 46.30 on
December 16 and 11.78 to 10.72 on December 17. All three rows passed their
reserved-core check.

## Static onset check

The December 16 pin was built from its clean release sources with the
benchmark's normal C link recipe. The check compares the linked `work`
body with the December 14 best's retained executable.

| Site in specialized append body | December 14 best | December 16 earliest slow pin | 32-byte window |
| --- | --- | --- | --- |
| In-place compare and conditional backedge | `0x8a0a`–`0x8a12` | `0x8a8a`–`0x8a92` | Inside one at both pins |
| 4,096-iteration compare and exit branch | `0x88b4`–`0x88c0` | `0x8934`–`0x8940` | Crosses at both pins |

Both historical pins predate the verified RangeError length guard.
The December 16 emitted C is byte-identical to December 17's. Their
linked `work` instructions and addresses also match after normalizing
compiler-generated symbol names. The static check found identical
crossing behavior at best and on December 16, so it leaves the
historical onset unexplained.

## Instruction counts

`nts-bench --count` ran on CPU 16 on the three clean releases. Best is
`ab4736a5985a`, target is `59d398a8f055`, and verified is
`6ec08d586bad`. Counts are net user instructions per call, rounded to
the nearest instruction. The cohort header for all three runs gives the same
bands, from 20 `fib` runs at `681114285dcc` in the `nts-dev` profile
on CPU 0. One basis point is 0.01%. The harness checks each measured
column against the Node checksum. The verified driver sets a fixed hash key
in the counted child environment. The two older drivers leave it unset.

The target's roughly 0.106% increases on C and LLVM match the
[#1468](https://github.com/AkisArou/nts/issues/1468) accepted change.
The retained parent count at `26fb3de75799` is 326,101 C and 326,100
LLVM. The first-parent inline-storage change is `ae2a14846cb6`.
The original acceptance measured 326,449 C and 326,448 LLVM on its
branch proof at `87aff0fa36ea`. The emitted C at best and target uses
the same `nts_str_append` loop. The checksum loop switches from
`nts_unit` to `nts_inline_unit`, and the final release becomes
`nts_release_inline_string`. The accepted count cost is present on both
backends. The verified pin counts 2.329% fewer instructions than best on
C and 2.331% fewer on LLVM.

The target's C and LLVM counts also fell on `str-concat-pair` and
`str-template`. Both counts stayed within the band on `str-join` at
target and rose by 0.081% at verified. Host and JVM count movements are
informational. Java has no reference implementation for these four rows.

| Row | Column | Band (bp) | Best | Target | Verified | Target vs best | Verified vs best |
| --- | --- | ---: | ---: | ---: | ---: | --- | --- |
| str-append-loop | nts C | 1 | 326101 | 326445 | 318506 | +0.10549% higher | -2.32903% lower |
| str-append-loop | nts LLVM | 1 | 326100 | 326447 | 318500 | +0.10641% higher | -2.33057% lower |
| str-append-loop | nts JVM | 968 | 494707 | 492348 | 525559 | -0.47685% noise | +6.23642% noise |
| str-append-loop | C++ | 1 | 209946 | 209946 | 209944 | +0.00000% noise | -0.00095% noise |
| str-append-loop | Java | 868 | -- | -- | -- | Unavailable | Unavailable |
| str-append-loop | node | 25 | 1065970 | 1077544 | 1064777 | +1.08577% higher | -0.11192% noise |
| str-append-loop | Bun JIT | 206 | 3903885 | 3889497 | 4027834 | -0.36856% noise | +3.17502% higher |
| str-append-loop | Bun AOT | 43 | 221265 | 221037 | 221668 | -0.10304% noise | +0.18213% noise |
| str-append-loop | ScriptC | 1 | 1079423 | 1079423 | 1079409 | +0.00000% noise | -0.00130% noise |
| str-concat-pair | nts C | 1 | 69833 | 63689 | 63144 | -8.79813% lower | -9.57857% lower |
| str-concat-pair | nts LLVM | 1 | 68555 | 62411 | 63147 | -8.96215% lower | -7.88856% lower |
| str-concat-pair | nts JVM | 968 | 88918 | 88328 | 87369 | -0.66353% noise | -1.74205% noise |
| str-concat-pair | C++ | 1 | 63897 | 63896 | 63897 | -0.00157% noise | +0.00000% noise |
| str-concat-pair | Java | 868 | -- | -- | -- | Unavailable | Unavailable |
| str-concat-pair | node | 25 | 390327 | 623340 | 545281 | +59.69687% higher | +39.69851% higher |
| str-concat-pair | Bun JIT | 206 | 905490 | 937256 | 928012 | +3.50816% higher | +2.48727% higher |
| str-concat-pair | Bun AOT | 43 | 128649 | 128889 | 128605 | +0.18655% noise | -0.03420% noise |
| str-concat-pair | ScriptC | 1 | 260102 | 260102 | 260102 | +0.00000% noise | +0.00000% noise |
| str-join | nts C | 1 | 13567 | 13567 | 13578 | +0.00000% noise | +0.08108% higher |
| str-join | nts LLVM | 1 | 13566 | 13566 | 13577 | +0.00000% noise | +0.08109% higher |
| str-join | nts JVM | 968 | 48587 | 51385 | 59485 | +5.75874% noise | +22.42987% higher |
| str-join | C++ | 1 | 27875 | 27875 | 27875 | +0.00000% noise | +0.00000% noise |
| str-join | Java | 868 | -- | -- | -- | Unavailable | Unavailable |
| str-join | node | 25 | 117964 | 114639 | 101260 | -2.81866% lower | -14.16025% lower |
| str-join | Bun JIT | 206 | 204825 | 224422 | 202843 | +9.56768% higher | -0.96766% noise |
| str-join | Bun AOT | 43 | 23915 | 23915 | 23909 | +0.00000% noise | -0.02509% noise |
| str-join | ScriptC | 1 | 44817 | 44817 | 44817 | +0.00000% noise | +0.00000% noise |
| str-template | nts C | 1 | 136238 | 131724 | 131468 | -3.31332% lower | -3.50123% lower |
| str-template | nts LLVM | 1 | 134953 | 130439 | 130695 | -3.34487% lower | -3.15517% lower |
| str-template | nts JVM | 968 | 235131 | 180564 | 242532 | -23.20706% lower | +3.14761% noise |
| str-template | C++ | 1 | 144488 | 144488 | 144488 | +0.00000% noise | +0.00000% noise |
| str-template | Java | 868 | -- | -- | -- | Unavailable | Unavailable |
| str-template | node | 25 | 756962 | 523178 | 509845 | -30.88451% lower | -32.64589% lower |
| str-template | Bun JIT | 206 | 1063326 | 2933177 | 2087782 | +175.84927% higher | +96.34449% higher |
| str-template | Bun AOT | 43 | 254489 | 254559 | 254610 | +0.02751% noise | +0.04755% noise |
| str-template | ScriptC | 1 | 356516 | 356520 | 356520 | +0.00112% noise | +0.00112% noise |

## Locked timing sitting

One `bench-session` lock covered best, target, verified, best, in that
order. Each `nts-bench --sitting` used a full release build at its clean
source revision. C and LLVM verified the same checksum on all four arms.
The best repeats used byte-identical linked programs for each backend.

The table reports microseconds per call and within-sitting ratios. Best
normalization is to the geometric mean of the two best-pin times for each
column. The slower C best repeat was 1.082× the faster one. Verified C was
1.116× the slower repeat. LLVM's best repeats differed by 1.048×, and
verified LLVM was 1.016× the slower repeat.

| Column | Best 1 | Target | Verified | Best 2 | Target / best geometric mean | Verified / best geometric mean | Best 2 / Best 1 |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| nts C | 13.517 | 14.232 | 15.091 | 12.496 | 1.0951× | 1.1611× | 0.9244× |
| nts LLVM | 13.884 | 13.837 | 14.107 | 13.245 | 1.0203× | 1.0403× | 0.9540× |
| nts f64 | 23.810 | 22.523 | 20.672 | 22.813 | 0.9664× | 0.8870× | 0.9581× |
| nts JVM | 24.446 | 24.984 | 24.734 | 24.243 | 1.0263× | 1.0160× | 0.9917× |
| C++ | 11.855 | 11.722 | 11.400 | 11.281 | 1.0136× | 0.9858× | 0.9515× |
| Java | NOT_PROVIDED | NOT_PROVIDED | NOT_PROVIDED | NOT_PROVIDED | — | — | — |
| node | 45.333 | 43.938 | 41.689 | 41.274 | 1.0158× | 0.9638× | 0.9105× |
| Bun JIT | 160.547 | 159.436 | 153.022 | 151.418 | 1.0226× | 0.9814× | 0.9431× |
| Bun AOT | 10.207 | 10.127 | 9.760 | 10.067 | 0.9991× | 0.9629× | 0.9863× |
| ScriptC | 61.908 | 61.574 | 58.633 | 58.280 | 1.0251× | 0.9761× | 0.9414× |

| Arm | C spread | LLVM spread | 1-minute load before → after | Available memory before → after (GiB) | CPU 5 user / nice tick delta | Reserved core spoiled |
| --- | ---: | ---: | --- | --- | --- | --- |
| best-1 | 1.0358× | 1.0346× | 31.97 → 36.22 | 12.93 → 12.62 | 0 / 0 | false |
| target | 1.0376× | 1.0237× | 34.38 → 27.27 | 13.06 → 13.25 | 0 / 0 | false |
| verified | 1.0061× | 1.0094× | 25.86 → 20.19 | 14.08 → 14.41 | 0 / 0 | false |
| best-2 | 1.0261× | 1.0560× | 18.94 → 15.31 | 15.75 → 15.50 | 0 / 0 | false |

| Arm | C / LLVM | C / Node | C / Bun JIT | C / Bun AOT | C / ScriptC |
| --- | ---: | ---: | ---: | ---: | ---: |
| best-1 | 0.9736× | 0.2982× | 0.0842× | 1.3244× | 0.2183× |
| target | 1.0286× | 0.3239× | 0.0893× | 1.4053× | 0.2311× |
| verified | 1.0698× | 0.3620× | 0.0986× | 1.5461× | 0.2574× |
| best-2 | 0.9434× | 0.3027× | 0.0825× | 1.2412× | 0.2144× |

Execution used CPU 4 with the `powersave` governor. CPU 5 recorded zero
user or nice ticks during every timed row. The load and memory readings
span each row, including its builds. The spread columns are the
harness's slowest-to-fastest observation ratios within the named arm.

## Fixed-work row profile and linked layout

A separate `perf-count` lock held CPU 4 across three bracketed rounds on
the timed artifacts. Each bracket warmed 8,000 calls and counted 40,000
complete calls with the counters enabled between warmup and shutdown.
Each call includes appending, the checksum loop, and release. The table
gives medians per call. All brackets verified the checksum, and all
events ran for 100% of their enabled time. CPU 5 gained zero user or
nice ticks. One-minute load was 47.23 going in and 48.22 going out.

| Backend | Arm | Cycles | Instructions | Branch misses | L1 instruction-cache misses | Zero-delivery frontend cycles |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| C | best-1 | 70,504.3 | 326,101.1 | 9.8 | 2.2 | 4,075.7 |
| C | target | 75,191.4 | 326,446.1 | 10.2 | 2.2 | 6,969.8 |
| C | verified | 81,856.5 | 318,511.1 | 10.3 | 6.4 | 10,360.2 |
| C | best-2 | 70,138.9 | 326,101.1 | 10.5 | 2.8 | 3,646.0 |
| LLVM | best-1 | 72,308.0 | 326,100.1 | 11.7 | 1.9 | 5,005.0 |
| LLVM | target | 72,963.8 | 326,447.1 | 9.9 | 2.1 | 5,101.2 |
| LLVM | verified | 76,782.5 | 318,500.1 | 11.0 | 3.0 | 7,585.2 |
| LLVM | best-2 | 73,002.1 | 326,100.1 | 10.5 | 2.7 | 5,243.2 |

The zero-delivery event was
`idq_uops_not_delivered.cycles_0_uops_deliv.core` on the CPU's core PMU.
Front-end starvation was already higher on target C than on either
best repeat. By verified, C retired fewer instructions and used about
11,500 more cycles per call than the best-arm medians. Branch misses
stayed near ten per call. The control LLVM backend had a smaller
increase in cycles and zero-delivery frontend cycles.

| C arm | Linked `work` address | Specialized append body entry | Entry offset within its 32-byte block |
| --- | ---: | ---: | ---: |
| Best | `0x87c0` | `0x88c1` | `0x01` |
| Target | `0x8840` | `0x8941` | `0x01` |
| Verified | `0xaa60` | `0xab58` | `0x18` |

Target moves the append body by 128 bytes and preserves its offset
within a 32-byte block. Verified moves the body and changes its shape.
Its inlined append updates the string length, compares it with the
RangeError boundary at `0xac75` and branches back through the
loop latch at `0xab48`. The six-byte conditional jump begins at
`0xac7c` and crosses the boundary at `0xac80`. This is a candidate site
for the row-level front-end cost.

## Relink control

The control retained the same ThinLTO input objects for each revision
and varied the link's 32-byte branch alignment. Each plain relink
reproduced its counted executable byte for byte. Its `work`
disassembly matches the corresponding timed `work` down to the
addresses and encoded instructions after removing compiler-generated
symbol suffixes. The aligned arm added the LLVM linker options
`-x86-align-branch-boundary=32` and
`-x86-align-branch=fused+jcc+jmp`. The verified compare/jump now fits in
one block at `0xb040` and `0xb047`.

The lock covered four rounds of 40,000 measured calls per arm,
alternating plain-first and aligned-first order at each revision. All
arms returned the same checksum and all events ran for 100% of their
enabled time. CPU 5 gained zero user or nice ticks. One-minute load was
23.01 going in and 23.83 going out. Counts are medians per call.

| Pin | Link recipe | Cycles | Instructions | Branch misses | L1 instruction-cache misses | Zero-delivery frontend cycles |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| best | plain | 67,705.1 | 326,101.1 | 10.1 | 1.4 | 2,998.3 |
| best | aligned | 63,865.5 | 334,509.1 | 9.9 | 1.4 | 710.3 |
| target | plain | 75,357.5 | 326,446.1 | 9.8 | 1.5 | 6,838.0 |
| target | aligned | 62,602.3 | 334,672.1 | 10.0 | 1.5 | 607.7 |
| verified | plain | 79,830.2 | 318,511.1 | 9.7 | 1.6 | 11,273.7 |
| verified | aligned | 63,801.6 | 326,663.1 | 9.8 | 1.9 | 756.9 |

The alignment treatment reduced target cycles by 16.9% and verified
cycles by 20.1%. All three aligned releases converged at 62,600–63,900
cycles per call, with zero-delivery frontend cycles below 760 per call.
The release code layout accounts for the sustained C slowdown in
these controls. The treatment changes branch placement across the linked image. The
control measures the combined effect of those placement changes. It adds about 2.6%
retired instructions and 2.8–3.1% to `.text`. #1724 compares 32-byte
branch alignment, loop-header alignment, and a combination of
loop-header and function alignment. It prices the candidates on the
generic x86-64 target before choosing a policy.

## Retained evidence

Paths below are relative to `~/.cache/nts-scratch/1666/`. Each manifest
seals the raw logs and the inputs used to produce the corresponding
decision tables. The sitting manifest also seals the reports,
disassemblies, linked artifacts, relink recipes and performance-counter
output. The sitting is unpublished.

| Path | SHA-256 |
| --- | --- |
| `counts-SHA256SUMS` | `89c1b09d3683783ea13d2c4bdb139ca981ebec1c56b1ab4038f87efcb6f0c6e3` |
| `count/ab4736a5985a/count.log` | `92167b9ae4df1236fbbb79c3b6ad55e93472f9ff701977ef29010748d20da219` |
| `count/59d398a8f055/count.log` | `73535d5924cc3ec29167bd842eeedf74ac0be1d912e82109803714efd9808dfe` |
| `count/6ec08d586bad/count.log` | `3696bd237f38951ee77ced464f2a2d2a693794f1d108bdb0edb595cf87a4257d` |
| `archive/nightly-row.jsonl` | `8dc6b7c5d0f7b37a55cd95e26e59febba26ab7837ab3df3d2b75cb8414507b9c` |
| `sittings/SHA256SUMS` | `8e43a1faac5cd3dafe4be33e5cee5e4ad45955b283c17ec2d893417a97416114` |
| `sittings/append-loop-paired/best-1/2026-12-20-ab4736a5985a-6af9c6a8b31e4307a8214a0ea2d5820e-sitting.json` | `fb8dee959e1f3302d0890b22727d03e437e1ded46610245da06bf26c8a292f7f` |
| `sittings/append-loop-paired/target/2026-12-20-59d398a8f055-6760c588c674483ea3e8b58033920165-sitting.json` | `df2823222417b16755aa8aaff4a4291584d5d55759b23f339d32a0b15d566de8` |
| `sittings/append-loop-paired/verified/2026-12-20-6ec08d586bad-f95dac6ad67d41ea8f19e7279000e427-sitting.json` | `8af9630fb78e99360cc65f17b7a5325a2668933c09055ff14007febdaa9c1bf2` |
| `sittings/append-loop-paired/best-2/2026-12-20-ab4736a5985a-a52b937c8dd344819b7772cf206984cd-sitting.json` | `3713c9c609eb79858342c167795d7f5183932a2c9ca763e29b75277c016dcdc3` |
| `sittings/hot-loop-perf/summary.md` | `9aa37666bfef95e7df1da58e05fc8754a6db6256eb8a207a26613a0182deb1c3` |
| `sittings/alignment-perf/summary.md` | `c905c09969e0e861075c93d0f7ff284092d7429a093a6e3164d0c87745e0ef09` |
| `sittings/onset-static/SHA256SUMS` | `9f34c7a650c28937524abf2d3933739e011bc67de05ea6dfeb4340ce0129df2a` |
| `sittings/onset-static/dec16-work.asm` | `4ddccbad510122a51286f24a46503dbfa0dbee53f8f28b2d22265a18f99a9b09` |

The onset stays bounded to the retained interval because changing code
placement can change the result of a timing bisect. The follow-up will
time `e9f11566bf88` with and without the chosen alignment policy in one
sitting. If it stays slow, the follow-up will report the front-end
counters for a separate onset investigation.
[#1724 records this acceptance check](https://github.com/AkisArou/nts/issues/1724).
