# Tooling deletion survey (#1211)

A read-only survey of `tooling/` at 5c9ef09ea7, made on 2026-11-29. It looks for code
that is unused, superseded, duplicated or slow for what it does, ranks the
candidates by lines removed per unit of risk, and names each one's
replacement. The decision table is
[`tooling-deletions-1211.tsv`](tooling-deletions-1211.tsv). Nothing was
deleted in this task. The accepted rows are filed as cards #1212 and
#1214–#1224, under the group #1213.

**The shortfall:**
- The accepted rows, with #1147 and #1145, take tooling from 211,488 to
  193,108 counted lines.
- If every row that needs an owner decision is deleted as well, tooling still
  ends at **175,872 lines, 15,872 short of the 160k target**.
- Deleting unused and superseded code does not reach the target.

## Line-count rule

- **Counted lines** are physical lines (what `wc -l` counts, plus a final
  unterminated line) of tracked `tooling/**/*.ts` and `tooling/**/*.mjs`,
  excluding `.d.ts` and `.d.mts` declarations. This is the measure behind the
  211k figure and the 160k target.
- **Code lines** are the counted lines on which a syntax node starts or ends,
  or that a string, template or regular-expression literal spans, using one
  parse per module through `tooling/gate/source-facts.ts`. Blank lines and
  comment-only lines do not count.
- **Generated files** are excluded, but none is tracked under `tooling/`. The
  seven generators there (the Unicode cases and the JVM member catalogue)
  write their output elsewhere.
- **Other lines** are the shell, Python, `.cjs` and `.js` files under
  `tooling/`. They are reported separately and are outside the 211k figure.

At 5c9ef09ea7: 1,190 modules, **211,488 counted lines and 171,772 code
lines**. Of the counted lines, 73,576 are in 395 test files.

## Method: what counts as a live caller

The graph is built from source facts, not from a text search for module names.

**Edges.**
- Each module's runtime imports, type imports and declared readers (`new URL`
  assets, `fileInput`, `moduleMembers`, `fixtureInput`, project configs) are
  edges.
- A data, metadata or inspection namespace is not an execution edge unless it
  is narrower than two path segments.
- String literals in a parsed module that name a tracked tooling file count
  as launch edges. This rule can only keep a module alive.
- Shell and Python scripts get the same path edges, and also stem edges: a
  bare word that is the stem of a module in the script's own directory, or in
  one it names. This is how `divergence.sh` launches `self-oracle.mjs`.
- Modules outside `tooling/` that import tooling modules are roots.

**Production roots.**
- Every path an executing gate step reaches, from `owed.mjs`'s `stepInputs()`
  (declared corpus mode, run through `admit.ts`). These steps read source as
  text and do not make a module live: `tooling`, `tooling-types`,
  `gate-inputs`, `test-host`, `audit`, `old-paths`, `format`, `rustfmt`,
  `licenses`, `rust-inputs` and `jvm-members`.
- The tooling modules named by every installed `nts-*` user unit and timer.
- Tooling modules named in the Signalbox nts config (`~/.config/signalbox/nts`).
- Tooling modules named in `AGENTS.md`, `CLAUDE.md` and the spec pages under
  `docs/` (records excluded).
- Tooling modules named in tooling READMEs. These are counted separately,
  because a README dated 2026-09 keeps a whole family alive on its own.
- Tooling modules named in Rust, JSON or TOML.

**Classes.**
- **Live:** reached from a production root.
- **Test-only:** reached only through test files. A shared helper that live
  tests use stays.
- **Dead:** reached by nothing.
- A dead module's own tests and fixtures go with it.

**Control.** The dead set is the same with and without the step roots. Every
module the gate runs was already reached through all.sh's shell edges and the
units, and the 7 modules the step roots added moved from test-only to live.
A text search over each dead module's stem was then run as a check, never as
the method. It found five false positives, which the edge rules above now
cover:
- the `divergence.sh` loop;
- `runtime/ecmascript/tools/icu.ts` importing `calendar-cases.ts`;
- `docs/reference/web-platform.md` naming `test-hpack-upstream.mjs`.

**Result.**

| Class | Files | Counted lines | Code lines |
|---|---:|---:|---:|
| live | 669 | 121,440 | 91,855 |
| test-only | 52 | 5,608 | 5,033 |
| dead (no edge or root) | 74 | 10,864 | 7,726 |
| tests | 395 | 73,576 | 67,158 |

71 of the 142 paths in the full-gate fallback inventory
(`results/gate/full-gate.json`) are dead modules. A change to any of them owes
the whole gate. 30 dead files were edited by 67 commits since 2026-11-01, most
of them sweeping refactors that carried dead code along.

## Candidates

The ranked rows, with paths, evidence and replacement, are in the table.
Risk is weighted low = 1, medium = 2, high = 4. All counts are counted lines.

| Decision | Rows | Counted lines | Code lines | Other lines |
|---|---|---:|---:|---:|
| accepted, carded here | 1–13 | 9,915 | 7,130 | 1,332 |
| already carded (#1147, #1145) | 14–15 | 8,465 | 6,666 | 0 |
| owner decision: hand-run instruments named only by a README, or none | 17–22 | 17,236 | 12,210 | 1,749 |
| keep: generators, paused Chromium, witnesses, cited instruments | 23–26 | 2,773 | 2,237 | 81 |

Row 16, `followVerified` (33 lines), is replaced by #1210 rather than
deleted, so it is not in the totals.

**Against the target.** Rows 1–15 bring tooling from 211,488 to 193,108
lines. With every owner-decision row as well, it reaches 175,872. The list
falls **15,872 lines short of 160k**. Unused and superseded code cannot close
that gap. The rest has to come from consolidating live owners. Tests are 35%
of the lines, and #1149's pure-test rewrites of the slowest files (1,024 s of
file wall time) are the next measured lever.

## Duplicated owners

**Revert rule.** No duplicate remains.
- Every reader of "This reverts commit <sha>" goes through
  `tooling/full-check/git.ts` `revertedBy`. 5f6bb0f1ba folded
  `issue-scratch.ts`'s own grep into it.
- Two writers compose the line: `full-check/revert.ts:44` and
  `full-check/service.ts:924`. Folding them into one `revertLine` beside the
  reader saves two lines, so it has no card.
- Issue links ("Fixes #N", "Part of #N") are parsed only by
  `tooling/tasks/links.ts` (`issuesNamed`, `withFixes`). The landing,
  `count.ts` and the culprit search all call it.

**Copy-and-link staging.** `refusals-project.ts`'s staging goes to #1184. What
remains is row 13, hand-rolled staging in tests:
- `node-preloads.test.ts` repeats one block seven times: copying
  `package.json` and two tsconfigs, linking `node_modules`, and copying a node
  fixture.
- Four tests mirror the whole tooling namespace through
  `FIXTURE_COPY_EXCLUSIONS` instead of staging their closure.
- The owner to keep is `copyModuleClosure` with `oracle-workspace-fixture`'s
  `node_modules` link.

**Oracle execution inputs (row 12).** One sealed fact is written six times:
- TypeScript: `EXECUTION_INPUTS` and `RECIPE_INPUTS` in `oracle-runtime.ts`.
- Rust: `EXECUTION_FILES` (`oracle_run.rs`, 36 lines), `PREPARATION_FILES`
  (`oracle_emit.rs`, 38 lines) and two asset lists in `artifact_shadow.rs`
  (about 20 lines).

The replacement is one manifest file. TypeScript declares it with
`fileInput`, and the Rust crate embeds it from a build step, so neither side
keeps a list.

**Environment builders.** The 40 exported builders were read. Each composes
through `hostEnvironment` and `gateEnvironment` or owns a distinct contract
(benchmark launch, cargo, oracle child). None recomputes another's fact, so
there is no row.

## Slow for what it does

The slowest files are owed.test.mjs (321.6 s), owed-range.test.ts (183 s), the
owed.mjs self-test (150.9 s), change-paths.test.ts (125.1 s),
oracle-record-owed.test.ts (124.1 s) and precise-changes.test.ts (118.8 s).
#1149 already owns them, so they have no row here. The memory ledger's
sizing (row 14) is also the largest single measured cost in admission.

## Evidence

Raw outputs are in `~/.cache/nts-scratch/1211/`, together with the scripts
that wrote them (`survey-graph.ts`, `steps.ts`, `dead.ts`, `closure.ts`,
`tally.ts`). Their digests are listed in `SHA256SUMS`, which has SHA-256
`722f8b552fa9d5f08ca1bccbbceb6895dbe61363a0bde53bc8791b9bc2a467e5`.

| File | SHA-256 |
|---|---|
| graph.json (every module: lines, edges, roots, class) | 0a956d73cd8d354c0fb45416c73295df583b7d57f2fa229fae7a2b681da2b6c7 |
| steps.json (`stepInputs()`, path → steps) | b750402b2298c3c88ab4482b580493ad42f3905fcef9a7c62c21869c7111d206 |
| dead.json | 805ed2eff3698bacd4ea7e82ab4322d44e13683a2d40d051d7ae8044231eca09 |
| groups.json (each row's files and lines) | 0ea24c98b5bd5a03c50cddc36698e28cfe76a2eca92cfbea3e38bc05fcfb0720 |
| readme-only.json (row 17's population) | 900de3f080d92cba19c2f1e8e91774b61da725aecbc7483e391d3fb6b602ded0 |
