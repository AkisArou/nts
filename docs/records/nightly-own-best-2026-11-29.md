# Own-best benchmark flags from the November 29 nightly

Issue #1208 covers 30 nts/node comparisons across 15 benchmark rows in the
[November 29 run](../../results/benchmarks/runs/2026-11-29-927c10eec4d8-731fc00b681642ce884d6d1388e845de.json).
Each cell uses its own best revision from that report.
The count endpoint is the verified commit at the start of this investigation,
`0eb0378238e460bf387d2b3b1bd7a519dd5182c8`. The
[December 14 nightly](../../results/benchmarks/runs/2026-12-14-ab4736a5985a-009906f1ad894fb0b334e53115aafd18.json)
measured `ab4736a5985a` and provides the recent ratios in the table. The own-best
baseline reset limited that nightly's coverage to 11 of 138 cells.

The endpoint counts resolve all 23 native cells as recovered. Two JVM
cells recovered in the nightly timing screen. The five paired JVM checks
attribute three flags to comparator movement and two to noise. The
measurements confirmed zero persistent compiler regressions or new
follow-up tasks. Map-and-set stays in #805.

## Measurement

Native columns used release builds of `nts-bench --count` on CPU 0. The pinned
driver subtracts an empty bracket and divides the result by the number of
counted operations. Workload inputs and output checksums were checked at the
endpoints. The 20-run `fib` cohort gives a 1 bp band for C and LLVM and measures
a 968 bp JVM spread. JVM counts are informational. A native count at or below
its best count plus 1 bp qualifies as recovered at verified.

All 23 native cells met that condition. The largest decrease was 19.14%
for map-and-set C. Awfy-bounce fell by about 4.8% in both native columns,
and Gaussian blur LLVM fell by 10.32%. The native result for map-and-set
belongs with #805.

The three oldest revisions needed a local backport of the count entry.
At `1dbce03ab506` both variants emitted identical C and LLVM artifacts for
`awfy-bounce`, `exceptions`, `face-fields`, `instanceof` and `map-and-set`.
The largest native count difference was 0.143 bp across the ten cells. The
backported oracle agreed with the archived workload checksums. The backport supplied the
harness count entry and its control protocol. The older build supervisor was
redirected to the verified supervisor with the same CPU and idle bounds.

The October 30 and 31 release builds used the project's immutable Node 24.20.0
inputs, as required by those revisions' build recipes. The pool tree's
original 26.13.0 corpus and source links were restored and their inventory
digests checked before measurement. Node 24.20.0 and 26.13.0 are distinct
comparator builds. Where both compiler arms were timed, they used the same
verified Node 26.13.0 executable. The version control uses the same verified
nts-bench binary with both Node executables.

The Node count was unavailable at the checksum and face-fields best
endpoints. For checksum the one-operation calibration spent 213,514
instructions with work and 295,226 on the empty bracket. For face-fields the
final work bracket spent 3,799,555 instructions and the empty bracket
6,438,207. The native checksum at both endpoints agrees with archived Node.
The native columns decide these cells, so the refused Node observations
were retained without a rerun.

## Release-acyclic

The first comparison was `0cd07c4baf18` against verified on C and LLVM.
The flagged nightly was 162 first-parent commits after that best. Both
ran `work(0)`. The native instructions per operation match to less than
0.001 bp. Across the archived best and November 29 runs, C/C++ moved from
0.32404 to 0.32444 and LLVM/C++ from 0.32817 to 0.32391. Node/C++ fell from
0.32876 to 0.18857. The denominator explains the large November 29 ratio
change. The native columns still exceed 1.0 against Node in the December 14
nightly. Both Gaussian blur columns and the JVM bytes cell also exceed 1.0
there.

The release-acyclic JVM count varied from 493,374 to 571,309 across historical
attempts. The higher attempt kept the JVM counter output after the
Node host entry refused to load. Its JVM checksum agrees with the archived
run. The December 14 JVM ratio was 1.459× its prior within-run ratio, inside
the 1.495× timing allowance. For instanceof JVM the corresponding values
were 1.144× and 1.151×. These two rows passed the historical-sitting screen.

## Decisions

The best and November 29 ratios each divide the backend's time by Node's
time in the same run. The parenthesized number divides those two ratios.
Count changes use `(verified / best − 1) × 10,000`.

| Row | Backend | Best commit | Best → Nov 29 nts/node | Dec 14 nts/node | Instructions/op, best → verified | Change (bp) | Band (bp) | Verdict |
| --- | --- | --- | ---: | ---: | ---: | ---: | ---: | --- |
| release-acyclic | C | `0cd07c4baf18` | 0.985645 → 1.72049 (1.746×) | 1.06002 | 935,421.1308 → 935,421.0935 | -0.0004 | 1 | Recovered |
| release-acyclic | LLVM | `0cd07c4baf18` | 0.998212 → 1.7177 (1.721×) | 1.05645 | 935,405.1308 → 935,405.1028 | -0.0003 | 1 | Recovered |
| release-acyclic | JVM | `99915c45f187` | 0.629116 → 1.46569 (2.330×) | 0.917997 | 493,373.7500 → 569,887.5075 | 1550.8275 | 968 (JIT) | Recovered (timing screen) |
| awfy-bounce | C | `900e5e6cf861` | 0.388871 → 0.892773 (2.296×) | 0.342347 | 154,602.6573 → 147,183.0191 | -479.9166 | 1 | Recovered |
| awfy-bounce | LLVM | `900e5e6cf861` | 0.389062 → 0.830382 (2.134×) | 0.36094 | 154,601.0139 → 147,180.2882 | -479.9920 | 1 | Recovered |
| in-narrowing | C | `653fb5235a07` | 0.0387103 → 0.0686699 (1.774×) | 0.0664341 | 8,495.8778 → 8,496.0028 | 0.1472 | 1 | Recovered |
| in-narrowing | LLVM | `653fb5235a07` | 0.0389234 → 0.0688461 (1.769×) | 0.0677523 | 8,497.9184 → 8,498.0018 | 0.0981 | 1 | Recovered |
| in-narrowing | JVM | `653fb5235a07` | 0.0877892 → 0.153836 (1.752×) | 0.153526 | 53,419.4234 → 52,476.1276 | -176.5829 | 968 (JIT) | Comparator |
| map-and-set | C | `cad7d13dfbe6` | 0.486414 → 0.6515 (1.339×) | 0.521255 | 135,204.2419 → 109,323.9563 | -1914.1622 | 1 | Recovered (#805) |
| map-and-set | LLVM | `cad7d13dfbe6` | 0.483229 → 0.650704 (1.347×) | 0.531678 | 135,458.6523 → 109,835.9660 | -1891.5504 | 1 | Recovered (#805) |
| map-and-set | JVM | `cad7d13dfbe6` | 0.660206 → 0.877223 (1.329×) | 0.905982 | 153,546.3874 → 153,603.5213 | 3.7210 | 968 (JIT) | Comparator (#805) |
| exceptions | C | `900e5e6cf861` | 0.000407879 → 0.000519536 (1.274×) | 0.000500703 | 100,056.1000 → 100,056.0140 | -0.0086 | 1 | Recovered |
| exceptions | LLVM | `900e5e6cf861` | 0.000387879 → 0.000521637 (1.345×) | 0.000500471 | 100,056.0100 → 100,055.1050 | -0.0904 | 1 | Recovered |
| exceptions | JVM | `900e5e6cf861` | 0.00072052 → 0.000954645 (1.325×) | 0.000939325 | 452,364.2791 → 399,275.4571 | -1173.5856 | 968 (JIT) | Comparator |
| erasure-stored-typed | C | `4de56c302544` | 0.120013 → 0.141456 (1.179×) | 0.126208 | 246,087.1081 → 246,087.4226 | 0.0128 | 1 | Recovered |
| erasure-stored-typed | LLVM | `4de56c302544` | 0.125455 → 0.141972 (1.132×) | 0.126824 | 246,087.0983 → 246,086.6478 | -0.0183 | 1 | Recovered |
| erasure-stored-unknown | C | `1f1c6d675717` | 0.108535 → 0.131942 (1.216×) | 0.123748 | 462,404.1889 → 462,400.1475 | -0.0874 | 1 | Recovered |
| erasure-unknown | JVM | `653fb5235a07` | 0.844826 → 0.956578 (1.132×) | 0.948094 | 862,947.6667 → 863,008.5556 | 0.7056 | 968 (JIT) | Noise |
| instanceof | C | `cad7d13dfbe6` | 0.0298134 → 0.0347325 (1.165×) | 0.0337432 | 450,052.0045 → 450,051.9821 | -0.0005 | 1 | Recovered |
| instanceof | LLVM | `cad7d13dfbe6` | 0.0297597 → 0.0343356 (1.154×) | 0.0335186 | 450,047.7848 → 450,053.1121 | 0.1184 | 1 | Recovered |
| instanceof | JVM | `cad7d13dfbe6` | 0.052529 → 0.0625233 (1.190×) | 0.0600944 | 1,775,560.5273 → 1,852,345.4909 | 432.4548 | 968 (JIT) | Recovered (timing screen) |
| jetstream-gaussian-blur | C | `ae4898abff47` | 1.07685 → 1.22945 (1.142×) | 1.19766 | 273,468,353.0000 → 273,108,250.0000 | -13.1680 | 1 | Recovered |
| jetstream-gaussian-blur | LLVM | `ae4898abff47` | 1.2742 → 1.42007 (1.114×) | 1.29303 | 331,445,806.0000 → 297,236,943.0000 | -1032.1103 | 1 | Recovered |
| growth-grown | C | `a4f323289c9a` | 0.436751 → 0.484082 (1.108×) | 0.490925 | 684,657.2381 → 684,654.9388 | -0.0336 | 1 | Recovered |
| clbg-mandelbrot | C | `312ea438435f` | 0.754287 → 0.836821 (1.109×) | 0.870175 | 23,068,457.0000 → 23,052,122.4000 | -7.0809 | 1 | Recovered |
| clbg-mandelbrot | LLVM | `312ea438435f` | 0.760038 → 0.84171 (1.107×) | 0.876656 | 23,068,452.4000 → 23,052,153.4000 | -7.0655 | 1 | Recovered |
| checksum | C | `fded76fbd420` | 0.805605 → 0.870705 (1.081×) | 0.863271 | 28,186.7734 → 28,186.9589 | 0.0658 | 1 | Recovered |
| checksum | LLVM | `fded76fbd420` | 0.804131 → 0.877028 (1.091×) | 0.862645 | 28,186.9536 → 28,187.0807 | 0.0451 | 1 | Recovered |
| face-fields | LLVM | `900e5e6cf861` | 0.328818 → 0.359085 (1.092×) | 0.35915 | 98,623.0069 → 98,594.7947 | -2.8606 | 1 | Recovered |
| bytes | JVM | `cad7d13dfbe6` | 1.27492 → 1.37926 (1.082×) | 1.39274 | 10,698,757.0000 → 10,383,630.2500 | -294.5452 | 968 (JIT) | Noise |

## JVM timing

The December 14 ratios put five JVM cells beyond their own archived timing
allowances. These were in-narrowing, erasure-unknown, exceptions, map-and-set,
and bytes. The paired sittings used the JVM lane, Node 26.13.0 and Java
references on CPU 4, with CPU 5 monitored under the single bench-session
lock. Each arm sealed its machine conditions and output. At the overlap
between `9520f013ab80` and the sitting port on its parent, all five workload
identities and checksums agreed, and all 37 emitted class or jar artifacts
were byte-identical. The rebuilt verified nts-bench matched the original
verified count binary byte for byte.

In-narrowing's historical and verified JVM/Node ratios were 0.15552 and
0.15337 with Node 26 fixed, a 0.986× change against a 1.113× allowance.
JVM/Java also held at 0.992×. The archived November 29 and December 14
Node/Java ratios were 0.569× and 0.578× their best-run value. That change in
the measured comparator explains the flag with the same Node executable.

Erasure-unknown's paired ratios were 0.95819 and 0.92762, a 0.968× change
against a 1.050× allowance. Its archived JVM/Java and Node/Java shifts fall
inside their timing allowances, and the 0.706 bp instruction count change
falls inside the informational JVM band. The archived gap did not reproduce.

Exceptions held at 0.00093068 → 0.00093464 with Node 26 fixed.
The 1.004× ratio change falls inside the 1.082× timing allowance. Its
paired JVM/Java ratio changed by 0.990×. The archived recent Node/Java
ratio was 0.773× its best-run value. Exceptions charges a stack trace in
Node and Java while nts throws without one. A change to the cost of the
reference trace is especially visible in this ratio.

Map-and-set JVM measured 0.85609 → 0.92326 with Node 26 fixed. Its
1.078× change was inside the 1.157× timing allowance. Its 3.721 bp count
change was inside the informational JVM band. #805 owns the row.

Bytes JVM measured 1.37500 → 1.38897 with Node 26 fixed. Its 1.010× change
was inside the 1.095× timing allowance. Its instruction count fell by
2.95%, and the verified JVM time still exceeds Node's.

### Node 24.20.0 versus 26.13.0

The October ratios mix Node versions. The separate version sitting kept
the verified compiler and all emitted classes and jars byte-identical.
The Node pin changed from 24.20.0
(`89af8424dd53e560b1933f87ba650d8bf57c83ca5a04600eefb31f416aabbae7`)
to 26.13.0
(`0adde40d1b7dfa57c8bc83cbc319758c3ec6ebba21363bb2fa752ea6b267ad1b`).

The compiler factor is the change in JVM/Node ratio with Node 26 fixed.
The version factor is the change in the same ratio with nts-bench fixed.
Multiplying the two factors gives the ratio change estimated by those
controls. The recent nightly column shows how much of the archived change
the two controls reproduce.

| Row | Compiler factor (allowance) | Node version factor (allowance) | Product | Dec 14 / best |
| --- | ---: | ---: | ---: | ---: |
| Exceptions | 1.004× (1.082×) | 1.238× (1.068×) | 1.243× | 1.304× |
| Map-and-set | 1.078× (1.157×) | 1.060× (1.187×) | 1.144× | 1.372× |
| Bytes | 1.010× (1.095×) | 1.004× (1.050×) | 1.014× | 1.092× |

The Node upgrade explains most of the exceptions flag. With the verified
compiler fixed, Node/Java fell to 0.808× and JVM/Java stayed at 1.000×.
Map-and-set's archived Node/Java ratio fell to 0.778× of its best-run value.
The version sitting measured a smaller change inside its allowance, so
the change across archived runs cannot all be attributed to the upgrade.
Neither paired control reproduced the archived bytes gap. The Node version
factor for bytes was inside its noise band, and the JVM count fell.

The early October harness used its documented sharing mode under the
current bench-session lock. Its original machine-wide preflight refusal is
retained. The retry checked CPUs 4–5 before starting and enforced the
current CPU 5 user-time bound from each row receipt.

## Evidence

The manifest lists the endpoint observations, raw count-driver refusals,
sitting JSON and Markdown, compiler and Node digests, row and machine
conditions, and the original and restored Node input inventories. The Node
input logs use one prefix per build commit. Each pair of before and restored
receipts has the same SHA-256. The local instrumentation patches are retained
in scratch.

| File | SHA-256 |
| --- | --- |
| `~/.cache/nts-scratch/1208/benchmark-evidence.sha256` | `d2a665f6761e037fdd1112c717fc45594d1c167cda0ad626d4cdf5ee672acd11` |
| `~/.cache/nts-scratch/1208/nightly-scope.json` | `defcd31ed055a5d000606ac09cc0d15e17a29d34a903bc83907e6d99e280a5b7` |
| `~/.cache/nts-scratch/1208/current-count-bands.json` | `e75662156c0d76499b5b57792ca2af7d03def5b70e6a8e862040d4611ea1a3bc` |
| `~/.cache/nts-scratch/1208/endpoint-counts.tsv` | `81baebfd84f58c73127f53b7e53a970524a762de10bf46b09e235a819aed40d8` |
| `~/.cache/nts-scratch/1208/endpoint-checksums.json` | `081147e7ccbe05a900101dc7494533cf3ac89b22fb18519fd7559b4c7561b317` |
| `~/.cache/nts-scratch/1208/counts/verified-release/counts.jsonl` | `6335675a0739338582eb05ae5cf4dd194d8adb4c1fb64d47723f10a5fd0b5890` |
| `~/.cache/nts-scratch/1208/counts/verified-rest/counts.jsonl` | `f3373116d6370774c16c98497845d88382f519fd8b557f0b49b776344528d949` |
| `~/.cache/nts-scratch/1208/count-overlap-verified.json` | `1d353ff4f24750652b424c453aa482006005a740968326a4f7d934a15f814aa1` |
| `~/.cache/nts-scratch/1208/sitting-overlap-verified.json` | `8531b5ca5a2b243b2794898e4d65958c21464870fa6c16912dcb99273983aec1` |
| `~/.cache/nts-scratch/1208/1208-count-900e5e6cf861.committed.patch` | `60706f09837d315dd76781857f889e81e0c8f97dd3b78bd96706d2b516228d8c` |
| `~/.cache/nts-scratch/1208/1208-count-99915c45f187.committed.patch` | `489aed5f8b6d010ea7c55bdbaa3e495823ed0dbb0890bb1660209cda20fcd498` |
| `~/.cache/nts-scratch/1208/1208-count-cad7d13dfbe6.committed.patch` | `30af4e54273488c5132db70553c62c15c73c65b04806642410a5f5dfec0fc9e1` |
| `~/.cache/nts-scratch/1208/1208-count-control-1dbce03ab506.committed.patch` | `98341d1fd3c6775985f687686f9726c06d6754e9be7e9cfe2e4de5bae1b24ae6` |
| `~/.cache/nts-scratch/1208/1208-node24-control-0eb0378238e4.committed.patch` | `505535bb172d5c205c8e071584eb16f0b25e81459f038e159ad5df655158c98d` |
| `~/.cache/nts-scratch/1208/1208-sitting-653fb5235a07.committed.patch` | `5c44f2a326ae8689bec9e2e7b0c755684d9b9e5056e4eb4d8efd7739ec664e96` |
| `~/.cache/nts-scratch/1208/1208-sitting-900e5e6cf861.committed.patch` | `c2ec45826d638705d6570fdb739ac685eb102b0cfc291dcdc14bf17029cc2b41` |
| `~/.cache/nts-scratch/1208/1208-sitting-cad7d13dfbe6.committed.patch` | `ef54702f005da539a221963026d94958dcb95cf4397db25521a469afbbe28a08` |
| `~/.cache/nts-scratch/1208/1208-sitting-control-b72afbf6db91.committed.patch` | `0b5d5cca87a684b55fcb92c028cfa6dc4d4c8d5c916cd882e5484ac663ad1cd8` |
| `~/.cache/nts-scratch/1208/sittings/jvm-653fb5235a07/comparison.json` | `c43ee88697b916bd434edb3be5d633941eb0d1d5711484b4988302310a402621` |
| `~/.cache/nts-scratch/1208/sittings/jvm-900e5e6cf861-retry-1/comparison.json` | `6a64fd4a15c3217ab9d47b3f134a362856984745acec116133896667aeccc3e5` |
| `~/.cache/nts-scratch/1208/sittings/jvm-cad7d13dfbe6/comparison.json` | `ba6c47b93b2cded859895a5981cc62c48f9130303cde62943d6f4de821fa0aea` |
| `~/.cache/nts-scratch/1208/sittings/node24-node26/comparison.json` | `7ea50cbcea862160531049a5f5fc844a8e66124692da1d69b4e25ff58239ac50` |
