# A long run's own holding bounds its growth (#1864, 2026-12-29)

At 03:18Z on 2026-12-29 the machine had 16.9 GiB available and memory
pressure near zero while 10 jobs waited, some for 26 minutes. Among the
figures holding the room: bench-session counted 5.9 GiB to come after holding
1.4 GiB at most in 3.5 hours, because its key's peak (6.1 GiB) is the largest
of its sessions. The coordinator proposed two changes to
`tooling/gate/live-admission.ts`: a job that has run 20 minutes counts at
most its own largest holding plus a quarter, less what it holds now (rule 1),
and for agent and full-check starts the largest growth counts in full and the
others at half (rule 2). Both were to be chosen from a replay of the line's
log, rejecting a setting that would have run the machine out of memory.

## Evidence

The line's log (`~/.cache/nts-gate/admission-trial/live/<day>.jsonl`) keeps,
for every start, the available memory, the pressure, the landing's charge
and protection, and each started job's growth still to come as the starting
rank counted it, but not the jobs' charges. A key job's charge is its key's
peak less its logged growth while it stays below that peak, so its charges
can be read back at every start in the log while it does.

**Forecast error of rule 1** (`forecast-error.ts`, 2026-12-22 to 12-29,
3,555 key jobs): at every logged reading of a job below its key's peak and
past the age, the own-run figure against what the job went on to take (the
largest later charge, or its key's peak if it later reached it). The old rule
was never short.

| Age | Margin | Readings | Counted less, mean | Short of real growth | Mean shortfall | Largest shortfall |
|---|---|---|---|---|---|---|
| 20 min | 25% | 2,349 | 1.69 GiB | 291 (12.4%) | 0.58 GiB | 10.55 GiB |
| 20 min | 50% | 2,349 | 1.30 GiB | 62 (2.6%) | 0.78 GiB | 8.48 GiB |
| 30 min | 25% | 1,754 | 1.62 GiB | 194 (11.1%) | 0.68 GiB | 10.55 GiB |
| 30 min | 50% | 1,754 | 1.23 GiB | 35 (2.0%) | 1.02 GiB | 8.48 GiB |
| 60 min | 25% | 457 | 1.37 GiB | 24 (5.3%) | 0.38 GiB | 2.39 GiB |
| 60 min | 50% | 457 | 1.03 GiB | 2 (0.4%) | 1.25 GiB | 2.36 GiB |

**Line replay** (`replay.ts`, 2026-12-26 to 12-29 05:13Z, 6,036 logged
moments, the 12-29 exhaustion included). Each waiter is decided again at
every logged moment of its wait, in line order, by the old and new rules; a
waiter started earlier than it really was counts its forecast peak as growth
until its real start, and as held, for the out-of-memory count, from its
replayed start to its real one. Starts within a minute of the real one are
the log's granularity. Measurement waits (the CPU lock) are left out. The old
rule replays to 17,584 waited minutes against 19,337 logged; its 10 moments
below zero are the model's own error, the control for the rows below.

| Rule | Waited | Started earlier | Moments below zero | Lowest left |
|---|---|---|---|---|
| old (control) | 17,584 min | 115 | 10 | -12.6 GiB |
| rule 1, 20 min, +25% | 16,739 min | 169 | 143 | -17.9 GiB |
| rule 1, 30 min, +50% | 17,099 min | 138 | 65 | -12.8 GiB |
| rule 1, 60 min, +50% | 17,263 min | 124 | 65 | -12.8 GiB |
| rule 2, others at 0.5 | 14,681 min | 493 | 122 | -22.2 GiB |
| rule 2, others at 0.75 | 17,070 min | 198 | 51 | -12.8 GiB |
| both, 20 min, +25%, 0.5 | 13,970 min | 537 | 235 | -22.2 GiB |

The replay's out-of-memory count is pessimistic (an early job holds its whole
forecast peak from its replayed start), so it ranks settings rather than
predicting exhaustions. At the agent starts that waited over a minute, the
largest counted growth was most often a full check run's own published
figure (509 of 1,829), which rule 1 does not touch.

## Decision

Rule 1 lands at 60 minutes and half again (`OWN_RUN_AGE_MS`,
`OWN_RUN_MARGIN`): of the settings, it is the one whose largest shortfall
(2.4 GiB) stays inside the 4 GiB start floor every start keeps; the
coordinator's 20 minutes and a quarter fell short at one reading in eight, by
up to 10.5 GiB. It saves about 2% of the replayed waiting. Rule 2 does not
land alone: every share added moments below zero beyond the control, and
the largest savings come with the largest risk. It returns with eviction, the
owner's proposal of 12-29, which answers a wrong guess by stopping the newest
agent job and starting it again. Each start's log now records every counted
job's charge and most held (`charge_bytes`, `most_bytes`), so the next replay
reads charges rather than inferring them.

Raw output, in `~/.cache/nts-scratch/1864/`:

| File | SHA-256 |
|---|---|
| replay.ts (since extended with the eviction model below; without `EVICT_MARK_GIB` it replays as above) | 166d1d316a6ec125509b640f2267325f0d75f834a1f5b526e63d72a96ec41e8b |
| forecast-error.ts | 5231a5e46e7c78ddc133a07002a844a285b7a3eefa4710c0467ebc1786877a0a |
| replay-4d.log | b2e237c83e184c5af651ab7e4c1208f6eff3c4a14c737c77239b1333e0f1a5f1 |
| replay-4d.json | d02775036b49697008b8cd212cf14428f91706f24f9cd28b3fa09625ccfa4a2f |
| forecast-error.log | 66bee0286e3e40ac6be0da82780bf944e799a3ba184f07fe81bd8e5dcb699fa7 |

## Step 2: pressure and eviction in place of the forecasts

The tooling research of 12-29 proposed starting on measured memory and
evicting under pressure instead of forecasting each job's growth; the owner
approved it as a trial. The replay (12-26 to 12-29, 6,126 moments) models
the watch: where the real available memory less what the replay's early
starts hold is below a 3 GiB mark, or pressure is at its bound while an
early start holds memory, the newest early start (the full check's first,
then agents') is evicted, one per 15 s between two logged moments, and
waits until its real start; the time it ran is thrown away. Below zero
counts the moments left out of memory after every eviction the watch could
have made. Every row keeps the landing's headroom.

| Rule | Agents' wait | Full check's wait | Evictions | Thrown away | Below zero | Least left |
|---|---|---|---|---|---|---|
| Forecasts (the old rule) | 15,272 min | 3,010 min | 16 | 123 min | 0 | 3.3 GiB |
| Pressure only | 9,650 min (−37%) | 3,588 min | 420 | 901 min | 5 | −10.3 GiB |
| Jobs younger than 1 min count | 11,676 min (−24%) | 3,449 min | 202 | 492 min | 0 | 1.0 GiB |
| Younger than 2 min | 11,868 min (−22%) | 3,354 min | 171 | 464 min | 0 | 1.7 GiB |
| **Younger than 3 min** | **12,002 min (−21%)** | 3,354 min | 146 | 453 min | 0 | 3.0 GiB |
| Younger than 5 min | 12,301 min (−19%) | 3,392 min | 131 | 473 min | 0 | 0.5 GiB |
| Younger than 20 min | 13,967 min (−9%) | 3,184 min | 58 | 511 min | 0 | 3.0 GiB |
| One start per 30 s | 15,664 min (+3%) | 3,727 min | 24 | 68 min | 0 | 3.0 GiB |
| Largest whole, others at half | 13,266 min (−13%) | 2,923 min | 64 | 388 min | 0 | 3.0 GiB |

The replay starts each early job holding its whole forecast peak, so its
moments below zero overstate the risk; the five of pressure alone are still
moments no eviction in the model could reach, at up to 10 GiB, and a landing
would meet them. Spacing the starts waits longer than the forecasts, as
starts were often closer together than 30 s. The landed rule counts jobs
younger than three minutes (`YOUNG_MS`), with the eviction watch at a 3 GiB
mark held 3 s or pressure at the line's bound (eviction.ts); the 3 GiB mark
is the near miss of 12-28 23:46Z and 12-29 00:09Z, where pressure reached
3.5 to 4.1 at 4.7 to 6.2 GiB available. Two minutes saves 1 point more for
25 more evictions and leaves 1.7 GiB at the worst moment.

**The trial.** For 48 hours of ordinary work against the 48 before it, the
young rule passes when agents' waiting is at least 15% lower for a
comparable load, no landing or measurement is killed, the kernel kills
nothing, the median landing takes at most 10% longer, and evictions throw
away under 5% of admit.ts job time (the log's `job-run` records give each
run's time; `evicted` and `evict-skipped` give the watch's acts and the
moments it found nothing to evict). `ADMISSION_RULE` = `forecast` restores
the old rule.

**What goes if it passes.** In `tooling/gate/live-admission.ts`: the
switch; `OWN_RUN_AGE_MS` and `OWN_RUN_MARGIN` and the own-run and refuted
branches of `jobGrowth`; the nested claims (`NestedNeed`, `isNestedChild`,
`nestedChildren`, `measuredCharge`, `containsMeasure`, `nestedRemaining`,
`effectiveJobGrowth`, `nestedForecastPeak`, `claimNestedGrowth`, about 140
lines); a gate run's published growth (`partsProblem`, `largestPart`,
`publishRunGrowth`, `apportion`, `growthDetail`, `gateRunWaiting`,
`gateRunEntry`, `NestedForecast`, `nestedRunForecast`,
`nestedRunForecaster`, about 140 lines); about 300 lines in all. Their
callers: the run's growth publication in `tooling/gate/run.mjs` (about 70
lines around `runGrowth`, `runEntry` and `publishToCome`), the nested claim
in `admit.ts`'s `insideJob` and `job-admission.ts`, and
`nestedRunForecaster`'s use in `tooling/full-check/measure-command.ts`.
About 400 lines of their tests go with them (14 tests in
`live-admission.test.ts`, one in `step-bound.test.ts`). A young job's key
peak, the landing's envelope and headroom, and the scheduling histories
stay: a young job and a strict start still read a key's peak.

| File | SHA-256 |
|---|---|
| guard-multi-3.log | cc677e95685fa5ee54f46480d1fed4ebf561e9107c01a82486e5f31cc83bdc2b |
| guard-multi-3b.log (1 and 2 minutes) | d1d4d935e0470d12e1a889e180303a29bdadff202a736a35664dd743ddb494e0 |
| pressure-3.log | 7cd7a445a2f6e7f0c49602b07968fa5e3b8b703c9b6c9c9bbcb966d39f73d137 |

## Step 3: what goes before the trial ends

Two of the deletions proposed beside the trial change what a start counts,
so each was replayed first over the same log (12-26 to 12-29, the young rule
at three minutes, the 3 GiB eviction mark), in minutes of waiting:

| Rule | Agents' wait | Full check's wait | Evictions | Thrown away (min) | Least available left |
|---|---|---|---|---|---|
| Young 3 min (landed) | 12,048 | 3,354 | 146 | 453 | 3.0 GiB |
| No children's growth | 12,037 | 3,354 | 147 | 472 | 3.0 GiB |
| No borrowed peaks | 11,418 | 3,324 | 181 | 496 | 0.43 GiB |

Without the children's growth, a keyed parent counts its own figure less
the largest excess its `nested-forecast-miss` records had shown by then; a
gate run, which publishes its own figure, is unchanged. Without borrowed
peaks, a start whose forecast came from another tree counts as unmeasured
(a quarter of its charge, nothing at its start), and a gate run's borrowed
step counts nothing; the job still holds its forecast peak for the
out-of-memory check. The least-available moment (12-28 17:20Z) is a
`hir-compare` of `runtime/node/child_process` whose 6.9 GiB peak was
borrowed from tree 18, started ten minutes early beside four other jobs.
The children's growth went; the borrowing stays. Raw output, in
`~/.cache/nts-scratch/1864/`:

| File | SHA-256 |
|---|---|
| replay-borrow.ts | 31a41dbdaca43e6e87bf190046e4209664fd1a4fcf05b8aa886c78045a0c2ea0 |
| replay-borrow.log | 5e4df179a5dc4f826e76c9d4b0542ac09f7b8056b6fc03fdec80b58351dadad6 |
| replay-borrow.json | 73e1f4ce881b70513d4d9f1f97abaa04f609f43fb40a095ab2e465e2590b4df1 |
