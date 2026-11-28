# Culprit search replay: today's algorithm against the proving search (#1146)

The full check's culprit search froze `verified` for about 34 h on
2026-11-26/27: 86 core probes (47 red, 17.8 h) and 9 wide probes (9.2 h),
#872 reopened five times, and one revert (`477a637f65`, of `1c9b22a4474f`)
landed and was later ruled "no culprit". The journal and #872's comments show
the chain: `455ac809` → `2fe4e4ac` → `23dfda30` → `1c9b22a4` (its revert
applied and landed) → `ce27f79d` → `e095bbcc`. Each culprit's revert did not
apply on the commits after it, and the search measured those commits with the
culprit left in. So each bisection named the first commit at which the
previous revert stopped applying.

## The fixture

`tooling/full-check/culprit-history-fixture.ts` has two histories.

`elevenTwentySix()` has the 11-26/27 shape:
- A breaks a `ts` case. B, C and D each edit a file the commit before them
  touched, so each revert applies only once the later ones are reverted first,
  as `composeReverts` makes them.
- D is innocent, and its own revert applies on main.
- E breaks an `ir` case in a file of its own.
- Fn breaks a second `ts` case while A still stands.
- Fx fixes A forward and names A's issue.
- c1, c5 and c8 reach neither step.
- Core runs at C, D, E, Fn, Fx, c11, c12 and c13.

`undeclaredReader()` holds a culprit X that the owed rules say reaches
nothing.

Today's algorithm is `culprit.ts` at main `901f0dd8b3` (blob `f3a34fff31eb`),
replayed the way `service.ts` drove it:
- pending reverts were taken out where they applied and left in where they did
  not;
- non-fresh probes were cached across searches;
- a revert that applied landed on main.

The proving search is the replay in `culprit.test.ts`.

## Result

| history | algorithm | probes | culprits named | reverts landed | innocent reverts (later withdrawn) | issue tellings |
|---|---|---:|---|---|---|---|
| 11-26/27 shape | today | 39 | A, B, C, D, E, Fn | D, E, Fn | D | #872 ×3, #900, #901, #902 |
| 11-26/27 shape | proving | 14 | A (fix forward), E, Fn | E, Fn | none | #872 ×1 |
| undeclared reader | today | 6 | X | X | none | #903 |
| undeclared reader | proving | 9 | X, named as a reach the owed rules missed | X | none | #903 |

The proving search, run by run:
- **C:** A is proved (4 probes). Its revert does not apply on main, so its
  issue is told once to fix it forward.
- **D:** `ts` is awaited, with no probe.
- **E:** E is proved on `ir` (5 probes) and reverted.
- **Fn:** the `ts` failures go beyond A's own, so the search is aimed at the
  new case. It proves Fn (5 probes), which is reverted.
- **Fx:** Fx names A's issue, which ends the wait, and the line is green.

In the undeclared-reader history the reach filter drops X. So the proof's
parent is red, and the search runs the full first-parent range the filter
dropped. That costs three probes more than today. The search names the miss
in a task line, so the reader can be declared.

Raw replay output of today's algorithm:
`~/.cache/nts-scratch/1146/replay-today.out` (sha256
`7be399aae458fa6958348d3576450d2f62db7add100b86fa343a090ca8e70ae8`). It was
written by `~/.cache/nts-scratch/1146/replay-today.ts` (sha256
`c4e8a97dcc52dae5aea1080be219f54f2f1a2cab8fb953de799b7f5a3502dbde`) against
`culprit-today.ts` (sha256
`5413d809a802fc3b96ae585a4edad778dfedb0c3010fd8c90255285ece7c9417`).

## What the reach filter costs

The search asks the owed rules for the reach of every candidate at once:
`selectEach` (`owed-range.ts`) builds each endpoint's graph once and asks it
each commit's own changes. Asking `selectRange` once per commit builds both
graphs again for every commit. Measured at main `901f0dd8b3`, with landings
running beside it (load 11–27), before #1136's selection work:

| reach question | commits | wall | kept |
|---|---:|---:|---:|
| `selectRange` per commit (`901f0dd8b310^..901f0dd8b310`) | 1 | 327.3 s | 1 |
| `selectRange` per commit (`478514b78413^..478514b78413`) | 1 | 212.4 s | 1 |
| `selectEach`, 11-27's first search (`0cd07c4baf18..279bc5e0417e`, typescript-c/llvm/jvm) | 28 | 217.3 s | 18 |

At 28 commits, one question per commit would take about two hours. The batch
takes under four minutes, about a third of one core probe (about 12 min each
on 11-26/27). It is asked once for each red run's search. Every step set the
search filters by, and every search again after a stand-down, reuses that
answer. In this range the filter drops 10 of 28 commits. That saves
about log2(28) − log2(18) ≈ 0.6 bisection probes, so on time alone the filter
roughly pays for itself here. What it buys is attribution: a commit that
cannot change a red step is never a candidate, and a pending culprit that
cannot change it is never on a line. A commit whose question the rules cannot
answer at an endpoint (a deleted path judged against the range's base tree)
is unknown and kept.

Raw output: `~/.cache/nts-scratch/1146/reach-time.log` (sha256
`a6b8da2ee536854315931d60ff28eab60c8c4ab606397f3f2973c588607ff565`, from
`time-reach.ts`, sha256
`93306eaeb7deb18a410f6ed0d24ffa4ac371aa417bce258ec11c7ac881650e1d`) and
`~/.cache/nts-scratch/1146/each-time.log` (sha256
`906e1e7c9f4d9d4eb9b06fd9aa4286a767f4f644a1e7e9204469789fa98543d4`, from
`time-each.ts`, sha256
`e1ebb839e429fb74c5c875b8f9c334dd88d3df5d72af84c55201525a0bb6b726`).
