# Nightly own-best benchmark verdicts, #1268

The November 30 report marked 15 cases SLOWER across comparators at compiler
`56a232013ff8`. The 109 figure counts rendered table rows with at least one pair
flag. Those rows display 453 pair flags, including repeats where a case appears
in multiple groups. There are 400 unique flagged pairs across all row kinds.
[Published report](https://github.com/AkisArou/nts/blob/5f9c9e343ec15ba3da7a403a29673a313e565be5/results/benchmarks/full.md)

The retained run JSON has SHA-256
`11e3d94bc9a55bb6e58213680ae47bd43c60414e615d013b26199704d89a66c7`.
[Published run](../../results/benchmarks/runs/2026-11-30-56a232013ff8-f3eea9ce82564307a1ee4b7a7a6e9ae7.json)

## Host conditions

For each row, load is the mean of the before and after one-minute load
observations. CPU 5 busy share is the change in user, nice, system, IRQ and
softirq ticks divided by the change in the sum of those ticks, idle and iowait.
Pearson correlations use each established row's median current/prior own-best
ratio and its sampled condition. The pooled correlation mixes workloads.
Both signs and the spread across quartiles provide little basis for a load
cutoff. The reserved-core check marked zero rows spoiled. The 15 cases had
4–33 runnable threads at their endpoints, with CPU 5 busy share 0.10–7.94%
and mean one-minute load 4.78–60.52.

| Observation | Pearson r | Median ratio by observation quartile, low to high |
|---|---:|---|
| One-minute load | −0.143 | 1.1045, 1.0728, 1.0657, 1.0687 |
| CPU 5 busy share | −0.014 | 1.0751, 1.0606, 1.0836, 1.0813 |

## Where the ratios moved

The decision table resolves the original report's cited prior run for each of
180 pairs on the 15 cases. The prior run revision prefix identifies that JSON
in the retained run directory. Each timing factor is current time divided
by the time of the same column in that prior run. The ratio change is the
backend factor divided by the comparator factor. The old allowance is the
greater of 1.05 and the product of the four spreads. Calculations used the
unrounded JSON values. [Pair decomposition](nightly-own-best-1268.tsv)

Across the 111 old flags, the median backend factor was 1.097× and the median
comparator factor was 0.975×. The backend time fell on 22 flagged pairs. Using
the full ratio allowance for each factor in isolation, the backend change
alone crossed it in 62 pairs, comparator acceleration alone in 34, both
independently in 8 and their combined effect in 7. A different comparator
build supplied the original reference in 38 flagged pairs.

For `array-from` LLVM, all four ratios crossed their allowances as the
comparators' times fell to 0.426–0.890× their references. LLVM itself ranged
from 0.934 to 1.018×. Per-comparator ratio loss was sufficient to create the
old backend verdict when this happened across all four comparators.

The native count verdict for `56a232013ff8` was a seed with a null base and
115 new C rows and 115 new LLVM rows. The timed cells carry null counts.
The later comparison at `4699d963fef4` recorded the 115 rows afresh per backend
because the driver identity changed. The retained evidence provides no
equivalent instruction counts against the selected historical references.

| Retained verdict | SHA-256 |
|---|---|
| `~/.cache/nts-scratch/1268/count-seed-verdict.json` | `aa237bc617f53acd158d91c121ce15ef7d0edf252ba0315bde15e83f853a7e89` |
| `~/.cache/nts-scratch/1268/count-comparison-verdict.json` | `ecbcb912e1ef33721d9796364efd3cb04564552005c39e3dba9044b7cabfd3ee` |

## Replay

The same-build rule filters the history before selecting the best ratio.
The final rule also requires the backend factor to cross its two-spread
allowance with a 1.05 floor. The old four-spread allowance still determines
ratio loss. Counts below are unique pairs or cases.

| Rule | Established timed pairs, whole run | Flagged pairs on the 15 cases | Cases with backend flags |
|---|---:|---:|---:|
| Original ratio rule | 1,403 | 111 | 15 |
| Same comparator build, ratio rule | 1,403 | 80 | 10 |
| Same comparator build and backend timing evidence | 1,403 | 57 | 6 |

The original and same-build rules found 382 and 274 timed ratio losses
respectively across the entire run. The final rule marks 177 timed pairs
SLOWER and retains the other 97 as ratio losses. Own-best coverage remains
green on C (130/130), LLVM (130/130) and JVM (115/115). The surviving backend verdicts identify
the following timing leads. Resolving their cause requires counts and paired
timings at the compared compiler revisions. The archived measurements alone
leave both code and host effects possible.

| Case | Backend | Backend time increase | Prior run revision prefix |
|---|---|---:|---|
| `checksum` | C | 8.5% | `fded76fbd420` |
| `growth-grown` | C | 10.2% | `a4f323289c9a` |
| `erasure-stored-unknown` | C | 15.1% | `1f1c6d675717` |
| `str-index-of` | C | 11.6% | `a4f323289c9a` |
| `str-index-of` | LLVM | 9.8% | `a4f323289c9a` |
| `clbg-mandelbrot` | LLVM | 9.6% | `312ea438435f` |
| `closure-merge` | JVM | 12.8% | `1f1c6d675717` |

The 65 focused tests, production replay and report regeneration are logged
at `~/.cache/nts-scratch/1268/proof.log` with SHA-256
`91082b84c6e60254fc68e92927bf06caf5274949a04e9da14e9454b18b9e05fd`.
