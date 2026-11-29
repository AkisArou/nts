# Tooling deletion survey (#1211)

A read-only survey of `tooling/` at 5c9ef09ea7, made on 2026-11-29. It looks
for code that is unused, superseded, duplicated or slow for what it does,
ranks the candidates by lines removed per unit of risk, and names each one's
replacement. The decision table is
[`tooling-deletions-1211.tsv`](tooling-deletions-1211.tsv). Nothing was
deleted in this task. The accepted rows are filed as cards #1212 and
#1214–#1224, under the group #1213.

**The shortfall.**
- The accepted rows, with #1147 and #1145, take tooling from 211,488 to
  193,475 counted lines.
- If every row that needs an owner decision is deleted as well, tooling still
  ends at **175,754 lines, 15,754 short of the 160k target**.
- Deleting unused and superseded code does not reach the target.

## Line-count rule

- **Counted lines** are physical lines (what `wc -l` counts, plus a final
  unterminated line) of tracked `tooling/**/*.ts` and `tooling/**/*.mjs`,
  excluding `.d.ts` and `.d.mts` declarations. This is the measure behind the
  211k figure and the 160k target.
- **Code lines** are the counted lines on which a syntax node starts or ends,
  or that a string, template or regular-expression literal spans. Each module
  is parsed once through `tooling/gate/source-facts.ts`. Blank lines and
  comment-only lines do not count.
- **Other lines** are the shell, Python, `.cjs` and `.js` files under
  `tooling/`. They are reported separately and are outside the 211k figure.
- **Generated files** are excluded, but none is tracked under `tooling/`. The
  seven generators there (the Unicode cases and the JVM member catalogue)
  write their output elsewhere.

**Where this differs from the approved design.**
- The design called the AST measure "counted lines". Here that name goes to
  physical lines, so the totals compare directly with the 211k figure and the
  160k target, and the AST measure is "code lines".
- The design named `docs/records/notebooks/tooling-deletion-survey.md`. The
  record uses its issue-numbered name, beside its table.

At 5c9ef09ea7 there are 1,190 modules, with **211,488 counted lines and
171,772 code lines**. Of the counted lines, 73,576 are in 395 test files.

## Method: what counts as a live caller

The graph is built from source facts, not from a text search for module names.

**Edges.**
- Each module's runtime imports, type imports and declared readers are edges.
  Declared readers are `new URL` assets, `fileInput`, `moduleMembers`,
  `fixtureInput` and project configs.
- A data, metadata or inspection namespace is not an execution edge, unless it
  is narrower than two path segments.
- A string literal in a parsed module that names a tracked tooling file counts
  as a launch edge. This rule can only keep a module alive.
- Shell and Python scripts get the same path edges, and stem edges as well. A
  stem edge is a bare word that is the stem of a module in the script's own
  directory, or in a directory the script names. This is how `divergence.sh`
  launches `self-oracle.mjs`.

**Production roots.**
- Every path an executing gate step reaches, from `owed.mjs`'s `stepInputs()`
  in declared corpus mode, run through `admit.ts`.
  - These steps read source as text and do not make a module live: `tooling`,
    `tooling-types`, `gate-inputs`, `test-host`, `audit`, `old-paths`,
    `format`, `rustfmt`, `licenses`, `rust-inputs` and `jvm-members`.
- The tooling modules named by every installed `nts-*` user unit and timer.
- Tooling modules named in the Signalbox nts config (`~/.config/signalbox/nts`).
- Tooling modules named in `AGENTS.md`, `CLAUDE.md` and the spec pages under
  `docs/`, records excluded. A spec page may name a module by a full path or a
  relative path. It may also give a bare file name, which counts when exactly
  one tracked tooling file has that name.
- Modules outside `tooling/` that import tooling modules.
- Tooling modules named in Rust, JSON or TOML.
- Tooling modules named in tooling READMEs. These are counted separately,
  because a README dated 2026-09 keeps a whole family alive on its own.

**Classes.**
- **Live:** reached from a production root.
- **Test-only:** reached only through test files. A shared helper that live
  tests use stays.
- **Dead:** reached by nothing.
- A dead module's own tests and fixtures go with it.

**Control.**
- The dead set is the same with and without the step roots. Every module the
  gate runs was already reached through all.sh's shell edges and the units.
  The 7 modules that the step roots added moved from test-only to live.
- A text search over each dead module's stem was then run as a check, never as
  the method. It found these false positives, which the edge rules above now
  cover:
  - the `divergence.sh` loop;
  - `runtime/ecmascript/tools/icu.ts` importing `calendar-cases.ts`;
  - `docs/reference/web-platform.md` naming `test-hpack-upstream.mjs`.
- The review of e6d8feb362 found one more:
  `docs/contributing/lessons/measurement.md` prescribes `corpus-reach.mjs` by
  its bare name. The bare-name rule above covers it. A scan of every dead and
  test-only basename against the spec pages found no other real miss.

**Result.**

| Class | Files | Counted lines | Code lines |
|---|---:|---:|---:|
| live | 671 | 121,894 | 92,130 |
| test-only | 52 | 5,608 | 5,033 |
| dead (no edge or root) | 72 | 10,410 | 7,451 |
| tests | 395 | 73,576 | 67,158 |

- 70 of the 142 paths in the full-gate fallback inventory
  (`results/gate/full-gate.json`) are dead modules. A change to any of them
  owes the whole gate.
- 29 dead files were edited by 66 commits since 2026-11-01. Most of those
  commits were sweeping refactors that carried dead code along.

## Candidates

The ranked rows are in the table, with paths, evidence and replacement. Risk
is weighted low = 1, medium = 2, high = 4. All counts are in counted lines.

| Decision | Rows | Counted lines | Code lines | Other lines |
|---|---|---:|---:|---:|
| accepted, carded here | 1–13 | 9,548 | 6,932 | 1,332 |
| already carded (#1147, #1145) | 14–15 | 8,465 | 6,666 | 0 |
| owner decision: hand-run instruments named only by a README or a lesson, or by nothing | 17–23 | 17,721 | 12,456 | 1,749 |
| keep: generators, paused Chromium, witnesses, cited instruments | 24–27 | 2,773 | 2,237 | 81 |

- **Row 12 (oracle inputs)** is a consolidation, not a deletion. It removes
  Rust lines only.
- **Row 16 (`followVerified`, 33 lines)** is replaced by #1210 rather than
  deleted, so it is not in the totals.
- **Row 18 (the lesson-named lane instruments)** is live by the method's own
  rule. `docs/contributing/lessons/measurement.md` prescribes `corpus-reach.mjs`
  (line 15), `module-yield.mjs` (36) and `next-pass.mjs` (76), and
  `differential-corpora.mjs` is their shared corpus. These instruments belong to
  the same 2026-09 node addon lane as row 17, so they go to the owner with it.
  Deleting them also rewords those three lesson entries.

**Against the target.**
- Rows 1–15 bring tooling from 211,488 to 193,475 lines.
- With every owner-decision row as well, it reaches 175,754, which is
  **15,754 lines short of 160k**.
- Unused and superseded code cannot close that gap; the rest has to come from
  consolidating live owners.
- Tests are 35% of the lines. #1149's pure-test rewrites of the slowest files
  (1,024 s of file wall time) are the next measured lever.

## Duplicated owners

**Revert rule.** No duplicate remains.
- Every reader of "This reverts commit <sha>" goes through
  `tooling/full-check/git.ts` `revertedBy`. 5f6bb0f1ba folded
  `issue-scratch.ts`'s own grep into it.
- Two writers compose the line: `full-check/revert.ts:44` and
  `full-check/service.ts:924`. Folding them into one `revertLine` beside the
  reader would save two lines, so it has no card.
- Issue links ("Fixes #N", "Part of #N") are parsed only by
  `tooling/tasks/links.ts` (`issuesNamed`, `withFixes`). The landing,
  `count.ts` and the culprit search all call it.

**Copy-and-link staging.** `refusals-project.ts`'s staging goes to #1184. What
remains is row 13, staging that tests write by hand:
- `node-preloads.test.ts` repeats one block seven times. The block copies
  `package.json` and two tsconfigs, links `node_modules` and copies a node
  fixture.
- Four tests mirror the whole tooling namespace, excused by
  `FIXTURE_COPY_EXCLUSIONS`, instead of staging their closure.
- The owner to keep is `copyModuleClosure`, with `oracle-workspace-fixture`'s
  `node_modules` link.

**Oracle execution inputs (row 12).** One inventory is written twice.
- **TypeScript:** `oracle-runtime.ts` declares each sealed file as its own
  `new URL` reader. `EXECUTION_INPUTS` and `RECIPE_INPUTS` are the two
  disjoint halves of that one inventory, not two copies of it.
- **Rust:** the crate copies the inventory as `EXECUTION_FILES` (`oracle_run.rs`,
  36 lines) and `PREPARATION_FILES` (`oracle_emit.rs`, 38 lines).
  `PREPARATION_FILES` adds `oracle-results.ts` and a synthesized `package.json`.
- **Subset:** `artifact_shadow.rs` names a six-file subset, about 20 lines.

The TypeScript declarations stay as they are, because owed reach is built from
them. A single manifest read through one `fileInput` would hide each file
behind the manifest's contents. The replacement is for Rust to derive its
lists from `oracle-runtime.ts`'s declarations, or to be checked against them.
That removes about 94 Rust lines and no TypeScript lines.

**Environment builders.** All 40 exported builders were read.
- Each one composes through `hostEnvironment` and `gateEnvironment`, or owns a
  distinct contract: benchmark launch, cargo, or the oracle child.
- None recomputes another's fact, so there is no row.

## Slow for what it does

#1149 already owns the slowest files, so they have no row here:

| File | Seconds |
|---|---:|
| owed.test.mjs | 321.6 |
| owed-range.test.ts | 183 |
| the owed.mjs self-test | 150.9 |
| change-paths.test.ts | 125.1 |
| oracle-record-owed.test.ts | 124.1 |
| precise-changes.test.ts | 118.8 |

The memory ledger's sizing (row 14) is also the largest single measured cost
in admission.

## Evidence

Raw outputs are in `~/.cache/nts-scratch/1211/`, beside the scripts that
wrote them: `survey-graph.ts`, `steps.ts`, `dead.ts`, `closure.ts` and
`tally.ts`. Their digests are in `SHA256SUMS`, whose own SHA-256 is
`5fa7c0fec18542366edf5cde22e32e64e1954604ddc2d007e0f85e97c98f2a00`.

| File | SHA-256 |
|---|---|
| graph.json (every module: lines, edges, roots, class) | 3881a1137803ab172e4b14603365c3062586267c20d96d0e57559bb14a7926d8 |
| steps.json (`stepInputs()`, path → steps) | b750402b2298c3c88ab4482b580493ad42f3905fcef9a7c62c21869c7111d206 |
| dead.json | fd337d70a3043bfd05ef4e667c38238d7df497738dc05700f6965a1c8a638cd7 |
| groups.json (each row's files and lines) | 7d6c24b7fc612df0290ad296e297796a53e3217e3727811ae1f4ec2bdc3545e4 |
| readme-only.json (row 17's population) | 788b159a8064c8262cdd41c6a88bbaa661687473b516a354f6c2e0b63af83149 |
