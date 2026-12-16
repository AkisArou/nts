# Peak RSS of the native k-nucleotide launch rows

The owner accepted the peak RSS increase on 2026-12-17 in
`rss-1581-k-nucleotide-accept` for #1581. On C the first landing moved the
16,384 row from 21.76 to 23.49 MB and the 32,768 row from 40.57 to 43.21 MB.
LLVM showed the same increase. The native string layout stays as approved
on December 5. The follow-up will avoid materializing a substring for a
Map lookup when the key is not stored. [Decision](notebooks/decisions-log.md#accept-the-k-nucleotide-peak-rss-rise-12-17)
[#1653](https://github.com/AkisArou/nts/issues/1653)

## Peak bytes

The December 14 nightly exceeded the 1.05 own-best allowance against Node
on both native backends. At 16,384 the Node-relative ratios grew by 1.06939×
on C and 1.06764× on LLVM. At 32,768 they grew by 1.06073× and 1.06241×.
The compiler's absolute peak grew in all four comparisons. The published
Node medians were 111,456,256 and 111,595,520 bytes at the 16,384 best and
nightly, and 130,064,384 and 129,531,904 bytes at the 32,768 best and nightly.
[December 14 report](https://github.com/AkisArou/nts/blob/5a1295062675/results/benchmarks/full.md)

The larger changes against Bun JIT also reflect a lower comparator peak.
With the same Bun executable, its 16,384 peak went from 68,038,656 to
56,156,160 bytes and its 32,768 peak from 89,001,984 to 77,504,512 bytes.
[November 27 Bun JIT best](../../results/benchmarks/runs/2026-11-27-0cd07c4baf18-fd2c4e9c08e84cdb8985aee8fc3a0141.json)

Each cell gives the median of 21 per-process `wait4` peak RSS readings in
bytes, followed by Q3/Q1 in parentheses.

| Compiler | Sitting | 16,384 C | 16,384 LLVM | 32,768 C | 32,768 LLVM |
|---|---|---:|---:|---:|---:|
| [`56a232013ff8`](../../results/benchmarks/runs/2026-11-30-56a232013ff8-f3eea9ce82564307a1ee4b7a7a6e9ae7.json) | Published | 21,729,280 (1.00264) | 21,762,048 (1.00264) | 40,607,744 (1.00253) | 40,566,784 (1.00253) |
| `56a232013ff8` | Clean-pin repeat | 21,753,856 (1.01055) | 21,753,856 (1.01093) | 40,574,976 (1.00131) | 40,570,880 (1.00111) |
| [`5b2864d6b990`](../../results/benchmarks/runs/2026-12-05-5b2864d6b990-ec0640360e364813a75d631fa6bec8be.json) | Published | 21,716,992 (1.00189) | 21,733,376 (1.00679) | 40,566,784 (1.00101) | 40,566,784 (1.00192) |
| `5b2864d6b990` | Clean-pin repeat | 21,942,272 (1.01169) | 21,737,472 (1.00302) | 40,583,168 (1.00172) | 40,579,072 (1.00091) |
| [`ab4736a5985a`](../../results/benchmarks/runs/2026-12-14-ab4736a5985a-009906f1ad894fb0b334e53115aafd18.json) | Published | 23,252,992 (1.00406) | 23,232,512 (1.01373) | 42,897,408 (1.00076) | 42,921,984 (1.00105) |
| `ab4736a5985a` | Clean-pin repeat | 23,273,472 (1.00353) | 23,261,184 (1.01031) | 42,913,792 (1.00105) | 42,921,984 (1.00095) |

With the same Node launches as the denominator, the repeat's nightly
ratio rose by 6.07% on C and 7.01% on LLVM at 16,384 against the December 5
pin, and by 5.76% and 5.80% at 32,768 against the November 30 pin.

The first raising landing was `91520eb95eeb` (#1129, strings stage D).
The clean pins immediately before and at that landing reproduce the step.
The revert at `6a3c05a54075` preceded the December 6 nightly, whose native
peaks were back near the historical bests. Stage D returned at
`9760f2915335` and the December 7 nightly was high at both sizes.
[`91520eb95eeb`](https://github.com/AkisArou/nts/commit/91520eb95eeb8cae78d5cf5c3d4f5b98e6549cfb)
[`6a3c05a54075`](https://github.com/AkisArou/nts/commit/6a3c05a54075190c7a5ae1b68702e33b0e3ba4bf)
[`9760f2915335`](https://github.com/AkisArou/nts/commit/9760f2915335297ecabf171f0f43e0573475015e)

| Replayed clean pin | 16,384 C | 16,384 LLVM | 32,768 C | 32,768 LLVM |
|---|---:|---:|---:|---:|
| `ee75f1b799b2`, first landing's parent | 21,757,952 (1.01131) | 21,741,568 (1.01189) | 40,566,784 (1.00081) | 40,574,976 (1.00071) |
| `91520eb95eeb`, first landing | 23,494,656 (1.01001) | 23,539,712 (1.01036) | 43,212,800 (1.00142) | 43,204,608 (1.00161) |

Each repeat used the same benchmark sources and `app.cli` configuration,
then rotated the compiled products, Node v26.13.0 and `/bin/true` in the
same sitting on CPU 16. The historical workload identities match.
Every warm-up and measured workload launch agreed with Node. The stdout SHA-256
prefixes were `532cb0e0840f6e52` at 16,384 and `bc379e9ae43677b6` at 32,768.
The replays measure bytes. The nightly supplies the ranked timing and
growth observations.

## Allocation site

Stage D added an eight-byte data pointer to native strings so inline
strings, literals, retained slices and adopted strings share one read
path. It moved inline units from byte 28 to byte 36. The reference-counted
allocator rounds objects to 16-byte classes. At these input sizes the
sequence backing exceeds 64 KiB, so the stage D retention rule copies
short keys from the sequence instead of pinning it. For the 12- and
18-unit keys, that moves the copied object from the 48-byte class to the
64-byte class, before the common reference-counting prefix. Two- and
three-unit keys likewise move from 32 to 48 bytes.
[December 5 layout decision](notebooks/decisions-log.md#the-string-data-pointer-is-the-final-layout-12-05)

The reference-counting census runs `work` once with each launch size through
the clean #1129 base and candidate pins `6356c96fa42c` and `dff684d9bd1d`.
The same site in both manifests is the `substring` in `baseCounts`. The table
gives C peak *reserved* bytes, including recycled blocks. LLVM reports the
same site peaks and allocator-wide totals within two bytes. Per-site and
allocator peaks can occur at different points in the run.

| Input | Substring allocations, both arms | Site peak reserved bytes, before → after | Allocator peak reserved bytes, before → after | Site delta / total delta |
|---|---:|---:|---:|---:|
| 16,384 | 491,481 | 5,242,096 → 6,810,864 | 15,813,904 → 17,415,368 | 1,568,768 / 1,601,464 (98.0%) |
| 32,768 | 983,001 | 8,955,632 → 11,452,848 | 30,069,552 → 32,625,848 | 2,497,216 / 2,556,296 (97.7%) |

The Map backing counts and capacity charges stayed equal. The growing
storage site makes 53 allocations totalling 27,721,824 bytes at 16,384
and 55 totalling 54,984,800 bytes at 32,768 in each arm. The extra bytes
come from larger materialized keys and the allocator blocks they use.

An independent count of first insertions and repeated keys in the same
FASTA sequence reconciles with the native substring census. The cached
one-unit lookups make zero allocations.

| Input | Materialized transient keys | Materialized keys stored in a Map |
|---|---:|---:|
| 1,000 (throughput seed) | 16,995 | 12,966 |
| 16,384 | 324,006 | 167,475 |
| 32,768 | 700,560 | 282,441 |

The count acceptance in `8a7ae08b7f7b` sets ceilings of 17,669,265 C and
17,651,911 LLVM instructions per operation at the throughput seed. It records
the instruction cost accepted with the layout. The December 17 decision
accepts the measured RSS cost. [Native count acceptance](https://github.com/AkisArou/nts/blob/8a7ae08b7f7bfdbf674dc86d116ccd16cc716b39/tooling/records/native-count-acceptances.json#L161-L182)

The fresh `nts-bench --count clbg-k-nucleotide` control at seed 1,000 agreed
with Node and measured 17,283,789.5 C and 17,272,392.5 LLVM instructions per
operation, with six counted repetitions on each backend. The checksum for
`throughput-counts.jsonl` is in the [raw evidence](#raw-evidence).

## Raw evidence

Paths are relative to `~/.cache/nts-scratch/1581/`. The sitting files
include clean-pin provenance, every launch, and the min and max peaks.
The census checksum manifest covers the raw counters, site manifests and
pin provenance.

| Path | SHA-256 |
|---|---|
| `published-peaks.json` | `209a25d773ecc3c9d7a1616c6ef91c9150d06c0d78e3759f921be772c1d9887b` |
| `16384-ab4736a5985a-ee75f1b799b2-91520eb95eeb.json` | `c4c1a2578c832dfd81d0dd98c9af9106371b3a3e4aca0d2e486ac0992a41f143` |
| `32768-ab4736a5985a-ee75f1b799b2-91520eb95eeb.json` | `babe0aa9ce3ec7c80f72024a7b250c833a8971f595c4b8a7cc73306004794cc5` |
| `sized-census.SHA256` | `7349481b6b1b6bdb043d67e40cd4a60e7a513db5fe8425b17fd1d2f3752493bd` |
| `key-count.jsonl` | `9755e0a6b149d9e5833a8f0c33bab0e56d1a3c80d5414991eb41a2457079ea38` |
| `16384-56a232013ff8-5b2864d6b990-ab4736a5985a.json` | `4e834f20398051a0b4e6c343af8009181d289af95cb6a9c0809ee7763a3d7b2a` |
| `32768-56a232013ff8-5b2864d6b990-ab4736a5985a.json` | `2885488b73c1cc22391dbd6f6d9f16813b1d3607e40fa2f45ddddab4bd4103bf` |
| `throughput-counts.jsonl` | `839043abc658695a8c9d9f30a882b7cde2e72666fa28d6a457304425334794ca` |
