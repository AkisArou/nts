# Gate-run memory waits replayed under the whole-peak forecast (#1678)

Written 2026-12-18 at main `15ad38f666`, for #1678: a gate run's steps waited
in their own line behind the sum of each running sibling's largest recent
peak while the machine had memory free.

## Question

The full check's core runs and culprit probes waited 973 times for memory
between 12-10 and 12-18. Would a forecast nearer each step's real peak have
started those steps, and would it have started any into memory the run then
used?

## What the old figure counted

An elastic step (one that shares the run's token pool) was forecast by its
largest kept peak per token times the width it starts with. Its workers all
start at once, so most of what it holds does not grow with its tokens: kept
rows of the full check's history, as whole peaks in GiB at the most tokens
held during each run (`snap-out.txt`, columns: per-token figure at width 8,
then the five kept runs):

| step | per-token × 8 | kept whole peaks @ tokens |
| --- | ---: | --- |
| test262-builtins-cases | 1.09 | 0.60 0.51@4 0.59@4 0.51@4 0.54@2 0.60@4 |
| test262-jvm | 2.03 | 0.88 0.87@8 0.83@6 0.56@6 0.76@3 0.88@8 |
| llvm-rc | 0.69 | 0.30 0.30@8 0.29@8 0.24@4 0.26@3 0.29@8 |
| examples | 0.75 | 0.42 0.42@8 0.30@8 0.33@4 0.28@3 0.33@8 |
| rc | 0.72 | 0.37 0.32@8 0.28@8 0.25@4 0.27@3 0.37@8 |
| blockers | 3.68 | 3.02 2.64@8 2.02@5 2.91@8 1.38@3 3.02@8 |
| c-compiles | 3.88 | 3.88 3.43@8 3.44@8 3.34@8 3.30@8 3.88@8 |

A step that ran at a few tokens once was forecast at up to two to three
times what it holds at eight. The forecast now takes the largest whole peak
of the kept runs once any of them held the full width at its memory peak,
and per token times the width only without one (`stepForecast` in
`tooling/gate/step-scheduling.ts`).

## The 04:04Z snapshot

At 04:03:52Z on 12-18 core run `b7eb6ecc` held `jvm` in its line with 11
steps running. The line counted the running steps at 20.0 GiB, leaving
3.2 GiB of room against the 4 GiB floor. By the whole-peak forecast the same
steps count 16.3 GiB, leaving 6.9 GiB, and `jvm` starts. The pure decision
test in `tooling/gate/live-admission.test.ts` replays that state, and a
second case with the joint recorded peak 1 GiB past the floor still waits.

## Replay of 12-10..12-18 (the committed tool)

`node tooling/gate/admission-replay.ts --since 20261210 --until 20261218`
decides every logged wait again with the line's `decideStart` and the
production `stepForecast`, each run forecast only from the runs before it.

- **The logged growth is the baseline.** Each wait state's room, available
  memory, kept headroom and growth come from the run's log; each step's
  counted forecast is the one its start record in the run's line names (the
  summary's `measured_peak_bytes` is the runaway bound's, which differs for
  the Rust tests), else the summary's.
- **Every logged size is an interval.** The log prints each size to its
  last digit, so the room the line saw is the intersection of the printed
  room's interval, the interval its available, kept and growth figures give,
  and the refusal itself: every message says the room was below the floor,
  including one whose room prints as the floor. The current forecast changes
  that room by the share counted then less the share counted now, each
  published within a publish step (64 MiB) of its steps' growth.
- **The control is the counted figure:** it leaves the room as the line saw
  it, so it starts a wait only where the logged figures contradict their own
  refusal.
- **Charges were never logged,** so the gate run's logged share of the growth
  fixes only their sum. The replay searches every split of charges, each step
  at most its recorded peak, that gives the logged share within its rounding.
  A wait is started only when the current forecast starts it at the least
  room every interval and split allows; one it starts at the most room only
  is unclassifiable. A state no split explains is not replayed.
- **The pressure check is not in the log**, since a room refusal is decided
  first: the replay takes pressure as low. No wait in the window was logged
  for pressure, and all 1,265 wait messages in it are room refusals the
  replay parses (`unparsed-out.txt`).
- **Tokens at the peak were not kept before this change,** only the most an
  elastic step held at any time; the replay qualifies those rows by it, the
  forecast's evidence at its most favourable. Runs from this change on record
  the tokens at the peak (`memory.peak_tokens`).

227 runs, 2,832 step starts, 973 waits for memory (156,591 s).

| figure | waits started | seconds saved | waits started at the most room only | starts below recorded peaks |
| --- | ---: | ---: | ---: | ---: |
| counted then (control) | 0 | – | – | 193 |
| stepForecast | 324 | 17,651 | 93 | 153 (63 where the counted figure was not) |

1,202 wait states were replayed; 39 had a logged share no split of charges
up to the steps' recorded peaks reaches and are not. No state's figures
contradict its refusal. The whole-peak forecast starts below the recorded
peaks less often than the counted figure. Its 63 new cases are steps whose
run exceeded all five kept peaks, which no forecast from history sees. No
step of these runs was killed. Of the 324 waits started, 3 could have left
under 2 GiB had the run then reached its running steps' and the starter's
recorded peaks at once. That bound is their sum, not the run's own recorded
peak: starting a step earlier overlaps peaks the original schedule kept
apart. The timeline each run now records is what measures it.

Earlier versions of this replay are withdrawn. The first clamped the run's
held memory at zero where the logged growth exceeded its steps' forecasts,
read the runaway bound's forecast for the Rust tests and assumed one split of
charges (360 waits). The second held the printed figures exact and skipped
refusals whose room printed as the floor (326 waits, 51 unclassifiable).

## Alternatives measured (exploration scripts)

An exploratory replay over the same window (219 runs then, 2,666 starts) set
the old figure against the whole-peak forecast and a pooled cap of the token
budget:

| figure | waits admitted | seconds saved | starts below recorded peaks |
| --- | ---: | ---: | ---: |
| old per-token × width | 22 | 1,215 | 141 |
| whole peak at full width | 349 | 19,043 | 122 |
| pooled token cap | 502 | 36,905 | 836 |

The pooled cap was rejected: it starts below the recorded peaks at almost a
third of the starts. The exploratory counts differ from the committed tool's
by the run that finished after they were taken and by its simpler history
reconstruction; both order the figures the same way.

## Remaining waits

Most of the seconds still waited fall at the pairs of steps the line holds
together on purpose (`blame-out.txt`): tooling with native-counts
(30,894 s), tests with tooling (15,611 s), rust-inputs alone and beside
program-oracles, dex and integrity. Those are real peaks, not a forecast
error; the recorded timeline measures whether their joint peak is below their
sum.

## Follow-up check

One day after landing: the exact-overrun check on the runs' recorded
timelines (joint charge against the forecast at each start), the core run's
memory waits against the original run's 2,386 s, and the last day's OOM
retries and kills for full-check and culprit-search runs.

## Raw output

Kept in `~/.cache/nts-scratch/1678/` unless named otherwise:

| file | SHA-256 |
| --- | --- |
| `replay-report5.md` (the committed tool's output) | `9b2cd3945530ec43137bf02e59b8d053d467fe675bda850d8cbd9d973a9fead9` |
| `replay-report4.md` (the same before the overlap bound was uncapped) | `7291c25f4d37d6f42db1e97ade0b2de4263470745b85a7ab3519afd7bfbac7cf` |
| `unparsed-out.txt` (wait messages in the window, and those the replay parses) | `820b469fc343ccd428dbd40d35dc00aa0294f3e697da121676b25f4b956310c1` |
| `replay-report3.md` (the withdrawn second version's output) | `c63a469e3953d70e7d4ee86202295157557bc4c4b79628fff2eeae90b6dae029` |
| `replay-report.md` (the withdrawn first version's table) | `4b82647527738c9769ff23d66f1e6709b30e9beb3130c9d491b2a5d77d1fb3ad` |
| `runs.jsonl` (per-run step intervals, peaks, tokens) | `27cd8932fb6a98749c7c5833491797e115ca716be437c7c19fbbdd19e5141aca` |
| `waits.jsonl` (each logged wait's states) | `37734bfe37029e9eb98f9a2dc1878952ae4076fef824dcb953d9b08e89bbd46c` |
| `replay-out.txt` (exploratory replay) | `4b39f402160e91c0773ac55937944157ab15f2a7284ac81d36fba899efa60e01` |
| `blame-out.txt` (waits by running pair) | `97a4e68c3938600f3d3774e0c3c9664257b48efe3e29ffea17a8eaa0dcf5386d` |
| `snap-out.txt` (kept rows and the 04:04 levels) | `01368a4c26748d94e528b605ab46e3c8e3e5749987638a9f8892b030d46111c2` |
| `../coordinator/core-b7eb6ecc-tail-1218T0404.txt` | `8049e1fef564c0d6f8897df5eed186657c6a81c64200088102a6bacf8038ae75` |
| `../coordinator/admit-status-1218T0404.txt` | `f3a018f544cf2beb50459e0c272adee3f92fa35da4eacb1306d278c7b9346833` |
