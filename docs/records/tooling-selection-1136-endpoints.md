# Range selection without corpus Programs (#1136, slice 2)

Measured on 2026-11-29 in pool tree 9, at commit 729bad0ae931 on main
af339f5a6156, while other agents' gates ran.

## Where an endpoint's time went

A CPU profile of one selector graph build (`owed.mjs --commit HEAD` at
9cf108e479) took 202 s. The landing asked its two endpoints one after the
other.

| Cost | Seconds |
| --- | ---: |
| 665 Program reads, 626 of them compiled-program corpus projects | 94 |
| ...of which fsync of private generated-project temporaries | 30 |
| Git status populations, recomputed per walked test entry | 21 |
| Parsing tooling modules | 19 |
| Batch validation | 17 |
| Endpoint tree preparation (worktree, linker, removal) | 20 |

#1160 measured the historical endpoint at b5fc81945e3b at 209.18 s, 208.3 s
of it the graph build (`~/.cache/nts-scratch/1160/endpoint-phases.log`,
sha256 `86718b84835e5440546720ce1d6138a33fd44890644cf2ff78aa88f491cd3969`).

## The corpus region

All 626 compiled-program requests read only tests/, compiler/, benchmarks/,
runtime/, the root tsconfig.fixtures.json and tsconfig.base.json, package.json
files and installed packages. The probe output is
`~/.cache/nts-scratch/1136/s2/reach.json` (sha256
`704dd75667abe5d60c343f30dc02eb8540296a3c36f8fcfc07c7b40230c7892c`). The
type-check projects of compiler/codegen/jvm and wpt read tooling/, so the
policy selects corpus projects by reader role, not by path.

## Before and after

The range probe is `selectRange` over HEAD and a commit adding one line to
the named file. "Before" is the serial graph build of 9cf108e479.

| Range | Mode | Load (1 min) | Wall |
| --- | --- | ---: | ---: |
| before: any tooling change, two endpoints in series | all Programs | 40-55 | ~400 s (202 s per endpoint) |
| tooling/census/rows.ts (leaf) | declared | 19 | 57 s |
| tooling/census/rows.ts (leaf) | declared | 13 | 43 s |
| tooling/gate/corpus-region.ts (a catalog pin) | checked | 18 | 110 s |
| `check.ts 729bad0ae931 --dry-run` (main's endpoint builds every Program) | checked | 12 | 128 s |
| after review: tooling/census/rows.ts (leaf), replay running beside it | declared | 12 | 68 s, peak 3.8 GiB |
| after review: tests/programs/arith/src/main.ts (corpus) | checked | 25 | 95 s, peak 5.8 GiB |
| after round 2: tooling/census/rows.ts (leaf) | declared | 35 | 48 s, peak 2.4 GiB |
| after round 2: tooling/bench/build-records.test.ts (reaches 185 declared benchmark projects) | declared, those checked | 27 | 79 s, peak 4.4 GiB |
| after round 3: tooling/census/rows.ts (leaf) | declared | 18 | 51 s, peak 3.1 GiB |
| after round 3: tooling/gate/test-wait.ts (a hub) | declared | 24 | 50 s, peak 3.2 GiB |

The peaks are the selection unit's memory high-water mark, including both
endpoints running at once. Of a declared range's wall time, about 18 s is preparing the two endpoint
trees, and each endpoint takes about 25-39 s. Earlier dry runs took
440-491 s.

## Replay

Each tooling commit since 11-09 was answered by a declared graph and by the
full Program graph of this tree. A commit that changes a path declaring
compiled-program projects (tooling/bench/build-records.ts,
rust-runtime-inputs.json or one of the sources it lists) got a declared graph
with those changes, so it built and checked those projects. The rows are in
`~/.cache/nts-scratch/1136/s2/replay/rows2.tsv` (sha256
`798a05e7cf14480d78b373f2090b56dd320aeb338d9c5e68a1a7d1f626d4aa5e`).

| Commits | Declared | Equal checks | Declared with their own corpus declarations | Checked | Declared, tooling scope a file list (median, p90, max files) | Declared, whole suite |
| ---: | ---: | ---: | ---: | ---: | --- | ---: |
| 1,351 | 932 | 932 | 20 | 419 | 546 (7, 32, 144) | 344 |

After the replay, a changed shell or Python script also selects 'checked'.
23 of the 932 declared commits change one, so the split today is 909
declared and 442 checked. Within a declared graph, a request whose reader a
changed module reaches is built and checked too. That only adds checked
Programs to a graph whose answers already equalled the full one.

The first replay ran before installation pins took part in choosing the mode
(`rows-before-pins.tsv`, sha256
`bb5e8901d747db8e2c60a00ac1549e1b1051dfd940baa8cada5be67e33948979`). It found
6 of its first 51 declared commits losing Rust targets. Those commits changed
an installation recipe module, such as project-inputs.ts or ranks.ts, that a
corpus Program reading an installed package reads through the catalog's pins.
A change to any of the catalog's 114 pins (98 under tooling/) now selects
'checked'.

Review then found a second gap. A declared graph trusted every
compiled-program request to have been checked when it was declared. But the
declarations live outside the region: tooling/bench/build-records.ts and
rust-runtime-inputs.json. So a tooling-only commit could add a request
whose Program reads outside the region, and nothing would build it. A
declared graph now builds and checks each request whose declaring reader or
catalogue is a changed path, or whose reader the change newly reaches by the
selector's own walk, through module edges or a shell script's inferred
launches.
A changed rust-runtime-inputs.json reads its declarations checked.
corpus-region.test.ts holds each route with its control. owed.test.mjs builds the real tree's 'checked' graph, and no corpus
Program reads outside the region.
