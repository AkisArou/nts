# November 30 benchmark timing leads

The paired replay reproduced none of the seven threshold-crossing timing
gaps at `56a232013ff8`. The glibc control measured a smaller timing effect
on both `str-index-of` backends. The rest of the historical gaps remain
unexplained. The archived nightly and own-best rows have the same workload
identities and matching 64-bit checksums. The ratios compare the nightly
backend’s own time with its reference backend’s own time.
[#1268’s nightly decomposition](nightly-own-best-1268.md)

## Instruction counts

Each revision’s release `nts-bench --count` rebuilt the case at its
committed source in the same private snapshot directory. All native leads
produced counts and passed the node checksum check. The replay used CPU 0
with Clang 23.1.5 throughout. The adaptive count driver counted each saved
native artifact three times per endpoint with instruction-calibrated empty
subtraction. The table gives median net user instructions per operation.

| Case | Backend | Own-best revision | Own-best instructions/op | Nightly instructions/op | Nightly / own-best |
|---|---|---|---:|---:|---:|
| `checksum` | C | `fded76fbd420` | 28,187 | 28,187 | 1.000000 |
| `growth-grown` | C | `a4f323289c9a` | 684,651 | 684,647 | 0.999994 |
| `erasure-stored-unknown` | C | `1f1c6d675717` | 462,404 | 462,400 | 0.999991 |
| `str-index-of` | C | `a4f323289c9a` | 185,605 | 185,605 | 1.000000 |
| `str-index-of` | LLVM | `a4f323289c9a` | 186,117 | 186,117 | 1.000000 |
| `clbg-mandelbrot` | LLVM | `312ea438435f` | 23,068,452 | 23,068,442 | 1.000000 |

The native counts all stay within the 1 basis point repeat band.
[Count bands](../../results/benchmarks/count-bands.json)

For `closure-merge` JVM, five samples per revision ran on CPU 0 with
Corretto 21.0.5. Each sample used 2,048 warmup iterations in both brackets
and subtracted the empty bracket from 2,048 measured operations. All
brackets returned the archived checksum. Counts are net user instructions
per operation.

| Revision | Median | Sample range | Max/min spread |
|---|---:|---:|---:|
| Own-best `1f1c6d675717` | 73,970.50 | 72,141.11–75,325.18 | 1.04414 |
| Nightly `56a232013ff8` | 73,807.52 | 73,726.26–75,794.25 | 1.02805 |

The matched-work median ratio was 0.997797, within the observed repeat
spreads. The JVM brackets include HotSpot compilation and runtime activity.
The earlier adaptive run gave a descriptive ratio of 1.026984. It used
1,364–1,371 warmup and counted iterations at the reference and 512–1,355
at the nightly, giving HotSpot different amounts of work to tier up.

## Paired timings

One `with-lock.sh --wait --key bench-session` acquisition held CPU 4 for
all timing arms. Each process used the benchmark’s normal timer and
returned the archived checksum. Six nightly launches per lead alternated
with own-best launches. Each nightly launch was bracketed by reference
launches. The repeat spread is the product of the two arms’ max/min
factors. The bracket interval uses each nightly time divided by the mean
of its two adjacent references. On CPU 5, user and nice time accounted
for at most 1% of each accepted launch's tick window. The sitting
retained 343 launches and excluded 25 from the estimates for sibling
activity. The one-minute load and CPU 5 maxima below describe accepted
launches in the two primary arms.

| Case and backend | Archived ratio | Paired ns/op, own-best → nightly | Paired ratio | Bracket ratio range | Repeat spread | Load | CPU 5 max | Historical attribution |
|---|---:|---:|---:|---:|---:|---:|---:|---|
| `checksum` C | 1.0852 | 5,422.97 → 5,447.37 | 1.0045 | 0.9962–1.0049 | 1.0992 | 11.33–15.66 | 0.00% | Unresolved |
| `growth-grown` C | 1.1017 | 176,375.55 → 176,339.99 | 0.9998 | 0.9984–1.0036 | 1.0171 | 15.66–110.63 | 0.00% | Unresolved |
| `erasure-stored-unknown` C | 1.1508 | 77,814.79 → 77,818.41 | 1.0000 | 0.9991–1.0006 | 1.0059 | 110.63–132.48 | 0.00% | Unresolved |
| `str-index-of` C | 1.1164 | 10,395.34 → 10,516.19 | 1.0116 | 0.9994–1.0155 | 1.0388 | 132.48–151.30 | 0.00% | glibc effect, remainder unresolved |
| `str-index-of` LLVM | 1.0982 | 10,418.03 → 10,460.77 | 1.0041 | 0.9866–1.0181 | 1.0577 | 151.30–155.30 | 0.00% | glibc effect, remainder unresolved |
| `clbg-mandelbrot` LLVM | 1.0957 | 2,757,692.12 → 2,768,602.29 | 1.0040 | 1.0000–1.0062 | 1.0176 | 150.04–155.75 | 0.00% | Unresolved |
| `closure-merge` JVM | 1.1281 | 2,974.68 → 2,969.34 | 0.9982 | 0.9913–1.0191 | 1.0409 | 149.00–150.04 | 0.88% | Unresolved |

Each primary ratio falls inside its measured repeat spread and below the
1.05 floor. For each lead, the fastest accepted launch across all replayed
reference arms was 4.0–15.8% slower than the archived own-best. For
`growth-grown` C, the archive had 157,479.07 ns/op and the fastest replay
was 174,394.19 ns/op. The stock control reran only the nightly endpoint
after the paired trials.

`closure-merge` emitted identical program and harness
classes at both revisions. The runtime JAR changed, with identical
bytecode for the hot `NtsRuntime.toInt32(double)` call. Every timed
JVM launch finished warmup on Corretto 21.0.5. The paired range overlaps
1.0, while the archived own-best’s 2,648 ns/op is below all of its
paired replays.

## Host toolchain controls

The archived references for `checksum`, `growth-grown`, both
`str-index-of` backends and `clbg-mandelbrot` used Clang 23.1.3.
The November 17 package upgrade installed Clang 23.1.5 and updated glibc
2.44 from package revision r50 to r78. The five respective reference
executables were rebuilt from their exact source revisions with the
archived Clang and LLVMgold packages. Their archived-loader arm ran the
same executable with glibc r50. All arms ran on kernel 7.3.4-arch1-2.
The November 30 native executables retained by the nightly served as
an additional timing arm. The retained JVM classes and JAR matched
the rebuilt nightly bytes.

| Case and backend | Both revisions built with Clang 23.1.3 | Retained nightly / rebuilt reference with current toolchain | Retained nightly / rebuilt reference with Clang 23.1.3 and glibc r50 |
|---|---:|---:|---:|
| `checksum` C | 0.9925 | 1.0050 | 1.0161 |
| `growth-grown` C | 0.9996 | 1.0003 | 1.0002 |
| `erasure-stored-unknown` C | — | 1.0001 | — |
| `str-index-of` C | 1.0091 | 1.0077 | 1.0423 |
| `str-index-of` LLVM | 1.0038 | 1.0052 | 1.0408 |
| `clbg-mandelbrot` LLVM | 1.0036 | 1.0028 | 1.0031 |

The Clang 23.1.3 count comparisons also stayed within 1 basis point.
For `str-index-of`, the reference executable’s median moved from
10,050.47 to 10,404.06 ns/op on C and from 10,061.92 to 10,414.22 ns/op
on LLVM when run with the current glibc in place of r50. Normalizing
each launch to its adjacent reference samples gives increases of 3.2%
and 3.6%, respectively, from switching the glibc loader and libraries
with the same executable. The linked search helper calls glibc’s
`memchr` and `bcmp`. The retained nightly’s median gaps against the
archived-userland controls are 4.2% and 4.1%, below the archived 11.6%
and 9.8%. The remaining historical gaps are unresolved.

## Retained evidence

Paths below are relative to `~/.cache/nts-scratch/1274`.

| Artifact | SHA-256 |
|---|---|
| `common-driver/comparisons.json` | `3075f1f01abe026295058dcffb01b15d35b6cca1a2e6a53a9530585402405007` |
| `fixed-jvm/comparison.json` | `3990b42f271d2c8d8ab6ee21f67d5ff2cf653df4d8acbf334b1c84d73ea4324b` |
| `fixed-jvm.py` | `4fbb7685e5c819b2bf42b511f93453e67755ddfe5a9bc3b87f3c76788e128bf6` |
| `sittings/paired-20261201/paired/paired.json` | `5a73b4a82048cefe3ff61ecddc27ff3e9c44755d806145155bf5e447206f9961` |
| `sittings/paired-20261201/nts-bench/2026-12-01-56a232013ff8-ab8ebb6417e243e8917ea124871d6fb0-sitting.json` | `edbf80e1800c085a4841fbf55423954122958199a3d2f4d07506a58ecfa3dbf7` |
| `sittings/paired-20261201/nts-bench/full.md` | `ec994fabe060f1602918ad3115e55be6cd90a7111c702df03d1cc98a502acc36` |
| `endpoint-evidence.sha256` | `88c9363a7e91ee05129d060e88ada6955d0c759d8b868e85912743cbd518b01c` |

The manifest binds the runner commits and binaries, raw count brackets,
archived toolchain package digests, retained nightly artifacts and timing
launches. The evidence check verified all seven case/backend joins, the
counts and spreads, every checksum and the replayed artifact hashes.
The stock nightly runner ended the same lock acquisition with an
`nts-bench --sitting` control at `56a232013ff8`. It exited 0 and sealed six
unspoiled rows, with all seven lead cells verified.

