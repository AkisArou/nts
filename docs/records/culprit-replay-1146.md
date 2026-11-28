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
