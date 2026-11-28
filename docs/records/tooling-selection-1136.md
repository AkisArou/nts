# Tooling selection by reach: replay over the commits since 11-09 (#1136)

#1136 slice 1 changes what a change owes:

- Clippy, rustfmt and the Rust tests are owed only by a Rust input.
- The `tooling` step runs the test files the change reaches, minus the slow list.
- `gate-inputs` runs after landing.

This record replays that rule over every commit on `main` since 2026-11-09 that
touches `tooling/`: 1,267 commits.

**Method.** The tree was built once, at the slice's code (`ca52e7e350`). Each
commit's changed paths (`owed.mjs --commit` semantics, with content precision)
were then asked of `owed()`, `gateSteps()` and `toolingOwed()`.
The landing scope is `toolingScope()` with the checked-in slow list on both
sides. So each row is today's rule applied to that commit's paths, not that
commit's own rules. A path that no longer exists keeps whatever the rules give
it today.

- Raw rows: `~/.cache/nts-scratch/1136/replay/rows.tsv`, sha256
  `446b7926b94d2efa6f5de36351f8cecb30b4a87c2a94f30abe8e0dfbfd54edce`.
- The replay script: `~/.cache/nts-scratch/1136/replay/replay.ts`, sha256
  `cde062b809d19300f0178024177efaff991f9aa012727b7f3ada10709d6a4369`.

"Tooling-only" means every path is under `tooling/` and none is a Rust input
(`rustInput()` in `owed.mjs`: no Cargo package directory, `.rs` or Cargo file).
The decision table is [`tooling-selection-1136.tsv`](tooling-selection-1136.tsv). Its columns:

- `kind`: `tooling` (tooling-only) or `other`;
- `files`: test files run at landing (`all` is the whole suite, `none` is no tooling step);
- `commits`;
- `tests`: commits that owe the Rust tests;
- `rust`: commits that owe any Rust step.

## Results

| | tooling-only | other |
|---|---|---|
| commits | 661 | 606 |
| owe the Rust tests | 284 | 533 |
| owe the whole tooling suite | 337 | 353 |
| narrowed to a file list | 324 | 202 |
| median files run at landing, when narrowed | 6 | 10 |
| 90th percentile, when narrowed | 17 | — |

Before this change, every one of these commits owed clippy, the Rust tests,
rustfmt and `gate-inputs`, and every `tooling` step ran the whole suite (372
files).

Under the rule, 293 of the 661 tooling-only commits run 1 to 20 test files.
284 still owe the Rust tests, through two routes:

- **Through a declaration's imports.** `rust-runtime-inputs.json` declares
  imports such as `tooling/differential/oracle-emit.ts`,
  `tooling/gate/active-command.ts` and `tooling/census/project.ts`, and their
  import closures reach the shared gate modules.
- **Through compilation.** 135 of the 284 also owe clippy and rustfmt because a
  crate compiles the changed file in with `include_str!`.

**Why half still owe the whole suite.** A path the tooling runner reaches owes
the whole suite, as designed: a runner change can change how every file runs.
That closure is 191 tracked files, about half the gate's shared modules (the
oracle, disk, ledger, scope and bootstrap modules the runner imports).

The alternative is to let a path the runner reaches owe the runner's own tests
plus the files that reach it. Measured over 1,264 commits (rows sha256
`a0cf680505d2c54b0d788d7efb5dee58e52b4dc37b42306d38a8c2ee3fad5144`), it left
65 of 658 tooling-only commits on the whole suite, with a median of 14 files.
It was not kept: a runner fault that only some files expose would land
unproved. Narrowing the runner's closure, so that it imports less of the gate,
is the cause to fix.

## Control: the step map before and after

The control compares `main` (`f1829c2d69`) with the slice's code
(`ca52e7e350`). Each was prepared as a committed tree and evaluated with its
own `owed.mjs`. The landed commit differs from `ca52e7e350` only in this record
and its table. Raw output and scripts are in `~/.cache/nts-scratch/1136/control/`:

| file | sha256 |
|---|---|
| `base.json` | `54d5ce2ac95a08e18a0312afdcfd2ee1d4a8fea344ac04f185c11fe16d1874d9` |
| `tip.json` | `abb3f5e87d21b7b1ccd0edb2488f8c9c0533b62fc5ef2207ea60fd4659a6c522` |
| `paths.txt` | `f9ac8535a3c45b714414211a38c35abb61bc631a488c2436333ede600a47829a` |
| `run.log` | `652735e7c8c87e3f37080922d0e03bc27b268c58a4ffc0ed191486e21512bec6` |
| `compare.txt` | `7e606eeb22366bf956366192731779fbe5209e206a7ede32f775a32a6bbfa22e` |
| `run.ts` | `dd7d2a5db82bf8f0e55ec9a244a479ed1c52541b504c198047d300fcfe9976cf` |
| `dump.ts` | `4504b37d87d02fae739dd3cf06a7dfcba86125571cb7285b3b98cd3fbcb0ce00` |
| `compare.ts` | `24abf30c8098e6877bd7c8856245d9d481fcfd1672756e1fc7f1b3ac57891ab3` |

- **The step map.** `stepInputs()` holds 29,263 inputs. Leave out the `tests`,
  `doctests`, `addons` and `services-smoke` columns, which the slice changes on
  purpose, and only the 5 files the slice adds differ. One of them is
  `test-code.ts`, the lint's import-free path predicate: `owed.mjs` imports it,
  so the steps that run `owed.mjs` (`gate-inputs`, `integrity`, `rust-inputs`)
  reach it, and so does the tooling runner. The lint itself and its reviewed
  list keep their old reach. The per-entry walk keeps every other step's reach.
- **What owes the Rust tests.** This is `owingByReach(…, 'tests')` over the
  8,929 tracked paths under `tooling/`, `runtime/`, `compiler/`,
  `benchmarks/`, `results/` and `build/`.
  - On `main`, 7,095 owe them; on the slice, 7,629.
  - Two paths are lost, `tooling/gate/tooling-slow.json` and
    `tooling/gate/test-code.ts`. Neither exists on `main`, where both owed the
    full gate.
  - 536 are gained, all runtime paths (`runtime/react`, `runtime/chromium`,
    `runtime/ecmascript`, `runtime/sdk`, `runtime/gtk`). The declarations'
    union is a superset of the old per-target projection.

## The guard that is not measuring

Until this change, every change owed the Rust tests. That covered any read
by a Rust test that nobody had declared. Now the `rust-inputs` coverage step
in the full check is the only guard, and it does not measure at the moment.
The last wide run,
`~/.cache/nts-full-check/runs/wide-a522452bbae7-20261128T062701Z/rust-inputs.log`,
says `NOT MEASURED: rust-inputs coverage: Error: oracle filesystem
runtimeEntries changed: …/tests/interop/native-uname/.nts/cache`. #1154 is
the task.

The tooling suite rests on declarations in the same way. A test that reads
files as data without declaring them is owed only when its own imports reach
the change. #1143's landing showed this with `tooling/gate/test-timing.test.ts`,
which lints every test file and fixture module. `owed.mjs` now owes that test
for exactly the paths the lint reads, through its own predicate (`lintsPath`
in the import-free leaf `test-code.ts`, which the lint's walk uses too). Like a Rust input, this places nothing, so a tooling path
that no test reads still owes the whole suite.

Lints with gate steps of their own are owed through those steps:

- the host and Git source audits run in `test-host`, which every change owes;
- the Rust test layout runs in `tests`.

The full check still runs every file and every step after landing.

## What this does not yet cut

Selection is still slow. Building the graph takes 101 to 123 s per endpoint.
After that, applying it to one commit takes a median of 213 ms. The graph cost
is TypeScript Programs (31 s for the steps, about 42 s inside the Rust
declarations) and the step module walk (about 38 s). Slice 2 takes these on: the
corpus skip, and running the two endpoints concurrently.
