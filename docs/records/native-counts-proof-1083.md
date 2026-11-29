# What a per-main native count costs, and how steady its rows are (#1083)

The question: the cost per main of the full check's `native-counts` core
step (nts C and nts LLVM, every benchmark row), against the core run's own
cost, and whether the recording path reopens its records at the exact
revision it measured. The owner's approval of #1083's design asked for
both, and for LLVM's place to be decided from the cost.

## Conditions

- Measured on 2026-11-29 from pool tree 22, at the branch's own commits
  `0b4213bd2b6a` and `92bccb888793`, both main `41442450c2` plus #1083's
  tooling. Neither touches the compiler or runtime.
- `nts-bench` was built in the `nts-dev` profile. #1082 showed that its
  programs are byte-identical to release.
- Each run used `node tooling/bench/native-counts.ts`, 8 rows at once, in a
  systemd unit at nice 19 and CPUWeight 20, on `taskset -c 0-3,6-31`, so
  CPUs 4–5 were untouched. The machine was shared with other agents' builds
  and tests throughout, and one unrelated agent job was OOM-killed during the
  second run. The step's memory was reserved in the machine ledger at agent
  rank.
- Raw evidence is in kept scratch `~/.cache/nts-scratch/1083/validation/`:

  | Evidence | File | SHA-256 |
  |---|---|---|
  | Seed at 0b4213bd2b6a, log | `seed-0b4213.log` | `950c54ca8171a387fbd26b8b35da73e345de97c55d732382f5f0c1851025cf5d` |
  | Its accepted C rows | `counts-0b4213/0b4213…/c.tsv` | `26504f52b0de51f8ffe4176f8a07c9605b951bea39716c0ad1b68874e42aeab1` |
  | Its accepted LLVM rows | `counts-0b4213/0b4213…/llvm.tsv` | `c57f9e01c6a0d71935cdad3fcf0026408927856f7b6795b789eeef8b91374e0b` |
  | Seed at 92bccb888793, log | `seed.log` | `d55207e661dced1463f2ee92ce31483400d0de7cc2fb16ff3748082b5c4deeb9` |
  | Its accepted C rows | `counts/92bccb…/c.tsv` | `fbda3c929bd630f341e4b247122100afb09f463e14ca317d882bfdea3f8e53bf` |
  | Its accepted LLVM rows | `counts/92bccb…/llvm.tsv` | `80100aff71f3054a02a6ae17171a9cc762a83d973e696355bf23341864a34952` |
  | Comparison against that seed, log | `compare.log` | `d610bf539220dd1f9eb3d62a6fdb3dbcf4a6d53a46640c753e443ea8da89b6ad` |
  | Its verdict | `run-compare/native-counts/verdict.json` | `a1d17d91b8eb03e3bca19f426691d185950a0edd7b07c30c23fc42cce13daca0` |

  The per-column CPU split is `split.py` in the same folder, read over each
  run's `rows/*.phases.json`.

## Cost per main

| Run | Wall | CPU | Peak memory |
|---|---:|---:|---:|
| Seed at 0b4213bd2b6a (unit total) | 1228 s | 3876 s | 5.7 GB |
| Seed + comparison at 92bccb888793 (one unit) | 1149 s + 1293 s | 7468 s for both | 5.7 GB |
| The last green core run, for scale (`core-927c10eec4d8`) | 1912 s | 27,533 s | — |

So one count of both backends adds about 14% of the core's CPU. At 8 rows at
once it finishes in less than the core's own wall time, and the core runs
it beside its other steps.

### Where it goes (seed at 0b4213bd2b6a, CPU s from the phase records)

| Part | CPU s |
|---|---:|
| nts C: clang compile and ThinLTO link | 813 |
| nts LLVM: clang compile and ThinLTO link | 492 |
| node, the uncounted checksum oracle | 197 |
| nts C: preparation and emission | 191 |
| nts LLVM: preparation and emission | 70 |
| nts C: the count | 40 |
| nts LLVM: the count | 40 |

The phase records attribute 2549 CPU s of the unit's 3876. The rest is
shared: the in-process checker and capture, build supervision, each row's
nts-bench setup, and the step's identity reads. LLVM's own share is about
600 CPU s, roughly 16% of the step. LLVM does not double the cost; the
coordinator decided it stays.

## Rows counted

Of 187 benchmark cases, 15 are launch rows, which are never counted. The
others are refused, fail to build (the standing failures #1082 listed), or
time out building (jetstream-ai-astar, 784 s). 115 rows counted on each
backend. In the second seed, LLVM's module-loop-plain failed with
`count driver: invalid one-operation net instructions`: its one-op
calibration came out non-positive at 10 instructions per op. That is #992's
defect, now widened to every column. nts-bench had reported it as the
column's runtime abort. It now exits with the driver's instrument status and
holds instead.

## Repeatability

The three runs, compared row by row per op:

| Backend | Rows in all runs | Within 1 bp | Largest steady spread | Outside the band |
|---|---:|---:|---:|---|
| nts C | 115 | 114 | 0.57 bp (event-state) | symbol-keyed-map: 472071, 525322, 512042 per op (1128 bp) |
| nts LLVM | 115 | 114 | 0.27 bp (upcast) | symbol-keyed-map: 518164, 504837, 504837 per op (264 bp) |

symbol-keyed-map keys its map by symbol address, so its work depends on
where the allocator places the symbols. With the 1 bp band it would rise
or drop past the band at random. That is why the step counts every moved row
again: a move decides only when its repeat agrees with the first count
inside the band, and otherwise the row is unsteady, named, and keeps its
base row; one unsteady on three consecutive accepted revisions is red by
name. symbol-keyed-map's address dependence is #1178. In the comparison run, symbol-keyed-map's C count dropped 252.8 bp
against its seed and was recorded. That run predates the repeat rule.

## The records reopen at their revision

The seed at 92bccb888793 was accepted through `counts.ts`'s `acceptCounts`
into an owned store, and read back with `readSnapshots`: revision
`92bccb888793d42c3b5229687757b8973c9f77b6`, 115 C rows and 114 LLVM rows.
The comparison run then used `--base` on that directory and was green.
On C, 114 rows were kept inside their band and symbol-keyed-map dropped; on
LLVM, 114 were kept and module-loop-plain, which the seed had missed, was
recorded as pending. None rose, was lost or held.

## After #992: one seed and a comparison at the rebased commit

#992 grows the count driver's probe until its net is ten times its empty
bracket. #1083 was rebased onto main `28f18d48bb`, which carries it, and
proved again at `5ae81112ad36` with the same method: one unit, 8 rows at once,
`taskset -c 0-3,6-31`, nice 19, CPUWeight 20. A changed `count-driver.ts`
changes every row's driver identity, so the seed was taken fresh. The machine
was memory-tight throughout, with another agent's gate run and the nightly
benchmark sitting beside it.

| Run | Wall | Result |
|---|---:|---|
| Seed | 1281 s | accepted: 115 C and 115 LLVM rows, reopened at `5ae81112ad360b6ed26299144a3125d730a2ac8c` |
| Comparison against it | 1212 s | green: C 114 kept and 1 unsteady; LLVM 115 kept; none rose, lost, held or pending |

The whole unit used 7595 CPU s over 2494 s wall, with a 6.1 GB peak.

- module-loop-plain, which failed its LLVM count in one of the two seeds
  before #992, counted on both backends in both runs: 99,992,690 and
  99,992,687 net instructions over 9,999,268 repetitions, about 10 per op.
- The unsteady row is symbol-keyed-map on C (#1178). It went from 472069 to
  512047 per op, and its repeat counted 472066. It was named and its base row
  kept, which is what the repeat rule is for.

Raw evidence is in kept scratch `~/.cache/nts-scratch/1083/validation-rebased/`:

| Evidence | File | SHA-256 |
|---|---|---|
| Seed, log | `seed.log` | `5979988b236f605f44f0f7234a2ca50fb979e996e3b89a35409e541662e88260` |
| Accepted C rows | `counts/5ae811…/c.tsv` | `ae8cc55095da500664110a890683b39ffedaf22536d4570811d4d1c30cb2d580` |
| Accepted LLVM rows | `counts/5ae811…/llvm.tsv` | `f956cc5ae201ce5309c99627262f3af6fb2ab3565865fe8977a3239718b072be` |
| Comparison, log | `compare.log` | `434cccb41b8da5c6d2e3aee7b10e98bb62a14f3d9c4c0f061f9513ff915ca2d2` |
| Its verdict | `run-compare/native-counts/verdict.json` | `2a7b0a63dee56ac8e30776960736ddad7bc5c3e5e63283e7a1c345e085e8e56a` |
| The script | `proof.sh` | `8c9818c29fe47fd7766575cbba6a03f8af15ff8e79f02b17a7222b9c5a32612e` |
