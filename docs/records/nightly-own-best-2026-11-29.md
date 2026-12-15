# Own-best benchmark flags from the November 29 nightly

Issue #1208 covers 30 nts/node comparisons across 15 benchmark rows in the
[November 29 run](../../results/benchmarks/runs/2026-11-29-927c10eec4d8-731fc00b681642ce884d6d1388e845de.json).
The best revision is the one named for each backend in that report. Counts at
`927c10eec4d8` classify the historical flag alongside archived timing
controls. Counts at `0eb0378238e4`, the verified commit at the start of this
investigation, show which native increases persisted. The
[December 14 nightly](../../results/benchmarks/runs/2026-12-14-ab4736a5985a-009906f1ad894fb0b334e53115aafd18.json)
measured `ab4736a5985a` and supplies the recent timing column. The baseline
reset limited that nightly's own-best coverage to 11 of 138 cells.

The 30 flags resolve to 24 comparator changes, two JVM timing-noise cells,
two order-sensitive Gaussian blur cells, and two native cells from one
recovered compiler regression. All 23 native cells at verified count at
or below best plus 1 bp. #1596 tracks the legacy own-best recipe mismatch.
Map-and-set remains in #805.

## Measurement

Release builds of `nts-bench --count` ran on CPU 0. The pinned driver
subtracts a matching empty bracket and divides by the counted operations.
The 20-run `fib` cohort used the `nts-dev` build and provides the instrument
band of 1 bp for C and LLVM and the informational JVM spread of 968 bp.
The profile comparison in [#1082's record](count-gate-cost-1082.md) counted
byte-identical native artifacts in both build profiles. Counts were checked
against the archived Node output checksum.

The three oldest revisions needed a local backport of the count entry.
At `1dbce03ab506` both variants emitted identical C and LLVM artifacts for
`awfy-bounce`, `exceptions`, `face-fields`, `instanceof` and `map-and-set`.
The largest native count difference was 0.143 bp across the ten cells. The
older build supervisor was redirected to the verified supervisor with the
same CPU and idle bounds.

The two October builds used the immutable Node 24.20.0 source and corpus
required by their recipes. The pool tree's Node 26.13.0 links were restored
and their inventory digests verified before measurement. Paired compiler
timings use the same Node 26.13.0 executable. The version control changes
the Node version while holding nts-bench byte-identical.

The Node count was unavailable at the checksum and face-fields best
endpoints. For checksum the one-operation calibration spent 213,514
instructions with work and 295,226 on the empty bracket. For face-fields the
final work bracket spent 3,799,555 instructions and the empty bracket
6,438,207. The November 29 count driver also refused the Node observations
for awfy-bounce and face-fields. The native output checksums at those
endpoints agree with the archived Node checksums.

## Decisions

Each nts/node value is calculated from times within its own nightly. The
parenthesized factor divides the November 29 value by the best value.
The count triple shows best → November 29 → verified, and its change in
basis points compares November 29 with best.

| Row | Backend | Best commit | Best → Nov 29 nts/node | Dec 14 nts/node | Instructions/op, best → Nov 29 → verified | Nov 29 Δ (bp) | Band (bp) | Verdict |
| --- | --- | --- | ---: | ---: | ---: | ---: | ---: | --- |
| release-acyclic | C | `0cd07c4baf18` | 0.985645 → 1.72049 (1.746×) | 1.06002 | 935,421.1308 → 935,421.1121 → 935,421.0935 | -0.0002 | 1 | Comparator |
| release-acyclic | LLVM | `0cd07c4baf18` | 0.998212 → 1.7177 (1.721×) | 1.05645 | 935,405.1308 → 935,403.9720 → 935,405.1028 | -0.0124 | 1 | Comparator |
| release-acyclic | JVM | `99915c45f187` | 0.629116 → 1.46569 (2.330×) | 0.917997 | 493,373.7500 → 584,703.4451 → 569,887.5075 | +1851.1259 | 968 (JIT) | Comparator |
| awfy-bounce | C | `900e5e6cf861` | 0.388871 → 0.892773 (2.296×) | 0.342347 | 154,602.6573 → 279,480.0251 → 147,183.0191 | +8077.3106 | 1 | Real, recovered |
| awfy-bounce | LLVM | `900e5e6cf861` | 0.389062 → 0.830382 (2.134×) | 0.36094 | 154,601.0139 → 294,479.0294 → 147,180.2882 | +9047.6778 | 1 | Real, recovered |
| in-narrowing | C | `653fb5235a07` | 0.0387103 → 0.0686699 (1.774×) | 0.0664341 | 8,495.8778 → 8,496.0009 → 8,496.0028 | +0.1449 | 1 | Comparator |
| in-narrowing | LLVM | `653fb5235a07` | 0.0389234 → 0.0688461 (1.769×) | 0.0677523 | 8,497.9184 → 8,498.0214 → 8,498.0018 | +0.1212 | 1 | Comparator |
| in-narrowing | JVM | `653fb5235a07` | 0.0877892 → 0.153836 (1.752×) | 0.153526 | 53,419.4234 → 52,274.7465 → 52,476.1276 | -214.2810 | 968 (JIT) | Comparator |
| map-and-set | C | `cad7d13dfbe6` | 0.486414 → 0.6515 (1.339×) | 0.521255 | 135,204.2419 → 135,208.3302 → 109,323.9563 | +0.3024 | 1 | Comparator (#805) |
| map-and-set | LLVM | `cad7d13dfbe6` | 0.483229 → 0.650704 (1.347×) | 0.531678 | 135,458.6523 → 135,464.6527 → 109,835.9660 | +0.4430 | 1 | Comparator (#805) |
| map-and-set | JVM | `cad7d13dfbe6` | 0.660206 → 0.877223 (1.329×) | 0.905982 | 153,546.3874 → 154,895.0339 → 153,603.5213 | +87.8332 | 968 (JIT) | Comparator (#805) |
| exceptions | C | `900e5e6cf861` | 0.000407879 → 0.000519536 (1.274×) | 0.000500703 | 100,056.1000 → 100,054.8239 → 100,056.0140 | -0.1275 | 1 | Comparator |
| exceptions | LLVM | `900e5e6cf861` | 0.000387879 → 0.000521637 (1.345×) | 0.000500471 | 100,056.0100 → 100,054.5980 → 100,055.1050 | -0.1411 | 1 | Comparator |
| exceptions | JVM | `900e5e6cf861` | 0.00072052 → 0.000954645 (1.325×) | 0.000939325 | 452,364.2791 → 462,911.6912 → 399,275.4571 | +233.1619 | 968 (JIT) | Comparator |
| erasure-stored-typed | C | `4de56c302544` | 0.120013 → 0.141456 (1.179×) | 0.126208 | 246,087.1081 → 246,087.0934 → 246,087.4226 | -0.0006 | 1 | Comparator |
| erasure-stored-typed | LLVM | `4de56c302544` | 0.125455 → 0.141972 (1.132×) | 0.126824 | 246,087.0983 → 246,087.1057 → 246,086.6478 | +0.0003 | 1 | Comparator |
| erasure-stored-unknown | C | `1f1c6d675717` | 0.108535 → 0.131942 (1.216×) | 0.123748 | 462,404.1889 → 462,405.7373 → 462,400.1475 | +0.0335 | 1 | Comparator |
| erasure-unknown | JVM | `653fb5235a07` | 0.844826 → 0.956578 (1.132×) | 0.948094 | 862,947.6667 → 864,442.8276 → 863,008.5556 | +17.3262 | 968 (JIT) | Noise |
| instanceof | C | `cad7d13dfbe6` | 0.0298134 → 0.0347325 (1.165×) | 0.0337432 | 450,052.0045 → 450,053.0448 → 450,051.9821 | +0.0231 | 1 | Comparator |
| instanceof | LLVM | `cad7d13dfbe6` | 0.0297597 → 0.0343356 (1.154×) | 0.0335186 | 450,047.7848 → 450,053.0673 → 450,053.1121 | +0.1174 | 1 | Comparator |
| instanceof | JVM | `cad7d13dfbe6` | 0.052529 → 0.0625233 (1.190×) | 0.0600944 | 1,775,560.5273 → 1,834,247.8596 → 1,852,345.4909 | +330.5285 | 968 (JIT) | Comparator |
| jetstream-gaussian-blur | C | `ae4898abff47` | 1.07685 → 1.22945 (1.142×) | 1.19766 | 273,468,353.0000 → 273,467,979.0000 → 273,108,250.0000 | -0.0137 | 1 | Order-sensitive timing |
| jetstream-gaussian-blur | LLVM | `ae4898abff47` | 1.2742 → 1.42007 (1.114×) | 1.29303 | 331,445,806.0000 → 331,445,701.0000 → 297,236,943.0000 | -0.0032 | 1 | Order-sensitive timing |
| growth-grown | C | `a4f323289c9a` | 0.436751 → 0.484082 (1.108×) | 0.490925 | 684,657.2381 → 684,640.6667 → 684,654.9388 | -0.2420 | 1 | Comparator |
| clbg-mandelbrot | C | `312ea438435f` | 0.754287 → 0.836821 (1.109×) | 0.870175 | 23,068,457.0000 → 23,068,446.8000 → 23,052,122.4000 | -0.0044 | 1 | Comparator |
| clbg-mandelbrot | LLVM | `312ea438435f` | 0.760038 → 0.84171 (1.107×) | 0.876656 | 23,068,452.4000 → 23,068,442.6000 → 23,052,153.4000 | -0.0042 | 1 | Comparator |
| checksum | C | `fded76fbd420` | 0.805605 → 0.870705 (1.081×) | 0.863271 | 28,186.7734 → 28,187.3497 → 28,186.9589 | +0.2045 | 1 | Comparator |
| checksum | LLVM | `fded76fbd420` | 0.804131 → 0.877028 (1.091×) | 0.862645 | 28,186.9536 → 28,187.0821 → 28,187.0807 | +0.0456 | 1 | Comparator |
| face-fields | LLVM | `900e5e6cf861` | 0.328818 → 0.359085 (1.092×) | 0.35915 | 98,623.0069 → 98,596.0108 → 98,594.7947 | -2.7373 | 1 | Comparator |
| bytes | JVM | `cad7d13dfbe6` | 1.27492 → 1.37926 (1.082×) | 1.39274 | 10,698,757.0000 → 9,988,206.0000 → 10,383,630.2500 | -664.1435 | 968 (JIT) | Noise |

## Archived timing controls

Each value below divides a within-run nts/reference or Node/reference ratio
by the corresponding ratio in that cell's own best run. For example, the
November 29 release-acyclic C/Node change is 1.001 ÷ 0.574, about 1.746×.
A backend that holds against its reference while Node/reference drops can
lose ground against Node without doing more native work. A comparator
verdict attributes the archived ratio change to the larger movement in
the measured Node denominator. The exact values and timing allowances
are in the scratch receipts. A timing allowance is
the greater of 1.05 and the product of the four backend and reference
spreads from the two runs.

| Row | Backend | Reference | Nov 29 nts/reference | Nov 29 Node/reference | Dec 14 nts/reference | Dec 14 Node/reference |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| release-acyclic | C | C++ | 1.001× | 0.574× | 1.005× | 0.934× |
| release-acyclic | LLVM | C++ | 0.987× | 0.574× | 0.989× | 0.934× |
| release-acyclic | JVM | Java | 1.087× | 0.467× | 0.960× | 0.658× |
| awfy-bounce | C | C++ | 2.351× | 1.024× | 0.883× | 1.003× |
| awfy-bounce | LLVM | C++ | 2.186× | 1.024× | 0.930× | 1.003× |
| in-narrowing | C | C++ | 1.034× | 0.583× | 0.987× | 0.575× |
| in-narrowing | LLVM | C++ | 1.031× | 0.583× | 1.001× | 0.575× |
| in-narrowing | JVM | Java | 0.997× | 0.569× | 1.011× | 0.578× |
| map-and-set | C | C++ | 1.020× | 0.762× | 0.818× | 0.764× |
| map-and-set | LLVM | C++ | 1.026× | 0.762× | 0.840× | 0.764× |
| map-and-set | JVM | Java | 1.029× | 0.774× | 1.067× | 0.778× |
| exceptions | C | C++ | 0.964× | 0.757× | 0.958× | 0.781× |
| exceptions | LLVM | C++ | 1.017× | 0.757× | 1.007× | 0.781× |
| exceptions | JVM | Java | 1.023× | 0.772× | 1.008× | 0.773× |
| erasure-stored-typed | C | C++ | 1.051× | 0.892× | 1.045× | 0.993× |
| erasure-stored-typed | LLVM | C++ | 1.009× | 0.892× | 1.004× | 0.993× |
| erasure-stored-unknown | C | C++ | 1.071× | 0.881× | 1.056× | 0.927× |
| erasure-unknown | JVM | Java | 1.011× | 0.893× | 1.030× | 0.918× |
| instanceof | C | C++ | 1.005× | 0.863× | 1.010× | 0.892× |
| instanceof | LLVM | C++ | 0.996× | 0.863× | 1.005× | 0.892× |
| instanceof | JVM | Java | 1.016× | 0.854× | 1.018× | 0.890× |
| jetstream-gaussian-blur | C | ScriptC (recipe differs, no verdict) | 1.113× | 0.975× | 1.148× | 1.032× |
| jetstream-gaussian-blur | LLVM | ScriptC (recipe differs, no verdict) | 1.087× | 0.975× | 1.048× | 1.032× |
| growth-grown | C | C++ | 1.008× | 0.909× | 1.015× | 0.903× |
| clbg-mandelbrot | C | C++ | 1.032× | 0.930× | 0.958× | 0.831× |
| clbg-mandelbrot | LLVM | C++ | 1.030× | 0.930× | 0.958× | 0.831× |
| checksum | C | C++ | 0.958× | 0.886× | 0.959× | 0.895× |
| checksum | LLVM | C++ | 0.966× | 0.886× | 0.960× | 0.895× |
| face-fields | LLVM | C++ | 1.013× | 0.928× | 0.990× | 0.907× |
| bytes | JVM | Java | 1.029× | 0.952× | 1.021× | 0.935× |

Release-acyclic was measured first. The November 29 nightly was 162
first-parent commits after the native best at `0cd07c4baf18`. Both ran
`work(0)`. The native instructions per operation agree within the 1 bp
band. Node took 0.18857 times the C++ time on November 29, down from
0.32876 at the native best. This explains the large ratio change on C and
LLVM. On the JVM, the numerator was 1.087× best against Java on November 29
and 0.960× on December 14. Node against Java fell to 0.467× and 0.658× of
best, respectively. For instanceof JVM, the corresponding JVM/Java
factors are 1.016× and 1.018×, with Node/Java at 0.854× and 0.890×.

December 14 still places release-acyclic C and LLVM, Gaussian blur C and
LLVM, and bytes JVM above 1.0 against Node. The decision table retains
those ratios independently of the flag verdict.

## Gaussian blur

The archived November 29 times relative to the best were 1.068× for C,
1.043× for LLVM and 0.936× for Node. Both the native elapsed times and the
Node denominator contributed to the flags. The best and November 29 rows
have the same workload, checksum and tool pins. Their generated timer,
Bun AOT executable and ScriptC executable hashes differ. December 14
also uses a different comparator workspace recipe.

| Archived control | Run | C factor (allowance) | LLVM factor (allowance) | Node factor | Attribution |
| --- | --- | ---: | ---: | ---: | --- |
| Bun AOT | Nov 29 / best | 1.130× (1.119×) | 1.103× (1.057×) | 0.990× | Recipe differs, no verdict |
| ScriptC | Nov 29 / best | 1.113× (1.110×) | 1.087× (1.050×) | 0.975× | Recipe differs, no verdict |
| Bun JIT | Nov 29 / best | 1.159× (1.129×) | 1.131× (1.066×) | 1.015× | Recipe differs, no verdict |
| Bun AOT | Dec 14 / best | 1.128× (1.180×) | 1.030× (1.112×) | 1.015× | Recipe differs, no verdict |
| ScriptC | Dec 14 / best | 1.148× (1.097×) | 1.048× (1.050×) | 1.032× | Recipe differs, no verdict |
| Bun JIT | Dec 14 / best | 1.133× (1.097×) | 1.034× (1.050×) | 1.019× | Recipe differs, no verdict |

The own-best selector accepts the two November records for Node, Bun AOT
and ScriptC when both legacy recipe fields are absent. It excludes the
same best record when evaluating the December 14 recipe. The retained
selector check reproduces both decisions. #1596 tracks the legacy case.

The original sitting's predeclared rule applies a 1 bp threshold to the
native elapsed change, `(flagged/best − 1) × 10,000`. A rise above 1 bp in
both orders supports a repeatable slowdown. Changes beyond 1 bp in
opposite directions are order-sensitive. The record applies that rule
to both sittings. The instruction-count checks use the separate 1 bp
count cohort band.

The tables also show the tooling's native spread allowance,
`max(1.05, best native spread × flagged native spread)`. Each spread
divides the slowest attempt by the fastest in its cell. [Benchmark timing rules](../../tooling/bench/README.md)

### Original sitting

The original CPU-4 sitting measured `ae4898abff47` and `927c10eec4d8`
in both orders under the bench-session lock with Node 26.13.0 fixed.
The native runner kept the minimum and spread and discarded the
individual attempts. The Node cells retained all five. #1597 tracks
native attempt retention in nts-bench.

| Order | Arm | C ms/op | LLVM ms/op | Node ms/op | C/Node | LLVM/Node | CPU 5 user / total ticks |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Best → flagged | Best | 11.377 | 13.648 | 10.348 | 1.0995 | 1.3190 | 0 / 1,624 |
| Best → flagged | Flagged | 12.361 | 14.689 | 10.372 | 1.1917 | 1.4161 | 3 / 7,283 |
| Flagged → best | Flagged | 12.469 | 14.726 | 10.401 | 1.1988 | 1.4158 | 2 / 3,185 |
| Flagged → best | Best | 12.479 | 14.788 | 10.434 | 1.1959 | 1.4173 | 1 / 2,816 |

| Order | C elapsed flagged/best (spread allowance) | LLVM elapsed flagged/best (spread allowance) | Node elapsed flagged/best | Change in C/Node | Change in LLVM/Node |
| --- | ---: | ---: | ---: | ---: | ---: |
| Best → flagged | 1.086471× (1.050000×) | 1.076234× (1.073717×) | 1.002387× | 1.083884× | 1.073671× |
| Flagged → best | 0.999217× (1.050000×) | 0.995795× (1.050000×) | 0.996821× | 1.002404× | 0.998971× |

The best-first order changed C by +864.71 bp and LLVM by +762.34 bp.
The flagged-first order changed C by −7.83 bp and LLVM by −42.05 bp.
Both backends are order-sensitive under the 1 bp rule.

Under the spread allowance, the best-first rise exceeds the allowance
for both backends and the reverse order is within it. The two
byte-identical best arms differed by 9.68% on C and 8.35% on LLVM.

### Sitting with native attempt receipts

The replay used the same two pins, order, CPU, Node digest and
bench-session lock. The temporary changes left `measure_once` and the
native timer sources byte-identical to stock. The parent collects each
result after `measure_once` returns and writes the receipt after all
five children exit. Each replay arm's generated C, LLVM IR and linked
executables matched stock byte for byte. The independent stock and
receipt-build count comparisons reproduced the archived checksum
`41bbe2ce3b000000` and agreed within the 1 bp instrument band.

| Pin | Backend | Stock instructions/op | Receipt build instructions/op | Change (bp) |
| --- | --- | ---: | ---: | ---: |
| `ae4898abff47` | C | 273,468,353.00 | 273,468,106.00 | -0.0090 |
| `ae4898abff47` | LLVM | 331,445,806.00 | 331,445,847.00 | +0.0012 |
| `927c10eec4d8` | C | 273,467,979.00 | 273,467,976.00 | -0.0001 |
| `927c10eec4d8` | LLVM | 331,445,701.00 | 331,445,684.00 | -0.0005 |

The four private parent logs contain 40 native attempts in execution
order. Their extracted JSON receipts retain each timing and checksum.
Every five-attempt group reproduced its sealed minimum and spread.
The 20 sealed Node attempts also reproduced their reductions, and all
60 attempts returned the archived checksum.

| Order | Arm | C ms/op | LLVM ms/op | Node ms/op | C/Node | LLVM/Node | CPU 5 user / total ticks |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Best → flagged | Best | 11.954 | 14.020 | 9.895 | 1.2081 | 1.4168 | 0 / 1,613 |
| Best → flagged | Flagged | 12.141 | 14.346 | 10.211 | 1.1890 | 1.4050 | 0 / 1,707 |
| Flagged → best | Flagged | 11.838 | 14.107 | 9.972 | 1.1871 | 1.4147 | 0 / 1,625 |
| Flagged → best | Best | 12.236 | 14.375 | 10.221 | 1.1972 | 1.4063 | 0 / 1,788 |

| Order | C elapsed flagged/best (spread allowance) | LLVM elapsed flagged/best (spread allowance) | Node elapsed flagged/best | Change in C/Node | Change in LLVM/Node |
| --- | ---: | ---: | ---: | ---: | ---: |
| Best → flagged | 1.015638× (1.050000×) | 1.023280× (1.050000×) | 1.031922× | 0.984219× | 0.991625× |
| Flagged → best | 0.967402× (1.050000×) | 0.981367× (1.050000×) | 0.975574× | 0.991623× | 1.005939× |

The best-first order changed C by +156.38 bp and LLVM by +232.80 bp.
The flagged-first order changed C by −325.98 bp and LLVM by −186.33 bp.
Both backends are order-sensitive under the 1 bp rule.

Under the spread allowance, both backends are within 1.05× in both
replay orders.

## Awfy-bounce

The November 29 count rose 80.8% on C and 90.5% on LLVM. The archived
nts/C++ ratios rose 2.351× and 2.186× while Node/C++ changed 1.024×. The
extra work was a retain and release of the array element around each
`Ball.bounce()` in the inner loop, 5,000 pairs per operation. The archived
Node checksum `3ff0000000000000` matches both native brackets at the
flagged endpoint. The old Node count driver refused its own cell there.

The following generated files are relative to
`~/.cache/nts-scratch/1208/counts/`. The cited lines show the element
load, the call, and whether it is surrounded by reference counting.

| Revision | Artifact | SHA-256 |
| --- | --- | --- |
| Best | `best-900e5e6cf861/build/awfy-bounce.specialized.c:525-527` | `2798347e6aa3579d314f81fb90537c97e8535fd9cd6182c68013ef2e15fcf0e9` |
| November 29 | `flagged-927c-awfy/build/awfy-bounce.specialized.c:542-546` | `5498a6c3ccae16bfabefdde53c84bf9d336952af762c849a68bcb9e4551121ff` |
| Verified | `verified-rest/build/awfy-bounce.specialized.c:538-540` | `d4f967c6b97f483c8440dc102be6f59fbc90c462c36355904049766a8f8227ea` |
| Best | `best-900e5e6cf861/build/awfy-bounce.specialized.ll:515-517` | `b8d18541313394353d1965623461099493bc4588e42e621d2086e1f5edf7bd19` |
| November 29 | `flagged-927c-awfy/build/awfy-bounce.specialized.ll:697-701` | `d9e5102b1c4ce24a98fd9330494c3ad22ddf515d9c952735959a1619bf5f8a1b` |
| Verified | `verified-rest/build/awfy-bounce.specialized.ll:687-689` | `02aaf12af6c021d9e77cc4d2ed147d38b9cadcaa18e5e9ff58360e6510014502` |

The recovering commit was `28ebe2188d50` on December 9. It merges
straight-line blocks before ownership analysis. The full check's
retained culprit probes used stock `nts-bench --count` with the same
repetition counts at that commit and its direct parent `797b0cffee08`.
They moved from 279,481 to 147,183 instructions per operation on C and
294,479 to 147,182 on LLVM. The repeat at the recovering commit reproduced
both lower counts. The introduction predates the full check's
`native-counts` step, added by `c2f3c0bd0683` at 13:47 UTC on
November 29, after the measured nightly revision. The accepted native-count
snapshot contains `benchmarks/cases/awfy-bounce` for both columns. A
reproduced comparable rise past the 1 bp band fails the full check.

## JVM timing

Three accepted counts at release-acyclic's historical JVM best
`99915c45f187` gave 493,373.75, 569,722.23, and 592,107.10 instructions
per operation. All used the same release benchmark binary and returned
the archived checksum. The observed spread was 2,001.2 bp. Both the
November 29 count of 584,703.45 and the verified count of 569,887.51
lie inside this range. The verified count is 1,550.8 bp above the lowest
historical observation, which exceeds the 968 bp `fib` spread. The repeat
range uses only completed runs with accepted checksums. The release-acyclic
and instanceof JVM verdicts use the archived Java controls above.

The December 14 JVM/Node ratios for in-narrowing, erasure-unknown, exceptions,
map-and-set, and bytes exceeded their historical JVM/Node timing allowances.
Those five cells received paired historical and verified timings. The
sittings used the JVM lane, Node 26.13.0 and Java on CPU 4, with CPU 5
monitored under the single bench-session lock. Each arm sealed its machine conditions and output. At the overlap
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
inside their timing allowances, and the November 29 count changed by
17.326 bp, inside the informational JVM band. The archived gap did not reproduce.

Exceptions held at 0.00093068 → 0.00093464 with Node 26 fixed.
The 1.004× ratio change falls inside the 1.082× timing allowance. Its
paired JVM/Java ratio changed by 0.990×. The archived recent Node/Java
ratio was 0.773× its best-run value. Exceptions charges a stack trace in
Node and Java while nts throws without one. A change to the cost of the
reference trace is especially visible in this ratio.

Map-and-set JVM measured 0.85609 → 0.92326 with Node 26 fixed. Its
1.078× change was inside the 1.157× timing allowance. The paired JVM/Java
ratio also rose 1.078×, and the archived December 14 JVM/Java ratio rose
1.067×, both within their own allowances. #805 owns the row.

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
| `~/.cache/nts-scratch/1208/benchmark-evidence.sha256` | `f7bce13df72361a22afab3676644974dec290179931ff6c7088543387f19f6ad` |
| `~/.cache/nts-scratch/1208/nightly-scope.json` | `defcd31ed055a5d000606ac09cc0d15e17a29d34a903bc83907e6d99e280a5b7` |
| `~/.cache/nts-scratch/1208/current-count-bands.json` | `e75662156c0d76499b5b57792ca2af7d03def5b70e6a8e862040d4611ea1a3bc` |
| `~/.cache/nts-scratch/1208/endpoint-counts.tsv` | `81baebfd84f58c73127f53b7e53a970524a762de10bf46b09e235a819aed40d8` |
| `~/.cache/nts-scratch/1208/endpoint-checksums.json` | `081147e7ccbe05a900101dc7494533cf3ac89b22fb18519fd7559b4c7561b317` |
| `~/.cache/nts-scratch/1208/counts/verified-release/counts.jsonl` | `6335675a0739338582eb05ae5cf4dd194d8adb4c1fb64d47723f10a5fd0b5890` |
| `~/.cache/nts-scratch/1208/counts/verified-rest/counts.jsonl` | `f3373116d6370774c16c98497845d88382f519fd8b557f0b49b776344528d949` |
| `~/.cache/nts-scratch/1208/count-overlap-verified.json` | `1d353ff4f24750652b424c453aa482006005a740968326a4f7d934a15f814aa1` |
| `~/.cache/nts-scratch/1208/sitting-overlap-verified.json` | `8531b5ca5a2b243b2794898e4d65958c21464870fa6c16912dcb99273983aec1` |
| `~/.cache/nts-scratch/1208/review-count-triples.json` | `f21885ba483542036f4f50262399b98f2b4270bf9a411e28b9c6b982e9b8983c` |
| `~/.cache/nts-scratch/1208/review-reference-ratios.json` | `bdec30c5f2c99d345974d6a9c421b40a5203af9c667f889ad776238252711a32` |
| `~/.cache/nts-scratch/1208/review-verdicts.json` | `611245c47fe42ec6a4b97c5534085fd68c61cfad8f4660e9b00a88478633aa67` |
| `~/.cache/nts-scratch/1208/review-release-jvm-repeats.json` | `252a29d0316e384307df795b70c2793645f84e1a4104df997245fa9e10755742` |
| `~/.cache/nts-scratch/1208/counts/flagged-927c-awfy/stdout.log` | `bbf776af9ea4f33dbdf34ac128df150421810e9258c7e5775e9bb1fc1b9d5c49` |
| `~/.cache/nts-scratch/1208/counts/flagged-927c-rest/stdout.log` | `6d9517c1c319422dceff9d8b3f5ba13e12e0f4e9d84fd08ada575c09421e5683` |
| `~/.cache/nts-scratch/1208/review-native-guard/gate-introduction.txt` | `60d5d9a32bb9508dab252b21d91eb7ec38a172b3cf7e38b8fe108df8330472ab` |
| `~/.cache/nts-scratch/1208/review-native-guard/c.tsv` | `076fea57394a723099928a749fa45a840799bd3a4eb75f63724a9f9d1c647a1f` |
| `~/.cache/nts-scratch/1208/review-native-guard/llvm.tsv` | `10d1fecb8c6d8c6b5255906621eb9b60c5620cfb212ca93a20c7feb23d5cd288` |
| `~/.cache/nts-scratch/1208/review-awfy-recovery/core-probe-28ebe2188d50-20261209T095957Z-counts/awfy-bounce.jsonl` | `1a383001ac0f39401281915954398f15cf74ec4c943c3343eb7fcfc36da8d5c3` |
| `~/.cache/nts-scratch/1208/review-awfy-recovery/core-probe-28ebe2188d50-20261209T095957Z-counts/awfy-bounce.repeat.jsonl` | `b818432bd41d517b6860557b2015db5ee59b4ce9c00306d3095a939ec2880289` |
| `~/.cache/nts-scratch/1208/review-awfy-recovery/core-probe-797b0cffee08-20261209T101706Z-counts/awfy-bounce.jsonl` | `35ac03faf1a8e4166e50597360b893f6b504ec168f849b33cebbfc92e6e9bc02` |
| `~/.cache/nts-scratch/1208/1208-attempts-927c10eec4d8.committed.patch` | `659c45e0a74cd915db489a8906d6d9c46c211fdd3a804762590729022bfd8b4a` |
| `~/.cache/nts-scratch/1208/1208-attempts-ae4898abff47.committed.patch` | `4452a390e1c9dc849a5be3d1eaffbc2061c8c2275cc2b509e27690b6f7cf5266` |
| `~/.cache/nts-scratch/1208/1208-count-900e5e6cf861.committed.patch` | `60706f09837d315dd76781857f889e81e0c8f97dd3b78bd96706d2b516228d8c` |
| `~/.cache/nts-scratch/1208/1208-count-99915c45f187.committed.patch` | `489aed5f8b6d010ea7c55bdbaa3e495823ed0dbb0890bb1660209cda20fcd498` |
| `~/.cache/nts-scratch/1208/1208-count-cad7d13dfbe6.committed.patch` | `30af4e54273488c5132db70553c62c15c73c65b04806642410a5f5dfec0fc9e1` |
| `~/.cache/nts-scratch/1208/1208-count-control-1dbce03ab506.committed.patch` | `98341d1fd3c6775985f687686f9726c06d6754e9be7e9cfe2e4de5bae1b24ae6` |
| `~/.cache/nts-scratch/1208/1208-node24-control-0eb0378238e4.committed.patch` | `505535bb172d5c205c8e071584eb16f0b25e81459f038e159ad5df655158c98d` |
| `~/.cache/nts-scratch/1208/1208-sitting-653fb5235a07.committed.patch` | `5c44f2a326ae8689bec9e2e7b0c755684d9b9e5056e4eb4d8efd7739ec664e96` |
| `~/.cache/nts-scratch/1208/1208-sitting-900e5e6cf861.committed.patch` | `c2ec45826d638705d6570fdb739ac685eb102b0cfc291dcdc14bf17029cc2b41` |
| `~/.cache/nts-scratch/1208/1208-sitting-ae4898abff47.committed.patch` | `3ac3dedd023b0ae284ea0a8c247759cbb7ca80b6dd6253422302740a0dc3501a` |
| `~/.cache/nts-scratch/1208/1208-sitting-cad7d13dfbe6.committed.patch` | `ef54702f005da539a221963026d94958dcb95cf4397db25521a469afbbe28a08` |
| `~/.cache/nts-scratch/1208/1208-sitting-control-b72afbf6db91.committed.patch` | `0b5d5cca87a684b55fcb92c028cfa6dc4d4c8d5c916cd882e5484ac663ad1cd8` |
| `~/.cache/nts-scratch/1208/sittings/gaussian-abba-retry/comparison.json` | `55b1b363cd43eee179410a5c40256635b5c6eae6964ee1fc6a6b538d02b95a2b` |
| `~/.cache/nts-scratch/1208/sittings/gaussian-native-attempts/comparison.json` | `598cc4d11df502f15535a03d43f061db8602f4b21f95f49f106695316eae228a` |
| `~/.cache/nts-scratch/1208/sittings/jvm-653fb5235a07/comparison.json` | `c43ee88697b916bd434edb3be5d633941eb0d1d5711484b4988302310a402621` |
| `~/.cache/nts-scratch/1208/sittings/jvm-900e5e6cf861-retry-1/comparison.json` | `6a64fd4a15c3217ab9d47b3f134a362856984745acec116133896667aeccc3e5` |
| `~/.cache/nts-scratch/1208/sittings/jvm-cad7d13dfbe6/comparison.json` | `ba6c47b93b2cded859895a5981cc62c48f9130303cde62943d6f4de821fa0aea` |
| `~/.cache/nts-scratch/1208/sittings/node24-node26/comparison.json` | `7ea50cbcea862160531049a5f5fc844a8e66124692da1d69b4e25ff58239ac50` |
| `~/.cache/nts-scratch/1208/gaussian-review/decision-rule.md` | `5cd14ee740310914d547f774e17159f92ccc3b3f1fc8a18a90c389f5ead77877` |
| `~/.cache/nts-scratch/1208/gaussian-review/archived-controls.json` | `daf0b44bdd0f611e71d85ccce35a128030680199828a81aabbbb7010251a18a6` |
| `~/.cache/nts-scratch/1208/gaussian-review/own-best-control.json` | `3c2fa8e381bdf38b2bbc99ad0852bcf0340514d684e1fb9efbe95eef24afe0d9` |
| `~/.cache/nts-scratch/1208/gaussian-review/comparator-task.json` | `de94e2cb0c6001b1bcc2a35d038cf2611a17ff1d1aef98407dd63e7c2f58a991` |
| `~/.cache/nts-scratch/1208/gaussian-review/native-layout.txt` | `4f119e5857760acf9bbc7199b2a2cea6eb7ed813cee0e4ea58c21ee7031d9273` |
| `~/.cache/nts-scratch/1208/gaussian-review/abba-unit.log` | `64ca9fb4fc96b605ab5916a3f0b769c9aac377f46d80979e3432d0e5987d6f9d` |
| `~/.cache/nts-scratch/1208/sittings/gaussian-abba-retry/first-best/2026-12-15-81d5ce554e65-4ed56ca0c22c45c19bd604911e271790-sitting.json` | `733c63ed868b39fc5463bfe98c598b85fa450771b4d5490948fcb754f6075f55` |
| `~/.cache/nts-scratch/1208/sittings/gaussian-abba-retry/first-flagged/2026-12-15-927c10eec4d8-999a6a590db3481e85764389f010a292-sitting.json` | `c2bb4f3413b8f3240baa6e96721f62fe9ebc663806cb3078990f2c5762a0074b` |
| `~/.cache/nts-scratch/1208/sittings/gaussian-abba-retry/second-best/2026-12-15-81d5ce554e65-700fd28f7f2a460ebfc168edba4487d3-sitting.json` | `b6146b0611d54110eb811402ee556be784530c0ccf2007b9375ca55377916448` |
| `~/.cache/nts-scratch/1208/sittings/gaussian-abba-retry/second-flagged/2026-12-15-927c10eec4d8-a1330445c1a44b73b040004f86aaf665-sitting.json` | `272c2b06472657910d547ab5aa1302ce5dc1b55ff7c899f3f79d3d74b0992671` |
| `~/.cache/nts-scratch/1208/gaussian-attempts/decision-rule.md` | `d1d056801a9124633f233891ee2bb1cf4765652b3ff2cc48ad052bae003b3c8a` |
| `~/.cache/nts-scratch/1208/gaussian-attempts/count-controls.json` | `f6def2a6fb2746b77c9e0970628ef4fc41d49655916d20a35493db0beee188cc` |
| `~/.cache/nts-scratch/1208/gaussian-attempts/receipt-source-audit.json` | `4d9ad7feef34d447c1907d0b7269fc7e66347aec9b39c15572e85c0938e6b389` |
| `~/.cache/nts-scratch/1208/gaussian-attempts/original-elapsed.json` | `d131d8e75c10c190d2be4d18810a0c13de5023434da70be54ae10e1c3c853c1e` |
| `~/.cache/nts-scratch/1208/gaussian-attempts/prepare.log` | `d566b7be98afe67038360bb89640497e9bcc31e2de6d92aaad8286e171744fee` |
| `~/.cache/nts-scratch/1208/gaussian-attempts/replay-unit.log` | `ee1dbf3bc4f626caccbe58f9d78d33544561abed24207088bf1a7633dd7589ff` |
| `~/.cache/nts-scratch/1208/sittings/gaussian-native-attempts/first-best/2026-12-15-14cdec645474-11929fedc0d24b09b2a7b74b5670ea1a-sitting.json` | `a64ec38f75f8b3b19e4889f6f71c077acf774e27e88bfe320f32cf4104c5cd2e` |
| `~/.cache/nts-scratch/1208/sittings/gaussian-native-attempts/first-flagged/2026-12-15-c59a8078312a-936cf07e551b4ebaab94d0fc8a893eba-sitting.json` | `b2b157192438aac31585c15f8f510a63ca64da85caaaaeb2ec7d9413f500864f` |
| `~/.cache/nts-scratch/1208/sittings/gaussian-native-attempts/second-best/2026-12-15-14cdec645474-c9e206e8b9a34e92a728ca28c4dadbe8-sitting.json` | `7c225cc27921567929c0a6ce84c1a84118b532f01102a9fdc65b7a8a10fd023c` |
| `~/.cache/nts-scratch/1208/sittings/gaussian-native-attempts/second-flagged/2026-12-15-c59a8078312a-2cb18dc8f79d4be69db246bea875a3d8-sitting.json` | `ac3fa848728226351e43b3f7d78ca7e7640d9516425a6247ffdd1ca1de1ce16c` |
| `~/.cache/nts-scratch/1208/sittings/gaussian-native-attempts/first-best.log` | `c5c4ed38d98b033cf39eeb8df3612c53e6a8e4d6a64992c0ba45e5fc8c73b333` |
| `~/.cache/nts-scratch/1208/sittings/gaussian-native-attempts/first-flagged.log` | `3e5cdba88bbb8b948fa41dbcfaecabcf1bc4b1d64efc869196e55f581cd2c68f` |
| `~/.cache/nts-scratch/1208/sittings/gaussian-native-attempts/second-flagged.log` | `a42c9ecd9197c947a6f729ca71fd20bdbb222b9c68d9c4d25721aefa45b3db1d` |
| `~/.cache/nts-scratch/1208/sittings/gaussian-native-attempts/second-best.log` | `49018955c45085f8ba5606e9d843f06f9339363dd7d0629f73bb8b722b5015cd` |
| `~/.cache/nts-scratch/1208/sittings/gaussian-native-attempts/native-attempts.json` | `df3a6bbbf7226926e7bcc86a1b42b12aeacab932c311bd237eb2ae5ea0a4559d` |
