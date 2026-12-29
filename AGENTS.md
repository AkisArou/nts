# Working on nts

Rules for every contributor, human or agent. Each is here because breaking it
cost real time; the reason is beside it. What working on nts has taught beyond
these is in [`docs/contributing/lessons/`](docs/contributing/lessons): read the topic before
working in it.

nts compiles TypeScript ahead of time to native code, the JVM, WebAssembly and
Node addons. The README says what it is for; [`docs/architecture.md`](docs/architecture.md)
says how it works, and [`docs/README.md`](docs/README.md) indexes the rest.

## Always the best architecture

**Build the best design you know, never an interim step toward it** (user,
2026-10-28). A profile or review sometimes shows a cost the right design
removes: a conversion, boxing or tag dispatch the types already rule out, or
work a known native implementation does faster. Then build that design
directly. A smaller fix inside the wrong representation is not a step toward
the right one; it is work to undo. nts has no users yet, so nothing is fixed:
refactor or replace representations, runtimes and code outright. If the best
design isn't known, measure until it is, then build it.

## Tasks

Work is a task: a GitHub issue under its foundation or theme group, with
groups under their stream's parent issue. One agent takes one task, small
enough to land within a day ([`docs/workflow.md`](docs/workflow.md)).
Every issue is made with `node tooling/tasks/new.ts`, which checks its card and
labels; [`docs/plan.md`](docs/plan.md) holds the priorities and the order of the
streams.

- Two tasks editing one file lose hunks: before editing a file another open
  task is changing, say so to that task's agent.
- A change to the compiler's core (`compiler/`, `runtime/c/`), the gate or the
  landing tools is read by the coordinator before it is submitted.
- Report a compiler defect as a fixture (below), then an issue made with
  `tooling/tasks/new.ts`, not as prose. One that blocks nothing, in code that
  never worked, is a comment with its fixture on its area's `kind:backlog`
  batch issue instead; a wrong answer, crash, regression or flake is its own
  issue.

## Your tree, and the shared checkout

A task works on its issue's branch, `<N>` or `<N>-<slug>`, in a worktree from
the pool:

```sh
node tooling/landing/pool.ts take --issue <N> [--slug <words>]   # a free tree at the newest main, on issue N's branch
node tooling/landing/pool.ts status          # which task holds which tree
node tooling/landing/pool.ts give <branch> --discard   # drop a task: its branch, here and on GitHub, goes too
```

`take` reuses a warm tree or makes a new one while the disk can host it.

Never make a worktree of your own: the pool's trees keep their build folders
warm, and the full check counts every tree outside it as red. Landing gives
the tree back once nothing runs in it. `~/Projects/nts` is `main`, and nobody edits there. It
supplies the inputs no commit carries (`third_party/*` corpora); the native
checker is compiled into nts, and every tree shares the object store.

- `git stash` is shared by every worktree: commit work in progress instead.
- Git observations use `git --no-optional-locks`; tooling builds the arguments
  through `tooling/gate/git-arguments/main.ts`, including mutation commands, whose
  required locks still work. On 2026-11-12 pool status was found able to refresh
  another task's index during a commit. The source audit rejects new
  unprotected command positions.
- Sabotage and control experiments run only after the fix is committed:
  restoring the "before" state with `git checkout` has destroyed the fix
  itself. A control is usually a pin (`tooling/conformance/pin.ts`), not a tree.
- **Stop your own work by its systemd unit, never by a list of PIDs.** Start
  every long run in a named unit (`systemd-run --user --unit=<name> --collect`)
  and stop it with `systemctl --user stop <name>`: the cgroup holds exactly its
  processes, and `--collect` unloads it when it ends, failed or not (its log
  stays in the journal), where a failed unit would stay loaded until someone
  resets it. Never send a signal to PIDs worked out from `ps`, and never
  `pkill -f` or `pgrep -f` a pattern. On 2026-10-27 a descendant walk over
  `ps` started from PID 1, and its `kill -TERM` reached the systemd user
  manager, which ended the session and every agent, tmux pane and gate with
  it. A pattern matches other agents' processes and your own shell the same
  way.
- **A test that starts a real gate runner gives that run its own host
  observations, machine line, scheduling history and unit.** Pass
  `tooling/gate/test-memory.ts`'s `ownMemory` (`NTS_HOST_OBSERVATIONS`,
  `NTS_MEMORY_LEDGER` and `NTS_GATE_COSTS_DIR`) through `gateEnvironment`'s
  owned values. The complete `HostObservations` capability supplies disk
  bytes and inodes, memory, paging, resident charge, cgroup CPU counters,
  per-descriptor scope peak meters, machine width, load and
  a monotonic clock to the runner, its dependencies and its samplers. A
  missing observation fails by name; it never falls back to the host. Pure
  decision tests supply observations; kernel wiring controls explicitly
  select live sampling and wait for readiness. Run the runner under
  `systemd-run --user --unit=<name> --collect`, so a runner that outlives its
  test is stopped by name. Neither the machine's resources and queue nor the
  tree's measured peaks decide a fixture's result. The test-host audit
  ratchets the forms by which a test's verdict comes to depend on the
  machine: the live date (`new Date()`), a wall bound other than
  `TEST_HANG_MS`, and a `{kind:'live'}` observation. They are kept in
  `tooling/gate/test-live-debt.json`, which only shrinks; a kernel-wiring
  control opts in by name in `KERNEL_WIRING_TESTS`
  (`tooling/gate/test-host-owners.ts`).
  On 2026-11-07 an inner run waited silently for host memory inside a gate
  run, and an orphaned runner spun a core in the tmux pane's own cgroup. On
  2026-11-11 a fixture with owned memory still waited on the real disk's floor
  through oracle capture, and failed 4 of 29 landings.

## Landing

Nothing reaches `main` except through the landing check
([`docs/workflow.md`](docs/workflow.md)). From your pool tree:

```sh
node tooling/landing/check.ts <commit> --dry-run   # the steps, the deferred ones, the estimate; runs the owed tree checks
node tooling/landing/check.ts <commit>             # queue it; run it in the background
node tooling/landing/check.ts rerun <id> --step <name>   # run one step of a refused landing again, in your tree
```

One service, `nts-landing-check`, checks the waiting changes together, up to
four, against the newest `main`. `check.ts <commit> --alone` lands a change by
itself, for a large representation change. A conflict with `main` refuses it,
naming the files. Green fast-forwards and pushes `main`, deletes your branch here and on
GitHub, and resets your pool tree once nothing runs in it: a process with its
working directory or an open file there, a shell or editor included, keeps
the tree on your branch, and the pool's next upkeep resets it once nothing
does. It also closes your issue: a change from
issue N's branch that does not name the issue gets `Fixes #N` in its last
commit, so a slice that leaves the task open says `Part of #N` in its
message. Red stops at the first failing step, cancels the rest, and names
that step, the cancelled ones and the run's logs. Memory pressure retries by itself; any other unfinished run holds the
change (`check.ts retry <id>`), as does a step stopped at its time bound. A
single case past its own bound (a compile past ten CPU minutes, a compiled
call past its allowance) is a recorded `timeout`, a loud defect. Withdraw with `check.ts withdraw <id|commit>`,
never by stopping a unit. `check.ts status` lists the queue, and
`node tooling/full-check/service.ts --status` says what the full check is
doing; with `--json`, each prints the same as JSON. Documentation and
fixtures use the same queue. The full check runs the fallback census. A new gate step needs a
`LANDING` row in `owed.mjs`, and a new tooling directory a rule, so that a
change owes only what it reaches.

Modules declare the inputs they read (static imports,
`new URL(asset, import.meta.url)` and reader descriptors); shell/Python
text inference only adds checks. On
2026-11-12 a fixture's glob literal placed unknown paths and discharged their
full fallback. [The workflow](docs/workflow.md#landing-the-landing-check)
defines anchors, directory claims and the `gate-inputs` ratchet. Quoted module
text does not declare a reader. A staged fixture carries its private grants in
`fixtureInput`; a discovered module set uses `moduleMembers`, and a compiler's
explicit config uses `projectConfig`, from the shared reader-input owner.

**After landing, the full check** (`nts-full-check`) runs the core on the
newest `main` (during the sprint at most every six hours, by the cadence in
`tooling/full-check/schedule.ts`; its tooling step runs the test files its
range reaches, and every file once a day) and the wide steps on `verified` a
few times a day. A red there is
measured again at the tip and at the last green commit, then bisected to its
first red commit, which is reverted ahead of other landings; the issue that
commit names is reopened, with the red steps and their logs. Record, benchmark
and bisect against `verified`. Stop it only with
`systemctl --user stop nts-full-check`. Its gate measurements
(`nts-full-check-gate`), records runs (`nts-full-check-records-core`, `-wide`)
and nightly benchmarks (`nts-full-check-bench`) run in independent units.
They continue when the controller stops and a restarted controller adopts them.
Stop each by its own unit name, the same way as the hourly count's timer
(`nts-full-check-count.timer`). A tool that
keeps a folder in `~/.cache` adds its row to `tooling/full-check/keep.json`:
kept, with the reason, or removed at an age. Issue scratch
(`~/.cache/nts-scratch/<N>/`), pins and runs need no row of their own: the
hourly pass (`tooling/full-check/cleanup.ts`) removes each folder whole once
nothing inside it has changed for its root's days (14; hand-run gate and
full-check runs, 3), and never the scratch of an open issue. **Evidence that a
record, a page or an issue cites goes into `~/.cache/nts-scratch/keep/` when
it is cited** (a large folder as one `.tar.zst`), because everything else goes
14 days after its last change: add its row to `keep/index.tsv` there, and cite
the kept path.

**Tests and benchmarks land without records** (user, 2026-11-05 and 11-06).
Every record check lists a case that has no row yet as pending and does not
fail it, and the full check writes those rows after landing
(`tooling/records/record-pending.ts`). A better outcome passes and is
rewritten; getting worse is red. A record that exists and disagrees still
fails, so an edit that changes a recorded fixture's cases deletes that
fixture's record in the same commit, which makes it pending.

**Never cap the gate's parallelism for a landing:** no `NTS_JOBS`,
`NTS_GATE_SLOTS` or `NTS_GATE_JOBS` in its environment. The gate sizes itself
(24 slots on this machine), and its own admission guards memory. Capped at
`NTS_JOBS=4`, the same steps took 72–100 minutes where 24 slots took 26–32
(2026-10-24 to 10-27).

**The gate's environment is its own, not your shell's.** Every step of the
landing check, `pinned.sh` and the full check runs in one canonical
environment (`tooling/gate/canonical-environment.ts`): host tools passed by
name, locale, time zone and node options fixed, and a temporary directory
inside the run. The landing check refuses any verdict-policy variable your
shell sets (the caps above, floors, step selectors, `NTS_BIN`), naming it;
unset it and run again. On `pinned.sh` such a variable is allowed, but it
makes the run a recorded experiment that can never serve as landing
evidence. Standing policy, such as the accepted on-device skip and the
platforms that may stay unrun, lives in `tooling/gate/verdict-policy.ts`, so a
launcher never has to remember it.

**A page in `docs/` is a specification, not a notebook** (user, 2026-10-27).
It states the current design and contract, with no dates, history or running
log, and changes when a decision changes it. The work's state lives on its
issues; `docs/plan.md` changes when the priorities or the order of the streams
do. Numbers are not copied into pages: they live in
`results/`, written by tools. Observations, measurements, investigations and
long notes go to `docs/records/` (long notes in `docs/records/notebooks/`).
Committed records are Markdown plus the decision-relevant table. Raw machine
output stays in kept scratch, cited by path and SHA-256. A standalone decision
table is `.tsv` or `.csv` and at most 16 KiB; legacy non-Markdown records may only
shrink under the size ratchet. Update that ratchet only with
`node tooling/gate/records.ts . --record`, never by hand. Deleting an existing
record requires the user's approval. A new standalone table or a smaller legacy
file updates the ratchet in the same commit, so its size cannot later regrow.
A decision is written into the page it governs, in its `## Decisions` section;
its dated entry goes in `docs/records/notebooks/decisions-log.md`.

**`docs/records/` is evidence and history, never instructions** (user,
2026-11-09). Much of it describes tools, workflows and designs that have
since changed. Read a record when a page, an issue or a code comment links
it; where a record and a page disagree, the page holds. Search tools skip it
(`.ignore`): name the path to search it on purpose.

Before a lowering change is submitted, also run the five test262 records the
full check holds it to (all.sh's `test262_cases`, `test262_builtins_cases`,
`test262_rest_cases`: `conformance262.ts --under <dir> --recorded <tsv>`
against a pin). They take minutes, and they caught seventeen regressions that
fixtures, examples and blockers did not.

A change owes the pre-submission TypeScript record proof exactly when it
touches `compiler/`, `runtime/`, `tests/typescript/` or a Cargo file, regardless
of the landing selection.
For tooling-only and docs-only changes, TypeScript record steps listed under
`deferred to the full check` by `check.ts --dry-run` run after landing.

For the proof, run `typescript-c`, `typescript-llvm` and `typescript-jvm`
with their shared `typescript-oracles` prerequisite. From the clean pool tree
at the submitted commit, use the compiler path from
`node tooling/conformance/pin.ts <commit>` as `$pin`. Run the following in a
named proof unit with the gate's host capabilities.

```sh
NTS_BIN="$pin" node tooling/gate/admit.ts --key typescript-records -- \
  node tooling/gate/run.mjs typescript-oracles typescript-c typescript-llvm typescript-jvm
```

Use the `NTS_BIN` experiment only as worker proof. Submit the run directory
and pin with the commit. Before accepting the change for queueing, the task
reviewer checks that `summary.json` reports the submitted SHA, or the commit
the proof carries from (below), in `identities.commit` and zero in
`identities.dirty`. The pin's `provenance.json` must have the same `sha`,
with `clean: true`, `applied: null` and `binary_sha256` equal to the run's `identities.nts.sha256`. All four steps
must report PASS in `summary.json`, and each backend log must show zero
`CHANGED` and zero `REGRESSED`. Fix the cause of an outcome mismatch or
confirm and re-record the outcome under the records policy, then prove the
resulting commit. The full check submits its automatic record updates through
the [Records workflow](docs/workflow.md#records).

**Proofs carry across unchanged inputs** (owner, 2026-12-29). A proof run at
an earlier commit A of the same task stands for the submitted commit B when
`git diff --name-only A B` lists none of that proof's inputs. The diff
compares the two trees, so a rebase onto a newer `main` brings main's changes
into it. An empty diff, such as a reworded commit message, carries every
proof: never rerun one for a reword. The inputs:

- The TypeScript records, the five test262 records, hir-compare, native or
  instance counts and `inner.ts` read every path except `docs/` and the
  Markdown files at the root. That is the compiler, the runtime, every Rust
  crate and Cargo file, `tests/`, `benchmarks/`, `results/`, `third_party/`,
  `build/`, the toolchain pins and root configuration, and their drivers'
  modules all over `tooling/`. The test is
  `git diff --name-only A B -- . ':(exclude)docs' ':(exclude,glob)*.md'`
  printing nothing.
- By their drivers' declared reads, the TypeScript and test262 records may
  also exclude the crates' own test directories, `tests/memory`,
  `tests/outcomes`, `tests/refusals` (which owe their own focused run) and
  the native-count records: add `':(exclude,glob)compiler/*/tests/**'
  ':(exclude,glob)compiler/codegen/*/tests/**' ':(exclude,glob)runtime/*/tests/**'
  ':(exclude)tests/memory' ':(exclude)tests/outcomes' ':(exclude)tests/refusals'
  ':(exclude,glob)tooling/records/native-count*'` to that test; native or
  instance counts may add all but the last.
- Counts by group also read `docs/foundations/`, where each group's rows are
  declared: for them `git diff --name-only A B -- docs/foundations` prints
  nothing too.
- The `third_party/` corpora that no commit carries (test262, the
  TypeScript suite) are inputs too: a proof carries only while
  `~/Projects/nts` supplies the same checkouts it ran against.

The worker names each carried proof in its report with the run, A and the
diff's output, and the reviewer checks them. A carried run and pin keep
their own identities (`sha` A, `clean: true`): the checks above read A where
they read the submitted SHA.

**A tooling-only or docs-only change proves with its focused tests**, without
`inner.ts` (owner, 2026-12-29). Tooling-only means every path is tooling
TypeScript, a tooling script or docs; Rust under `tooling/` (any Cargo
package's directory) is not. Its landing runs the tree checks and the tooling
test files its folders own or its imports reach (every one for gate or landing
code; [the table](docs/workflow.md#landing-the-landing-check)), less the slow
list in `tooling/gate/tooling-slow.json`, which only the full check runs. Neither form ever moves to the full check, so
the landing check is where they run: a worker does not owe
`node tooling/landing/check.ts <commit> --dry-run` or `--owed-tests` before
submitting, and a reviewer does not ask for them. Both stay as tools, run in
your clean pool tree at the commit: the dry run prints the selection and its
estimate and names every red tree check, and `--owed-tests` runs the
landing's tooling step, which helps after a refused landing.

Before a change to `compiler/`, `runtime/`, `tests/`, a Cargo file or a Rust
crate lands, run `node tooling/gate/inner.ts --no-agree`. It uses the gate's
formatting and Clippy commands, builds a fresh compiler, seals the oracle
capability and runs the gate's own `tests` step over the Rust test targets the
landing's reach selection owes for your work, committed or not: the landing's
targets, from the same selection, never a list of its own. On 2026-12-05 two
landings went red in `tooling/cli`'s harness, which reach owes for a core or
runtime change and the touched crates did not include. Reach includes the
backend crates (`nts-codegen-{c,llvm,jvm}`) for every change that can alter
them: a core change that passes core's tests has broken a backend's more than
once. A selection that fails runs every target, never fewer. The step sets
`NTS_CHECKERS=1` to bound each test process's checker pool and memory, runs
every selected binary past a failing one, and gives each its own scratch. It
also runs `clang-format --style=file --dry-run -Werror` on edited `runtime/c`
files. Frontend tests always run: an in-process capture failure is a
failure, never a missing executable to skip. Without `--no-fail-fast` cargo stops at the first failing test binary and silently
skips the rest. Every Rust test build uses `tooling/gate/test-profile.ts`: it owns
the incremental `nts-dev` profile with no debug info, and checks Cargo's emitted
artifact paths. The source audit rejects direct test builds elsewhere. On
2026-11-11 the frontend check built a second debug artifact set, and test
routes with different incremental settings kept duplicate artifacts.
The invocation owner refuses an unprepared inner test run before Cargo starts;
on 2026-11-12 its formerly documented direct command failed differential tests
without the sealed oracle and fresh compiler that `inner.ts` prepares.
[`docs/workflow.md`](docs/workflow.md) gives the route details. After committing, read `git show --name-status HEAD`: a new
file left untracked is a commit nobody can build.

Without `--no-agree`, `inner.ts` also runs agree on the backends built today (C, LLVM and the JVM)
against main's pinned compiler, building the tests in the incremental
`nts-dev` profile: the workspace's tests built cold in 6 minutes and ran in 8
on 2026-10-22, where the release build took about 40 beside a gate. Every route builds Rust tests in `nts-dev`, including the gate. The inner
loop and landing check also build the compiler they drive in `nts-dev`; the
full gate drives `target/release/nts`, and compiler pins and benchmarks stay
in `release`.

**Every tooling module is checked strictly by the gate.** `tooling/tsconfig.json`
owns all tooling TypeScript and the remaining `.mjs` modules with `checkJs`.
New modules have zero diagnostics; existing per-module counts may only fall.
The landing regenerates the tooling diagnostic inventory. The dry run checks
its ratchet without updating the checkout. The full check records the full-gate
inventory from its core census.
Never edit counts by hand or suppress module checking. On 2026-11-11, most
tooling modules had no strict gate route while a base config's default glob
made them appear covered, and unchecked code accumulated thousands of diagnostics.

## Fixtures

The corpora are the specification: `tests/programs/` (compiled and compared with
node), `tests/refusals/` (must refuse, with the `// expect:`
message), `tests/outcomes/` (a recorded wrong answer or crash,
then a guard once fixed), `tests/memory/`.

- A defect is reported as a fixture with a **control** that differs from it in
  one thing and agrees with node, so the fixture shows what breaks it.
- Many `tests/programs/` entries are a specific test's input: check before editing or
  reusing one.
- A new blocker or outcome whose refused function runs at module scope cuts
  that statement; register the cut in `tooling/conformance/integrity.known` in
  the same commit.
- Run a new fixture against the previous compiler too: if it passes on both, it
  does not test the fix.
- A new `tests/programs/` or `benchmarks/cases/` fixture lands without its
  node oracle count: the checks list it as pending, and
  `NTS_BIN=<main's pin> node tooling/records/record-pending.ts` writes the
  count after landing, one fixture at a time. One whose generated cases
  change deletes its count in the same commit. A change to a function body
  with the same cases keeps its count, since every run still checks that all
  cases arrive.

**Rust integration cases join their crate's declared harness.** Cargo's automatic
test discovery is disabled: add a named `#[path]` module to `tests/integration.rs`,
or to one of core's `tests/integration_<topic>.rs` harnesses, by the behavior
the case checks. Keep the case at its existing path. `tooling/gate/test-layout.ts` checks ownership and rejects an omitted case,
a duplicate or a new per-file target. Its compiled inventory comparison proves
layout changes retain every test and its multiplicity. On 2026-11-11, hundreds
of per-file binaries repeatedly linked the whole compiler; one giant core
harness instead made a single-test edit expensive, so core uses topic harnesses.
Cases in a harness share a process: keep mutable state private to each test.
Paths and resource names use `compiler/test-support/scratch.rs`; a returned path
or snapshot owns its scratch for as long as the value lives. A test that runs
its own binary uses `compiler/test-support/self_test.rs` with its full module
path: the owner requires exactly one passing test. `test-layout.ts` rejects
process-keyed test resources and direct filtered self-spawns. On 2026-11-12,
merged cases shared a PID-keyed D8 directory, and a bare self-spawn filter
silently ran zero tests after its test gained a module prefix.

Tooling test repositories stage executable modules with
`tooling/gate/module-closure-fixture.ts`'s `copyModuleClosure`, then apply their
private mutations. Declare command entries and use the production owner's input
list for protected recipe assets; never maintain a second dependency list in a
fixture. The host audit checks raw copies and shared helpers. On 2026-11-12,
new imports were omitted by fixture lists in #704 and #742 and refused landings.
An oracle test's supplied canonical environment is already sealed with
`sealOracleRun`; an unsealed context changes run-holder reuse and is refused.

## Compiler contracts

- A change to the semantic schema (a field added, removed or retyped in
  `compiler/semantic-schema/src/schema.rs`) bumps `SCHEMA_VERSION` in the same
  commit, to the next number even if another task bumped it today.
- A new C runtime helper owes a row in four tables in four crates, each checked
  by a test in *its* crate: follow the checklist at the top of the helper block in
  `runtime/c/nts_runtime.h`. A forgotten row reds a change that never calls the
  helper.
- A new `OpKind` reaches every `_ =>` match over ops; audit them before the
  first probe.
- Refusals live in two lists: lowering's `program.uncompiled` and each backend's
  own.
- `nts emit-c` and `nts check` print refusals on stderr and exit 0 while
  compiling what they can. Read stderr.
- `nts hir` shows raw lowering; `nts hir --prepared --backend <b>` is what a
  backend sees.
- The native producer captures every request; it has no persistent snapshot
  cache. Any reuse must validate all recorded host observations through the
  adapter, including failed lookups and directory reads: the deleted cache
  silently kept a missing sibling module missing after the file appeared.

## The machine

- The shell is zsh: an unquoted `$var` does not word-split. `cp`, `mv`, `rm` and
  `ls` are aliased (`cp -i` hangs a script): use `command cp`. `grep` is ugrep:
  use `awk` where a miss would matter.
- `/tmp` is a 16 GB tmpfs with a per-user quota, and it runs out of inodes
  before bytes; a full one makes writes fail silently. Use `~/.cache/...` for
  build output, logs and `TMPDIR`.
- One cargo target per worktree: two trees sharing one reuse each other's
  compiled crates and run the wrong code. A target is 15–40 GB; delete its
  `debug/incremental` after a test run and check `df -h /` before starting one.
  Keep only the profiles your workflow builds (tests run in `nts-dev`), and
  delete one you no longer build whole: on 2026-10-29 a forgotten 77 GB
  `target/debug` held every landing on the disk floor.
- A native snapshot of a large program can take gigabytes: cap parallel frontends,
  and check `journalctl -k` for OOM kills before blaming a crash.
- **Heavy work starts through the machine's one line**
  (`tooling/gate/live-admission.ts`). Every job waits there by rank: the
  landing check first, then the full check's culprit-search probes and core
  runs advancing stale `verified`, then agents' work, then the full check's
  other runs; arrival orders a rank. A job starts when the room left covers
  one start floor; memory pressure holds no start. That room is available memory,
  less the growth still to come of the jobs of its rank or higher, a
  landing's included, that started in the last three minutes (`YOUNG_MS`);
  a landing's gate step leaves out its own run, and every other rank's
  counts its own;
  an older job's growth shows in available memory, and a machine that runs
  short evicts one instead (below). The start is decided again under the
  line's lock and registered before the job leaves the line, so two heavy
  starts never pass on one reading. Nothing is reserved or held, for a
  landing either: a landing's steps follow the same rule, and what protects
  a landing is its first place in the line, the eviction watch, which never
  stops a landing's job, and the kernel (its slice's MemoryLow and the OOM
  order). A young job's growth still to come is its key's measured peak,
  from its tree's scheduling history
  (`tooling/gate/step-scheduling.ts`), less what it holds now. A key its tree
  never measured takes the largest peak any history on the machine has
  measured for it, and a key no history on the machine has measured counts a
  quarter of what it holds. Run a heavy command of your own
  (a cargo build or test, a census) through `node tooling/gate/admit.ts --key
  <name> -- <command>`. It waits its turn, runs the command in a slice of its
  own, and adds the command's peak to the key's history. `node
  tooling/gate/admit.ts --status` shows the line, the started jobs, what each
  holds and is expected to take, the last day's OOM retries, and who holds
  the machine's memory. A command the machine's OOM killer takes with no
  memory limit reached is an infrastructure failure: admit.ts records it,
  waits its turn again and runs it once more. A second such kill, or a kill
  at its own `--memory-max`, ends with the command's status. **A short
  machine evicts an agent's job:** when available memory stays below 3 GiB
  for 3 s, pressure reaches the line's bound while available memory is
  below the 4 GiB start floor (pressure alone never evicts), or a landing's
  step first in line has waited 30 s for room while available memory is
  below that floor (not for its own young run's growth), the
  eviction watch
  (`tooling/gate/eviction.ts`, run by whichever admit.ts holds its lock)
  kills the newest admit.ts job of the full check's rank, else of an
  agent's, by its job slice's unit name (its scope and every unit its
  command started beside it), one at a time, and the next 5 s later if the
  machine is still short. Its admit.ts records it
  as `evicted`, not a failure, and runs it again in its first place, by the
  same rule as every job; after two evictions it is not evicted again until
  it ends. A landing's work, a measurement under the CPU
  lock, a nested job and a gate or full-check run are never evicted. The
  line's log gives every admit.ts run's time (`job-run`). A job started
  inside another (`NTS_MACHINE_JOB` set: a gate step's tools, an admit.ts
  command) starts at once, with no ticket, after the line verifies the live
  parent measures it, and adds nothing to the parent's growth: the parent's
  key peak was measured with its children inside it. A gate step is bounded only
  against runaways: at twice its measured peak, or half the machine when never
  measured. If the machine itself runs out, the kernel kills the full check's
  ordinary work first, then agents' (admit.ts ranks yours), then a culprit
  search's or stale-verified core's, and a landing's last. Only the landing
  service writes the rank slices' kernel protection. Still `nice -n 19` and
  one heavy job of yours at a time.
  A scoped `admitJob` owner calls `release()` and awaits `closed` before
  removing anything its sampler or reporter can use; process-lifetime jobs
  drain at `beforeExit`. On 2026-11-12 a sampler diagnostic appended a landing
  fixture's build.log after the fixture had removed its directory.
  Never SIGSTOP timed work: its wall-clock timeout keeps running, so
  suspension fabricates a timeout.
  Standard proof commands use stable keys across tasks: `hir-compare` for
  the corpus prepared-HIR comparison (`node
  tooling/conformance/refusal-diff.ts` starts each project as its own job
  under it; run it directly, since a second concurrent job of a key inside a
  started job of that key is refused), `test262-records` for the five test262 records and
  `typescript-records` for the TypeScript record proof (through
  `admit.ts`), and `perf-count` for instruction counts (through
  `with-lock.sh`). Put the issue and experiment in `--what` or the log name,
  never in these keys. The controller
  gives a core run the existing `culprit-search` rank only when it would
  advance `verified` and the oldest first-parent change it has not verified
  has been unverified on main for longer than the cadence's
  `staleVerifiedMs` (six hours during the sprint; since its landing).
  Landing results supply that time; a missing landing record is named and
  keeps full-check rank. It chooses anew per run;
  records, wide runs and benchmarks keep the full-check rank. The bound's
  measured basis is in the workflow page.
- **CPUs 4–5 (hyperthread siblings of one physical P-core) are reserved for
  measurement.** Every process an agent starts excludes both, monitors and
  samplers as much as gates and heavy jobs: `taskset -c 0-3,6-31` inside the
  command (or a narrower set, such as E-cores `16-31`). The system and user
  systemd managers default to the same set (`CPUAffinity=0-3 6-31` in
  `/etc/systemd/{system,user}.conf.d/30-nts-measure-cpus.conf`; `daemon-reload`
  applies a change, `daemon-reexec` does not), so a unit inherits it. That
  does not cover a process started before the managers took it, or one that
  widens its own mask, and one light monitor on CPU 5 is enough to make
  `with-lock.sh` time out. `pinned.sh` applies the exclusion without
  widening its inherited affinity, and the landing and full checks run in
  units that inherit the managers' default. A user scope
  with `AllowedCPUs` enforces a kernel ceiling when cpuset is delegated and a
  widening probe proves it. Otherwise the log says `best-effort`: a library
  such as Mesa can widen a taskset mask. Never change an in-flight gate's mask.
- **Runs that crash programs on purpose disable core dumps:** `ulimit -c 0`, or
  `LimitCORE=0` for a unit. On 2026-10-27 the gate's deliberate crashes made
  2,669 dumps in an hour (4 GB). systemd-coredump, which no mask excludes, ran
  at 40% on CPU 5, so measurement could not start.
- For a before-and-after comparison of benchmark rows, count first:
  `nts-bench --count [case ...]` (or `--count --group <name>`) prints each
  row's instruction counts per column on any CPU outside 4–5, with no
  measurement lock, so agents count in parallel. A count is enough evidence when the change is in code
  generation or front-end work and the count moves past that column's observed
  band in the header. The bands come from a tool-written cohort in results;
  JIT repeat spread is reported without deciding a landing's verdict. A timed row under the lock is needed when the claim is about
  wall time itself — scheduling, layout, cache or branch effects a count
  cannot see, or a benchmark row's standing against the bar.
- Benchmark on CPU 4 with sibling 5 idle, from a worktree pinned to a
  commit, under
  `tooling/gate/with-lock.sh --wait --key bench-session target/release/nts-bench
  --sitting ~/.cache/nts-scratch/<N>/sittings/<id>/`. An agent's evidence
  sitting writes sealed JSON and `full.md` to fresh scratch, commits nothing,
  and cannot be published; cite its path and SHA-256 in the record. Never
  publish an agent sitting and drop its results commit. The nightly command
  omits `--sitting` and publishes official records;
  an instruction count of any other command (a compile, a probe), which
  states no noise band of its own, uses its stable key:
  `tooling/gate/with-lock.sh --wait --key perf-count taskset -c 4 <command>`.
  The wrapper takes the CPU lock and the session's memory together under
  its key; waiting for either, including quiet CPUs, holds neither. Tickets
  retain arrival order within the line's ranks. Start the wrapper directly.
  What the command starts runs inside its job; without a key it refuses. It waits
  only for CPUs 4–5 to be quiet and sets `NTS_BENCH_CPUS=4`; a command other
  than `nts-bench` needs its own `taskset -c 4`.
  Compare ratios within one run, never absolute times across runs.
  `nts-bench` links the compiler crates directly: run a plain
  `cargo build --release` (no `-p`) before measuring a compiler change.
- A gate or bench run drives `target/release/nts` unless told otherwise: pass
  `NTS_BIN` for any other build (on `pinned.sh` that marks the run an
  experiment, above).
- Never edit a gate script (`all.sh` and its helpers) while a run of it is
  executing from that tree: the shell reads a running script incrementally.
- System packages come from `paru`.
