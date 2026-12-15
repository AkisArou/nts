# Own-best benchmark flags from the December 5 nightly

Issue #1419 investigates `clbg-k-nucleotide`, `clbg-fasta` and
`awfy-nbody` in the [December 5 run](../../results/benchmarks/runs/2026-12-05-5b2864d6b990-ec0640360e364813a75d631fa6bec8be.json).
That run measured `5b2864d6b990`. The report published in `44577b9a54`
identifies each backend and comparator's own-best revision. The main arm
uses `49248ecf6493`, the tip when the investigation began.

## Archived timing

The legacy report selected November 12 and 13 for k-nucleotide, November 17
for fasta against Bun AOT and ScriptC, and November 12 for nbody C. The
generated comparator timers and AOT executables differ from December 5.
The reported 8% native rise for k-nucleotide, roughly 12% for fasta and
11.25% for nbody C remain historical observations without timing attribution.
For example, nbody's timer changed from `250e5c0b2d18` to `db75523d88d6`
and its ScriptC executable from `d4e4790dd36b` to `02a199fe7f04`. The legacy
artifact-compatibility problem is tracked in
[#1596](https://github.com/AkisArou/nts/issues/1596).

The timing controls use verified equal checksums, the same workload and input,
machine and harness contract, tool pins, timed command, generated timer, entry
and both AOT executable hashes. The ratio allowance is the greater of 1.05
and the product of the four cell spreads. A timed slowdown also requires the
backend time factor to exceed the greater of 1.05 and the product of its two
cell spreads.

- **K-nucleotide.** From November 24 to December 5, Node fell from 2.084 ms
  to 1.889 ms (−9.32%). C fell from 1.099 ms to 1.081 ms (−1.65%) and LLVM
  rose from 1.067 ms to 1.071 ms (+0.38%). The Node ratio losses on this
  pair accompany a faster Node and backend changes inside the allowance.
  Across matching archived pairs, none exceeds both the ratio and backend
  allowances. [November 24 run](../../results/benchmarks/runs/2026-11-24-d9941ea0f4e8-c3770a55231b4a27ad84b26fa0e3fdac.json)
- **Fasta.** Against the matching November 24 row, Node fell from 1.948 ms
  to 1.848 ms (−5.14%), Bun AOT from 1.211 ms to 1.200 ms (−0.96%), and
  ScriptC from 2.075 ms to 2.046 ms (−1.42%). The incompatible November 17
  pair records ScriptC rising 1.18%. On the matching pair, C rose from
  2.002 ms to 2.085 ms (+4.14%) and stayed within its backend allowance,
  while LLVM rose from 1.990 ms to 2.107 ms (+5.90%) and crossed both
  allowances against Node and ScriptC. The matching November 30 pair also
  shows C up 5.50%, crossing both allowances against Node, Bun AOT and
  ScriptC. The native elapsed-time rises are unexplained by the flat
  counts. [November 24 run](../../results/benchmarks/runs/2026-11-24-d9941ea0f4e8-c3770a55231b4a27ad84b26fa0e3fdac.json),
  [November 30 run](../../results/benchmarks/runs/2026-11-30-56a232013ff8-f3eea9ce82564307a1ee4b7a7a6e9ae7.json)
- **Nbody.** Against the matching November 26 row at `4de56c302544`, C
  moved from 8.497825 ms to 8.507799 ms (+0.12%), below its 5% backend floor.
  Bun JIT moved from 16.459 ms to 16.057 ms (−2.45%) and ScriptC from
  7.521 ms to 7.150 ms (−4.94%). The ratio factors were 1.026 against a
  1.093 allowance and 1.053 against a 1.095 allowance, respectively.
  The original 11.25% native timing rise is unexplained by counts, and
  neither flagged ratio clears its allowance on any matching archived pair.
  [November 26 run](../../results/benchmarks/runs/2026-11-26-4de56c302544-22b9619f772845f382884116c177084d.json)

## Native counts

Release `nts-bench --count` ran on CPU 0 with Clang 23.1.5 and perf 7.3.4-1.
The driver counts retired user instructions per operation after subtracting
the matching empty bracket. The runs used the same six repetitions for
k-nucleotide, five for fasta and one for nbody on both lanes. Each reported
native checksum matches its archived Node result. The header's **1 bp
(0.01%)** band for C and LLVM comes from the 20-run `fib` cohort at
`681114285dcca4bce83aa57231009966429ece8f`, collected on CPU 0 in
`nts-dev` and recorded in [count-bands.json](../../results/benchmarks/count-bands.json).

The November 12 benchmark predates the empty-subtracting driver. A local
instrument port adds the empty bracket and uses the December 5 driver for
the native counts and host checksum. The November 12 compiler, runtime and
three case directories are identical to the archived revision. Its repeat
differed by at most nine retired instructions per operation over the four
native cells. The local December 5 measurements also agree with the
retained full-check probe at the same SHA within four instructions per
operation over all six cells.

Counts are instructions per operation. The original best revisions supply
the count baselines used for the December 5 investigation.

| Row | Backend | Original best revision and count | 12-05 count | Main count | Band | 12-05 count verdict | Main vs. 12-05 |
| --- | --- | --- | ---: | ---: | ---: | --- | --- |
| clbg-k-nucleotide | C | `6a981d6c7bfd` 17,432,319.3, `653fb5235a07` 17,432,360.5 | 17,419,416.2 | 17,283,790.0 | 1 bp | Down 7.40–7.43 bp | Down 77.86 bp |
| clbg-k-nucleotide | LLVM | `6a981d6c7bfd` 17,424,399.2, `653fb5235a07` 17,424,357.8 | 17,411,219.5 | 17,272,393.2 | 1 bp | Down 7.54–7.56 bp | Down 79.73 bp |
| clbg-fasta | C | `d9941ea0f4e8` 24,284,792.8, `a4f323289c9a` 24,284,793.8 | 24,284,792.6 | 24,278,216.2 | 1 bp | Flat | Down 2.71 bp |
| clbg-fasta | LLVM | `d9941ea0f4e8` 24,203,129.8, `a4f323289c9a` 24,203,131.2 | 24,203,130.8 | 24,163,893.8 | 1 bp | Flat | Down 16.21 bp |
| awfy-nbody | C | `6a981d6c7bfd` 134,751,319 | 134,750,924 | 136,250,922 | 1 bp | Flat | Up 111.32 bp, first `bd3db8f354` |
| awfy-nbody | LLVM | `6a981d6c7bfd` 142,001,331 | 142,000,926 | 142,000,928 | 1 bp | Flat | Flat |

## Changes after December 5

The first-parent nbody C boundary is `28ebe2188d50` → `bd3db8f35475`
(#1055), **134,750,949 → 136,250,919 instructions per operation**.
The parent count is from the retained full-check probe and the child count
is from the exact release build in this investigation. The next commit,
`b125dbe2e2bf`, moves the ownership test fixtures and retains the higher
count. Earlier retained probes at `797b0cffee08` and `28ebe2188d50` agree
inside the band.

The generated C for `NBodySystem.createBodies` loses three redundant
retains of immortal frame cells. In the linked C binary that change causes
Clang to reload the array backing pointer at three hot sites in the inlined
`NBody__benchmark`, six executed reloads per step over 250,000 steps.
The December 5 binary holds that pointer in a register. The existing #1055
control restored only those retains and recovered the register-resident
pointer. Removing them from its baseline reproduced the
reloads. The subsequent compiler cause is already tracked in
[#1291](https://github.com/AkisArou/nts/issues/1291).

The first Stage D count pair under #1129, `ee75f1b799b2` → `91520eb95eeb`,
rose from 17,292,915.8 to 17,796,514.7 on C (+2.91%) and from 17,284,718.2
to 17,780,764.8 on LLVM (+2.87%). This change postdates the nightly. The
frozen main endpoint counts k-nucleotide below both December 5 and the
November bests on each backend.

## Evidence

All scratch paths are under `~/.cache/nts-scratch/1419/`.

| File | SHA-256 |
| --- | --- |
| `archived-timings.tsv` | `85c6c62f5b6cd8b4235842f613bb008af667112a7e5b3119c60a3137a83e8da3` |
| `archived-comparator-artifacts.jsonl` | `f4be25ff3f2b189d1e51ee7300e46732ac3bf55df7a53da471179203084a6bb6` |
| `archived-matched-timings.tsv` | `676f1c007c7e1e5a1077f628c7823e1aec12bd7f4476311c2e4a91f85f96e8e2` |
| `endpoint-counts.tsv` | `a996df08632665fc4f0472a08b72ba53baf139710aea4d1f05b8bb5bd8e78257` |
| `count-evidence.sha256` | `e1d4f4eef4275461c9fc4639bfd1a663e69666caf1029fa55054ff6b187278a1` |
| `backport/committed.patch` | `8a5e4373bdf8bd9763d0c35962d22b47bb56555410af3a065e831b2136dd435c` |
| `full-check.sha256` | `b97e307696b72ac1a19ec0e736e5ff1778da2313b56351b5fa3dafff4547f68d` |
| `hot-path.sha256` | `05d9273d7b24c5208847c616df8edc589220fcb7eeab677aef0b660b75b8af22` |
| `nbody-reference.sha256` | `545be3be61b1808eb40eb3940319ac7c26ff78c6481f2b8106a7f59a48d568cd` |
