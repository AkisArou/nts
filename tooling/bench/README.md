# Immutable run records and comparators

`nts-bench` publishes through `run-record.ts`, the same typed authority used by
comparator sittings. It validates the inventory and every cell, derives policy v1
from [The bar](../../docs/README.md#the-bar), and creates one immutable JSON file
under `results/benchmarks/runs/`, with the raw evidence in
[a file of its own](#a-record-and-its-evidence). Each native backend faces every comparator
independently. The rendered `full.md` uses the newest complete run; partial runs
remain records of their own. Each backend/comparator pair compares its within-run
ratio with its best prior ratio on the same machine, source/input inventory and
harness contract. The current contract, `one-window-loop-v1`, runs every timed
and counted path of a harness through its one window loop (Counting mode), so
a reference's timed loop is the code its count measures; a run under an earlier
contract is never an own-best for it. A loop kept for counting alone is
compiled apart from the timed one, with the workload inlined into each, and
reads other code: such a copy read 10.8% more instructions an operation than
the shared loop on C++ in-narrowing, and 2.7% more on ScriptC strings. The
loop times itself and stores its sum and time after the clock's second call,
so the sum is kept as a loop inlined into a timing caller keeps it: a
workload called out of line pays one call, a reload, an add, a spill and the
loop's own decrement and branch an operation, and a workload inlined into it
keeps its sum in a register. A loop that returned its sum, or added to it
through a pointer or a volatile, paid one to three instructions an operation
more on the smallest rows. event-state's nts columns still read one
instruction an operation more than main's inlined loop: clang copies the
workload's result to a second register before the runtime's tick call. Timed pairs also require matching comparator digests, versions,
commits and recipes. A ratio loss exceeds max(1.05, the product of the current and
prior backend and comparator spreads). A timed loss is marked SLOWER only if
the current backend time divided by its prior time also exceeds max(1.05, the
product of those two backend spreads). The report retains ratio losses, both
timing factors, the four spreads, their product, the comparator, compiler and
run. Invalid, unverified or missing pairs remain unestablished. A backend
regresses only when at least one pair is established and all established pairs
support SLOWER. A timed verdict warrants a paired timing check.
`node tooling/records/summary.ts benchmarks` prints the same model as JSON, with
each backend's ratios to the C++ and Java references beside it; the benchmark
summary contract is version 5 and its definition is
that file's header.

The standing engine columns are node, Bun JIT, Bun AOT and ScriptC. `comparators.json`
declares their versions, commits and artifact checksums. Installed inputs are read
from `NTS_BENCH_COMPARATOR_CACHE` (default `~/.cache/nts-comparators`). Measurement
never downloads or builds an engine. A missing artifact is an absent cell with a
reason; an installed artifact with the wrong checksum is an instrument error.
Bun JIT and AOT use the same verified binary; AOT runs an executable made by
`bun build --compile --aot`. ScriptC always receives `--node-islands=off`, with no
explicit Node bridges.

Every engine runs, and Bun AOT and ScriptC build, from the row's comparator
workspace (`comparator-workspace.ts`): a directory outside the repository
holding copies of the row's captured sources at their repository-relative
paths (its own files: a source nts bundles, such as its Node timers, is
nts's implementation of a facility every engine brings, and no disk holds
it), a `package.json` giving them the module type `benchmarks/package.json`
does, the corpus's compile options (`tsconfig.fixtures.json`) as
`tsconfig.json`, and an empty `bunfig.toml`. Bun is pinned to those files
(`--no-env-file`, `--config`, `--tsconfig-override`, and for a compiled
executable the `--no-compile-autoload-*` flags), so no file at the
repository root or in an ancestor directory changes what an engine runs. The
workspace's path is a function of the row and its build directory, since
ScriptC's symbols hash its sources' absolute paths. Each engine's recipe, a
digest of the files and flags it runs under, is recorded beside its pinned
build in the run (`comparators`); the files themselves, with their digests,
are in the row's provenance. Refusals, aborts, build failures, CPU-budget exhaustion and
hangs retain their status and command receipts rather than a timing.

All four engines execute one typed projection of the canonical JS timer. The
projection changes types only; every call reloads the exact input bits through
atomic storage and consumes the accumulated result after timing. Each column
keeps five process attempts, its spread, checksum, exact commands and build cost.
Cold process launch through the first completed workload is measured separately
from warm throughput, by the launch timer below: one launch of the same body,
before any warm-up, recorded in the cell's details as `coldStartup` with its
`protocol`. Details written before the timer carry no protocol, and two
cold-startup observations compare only under one named protocol. Builds exclude
CPUs 4–5; timed launches use CPU 4 under the ordinary measurement lock, with
sibling counters and machine conditions retained.

# Launch rows

A case directory holding `launch.json` is a launch row: its `case.ts` is a
whole program with no exported workload, launched by the launch timer below.
The marker's one reader is `launch-marker.ts`. Exactly
`{"metric":"launch-to-exit"}` makes each cell the time from process launch to
exit; `{"metric":"executable-size"}` selects the size instrument, and the peak-RSS form is in "Peak-RSS rows" below. Any other content of the
marker is an error. The `startup` group's rows are launch-to-exit rows.

- **What is launched.** nts C and nts LLVM are the executables `nts build`
  makes, from a generated project whose config declares one `app.cli` product
  per backend, with the `nts` beside `nts-bench`. Both binaries embed a
  digest of the files under their source roots as they were built
  (`tooling/cli/source-roots.txt`, `tooling/cli/source_identity.rs`); a run
  requires `nts-bench`'s, and a launch row the `nts` one `nts version` names,
  to equal the measured commit's (`source-identity.ts`). A commit that
  changes none of a binary's roots changes neither its digest nor its build.
  Every repository file Cargo's dep-info for a binary names (what rustc and
  its build scripts read) must lie under its roots or a content-pinned path,
  or the run refuses that binary; the nightly copies each binary's `.d`
  beside it. A test also holds each list to its crate's `cargo metadata`
  path-dependency closure. Each launch row is measured at the session's own
  commit, and the record refuses one that was not. Node and Bun JIT run `case.ts` itself with no
  flags; Bun AOT and ScriptC are built from it as for throughput rows. nts JVM
  is `NOT_RUN` and C++ and Java `NOT_PROVIDED`, each with its reason. A cell's
  details name its recipe, command, artifact digest and argv.
- **The timer** (`launch.c`, built with clang and driven by `launcher.ts`;
  C because the per-child `wait4` rusage it needs has no safe Rust binding
  here, and the workspace forbids unsafe code) pins itself to CPU 4 and sets
  its CPU and core limits once; children inherit them, so no wrapper process
  is inside the window. Each launch is `clock_gettime(MONOTONIC)`,
  `posix_spawn`, `wait4` on that pid, `clock_gettime`. While a child runs the
  timer only waits. A child's stdout and stderr go to files opened before the
  clock starts and read after the sitting, so a child never blocks on output.
  Each launch keeps its wall time, exit status or signal, whether it passed a
  bound (the wall bound killed it, or its own CPU time reached the CPU bound),
  wait4's user and system time and peak RSS (an observation only; size and
  RSS rows are their own instruments), and the user and nice ticks of the
  timed CPU's sibling 5 around it. Those ticks are 10 ms, so for a launch of
  a few hundred microseconds a non-zero count shows the sibling ran a program
  and a zero shows little; the row's spoil check over the whole case is the
  disturbance control.
- **One sitting per row.** Every column, and `/bin/true` as the timer's own
  floor, launch in rotating rounds (round r starts at column r): three warm-up
  rounds, which only warm the page cache, then 21 timed rounds. All columns
  share one cwd (the row's comparator workspace) and one environment: `HOME` and `TMPDIR`
  empty directories of the sitting, `PATH=/usr/bin:/bin`, `LANG=C.UTF-8`,
  `TZ=UTC`, and nothing inherited, so no comparator cache is switched on by
  ours. The environment's digest is in every cell.
- **The cell** (`launch-cell.ts`, `launch-to-exit-v1`): every launch exited 0
  within its bound and printed the same stdout. The value is the median of the
  21 timed launches, the spread the ratio of their upper to lower quartile, the
  checksum the stdout's SHA-256 prefix. Node's output is the oracle, as for
  throughput rows. That checksum holds the executable `nts build` ships; the
  case's `case.ts` is also a whole program to the differential, recorded as a
  `program` row and compared whole with node by `nts check`
  ([cli](../../docs/reference/cli.md#nts-check)), on C, LLVM and the JVM, by
  the gate's `launch-agree` step at every landing that touches a case. A row
  refused by name stays listed in `LAUNCH_DECLINES`
  (`tooling/gate/verdict-policy.ts`), with the refusal it must still decline
  with, until its task lands. A non-zero exit or signal is `ABORTED`, a launch past its
  bound `TIMED_OUT`, launches of one column that print different output
  `INVALID`. A record reader derives the value, spread and checksum again from
  the launches; a missing, short or inconsistent launch list is refused.
- **The row** carries `kind: "launch"`; throughput rows carry no kind, and a
  row's own best comes only from rows of its kind. The floor and the sitting's
  provenance are in the row's conditions. `--count` does not count launch rows.

# Executable-size rows

A launch case with `{"metric":"executable-size"}` in `launch.json` records
whole-file bytes from the same product that the launch timer runs. The
`executable-size` group names hello world, the JSON/builtins program, and
FlightPlanner, the largest benchmark by case-local TypeScript source bytes.
FlightPlanner calls its original workload once; a refusal stays visible rather
than substituting a smaller program. New cases and cells land pending; build
records and the nightly immutable run writer measure them after landing.

The headline is **as-shipped executable bytes**: exactly the file `nts build`
makes, with whatever runtime it links into that file. The same rule holds for
Bun AOT and ScriptC. Shared libraries, including libc and any shared runtime,
are listed separately with their resolved paths, whole-file bytes and SHA256;
those bytes are never silently added to any column. The product's ELF
interpreter and DT_NEEDED names disclose its linkage. Static dependencies are
already part of its file bytes. Bun AOT embeds Bun's runtime. Node and Bun JIT
produce no standalone product for this source, so their size cells are absent
with that reason; node still verifies each product's output. JVM, references
and missing or failed comparators retain their own absent reasons.

`executable-size.ts` consumes the timed executable once, before cleanup. It
copies it privately, applies `llvm-strip --strip-all` to the copy, and measures
that file too. It never rebuilds or changes the shipped product. The same
clang driver selected by the nts build recipe resolves its own installed
`llvm-strip`; strip must be beside clang and match its LLVM major.minor.
No host-strip fallback is allowed. Both tools' paths, versions and SHA256 and
the strip arguments are retained. The stripped product must execute and match
the original and node output. A missing, empty, non-ELF or malformed artifact,
a failed strip or an inconsistent receipt is an instrument error, never a size.

`kind: "executable-size"` cells retain the launch observations and a strictly
checked `executableSize` receipt (`executable-file-bytes-v1`). Both shipped and
stripped views have separate within-run ratios, bar verdicts and own-best
histories; `full.md` shows both, including losses. Bytes have spread 1; timing
noise supplies no size allowance. Stripped histories additionally require the
same strip version and SHA256 in both columns. Both histories require the
same effective build recipe (flags, product and backend; paths and untimed CPU
masks are normalized). Shipped histories do not depend on strip identity. Dynamic closure size is disclosed separately in either view.
The record readers derive and check both sets of verdicts. A review sitting's
run JSON stays in kept scratch, cited by path and SHA256; only the nightly
writer publishes the official run after landing.

# Peak-RSS rows

A launch row whose `launch.json` is
`{"metric":"peak-rss","case":<case>,"function":<name>,"input":<number>}` is a
peak-RSS row: it calls that case's workload once at that input, and its cells
rank by peak resident set. A peak-RSS row is named `rss-<case>-<input>`, and a
case is measured at two or three sizes.

- **The program.** Its `case.ts` is exactly the text `peakRssProgram` derives
  from the marker (`launch-marker.ts`): an import of the case's workload and
  `console.log(<function>(<input>))`. The input is a literal, so each size is
  a program of its own, built per row: nts does not provide `process.argv`
  (#871), so one binary cannot be launched at three inputs. The input must lie
  inside the case's declared domain for that function's one parameter
  (`case.domains.json`: its minimum, maximum and integer flag). A marker
  with another field, a case without that domain, an input outside it, or a
  `case.ts` that differs from the derived text refuses the row as an
  instrument error.
- **What is launched** is what a launch row launches (above), with the same
  recipes. Every column's measured process is the program itself, and wait4
  reports that pid: nts C and nts LLVM are the executables `nts build`
  makes; Bun AOT and ScriptC are the executables their builds make, executed
  directly; node and Bun JIT run `case.ts` in their own process and start no
  child process (their workers are threads, whose memory is the process's).
  wait4's ru_maxrss covers a child and the descendants it reaped, so a
  wrapper could only add to a value, never hide one. nts JVM and nts f64 are
  `NOT_RUN`, C++ and Java `NOT_PROVIDED`, each with its reason.
- **The cell** (`peak-rss-cell.ts`) is a launch cell (`launch-to-exit-v1`)
  with `peakRss`: the median of its 21 timed launches' ru_maxrss in bytes
  and their interquartile ratio, from the same wait4 that ends each launch's
  time. So a cell shows memory beside time from one run, not from a second
  sampler. A launch with no resident set, or a recorded `peakRss` its
  launches do not derive, is refused by every record reader. An absent cell's
  `peakRss` is null.
- **Growth proves the work ran.** A literal input could let a compiler fold
  the work away. A run derives each column's growth over a case's rows
  (`growth` on each row, checked like the verdicts): `GROWS` when the column
  ran at two or more sizes and its time rises strictly at every larger input,
  `FLAT` when it did not, `UNESTABLISHED` below two sizes. Time is the
  counterfactual to folding: folded work takes no longer at a larger input.
  Memory is the ranked value and takes no part in growth, since doing the work
  in constant memory is the best outcome a peak-RSS row can show. A
  comparison involving a column that does not grow is `SUSPECT`, with its
  ratio, and is never ranked, nor a source of own best. Every OK cell's output
  must match node's at its size, as in every row.
- **Verdicts** hold the bar's ratios to peak bytes: at 0.8× node's or Bun
  JIT's bytes or less a row is won, short up to 1×, and lost above; against
  Bun AOT and ScriptC it is won below 0.95×, tied within max(1.05, the two
  cells' RSS spreads), and lost above. Own best compares the same row kind's
  bytes ratios. The row carries `kind: "peak-rss"` and `sized`, the case,
  function and input.
- **Baselines.** `full.md`'s peak-RSS section names startup-empty's peak RSS
  in the same run per column (each runtime's footprint doing nothing), and
  each row's `/bin/true` floor from its own sitting, so a runtime's baseline
  and its work can be read apart.

The workload inventory comes from the snapshot already captured by `case()`:
normalized URI, the native producer's `xxh3-128-le-checked-utf8-v1` content digest
and transform identity, sorted and framed with exact input bits. This is checked
UTF-8 source text after native decoding and overlays, not a digest of disk encoding
or a later reread. Declarations remain in that graph; their inventory, build recipes and toolchains
have separately retained provenance. The compiler artifact is hashed and its build commit is recorded.

For an agent's review evidence, use
`nts-bench --sitting ~/.cache/nts-scratch/<N>/sittings/<id>/ [case ...]`
(or combine `--sitting` with `--group`). The named directory must be fresh and
outside the repository, including after resolving symlinks. The same measurement,
sealing, validation, verdicts and `renderFull` produce `<run-id>-sitting.json`
and `full.md` there. A partial sitting's page shows its selected rows against
published history. Both outputs identify themselves as a sitting; its JSON has
`purpose: "sitting"` and an id ending in `-sitting`. Publication and the published
store reader refuse it. Cite the scratch path and SHA-256 in the task's record.
The command leaves `results/`, Git HEAD and the index untouched; it creates no
results commit to drop. Count, render and journal modes cannot combine with
`--sitting`.

The nightly command omits `--sitting` and keeps the published path:
Each completed run is published atomically and followed by a results-only commit.
The index must be clean; only the new record and generated page are staged.
`--render` regenerates the page without restamping an old observation.

## A record and its evidence

Publishing a run writes two files.

- **The evidence** is the whole sealed run, checked against its own raw
  samples: build commands and receipts, every launch and attempt, row
  conditions, logs. It is one zstd file,
  `~/.cache/nts-scratch/keep/nts-benchmarks/<run-id>.json.zst`, with its rows in
  that folder's `index.tsv` and `SHA256SUMS`. No cleanup removes it.
- **The record** (`schemaVersion` 2) is what `retainRun` keeps of that run:
  every cell's status, value, spread, checksum and whole reason, the verdicts,
  a build stage's CPU time and outcome, launch floors, executable-size receipts
  and the run's metadata, a row to a line. It names the evidence and its
  SHA-256.

Comparisons, `full.md`, the summary and the gate's record check read records
only, so they give the same answers on a machine without the evidence. The
evidence is written and synced first, so a record never names a file that was
not kept; a folder without room, or that cannot be written, refuses the
publication by name. Publishing a run again changes nothing, and different
bytes for a published run are refused.

`node tooling/bench/run-record.ts check-evidence <root>` holds each record to its
evidence: the digest, the run's identity, every check of a whole run, and the
reduction itself. It prints `ok`, `wrong` with the reason, or `not present` for
a file this machine does not have, and fails when one is wrong.

The store holds records only: a whole run in it is refused. A sitting stays one
whole file (`schemaVersion` 1) in its scratch folder, read through the same
reduction. The runs published whole, before records named their evidence, were
split by the same publisher; `record-migrations.ts` lists each file's Git blob
before and after, and the SHA-256 of the whole file its evidence unpacks to.

# Counting mode

`nts-bench --count [case ...]` (or `--count --group <name>`) counts instead
of timing: one count-driver owner serves native, Java and JS columns. It
chooses repetitions from an instruction-count probe and counts each process
in windows. A counted process warms the loop once, then runs three empty
windows and two work windows, in that order, and a JIT column's process a
priming window, work-0, between them: an empty window runs the work
windows' own path with no operation, so it cannot change the program's
state, and the priming and work windows each run the same n operations, the
first work window counting the same operations as a replay at the same size
does. perf
counts one named instruction event a window (`-D -1 --control`), and the
harness (`benchmarks/common/main.cpp`, `Bench.java`, `bench.mjs`) enables
and disables each by name and waits for perf's acknowledgement around it
(`NTS_BENCH_COUNT_WINDOWS`: a window named `work...` runs the n operations,
and the one named `work-1`, or else the first, is the one reported: its
sink and time belong to the counted window, never the priming one). A
counted process runs exactly the warmup asked; the JVM's timed path keeps
warming until compilation goes quiet, which its count does not, so a
stateful row's windows cover the same operations in every column. Every window, the warmup and the timed
trials run the workload through one loop, the harness's window loop
(`run_window` in main.cpp, `runWindow` in bench.mjs and `Bench.java`), so
what is counted is the code that is timed; nts-bench refuses a native
binary whose `run_window` was inlined or cloned
(`src/harness_shape.rs`). A window perf did not count on one PMU
for its whole time, multiplexed or missing, is a count-driver failure that
names it. An empty window is not empty: a JIT's own threads add one-sided
work to it, a tier-up or a collection, which subtraction cannot remove. So
a count subtracts the median of its three empty windows from each work
window and takes their spread as its noise, and it resolves once both nets
are at least ten times that spread; until then it is taken again, in a new
process, sixteen times as large. An outlier in one empty window moves a
resolved count by at most a tenth, and the order the windows ran in never
changes the verdict or the count. The count is work-1's net.

The second work window says whether the column has settled. The priming
window, counted and discarded, makes work-1 follow a work window exactly as
work-2 does, so the transition out of the empty windows lands in it rather
than in work-1: json-parse-typed's Bun JIT at 16 operations read 136.7M,
95.7M and 94.9M instructions an operation in three work windows, its first
carrying what the next two did not. It runs after the warmup rather than out
of it, which would leave a count whose warmup is its repetitions with none.
An AOT column
(nts C, f64, LLVM, C++, ScriptC) tiers nothing and is accepted once it
resolves, warmed by its own repetitions. A JIT column is warmed by at least
1e9 instructions (`WARMUP_FLOOR_INSTRUCTIONS`) and counted over at least
1e8, each judged at its own warm operation: a cold probe that reads a first
operation's parsing and compiling sizes a count of a few operations, which
objects' node column once warmed by 10 operations, 1.2M instructions, and a
column that deoptimizes after its kth operation reads the code it will not
keep until its warmup passes k. Its first count is warmed to the floor at the
probe's operation; once it resolves, its own net an operation sizes it
again, and a count whose repetitions fall short of 1e8 instructions, or
whose warmup falls short of 1e9, is taken again sized to both, with a tenth
to spare, before it is judged. A JIT column (node, Bun JIT, Bun
AOT, Java, nts JVM) is settled when its second net over its first is within
a tenth of its row's AOT executable's over the same operations: the row's
first counted AOT column (nts C before f64, C++ and LLVM), which the driver
counts again at the JIT count's own warmup and repetitions, once a size,
in the row's `count/<row>-reference/` folder. A stateful row's
per-operation work legitimately moves from one window to the next, by an
amount that depends on which operations the windows cover. A row with no
counted AOT column holds the ratio to 1 (`count-driver.ts <cpu> <folder>
aot|jit|jit=<reference.json>`; host columns read the reference from
`NTS_BENCH_COUNT_REFERENCE`). Such a count is only a candidate: two
windows at one warmup cannot tell a cold plateau from a settled column,
since the warmup floor counts instructions, which a cold operation meets at
once, while a tier-up threshold counts operations.
number-format-significant's nts JVM read 3.85M instructions an operation in
both windows after 304 operations, and 286k after 3,909. A candidate warmed
by fewer operations than the timed path's own warmup (`HORIZON_OPS`, read
from `bench.mjs`'s `TIMED_WARMUP_CALLS`, which `Bench.java` matches) is
confirmed by one more process with the same repetitions, warmed sixteen
times as long (`SETTLE_CONFIRMATION`) but never past that horizon; one
warmed past it is accepted, since a
count as warm as the timing beside it cannot be colder than that timing.
The confirmation is judged by its own two windows first, against the row's
AOT reference over its own operations: one whose windows do not settle is
still tiering, whichever way its operation moved, and is judged as a count
of its own. awfy-deltablue's Bun JIT settled at 52.8M instructions an
operation after 21 operations, and its confirmation read 72.5M after 336
with windows 0.716 apart against its C++ executable's 0.9999; the cell
counted 31.5M once settled. A settled confirmation that reads more than a
tenth less an operation shows the candidate was cold: it is judged as a
count of its own, sized again from its warm operation and, once a
candidate, confirmed in turn. A settled rise, or a change within a tenth,
accepts the candidate, since a stateful row's work rises with the
operations before it (event-state). A column settled from the start costs one more process.
The confirmation's factor is what spans a plateau. Its warmup, planned at
the candidate's operation, also stays within 4e11 instructions
(`SETTLE_CAP_INSTRUCTIONS`), a runaway bound, and is clamped to the most
operations that bound allows (`confirmationWarmup`).

A column's reach (`reachOf`) is the warmest count the instrument takes: the
horizon, or the operations the 4e11 bound allows at its operation if fewer.
A count at its reach that settles is accepted with no confirmation. A
candidate whose confirmation the bound leaves under half the factor, eight
times its warmup, short of the horizon (`CONFIRMATION_FLOOR`), is not
confirmed that close, which could not tell a cold plateau from a settled
one: it is taken again at its reach. This is an instrument limit. A count
accepted at a reach short of the horizon is the warmest count within the
bound, not a confirmed one: its `net-count.json` calibration carries
`reach_limited` (the warmup it took, its reach at the operation it measured,
that operation and the bound), and the count table names it in a
`reach-limited (cap-limited)` note beside its row. A count is planned at the
reach of the count before it, so one whose operation reads dearer is accepted
at or past its own reach, and its mark says both. Bun AOT is judged as a JIT column: `bun build
--compile` ships Bun's runtime, which still runs the program through
JavaScriptCore's tiers.

A counted process is bounded by CPU time, never by wall time, which load
stretches (CountGuard): its process group's CPU budget is 120 s plus its
planned instructions, at the last estimate of an operation, at 5e8 a
CPU-second (`cpuBound`), read from the group's user+sys time every 5 s, so
it covers a JVM's threads and every child. A process whose CPU time stands
still for 120 s (`PARK_SECONDS`), with no output and no busy thread, has
parked. The gate's command owner
(`tooling/gate/active-command.ts`) runs the group and ends it past either
bound. A parked group, one past its budget and a command that could not be
run are each a named count-driver failure of the instrument's, never the
program's. The group lives no longer than the driver's command: an
interrupted command (SIGINT, SIGTERM, SIGHUP) has the owner kill the group
through its own spawn handle and waits until the group has drained before
it exits with the signal's status, so no counted process runs on unbounded.
A JIT count that resolves but
whose windows have not settled is taken again in a new process with sixteen
times the repetitions: a longer warmup lets a tier-up finish, and a longer
window amortizes what no warmup removes, such as a collection the warmup
left due to the first work window, which is steady-state work. Its warmup
is its reach, or its repetitions if more, from its last count's operation,
since a count at its reach is accepted when it settles. One that can grow
no further, its next count past the bound or its repetitions already the
most a count takes, is taken again at its reach if it is short of it. At
its reach it can warm no further: it is accepted, never as settled, and its
calibration carries `unsettled` (its warmup and reach, both work windows'
per-operation counts, their ratio and the ratio it was held to). The count
table names it in an `unsettled at warmup W` note beside its row, and the
structured count line (`--counts`) carries the mark, so no reference takes
it: native-counts refuses it as a base or head, and `count-bands.ts` refuses
it as a band sample. A count whose windows never resolve is a count-driver
failure, "never resolved". A column whose
processes settle into different shapes reads differently from process to
process. Three
processes each of strings, cyclic-churn, logical-assignment,
module-closures and json-parse-typed agree within a tenth on node, Bun JIT,
Bun AOT, Java and nts JVM, except five cells: strings Bun JIT read 78,106,
78,123 and 67,101 instructions an operation; cyclic-churn Java 167,078,
184,790 and 185,351, and its nts JVM 289,161, 260,673 and 260,093;
logical-assignment nts JVM 1,025,319, 1,235,792 and 1,237,997; and
json-parse-typed Bun JIT, whose 1e8-instruction target is one operation a
window, 96,427,911, 159,036,693 and 95,124,382. logical-assignment's node
column runs 1.38M instructions an operation until it deoptimizes, and 3.0M
after: warmed past the floor, it reads 3.0M in each process. Measuring each
row's JIT repeatability belongs to the band cohort.

The probe runs cold, one process a size: an empty window, then 1, 16,
256, … operations in one work window, until their net is at least ten times
that empty window, and it sizes the count to 1e8 instructions; that cold
window sizes the probe only and never judges a count. A replay
(`NTS_BENCH_COUNT_REPS`, below) is a native count: one count process at
its recorded repetitions, warmed by as many, which cannot grow. Any
positive net is its count, and one that nets no work is a count-driver
failure that names its numbers.
A probe that never resolves, or a count that never resolves, up to 50,000,000
operations, is a count-driver failure that names its column, repetitions,
work window, empty windows, net and the resolution it needed; nts-bench
still holds such a native or JVM row as an instrument error. With
`NTS_BENCH_COUNT_WINDOWS` unset the harness counts one unnamed window of
the work, enabling every event perf was given, which the layout adapter
uses.
Wall time never chooses the repetitions. Each counter is pinned to one CPU
outside the measurement pair 4–5. The printed cell is net instructions per
operation, beside each column's empirical repeat range from the
tool-written `results/benchmarks/count-bands.json` cohort. Native repeatability
is checked tightly; JIT tiering spread is reported without refusing a landing.
The range describes that cohort, not a guarantee about a future JIT draw.
`node tooling/bench/count-bands.ts --cohort <runs.json> --provenance <origin.json>
--record` writes a complete measured cohort; it retains samples and provenance,
and the reader recomputes the ranges before using them. Each run in
`runs.json` carries its `--counts` line's cells; a column's sample is its
count an operation, rounded as the table rounds it, and a run whose cell
has no count, or is marked `unsettled`, is refused. No measurement lock
is taken and no run record is published, so counted runs proceed in
parallel; a timed row still comes from a locked session on CPU 4. The
checksum agreement a timed row keeps is kept here too: calibration and
the counted run must print the same checksum, and every column must agree
with node's checksum from one uncounted run of the same entry and input,
before any count prints. Node's own count is informational: one the driver
cannot take (a JIT's threads can leave its empty windows above the work
under load) prints `--` with a note beside the row and never drops it, and
a row whose oracle run did not complete fails by name.

To replay a verified count, run
`node tooling/bench/native-counts.ts --base <store>/<revision> --output <dir> [case ...]`
from the tree being compared. Use `--bench <nts-bench>` to name the release
binary for that tree. The launcher checks the case and driver identities,
then reuses the accepted warmup and counted repetitions for each comparable
native column and any repeat. It compares with the existing column band and
holds if a comparable count reports a different number of repetitions,
including on a repeat triggered by another column.
New rows and changed case sources size their work by calibration. On a
driver change, the full check counts verified's comparable cells with the
current instrument at the accepted work size. It reuses the candidate's new
count when the native executable is byte-identical.
A selection of cases writes only comparison evidence.

The launcher passes the driver an internal `NTS_BENCH_COUNT_REPS` JSON
object mapping native executable basenames such as `event-state.nts` and
`event-state.ntsllvm` to positive integer repetitions. The driver validates
the whole map before selecting the count for its executable. An unfiltered
`nts-bench --count` invocation carrying that map calibrates unlisted
executables, including the unspecialized C and C++ columns.

Each counted row also writes its cost by phase to the file the header's
`phase records:` line names (`target/bench/phases/<row>.phases.json`): the
row's wall time, this process's CPU (capture, preparation and emission,
checker threads included), its waited children's CPU, every build stage
with its waited usage, and the wall time and children's CPU of each counted
column and of the host columns. Timing reads only the clock and `getrusage`
around those runs; the counted bracket is unchanged. Each counting run
starts that folder afresh, so it holds exactly the rows the run attempted.

`--out <dir>` builds a counting run in that directory instead of the tree's
`target/bench`, so rows count at once in processes of their own, and
`--counts <file>` writes the run's structured counts: a header naming the
binary's source digest, then one JSON line per attempted row, with each
column's net instructions and repetitions and the count driver's
`reach_limited` and `unsettled` marks, host columns included, or why it has
none, and whether a
failed row stopped in its own code or in the count instrument. The full
check's `native-counts` step (`native-counts.ts`) reads them; its record and
base rule are in docs/workflow.md, "After landing: the full check".

## Recorded settle warmups

A JIT column's settle point (the warmup and repetitions of the count it was
accepted at, that count's operation, and whether it was accepted at its
reach short of the horizon, which a count at the point marks again) is a
measurement of exactly what
the counted process runs, so it is recorded and reused rather than found
again by every count (`count-settle.ts`). Each JIT column declares its
identity, and the point is keyed on its SHA-256 over:

- the count instrument: `count-driver.ts`'s own bytes;
- the row and the column;
- the host CPU's model, which decides the code a JIT generates;
- the counted program's bytes: node's or Bun's executable, a Bun AOT
  executable, or the JDK's own `bin/java` launcher (a counted JVM column runs
  `<java.home>/bin/java`, never a version manager's shim on `PATH`, whose
  bytes say nothing of the JDK it runs);
- every file the counted process loads beyond it: the row's comparator
  workspace (its captured sources, generated entry, the timer projected from
  `benchmarks/common/bench.mjs`, and the configuration the engine reads) for
  node and Bun; the class directories (generated or hand-written classes,
  `Bench`, the runtime jar, Are We Fast Yet's classes) and the JDK's `release`
  and whole `lib` directory (the VM, the class library image, the class-data
  archive and the native libraries it loads), from the `java.home` its `java`
  reports, for Java and nts JVM. The probe runs without the JVM's option
  variables (`JDK_JAVA_OPTIONS`, `JAVA_TOOL_OPTIONS`, `_JAVA_OPTIONS`), whose
  `-Djava.home=` would name another JDK than the one `java` is;
- the shared libraries (the C library, the C++ runtime, the loader) that
  `ldd` resolves for the program and every declared shared object;
- its arguments and working directory.

The counted process's environment is closed, whoever starts the count
(`countedEnvironment`): only the declared host tools, the fixed locale and
time zone, the count's own temporary and its hash key reach it. An engine
flag in the caller's environment (`NODE_OPTIONS`, Bun's `BUN_JSC_*`, the
JVM's `JAVA_TOOL_OPTIONS`) never reaches a count, so the identity needs to
hash none.

The checkout, the build directory and every declared path are replaced by
their names, in the arguments and in every hashed byte, so one content in
another tree has one identity. A recorded point goes stale exactly when one
of these changes: a new comparator or JDK build, a changed source, entry,
harness or emitted class, a changed argument, a C library or C++ runtime
update, another CPU model, or any edit to the count driver. A stale point is
never read; its cell runs the full protocol above and records the point it
settles at.

The count driver's bytes belong to the identity on purpose. The driver
decides what a count is (its windows, its judgment, its marks), so a point
recorded by one driver says nothing about another's. Every edit to
`count-driver.ts` therefore makes every recorded point stale, and the table
is recorded again from a full count at the new driver (about two hours of
the machine's CPU for every row). That is the intended cost: never leave the
driver out of the identity, nor hash only part of it, to keep points alive
across an edit.

A counted process also opens files outside the identity. Each class is
listed here with why it is not an input to the counted work; a new
dependency of a row (TLS, say, or a file a harness starts reading) appears
as a change to this list:

| Opened | Why it stays outside |
| --- | --- |
| `/proc`, `/sys` | kernel state and the cgroup's bounds, which bound the work without being its input |
| locale archive and `C.utf8` files, `gconv-modules.cache`, `/etc/localtime` | the counted environment fixes `LANG`, `LC_ALL` and `TZ`; read once at startup |
| `/etc/passwd`, `/etc/nsswitch.conf` | the JVM resolves `user.name` once at startup |
| `/etc/ld.so.cache` | the loader's index; the libraries it names are hashed |
| `/etc/ssl/openssl.cnf` | node initializes OpenSSL at startup; no row uses TLS |
| `/dev/null` | a device |
| `/` and `/tmp/` | directory lookups above the workspace, where Bun looks for configuration its flags pin to the workspace's |
| Bun's transpiler cache (`~/.bun/install/cache/@t@/*.pile`) | Bun keys each entry by the module's content (one content at two paths reads one entry; a changed byte makes another), so an entry is derived from the hashed sources by the hashed engine |
| the count's control and acknowledgement FIFOs | the count's own channel |

The list was taken from `strace` of one row's count in every JIT column.

A count with a point counts once there: no probe and no confirmation. The
hit keeps the whole settle judgment: it must resolve, its windows must
settle against the row's AOT reference, and its operation must not read
more than a tenth above the recorded one, which a cold plateau at a stale
point would. A hit that fails any of them stays in its calibration with the
reason, and the full protocol runs after it. Its calibration's `recorded`
says how the point fared (`hit`, `mismatch` with `why`, or `miss`), under
which identity and from where.

A count at an unchanged identity therefore spends one launch on each JIT cell
whose point holds, and no confirmation. A cell whose point does not hold in
the new process (its windows do not settle against the reference, or it
reads more than a tenth over the recorded operation) is a mismatch: its
calibration names why, and it pays for the full protocol, confirmations
included. Reuse is judged over the hit cells alone, against a pair of full
counts of the same rows at the same driver. In each column, the hits'
median and 90th-percentile |Δ| per operation, taken against the count that
recorded their points, are at most that pair's, plus two basis points. The
hits' signed median Δ lies within the pair's median.

A count looks in its own store first, `<out>/count-settle/<identity>.json`
under its build directory, then in the committed table,
`results/benchmarks/count-settle-warmups.json`. A miss, or a mismatch that
settles, writes its point to the store; a count never writes the table, and
a count marked unsettled writes nothing.
Each point keeps the commit its count ran at: HEAD, when the checkout outside
`results/` holds exactly HEAD's files and nts-bench was built from HEAD's
sources (`run-session.ts` `countedAt`); otherwise none, and why. Store points
are version 2; a version 1 store predates `counted_at` and is refused by name
(re-settle it).
`node tooling/bench/count-settle.ts --record --from <store>` is the table's
only writer: it promotes the newest point of each row and column at the
current count driver and keeps every other row. A point replaces its row
only when it was measured later; an older one leaves the row and is named,
whatever order stores are promoted in. `measured_at` is a canonical UTC
instant (`YYYY-MM-DDTHH:MM:SS.sssZ`, as `Date.toISOString` writes it), whose
text order is time order; any other value is refused by name with its file
and row, and nothing is written. Each row names its own point's
commit, never one the recorder supplies. `--record` holds the table's
directory exclusively (flock on the directory, so no lock file sits in the
checkout) from reading the previous table to publishing the new one; a
second `--record` says it is waiting and then promotes onto the first's
table. It makes every commit its
rows name reachable through `refs/cited/<sha>` before it writes anything,
then replaces the table atomically, so a refused citation leaves the
previous table as it was. A record that applies no point writes nothing,
and a kept row is written field for field as it was read. The store is read
once: the rows and the digest the table cites come from the same bytes. The
table cites its store by path and content
digest (`store`, `store_sha256`), and
`node tooling/bench/count-settle.ts --check --from <store>` regenerates the
table from that store alone at its recorded provenance and compares it byte
for byte; a table that kept rows of an earlier one says so. A build
directory's store outlives a driver edit and a commit, so it may hold an
earlier driver's points beside the current ones, and points counted at no
commit: both are left and counted in the table's provenance
(`other_drivers`, `uncommitted`), and a store with no point at the current
driver and a commit is refused. Every point must be its identity's own: its
file is named for its identity, and its row and column are the identity's.
The count header names the table's rows and this run's store.

# Optional C++ reference libraries

A case may put library names in `ref.link` beside `ref.cpp`, in link order:

```text
gmpxx gmp # GMP's C++ wrapper before its C library
```

Names are separated by whitespace; `#` starts a comment. Write `re2` for RE2.
The runner passes these as `-l` arguments only when linking that case's C++
reference. A case without `ref.link` keeps the usual flags. Arbitrary compiler
or linker flags are not accepted.

The runner first checks that a tiny C++ program links against the declared
libraries. A linker diagnostic explicitly naming a missing declared library
leaves the C++ column `--`, with the reason in the console, saved run and
results. Other toolchain, compilation, checksum and workload errors still fail
the row. Library availability does not affect any nts or host-engine column.
The runner never installs packages; references remain optional system tools.

# Layout intervals

Use `layouts-interval-run.ts` for a new placement-sensitive comparison. It
reuses the link and body checks below, samples at least 20 independent joint
code/heap layouts per arm, and reports an empirical interval and verdict. Its
native adapter (`layouts-native.ts`) samples through `layouts-sitting.ts`; the
counter scope remains explicit in every raw cell.

For each draw, both arms receive independent seeded function orders and heap
padding. The linker must produce distinct actual geometries, and hot function
bodies must match their own arm's reference. Each process starts fresh. The
heap helper holds bounded allocations before main and each thread body, with
their seed, requested bytes and address recorded. It wraps thread entry, with
no malloc/free interposition. A thread receives at most 2 MiB of requested
padding, and the helper refuses beyond 128 thread entries.

This samples malloc-backed startup placement. It does not replace an allocator,
shuffle every object or move shared-library code. Allocators outside that malloc
domain require another placement adapter. The motivation follows
[Curtsinger and Berger's STABILIZER](https://people.cs.umass.edu/~emery/pubs/stabilizer-asplos13.pdf);
this sampler does not claim its runtime re-randomization or Gaussian argument.

Inside a named bounded unit with the controller off CPUs 4–5, compile the helper:

```sh
clang -std=c11 -O2 -Wall -Wextra -Werror -fPIC -shared \
  tooling/bench/layouts-heap.c -ldl -pthread -o /fresh/run/heap.so
```

Use the native link plan described below with at least 20 unique seeds and
these additional fields:

```json
{
  "heapLibrary": "/fresh/run/heap.so",
  "interval": {
    "primary": "cycles",
    "rounds": 3,
    "confidence": 0.99,
    "resamples": 20000,
    "seed": 324508639
  }
}
```

The primary metric is declared before sampling. Native choices are `cycles`,
`instructions` and `nanoseconds`; all three receive intervals. Preparation
executes no workload:

```sh
node tooling/bench/layouts-interval-run.ts check experiment.json /unused
node tooling/bench/layouts-interval-run.ts build experiment.json /fresh/build
node tooling/bench/layouts-interval-run.ts measure /fresh/build /fresh/sitting
node tooling/bench/layouts-interval-run.ts record /fresh/sitting results/layout-intervals/name
```

Measurement takes the ordinary reserved-core lock. It retains rejected
admissions and a subsequent three-second read-only task/interrupt sample.
PID, thread name and tick deltas identify candidate offenders; last-CPU
endpoints do not attribute every tick to that CPU. The instrument never changes
affinity or the guard. A measurement unit must allow its children to use CPU 4
while its controller stays off both siblings.

Every layout first passes fixed-count output checks. Three or more A/B/A
brackets then run in shuffled layout order. Each bracket uses the geometric
mean of its A anchors, and each layout contributes one equally weighted arm
mean. The percentile bootstrap resamples those paired layout means. Hot
repetitions do not increase the independent sample count. No draw or outlier
is dropped. The default uses 20,000 deterministic resamples and a nominal 99%
interval for the ratio of arm means. An interval wholly below zero means
`improvement`, wholly above zero `regression`, and one containing zero `noise`.
The full arm ranges, per-layout deltas and A-repeat drift remain beside it.
The interval describes the chosen sampler and observed sitting; it is not a
universal bound over all placements or future machine conditions.

The native adapter checks exact count, warmup, checksum and repeated-addition
sink, and requires one numeric event at least 99% running on the pinned PMU.
It uses the counted driver's existing FIFO control protocol. Historical
validation drivers accept a positive ACK read; full ACK-frame validation is
not claimed. Native heap padding occurs outside the hot window, and this
adapter currently requires a single-thread native row. Peak RSS includes the
live padding, so these RSS values are not unperturbed memory baselines.

The record command re-derives every interval from complete raw brackets and
rejects altered summaries, signatures or populations before publishing.

# Native link plans

`layouts-link.ts` relinks matched native counted-driver inputs into seeded
function orders for `layouts-interval-run.ts`. It supports Linux x86-64 ELF
native C and LLVM outputs. It relinks immutable object inputs with lld's
`--symbol-ordering-file`. It does not change optimization flags, recompile
with different optimization options, or pick a winning seed. When shipping
uses a different linker, compare the unshuffled lld reference's hot
instructions and resolved constants/switch targets against the shipping binary
before measuring. Retain that comparison with the experiment; matching output
alone does not prove matching code.

## Input

An experiment JSON names matched native counted-driver inputs. Use the same
seed list for both arms and every row, chosen before seeing times:

```json
{
  "seeds": [101, 307, 509, 701, 907],
  "pairs": [{
    "name": "example",
    "backend": "llvm",
    "n": 2000,
    "checksum": "3ff0000000000000",
    "arms": [
      {"name":"base", "command":"/usr/bin/clang++", "cwd":"/build",
       "args":["-O2","-flto=thin","-fuse-ld=lld","base.o","driver.o","-lm"],
       "hot":["work"]},
      {"name":"contents", "command":"/usr/bin/clang++", "cwd":"/build",
       "args":["-O2","-flto=thin","-fuse-ld=lld","candidate.o","driver.o","-lm"],
       "hot":["work"]}
    ]
  }]
}
```

`contents` is the candidate arm's protocol name, independent of what it changes.
Supply the actual shipping link flags and all immutable object inputs; `args`
excludes `-o` and any existing ordering file. Both arms must use the suite's
native counted driver (`benchmarks/common/main.cpp`), with the same opaque seed,
checksum and hot call count. Backends of one case must use identical work.
Keep compiler pins, original compile/link argv, driver, objects and emitted
sources with the experiment. The mode accepts extra provenance fields in its
input and preserves the whole input in the build directory's `plan.json`.

Run builds in a named bounded user scope, with swap disabled, core dumps
disabled, nice 19, and orchestration pinned off CPUs 4–5, as required by
AGENTS.md. Each link starts above the 40 GiB disk floor and reserves its memory
as a `bench-layouts` job. Build output directories must be fresh.

## Link and body checks

Every seed must produce a distinct actual function-address layout, and every
named hot function must move. Instruction offsets, opcodes, registers and
literal constants must match the unshuffled reference within each arm. Only
resolved addresses are normalized; anonymous read-only numeric constants are
compared by bytes. Accepted lld ordering warnings about internalized/shared
symbols are retained. Other diagnostics and changed code fail the build.

# Layout range tables

`results/layout-ranges/` holds native layout range tables written by
`layouts-record.ts`. Each row retains every seeded layout from one sitting,
with equal weight per layout; its layout range is (maximum − minimum) / mean
over the layout means. The ranges are observations at the recorded pins,
linker and layout count, not a bound for unmeasured rows. A new
placement-sensitive comparison uses `layouts-interval-run.ts` (above).
