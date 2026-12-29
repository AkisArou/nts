# Working on nts

Rules for every contributor, human or agent. Each is here because breaking it
cost real time. The page a rule links holds the detail and the mechanism;
[`docs/contributing/lessons/`](docs/contributing/lessons) holds what working on
nts has taught beyond these: read the topic before working in it.

nts compiles TypeScript ahead of time to native code, the JVM, WebAssembly and
Node addons. The README says what it is for; [`docs/architecture.md`](docs/architecture.md)
says how it works, and [`docs/README.md`](docs/README.md) indexes the rest.

This file stays under 32 KiB, which the `records` step checks: by default Codex
reads no further. Put a rule here and its detail on the page it links.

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

- **Never make a worktree of your own:** the pool's trees keep their build
  folders warm, and the full check counts every tree outside it as red.
  Landing gives the tree back once nothing runs in it.
- `~/Projects/nts` is `main`, and nobody edits there. It supplies the inputs no
  commit carries (`third_party/*` corpora). The native checker is compiled into
  nts, and every tree shares the object store.
- `git stash` is shared by every worktree: commit work in progress instead.
- Git observations use `git --no-optional-locks`. Tooling builds every git
  command, mutations included, through `tooling/gate/git-arguments/main.ts`; the
  source audit rejects a new unprotected one.
- Sabotage and control experiments run only after the fix is committed:
  restoring the "before" state with `git checkout` has destroyed the fix
  itself. A control is usually a pin (`tooling/conformance/pin.ts`), not a tree.

## The machine

Every agent, gate and measurement shares this machine. These rules keep one
job from stopping the others; [the workflow](docs/workflow.md#the-machine) has
the mechanisms.

**Stop your own work by its systemd unit, never by a list of PIDs.** Start
every long run in a named unit (`systemd-run --user --unit=<name> --collect`)
and stop it with `systemctl --user stop <name>`: the cgroup holds exactly its
processes, and `--collect` unloads it when it ends, failed or not (its log
stays in the journal). Never send a signal to PIDs worked out from `ps`, and
never `pkill -f` or `pgrep -f` a pattern, which matches other agents' processes
and your own shell. One `kill` over a `ps` walk ended the whole session, with
every agent and gate in it.

**CPUs 4–5 (hyperthread siblings of one physical P-core) are reserved for
measurement.** Every process an agent starts excludes both, monitors and
samplers as much as gates and heavy jobs: `taskset -c 0-3,6-31` inside the
command, or a narrower set such as E-cores `16-31`. Units inherit the
exclusion; a process that widens its own mask does not keep it, and one light
monitor on CPU 5 is enough to make `with-lock.sh` time out. Never change an
in-flight gate's mask
([masks, scopes and the managers' default](docs/workflow.md#the-measurement-cpus)).

**Heavy work starts through the machine's one line.** Run a heavy command of
your own (a cargo build or test, a census) through
`node tooling/gate/admit.ts --key <name> -- <command>`, one heavy job of yours
at a time.

- It waits its turn by rank, starts when memory allows, and records the
  command's peak for its key. `node tooling/gate/admit.ts --status` shows the
  line, the started jobs and who holds the machine's memory.
- When the machine runs short, the newest `admit.ts` job is stopped, the full
  check's before an agent's, and started again in its first place. That is
  `evicted`, not a failure. A kill by the
  machine's OOM killer is an infrastructure failure, and the command runs once
  more; a second such kill, or one at the job's own `--memory-max`, ends with
  the command's status.
- It also waits, before the line, while a disk it writes is below its floor: name one it cannot see with `--writes <folder>`.
- A job started inside another starts at once, but a second concurrent job of a
  key inside a started job of that key is refused.
- Standard proofs use the same keys in every task: `hir-compare` for the
  prepared-HIR comparison (run `node tooling/conformance/refusal-diff.ts`
  directly: it starts each project as its own job), `test262-records`,
  `typescript-records` and, through `with-lock.sh`, `perf-count`. Put the issue
  and the experiment in `--what` or the log name, never in these keys.
- A tool that owns an `admitJob` calls `release()` and awaits `closed` before
  it removes anything the job's sampler or reporter can use.
- Never SIGSTOP timed work: its wall-clock timeout keeps running, so
  suspension fabricates a timeout.

**Disk and memory.**

- `/tmp` is a 16 GB tmpfs with a per-user quota, and it runs out of inodes
  before bytes; a full one makes writes fail silently. Use `~/.cache/...` for
  build output, logs and `TMPDIR`; an issue's scratch is
  `~/.cache/nts-scratch/<N>/`.
- **Compiled output goes into `~/.cache/nts-scratch/<N>/build/`:** programs,
  objects and emitted code that a build makes again. Once the issue is closed
  it goes 24 hours after its last change. Name the shared pin
  (`tooling/conformance/pin.ts`), don't copy a compiler.
- **Cited evidence goes into `~/.cache/nts-scratch/keep/` when a record, a page
  or an issue cites it** (a large folder as one `.tar.zst`): add its row to
  `keep/index.tsv` there, and cite the kept path. Everything else goes 14 days
  after its last change (hand-run gate and full-check runs, 3), except the
  scratch of an open issue. A tool that keeps a folder in `~/.cache` adds its
  row to `tooling/full-check/keep.json`: kept, with the reason, or removed at an
  age ([cleanup by age](docs/workflow.md#the-machine)).
- One cargo target per worktree: two trees sharing one reuse each other's
  compiled crates and run the wrong code. A target is 15–40 GB: check `df -h /`
  before starting one. Keep only the profiles your workflow builds (tests run in
  `nts-dev`), and delete one you no longer build whole.
- Check `journalctl -k` for OOM kills before blaming a crash.
- **Runs that crash programs on purpose disable core dumps:** `ulimit -c 0`, or
  `LimitCORE=0` for a unit. systemd-coredump, which no mask excludes, runs on
  the measurement CPUs.

**Measuring.** [Benchmarks](docs/workflow.md#benchmarks) has the method.

- For a before-and-after comparison of benchmark rows, count first:
  `nts-bench --count [case ...]` (or `--count --group <name>`) prints each
  row's instruction counts on any CPU outside 4–5, with no lock, so agents
  count in parallel. A count is enough evidence when the change is in code
  generation or front-end work and the count moves past that column's observed
  band in the header. A timed row under the lock is needed when the claim is
  about wall time itself: scheduling, layout, cache or branch effects, or a
  row's standing against the bar.
- Benchmark on CPU 4 with sibling 5 idle, from a worktree pinned to a commit:
  `tooling/gate/with-lock.sh --wait --key bench-session target/release/nts-bench
  --sitting ~/.cache/nts-scratch/<N>/sittings/<id>/`. The folder is fresh; cite
  its path and SHA-256 in the record. Never publish an agent's sitting and drop
  its results commit: only the nightly run omits `--sitting`.
- Count any other command (a compile, a probe) with
  `tooling/gate/with-lock.sh --wait --key perf-count taskset -c 4 <command>`.
  Start the wrapper directly: it takes the CPU lock and the job's memory
  together, refuses without a key, and sets `NTS_BENCH_CPUS=4`. A command other
  than `nts-bench` needs its own `taskset -c 4`.
- Compare ratios within one run, never absolute times across runs.
- `nts-bench` links the compiler crates directly: run a plain
  `cargo build --release` (no `-p`) before measuring a compiler change.
- A gate or bench run drives `target/release/nts` unless told otherwise: pass
  `NTS_BIN` for any other build.

**Tools.**

- Never edit a gate script (`all.sh` and its helpers) while a run of it is
  executing from that tree: the shell reads a running script incrementally.
- The shell is zsh: an unquoted `$var` does not word-split. `cp`, `mv`, `rm` and
  `ls` are aliased (`cp -i` hangs a script): use `command cp`. `grep` is ugrep:
  use `awk` where a miss would matter.
- System packages come from `paru`.

## Landing

Nothing reaches `main` except through the landing check
([`docs/workflow.md`](docs/workflow.md#landing-the-landing-check)). From your
pool tree:

```sh
node tooling/landing/check.ts <commit> --dry-run   # the steps, the deferred ones, the estimate; runs nothing
node tooling/landing/check.ts <commit>             # queue it; run it in the background
node tooling/landing/check.ts rerun <id> --step <name>   # run one step of a refused landing again, in your tree
```

- One service, `nts-landing-check`, checks up to four waiting changes together
  against the newest `main`; documentation and fixtures use the same queue.
  `check.ts <commit> --alone` lands a change by itself, for a large
  representation change. A conflict with `main` refuses it, naming the files.
- Green fast-forwards and pushes `main`, deletes your branch here and on
  GitHub, closes your issue and resets your pool tree. A process with its
  working directory or an open file in the tree, a shell or editor included,
  keeps the tree on your branch until it goes.
- A change from issue N's branch that does not name the issue gets `Fixes #N`
  in its last commit, so a slice that leaves the task open says `Part of #N` in
  its message.
- Red stops at the first failing step and names it, the cancelled steps and the
  logs. Memory pressure retries by itself; any other unfinished run, or a step
  stopped at its time bound, holds the change (`check.ts retry <id>`). A single
  case past its own bound is a recorded `timeout`, a loud defect.
- Withdraw with `check.ts withdraw <id|commit>`, never by stopping a unit.
- `check.ts status` lists the queue, and
  `node tooling/full-check/service.ts --status` says what the full check is
  doing; `--json` prints the same as JSON.
- One table maps folders to steps (`tooling/gate/change-steps.ts`). A new gate
  step runs only after landing until a row there names it, and a path no row
  matches runs everything.
- After committing, read `git show --name-status HEAD`: a new file left
  untracked is a commit nobody can build.

**Never cap the gate's parallelism for a landing:** no `NTS_JOBS`,
`NTS_GATE_SLOTS` or `NTS_GATE_JOBS` in its environment. The gate sizes itself
and its own admission guards memory; capped at 4 jobs, the same steps took
three times as long.

**The gate's environment is its own, not your shell's**
([canonical environment](docs/workflow.md#the-gates-environment)). The landing
check refuses any verdict-policy variable your shell sets (the caps above,
floors, step selectors, `NTS_BIN`), naming it: unset it and run again. On
`pinned.sh` such a variable is allowed, but the run is then an experiment that
can never serve as landing evidence. Standing policy, such as the platforms
that may stay unrun, lives in `tooling/gate/verdict-policy.ts`.

### After landing: the full check

[The full check](docs/workflow.md#after-landing-the-full-check)
(`nts-full-check`) runs the core on the newest `main` and the wide steps on
`verified`, the newest commit whose core is green. It bisects a red to its first
red commit, reverts that ahead of other landings, and reopens the issue the
commit names, with the red steps and their logs.

- Record, benchmark and bisect against `verified`.
- Stop it only with `systemctl --user stop nts-full-check`. Its gate
  measurements (`nts-full-check-gate`), records runs
  (`nts-full-check-records-core`, `-wide`), nightly benchmarks
  (`nts-full-check-bench`), hourly count (`nts-full-check-count.timer`) and
  upkeep (`nts-full-check-upkeep`) are units of their own, which outlive the
  controller: stop each by its own name.

**Tests and benchmarks land without records** (user, 2026-11-05 and 11-06).
Every record check lists a case that has no row yet as pending and does not
fail it, and the full check writes those rows after landing
(`tooling/records/record-pending.ts`). A better outcome passes and is
rewritten; getting worse is red. A record that exists and disagrees still
fails, so an edit that changes a recorded fixture's cases deletes that
fixture's record in the same commit, which makes it pending.

### What to prove before you submit

[Proofs before submission](docs/workflow.md#proofs-before-submission) has the
commands' details and what the reviewer checks.

| A change to | Proves with |
|---|---|
| `compiler/`, `runtime/`, `tests/`, a Cargo file or a Rust crate | `node tooling/gate/inner.ts --no-agree` |
| `compiler/`, `runtime/`, `tests/typescript/` or a Cargo file | also the TypeScript record proof below, whatever steps the landing selects |
| lowering | also the five test262 records (`language`, `builtins`, `annexb`, `staging`, `harness`): `tooling/census/conformance262.ts --under <dir> --recorded <tsv>` against a pin. They catch regressions that fixtures, examples and blockers do not |
| only tooling TypeScript, tooling scripts or docs | its focused tests, without `inner.ts`. Rust under `tooling/` (any Cargo package's directory) is not tooling-only |

- A Markdown file under `compiler/`, `runtime/` or `tests/` owes no records
  proof: nothing compiles or reads it.
- The landing runs the tree checks and the tooling tests itself: a worker does
  not owe a dry run, and a reviewer does not ask for one. For tooling-only and
  docs-only changes, the TypeScript record steps run after landing.
- `inner.ts` builds a fresh compiler, seals the oracles and runs the gate's
  formatting, Clippy and `tests` step over every Rust test target: a core
  change that passes core's tests has broken a backend's more than once.
  Without `--no-agree` it also runs agree on C, LLVM and the JVM against main's
  pinned compiler.
- Frontend tests always run: an in-process capture failure is a failure, never
  a missing executable to skip.
- Every Rust test build goes through `tooling/gate/test-profile.ts` (`nts-dev`,
  incremental, `--no-fail-fast`); the source audit rejects a direct one. The
  full gate, compiler pins and benchmarks use `release`.

**The TypeScript record proof.** From the clean pool tree at the submitted
commit, with `$pin` the compiler path `node tooling/conformance/pin.ts <commit>`
prints, run in a named unit with the gate's host capabilities:

```sh
NTS_BIN="$pin" node tooling/gate/admit.ts --key typescript-records -- \
  node tooling/gate/run.mjs typescript-oracles typescript-c typescript-llvm typescript-jvm
```

Submit the run directory and the pin with the commit. All four steps must
report PASS, with zero `CHANGED` and zero `REGRESSED` in each backend log. Fix
the cause of an outcome mismatch, or confirm and re-record the outcome under the
records policy, then prove the resulting commit.

**Proofs carry across unchanged inputs** (owner, 2026-12-29). A proof run at
an earlier commit A of the same task stands for the submitted commit B when
`git diff --name-only A B` lists none of that proof's inputs. For every proof
that runs the compiler, the test is that

```sh
git diff --name-only A B -- . ':(exclude)docs' ':(exclude,glob)*.md'
```

prints nothing, and that `~/Projects/nts` still supplies the same `third_party/`
checkouts. Some proofs may exclude more paths, and counts by group also read
`docs/foundations/`: [the lists](docs/workflow.md#proofs-before-submission).
The diff compares the two trees, so a rebase onto a newer `main` brings main's
changes into it. An empty diff, such as a reworded commit message, carries
every proof: never rerun one for a reword. Name each carried proof in your
report with its run, A and the diff's output; the reviewer checks them.

### Documentation and records

**A page in `docs/` is a specification, not a notebook** (user, 2026-10-27).
It states the current design and contract, with no dates, history or running
log, and changes when a decision changes it. The work's state lives on its
issues; `docs/plan.md` changes when the priorities or the order of the streams
do. Numbers are not copied into pages: they live in `results/`, written by
tools. A decision is written into the page it governs, in its `## Decisions`
section; its dated entry goes in `docs/records/notebooks/decisions-log.md`.

Observations, measurements, investigations and long notes go to `docs/records/`
(long notes in `docs/records/notebooks/`), as Markdown plus the decision-relevant
table: a standalone one is `.tsv` or `.csv`, at most 16 KiB. Raw machine output
stays in kept scratch, cited by path and SHA-256. A new table, or a legacy
non-Markdown record that shrank, updates the size ratchet in the same commit
with `node tooling/gate/records.ts . --record`, never by hand. Deleting an
existing record requires the user's approval.

**`docs/records/` is evidence and history, never instructions** (user,
2026-11-09). Much of it describes tools, workflows and designs that have
since changed. Read a record when a page, an issue or a code comment links
it; where a record and a page disagree, the page holds. Search tools skip it
(`.ignore`): name the path to search it on purpose.

### Tooling and its tests

- **Every tooling module is checked strictly by the gate**, through
  `tooling/tsconfig.json`. New modules have zero diagnostics; existing
  per-module counts may only fall. The landing regenerates the inventory: never
  edit counts by hand or suppress module checking.
- **A staged fixture needs every file its modules read.** Static imports,
  `new URL(asset, import.meta.url)` and the descriptors in
  `tooling/gate/reader-inputs/main.ts` declare them; quoted module text declares
  nothing. Stage with `tooling/gate/module-closure-fixture.ts`'s
  `copyModuleClosure`, then apply the private mutations. Declare command
  entries, and use the production owner's input list for protected recipe
  assets, never a second list in the fixture.
- **A test that starts a real gate runner gives that run its own host
  observations, machine line, scheduling history and unit:** pass
  `tooling/gate/test-memory.ts`'s `ownMemory` through `gateEnvironment`'s owned
  values, and run it under `systemd-run --user --unit=<name> --collect`.
  Neither the machine's resources and queue nor the tree's measured peaks
  decide a fixture's result
  ([run-owned observations](docs/workflow.md#the-machine)).
- **A test's verdict never depends on the machine:** no live date
  (`new Date()`), no wall bound other than `TEST_HANG_MS`, no `{kind:'live'}`
  observation. The debt in `tooling/gate/test-live-debt.json` only shrinks; a
  kernel-wiring control opts in by name in `KERNEL_WIRING_TESTS`
  (`tooling/gate/test-host-owners.ts`).
- An oracle test's supplied canonical environment is already sealed with
  `sealOracleRun`; an unsealed context changes run-holder reuse and is refused.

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

**Rust integration cases join their crate's declared harness**
([Rust test builds](docs/workflow.md#rust-test-builds)). Cargo's automatic test
discovery is disabled: keep the case at its existing path and add a named
`#[path]` module to `tests/integration.rs`, or to one of core's
`tests/integration_<topic>.rs` harnesses, by the behavior the case checks. Cases
in a harness share a process:

- Keep mutable state private to each test.
- Paths and resource names use `compiler/test-support/scratch.rs`; a returned
  path or snapshot owns its scratch for as long as the value lives.
- A test that runs its own binary uses `compiler/test-support/self_test.rs`
  with its full module path, which requires exactly one passing test.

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
