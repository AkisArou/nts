# Stage-2 memory analysis against today's placement (#1044)

Every site where `hir::memory`'s home and today's placement (`escape.rs`,
`regions.rs`) disagree, over the three registered corpora, each with its
witness, and the owner of each disagreement. This record supersedes
`results/memory-stage2/713b0f63f/registered-placement-differences.tsv` (the
provisional 11-02 comparison) as the comparison #1045 and #1126 start from;
that file stays as the earlier evidence.

## How it was made

- **Instrument:** `nts regions <config> --compare` projects the analysis's
  own `compare_legacy` result: one row per analysed context of a site, the
  home and reason the analysis gives, the homes of the emitted variants the
  actual post-placement calls reach, and the witness (root, edge, holders,
  multiplicity, obligations and the proofs it rests on). Agreeing contexts are
  counted, not listed. The wire contract is
  `compiler/core/tests/memory_comparison_contract.json`.
- **Corpus run:** `tooling/records/memory-comparison.ts` runs it over
  `tests/memory` and `benchmarks/cases` (`--main --entry work`, benchmarks with
  the gate's project file) and `tests/programs` (their own roots), on C and
  LLVM, NoGC and RC: 5,956 preparations. It ran at tool commit 30202e9c96
  under `admit.ts --key memory-comparison`, with the compiler pinned at
  205dc7d4a483 (binary SHA-256 `e45eef73…a8a7`; `compiler/` and `tooling/cli/`
  are unchanged from that commit to the submitted one).
- **Outputs** (kept scratch, `~/.cache/nts-scratch/1044/corpus-final/`):

  | file | SHA-256 |
  |---|---|
  | `differences.jsonl.gz` (every difference, with its proofs) | `4617be93f1b3eb6eec12e0c1e15606fc4ee65b83f594ea627519380a18a088d1` |
  | `configurations.tsv` (every preparation's status and counts) | `28df31db33404c779c7e6a4c2be043d4f56bdfd529b4ed851416899a64d8baa1` |
  | `causes.tsv` (differences grouped by mechanism) | `25de4f0fd55881c52cac225ae6ca6f305458282e74171ffe964a3d876835b508` |
  | `obligations.tsv` (every obligation, by today's home and detail) | `f2a1f8d8225c456c67f13ea37e55d0a9fd691a4b42bcc9e29efc09c2a457a292` |

  Three whole runs gave these bytes: an earlier tool's run, this one, and a
  third with the final tool at 5995c565be under the same compiler
  (`~/.cache/nts-scratch/1044/corpus-confirm/`, all four files identical).

## Result

- 5,944 preparations compared; 12 unavailable, each for a reason outside
  this comparison: `tests/programs/invalid` does not typecheck by design,
  `jetstream-lebab-wtb` does not typecheck (its benchmark row is
  `BUILD_FAILED` too), and `jetstream-offline-assembler` fails HIR
  verification with `BrokenBase` (#1120).
- 985,302 contexts; 967,608 agree; **17,694 differences in 22 causes**.
  [`memory-comparison-1044.tsv`](memory-comparison-1044.tsv) is the decision
  table: each cause with its counts, owner and explanation.
- Ordinary builds run the solver zero times. `hir::memory`'s
  `normal_preparation_does_not_run_the_memory_solver` counts runs over C and
  LLVM with NoGC, RC and host GC, and `tooling/cli/tests/memory_census.rs`'s
  `ordinary_builds_run_the_memory_solver_zero_times` builds both products with
  the solver trace on and finds no run, against `nts regions --compare` as its
  control, which finds one.

## Explanations

| group | contexts | owner |
|---|---:|---|
| today frame, analysis heap: repeated instances, runtime-root obligation, unbounded growth storage, context budget | 16,812 | #1045 |
| today frame, analysis outside: a weak alias class joins activations that never overlap | 260 | #1391 |
| today frame, analysis outlives its frame through the same joins | 48 | #1391 |
| today frame, analysis outside: `nts_presence_*` helpers and `truthy` are opaque | 100 | #1392 |
| today call-region, analysis heap: no cohort home before stage 3 | 302 | #1126 |
| today heap, analysis frame: legacy conservatism the analysis proves away | 144 | #1045 |
| today heap, analysis frame: Map and Set keys outside the analysis's collector root | 16 | #1393 |
| no emitted body: RC preparation removes three awfy-list functions after the analysis | 8 | none |
| analysis work budget exhausted in ares6-basic's module init (named) | 4 | #1045 |

- **#1045's groups** are proofs the analysis lacks, not defects of today's
  placement. The runtime-root obligation guards an object the cycle collector
  may buffer; frame objects are immortal and never buffered, and NoGC has no
  collector, so today's frame homes there are sound. #1045 either proves each
  site or keeps it on the heap with the reason listed here.
- **`missing_outcome`** never decides a difference today, but it is the next
  obligation under many #1045 sites (`obligations.tsv`): raising body
  outcomes (1,288 contexts) are #1173's, and the unsealed closure, virtual,
  external, body and producer outcomes (3,708) are #1394's.
- **The one unsound analysis home:** a frame object stored as a key in a
  helper-made Map or Set (`nts_map_new`) is not reached from a collector root,
  while the same object in an array of references is. #1393 must land before
  #1045 makes the analysis decide frame homes.
- No group is a defect of today's placement.
