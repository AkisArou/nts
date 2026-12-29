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

## Step 4: a landing waits by the same rule (12-29)

On 12-29 the owner set aside waiting for a forecast of a landing: a
landing's own steps count only young jobs' growth, as every rank's do, and
no rank keeps the landing's p90 free (the headroom), so a job waits only
while memory is short now. The landing's envelope, its headroom, the line's
reading of the landing slice's charge and the `ADMISSION_RULE` switch went
from the live path, with `OWN_RUN_AGE_MS`, which counted nothing under the
young rule. The landing slice's `memory.low` at the landing p90 stays: it is
the kernel's protection, not the line's.

The replay of step 3 was run again with landing waiters replayed and landing
jobs counted only while young, for every rank, with no headroom. It also
ages a job that has no start record of its own (a gate run, which registers
without waiting) from the first record that lists it, where step 3 counted
none of them. No record is written while a landing's step heads the line, so
the replay cannot move a landing step's start; each one's start under the
rule is read from its own start record instead: at its arrival when what
was available less its young jobs' growth met the floor, otherwise once
those jobs passed three minutes. In minutes of waiting:

| Rule | Landing steps | Agents | Full check | Evictions | Thrown away (min) | Least available left |
|---|---|---|---|---|---|---|
| Logged | 338 | 16,169 | 3,743 | | | |
| Young 3 min, landing kept (landed) | 338 (as logged) | 12,285 | 3,354 | 149 | 479 | −3.19 GiB |
| Young 3 min, landings by the same rule | about 54 | 11,735 | 3,506 | 248 | 718 | −3.19 GiB |
| The same, two evictions per 15 s while a landing checks | about 54 | 11,749 | 3,506 | 249 | 715 | −0.23 GiB |

The landings' 141 waits in the line (62 landings) fall from 333 to about 54
minutes; 92 of them start at arrival. The 05:20Z landing of `6cea46cdb29e`,
whose `records` step waited 510 s with 20.9 GiB available behind its
envelope, would have waited 180 s, until its gate run was three minutes old.
No moment had only a landing's early starts below the mark, so no landing
job would be the watch's to stop. The one moment out of memory, 12-28
22:48Z, is the same under both rules and holds no landing: a burst of four
agents' jobs the replay started early against one reading of 13.7 GiB, each
modelled as holding its whole peak at once. A second eviction per 15 s while
a landing checks takes it to −0.23 GiB under both. Raw output, in
`~/.cache/nts-scratch/1864/`:

| File | SHA-256 |
|---|---|
| replay-landing.ts | e0a849ca3fd5612be21145996e15aa319527de528b5f259458f311b29109728d |
| replay-landing.log | dcdd3c20483671637089ba12af83da2c7da2f5a6de8c2fb84b18f7a8f357548d |
| replay-landing1.log (two evictions per 15 s) | f44666c9d60a11b8f293c16ecc433a25b9b23e2b6e78afd3866d9e0b15b89e62 |
| landing-waits.ts | d830f84f125572dc43cd0d3235be71133267902c895db96acd95aa3008fa37e8 |
| landing-waits.log | b0a5b9862ab44ef9eec0bc0b6c85a8edd784662a6cfff528ed18dabd841587fe |

**The watch, with it.** Both gaps above went into the watch. It stops the
next job 5 s after the last (`EVICT_SETTLE_MS`, from 15 s) whenever the
machine is still short, and a landing's step first in line that the line has
held 30 s for room is a short machine. The settle time was replayed from 3
to 8 s: the work thrown away stayed at 711 to 713 minutes and the moment of
12-28 22:48Z at −3.19 GiB under every value, since its burst of starts fell
within a second, before any settle could pass; 5 s was taken. The replay
cannot model the landing's wait (no record is written while a landing heads
the line); under the same rule 49 of the 141 landing waits held their step
past arrival, for its run's young growth, 26 of them for 30 s or more. The
watch evicts for a landing's wait only while available memory itself is
below the 4 GiB start floor, so those waits, with the memory there, end by
themselves and stop nothing. The −3.19 GiB moment is accepted as a known
case: the kernel's rank order and admit.ts's retry answer it, and the trial
shows whether it is real.

| File | SHA-256 |
|---|---|
| settle-sweep.log | a34edde1305fb033cdbba24f2d6efd4d41e2a9c240e42057ae28d52449ab0a87 |

## The trial's clock

The trial runs from the eviction's landing, but its rule changed twice in
the first two hours, so its comparison is split at each change:

| From (UTC, 12-29) | Main | What a start counts |
|---|---|---|
| (12-27 05:13) | before `0e8d8ccf4c` | The forecast rule: the 48-hour baseline. |
| 05:13 | `0e8d8ccf4c` | Young jobs only, and the eviction watch; a landing's headroom still kept. |
| 07:00:59.7 | `7b1170115d` | A landing waits by the same rule (Step 4). |
| 07:34:33.7 | `c5d63503f5` (`09f6b8d415`) | A job's age counts from its start, for every copy loaded from here. |

**The age counted from the wrong time until `09f6b8d415`.** A started
entry's `since` was stamped when its holder built it, before it waited in the
line, so a job that had waited more than three minutes started already old
and counted no growth. At 07:03Z five jobs that had waited up to 91 minutes
started within 8 seconds, each counting none of the others' 19 GiB of key
peaks, with 14 GiB available. From 05:13Z until that fix, the trial measured
the young rule for jobs that started promptly and no rule at all for jobs
that had waited, so those hours compare neither rule. Each window above is
compared on its own, and the trial's 48 hours count from the fix's landing.
The replays above were not affected: they age a job from its start record.

**Old copies.** Every process decides by the copy its own tree held when it
started. Until each process that started under an earlier row is gone, its
row's rule runs beside the newer one. Between 05:13Z and 07:24Z, copies that
kept the landing's headroom while landings checked back to back held the
line's head for over an hour in all: they were restarted with main's
`admit.ts`, or their lanes stopped them (trees 31 and 17). The eviction watch
was held by a copy from 05:22Z (settle 15 s, no landing wait) until it ended
before 07:24Z. At 07:24Z every waiter and started job but one ran main's
code from 07:00:59Z or later (the same-rule row) or a tree past
`0e8d8ccf4c`. The one left is the full check's controller (tree at
`a5eedef861`, before `0e8d8ccf4c`), which waits at the full-check rank at
the back of the line. Copies that predate the line's rule version
(`LINE_RULE_VERSION`) hold no newer waiter behind them once that version
lands.

**The first landing under the watch** (`09f6b8d415` with #1873, checking
07:17:04Z to 07:34:33Z, 906 s) ran on main's code from before the fix.
Its run waited once: its `tests` step, 161 s, held by its own gate run's
young growth (12.3 GiB available, 19.5 GiB still to come), so the landing
wait never became an eviction. The watch evicted 9 agent jobs, all for
memory pressure (full avg10 5.05 to 6.17%), six between 07:18:03Z and
07:18:41Z and three again between 07:21:21Z and 07:21:33Z: those three
(1863's proof, 1848's JVM union, 1681's test262 proof) were each evicted
twice and now wait for a strict start. Available memory was lowest at the
evictions, 5.79 GiB; no job of the landing was killed, and the kernel's 33
kills in that window were all at a cgroup's own limit (the landing's OOM
tests and agents' `--memory-max`), none of the machine's.

## Step 5: pressure alone neither holds a start nor evicts, and no job waits for its whole forecast (12-29)

The rule's second version (`LINE_RULE_VERSION` 2) stops counting memory
pressure on its own. Its PSI `full` average was meant to show a machine
short of memory, but on 12-29 it reached the 5% bound with several GiB free:

- **Evictions.** All 30 evictions up to 08:08Z were for pressure, with 3.84
  to 12.53 GiB available (median 7.51), and threw away 4,047 s of runs.
  Between 07:51Z and 07:56Z jobs started at 4.5 to 4.96%, were evicted at
  5.05 to 6.26% with 5.8 to 12.5 GiB free, and started again. Under the new
  rule (pressure evicts only below the 4 GiB start floor) one of the 30
  remains: 07:39:27Z, 3.84 GiB available, a 40 s release build. This counts
  first-order only: a kept job is assumed to finish without a later eviction.
  Available memory never went under 3.91 GiB in the 2 s samples from 07:27Z,
  and the kernel made no machine-wide OOM kill this boot (all its December
  kills were at a cgroup's own limit).
- **An average still high after an eviction.** avg10 decays over tens of
  seconds, so the old watch evicted the next job 5 s later on the same
  episode. The new condition needs no reading of its own: an eviction frees
  memory, so a stale average evicts again only while memory is still under
  the floor, when the machine is short and the next eviction is due.
- **Starts.** Starts are held by the same bound: on 12-29 the landing's
  `tests` step waited 136 s from 07:52:02Z, and three agents 120 to 157 s,
  with 14.7 to 15.7 GiB available. Across the 29 waits from 07:30Z (3,186 s,
  1,098 s of them with both readings), pressure held the head for 166 s
  with at least 4 GiB available, 135 s with 8 GiB and 62 s with 12 GiB;
  landing steps 32 s with 4 GiB. No level between the floor and 12 GiB
  removes a distinct part of these: every held second had more than the
  floor. The replay of the day's log (both rules, every level from 4 to
  12 GiB) gave identical waits, 2,412 job-minutes, because pressure flapping
  around 5% within a second is not in a 1 Hz log; so the level is the start
  floor, where pressure adds nothing the floor does not already hold, and
  pressure holds no start.
- **What makes the pressure with memory free.** Reclaim and refaults spread
  over the machine's work, not a job at its own limit: over one minute the
  system's `full` time grew 1.57 s, shared by agents' jobs and `app.slice`
  (an agent's survey, tmux, the Signalbox host), with no `memory.max` event
  in that minute; cumulatively the Signalbox slice had 1,280 s of `full`
  with about 1.3e9 file refaults, and zram held 7.8 GiB of swap. `full` is
  counted per CPU, so one task stalled on a refault counts as a full stall.

- **A job evicted twice.** It waited for room for its whole forecast, and
  the line's strict order held every job behind it: from 07:57Z `1850 jB`
  (forecast 19.5 GiB) stood at the head, and at 08:14Z 13 jobs waited
  behind it, the longest 22 minutes, with 10.8 GiB free. It now starts by
  the same rule as every job and is not evicted again; with evictions only
  at a real shortage a third is rare, and a kernel kill of it is recorded as
  any other.

The evidence, with today's line log and both samplers, is kept in
`~/.cache/nts-scratch/keep/nts-scratch/1864-pressure.tar.zst`
(SHA-256 `7bb94953c48db2ea0770a2a4d4384cbd67ff161eec2dc66c693119c49651e0c6`).

## Step 6: a gate step never waits for its own run, and a narrowed step has its own forecast (12-29)

**The three-minute forecast is about right.** For the 55 starts from 07:30Z
that counted more than 1 GiB of young growth, the growth counted was
196 GiB in all and available memory fell 185 GiB over the next three
minutes (fall over counted: median 0.83, p10 0.39, p90 3.6; the fall also
holds the job just started and everything else). For 15 landing runs the
growth first published came to 130 GiB and their charge rose 126 GiB within
150 s. So the forecast stays.

**It held most of the waiting.** Of the waiting from 07:30Z, with the
samplers' readings, 3,138 of 3,299 agent seconds and 212 of 260 landing-step
seconds had at least the start floor available and pressure under its bound:
the young growth held them, by itself or through the head ahead of them.
Two of its causes were wrong, not the window:

- **A landing's step waited for its own landing.** At 08:09Z the landing's
  gate run, 47 s old, published 12.9 GiB still to come with 14.4 GiB
  available; that growth is its own steps', so its own `tests` step waited
  for itself. A gate step's waiter now names its run, and a landing's start
  leaves that run's growth out (`Waiter.run`, `countedGrowth`); another
  run's step and every other rank still count it, and so does every other
  rank's step its own run's, since that run has nothing the eviction watch
  can stop.
- **A narrowed step had no forecast of its own.** A landing's `tooling` runs
  only the test files its change reaches, and a narrowed run kept no
  history, so the landing's tree never measured `tooling` and borrowed the
  full check's whole runs: 0.74 GB per token at 24 tokens, 17.8 GB. The
  landings' reached `tooling` held 3.4 to 9.5 GB at 5 to 23 tokens in the
  last eight runs. A narrowed step now keeps its peaks under its own key,
  `tooling-reached`, in its tree's history, so a landing's is forecast from
  the landing's reached runs and a core's from the full check's. The Rust
  `tests` step already has a forecast of its own, by its selected targets,
  and is taken up in Step 7.

**Where memory goes.** GiB-minutes (a step's or job's peak times its wall)
over the 24 hours to 08:31Z, top ten. Agents' jobs are logged only from
05:19Z, so their rows cover about three hours and rank low by that alone.

| GiB-min | Share | Key |
|---:|---:|---|
| 2,658 | 17.1% | `tests` (landing) |
| 2,595 | 16.7% | `tooling` (landing) |
| 1,503 | 9.6% | `tooling` (full check) |
| 994 | 6.4% | `integrity` (full check) |
| 957 | 6.1% | `build-release` (agent, from 05:19Z) |
| 546 | 3.5% | `native-counts` (full check) |
| 428 | 2.7% | `program-oracles` (full check) |
| 426 | 2.7% | `interop` (full check) |
| 421 | 2.7% | `benches` (full check) |
| 389 | 2.5% | `release-build` (agent, from 05:19Z) |

The landing's `tests` and `tooling` steps take a third of the day's
memory-time: those two are where using less would help most.

The evidence is kept in
`~/.cache/nts-scratch/keep/nts-scratch/1864-young.tar.zst`
(SHA-256 `9466316bcfa61e32944cff72747a90acbc51af8fd74ee884cba2d497971579bf`).

## Step 7: the Rust `tests` step's forecast is what its runs held, with no pad (12-29)

**Correction to Step 6.** Its "13.5 GB for 6.0 to 6.7 GB held" mixed two
kinds of forecast. 13.5 GB (12.5 GiB) was the units' envelope, which a
landing used once after its replay width fell from 8 to 4, while no run at
width 4 had been recorded. A width-8 landing forecast 14.0 GB and held
10.3 GiB. The forecasts admission otherwise used at width 4 were 6.6 to
8.8 GB.

**Where the excess comes from.** Admission forecasts the step from the
whole-step charges its tree recorded for the same workload: the same replay
width, and the exact targets or a selection that covers them. It takes the
largest of the last five, as every step's measured peak is. The recorded
charges are right: they are the step's own cgroup peak, the figure it
held. Onto that peak admission added a pad, the worst increase of any
recorded run over its own forecast, rounded up to a power of two. On 12-29
that was 2 GiB on every forecast. The pad came in on 12-02 (#1299), when
the line reserved memory for a landing. The line keeps nothing now: a start
counts three minutes of growth, and the eviction watch answers a later
miss.

The landing of 2081be0dee6b (09:50Z, width 4) shows it. Its `tests` start
forecast 8.22 GiB, 6.22 GiB recorded plus the 2 GiB pad, and published
7.7 GiB still to come. The step then held 6.03 GiB over 912 s. The two
agents' builds evicted at 09:51Z had started before that step, at
09:49:53Z and 09:50:21Z. The forecast decided neither eviction: the step's
real growth took available memory from 5.6 to 3.9 GiB, and the watch
evicted below the floor with pressure at 8.7 to 9.1%.

**Replay.** Every recorded whole-step charge on the machine, each forecast
from the rows before it, compared with what the run then held:

| Forecast | Forecasts | Below what was held | Largest shortfall | Mean over-forecast |
|---|---:|---:|---:|---:|
| With the pad (today) | 68 | 8 | 0.97 GiB | 0.88 GiB |
| Without the pad | 68 | 16 | 0.97 GiB | 0.33 GiB |

The pad did not prevent the largest shortfall. The eight it did prevent
were 0.05 to 0.54 GiB. Every shortfall without it fits inside the 4 GiB
start floor. So the forecast is now the recorded peak itself. A
workload never recorded still uses the units' envelope, once.

The evidence is kept in
`~/.cache/nts-scratch/keep/nts-scratch/1864-tests-pad.tar.zst`
(SHA-256 `9b5aa30b48ea074f8d290bd8994020f46f7e1c5f59beca05fe048c8f4a555612`).
