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
| replay.ts | 98900e81f74677d19418d777eba628968c1f8856c019cb36ef402a0bfa7a751d |
| forecast-error.ts | 5231a5e46e7c78ddc133a07002a844a285b7a3eefa4710c0467ebc1786877a0a |
| replay-4d.log | b2e237c83e184c5af651ab7e4c1208f6eff3c4a14c737c77239b1333e0f1a5f1 |
| replay-4d.json | d02775036b49697008b8cd212cf14428f91706f24f9cd28b3fa09625ccfa4a2f |
| forecast-error.log | 66bee0286e3e40ac6be0da82780bf944e799a3ba184f07fe81bd8e5dcb699fa7 |
