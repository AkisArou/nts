# How we work

nts has no users yet, so the speed at which a change reaches `main` matters
more than proving every commit perfect before it lands. This page is the
workflow: how work is cut into tasks, how agents are run, what a change must
pass to land, what is checked after it lands, and how the machine is kept
clean. The bar for the code itself does not change: fix the cause, no
workarounds, every fix with a test, and a refusal is always better than a
wrong answer.

[`AGENTS.md`](../AGENTS.md) holds the short list of rules every agent
follows; this page is the why and the whole picture.

## The loop

1. A **task** is written: one change that can land within a day.
2. An **agent** takes it, works in a worktree from the pool starting at the
   newest `main`, and adds the tests that show the change.
3. The **landing check** runs: only the checks the change can affect, in ten
   minutes or less. Green: `main` moves to the change at once and is pushed.
4. The **full check** runs continuously on the newest `main`, after landing.
   Green: that commit is marked `verified`. Red: the commit that broke it is
   found and reverted automatically, and its task's issue is reopened.
5. The agent ends when its task lands, and its worktree goes back to the
   pool.

## Tasks

- **One task, one change, landed within a day.** A task names its goal, the
  paths it may touch, what "done" looks like, and the tests it adds. Work
  that takes longer is cut into slices of the final design, each of which
  lands on its own; a slice is never a temporary step that a later slice
  undoes.
- **A design first, when there is a design to make.** A short note says
  what will be built and why; the user or the coordinator agrees; then the
  slices are written as tasks.
- **Streams hold groups; groups hold tasks.** A stream is a `kind:parent`
  GitHub issue named in [the plan](plan.md#streams). A foundation or coherent
  theme is a `kind:group` sub-issue of its stream: it names its governing
  design, acceptance rows or executable contract tests, and wanted parts.
  A task is a leaf under exactly one group, one independently landable
  change for one agent. Questions and unscoped wanted leaves also belong
  under a group. Priorities and stream order stay in `plan.md`; work's state
  lives on its issues. Chores, which no stream owns, are on signalbox's local
  board.
- **`task` means ready to take.** Its paths, completion test, fixtures and
  controls or instrument checks, and dependencies are concrete. A group or
  question never carries `task`. An unscoped, held, parked or needs-user leaf
  stays open without it, with its `state:` label when something holds it.
  A ready card has no placeholder, Parts checklist or unresolved dependency.
- **One spec where issues are made.** Every issue goes through
  `node tooling/tasks/new.ts`, in either its CLI or batch form; both validate
  actual parent roles read-only before writing. The browser forms use the
  same card headings.
  - Labels, from [`.github/labels.json`](../.github/labels.json): exactly one
    `area:`, exactly one `kind:`, at most one `state:`, and `task` only on a
    ready leaf. `node tooling/tasks/labels.ts sync --prune` keeps GitHub's
    label vocabulary equal to the file.
  - A ready task's card, in order: Goal, Why, Paths, Done when, Tests and rows,
    then the optional Depends on, Branch, provenance, Check first and Parent
    fields. Its Parent names its group, and agrees with the GitHub link.
  - A group's card names Goal, Why, Design, Parts, Done when, Tests and rows,
    and Parent. Benchmark membership belongs to the design page's canonical
    Rows declaration, read by the benchmark tools. Planned instruments are
    distinct from existing measured cases; a mechanism task waits for the
    instrument it needs. A contract-only group states why throughput rows
    do not apply and names its executable checks.
- **Check the hierarchy at coordinator checkpoints.** Run
  `node tooling/tasks/audit.ts` at sitting start, before dispatch, after a
  batch of landings or reverts or a design change, and before resuming a
  stream. It only reads: incomplete API data is an incomplete audit, never
  a clean result. It reports parent/card/label drift, cycles, open work under
  closed groups, missing rows and fixtures, dependencies and branch/ref
  problems. Ready work waiting without a branch is queue information, not
  abandonment. There is no periodic structural issue audit and no networked
  issue audit in the compiler's gate; the hourly machine count's minimum
  open-number lookup stays as it is.
- **A task's branch names its issue:** `<N>` or `<N>-<slug>`, by
  `tooling/tasks/branch.ts`. `node tooling/landing/pool.ts take --issue <N>`
  takes a tree on it, and the hourly count names a branch while its issue is
  open.
- **A landing closes its task, not its unfinished group.** A change from
  issue N's branch that does not name the issue lands with `Fixes #N` added
  to its last commit. A slice that leaves its task open says `Part of #N`;
  a change that names its issue either way keeps its own words
  (`tooling/tasks/links.ts`). A group stays open while any wanted part or
  child is unfinished.
- **Undone work stays visible.** Close only when its work is on main, it
  duplicates another issue whose destination retains every remaining part,
  or an adopted decision supersedes it. Name the main evidence, destination
  or decision. Age never closes an issue. A reverted task is reopened by the
  full check and is taken again.
- **Nothing valuable sits on a branch.** Unfinished work on a branch is
  either an open task's, or it is deleted. A commit a record cites by hash
  stays reachable through `refs/cited/<sha>`, a pointer at that commit alone,
  so deleting a branch never breaks a citation.

## Agents

- **Short-lived.** An agent is started for one task and ends when that task
  lands or is handed back as blocked. No agent owns an area for weeks, and
  nothing lives in handover folders.
- **As many as the work and the machine allow.** Areas that touch different
  paths run in parallel: for example two or three agents on the compiler,
  and others on `runtime/node`, Chromium, tooling or tests at the same time.
  The limit is the disk: the pool grows while it can host another tree, and
  each heavy job waits its turn for memory in the machine's one line.
- **One completion message per task.** Report that the change landed or why
  it is blocked. The landing check supplies the landing verdict.
- **TypeScript record proof before submission.** For a task change that owes
  any TypeScript record step, the worker supplies the admitted pin run
  described in [AGENTS.md](../AGENTS.md) to the task reviewer.
- **A proof follows its inputs, not the commit:** [AGENTS.md](../AGENTS.md),
  "Proofs carry across unchanged inputs".
- **Review asks once.** The first review lists every finding, ranked, each
  marked blocking or non-blocking. Blocking is a correctness defect (a wrong
  answer, crash, hang, unsound deletion or data loss), a broken AGENTS.md
  rule, a proof that does not show what it claims, or a factual error that
  changes a record's conclusion. Wording, style, naming, record phrasing or
  numbers that change no conclusion, and extra tests that would be nice, are
  non-blocking. A review whose findings are all non-blocking accepts, with
  them as notes. A later round checks the earlier blocking findings against
  the diff since the last reviewed commit, then reviews only that diff. It
  raises a new blocking finding on unchanged code only for a correctness
  defect, saying why the earlier rounds could not see it.
- **Which agents** (Codex or Claude sessions, started by hand or by
  signalbox) is decided separately; this page does not depend on it.
- **The coordinator** keeps the issues: it makes and slices them with
  `tooling/tasks/new.ts`, and makes an issue of each task line the full
  check leaves, or answers it with a named reason. Task lines remain open
  until `node tooling/full-check/service.ts --answer <id> --issue <N>` or
  `--answer <id> --reason <text>` records that acknowledgement. It agrees designs, reads the diffs of risky changes (the
  compiler's core, the gate, the landing and full-check tools) before they
  are queued, starts an agent for each task in the plan's order, and sees
  that an issue a revert reopened is taken again. It works in sittings: each
  starts from the repository, the issues and the two checks' status, and
  leaves nothing that only its transcript holds.

## Landing: the landing check

The landing check decides whether a change may go on `main`. It is small on
purpose: it guards the failures that would stop everyone (a build or a unit
test broken on `main`), and the checks that bear on what the change touched.

**It runs only what the change can affect.** The paths a change touches
decide its checks, as [`tooling/gate/owed.mjs`](../tooling/gate/owed.mjs)
already maps them. Examples:

| A change to | Runs |
|---|---|
| Chromium (`runtime/chromium`, `tooling/chromium`) | Chromium's own tests and binding checks |
| `runtime/node` | the node module tests and their conformance cases |
| the compiler (`compiler/`, `runtime/c`) | build, lint, the unit tests of the crates it touches and of the backends, and a smoke sample of the conformance suites on C |
| tooling TypeScript (`tooling/`, outside a Cargo package) | the tree checks and the tooling test files the change reaches |
| the landing tools (`tooling/landing`, `tooling/full-check`) | those, and `services-smoke`: both services load and read the live landing and full-check state, from the candidate tree |
| tests only | the new or changed tests, on every backend |
| comments in a Rust crate with doc examples | the tree checks and that crate's doctests, without the compiler build |
| docs only | the tree checks, which take seconds |

A Chromium change never waits for the compiler's suites, and a compiler
change never runs Chromium's.

**A fixture is checked by its corpus's steps that fit.** An outcomes fixture
owes `jvm-verifies`, which runs at landing (`LANDING`'s `fixtures` form): a
fixture the JVM declines needs its `jvm-declines.known` row in the same
commit. The program steps (`examples`, `llvm`, `llvm-rc`, `jvm`, `rc`,
`outcomes`) need `program-oracles`, which captures the whole corpus and takes
longer than the budget alone, so the selection moves them to the full check.
A worker adding a `tests/programs/` or `tests/outcomes/` fixture runs those
steps itself, with their policy rows (`verdict-policy.ts`,
`jvm-declines.known`), before it reports the change.

**Only a Rust input owes the Rust checks.** clippy, rustfmt and the Rust
tests are owed by `compiler/`, `runtime/`, Rust sources, Cargo's manifests,
lock and configuration, the toolchain pin, format and lint configuration, and
files named by a Cargo build or Rust include. An explicit build watch covers
its declared paths. Cargo's default watch covers its package when its build
emits neither a path nor an environment watch. Landing estimates use compile
readers from the same committed endpoints that select the checks. A path the
Rust tests read at run time owes the tests alone, through
`tooling/gate/rust-runtime-inputs.json`'s declarations and the modules they
import, walked fresh like any step's entries.
Changes to Cargo manifests, build scripts, and incorporated modules and
recipes owe `cargo-watch-parity` before landing. It compiles the workspace
with the shared Rust test profile and compares the selector's decoded
readers with the watches and dep-info of that invocation's build units.
Selection retains the all-platform Cargo inventory. A linked include owns
each link it traverses and the resolved repository file. Unresolved or
external link targets fail by name. The build checks both binaries' dep-info
against their commit's source roots and link targets.
Every other ordinary landing owes only `old-paths`, `test-host` and
`tooling-types` beyond its readers.

**Doctests do not bring the build.** A doc example compiles against its
crate's libraries and never runs the compiler: the doctest routes carry no
`NTS_BIN` or `NTS_SUITE_BIN`, so an example that reached for one fails by
name. The step table therefore states no dependency of `doctests` on `build`.
Owed alone, doctests prepare their libraries with `build.ts --no-compiler`
in the landing's admitted preparation, and their row keeps that
preparation's evidence. Owed with the build, the one preparation serves both,
and its failure leaves doctests NOT RUN. In a gate run that plans both, the
step table orders doctests after the build step (`after`, not `needs`), so the
build every compiler-driving step waits for starts first; a failed build step
does not cancel them, and the shared Cargo lock keeps them apart.

**The tests step runs the Cargo test targets a change reaches**
([`tooling/gate/rust-target-reach.ts`](../tooling/gate/rust-target-reach.ts)),
from the crate graph, the harness layout and the declarations, read fresh:

- A Rust source owes its package's targets and those of every package that
  links it by any Cargo kind, a dev-dependency included. A harness case owes
  its harness alone, and a shared helper the harnesses that include it.
- A test that runs a built binary (`CARGO_BIN_EXE_*`, `NTS_BIN`, a
  `target/<profile>/<bin>` path), itself or through a module its declarations
  execute, is owed by that binary's whole closure, which no Cargo edge shows.
- A runtime input owes the targets whose declarations reach it.
- The workspace's manifest, lock and configuration, the toolchain, and a path
  none of these attributes owe every target, under a rule that names the path.
  So does a hand-written rule that owes `tests`, unless it declares its
  targets are its path's reach (`rustTargets: "reach"`).
- The `rust-runtime-structure` tree check requires declarations for the
  literal paths passed to `repo_input::file`, `repo_input::project` and
  `repo_input::directory`. The shared owner under `compiler/test-support/`
  resolves those paths from the harness's compiled-in manifest directory and
  workspace depth. A declared directory can enumerate its entries and join
  dynamically selected descendants within its scope.
- The tree check also audits raw repository path construction in Rust tests.
  Existing sites are tracked in `tooling/gate/rust-runtime-path-debt.json`.
  Run `node tooling/gate/rust-runtime-structure.ts --record` when retiring
  sites. The inventory can only shrink. The wide `rust-inputs` check verifies
  actual reads, including those made by subprocesses, against target reach.

The landing passes the targets, by root source, in `NTS_RUST_TARGETS`, which
only its code sets. The range's doctest crates and test targets are resolved
against the candidate's own `cargo metadata`
([`tooling/gate/candidate-workspace.ts`](../tooling/gate/candidate-workspace.ts)):
a crate or target only the base has, because the change deletes or renames it,
is dropped and named in the landing's log, while its dependants stay owed
through the files the change touches. A scope left empty drops its step, and a
name neither workspace has is refused as a rule defect. `tests.mjs` still builds the workspace's tests, since a
subset of packages would unify Cargo features differently, and replays only
the named targets' binaries. The landing wall estimate uses the per-target
elapsed costs in `gate-costs/tests.json`. The runner's CPU and memory forecasts
use the measured workspace build and doctests, the selected replays and the
native C tests. The full check uses the same measurements over every target.

**The tooling step runs the test files a change reaches.** Each collected
test file is walked as its own entry, so the selector keeps, per file, the
static imports, `new URL` and reader inputs it reaches. A change owes the
files whose reach includes a changed path, and every changed test file. A
path the step's own runner reaches, or one no test file's reach includes,
owes the whole suite, and the rule naming it lists the path. The landing
passes the files in `NTS_TOOLING_FILES` and the slow ones in
`NTS_TOOLING_DEFERRED`, which only its code sets: a shell that sets either is
refused. The slow list, `tooling/gate/tooling-slow.json`, holds the slowest
files with their measured seconds; a file in both main's list and the
change's runs only in the full check, and the landing names each one it
deferred. A file leaves the list when its rewrite lands. The full check runs
every tooling test file. Its core also runs `gate-inputs`.

**A change outside the corpus region builds no corpus Program.** A
compiled-program project (a corpus fixture or benchmark case) may read only
the corpus region: `tests/`, `compiler/`, `benchmarks/`, `runtime/`, the root
`tsconfig*.json` files, and the installation inputs and installed packages.
`tooling/gate/corpus-region.ts` owns the region; it widens only there, from a
measured run. A range's changes decide one mode for both endpoints. When no
changed path lies in the region, is one of the installation catalog's pins,
or is a shell or Python script, the mode is `declared`: each corpus config is
parsed, and nothing else. Its include, references, resolution roots and
mappings, and the directories it lists, must lie in the region. The one
exception is a corpus project that may be new to the graph: its declaring
reader is a changed path or anything a changed path reaches by the
selector's own walk (module edges, and the modules a shell or Python script
it reaches is inferred to launch), or the catalogue that lists it changed. A changed `rust-runtime-inputs.json` counts
for every project it declares. Such a project's Program is built and checked
as in the other mode. Otherwise the
mode is `checked`: every corpus Program is built, and every path it reads
must lie in the region. The full check's census is always `checked`. In
either mode, a read outside the region refuses the change, naming the
project and the path. Type-check projects (the tooling, wpt and JVM types)
always build their Programs. The two endpoints run at once in separate
process groups. Each has a five-minute inactivity guard. Output, a change in
group CPU counters, or a runnable or uninterruptible thread restarts its
window. An endpoint that stays silent and inactive is reported as an
instrument failure naming its revision.

**A tooling-only change proves with its focused tests**, without
`inner.ts`. The landing runs every tree check it owes and its owed tooling
files: both forms are fixed, so the selection never moves them to the full
check, and a worker owes neither `check.ts <commit> --dry-run` nor
`--owed-tests` before submitting. They remain tools for diagnosis: the dry
run runs the owed tree checks (below), and the owed-tests command runs the
selected landing tooling files with the landing's slow-list deferrals on the
same candidate, at agent rank. `inner.ts --no-agree` is for a
change to `compiler/`, `runtime/`, `tests/`, a Cargo file or a Rust crate.

The decisions log is append-only: dated entries go at its end, and a correction
or superseding decision adds a new entry referencing the old one. Its exact
`.gitattributes` rule uses Git's built-in union merge driver, so concurrent
appends keep both entries in landing order. Other documents use normal merges.

Placement follows declared readers: canonical step inputs, collected tests,
static module imports and module-relative `new URL("asset", import.meta.url)`
expressions. A literal containing only `.` and `..` segments is an anchor and
declares no input. A named asset declares the file it resolves to, or every
tracked file beneath it when it resolves to a directory. The census names
each directory declaration, its reader and its breadth. Module text, including
printed commands and fixture paths, grants no reader reach. Conservative shell
and Python path inference may add checks; it cannot place a path or remove its
full fallback.
`dataDirectory(new URL("directory/", import.meta.url))`, from
`tooling/gate/reader-inputs/main.ts`, declares a data directory: its tracked members
are inputs, not host modules to parse. Entry modules, imports and unbranded
URL assets retain their own production bytes even inside a data directory.
`fileInput(new URL("file", import.meta.url))` declares exact immutable bytes
read as text or data. It retains byte ownership without entering the file's
imports or launches. Only entered modules take part in host-reference traversal;
data members and exact file inputs keep their input obligations without making
their strings or imports into readers. A later real import enters a file even
if an earlier reader reached it as data or exact bytes.
`acceptedRevisionData(new URL("path", import.meta.url))`, from
`tooling/gate/accepted-revision-data.ts`, declares data read only
from captured accepted-main blobs. Its opaque value can be consumed only by
`acceptedRevision(repo)`'s reads: `.show`, `.grep`, `.files`, `.within`,
`.matches`, and `.listing`, which lists the tree entries (modes, blob ids and
paths) under the descriptor; that owner resolves `refs/heads/main` once,
exposes its read-only revision and always passes that commit to Git.
It returns content or a named unavailable observation.
The source audit refuses every other use of the descriptor. These reads create
no candidate-tree byte, membership, placement or staging obligation. Independent
working-tree readers of the same path retain all their own obligations.
`inspectionDirectory(new URL("population/", import.meta.url))` declares immutable
bytes that a guard inspects. It retains byte-reader obligations for current,
added and deleted members, but inspection alone never places a member or
removes its full fallback. The canonical snapshot keeps placement separate
from byte ownership and module traversal; independent module, file, data and
project declarations retain their placement in either discovery order.
Inspection-owned bytes cannot be substituted by a fixture data grant. The
census reports each directory's role. Declared byte readers survive both prose
precision and explicit execution-reader overrides.
`conservativeDirectory(new URL("types/", import.meta.url))` declares a
deliberately wider dependency while a reader lacks a precise model. Its row
keeps the conservative role and reader context. It owns immutable current
regular bytes and recursive presence/type facts, including absent roots, but
grants neither executable placement nor private data substitution. Symbolic or
unsupported traversal refuses by name. The census lists tracked paths under
these roots with their readers and steps, separately from full-gate fallback.
An intersecting path can also have a precise reader. A conservative namespace
never replaces an exact component kind/link check during runtime assessment.
`optionalFile(new URL("candidate", import.meta.url))` declares immutable regular
bytes when present and the exact negative dependency when absent. It grants no
placement or substitution. `directoryMembership(new URL("directory/",
import.meta.url))` declares immediate physical child names and types, including
untracked children. It owns metadata only: it neither copies child bytes nor
places them. Unsupported filesystem types refuse by name. These explicit
metadata readers may name the repository root; ordinary dot-only URL anchors
remain non-readers. The shared graph retains each reader's fixture context.
The copier stages genuine inputs before verifying metadata, refuses symlink
ancestors and validates absent candidates without creating them. A private data
grant changes membership only within that already declared namespace and never
substitutes immutable bytes. Selection compares complete before/after child
membership, including first or last descendants and batched renames, before
prose or records shortcuts. Parsed runner handovers propagate these obligations
alongside byte readers.
`optionalModule(new URL("driver.mjs", import.meta.url))` uses the same exact
presence owner, then enters a present module's real imports under its enclosing
host/context role. Rust command declarations retain their Cargo module
authority; compiled-only visits cannot become host entries accidentally.
`directoryCandidates(new URL("cases/", import.meta.url), candidates)` retains
physical shallow membership and each child's followed directory test. Literal
candidate rows keep optional bytes, followed path existence, regular-file tests
and directory tests distinct. An empty list retains only the enumerator and its
directory filter. These metadata reads supply no module placement.
The `jvm-members` step owns generated JVM catalogue freshness and reserved-name
exclusivity. Its strict tooling operation scans its declared compiler, JVM
runtime and tooling populations; synthetic controls exercise that same operation.
Rust tests retain member semantics without launching this repository-wide audit.
`projectConfig(new URL("tsconfig.solution.json", import.meta.url))` selects the
config named by a compiler command. The pinned parser supplies its actual reads,
inherited configs, project references and roots. Configs remain leaf bytes;
roots enter the module graph.
The graph acquires one project API lazily and owns its close. Each request
still gets a fresh filesystem transaction and full Program with the declared
config's original options. The pinned Program owns per-usage import/require
conditions, package goals, explicit resolution-mode attributes, ambient roots and actual source
edges. Authenticated installed SDK observations remain capabilities, separate
from repository ownership.
Each Program transaction produces its context-free reader identities and pin
facts once. A compiled-program request also captures the emitter's nearest-config
lookups; other project roles keep their declared config semantics. Snapshots
compose these detached facts under their own reader and namespace context,
unioning causes and refusing conflicting answers. Composition performs no new
physical identity capture. Projecting consumers retain their compact roles as
each target arrives. The batch retains distinct replay answers and authority
descriptors instead of complete target snapshots. Scope-end validation still
replays every distinct answer under each authority and checks project matches,
source ownership and populations before returning any projection. Failed scopes
release their validation state. Full-snapshot callers retain independent mutable
results. A later scope constructs fresh Programs and captures fresh identities.
Only a declared config or generated Program can retain an absent `node_modules`
on a strict ancestor of the source root as a host-environment observation.
Its descriptor names the request, config and Program's unresolved imports and
explicit types; it does not attribute a callback to one import. Every replay
checks the exact negative answer and physical absence. These facts remain keyed
but contribute no repository reach. Present external paths and ambient or
untagged external observations refuse.
`generatedProject(configURL, directory, include)` first honors a supplied case
config; its fallback uses the declared extends file and exact directory or
TypeScript-tree include recipe at a real private ConfigDir. Only the prepared
config's known private facts are derived; other callbacks retain their original
repository or SDK provenance. Cleanup preserves read and cleanup failures.
The parser's filesystem callbacks retain their actual typed answers, including
negative lookups, followed directory entries, real paths and stat mode, size
and Date timestamp. Metadata facts grant no placement or content-open
authority. Captured file reads retain immutable bytes; existence and stat alone
never copy a child. Callback provenance retains the actual link chain and
followed target facts without changing the original answer. Followed parser
entries and physical `directoryMembership` retain their distinct semantics.
Presence and type facts ignore content-only edits, while file reads and file
stats retain byte sensitivity. Structural dependencies survive prose and
records shortcuts and the runner's parsed output handovers.
The graph distinguishes compiled module roots from host-entered modules in
each fixture context. Clause-level type imports are erased runtime edges; explicit compiler projects
own their type inputs. Named type-specifier lists retain their side-effect
imports under Node stripping. Later host
reach promotes a module and its nested fixtures without losing either role.
An actual Node invocation owner may select the explicit Node 26 package-scope
recipe for host entries, retaining logical and physical scope candidates. This
recipe supplies no Bun resolution authority. The graph shares parsed source
and successful source-file ownership checks only within its own lifetime;
captured filesystem operations remain fresh.
The copier validates original observations before staging and replays them in
the destination after genuine inputs and fixture manifests are staged. A
non-portable stat or other answer refuses with both values and its context;
copying bytes does not certify the source timestamp on the destination. Typed
observations carry no data substitution authority, even under a private
namespace prefix that overlaps immutable inputs.
`moduleMembers(new URL("population/", import.meta.url), "nts.config.ts")`
selects recursively discovered modules with that literal basename, excluding
hidden and dependency paths. The runtime walker consumes the same descriptor.
Its current members enter imports; additions and deletions match only that
basename. An explicit `{data:true}` also retains the population's data and
metadata membership without treating other members as host modules.
The config audit builds its workspace project in the run temporary. One input
list combines its workspace data namespace with the exact external declaration
files the project reads, and serves both discovery and staging. Staging copies
current tracked bytes, including working edits, in repository-relative layout;
ignored build output stays out. The compiler observes the private tree afresh.
An external reference missing from that declaration fails the private build
instead of silently reading outside the step's selected inputs. Diagnostics are
captured inside the staged lifetime; staging and cleanup failures remain errors.
`fixtureInput(new URL("entry.ts", import.meta.url), {dataNamespaces: {...}})`
carries a fixture's actual private data grants to both selection and staging.
Only that child's declared data directories may be granted. The graph tracks
module plus namespace context, so independent production reach retains its
production inputs regardless of traversal order. Entries, imports, exact
file inputs and selected module members remain immutable production bytes.
The declaration rows are independent of source language; other reader adapters
can supply the same module and data edges. A shell or Python launch into
JavaScript continues through the parsed module graph. An inferred launch adds
reach without gaining authority to place unknown inputs.
Canonical step directories declare tracked membership as data; their members
are not host modules to parse. The selector shares parsed module references
and input indexes only within one invocation, and reads fresh bytes next time.
Generated outputs use path operations from positional anchors instead of
declaring named module-relative input URLs.
A traced area with no gate reader has a settled rule naming its standalone
reader. An untraced path keeps the full fallback. `gate-inputs` holds the
tool-written inventory in `results/gate/full-gate.json`. Its unplaced fallback
set can only shrink: a newly unplaced path fails by name even if another leaves
in the same change. Full-by-policy paths are listed separately with their
rule names. Those rules govern their reach, and changing `owed.mjs` itself
owes the full gate.

The landing checks `tooling-types` on the merged candidate against its
accepted main base. Replay discards submitted edits to both generated
inventories. After green, the landing verifies the writer's SHA-256 and commits
changed diagnostics on top of the checked candidate. Publication and recovery
verify the checked parent and the exact inventory bytes. The portable receipt
names the published tree and omits the diagnostic step when its input changed.

The core's `gate-inputs` step checks the fallback ratchet after landing. A green
core passes the writer's output to the ordinary records route. While the
accepted census is still the measured baseline, replay can carry forward
fallback retirements from that output after main advances. That publication
only removes fallback rows. Policy rows and other census changes require the
measured source tree to remain current. A rise fails the core by path and
enters culprit search. If the search attributes that rise to a records commit
carrying earlier fallback retirements, it holds and names the measured source
for investigation.
A full-check-owned culprit revert can restore only allowances that fell
between the culprit's parent and the culprit. The landing measures tooling
diagnostics at both revisions in its private checkout, using the same current
checker and project registry under one bounded job at landing rank. It measures
even revisions without inventory writers. Each module in each recorded project
can regain at most the count removed by the culprit and cannot exceed its
parent's count. Withdrawal and deadline take effect after Git preparation
completes. The read-only checker has a durable group receipt before it starts.
The landing certifies its drain before releasing admission or reusing the
checkout, including at restart. The landing's logs record both revisions, the
checker identity, the measured inventories and elapsed time. An incomplete
observation holds the revert and names the revision and step. The full check
reuses the measured census delta by culprit SHA. The census allowance for a
revision without its writer protocol is zero.

Generated-output provenance owns a freshness check, not execution of the
generator by the suites consuming its output. `unicode-freshness` checks the
URL-host transcription with the pinned Node oracle. Its source URL, hash and
version belong to `tooling/inputs/pinned-inputs.json`. Bootstrap explicitly
acquires that input; `node tooling/inputs/pinned-inputs.ts --acquire unicode-idna-17`
does the same on an existing machine. Consumers verify the actual cached bytes
offline on every read. A missing or damaged input is a named setup failure;
it never starts a network request from the gate. An explicit `--data-dir`
still verifies the same source identity. Fixture consumers receive the cache
as a declared content capability or create their own private cache.

**Ten minutes or less.** A check that cannot fit moves to the full check.
The smoke sample is a few hundred TypeScript and test262 cases and the
examples, on C; the full suites, LLVM, the JVM and the wide steps run after
landing.

**Nothing waits for ever.** Every gate step has a time bound
([`tooling/gate/step-bound.ts`](../tooling/gate/step-bound.ts)): the one its
row states, else three times its recorded cost and the run's over their
slots, at least an hour; in a landing check, at most max(15 minutes, three
times the change's estimate). A tokened step spends this allowance
while a case starts or runs or its script works. A known admission wait with no case
running spends none. This includes memory, priority, slots and frontend
admission. Nor does CPU that other work takes from the step: the runner
samples the step slice's `cpu.stat` and `cpu.pressure` `full` (time it had
runnable tasks and none of them ran) every 500 ms, and that lost time spends
nothing. `some` is not read, because a step whose threads outnumber its CPUs
would excuse itself. The excuse is a lower bound on the CPU taken: the kernel
averages a cgroup's stall over the CPUs it was busy on, so only a step on one
CPU is excused exactly, and the step's launch (its scope's creation and entry
check, before its own work is in its slice) is not excused at all. A step's
own temporary disk wait spends none either, fixed or tokened while no case of
it holds a token: the runner reads the waits the one waiting owner records
(`TemporaryAdmission.acquire`) and takes the one whose process runs in the
step's slice. Its CPU still spends the CPU bound, and a landing's ceiling and
the full check's run bound below still spend its time, since what holds the
disk may never end on its own. Each sample
is one observation: the counters and the moment they describe. A sleeping or
hung step spends its bound at wall rate. A CPU bound backs it: the bound times the slots the step may hold, which
stops a step whose threads outrun its width. The log and summary name the
waits, the lost CPU and the CPU it ran. The runner reports charged time as
worker startup when every held lease has a pending bounded launch and none
has a ready worker. A mixture of startup and execution spends execution time.
If the step reaches its bound, the reason names the command, scope and
observed phase of each pending worker belonging to a live lease. A landing's
ceiling always bounds wall time, including waits.

**A step's own temporary is admitted before its slots and memory.** A step
whose row names `ownTemporary` has a temporary of its own,
`<run temporary>/<step>`. Once the step would be admitted, the runner tries
it through the same owner (`TemporaryAdmission.attempt`): statfs on the
filesystem it writes, against that filesystem's floor, paced so a refusal
reclaims at most every `RECLAIM_AGAIN_MS`. Refused, the step stays pending,
holding no slot or memory, its wait recorded in the runner's name, and the
run reads statfs again each second and on every scheduling pass, before the
step is weighed for slots or memory, so it is never the step the run
withholds returned tokens for. That early reading
takes nothing: only a step whose slots and memory are granted takes its
temporary, on a statfs reading made as it starts; admitted, it starts at once with its
temporary named to it (`NTS_GATE_STEP_DISK`). A step that is then short of
slots or memory ends its wait, so the recorded wait counts disk alone.
Nothing sizes, samples or stops the temporary: a write that fills the
filesystem is ENOSPC, retried as infrastructure. The temporary is removed
once the step's scope has drained.

**A step's build target is admitted the same way.** A step whose row names
`buildsIn: "target"` (every step that takes Cargo's or Clippy's lock) has its
target's filesystem read against its floor before its slots, its lock and
its start in the line, by the same owner and pacing, its wait recorded in
the runner's name as `<step>'s build target`. Once its start is committed,
and before anything of it is spawned, the runner reads that target again:
the start can wait long in the line, and nothing held the disk for it.
Refused then, the step is requeued: it gives back its slots, its lock and
its part of the run's growth as a step that ends does, the run's entry is
rewritten at once, the run log says `-- <step> requeued`, and it waits for
its target again as `<step>'s build target (requeued)`. It never started: no
verdict, no budget, no log; its summary row counts it (`disk.requeued`). Its
part comes back only in its next start's commit. The step's own tools still
admit their disk themselves, inside a gate and out; a wait one of them meets
later, inside the step, is the step's own.

**A full-check run is held when it stops progressing, never because higher
ranks slowed it.** Its bound
([`tooling/full-check/measure-command.ts`](../tooling/full-check/measure-command.ts))
is spent by the same owner as a step's (`ProgressBound`). Every second it reads:

- the run slice's CPU (`cpu.stat`);
- the time its tasks were runnable while the CPUs ran other work
  (`cpu.pressure`);
- its step starts waiting in its line (`lineWait`);
- its runner's step lifecycle ([`run-lifecycle.ts`](../tooling/gate/run-lifecycle.ts)).

Its line waits and CPU lost to other work spend nothing. A line wait is a
step start of its own waiting in the run's line, whose waiter runs in the
run's slice. A run waits for nothing else: it never yields. IO and memory
pressure are not progress. A temporary's disk wait is
named, never excused: [`TemporaryAdmission.acquire`](../tooling/gate/admission.ts)
is its one waiting loop. It records the request in the disk capacity's waits
for as long as it waits, with the build promises and temporary claims that
hold the disk, and reports its refusal and its admission once each. The bound
reads the wait whose owner runs in the run's slice. A held reason says how
much of the stall it took and names those holders. What holds the disk, an
idle task tree's build promise among them, may never end on its own, so the
wait spends the stall bound. The run is held when any of these is reached:

- **Stall bound.** It has *stalled* (neither run, been runnable nor waited) for
  three times its last canonical green run's wall, at least fifteen minutes;
  without that run, three times its longest measured step.
- **Lifecycle bound.** No step has run, started or finished for its stall
  bound, at least forty-five minutes so that a cold release build fits,
  counting neither its own waits nor CPU that higher ranks take. This catches a spinner outside every step's own bound:
  in setup, in the release build, or after the last step. A runner older than
  its lifecycle publishes none and has no such bound.
- **CPU bound.** It has used three times that green run's measured CPU, at
  least fifteen minutes of the whole machine; without it, three times its
  steps' baseline CPU. This is the backstop a slowed run cannot reach. A run
  with a step that has no baseline and no green run behind it has no CPU bound.

The bounds start when the run's command is in its slice: its scope reports
that with a readiness byte before it becomes the command, so the
measurement's own setup (its slice, and the scope it asks the user manager
for) is not the run's. That setup has its own hang bound, and a setup that
ends without the run holds it, naming the stage it reached.

There is no wall bound: every wait it excuses ends when the admitted work it
waits on ends, and that work has its own bound. The run
folder's `measurement-progress.json` is kept up to date while the run lasts.
`service.ts --status` shows from it what the run has run, lost and stalled
against its bounds, and its line wait (the step start of its own that waits),
since when, and why it waits: the reason its line's decision gives it at the
last reading (available memory, the landing's kept headroom and the growth
counted, `runLineWait`), so a wait that never ends is seen while it lasts,
with what holds it. The held
reason names the bound and the measured progress. The controller owns this bound, including for
historical runners, and stops the measurement's whole slice when it expires. Tooling and measurement slices
are created explicitly before their first member, with `BindsTo` and `After`
naming the creating process's user-manager scope or service. The same transient
creator owns gate roots and step slices. An empty start and a live nested child
retain their owner; ending that owner unit stops its whole hierarchy even after
SIGKILL. Explicit cleanup remains the normal path. An unbindable shell gets a
named setup refusal with the exact `systemd-run --user --scope` rerun command;
no slice is created unbound. The named hold overrides a
summary written before the ceiling. A step past its bound is stopped and held
for a person. A single case past its own bound, a compile past ten CPU minutes
or a compiled call past its allowance, is a `timeout`: a loud defect,
recorded like any other outcome, so a spinning compile is a finding, never a
stall.

**How it chooses.** Each gate step has a landing form in `LANDING` beside the
rules in `owed.mjs`: the tree checks, the build, lint, unit tests, tooling and
the test262 inventory run as they are; a fixture corpus's steps run when the
change touches that corpus; the TypeScript and test262 suites run as a
sample; everything else runs after landing. A change's landing steps are what
it owes, mapped through that table. An estimate from each step's measured
cost keeps them under ten minutes, moving the costliest deferrable ones to
the full check. `node tooling/landing/check.ts <commit> --dry-run` prints the
landing steps, the deferred ones and the estimate for the landing candidate.

**A dry run runs the owed tree checks.** It is optional: the landing runs
the same steps. The landing steps a change owes
whose step-table row is `treeOnly` run in the dry run. This includes the
tooling diagnostic inventory check and the other checks that need no compiler build.
Both worker proofs use accepted `main` to orchestrate replay, admission,
selection and the landing runner. The gate and tooling tests come from the
candidate itself. The landing's replay rules apply to each submission,
including the filtering of generated inventories. The proof names conflicts
and withdrawals before selecting any steps. A clean pool checkout whose
tree matches the replayed candidate runs directly at its HEAD. A different
candidate uses an owned private index and checkout in issue scratch, with its
linked inputs and the pool's existing build target.
The accepted launcher also works from pool trees whose local launcher
predates this route. Keep the pool tree as the working directory.

```sh
node ~/Projects/nts/tooling/landing/check.ts <commit> --dry-run
```

The pool tree must be clean and at the submitted commit, with no live gate
runner. Gate steps run at an agent's rank, with the caller's host capabilities,
the candidate's current installation catalog, and the landing's ceiling.
The diagnostic check uses the accepted base and leaves the pool checkout
untouched. The dry run continues after a FAIL, names every red tree check
and prints its log. If `main` advances during either worker proof, the
proof is held and names the two revisions in its output. A proof that reached
the runner also archives those revisions in its held receipt. The worker
publishes the accepted step results, including any successful retries, and
updates the shared latest link only after checking `main` at completion.
A held run retains its measurements under diagnostic names. Hourly upkeep
counts a completed proof once and prunes its eligible raw cost measurements
under the same policy as other runs. The step list marks the checks that
run now and estimates the others. The last line gives the tree checks'
wall time. It exits 0 when they run green, 1 for a replay refusal, withdrawal
or red check, and 3 when the checks cannot run, with the reason.

**A landing stops at its first red step.** The landing runs the gate with
`NTS_GATE_FAIL_FAST=1`, a value the landing owns like its step ceiling. When
a step records FAIL, the runner cancels the rest at once: a step still
waiting never starts, and each running step's scope is killed as a whole and
drained, each drain bounded by the step scope's `DRAIN_HANG_MS` and all of
them in parallel, so the run ends within that bound of the first FAIL. A
drain that does not finish keeps its ownership held, as any undrained step
does. A cancelled step's row is NOT RUN with `cancelled: <step> FAIL`, and it
keeps the log it wrote until the kill. The refusal's message, in
`landing.json` and the service's log line, names the failing step, its log,
the cancelled steps and the run. A landing stopped for any other reason names
that reason in words: a withdrawal, a signal or a failure of the landing
process. The full check runs every step to the end, so a culprit search sees
all of a commit's reds.

**A refused step is diagnosed with `rerun`.** `check.ts rerun <id> --step
<name>` runs one step of a refused or held landing again in the caller's own
pool tree, at its HEAD and with its warm target. It never touches the queue
and never lands anything; it writes only its own run directory beside the
landing's runs. It runs the step as the landing ran it: the step must be one
the landing ran, after the compiler's build when the landing built one, with
the landing's narrowing (`landing.json`'s `scopes`: the interop projects and
doc-test crates) and its ceiling. Its environment is the host capabilities
the landing's runner recorded in `summary.json` (`JAVA_HOME`, `ANDROID_HOME`,
`PATH` and the rest), never the caller's shell, so a unit that dropped them
cannot drop them from the rerun; a landing whose build failed before any step
ran uses the caller's, checked for each step's needs before it starts. It
says whether HEAD's tree is the refused tip's (a reproduction) or another
(the caller's fix, say), naming the `git rebase` that reproduces it exactly.
The tree must be clean, with no live gate runner, and the rerun holds the
tree's resource lock; it runs at an agent's rank in a scope of its own. A
landing already landed or withdrawn, and a run already pruned (after
`KEEP_DAYS` in `tooling/landing/service.ts`), are refused by name.

**Choosing is heavy work, and it starts through the line.** Evaluating the
rules at both endpoints holds a few GiB, so every selection is a job in the
machine's line under one key, `landing-selection`, whose measured peak in the
tree it selects for says what it still takes, at the rank its caller's code
names (`tooling/landing/selection-memory.ts`): the service's is a landing's,
`--dry-run`'s an agent's. A dry run therefore waits its turn like any agent
job, says what it waits for as it starts waiting, and goes behind a waiting
landing. The selection ends before the work it chose starts; that work is
admitted on its own, and the landing's slice keeps its headroom for the
whole time the service runs, so nothing waits for a gap between them.

**Installed packages are current before a step runs.** The landing service's
tree preparation links each tip with its own linker, which republishes the
tree's installation catalog. `rerun` reads its tree's catalog through its owner
(`installationCatalogState` in `tooling/inputs/dependency-inputs.ts`) before it
runs anything. A catalog whose pins no longer match the tree
(after a rebase, say) is a refusal naming the
`node tooling/inputs/linker.ts work` command that republishes it. A tree with
no package graph owes no catalog.

**A checkout's dependency namespace holds one receipt pair per checkout.**
`~/.cache/nts-dependencies/<shared checkout>/trees/` keeps each installed
checkout's catalog and importer inventory, replaced in place on every install;
a transient owner (a selector's source tree) removes its own pair. A run-owned
image (an oracle dependency image) reads the shared store and publishes no
receipt. Installs lock one of a fixed set of stripes in `locks/`, a tree's
before an identity's, never an inode per key. An importer inventory written
without `writer: 2` names a writer older than this contract.

**One queue.** One service, `nts-landing-check`, checks changes
one at a time, each rebased onto the newest `main`. Green: `main`
fast-forwards and is pushed, the task's branch is deleted here and on
GitHub (on GitHub it stays while an open pull request is based on it, since
deleting a base closes the pull request), and its pool tree is reset. A
tree that a process still uses (its working directory, executable or an open
file is there; a shell or editor counts too), or one with uncommitted work,
stays on its branch, marked landed in the pool's status, and the pool's next
upkeep resets it once neither holds. Red: the change goes back to its agent
with the failing check's log.

**No per-landing approval.** A green landing check lands. Before queueing,
the coordinator reviews diffs that touch the compiler's core, the gate or
the landing tools. The task reviewer verifies the worker's TypeScript record
proof for any task submission that owes a TypeScript record step. The
reviewer checks that the run was made from a clean checkout of the submitted
commit, or of the earlier commit it carries from, and that the clean pin's
provenance names that commit and matches the run's compiler digest. The
reviewer requires PASS for `typescript-oracles`, `typescript-c`,
`typescript-llvm` and `typescript-jvm`, and zero `CHANGED` and zero
`REGRESSED` in each backend log. The full check submits its automatic
record updates through the [Records workflow](#records).

**Outside contributions land the same way.** Pull requests from other agents
(test families, benchmark ports) pass the same landing check; their records
are written by the full check.

## After landing: the full check

The full check is every step the gate has today, in two parts. Runs normally
wait in the machine's line at the full check's rank, below landing checks and
agents. Culprit probes and core runs advancing stale `verified` use the
existing `culprit-search` rank, below landings and above agents, as specified
in [The machine](#the-machine).

The JVM verification step compiles its Java driver once into the run's
temporary storage, shared by its sequential runtime and outcomes commands.
Each project still runs in its own JVM with full verification. Reuse keys
include the emitted artifacts, driver source and compiled classes, javac
identity and flags, and the verifier's JDK and execution policy.

Only complete verifier facts enter the artifact baseline store. An existing
baseline that fails the same completeness validation is treated as absent
and pruned under a repair lock before fresh evidence replaces it. A future
format is left untouched. Infrastructure failures remain in the run's logs;
they cannot poison the reusable baseline for unchanged artifacts.

- **The core** covers all suites on all three backends on the newest `main`,
  covering everything that landed since its last run. The cadence in
  `tooling/full-check/schedule.ts` (`CADENCE`) spaces the cores: a core on a
  newer `main` starts at least `coreMinGapMs` after the last green core
  started (six hours during the sprint, so about four a day; none in steady
  operation). Culprit probes, a red's confirmation and the cores after a red
  (its revert or fix forward) are never delayed, and a core may start in the
  two hours before the nightly slot whatever the gap, so the benchmarks
  measure a `verified` that covers the day's `main`. The status names a
  waiting core and the time it may start.
  A core's `tooling` step runs only the test files the changes since the
  last green core reach, by the landing's reach selection
  (`rangeToolingReach`), the slow list in `tooling/gate/tooling-slow.json`
  included under the same rule; when none is reached the step is left out.
  It runs every file on the first core after the daily mark (the nightly
  slot), on a confirmation, after a tooling red or while a core culprit
  awaits tooling, and whenever the reach is unknown: no last green core, one
  that is not an ancestor, or a selection that fails or names no files. The
  run record and the status say which mode ran, how many files were left
  out, and the last green core that ran every file; a file left out has no
  verdict, though `verified` advances on a reached-only green. A tooling red
  is searched from that last complete green core, so its range covers every
  commit since. A test no rule reaches is caught only by the daily complete
  run: until #1852 is fixed, that includes a test that stages modules by a
  plain path string, so such a break can take up to a day to show. For the exact commit
  checked green by the landing service, it takes that landing's complete
  step verdicts under the same canonical environment contract and executes
  the remaining core steps. A missing or incompatible receipt executes the
  complete core.
- **The wide steps** (integrity, the profile, compile time, addons, interop,
  on-device and the rest, about an hour more) run on the newest `verified`
  commit when it has advanced since their last run and at least four hours
  have passed since that run started. They start only while no landing is
  queued or running and no higher-ranked job waits in the machine's line. Wide work
  and its culprit probes also wait while the controller's benchmarks measure,
  as reported by retained ownership or the actual benchmark unit. An unreadable
  unit observation refuses by name. Changes coalesce onto the newest verified;
  skipped opportunities consume no start.
  The nightly run, at 03:00 by default, can cross the gap before new benchmarks
  start, unless a missed benchmark night gives benchmarks the next start. A wide run of the current verified commit answers that night when it
  starts at or after the latest nightly slot, whatever its verdict, or ends
  at or after the slot with green or red. A held straddling run leaves one
  rerun due; that rerun's post-slot start answers the night even if held again.
  Missing or invalid completion evidence uses the start rule alone.
  The start time still owns the four-hour gap;
  verified advancement retains its existing eligibility. The nightly run waits for idleness for
  at most two hours after the nightly slot, then enters normal full-check
  admission even while higher-ranked work waits. The line's ranks still
  put landings and agents first. When nightly benchmarks reach their start
  deadline, an active wide culprit search finishes its current probe and
  yields before starting another. A due culprit-search-ranked core keeps its
  turn. The search keeps its probes across the benchmark run and controller
  restarts, then resumes when measurement ends, including after a failed or
  held attempt. Wide probes and nightly benchmark measurement run separately.
  Daytime wide runs remain idle-only.
  A due core eligible for the stale-verified rank goes before a due wide
  run on the verified it would supersede. The owed wide yields once for that
  verified; if the core stays red or held and verified does not advance, the
  next eligible wide start goes first even when main moves again. The full
  verified SHA of that postponement survives controller restart. A different
  verified ignores and clears it; advancing verified or starting wide clears
  it too. When a core culprit search ends flaky or fixed forward with a
  completed green probe at main covering every failed step and every failed
  tooling file, one full core confirmation is due and survives controller
  restart. A confirmation eligible for stale-verified
  rank goes before wide, including nightly wide, even after the ordinary
  postponement. If main advances, the next full core checks the newer main
  and answers the confirmation. An adopted full core also answers it. A red
  or held confirmation gives owed wide the next eligible start even if wide
  was waiting for eligibility when the confirmation started. The reservation
  is saved with the full-core request or a terminal held outcome. That start
  takes precedence over later confirmations until wide starts or verified
  advances. While wide waits, a core due independently can still run, and
  a confirmation that is the sole reason for a core stays pending. A red
  confirmation's search leaves wide's turn owed even if a
  probe passes on newer main. Only a green full core advances verified.
  Status shows a pending confirmation and its search commit. Postponement
  consumes no wide start, minimum gap or nightly idle
  deadline. Status names the owed wide and the core it waits for. After a
  green core, wide follows the new verified under the same schedule. With
  verified current or no eligible stale core due, wide keeps its usual slot.
  A run already in flight finishes first. There are no daytime clock slots.
- **Records, the benchmarks and the count run beside the parts,** each in a
  unit of its own. The core continues beside them; wide work waits for benchmark
  measurement. A part's records run
  (below) records in `nts-full-check-records-<part>`, in that part's records
  tree, and the nightly benchmarks measure in `nts-full-check-bench`, in a
  bench tree, while the core goes on running on each new `main`; the hourly
  survey runs from its own timer, `nts-full-check-count.timer`, whatever the
  parts are doing. It checks branches, worktrees, cache roots, slices and disk
  from live observations and the published disk census, outside the machine
  line. A live full-check measurement waiting on disk for at least 15 minutes
  raises the `full-check-disk-wait` alarm in the survey's red lines. The alarm
  uses the measurement's receipt and clears on a later survey once its wait
  ends. Each activation journals its verdict or a named `count: SKIP` when it
  cannot publish one. The survey disables systemd's start rate limit so a
  burst of failed starts still reaches its skip reporter. Its optional working
  directory lets the reporter start when the controller checkout is unavailable.
  The timer also requests `nts-full-check-count-maintenance.service`.
  That service starts as `Type=exec` with no start timeout and waits at
  full-check rank. Further timer ticks coalesce with the service while it
  waits or works. The controller tree lock is held while loading code and
  during maintenance, and released during the admission wait so the
  controller can hand off. Status shows the hourly verdict and the last
  full count with their observation times and ages. The hourly verdict names
  the maintenance wait, the last full count and the last completed sweep.
  More than six hours without a completed maintenance pass is red, with the
  admission line's named blocker when waiting.
  The controller names a unit in its state before the unit
  starts, and a controller that restarts finds it by that name: it waits
  while the unit runs, lands what it made once it ends, and starts it once
  more, never beside a running one, when it ended without saying how.

Core, wide, culprit probes and a native-count seeding measure one at a time in
`nts-full-check-gate`.
The controller saves the request before starting the unit. The measurement
scope is bound to that unit, which continues after the controller stops.
A replacement controller adopts the measurement by name before starting work
on the gate tree. It waits while the unit runs and applies a completed
outcome to the original commit and step list when the receipt matches the
saved request. A missing or mismatched outcome holds the run and is retried
through the usual held-run route. An outside stop is recorded as
`interrupted: <cause>` with no step attribution, and a fallback controller
that predates the interruption marker shows `<step>: interrupted: <cause>`.
The measurement holds a shared lock on its own source tree, pinned at the
controller revision in the request. The hourly count names its owner or reports
that the slot is available for reuse. The next measurement repins the same slot
through Git after the previous unit is gone.
The controller and measurement code trees contain only sources and input links.
Measurement uses the full check's existing build target.

**Native counts are a core step, compared with verified's snapshot.** The
`native-counts` step (`tooling/bench/native-counts.ts`) counts every
benchmark row on nts C and nts LLVM at the measured commit, one
`nts-bench --count` per row in a build directory of its own, each holding a
gate token. Its record is owned by `tooling/records/native-counts.ts`:

- **Where it lives.** The full check keeps one snapshot per accepted
  revision in `~/.cache/nts-full-check/counts/<revision>/` (`c.tsv`,
  `llvm.tsv`, and the accepting run's `verdict.json`), written atomically,
  never in a commit: a commit describing the previous main would double
  main's commits and the landing queue. The store keeps verified's snapshot
  and the one before it; nothing else can be a base.
- **What a row binds.** Its benchmark case; its source identity, the
  case's resolved compile inputs (`build-records.ts`'s
  `benchmarkIdentities`); the count driver's identity, the committed harness
  and drivers with the host's clang and perf versions; the commit it was
  measured at; and its net instructions with the repetitions they bracket.
  A count binary not built from the measured commit's sources is refused.
- **The base rule.** The controller declares `NTS_COUNT_PROTOCOL=1` and names
  the step's base in `NTS_COUNT_BASE`. The core and every culprit probe use
  verified's snapshot. Cached and resumed count probes bind the digest of
  the two backend snapshots and verdict they read, along with the pinned
  controller revision and any parsed approval entries at that revision.
  A different base digest at execution holds the probe. The search checks
  active approvals' evidence bytes again before reusing a verdict. Missing or
  mismatched evidence holds the search at the probe that observed it. The
  controller rechecks the policy inputs between cycles and starts another
  probe when they validate. The controller retains the runner's evidence
  with the held search in the same state write that consumes the measurement.
  The verdict is excluded from the probe cache and search replay.
  A base whose files name another revision, or whose rows were measured off its history,
  is refused. Verified with no usable snapshot (never accepted, lost or
  unreadable) is measured again first, explicitly seeded, never compared
  with a neighbour; the seeding is a measurement in `nts-full-check-gate`
  and is adopted the same way after a restart. A seed uses the controller's
  runner and release build recipe to build the verified checkout under
  `pinned-build`. Its summary binds the measured revision, controller recipe
  and executable digests. The verified checkout supplies the count step,
  which checks the count binary's embedded source identity against that
  revision. A core uses the candidate's preparation recipe and runner.
  Culprit count probes use the pinned controller's count driver, bands and
  comparison against the candidate's compiler, runtime and benchmark
  sources. The count driver identity includes the controller's actual driver
  blob and the candidate's linked benchmark harness. An incompatible driver
  holds the probe with both identities. An older harness has a private Node
  launcher that redirects only its exact count-driver command. Its benchmark
  root, working directory and other Node calls use the candidate checkout.
  The report records both driver blobs, the launcher digest and its redirect
  count. A reported native count requires evidence of its redirect. Other
  culprit steps use the candidate's runner, including tooling tests that
  exercise its landing selection rules. A mixed probe keeps both runs
  together so their evidence follows the retained verdict.
  Every release workspace build includes `nts-bench`, including the nightly
  benchmark preparation. The gate leases it beside `nts` and records its
  digest as a bundle member. Before anything is verified, the first core
  seeds its own commit. A controller that predates
  the protocol gets a visible, accepted `SKIPPED` and writes no snapshot.
  A controller that declares the protocol without a base holds by name. A hand
  run supplies a base with `--base` or requests a seed with `--seed`.
- **Comparison.** Each comparable row and backend runs with the accepted
  row's repetitions for both warmup and counted work. Every counted repeat
  for a comparable cell must report the accepted work size, including a
  repeat triggered by another backend. A different work size holds by name.
  New rows and rows whose source or driver identity changed size their work
  by calibration. Counts compare per operation, as integers, against the
  column's band in `results/benchmarks/count-bands.json`. A count that
  moves past its band is counted again, and the move decides only when that
  repeat agrees with it inside the band; one that does not is unsteady,
  named with both counts and the band, and keeps its base row, and one whose
  repeat fails holds. Every run says how many rows were unsteady, zero
  included, and a row unsteady on three consecutive accepted revisions is
  red by name ("unsteady for 3 mains"). An agreeing repeat proves nothing
  of a row known to take more than one value, since both counts can land in
  one mode that is not the base's. So a row that
  `tooling/bench/known-unsteady.ts` declares with its open issue is
  unsteady on every move, named with that issue in every run, and never red
  by streak; the issue's fix removes the entry. An undeclared row's streak
  counts only disagreeing repeats, and its agreeing pair still decides, so
  one stray disagreement never stops a real change from moving its base.
  A reproduced rise past the band is red unless it matches an owner approval.
  A comparable count that disappears is red when the row ran and produced
  none (refused, failed to build, aborted, disagreed), and holds when the
  count instrument failed or the row named no result. A counted run's failure
  is the program's only when perf ran it to its end and passed its status
  through (`count-driver.ts`'s `countedRunFailure`). timeout's bound, a wrapper
  that could not run, perf writing no counter line, and a SIGKILL (the OOM
  killer's) are the instrument's. A drop past the band, a new row and a
  row whose source or driver identity changed are written at acceptance; a
  row inside its band keeps the base's row and its measured commit, so rises
  inside the band never accumulate. A case that is gone leaves the snapshot.
- **Owner-approved rises.** The reviewed `tooling/records/native-count-acceptances.json`
  file binds each approval to one case and backend, a whole count per operation,
  the case source and count driver identities, and the measuring commit. It also
  names the owner decision and issue and the evidence file in the issue's kept
  scratch, with its SHA-256. Core and culprit probes read the file beside their
  running comparison policy. An approval applies to a selected case present
  in the measured checkout. The verdict names each inert approval and why the
  case is absent or unselected. An entry for a case gone from the policy's own
  tree is removable. A selected case that yields no count keeps its ordinary
  failure or unmeasured outcome. For a comparable rise with an agreeing
  equal-work repeat, the approval covers both counts up to the approved count
  plus the column's band, and drops with a red row if either count exceeds
  that limit. A changed identity,
  missing evidence, or mismatched evidence drops an active approval by name
  and is red. A row whose driver differs from its base row's is recorded
  fresh, and an approval at a driver the count no longer has is dropped red.
  So the change that moves the count driver settles, in the same commit, each
  approval at accepted main's driver identity, by verified's snapshot driver,
  the base. When verified is at another driver, every row is recorded fresh
  and holds the approved rise, and the approval is retired: moved to the new
  driver it would be inert only until verified reaches a snapshot there, and
  would then accept a later comparable rise up to its count. When verified is
  already at the new driver, as after a revert that restores the driver from
  before a culprit verified never passed, rows are compared again, and the
  approval is re-based to that driver with a fresh count at it. The landing's
  `benchmark-identities` check refuses one left behind and names its remedy,
  using the driver recorded in the accepted snapshot rows for `refs/heads/verified`.
  An empty snapshot uses the verified listing under current host tools and
  labels that fallback. The verdict reports the drop before an incompatible
  driver can hold the probe. A malformed approval file reds the count step by
  name and holds the search.
  A core that failed solely on approval evidence stays red and waits for
  the evidence to validate. It then retries the full core at the same tip.
  A rise within the approval's count cap adds no second failure when evidence
  is the only problem. A rise above the cap and other failures still enter the
  culprit search.
- **Acceptance.** A green step leaves the snapshot of its commit in its run;
  the controller accepts it only when the whole core run is green and its
  commit becomes verified. An approved rise writes the measured row and carries
  the approval's digest in the verified verdict. Later runs report that approval
  as absorbed and removable and compare with the new baseline under the normal
  band. They carry the receipt while the entry remains, including after an
  improvement lowers the baseline. A reviewed data-only landing removes the
  absorbed entry. `service.ts --status` (and `--json`'s
  `native_counts`) names verified's snapshot, the last run's pending rows and
  each red or held row with its reason and band where applicable. A held
  culprit search names the approval whose evidence failed, the evidence path
  and the reason.

The installed supervisor starts the controller child from the landed
`refs/heads/main` and follows it after each landing. The supervisor joins the
old child before changing its checkout. The count holds the tree lock shared
while it reads the selected code. A switch waits to acquire that lock exclusively
before requesting the child's handoff. A retry in an already prepared checkout
can start during the count. The child finishes synchronous work and checks for
the request at cycle and measurement boundaries. Status names the pending target
and when it was first observed. It warns when the handoff has waited as long as
the live measurement's lifecycle bound, or its stall bound if it has no
lifecycle bound. With no live measurement it uses the measurement lifecycle floor.
The selected child
holds the controller's existing writer lock. Status readers and historical
measurement commands do not acquire it.

Three consecutive failed starts or crashes on one main SHA select a distinct
verified revision as fallback. An exit before the child's readiness signal
is a failed start. Five minutes of ready uptime clear the failure streak.
If verified advances onto a rejected SHA, selection retains the last usable
verified revision.
The persisted selection names the failed main, the verified fallback and the
failure in the first line of `service.ts --status` and in its JSON. The next
main SHA starts a fresh trial. The supervisor can itself take newer verified
supervisor code after joining the child. A verified revision without the
supervisor entry leaves the installed supervisor in place. A controller
handoff leaves the independent units running. The next controller adopts any
finished probe and retains the saved range observations and probe receipts.
An adopted probe decides the search as its live finish would: the search
keeps the saved pin when the exact starting request finished red or green,
even with a step unmeasured, including the current count instrument,
snapshot and approval policy when the request includes native counts. If
the start measured nothing (interrupted or wholly held) and main has
advanced, the search starts at current main. A step the start left
unmeasured is named and waits for the next run, neither cleared nor green;
the measured red steps are searched. An interrupted probe leaves a receipt without a verdict.
A repeated request measures again and retains the interrupted receipt
when it saves the replacement. Stop the active measurement with
`systemctl --user stop nts-full-check-gate`.

The landing receipt names the checked commit and tree, actual outcomes and
coverage, environment identity, producer profile and binary identities.
It is durable before main advances and survives pruning of the original
logs. Samples and narrowed selections leave the full corresponding step
owed. The core's own summary combines imported and fresh results, preserving
their origins and the pending or accepted record notices. Its CPU accounting
separates newly executed work from the original cost of imported outcomes.

The canonical PATH comes from the shared toolchain-directory resolver and
the fixed system directories. The gate selects the pinned Node and declared
toolchain directories before system commands. Launcher-added directories
are discarded. A required command available only through a launcher's PATH
is a missing host capability, named by the check.

The landing and core build tests through the same `nts-dev` profile, so an
exact landing workspace test verdict satisfies the core's test obligation.
The environment contract names that sole test profile and the receipt retains
its producer profile. Fresh consumers and records pins prepare the release
compiler at their measured commit.

Culprit probes look up evidence for the actual measured commit, including
any pending reverts applied to it. Imported outcomes are that commit's own
observations. Fresh confirmation of failing steps still executes those
steps. The core's wall backstop follows a compatible executed plan, so a
short reused run cannot supply the allowance for a later complete run.

What follows from a run:

- **Green core:** the commit is marked `verified` (a branch of that name,
  pushed). Recordings, benchmarks and anything that needs a known-good
  compiler use `verified`, not the tip of `main`.
- **Red.** The culprit search captures the tip of `main` at entry and
  measures the failed steps there with pending culprits left in. A green
  result ends the search at the measured pin even if main has advanced.
  A green at a commit newer than the original red records a fix forward
  with the aimed steps, measured commit and probe receipt. The next full
  core checks current main, and only a green full core advances `verified`.

  The search bisects the first-parent range from the last green commit
  (`verified` for the core) to the starting tip. The initial probe extends
  the original red run's range only if the new tip extends that history and
  every still-red step has the same known failure identity. A partial fix
  narrows the search to the remaining red steps. A known identity change
  holds by name if the original red repeats. Missing identity detail keeps
  the original range and is named in the search log and finding. The finding
  names the actual searched tip, its candidate count and its measured run.
  A known identity change on any step takes precedence over missing detail
  on another. Census identity includes the sorted complete REGRESSED,
  CHANGED and MISSING verdict-detail rows with their case names and verdict
  changes. Progress, timing and run paths are outside that identity.
  Interop identity is the set of `<project>  FAILED` rows, which the step's
  `N interop project(s) FAILED` line must count exactly. A no-verdict row
  or a count that does not match gives no identity.

  Where a step's identity rows are stable subjects with no verdict or
  output detail (interop projects, tooling files, gate-inputs paths), the
  search aims at the red run's own rows. A probe that is red only on other
  subjects is green for it. A red probe whose identity cannot be read is
  skipped with its reason, never green. So is a probe, red elsewhere or
  passing, whose run skipped a target subject, such as an interop project
  on an unreachable machine. Census and framed rows carry
  detail that a later commit can change, so those steps bisect on the
  step's verdict. A step with no readable identity at the red tip does the
  same. A saved probe receipt with no identity for a failed step has it read
  from its run when a search replays it. A standing culprit recorded
  without the identity of an interop or gate-inputs step is judged again
  once its red run and its own red probe have one. If they share no
  subject, the culprit's record is cleared in the same state write as a
  task line naming the issue its finding reopened. If they share some, the
  shared rows become its recorded failures. Tooling is not judged again:
  a range may rename its files, and only a search follows the renames. A
  re-judge only completes or clears the record; it queues, withdraws and
  makes no revert.

  A candidate whose searched steps gave no verdict (an INSTRUMENT step, a
  target subject left unmeasured) is skipped, as `git bisect skip` does.
  Its receipt is kept with its contract: the line (base and revert
  composition with its scope), the steps, the count key and the tooling
  files. A search that runs again after a controller restart, a yield or a
  displacement replays the skip only under the same contract, and measures it
  again under any other. An interrupted or held probe is no skip and is
  measured again. Skipped candidates between the last green and the first
  red are taken as one block, from the lowest to the highest. The next probe
  is the middle of the larger open gap beside the block, so a run of
  unmeasurable commits costs a logarithmic number of probes. When both gaps
  are empty, the search ends as a range for a person: the task line names
  the range, the unmeasured step and its reason. Nothing is reverted or
  reopened.

  An open wide search looks at main again once the wide minimum gap has
  passed since its last look: its start, or its last tip check. A start
  with no recorded look counts from its red run. The look runs when the
  search is entered and at a probe boundary. The commits since the last
  look are judged per searched step by the owed rules. The reached steps are
  measured fresh at main, as it is. A step that completed PASS in that run
  is fixed forward there and leaves the search. Reused, held and interrupted
  results do not count, and neither does a run with a target subject
  unmeasured. The log and the search's result name the tip run. A step that
  is red, unmeasured or unreached goes on from the pinned range with every
  receipt kept. A search whose steps are all fixed forward ends with no
  culprit. A fixed step's run is a green boundary for later searches, never
  a green run of the part: the next wide run measures the step as always.
  The check is saved before it measures, so a restart adopts that probe and
  never measures it twice.

  The selected range, its revert composition and the starting tip's
  failure evidence stay pinned through reach filtering, bisection and proof.
  The culprit must measure red and its first parent green on their respective
  clean lines. Historical observations retain their original run provenance
  and are keyed by base commit, sorted revert composition and step. Ordinary
  probes can reuse those observations in a later cycle. Fresh confirmations
  still execute. The historical proof stays valid when main advances, for a
  core or a wide culprit still on main. The controller judges what landed
  after the pin per failed step, by the owed rules: a commit whose reach is
  unknown reaches every step. If any landing reaches a proved failure's
  step, it probes the reached steps alone, once, at the captured newer tip,
  narrowing tooling to the named test files. A step green there is fixed
  forward and keeps that run as a green boundary for the measured subjects
  in later searches, until a full green run of its part reaches it. The
  other steps keep the historical proof: a red, unmeasured or unreached step
  is reverted on it. The revert's message and the culprit issue's comment
  name the pin, the red and green pair, each commit since the pin with the
  steps it reaches by the owed rules, and the recheck run that decided the
  reached ones. A recheck interrupted by a controller restart resumes from
  its saved tip and receipt. Further landings
  during that probe do not start a new probe or a new bisection. The controller
  composes the inverse at current main and records that base alongside the
  original run evidence. The landing publication lock keeps main current
  through the durable write of a conflict decision. If main has moved by
  publication, the controller retries applicability on the new base. A
  published conflict leaves the culprit standing for a fix forward. The next
  full core owns the new tip's verdict, and any ensuing search takes out
  pending reverts before attributing the remaining red.

  An essential fix on a separate issue carries the Git trailer
  `Fix-forward-of: <full culprit SHA>` in its commit message. The author adds
  it by hand until the landing check supplies it. Once the linked commit is
  on main, the controller searches any remaining red. A landed commit naming
  the culprit's own issue also releases the wait. Blockers waits apply to the
  proved failing cases. Other failing cases are searched, and a measured fix
  commit bounds that search for the cases it shows green. A retained run can
  show that the awaited cases recovered even when a legacy fix had no trailer.

  The full check reverts a still-red culprit, and re-landing it with a fix is
  a task again: the issue the commit names is reopened, with a comment
  that gives the red steps, their logs, the search and the revert. A commit
  that names no issue leaves a task line in the full check's status, for an
  issue. The controller saves the culprit decision and exact revert before
  submitting or withdrawing it. Recovery uses that same queue action.
  A revert the landing check refused, or that was withdrawn, stands its
  culprit down to await a fix forward. When the refusal was the revert's own
  fault and the full check's composition has since been fixed, an operator
  asks for it again with `node tooling/full-check/service.ts
  --recompose-revert <refused revert>`. The command checks, and the controller
  checks again when it takes the request at its next cycle, that the culprit
  is still on main, still held by the full check with no other revert queued
  or reserved, that the landing check's answer for that revert is `refused`
  or `withdrawn` (a held revert the controller recomposes itself), and that
  no fix forward has landed. The controller then recomposes the revert on
  newest main, saves it as its decision and submits it through the same queue
  action, and tells the culprit's issue. A refused request becomes a task line.
  The revert passes the landing check like any change, with one route of its
  own. A count driver change settles each native count approval at accepted
  main's driver identity (native counts, above), and an automatic revert
  cannot.
  A commit counts as a full-check culprit revert only when it carries the
  controller's `Full-check-run` and `Full-check-step` trailers and its tree is
  accepted main's with the named culprit's diff reversed, verified from the
  trees, never the message. That inverse has one exception, shared by
  composition and verification (`revertTree`): a record file whose absence
  the records check lists as pending (oracle counts and memory censuses,
  `tooling/records/pending-when-absent.ts`) that the culprit deleted stays as
  main has it, absent unless recorded again. Restored, it would carry its
  source identity from before the culprit, which the records check rightly
  refuses as foreign; absent, its case stays pending. Every other path is
  reversed exactly, so a revert that carries any other change does not verify. Such a revert passes `benchmark-identities` and
  names each approval it strands at the reverted identity, with its decision,
  issue and remedy by verified's driver: usually a re-base, since verified
  never passed the culprit. Native counts stay red on those rows until the
  reopened culprit's task gives that remedy. The same diff without the
  trailers, or a claim whose tree
  does not verify, is an ordinary change.
  Each public notification is claimed in state before sending. A controller
  interrupted during the notification leaves a task to check whether the
  issue was told and reopened. When that part goes green with the commit
  still in, it was no culprit: a revert of it still waiting to land is withdrawn.
- **Task lines stay open until answered.** Status names each unanswered task
  by its stable ID. An issue number or a named reason closes it; the same
  acknowledgement is idempotent, and a conflicting answer is refused. Open
  tasks have no age or count ceiling. Answered rows remain in state history
  for thirty days, with retention decided from the cycle's supplied clock.
  Answer writes share the state file's lock with controller publications,
  which preserve answers received during a run. A retained publication
  sequence distinguishes expired reports from new unpublished ones, so a
  snapshot taken before an answer cannot reopen it after its history expires.
  The controller imports the
  old state only before its versioned state path exists; older processes
  keep writing their old path. The answer command refuses until the new
  controller has published that state, so it cannot freeze an incomplete
  migration while an older run is still in flight.
- **What can be wrong on `main`, and for how long:** only a heavy suite's
  result, and only until the full check finds it: within about an hour for
  the core, and at the next eligible idle run for a wide step. A build or unit test that a
  change can affect is never broken on `main`, because the landing check
  runs it.

## Records

The records say how each test case fares on each backend today. They change
in two ways:

- **The full check writes them.** Nobody records by hand. When a case gets
  better (wrong answer to refusal, refusal to pass), the full check updates
  the record itself and lands that update. It records after the green run
  of the part whose checks hold that record, the core or the wide steps, and
  only what those checks listed: each pending case and accepted change, by
  the record its line names.
- **A records run lands by case.** It records at its green run's commit,
  which `main` has moved past by the time the rows land, so what it wrote is
  a delta, case by case, and `main`'s own `record-pending.ts --apply` merges
  it onto the newest `main`: a row goes in only where `main` left that case's
  row as it was and the case is still the one measured. Every other row is
  said, and waits for the next records run. A records commit the landing
  check refuses or holds is applied again on the newest `main`, a few times
  at most, and then is a task; while it waits, that part records nothing new.
  Before a green run starts recording new rows, the controller refreshes the
  previous records commit's landing answer. A commit that landed or was
  withdrawn during the run settles in that cycle, through the same rules
  used at cycle entry.
  At landing replay, a full-check records submission's oracle shards are held
  to the same fixture and generator source digests at the measured commit and
  the new base. A changed fixture's shard edit is dropped and named as left
  pending; other records still land. If no edits remain, the submission is
  withdrawn. Ordinary task commits retain their fixture and record edits.
- **A proved core regression in a records commit is repaired by shard.**
  For program oracle shards, the full check uses the culprit and green
  parent's observations to identify the rows responsible. A partial coverage
  loss names the affected fixture in its failure identity. Historical probes
  that measured an aggregate ceiling assign its remaining room in fixture-path
  order across the affected backends. The full check restores the
  parent versions of the shards that fail and leaves the other records
  applied. If the observations cannot attribute every failed step, or a
  selected shard has changed on main, it holds the revert and names the
  reason and proof logs in status. Landing replay checks the shard again
  against the newest main before applying an owned scoped revert.
- **Withheld oracle shards stay pending.** The controller remembers them
  across restarts and filters the recorder's immutable delta until a row
  qualifies as a replacement. The controller writes a full-check task line
  for each withheld shard with its fixture, exact shard path, owner, failed
  backends and proof logs. Status also lists the hold's
  age. The latest source change's sole named issue owns the row. When that
  change has no unique issue, the coordinator assigns one by answering the
  full-check task line with `--issue`. The controller comments once on the owner issue and
  reopens it using the culprit notification route. Acknowledgment by itself
  leaves the row withheld. A new measurement can submit a replacement when
  its fixture or generator identity has changed and matches main, or when a
  newer fix naming its owner issue is active on both the measured and accepted
  lines. Inverses suppress their targets, including targets named by an
  abbreviated commit ID. An inverse contributes only through its effect
  on the target. When a submitted
  shard depends on an owner fix, its records commit carries that
  requirement. Replay leaves the shard pending if the fix has
  been undone at the landing base and applies the other edits. The hold
  clears when the landing receipt and main show that the qualifying shard
  landed. A skipped, dropped or withdrawn shard keeps its hold.
- **One records run is one transaction over its families.** Families record
  in the table's order in one tree. The run keeps its own write ledger: each
  record path it changed from its committed bytes, with the bytes it left.
  Later families treat those content edits as rows of the same delta, not as
  source edits; a path already dirty when the run first touched it, or changed
  after the run wrote it, is not in the ledger. At apply, a row derived from
  committed sources that another ready row of the same delta changes is
  skipped with that path named, and the next records run takes it up. A family
  whose pending, source or source-digest question fails is its own counted
  problem: the run is red, and every other family still records and applies.
- **An oracle past its own CPU or resident bound has a budget row,** with
  the phase, bound and observed stop, and no invented count. Checks retry it
  and print it loudly. A completed count is an improvement; replacing a count
  with a budget is red. The records pass refreshes a budget after a completed
  check requests it, or its case, Node, producer or bound identity changes.
  A refresh always measures afresh; it reuses no failed execution or count.
  Persisted budgets use version 2: phase, outcome, bound and signal only.
  Per-run CPU readings and error text remain in raw evidence. Budget producer
  identity binds runtime recipe and package content, independently of installer
  implementation provenance. An unchanged classification keeps its record bytes.
- **Getting worse is red.** A case that passed and now fails, or a refusal
  that became a wrong answer, makes the full check red, and the culprit is
  reverted.
- **Records list what does not pass,** by kind (refused, wrong answer,
  abort, timeout), not a transcript of every case. A passing case needs no row.

The fast `records` check classifies the oracle record's identity inputs.
It checks source existence, a source digest wherever the row carries one,
and the normalized workload declaration against the current tree. Explanatory
reasons and formatting do not change that declaration. A changed input makes
the retained record red: the change deletes its fixture record, which makes
it pending for fresh recording. A measured row carries no body-only digest,
so a function-body edit alone keeps its population promise. The check names
the remaining identity inputs that require native plans instead of claiming
to have validated them. A measured row's driver digest is recording provenance,
not a freshness key: every execution checks its complete generated count.
Budget revision separately schedules refreshes.
Missing fixture records appear in the shared pending format, so the controller
starts the core recorder even when no other suite requests those fixtures.

A whole program (a source with no case to call, such as a launch row's
`case.ts`) is pending only after its compile-time declines. A module-scope
statement lowering cut, or a host the deterministic harness cannot run it on,
is decided by the compiled program alone, and no row can change it. So the
check declines it in the same words before and after its `program` row is
recorded (`whole_program::compile_time_decline` in
`tooling/differential/src/whole_program.rs`). A newly added whole-program row
with a cut is therefore red at its own landing, unless it is listed with its
refusal and owning task (a launch row in `LAUNCH_DECLINES`,
`tooling/gate/verdict-policy.ts`). Otherwise the first red would be the records
commit after it, and the culprit search would blame that commit.

A source with cases to call that no row names yet is pending as well, but its
compiled program still runs (`compiled_alone` in
`tooling/differential/src/lib.rs`); only node and the count promise wait for
the records run. A runtime decline, a call with no compiled binding, an abort
and a timeout are decided by the compiled program alone, whatever node
answers, so the pending report carries them as its `compiled` run (check
report version 5). A compiled run that stopped before every case is sorted
as a recorded run's stop is (`decodeCheck` in
`tooling/differential/check-report.ts`, then `runCheck` in
`check-command.ts`): a case past its CPU allowance (a `runaway` stop) is a
`TIMEOUT` verdict, red as a recorded timeout is, and any other supervisor stop
(`hung`, `tooling-setup`) is an instrument hold, not run rather than judged. The
llvm, llvm-rc and jvm examples steps judge the rest as they judge a recorded
run's (`exampleVerdict` in `tooling/differential/backend-examples.ts`). An abort
fails unless it is allowed by name. A partial fixture's missing bindings can
be covered by matching prepared refusal roots within the fixture's limit in
`tooling/gate/example-refusals`, shared with C. Other partial coverage has
allowances by fixture, kind and bound in `tooling/gate/verdict-policy.ts`.
Losses outside those allowances carry the failing fixture's identity into
culprit proof. A smaller loss prompts a registry or policy update. The C examples and
rc steps, besides those stops, fail a pending fixture when every case declined
or its compiled run aborted, including an abort after every answer. A completed
abort has the same failure identity as the same abort with a record. A pending
fixture with no such fact stays pending, and none counts toward the agreement
floor before its record. The partial verdict applies as soon as the compiled
run reports its declines, including when the landing's cost estimate defers
the examples step to the full check. Registered and unregistered partials are
visible in the log.

The landing tree check `benchmark-identities` uses the compile recorder's
`--check-identities` mode. It computes each benchmark's resolved options,
roots, sources and local data, plus the existing compile-driver key, and holds
all three backends' compile rows to those identities. It invokes no compiler,
linker or workload, requires no compiler binary and publishes no records.
Missing new cells are pending; changed source or driver identities and missing
recorded cases fail. Compiler source and binary identity are provenance, not
row validity: a compiler-only edit keeps current rows current. Measured compile
outcomes remain the responsibility of `benches` and the full-check recorder.
The same check holds the native count acceptances to the count driver
(`tooling/bench/count-driver-identity.ts`). It lists the driver's committed
paths at the candidate and, through the accepted-revision owner, at accepted
main. Equal listings pass without running a tool. Otherwise it computes both
driver identities under this host's clang and perf, so only a committed driver
change can fail it, and names every acceptance still at main's identity
with its remedy: retire or re-base, by the driver recorded in verified's
accepted snapshot rows (native counts under the full check). An empty snapshot
uses the verified listing under current host tools and names that fallback.
An unavailable or inconsistent snapshot names both remedies and the reason.
A verified full-check culprit revert passes instead and
names each acceptance it strands with the same remedy (see the culprit search
under the full check). An acceptance at any other identity is the full
check's to judge. An unreadable accepted main fails by name.

Benchmark run updates are independent by case. The recorder publishes each
completed pending row and accepted update before reporting another case's
failure or incomplete observation. A recorded regression keeps its old row,
an unmeasured case stays pending, and the batch keeps its red or held result.
The controller publishes audited delta rows even when a recorder exits with
a problem; one recorder cannot discard another's evidence.

The memory census is an observation family, not an outcome ratchet. A home
change is neither better nor worse. A record whose source or static producer
recipe changed is listed pending for a new observation after landing; it does
not make the check red. Malformed, forged, internally inconsistent, corrupted or foreign
records remain red. Only an unchanged observation from accepted main may use
an older identity to request refresh; a new or edited row whose source or
recipe identity disagrees with the tree is red, even with a matching payload
SHA-256. Each canonical memory-group program owns one JSON record under
`results/memory-census/`. The full check writes requested records independently
through the ordinary per-case delta transaction. A landing's records check
validates structure, identity and integrity only; it does not run the compiler.
The records check lists a missing or stale observation as pending. A current
row whose compiler provenance is unknown or differs requests native refresh:
`refresh requested: <family>: <program> in <record>`. The shared parser and
full-check controller treat this line generically, separately from missing
rows and accepted outcome changes. Refresh-only green logs start a records
unit. The census family uses `pending` for missing/stale rows and the existing
`refresh`/`refreshLine` hooks for current rows needing rederivation.
A record for a measured case also includes joined C and LLVM measurements
produced by the native census build. Each measurement binds the backend's
static manifest and runtime rows to the harness-selected call and its Node
checksum. The writer validates every site and reconciles the allocator totals
before publishing the observation. The measured population and call contract
are specified in the [memory census](foundations/memory.md#the-memory-census).
A row already measured with the known current clean pin, with matching source,
recipe, compiler commit and actual binary digest, requests no redundant refresh.
The pin must name the tree's current source revision; an old sidecar cannot
suppress requests while the new compiler is still waiting to build.
An unavailable or unpinned compiler remains unknown; the tree-only records
check never builds a compiler or trusts an earlier target binary. The recorder
receives its known green-run pin through its prepared environment. Requested
rows are natively rederived and differing observations replace their rows,
without ranking homes. An observation never changes a better/worse verdict.
Identical projections retain their bytes and original compiler provenance.

Its selection identity binds the census version, the program's actual inputs
and the instrument's own static recipe. The shared Program input owner derives
the selected roots, resolved source and JSON imports, ambient types, package
goals and inherited configs from the real project, using the benchmark's own
config or the shared generated-project recipe. No compiler/runtime tree or
hand-picked namespace approximates these inputs. Each records check or recording/apply
transaction reads each program once through that owner. Its detached facts are
revalidated before reuse, including failed lookups; no persistent Program cache
is introduced. The static producer inputs
are `compiler/core/src/hir/memory.rs`, `memory/report.rs`,
`memory/census.rs` and the CLI's `src/main.rs` and `src/arguments.rs`. The
records recipe is the census writer, its family, the shared benchmark project
recipe, the census workload driver and the shared benchmark workload selector
in `tooling/bench-workload/src/lib.rs`. These exact inputs are declared once by
the production owner and are staged through `copyModuleClosure`.

The census reader has no declarative benchmark Program input reach in the owed
graph. An imported file outside the case can therefore change without selecting
the census check at landing. Each green core still requests native rederivation
where the current producer is unknown or differs, and census observations
decide no better/worse verdict.
Benchmark Program declarations belong to the shared `projectMembers` owner;
recording identity reads do not provide that declarative reach.

Compiler commit and exact binary SHA-256 are provenance, outside the source
and recipe selection identity. They suppress a redundant native refresh only
when the current clean pin is known and matches; they decide no verdict.
A writer requires a clean compiler pin
whose recorded binary digest agrees with its bytes. The core records run
rederives requested censuses after a green core, which keeps observations true
across compiler changes. An identical projection retains its original bytes
and provenance; a differing projection replaces it without ranking homes.
The observation also records its JSON SHA-256, source URIs and content digests.
At delta application, selection identity and canonical group membership are
checked again. The record envelope's version is independent of the census
wire version and changes when its fields or meaning change.

## Benchmarks

An agent's evidence sitting uses `nts-bench --sitting <dir>`, with a fresh
`~/.cache/nts-scratch/<N>/sittings/<id>/` directory outside the repository.
It retains sealed JSON and `full.md` through the ordinary measurement,
validation and renderer, and commits nothing. Cite its path and SHA-256 in the
record. A sitting identifies itself in both outputs and cannot be published.
This replaces running a published run and dropping its results commit. The
nightly command omits the flag and continues publishing official records.

Benchmarks run nightly on `verified`, on the CPUs reserved for measurement
(4 and 5), and produce the report with every row and its ratios. A
regression becomes a task.

Build details travel with each completed row, including failed builds and
journal recovery. External build stages retain exact waited user and system
CPU from the shared child-rusage owner, including waited descendants, while
case-bound remains their only CPU and inactivity supervisor. A bound kill
may prevent final waited accounting; that stays unavailable, with the last
own-CPU sample separately labelled "sampled at bound" and the failure reason
retained. Sequential nts capture, preparation and emission retain only the
calling thread's CPU, explicitly excluding shared checker CPU. These build
observations do not decide throughput verdicts. Old immutable run records
without the optional versioned build details keep their original shape.

**Rows belong to foundation groups.** Each foundation page's `Rows` section
is the canonical declaration, naming case names and never numbers.
`nts-bench --group <name>` measures exactly one group's rows, and
`results/benchmarks/full.md` shows each group together with its standing
against the bar (node and Bun JIT at 0.8x, Bun AOT and ScriptC tied or
beaten). A row no page names is listed as ungrouped. A foundation task's
review covers its whole group, not one row: a part that speeds one row and
slows another in its group is seen in the same sitting.

**Counting compares before and after without the lock.**
`nts-bench --count [case ...]` (also `--count --group <name>`) prints each
selected row's net instruction counts per column; `--out <dir>` builds in a
directory of its own, so rows count at once, and `--counts <file>` writes
each row's structured counts, one JSON line a row, for the full check's
`native-counts` step. One shared count driver
chooses fixed work from an instruction-count probe that grows until its net
is ten times its own empty window, warms one process (a JIT column's by at
least 1e9 instructions), counts three empty
windows and two work windows in it (a JIT column's after one discarded
priming window), and subtracts the empty windows' median. A count whose nets are not ten times their spread is taken again
larger, as is a JIT column whose second work window does not drift from
its first as its row's AOT executable's does over the same operations
(`tooling/bench/README.md`, counting mode).
Neither the chosen repetitions nor the subtraction depends on wall time.
The counter runs on any CPU outside 4–5.
It takes no measurement lock and publishes no run record, so agents count
in parallel. The header reads each column's observed repeat range from
`results/benchmarks/count-bands.json`, written by
`tooling/bench/count-bands.ts` from a complete cohort with its provenance.
A move inside that range is unresolved. A JIT's tiering can move outside a
previous cohort's range, so its spread is informational in the real wiring
test; native columns still have a tight repeatability check. Supplied-count
tests prove the classification without making a landing depend on load.
Count claims use the native nts columns; a JIT column's range describes its
cohort, not a limit for before-and-after claims.
Timed rows still come from a
locked session on CPU 4 and keep the wall-time floor below.

- **A measurement waits for CPU 4 with its sibling 5 idle, and for nothing
  else.** Gates, landing checks and agents' work run on the other CPUs and
  never hold it; every row records the machine's load and free memory beside
  it. `tooling/gate/with-lock.sh` admits a run, and nts-bench marks a row
  whose reserved core another program used.
- **Due from the nightly slot until they run.** The slot makes them due on
  the newest `verified`, regardless of daytime wide runs, until they run or the
  next nightly slot replaces them. A night waiting for a wide probe can carry
  across one slot and share its attempt with that slot. If the probe still runs
  at the following slot, that slot replaces the carried night and status names
  the night that went unrun. A slot that comes while a night's run measures
  waits for it. When the previous slot ended without a measured
  record, benchmarks on the newest `verified` start before the controller
  starts another core, wide or records run. A running run finishes; culprit
  probes keep their rank. At a wide search's probe boundary, a due
  culprit-search-ranked core goes before the benchmark. The overdue state
  survives restarts and unsuccessful attempts, and clears only when a record
  is measured. A stored due slot after
  an unmeasured prior night derives a missing overdue marker on read; explicit
  markers are preserved. Controller start order changes no memory rank: landings never wait for benchmarks, and a stale
  core keeps its culprit-search rank. Once the benchmark unit starts, core
  and records continue beside it; wide waits for its measurement.
- **A session ends with its own outcome.** Its seven-and-a-half-hour observation
  budget includes admission. At the budget it stops its measurement unit,
  retains every completed row, names the cases not reached as `NOT_RUN`, and
  ends the night without restarting. The partial immutable run keeps its
  observations without replacing the newest complete run in `full.md`.
  The containing unit's eight-hour guard bounds a runaway, including finalization.
- **Only a record counts.** A held measurement lock queues the nightly attempt
  through `with-lock --wait` at full-check priority within its observation
  budget. A higher-ranked sitting goes first; release admits the queued night
  without a new controller request. A wait that exhausts the budget ends
  unmeasured with its refusal reason retained. Other admission refusals leave
  benchmarks due for a later attempt, keeping the log, outcome and reason in
  status. A run whose unit
  stopped before it finished (stopped, killed, or past its eight-hour hang
  guard) is started once more, then the night is a task; only a run that kept
  a record counts as measured, and the full check's status says what stopped
  one.
- **Own-best history must cover the current measurements.** The report header
  and full-check status show established/total per backend. The denominator
  includes rows eligible for own-best (not spoiled) with a verified, rankable
  backend/comparator pair in the current run; the numerator includes those with at least one compatible prior pair.
  Below 80% is red; no eligible rows is unavailable, never green. The nightly
  reader creates a task for red, unavailable or missing coverage, independently
  of slower rows.
- **A record lands on the newest `main`.** The run measures `verified`, which
  `main` has moved past by the time it ends, so its record is published on
  the newest `main` by `main`'s own renderer (`tooling/bench/run-record.ts
  publish`), and that results-only commit is followed as a records commit
  is: published again on the newest `main` after a refusal, a few times at
  most, and then a task. One night's run is in flight at a time: a night
  measures once the last run has landed or been given up.

Timed own-best history requires matching comparator digests, versions,
commits and recipes (the files and flags a comparator runs under). A timed pair is SLOWER when the ratio loss crosses its allowance and
the backend's time increase crosses its own allowance. Other ratio losses
remain visible. An across-comparators timing verdict calls for counts and
paired timings at the relevant revisions.

### Rust test builds

`tooling/gate/test-profile.ts` constructs and executes every Cargo test build.
Its `workspace`, `inner`, `frontend` and `doctests` routes select the complete
workspace, explicit crates, the frontend's ignored native invariants, and
rustdoc respectively. Contributors use `node tooling/gate/inner.ts --no-agree`.
It seals the canonical oracle environment, builds a fresh compiler, sets
`NTS_BIN` and admits its heavy phases. Its tests are the gate's own `tests`
step, the workspace replay, narrowed by `NTS_RUST_TARGETS` to the targets the
landing's reach selection owes
([`tooling/gate/inner-selection.ts`](../tooling/gate/inner-selection.ts)):
`selectRange` over the merge base and the tree's work, uncommitted work
included as one unreferenced commit, read through
`rust-target-reach.ts`'s `owedRustTestTargets`, the landing's own derivation.
The selection runs beside fmt, clippy and the build. One that fails, or runs
past its bound, runs every target; a change it owes no `tests` step runs none.
The shell frontend step, the workspace replay and the doctest step call the
same invocation owner. An executing `inner` route invocation without prepared
capabilities refuses before Cargo starts and names the contributor command.
Compile-only `--no-run` invocations need no runtime preparation.
The admitted compiler preparation builds selected doctest prerequisites in
that same target and `nts-dev` profile with the doctest route's `-- --list`
mode. It compiles Cargo libraries
and dev dependencies while rustdoc only lists examples. The executing doctest
step requires the successful build receipt for its working directory, selected
crates, profile and target. Cargo's freshness check validates current inputs;
the first non-fresh artifact stops the Cargo command. A doctests-only
selection prepares those prerequisites without building compiler binaries or
reporting an unselected build step; its doctest result retains preparation evidence.
Pinned runs and landing prepare them inside their existing shared build
lifetime. Direct selections use that same admitted build owner before taking
step scopes; retries retain the receipt. The scheduled build and doctests
reuse the prepared artifacts. A selection without doctests performs no
doctest preparation. The
build is admitted by statfs on its target's filesystem.
The complete seal verifier is a node-only leaf, `differential/oracle-seal/main.ts`,
so checking preparation adds no launcher dependencies to the Rust test steps.
Rust and TypeScript oracle consumers require that inherited sealed image;
neither launches a dependency producer when it is absent. A missing seal names
`inner.ts --no-agree` or the gate route. Acquisition and resource controls
belong to the tooling producer fixture, which executes from its own staged
Git source. Staging and production fences never become Rust-test reads of the
real repository. Git-fence descriptors consume their owner's indexed candidate
population and its ignore/attribute controls, without executable placement.
Standalone oracle command entries use `withPreparedOracle` at their boundary.
It takes their admission, creates the canonical run and uses the same sealing
owner as the gate. Resolver state belongs to the entry's own temporary, with
its root identity and live owner birth pinned independently of the dependency
image. An unsealed sibling acquires a fresh scope. A valid inherited seal for
the same source consumes the parent's exact live scope without closing it.
Completed holder metadata is terminal evidence, never a reusable live session.
For another source, preparation treats the parent's image as a candidate inside
the owned handoff. Matching producer, lockfile and validated installation inputs
reuse that existing immutable image under a handoff bound to the new source;
otherwise preparation builds an image as usual. Reuse neither rewrites the
parent's records nor changes its image or resolution-helper lifetime. Seal
version 2 binds source and revision as well as image identity; both TypeScript
and Rust readers refuse an older shape by name. Commands that
read ambient environment values re-enter once with the complete sealed
environment; callbacks can instead receive it explicitly. The command lifetime
drains children and newly acquired resolution services before releasing its
admission, temporary and complete entry run on every terminal outcome. Internal workers remain consume-only and validate
their sealed-parent handoff. The host audit inventories command entries and
shell Node invocations and refuses consumer reach without one of those owners.
Report decoding and identity readers import pure leaves, independently of
execution and command entries. Modes that compute or compare an oracle-dependent
identity prepare before doing so, including checkpoint resume and report modes.
Usage, error and listing modes that compare no oracle identity do not prepare.
Each standalone entry validates and names its command options as source-owned
values. In an inherited canonical handoff, an option outside that entry's list
must equal its inherited owned value or refuse by name before admission; it
cannot silently become a default during preparation or same-source reuse.
Resolution services receive that exact planned environment. Their session
reports actual Node arguments and received `NODE_OPTIONS`; validation compares
those launch facts with the intended options. Token acquisition validates its
owned-value packet before requesting capacity. A later binding failure releases
and joins the granted lease before propagating the error.
The dependency image archives installation metadata and named workspace command
targets, together with the installed third-party packages. Importer directories
are not installation inputs. Workspace aliases retain their verified installed
layout but resolve to the selected live consumer closure in each oracle snapshot;
unread workspace implementations receive no runtime grant. A command-target edit
changes the installation identity because pnpm reads its shebang when linking.

The profile is `nts-dev`: no debug info, incremental compilation, overflow
checks and debug assertions. The owner validates the manifest, refuses
conflicting arguments or environment, fixes one checker per test process,
and keeps `--no-fail-fast`. Cargo's actual compiler-artifact reports must name
files below the selected profile and test artifacts must have no debug info.
A successful command without artifact evidence is an instrument failure.
Current-source Cargo invocations go through `tooling/gate/cargo.ts`. Both `config` and
`config.toml` must be absent from Cargo's working-directory ancestor chain and
its declared `CARGO_HOME`, before launch and after the child drains. A present
configuration or an unreadable observation is a named tooling-setup refusal.
Caller `--config` and working-directory overrides are refused. The complete
Cargo home remains a shared content cache, including its existing registry,
download, lock and garbage-collection state. Nothing is copied or relocated.
The same owner asks `rustup override list`, with the declared `RUSTUP_HOME`,
before and after the call. An override on a guarded cwd or any ancestor,
an incoming `RUSTUP_TOOLCHAIN`, or a caller `+toolchain` refuses. Unknown or
unreadable rustup output also refuses. Cargo-produced replay environment is
retained; the toolchain-override check uses the incoming caller environment.
The Rust test replay retains this guard through completion, including each
binary's supplied scratch root; Rust Cargo children must use a checked root.
Historical code is checked by its current parent: endpoint queries and pinned
run lifetimes use the same owner over their tree and supplied scratch roots,
before entry and after drain. A pinned checkout is checked again before any
historical code runs. The parent never rewrites historical code.
The shared source audit rejects direct Cargo test calls in other tooling,
including shell calls; isolated cache-pruning controls are classified separately
because they manufacture obsolete artifacts intentionally.

The local Rust input census uses
`node tooling/landing/check.ts rerun <id> --step tests --trace-rust-inputs`,
so it needs a refused or held landing that ran `tests`; it traces that step
at the caller's HEAD.
Cargo's artifact report binds each executable to its target source. Temporary
doctest executables run during the original Cargo/rustdoc lifetime; only
profile-owned binaries are recorded for the workspace replay.

`rust-runtime-inputs.json` binds Cargo source/name/kind identities to shared
reader rows. The structural Rust module owner retains module directories and
literal path attributes; every traversed reader needs a row. Compile-source
edges alone grant no runtime-byte authority. Unit and library-doctest routes
remain independent, including doctest-only libraries.
The Cargo metadata reader tracks conventional target discovery and README
metadata in the workspace packages. Conditional compiler, linker and JVM
paths are declared by the targets that probe them.

The wide `rust-inputs` step checks those declarations against what the tests
actually open. It runs the workspace tests once more under the file observer,
through `tests.mjs` and `test-profile.ts` like the `tests` step, and validates
every capture against the canonical graph (`rust-input-coverage.ts`). Each
attempt the validator cannot claim is then asked of selection as a change,
through `owingByReach`, which counts every rule but the every-change policy: a
tracked file must owe the tests when edited, a listed directory when an entry is
added or removed, any other tracked directory through a tracked file beneath it, and an
absent path a commit could add when it is added. A path that fails this is
named and fails the step. Present untracked bytes (installed packages, output
the validator could not attribute), absent paths the commit's own rules ignore
and absent directories crossed toward another lookup are reported, never owed.
An unclaimed test or doctest runtime endpoint on a tracked file in a tooling Cargo
package fails by name even if another rule owes that Rust target. The audit
runs in the full check's wide cycle on `verified`. The culprit search
attributes a wide red to the change that introduced the read.
The ignored namespace is the tracked `.gitignore` files' positive patterns
alone, as `git check-ignore --verbose` names the deciding one: the
repository's `info/exclude` and a user's excludes file are the host's, so a
path only they ignore stays owed on its addition. The observer follows every
descendant the tests start, orphans included, and records directory listings
and failed lookups beside opens. A trace sees only the reads its run makes: a
read taken only under another environment, host, OS or toolchain is unseen
until a wide run makes it, and is red at that first run. A
stale installation catalog owes every Rust target whatever changed, so it
answers nothing about reach and is refused by name. The step is wide, never a
landing's: its capture lives in its own temporary, in the run's registered
temporary under ~/.cache, which the runner admits by statfs before the step's
slots and memory (the step table's `ownTemporary`, above). The step proves
its runner admitted exactly that temporary, and the capture is removed when the step ends
whatever its verdict; `rust-inputs.coverage.json` in the run keeps the
decision. The step validates each capture while its binary writes it, so its
coverage ends about when its slowest binary does: `tests.mjs` announces each
capture over an IPC channel (`rust-input-capture-events.ts`) with the receipt
its replay was prepared under, and the step's coverage pool follows the
observer's pending file beside the tests, below their CPU priority, starting a
capture only while the step's live charge and the captures in flight stay
within the forecast the line admitted the step with (the tree's own peak, else
one borrowed from the machine's histories). The declared targets are read beside the tests too, and
neither they nor the pool's workers hold the step's instrument. Once the tests
end, the manifest's captures are taken in their order: one validated beside the
tests is kept when it is the manifest's own capture (the same raw, observer,
target, declarations, prepared receipt and finished receipt, which must be that
prepared receipt's replay) and its validation succeeded; a followed capture not
started by then, any other, or any capture never announced, is validated then
from its file. A followed capture still waiting for its close takes the
manifest's finished receipt; one the manifest has no receipt for fails then, by
its name, since no close will come. A disk-full failure of a validation is the step's,
never a capture's to validate again. A report binds its prepared receipt at its
start and its finished receipt at its end, so it is the same bytes whenever its
capture was read. After a red replay the step validates the manifest's captures
the same way and hands those validations, with the declarations it read, to its
separate reporter, which alone may publish a verdict: it validates only a
capture it was not handed, reads the declarations only if none were handed, and
decides. A signal to the step reaches `tests.mjs` and its replays, and the
trace is removed only once they have drained. Each producer has a bound to
drain in (`producer-stop.ts`): the traced Cargo build or a replay still running
past it is killed, as is `tests.mjs` past twice that, and the drain fails naming
it. An observer's image reader is joined after the observer, its only writer,
within a bound of its own. A trace whose producers `tests.mjs` did not join is
kept, and the step fails naming it. The pool's workers
have a bound to exit in once the session finishes, past which the session fails
naming their captures.
A local capture from `check.ts rerun ... --trace-rust-inputs`
holds Cargo's and each test binary's raw capture (`*.raw.gz`), the binaries'
prepared and finished execution receipts and their manifest (`executions.json`), Cargo's artifact
report, the doctest calls and the observer receipt, and no index. It is checked with `node tooling/gate/rust-input-coverage.ts <trace> <reports>`,
and decided again from its reports with `--reports <reports>`.

Selection consumes the same canonical graph as explicit post-run validation.
Its writer, mandatory derivation, delta source-key check and gate-inputs Rust arm
use the selector's clean committed-source owner and verified endpoint installation.
Gate-inputs passes that source's tree and revision explicitly through its graph
options and memo context; its non-Rust graph still observes the caller tree.
Ignored working outputs never enter the Rust key; the candidate record body remains independently
bounded and authenticated. The working-tree fence around a keyed assessment
(pending, mandatory check, writer and delta source key) is bounded by the
record's key: the declarations, content edits at paths the key observes, and
membership changes beneath a declared membership or byte/alias ancestor, and
Cargo input names. Structural changes also replay the key's typed filesystem
queries and compiler project matches against fresh committed-source answers.
An unchanged directory kind or identity grants no recursive membership reach;
a nonmatching addition leaves the Program query unchanged.
A tracked edit elsewhere, such as another record, is not a source change; hand
dirt on a declared input refuses, as does a HEAD that moves during assessment.
Gate-inputs, which has no key on its live path, fences the whole tracked tree
except the selector record. Its tool-written selector record interns portable paths
and consumed roles;
the key validates source bytes/modes, engine, Cargo and SDK identities, exact
typed answers, candidates, aliases and populations. Fast selection requires
bytes identical to an independently acquired accepted main blob and a current
key. The range selection owner acquires main's record blob once and passes it
explicitly to both private endpoints. Reuse requires the endpoint's record blob
to match and its working bytes to equal the bounded immutable Git body. Missing
trust is explicit, never discovered from a candidate ref or environment. The
trust blob is part of every memo key that depends on the record decision.
Landing's range controls exercise the real selector with one Rust crate and
its verified installation catalog. The wide `integrity` step owns the complete
source-population control through the exact tooling-test ownership table and
the ordinary scoped test runner; it is excluded from landing's tooling group.
Missing or stale accepted records log their kind/path, remain pending and
use a live projection. The full check refreshes pending records after landing.
The owed CLI's self-test and requested selection share one committed Rust-source
lifetime and trust context. Their JS graph still observes the working tree;
the Rust graph observes that committed source. The source fence closes and its
temporary drains before the selected work runs. Independent endpoints retain
their own graph and source lifetimes.
New record bytes require an actual rebuild comparison before gaining future
authority; malformed payloads and unverified stale candidates refuse by name.
The byte-bounded reader decodes untrusted material without acquiring a compiler.
Key validation replays project discovery through one lazy, closed native
parse-only session; it constructs no Program. Its identity hashes only the
path bindings referenced by the key, in canonical order. The complete path
table and selection roles remain bound by the payload hash and accepted blob.
Acquisition-only observations stay in the live snapshot for race and native-claim
validation; the shared selector role projection omits them before persistence.

Interned paths, roles and two fixed levels of ordered blocks use content-derived routing IDs, so a
new input cannot renumber existing references. Every ID is checked against its
row and duplicate IDs refuse; these short IDs grant no authentication authority.
Targets share blocks of block references as well as the leaf role blocks. Both
levels are bounded, preserve order and multiplicity, and cannot recurse.
The complete payload and key retain SHA256 authentication. The committed file
bound has headroom over the measured stable format; packed history growth,
rather than the uncompressed file size alone, determines this representation.

Stopped exec capture retains argv and environment under one combined kernel
string budget, with a separate per-string limit. Native storage grows only with
observed bytes and lives through serialization. The shared protocol owner
supplies native limits and finite hex-frame and raw row bounds. Raw
observation version 7 accepts these larger rows; older versions retain their
original row bound. Null, unreadable and truncated vectors remain explicit
facts; an unavailable environment cannot certify a child loader receipt.

The observer records attempted filesystem operations with fresh task image,
cwd and process birth facts. Continuing a notification establishes neither its
result nor a successful exec. Raw and attributed records keep outcomes unknown.
Doctest runtime ownership requires an actual image observation bound to the
recorded process identity. An input-free canceled exit may remain an explicitly
unattributed terminal fact; it grants no image or input. Simultaneously live
byte facts have independent bounded storage through serialization.

Coverage derives each attempt's attribution once, in memory, straight from
the raw: it groups the attempt's original pathname and descriptor subjects with
its notification identity, scalar arguments and actual cwd, and writes no index.
Pathnames retain their unnormalized spelling and pathname/dirfd argument
positions; lexical normalization cannot replace kernel component order through
symlinks. A cwd change updates subsequent anchors while preserving the source
already bound to that invocation. Actual image or argv changes remain distinct
observations, and an entered doctest is not entered again after a chdir.

A test binary's execution receipt identifies its compressed raw artifact by
digest and length; validation refuses a raw that differs from its receipt, and
the validation report's footer repeats the raw's identity and terminal status.
The prepared observer receipt identifies its executable, source digest and ELF
ABI. A coverage consumer authenticates both receipts against retained evidence
before interpreting platform flags. Missing or unsupported ABI evidence keeps
the interpretation unknown. Scalar open/openat flags describe only the requested
access; openat2's uncaptured structure remains unknown. Path-only and
directory-only descriptor requests grant neither a later enumeration nor a
content read, and temporary-file creation retains its write role.

Raw artifacts are compressed and published after their output owners finish.
The traced tests read only a raw's header and terminal record, in one streaming
pass that also hashes the compressed bytes, to write its execution receipt. The
coverage validator streams every bounded record once, and accepts the raw only
after checking its version, attribution, attempt count, native drain and
compressed-stream completion. Partial artifacts describe an incomplete census. An observation failure is INSTRUMENT and cannot erase a
completed failed Rust assertion or Cargo's failed compile or doctest outcome.
The census keeps the existing product and step bounds.

The decision report counts setup attempts and subjects discharged by a declared
input, literal argument or authenticated execution fact. It retains full
normalized details for every uncovered subject and unresolved probe. Its footer
accounts for retained and discharged subjects separately; the reader rejects
inconsistent totals. The raw stream, bound to its execution receipt, retains every
attempt, including those represented only by counts in the decision report.

## The machine

Every `.ts` and `.mjs` module under `tooling/` belongs to the single strict
project `tooling/tsconfig.json`. The existing `tooling-types` step also checks
the product projects declared by `tooling-type-projects.ts`, each under its own
platform declarations and strict options. Node host bindings have a checked-JS
project with `allowJs` and `checkJs`; WPT and ICU use their owning projects.
The JVM generation entry has its own project. The registry and read-only pending
discovery have no checker or oracle execution dependency.

The checker validates each project's settings, complete owned population and
Program membership. A removed project, an existing omitted module or a disabled JS
owner refuses before diagnostic counts can fall. Only the owner's no-entry
observation permits a deleted source to leave its inventory. New modules in recorded
projects start without diagnostics, so renaming a module with diagnostics
requires fixing those diagnostics. Records include zero-count inventories and
are keyed by project and module in `results/tooling-types/diagnostics.json`;
diagnostic limits may only fall. A newly registered project without a row is
pending and does not fail landing. After the green core run, the full check's
ordinary `record-pending` cycle writes its first measured row. The existing
writer refuses an increase in any established project or module. The landing
uses the merged candidate's fresh measurement for projects the full check
nominates and that remain pending. An inventory-only submission with no
generated changes is withdrawn.

Each project's measurement identity covers the compiler's actual input reads,
its options and population, and the checker recipe. A source edit is checked
again against the established limits; it does not reset them. The records delta
holds the same identity, so a changed binding invalidates a stale measurement
before application. The fixture base excludes its own tooling subtree, while
each child fixture still discovers its own sources. Product type defects are
recorded debt owned by their product tasks; checking adds no behavior changes.

Imported tooling modules evaluate synchronously. The test-host audit rejects
top-level await in runtime-imported modules and Worker entry closures; a
type-only import does not evaluate its target. A module that is also a command
uses `runAsCommand(import.meta.url, main)` from `tooling/differential/command-entry/main.ts`.
The shared entry owner starts its command only at entry, retains command-owned
diagnostics and statuses, and gives unhandled errors one stderr/exit policy.
It alone installs process signal handlers. Process-lifetime resources register
named closers through `registerCommandCloser`; explicit scoped owners still
close and await their resources before removing a report namespace. Cancellation
stops acquisition first, while transports remain available for workers' final
replies. Destruction follows reverse acquisition order and joins each resource's
completion even if starting its close throws. Signals, normal return and loop
drain share one terminal cleanup and one wedged-drain guard. A signal keeps its
conventional status; cleanup failures are named and cannot turn a failed command
green. An unsettled main drains its resources and retains exit 13 only if it is
still unsettled at actual exit. Explicit output completion drains resources
before flushing their final reports. A resource-owning command uses
`exitCommand(code)` for an explicit terminal transfer; it unwinds before the
same drain and flush. Its catches first rethrow `isCommandExit(error)`, so they
cannot classify that transfer as an ordinary failure. Resource-free immediate
exits retain their immediate behavior. A gate runner holds its tree lock and
publishes its terminal summary after broker, worker and started-job completion;
a cleanup failure is a non-green `scope_cleanup` result. The source audit checks
listener aliases and dynamic event names against the single entry owner, and
rejects resource owners that bypass the drain or swallow a terminal transfer.
Asynchronous fixture setup belongs in a test hook. Pure command entry scripts
outside Worker closures may use top-level await.
A leaf that an oracle preload reaches lives in its own directory with a one-file
`tsconfig.json`, so importing it never compiles an unrelated aggregate project.
Oracle producers derive emitted runtime modules from stripped imports and
re-exports. Both child bootstrap and completed-result publication use the same
closure compiler; result readers load no preparation or parser dependencies.
Each publication reads fresh source bytes, bounds its module map and releases
one parser lease before visiting another module. Canonical relative module
names and their hashes belong to the authenticated snapshot or result root;
the pinned bootstrap checks the bytes it supplies before a module body runs.
The Node harness's declaration and path helpers are sealed runtime source in
`oracle-node-harness.ts`, included in the shared execution inventory and native
identity. They use Node's strip-only transform and never enter a user Program
or discover a project config. Prepared consumers use the loader's authenticated
runtime export. Direct conformance probes use the same source through the
pinned Node's strip-only loader. The runner owns that choice and binds the
fixture accessor before loading a test. Non-erasable syntax refuses by source name;
the tooling strict checker owns the source's type checking.


- **An elastic pool of worktrees.** A task takes a free tree at the newest
  `main`, warm first: its build folder is kept, so the build is incremental
  rather than cold. When every tree is held, the pool grows by one while the
  pool's filesystem is at or above its disk floor; below it, after one
  reclamation, `take` says why and exits 75, so a scheduler waits and retries.
  A tree goes back warm when its task lands or is discarded, and the full
  check's hourly upkeep reclaims idle build output while keeping two warm
  targets; an unbuilt idle checkout is removed through Git.
  Agents do not make worktrees of their own. The shared checkout
  `~/Projects/nts` stays on `main`.
  The pool's `status --json` emits version 3. It skips target size scans and
  Git status reads where the branch or worker record already determines the
  tree's state, or the checkout is missing. In the report, null
  `target_bytes` and `uncommitted` values indicate skipped measurements.
  A measured clean checkout reports zero uncommitted changes.
  Text status reports the full measurements, as does
  `status --json --details` in version 2 JSON.
  A held task's worker presence says only who holds the tree: `pool.ts detach
  <branch>` records that the worker has gone without giving back the checkout;
  `pool.ts attach <branch>` and taking an already-held branch attach it again.
  Agent hosts call detach after their worker ends or parks, and attach before
  recovery/resume; a host that only reads status must attach separately. Hosts
  without these hooks leave trees attached. Detach is recorded at once and
  exits zero, even while the worker's processes still run: it decides no disk
  admission, and reclamation proves a tree unused before removing anything. A
  refusal that records nothing exits nonzero with its reason on stderr.
  The pool writes an atomic, branch- and worktree-bound `<slot>.worker.json`
  beside the tree in its version-1 shape (`attached` or `detached`), which
  every presence reader parses, including the code a culprit or wide probe
  runs at an older commit. Version-2 records are also readable. After each
  landing, including recovered landings and landings without a task branch,
  the landing service running on `main` rewrites version-2 records under the
  pool operation lock. The full check's hourly upkeep on `verified` also runs
  the migration. Both turn a pending detach into the detach it requested.
  The landing service logs a busy pool lock or a migration failure and
  preserves the landing's result. Missing state is the normal attached default,
  with no diagnostic. Corrupt, mismatched or unknown-version state protects it as
  attached with a named diagnostic. A branch changed by plain checkout without
  presence publication remains protected, with that cause named by the hourly
  count; no reader repairs it. Both JSON forms report worker presence as
  attached, detached or unknown. Resuming a detached or
  landed hold admits like a take and requires the tree resource lock: while a
  gate run or disk reclamation holds it, resume refuses with exit 75 naming the
  tree, before any change to its branch, checkout or presence. Taking or
  attaching an already-attached hold is idempotent, with no admission or
  publication, even below the floor. The task's Git branch, checkout and work
  stay held throughout. Ending the hold by reset or checkout removal also
  removes its presence record; a future-version record refuses either mutation.
- **Disk admission is statfs against a floor.** `tooling/gate/disk-capacity.ts`
  owns it: a job is admitted while the free space statfs reports on the
  filesystem it writes is at or above that filesystem's floor. Nothing is
  promised, claimed or forecast, and a request's own size never enters the
  decision; the floor is the headroom concurrent writers share. Each
  filesystem jobs write has one row in `DISK_FLOORS` with its floor and the
  low and high watermarks reclamation uses. The nearest existing ancestor
  supplies the device identity (`st_dev`). The declared mount for that
  device supplies the floor, and the reading reports the actual mount used,
  including a bind mount. A filesystem with no declared floor or an
  inconsistent identity is refused by name. Below the floor, admission
  reclaims toward the high watermark, then waits, re-reading statfs every few
  seconds with no `du`, and
  reclaims again at most every `RECLAIM_AGAIN_MS`. Builds (the landing build,
  `build.ts`, Clippy, test profiles, the inner loop) and run temporaries
  (`TemporaryAdmission`) admit the same way. A waiting request publishes one
  record in the capacity's waits file, with its owner's birth identity and
  cgroup, actual mount and device, its floor's anchor (the `DISK_FLOORS`
  mount), free bytes, floor and start time. A device number (`st_dev`) holds
  only within one boot; the anchor names the filesystem across boots. The
  full-check supervisor reads the candidate's own wait namespace and matches
  the owner to the run's cgroup. The run log names each owned wait when it is
  first seen, including when several waits overlap. Status and the hourly
  alarm use the oldest wait's receipt, whose largest measured holders come
  from the published census row of the wait's anchor and carry their
  observation dates. The census's own date and age, and `stale` past 26
  hours, accompany every wait reported while a census exists, whether it
  has a row for the wait's filesystem or not, and whether the wait is
  placed or not. The receipt's version-1 census evidence (the row's date,
  completeness and holders) keeps its shape; the census's own date and age
  are optional fields beside it, so a receipt crosses a handoff between
  supervisor revisions and either reads it, and a receipt without them takes
  the census's age when the wait began. A wait whose writer recorded no anchor is placed by this boot's
  device mapping; a device no floor maps is named, never placed on `/`.
  Historical waits with missing filesystem identity are labeled unknown.
  While a full-check candidate waits, the supervisor, which is main's code,
  reclaims on that filesystem with the capability its caller names (the
  candidate's own capability names none): the approved kinds only, under
  reclamation's own guards, on the filesystem's first wait and at most every
  `RECLAIM_AGAIN_MS` after. The production controller names the machine's
  pool for each supervisor it starts: the measurement unit's arguments, and
  the gate and benchmark build it runs itself. A test names a private pool.
  Reclamation reads unit and process ownership from the capacity's host
  observations, so a supplied unit view keeps what it shows a unit owns. A
  capability is never inferred from an absence: with none named nothing
  reclaims and the wait says "no reclaim capability", and the machine's pool
  under a fixture marker or supplied host observations is refused by name.
  The run log names each removal and retention, and the wait's report sums
  them. Admission reports once when first refused, naming what
  reclamation kept and why, and once when admitted. The record ends in every
  exit path and expires with its owner. Fixtures carry a private
  `NTS_DISK_CAPACITY` namespace with their resource capability; an absent
  grant never discovers the account's pool. While the landing target's
  filesystem is below its floor, the landing service sets aside only a change
  whose selection builds (`build` or `doctests`): it becomes a disk-held answer,
  holding no started job, and every other change lands past it. The
  service names the wait in its status and re-reads statfs every 30 s,
  reclaiming at most every `RECLAIM_AGAIN_MS`; held answers return at their
  original arrival once statfs admits. A culprit or wide probe at an older
  commit runs its own admission code: this code writes none of the claim files
  that code reads, and presence is in the shape its reader parses.
- **A full disk is infrastructure, never a verdict.** A command whose own error
  is ENOSPC (an error's code or errno, never a message that quotes another
  process) publishes a `disk-full` instrument through its command entry
  (`diskFull`, `DiskFullError`). A step or landing build that fails with no
  instrument is `disk-full` only on evidence: the strerror text ("No space left
  on device" in either case, "(os error 28)"; never the bare token `ENOSPC`,
  which test names and assertions carry) in the tail of its own output
  (`diskFullFromOutput`), which keeps the verdict it failed with. Its
  disposition is retry: the landing reruns the step once, after its
  filesystem admits again by statfs. A second `disk-full` holds the change by
  name, never retried again, unless only its output said so: then it takes
  the verdict it failed with, so a step that prints the text and fails for
  another reason is red after one retry. The full check reads such a step as
  the verdict it failed with: a red is measured again at the tip and the last
  green before any culprit is named, which is its retry once the disk is
  back. A `disk-full` an errno reported holds the full check's run.
- **An unanswered user manager is infrastructure, never a verdict.**
  `tooling/gate/user-manager.ts` is the owner of calls to the systemd user
  manager (`systemctl --user`, `busctl --user`, and `systemd-run --user`'s
  transient units), and the one place that reads a client's
  transport-errno lines, since sd-bus reports them in no other form. The
  launchers that go through it are the resident census and tooling slices
  (`tooling/census/worker-memory.ts`, `tooling/gate/scopes/bound-slice.ts`)
  and tests' units and manager calls (`tooling/gate/test-unit.ts`). A
  manager that did not answer is a `UserManagerError`, whose instrument kind
  is `user-manager`. A manager that answered and refused is the caller's
  failure. A call the manager cannot repeat safely (a transient unit's
  start: its payload may already have run) is asked once. Other calls are
  retried once. A test that launches a command with `spawnTest` supplies a
  fresh receipt grant on its direct child's descriptor 3. The command
  closes the grant descriptor before running and publishes only a typed
  owner fault. Unrelated descriptors stay open. The test verifies the nonce,
  uniqueness and failed exit, removes the grant directory and raises the typed
  error. Tests that inspect an injected fault's exit or own descriptor 3 can
  decline the grant.
  A tooling test file whose only failure is that error is
  held, and a step whose only problems are such holds publishes a
  `user-manager` instrument. A completed failure anywhere in the step keeps
  it FAIL, and any other problem beside the hold makes it `tooling-setup`.
  The landing runs a `user-manager` step again once, with the same
  selection, after the manager answers a liveness call within its bound
  (`USER_MANAGER_LIVENESS_BOUND_MS`). A second `user-manager` result, or a
  manager still silent at the bound, holds the change by name.
- **Pool transactions publish state, never scan trees.** The shared
  `nts-pool/.lock` protects only bounded authoritative metadata reads,
  generation comparisons, intent and presence publication, disk wait records
  and an atomic detach. Allocation walks, Git commands, process and unit
  ownership observations, checkout preparation, payload removal and
  reclamation-log finalization run outside it. Reclamation captures the
  monotonic generation, prepares its observation after releasing the lock,
  then compares the generation before its detach; a changed generation
  discards the observation and repeats preparation outside the lock, including
  a change whose bytes were subsequently restored. Bounded Git, ref and
  presence receipts of the candidate tree and the build policy also invalidate
  preparation. Generation and intents live only in the separate
  `.lock.state.json`.
  A reclamation intent names its root, unique token, PID and process birth.
  The tree resource fence rejects attachment and switching. Preflight
  validates presence, Git and physical identity outside the shared lock. The
  final transaction rechecks generation, Git/presence receipts and the intent,
  then detaches with one same-filesystem rename. A linked checkout also
  updates its two small Git linking files. The detach record is rendered and
  fsynced during preparation and atomically published in this commit; no tree
  scan or Git process runs there. A build afterwards gets a fresh target at
  the old path, outside the trash grant. A cross-filesystem or otherwise
  unbounded move is retained by name. Changed or unobservable ownership
  retains the target. Intents expire only when their owner's birth identity
  proves gone.
  Pool mutations have a separate nonwaiting operation owner. Once a tree is
  selected, only that tree gets an intent, so reclamation of other trees
  proceeds while its Git work runs.
  A short `pool-tree-pin` transaction opens a directory FD before that Git
  work. It remains open through presence and input publication, so
  older resetters observe the operation through their existing process-user
  rule. The pin carries one operation's PID, birth and descriptor identity.
  Its own observations ignore only that validated descriptor and continue
  checking every other descriptor, including another pin of the same process.
  All exits close it; process death closes it in the kernel. A new slot's
  empty placeholder is retired only if this operation created it, its identity
  still matches, and an atomic rmdir confirms it is still empty.
  Contention refuses for retry; it never lengthens a shared-lock wait.
  Every shared transaction records its holder's identity, operation, root,
  phase, elapsed hold and maximum hold. Capture and publish rows also record
  a preparation ID, attempt, retry count, invalidation cause, outside observation
  time and elapsed preparation time. Only a changed intent, presence or detach
  advances the generation. Opening or closing a pin and retiring an empty
  placeholder do not invalidate preparations.
  Advisory current-phase diagnostics
  publish by temporary file and rename and never decide admission or removal.
  Missing or malformed diagnostics report an unknown phase; a mismatched
  birth or lock owner labels the sidecar stale. Diagnostic history appends
  only after releasing the shared lock. A disk wait record's removal still
  completes and unlocks before a failed timing observation is raised; it never
  substitutes a clock or invents a held duration.
- **Pressure reclaims rebuildable disk state.** DiskCapacity reclaims when an
  admission finds its filesystem below the floor. Hourly upkeep checks the
  pool and declared service targets once per device, using each device's
  own low and high watermarks and ordinary idle policy. Pressure selects
  candidates only on the requested filesystem. Status reads do not delete.
  An intent and tree resource fence cover preflight, durable manifest
  publication and detachment within one kernel mount ID. Pool removals
  detach into `nts-pool/.disk-trash/<uuid>/payload`. An obsolete service
  profile on another mount detaches into `<target>/.disk-trash/<uuid>/payload`.
  A candidate that is a mount point or contains a nested mount is retained
  by name.
  Permission traversal and recursive deletion retain only that entry's kernel
  drainer lock. Git's removal child inherits its descriptor, so an exited
  parent cannot expire the lock while that child still removes bytes.
  The manifest preserves the approved removal kind and physical identity.
  Listed entries are reclassified before adoption; a retired entry is skipped.
  Interrupted entries, including partial deletion, resume before new candidates.
  A rename credits no capacity: only observed free disk bytes enter admission.
  Pool status and its JSON show bytes and age for pool and declared
  service-target trash. Reclamation names drains older than an hour as stuck.
  The count recognizes the pool's trash directory and its manifest-backed
  UUID/payload worktrees. Service-target trash is outside its profile inventory.
  The count leaves both trash layouts to the reclamation owner. Below the
  filesystem's low watermark, it removes in cost order until free reaches its
  high watermark: obsolete
  whole profile generations, clean unbuilt pool checkouts, then free pool build
  output while keeping two compatible warm targets, then held trees' Cargo `target/`
  whose workers are explicitly detached, oldest detachment first. This last
  kind runs only under pressure, never from elapsed idleness. Free and
  detached held targets containing unknown siblings offer their recognized
  Cargo profiles separately. A Cargo cache tag or a validated owner completion
  marker proves ordinary profile ownership. A profile fallback requires a
  regular `.cargo-lock`, Cargo fingerprint receipts and recognized output
  names. A markerless Clippy cache with its own `CACHEDIR.TAG` and paired
  evidence in `clippy/debug` offers the whole cache if its wrapper contains
  only Cargo output and metadata. When the wrapper also holds scheduling
  history or other unrecognized entries, it offers `clippy/debug` separately.
  Unknown siblings remain by path, with their writer where known; they cannot
  veto removal of an independently proven profile. Each profile removal holds
  its intent and tree resource fence through detachment and repeats the
  physical and owner checks; neither spans byte deletion.
  Taking the tree afterwards rebuilds missing output normally. A disk wait's
  first report and a refused take include the removal and retention decisions,
  including the warm minimum. The hourly count reports retained target siblings by path and
  known writer without granting deletion. Held target removal preserves
  branches, commits and uncommitted work outside `target/`. Its whole-target
  grant requires recognized build contents and no tracked target files. A
  target without a Cargo cache tag also requires independent provenance for
  every profile. Each independent profile grant requires provenance and no
  tracked files inside that profile.
  The landing and full-check trees offer
  only obsolete generations, never their current build output. Pins, hand gates,
  records and benchmark targets declared by `keep.json` use the same rule, judged
  against their own trees' build generations. A declared writer mutex is also
  held outside the pool transaction: pin targets reuse `pin-lock.ts`'s
  `withBuildLock` (also re-exported by `pin.ts`) with zero wait, so a held pin is retained by name. Unknown or corrupt
  generation markers keep the candidate. A removed checkout must be Git-detached, clean,
  registered and have no unpublished commits; ignored local data also keeps it.
  Git moves an unbuilt checkout into trash while its intent and tree fence
  protect it, then removes it under the drainer owner, preserving its worktree registry. A removal refusal
  keeps its registration, payload and manifest; it never falls back to
  recursive filesystem removal of a registered worktree.
  Each removal rechecks physical root identity, the resource lock, protected
  trees, unit working/root directories and ExecStartPre/ExecStart/ExecStartPost
  paths and arguments, and process cwd/exe/open files. Unit environments and
  argument-file contents are outside this guard. Readable process owners
  always count. A non-dumpable process with a readable cgroup outside every nts
  or agent unit is excluded with its PID, birth and cgroup in the audit facts;
  unreadable nts processes and unreadable cgroups keep the root by name.
  Held-output removal rereads its branch registration and worker presence
  beside the final ownership and identity checks under both pool and tree
  locks. A detached record cannot override a live owner, including
  started jobs' processes, units, working directories, executables or open files.
  Old-boot locks confer no ownership. One JSON line in the pool's
  `.disk-reclaim.log` names each removal, its tree and task for held output,
  allocated footprint, observed free
  space change and checked ownership facts. These byte measures have separate
  meanings when other jobs or filesystem sharing affect free space.
  In clean free pool trees only, the declared `target/test-scratch` and
  `target/interop` roots offer rebuildable scratch through those same guards,
  independently of warm profiles. The temporary `legacy-scratch` migration
  covers the explicit old compiler namespaces in `keep.json` and `interop-*`;
  it retires once no pool tree carries that layout and no legacy trash remains.
  Cargo owns `target/tmp`; it is metadata, outside that migration. Unknown siblings and held
  or service scratch stay. Evidence, shared corpora and unknown cache roots
  have no deletion grant.
- **Git observers preserve the owner's index.** Git arguments run through
  `tooling/gate/git-arguments/main.ts`, which prepends `--no-optional-locks` for
  observations and mutations alike. Required mutation locks remain enabled.
  The shared source-facts audit checks literal or constant-bound Git command
  positions: a call's first argument, an argv vector's first element, a
  probe's command property, and shell command words. Shell and Python argv
  carry the literal option. Selected generated launch sources are checked
  through the same facts. A local function that passes its own parameter
  directly to `child_process.spawn`, `spawnSync`, `execFile` or `execFileSync`
  takes that command as its required identifier first parameter and uses
  ordinary call syntax, so its callers retain the same audited command
  position. Constructors and accessors cannot own these forwarders. This
  lexical convention grants no command meaning
  to ordinary string data. `results/git-observations/unprotected.json` records
  remaining exact source sites; a different unprotected site cannot consume
  a retired site's allowance. `git-observations.ts --record` writes only
  decreases, under its owner lock.
- **Owner locks publish complete identities.** The landing service, its
  observers, disk capacity and cache upkeep share `tooling/landing/lock.ts`.
  A private complete boot/PID/start file is linked atomically to the lock
  path. Normal ownership holds no inherited descriptor. Dead-owner reclamation
  takes a short sibling flock, rereads the identity, and removes only the same
  still-dead owner; its sibling inode remains in place. It also removes
  unpublished candidates whose embedded PID is dead; a reused live PID delays
  collection. Acquisition visits those candidates even when no public owner
  exists. Empty or malformed
  bytes fail by path and contents, with instructions to establish that no
  named process is alive before removing the corrupt file. A process never
  takes over an incompletely published or unparseable owner. A bounded lock
  wait raises a `tooling-setup` instrument result naming the lock path,
  holder PID and birth identity, and its unit when known. A disk wait record's
  removal that exhausts this wait logs the named holder and leaves the record
  to expire with its owner; it preserves the finished command's result.
- **One Clippy cache.** Contributors run `node tooling/gate/clippy.ts`. The
  gate and inner route use that same owner with an explicitly selected cache.
  `clippyTarget` declares `target/clippy`; no current test or Clippy route
  builds the obsolete root `target/debug` profile. The cold inner measurement
  covers both compiler/test artifacts and Clippy metadata.
- **One branch per task, deleted when it lands.** A task works on one branch
  named after it. When the change lands, the landing check deletes the
  branch, on the machine and on GitHub, and resets the task's worktree to the
  newest `main` for the next task. An agent rewrites its one branch; it does
  not keep rounds of it (`-r2`, `-before`, `-fold`).
- **Where things live:** the pool is `~/.cache/nts-pool/<n>`
  (`node tooling/landing/pool.ts status`); the landing check keeps
  `~/.cache/nts-landing/{tree,target,runs}`; the full check keeps
  `~/.cache/nts-full-check/` for the installed supervisor, the controller
  child and measurement source trees, the gate's tree and target, the
  records trees, the bench tree, state, the count's file and the runs.
  A tree's cargo target is its own: two trees sharing one run each other's
  compiled crates.
- **Service targets keep only the incremental state recent builds use.**
  rustc keys a unit's incremental directory by a hash of its `-C metadata` and
  collects sessions only inside it, so a unit whose hash changes leaves its
  old directory behind for good. The landing service, after each answered
  change and still under its drain lock, and the full check, after each
  measured run and still under its gate-tree lock, retain `nts-dev` and
  `clippy/debug` incremental state in their own targets
  (`tooling/gate/incremental-retention.ts`). Retention takes cargo's own
  profile locks without waiting (`.cargo-lock`, `.cargo-build-lock` and
  `.cargo-artifact-lock`, as cargo 1.99 holds them for a whole build): a
  build in progress skips it, and a build that arrives during it waits. It
  removes a crate directory that none of the last 20 compiling builds
  touched, counted from the high-water marks in the profile's
  `.nts-incremental.json`, and in a kept one every session but the newest
  finalized, each only once its own `s-*.lock` is free. A missing or corrupt
  state knows no builds and evicts nothing. Retention never decides a
  verdict: a failure is a logged line. The hourly count reports each
  retained profile's size, crate directories and last retention outcome,
  red above its bound (`INCREMENTAL_BOUNDS`: 8 GiB for `nts-dev`, 4 GiB for
  `clippy`). Pool trees and pins are not covered: an agent deletes its own
  tree's incremental state, and reclamation reclaims free trees' output.
- **Gate binaries stay while their runs hold them.** `tooling/gate/binary-pins.ts`
  publishes immutable executables in `~/.cache/nts-gate/bin-v2/<sha256>` and records
  each run's holder under that folder's `holders/`. The folder digest covers
  the sorted executable names and content digests; compiler provenance remains
  the compiler's own digest. The summary records both and every member digest.
  Reuse verifies members while leased, outside the lock, and never rewrites them.
  The holder binds its run,
  token and boot/PID/start identity. Copies and hashing happen outside the
  cache-wide owner lock, as does complete holder-record preparation and flushing;
  publication, holder acquisition, recency, reclamation
  and pruning share that lock. Retention keeps every held folder and the ten
  newest unheld folders. The runner releases after its workers, scopes and
  started job drain on success, failure and signal. Terminal reporting never
  acquires a holder. A killed owner leaves a lease that can be reclaimed only
  after a fresh identity proves the original process gone; an unreadable
  identity or malformed or newer holder state protects the folder. The hourly
  count names unreclaimable leases. Lock wait and hold durations are observations
  in the run's compiler identity, never verdict inputs.
  Private staging directories publish a versioned boot/PID/start identity and
  unique token in their names at creation, before any payload bytes. Pruning
  reclaims only proven-dead stages under the same lock after rechecking their
  directory identities and names. Live stages remain named notices; unknown,
  malformed and older unnamed stages remain protected warnings. A detected
  member mismatch records a versioned corruption diagnostic and does not refresh
  recency. The count reports corruption without hashing payloads under the lock.
  Malformed or future diagnostics protect the bundle from retention deletion.
- **No evidence folders.** The landing check's and the full check's logs are
  the evidence. The landing check keeps three days of logs, and the full
  check retains runs under the hourly sweep's rules below. A control or a bisect is a
  pinned compiler, not a tree: `node tooling/conformance/pin.ts <rev>` builds
  `~/.cache/nts-pins/<12 hex>/nts`.
- **A gate temporary ends with its run.** One run temporary owner closes after
  children, resolution helpers, scopes and started jobs drain, before terminal
  reporting. Success, failure and signal all discard the authenticated `tmp/`.
  Its systemd backstop binds to the creator's exact unit and invocation and runs
  after that unit stops, including a forced stop or an interrupted start.
  The bound step hierarchy drains before the creator. Delegated affinity scopes
  still need that creator binding ([#994](https://github.com/AkisArou/nts/issues/994));
  the backstop retains its live-holder refusal on that path.
  Acquisition waits for backstop activation before work starts. Its working
  directory retains the cleanup code until that callback drains. The receipt and token bind
  the created directory and its parent by device, inode and owner. Replacements,
  aliases, unknown state and live holders refuse by name. Who can hold a
  private `tmp` (mode 0700, under a parent no other user can write) is decided
  from the run's own ownership, never from where its closer runs: a process
  whose links cannot be read refuses inside the cgroups of the units the
  receipt records, or below a cgroup named like one of them. Elsewhere the run
  never handed it the path, and it is excluded and logged. A process that
  learned the path some other way is not protected; `tmp` is the ended run's
  private scratch. A `tmp` that is no longer private refuses every unreadable
  holder, in any cgroup. Every
  removal logs the run, path and allocated bytes. Historical temporaries are
  outside this owner.
  Allocated bytes and process and unit holders come from the same complete host observation
  capability. Fixtures supply explicit process and unit views; missing or
  malformed views refuse rather than falling back to ambient ownership.
  The observation owner supplies typed unit data; the temporary closer applies
  the existing ownership guards to it.
  Red runs keep failing inputs, stderr, reproducers and existing cores in a
  diagnostic directory beside their logs, preserving relative paths with a
  manifest from the original root. Retention is capped at 64 MiB and 4,096
  files per run; hitting either cap is logged. Artifacts referenced by the step
  logs are copied before unreferenced scratch. The manifest names each referenced
  root's retained destination and whether it is complete, partial or absent;
  the original logs remain intact. Unreadable diagnostic entries are logged and
  skipped. After the ownership guards, directory permissions are normalized
  before measuring allocated bytes and discarding scratch. Only authenticated dependency
  image payloads are excluded; capture stderr and failure metadata remain.
  Copies are staged inside the authenticated temporary. One filesystem flush
  makes the copied data and directory entries durable before a flushed manifest
  and receipt bind the staged directory's identity. Atomic publication flushes
  both parent directories;
  the backstop resumes an interrupted copy or publication without retaining
  partial evidence. Replaced publications refuse removal.
  A runner handed a prepared root by a launcher without lifetime metadata
  explicitly adopts it before arming its owner. The root must be the owned
  physical `tmp` directly under this run, with the run as its parent and no
  existing lifetime receipt. The owner takes the entire directory, including
  setup and compiler scratch; its contents do not decide adoption. Adoption logs the run and directory
  identities and forwards the new creation token through the canonical handoff.
  Root aliases, foreign ownership, a wrong parent, changed identities and existing
  receipts refuse adoption; no historical temporary population is discovered.
  The landing service's pre-lifetime direct runner handoff uses this
  compatibility path. It is removed once the landing service uses the
  lifetime-owning launcher and no active pre-lifetime landing service can
  hand the direct runner a prepared root (#1009). The verified full-check
  controller's measured `pinnedGate` route disposes the setup temporary and
  creates a fresh candidate lifetime; that route does not adopt a prepared root.
  Links and sockets are never followed. Core dumps
  remain disabled. The normal owner requests backstop shutdown without waiting
  behind its own unit's stop; a closed receipt makes that later callback inert.
- **The full check counts them.** Its hourly survey
  (`tooling/full-check/count.ts`) is red when a branch is named by no open
  issue and not in [`plan.md`](plan.md), a worktree is outside the pool and no task names its
  path, or `~/.cache` holds an nts folder that `tooling/full-check/keep.json`
  does not name with its reason. Issue-named scratch (`nts-scratch/<N>` and
  `nts-<N>-scratch`) needs no per-issue row: the sweep below keeps or removes
  it. The daily disk census (`tooling/full-check/disk-census.ts`, its own
  timer) measures the largest holders of every filesystem a floor guards, one
  row per `DISK_FLOORS` anchor; earlier measurements carry over by anchor,
  whatever device number the boot gives it. It runs outside the machine
  line, as the survey does: idle I/O, its unit's memory and run-time bounds,
  and a walk budget that starts with the walk. Its unit runs the controller's
  revision from the controller's run tree, under the controller lock, so a
  landed census change applies while `verified`, and with it the supervisor's
  checkout, is held back. The count names a census older
  than 26 hours stale, with its age. The census measures issue scratch in
  both forms on the devices holding the full
  check's tree and target, within its bounded walk. The count reports a red
  line for each issue measured above 40 GiB on one of those devices,
  naming its paths, allocated sizes and census date so the worker can release
  disposable build products. A budget total uses complete measurements from
  one scratch pass. The census rotates an issue's paths on the same device
  together. A group cut short by an earlier group gets the next turn. A
  group that runs out of budget on the first turn yields to the others.
  Incomplete coverage is reported even when the census has an earlier
  measurement for a path. This budget is a report. Deletion remains with
  the approved retention kinds below, and admission uses the filesystem
  floor. Non-issue exceptions remain explicit.
  The full count runs under maintenance and includes the deeper cache,
  citation and target observations.
  If a historical gate probe recreates `~/.cache/nts-gate/bin`, the count
  reports the undeclared folder as a red line and leaves it in place.
  `keep.json` also declares each cargo target inside a rule's folder, with
  the tree whose builds write it; a pool declares every slot's `target/`. The
  count is red for each obsolete profile in a declared target, by the one
  rule reclamation applies (`targetProfiles` in
  `tooling/gate/disk-reclamation.ts`): top-level `debug`, and an `nts-dev` or
  `clippy` whose completion marker names another generation than its own
  tree's `Cargo.toml` and `rust-toolchain.toml` give. Current and unmarked
  profiles, `release` and an unknown tree generation are protected; a
  corrupt marker is a note. A target whose tree is on a task's branch is that
  task's: its obsolete profile is a notice, since only its worker can act on
  it and reclamation never offers it. The count deletes none of them.
  Rules alone let 1,364 branches, 185
  worktrees and 120 GB of evidence folders pile up by 11-06; a red step does
  not.
- **The full check sweeps its approved leftovers** in the admitted maintenance
  pass, then publishes the full count. It removes scratch left by stopped runs past the root's age in
  `keep.json` once everything inside has settled for that long. It removes
  its day-old pins of commits outside `main` and `verified` that no task names.
  It removes a worker's pin (`tooling/full-check/agent-pins.ts`) once
  all of these hold:
  - its commit is neither `main`'s nor `verified`'s, and no records run holds it;
  - its folder and everything inside are more than three days old. pin.ts
    stamps the folder whenever it hands a cached pin out, so the three days
    count from its last use;
  - no live process or unit uses it;
  - nothing cites it.
  - **A citation** is the pin's sha12 (its commit's first twelve hex digits)
    not preceded by a hex digit. The path `nts-pins/<key>`, the bare key and
    the full sha all count. The sources are:
    - an open issue's body or comments;
    - any committed file on main;
    - a commit an open issue's local branch owns, or a file that branch
      changed;
    - the `summary.json` of a run under `~/.cache/nts-gate/runs`,
      `nts-landing/runs` or `nts-full-check/runs`, while the run exists;
    - a file under an open issue's scratch: its text, its name or a link's
      target.
  - **The scratch and the runs' summaries are read through an index**
    (`~/.cache/nts-full-check/pin-citations.json`, versioned and written
    atomically). It keys each file by its path, inode, size, mtime and
    ctime, so each pass rereads only changed files. A file with a NUL in
    its first 8 KiB is binary and is skipped. A pass has its own deadline:
    one cut short keeps its progress for the next pass, and only a walk
    that reaches its end drops the entries of files that are gone. The walk
    goes on past an unreadable file, which still keeps every agent pin.
  - **Every source fails closed.** A source that cannot be read whole keeps
    every agent pin and is a note, and so does a damaged index until a
    complete walk has rebuilt it. Each pin is kept, and named with its
    reason, when its record cannot be trusted: a missing or unreadable
    `provenance.json`, or one that names another commit. A folder that is
    plainly no pin is only named. A staged `.partial-*` pin is skipped for
    a day, then judged like any agent pin.
  - **Before each removal** the sweep reads the open issues' texts again,
    with main and the branches; the index stands from the count. It also
    reads main, `verified`, the records runs' pins, the folder's identity,
    its age and its live use.
  To keep a pin you still need, cite it in your issue.
  It removes hand-run gate logs (`~/.cache/nts-gate/runs`) and inner run logs
  (`~/.cache/nts-inner`) past three days if nothing inside changed in that
  time. It removes full-check run folders past their declared age in
  `keep.json`. It stops an empty nts slice bound to no active unit by name.
  It removes an issue's scratch folder
  (`tooling/full-check/issue-scratch.ts`) once the issue, or the pull request
  of that number, is closed and its three days have passed, nothing inside
  the folder changed in those three days, no live process uses it, and
  nothing cites it.
  - **When the three days start.** An issue closed by hand starts them at its
    last close; a pull request closed unmerged at its last close. An issue a
    commit closed (a landing, or a closing pull request's merge commit), and a
    merged pull request by its merge commit, waits for `verified`: a red full
    check reverts the culprit and reopens its issue, which is when the scratch
    matters most. While `verified` does not contain the commit the folder is
    kept, "not yet verified"; once it does, the three days start at the later
    of the close and the time `verified` first contained the commit, read
    from the `verified` ref's reflog. The full check is that ref's one
    writer, and each advance leaves an entry with its commit and time; a
    reflog that ends while still containing the commit gives its oldest
    entry, which only waits longer. A commit that main has reverted ("This
    reverts commit <sha>.") keeps its folder. A reopened issue is open.
  - **A citation** is any mention of the folder, bounded on both sides so that
    each form names only its own folder (`nts-scratch/<N>` is neither
    `nts-scratch/<N>0` nor `nts-<N>-scratch`; `scratchMentions` in
    `tooling/full-check/keep.ts`): in a committed file anywhere on main, in a
    file an open issue's local branch (`<M>` or `<M>-<slug>`) changed against
    its merge base with main, or in an open issue's body or comments.
  - **A cited folder loses only its regenerable build output** (deletion
    kind 15, `tooling/full-check/build-output.ts`), once it passes every
    other guard above; it is never removed whole. What its citing texts name
    stays: the spellings `scratch-prune.ts` reads (a path after the folder in
    any home or cache spelling; a relative path against the folder root or a
    path the same texts name absolutely; `{a,b}` braces; `*` and `?` within
    one component), and every file whose SHA-256 a citing text gives. A main
    file's citing texts include one hop of the committed files its Markdown
    links; a linked file main holds but Git cannot read keeps the folder as
    a note, and only a path main does not hold, a directory or a binary
    blob cites nothing. A named directory keeps its subtree, a named file itself, and a
    link inside the folder passes a citation on to its target; a bare
    mention of the folder names nothing by itself. Outside those paths the
    sweep removes only what the content says is build output, whatever the
    name:
    - an ELF relocatable, executable or shared object, never a core dump;
    - a thin Mach-O object, executable or dylib, never a core dump;
    - a COFF object or a PE image;
    - LLVM bitcode, raw or wrapped;
    - C or LLVM IR nts emitted, by the first line its emitters write (read
      from `compiler/codegen/c/src/emit/program.rs` and
      `compiler/codegen/llvm/src/lib.rs`), or IR LLVM printed
      (`; ModuleID = '`), only beside build output that goes from the same
      directory;
    - a cargo target directory (cargo's `CACHEDIR.TAG`), whole, unless
      something inside it is cited.

    Every other entry stays: logs, tables, JSON, Markdown, emitted text with
    no object beside it, links and what they point to. The walk never
    follows a link: it reads a directory only at its physical path and a
    file only through a descriptor that is the entry it saw. An entry it
    cannot read or one on another device keeps the folder as a note.
  - **Shown first.** The count names each prune as a red line with its
    entries, the bytes they free, the newest time and the cited paths that
    stay, and links a manifest of the exact proposed paths by its path and
    SHA-256 (under `~/.cache/nts-full-check/issue-scratch-announced/manifests/`).
    A file's blocks count once, by device and inode, and only when every
    link of it goes; a link kept elsewhere frees nothing. Once the count's
    report is written, the hourly pass records, for each folder whose line
    the report holds, when a published report first showed each entry (its
    path, kind, identity and a cargo target's inventory): a new entry gets
    the publication's time, and an entry already shown keeps its first.
    A count whose report is not written, or a report without the folder's
    line, records nothing. A sweep removes only entries a report showed at
    least half an hour before, so the hourly pass that first shows an entry
    only reports it and the next pass's sweep removes it. A published count
    that does not show a folder (open, changed or unreadable again) forgets
    its announcements, so the folder is shown afresh. Whether a process
    uses the folder is read by the sweep, before and after its receipt.
  - **What it says.** Every kept folder is named with its reason, the folders
    of open issues in one line. A source that cannot be read keeps every
    folder it would decide and is a note: the open issues, main, a branch,
    the open issues' texts, a state, a closer that names no commit, the
    `verified` ref or its reflog, a closing commit Git cannot resolve, and
    main's revert of it. Only a number GitHub cannot resolve is that one
    folder's unknown.
  - **Before each removal** the sweep reads the issue's state, its closer's
    containment and revert, the citations on main and open branches, and the
    folder's own guards again. A prune plans the folder again from fresh
    citations and removes only an entry both plans remove with the same
    identity (device, inode, size, modification and change time), and
    emitted text only beside a binary that still goes. The open issues'
    texts are read once per sweep and shared with the run folders' guard.
  - **Whole-folder removal** goes through the guarded sweep. For manual upkeep,
    run `systemctl --user start nts-full-check-count.service`. Treat the
    count's report as inventory.
    Before touching an issue folder, the sweep writes a durable receipt in
    `~/.cache/nts-full-check/issue-scratch-receipts/`, under the full check's
    kept root. It names the path, the closed issue or pull request and its
    close time, the final citation check, the reason and the process's UID
    and PID. Failure to publish the receipt keeps the folder. After publication,
    the sweep checks the folder's identity, settled contents and live use again
    before touching it. It records the removal time after deletion completes.
    A receipt without that time records an attempt with no confirmed removal.
    A prune's receipt (`action: prune-build-output`, `deletionKind: 15`) lists
    every entry with its kind, bytes and time, the cited paths that stay and
    every build output a citation keeps with how (by name, through a link,
    or by its digest), before anything goes. Just before each entry goes,
    the sweep checks that its directory is still the physical directory its
    path names and that the entry has the same identity. Binaries and cargo
    targets go first, then emitted text beside a binary this removal took.
    A cargo target's whole inventory is read again and must equal the
    plan's; it goes bottom-up, each entry checked, and a directory that
    gained an entry refuses its removal. Its `CACHEDIR.TAG` goes only after
    every other entry has gone, so a target that refuses part of its removal
    stays a whole cargo target. Unlinking one
    hard link of a file changes the time its other links show, so the next
    link of that file the prune reaches is read at once (same file, size and
    modification time, one link fewer) and checked by that identity. The
    first failed check ends the prune, and the completion names what was
    removed.
  The hourly sweep owns full-check run retention. It keeps and names a run
  if an entry changed within the age window, a committed `docs/records/`
  entry or an open issue (including its comments) cites it, `runs/latest`
  points to it, the controller still references it, or a live unit or process
  uses it. A process can hold a run through its working directory, executable or an
  open file. An unavailable observation keeps the run. Paths stored as
  benchmark provenance can age out with their run. A wildcard citation
  requires a named run prefix. The sweep refreshes the citation snapshot
  once before removing any folders and reads the local guards again before
  each removal.
  Build output and raw cost retention use their separate owners above.
  Everything else the count only reports.
- **A cited closed issue's scratch is pruned by hand to what its records cite**
  (`tooling/full-check/scratch-prune.ts`), only for issues the user approves
  by number. The hourly sweep removes an uncited folder whole and takes only
  the regenerable build output of a cited one (deletion kind 15, above);
  everything else in a cited folder goes only through this pruner. `plan` is the dry run:
  it lists each folder's kept entries with their SHA-256, and what would go.
  `apply` removes exactly that list. `verify` checks that every citation
  still resolves. What a folder keeps:
  - **Cited entries.** The pruner keeps each entry a citing record names:
    - an absolute path, in any home or cache spelling (`~`, `$HOME`,
      `${HOME}`, the expanded path);
    - a relative path, resolved against the folder root or against a
      directory the same record cites (a table under "relative to …", a JSON
      root and its names), in a backtick span, a table cell, a JSON string or
      prose, with `{a,b}` braces expanded.
    A cited directory keeps its subtree. The folder root is an anchor and
    keeps nothing by itself.
  - **Citations by content.** Every SHA-256 a citing record gives keeps each
    file of the folder with that digest, named or not, so `plan` hashes every
    file. The dry run lists the record digests that match no file.
  - **Linked companion files.** A committed file that a citing Markdown
    record links relatively (`[x](x.json)`, inside `docs/` or `results/`) is
    read as part of that record, one hop. Its digests are content citations
    and its paths are tried as citations.

  The dry run also lists, for information only, each file to be removed
  whose SHA-256 any committed file of `docs/` or `results/` gives, with no
  kept copy.
  - **One hop of binding.** A directly cited file that names another file of
    the folder together with that file's SHA-256 keeps it. The bound file is
    not read for further bindings.
  - **Link targets.** A kept link's target is kept while the link stays inside
    the folder. A link out of the folder is never followed: the link itself is
    kept or removed, and its target is never read.

  A digest pairs with a path in the same table row or paragraph, or in JSON
  by the object's structure (the key's own value, a `<key>Sha256` sibling, or
  a lone `sha256`). A cited file whose digest appears in its record is
  verified; one with no digest is kept unverified.

  Any of these refuses the folder by name, and nothing in it is removed:
  - an issue that is not closed, or whose state is unknown;
  - a cited or bound file whose SHA-256 disagrees with its record;
  - a hashed citation through a link out of the folder;
  - an absolute citation that names nothing;
  - an entry on another device;
  - at apply, a changed issue state, inconsistent plan or changed folder
    between the dry run and apply.

  Apply checks that the folder has the same paths and that kept content has
  the same SHA-256. Directories and inodes with every link inside the folder
  in both inventories must keep their full `lstat` row, including ctime, link
  count and allocated blocks. If either inventory shows an outside link, the
  entry must keep its device, inode, type, mode, size, nanosecond mtime and
  symbolic link text. Gaining or losing outside links alone is allowed.

  Before each unlink, apply rechecks the listed entry against the apply
  inventory. For an inode whose links were all local in that inventory, it
  checks the exact ctime and link count. After unlinking a local name, it
  checks that the next listed link's count fell by one and uses that link's
  ctime for its next unlink check. For an inode with an outside link in that
  inventory, apply checks the folder-visible identity and that its live link
  count accounts for at least the remaining local names. Each directory
  removal checks the device, inode and type, then requires the directory to
  be empty. Apply estimates freed bytes from its current inventory, counting
  each inode once when the removal list covers every link.
- **Kept on purpose:** the Chromium build caches, because rebuilding them is
  slow.
- **Future state versions are read-only.** Every shared versioned state owner
  checks a recognizable newer numeric version before validating its schema.
  A history gives a named empty view and records nothing; operational state
  refuses by name. A future landing receipt executes the requested checks
  instead of reusing it. Publication and deletion recheck the existing version
  under the owner's same lock, so a stale reader cannot downgrade a newer
  writer's file. Missing and malformed files retain their separate recovery
  paths.
- **A key keeps its last few peaks.** A job's or step's row in the
  scheduling history keeps its last few measured peaks; its measured peak is
  the largest of them. An elastic step's row keeps each peak per token with
  the tokens the step held when that peak was sampled beside it, null for a
  peak an older history kept without them. The most tokens the step held at
  any time is the summary's telemetry, not the peak's width. `steps-v10.json` imports its newest available
  predecessor (`steps-v9.json`, `steps-v8.json`, `steps-v7.json`, `steps-v6.json`, `steps-v5.json` or
  `steps.json`) only while absent. Legacy `tests` and `tooling` aggregate rows
  lack selection provenance and are discarded. The previous-summary bootstrap
  also excludes both steps. Other step rows and job samples survive, whatever
  basis they were recorded on; a sample's width no longer divides it.
  Historical writers retain their own namespace. A malformed v8, v9 or v10
  history is refused by name and its bytes are retained.
- **A step is forecast whole at the width it starts with**
  (`stepForecast`). A fixed step's forecast is its measured peak. An elastic
  step's workers all start at once, so most of what it holds does not grow
  with the tokens it is granted: its forecast is the largest whole peak of
  its kept runs once any of them held its full width at its peak, and its
  per-token peak times the width only without such a run. A kept peak
  without its tokens is evidence only for that extrapolation. Admission's growth still to come and the
  step's runaway bound (twice the forecast, at least a block,
  `runawayBound`) read the same forecast.
- **Rust tests are sized by the units they run.** The workspace build and
  doctests, each binary replay keyed by Cargo target root, and the native C
  tests each retain their cgroup CPU work and kernel memory peak. A replay
  includes its descendant processes. The runner sums the largest recent CPU
  observations for the units it selects and applies the step safety factor.
  A missing observation keeps the existing CPU safety allowance. The step's
  runaway sizing uses the maximum of the workspace build's peak, the sum of the
  largest selected replay peaks up to the replay width, and the native C
  tests' peak; a missing peak leaves the step unmeasured. Replay width is the
  current slot grant capped at the number of selected binaries. The summary
  preserves the planned and achieved widths, the forecasts and the measured
  costs. History retains achieved widths as observations.
- **Rust test admission uses concurrent step charge.** The runner uses the
  maximum sampled charge of recent completed runs at the same replay width.
  It prefers the exact target set and can use a prior selection that includes
  every requested target. The last twenty observations calibrate the pad
  from the largest shortfall when forecasting each completed run from its
  predecessors, rounded up to a binary byte boundary. Workspace and native
  stage measurements floor the estimate. A selection without compatible
  observations uses the per-unit envelope. The landing owner seeds the
  history from canonical completed test receipts bound to the exact checked
  revision and accepted attempt in the landing's answer. This import is
  recorded independently of live measurements and retains both sources,
  preferring the live measurement if both describe the same run. Completed
  steps that exceed their forecast report the target set, width, forecast and
  charge in the gate log and scheduling history. Cancelled runs do not train
  the estimate.
- **Step CPU includes its complete retained cgroup.** After its processes exit
  and before its scope is deleted, the runner reads `cpu.stat` through
  `HostObservations`. A missing counter fails the instrument. The authoritative
  measure is `cgroup-v2-scope-v1`; the explicitly named `wait4-rusage-v1`
  comparison remains beside it. Step `.time` files are versioned JSON;
  `.gnu-time` retains the raw comparison. Scheduling history retains memory
  peaks across a CPU measure change and starts CPU history afresh. The baseline
  table names each CPU measure, and trends compare only like measures. Landing
  receipts preserve both bases; imported work records zero executed CPU and
  keeps its original measurement in `origin`. Combined summaries partition
  totals by basis. Separate build preparation still names its rusage basis.
- **Cost telemetry records state changes.** The runner writes the initial pool
  snapshot and only changed snapshots thereafter; sampling time and runner CPU
  counters do not constitute a pool change. Every intervening event carrying
  state invalidates the snapshot comparison, so the next poll can restore the
  wait-cause reader's state. The summary names the polling cadence; it does not
  promise periodic raw samples. Token lifecycle events remain
  complete. The runner owns one durable gzip check stream. Compiler processes
  send complete phase rows over the run's mode-0600 Unix socket, with a distinct
  session key on each row. A per-step random publication capability authorizes
  the connection and expires at step reap. Self-reported PID membership in the
  dispatched scope is a consistency check, not authentication; wrong capabilities,
  inconsistent PIDs and duplicate live producers are named telemetry errors.
  The compiler acquires its CLOEXEC socket before measuring, sends nonblocking
  while any total is active, and retries a bounded queue on later sends. Only
  after every nested or concurrent total stops may its final flush block.
  Acceptance, acknowledgement, drain and peer closure end these waits; no local
  wall deadline turns a loaded runner into missing telemetry. A runner which
  stops serving is covered by the ordinary step stall and process bounds.
  Already sent partial phases survive process death. The runner
  consumes EOF after step drain and names any remaining open connection without
  a wall-time drain deadline. It joins publication before deriving the summary.
  Readers accept legacy per-session and per-process files and plain or gzip
  worker streams, sorting derived cases by their legacy logical names. Truncated
  gzip and unfinished publication are named errors. The runner pauses producer
  sockets before pending appends exceed 8 MiB and resumes below 4 MiB after
  joining those writes. Writer backlog applies backpressure without failing
  telemetry. An actual write failure rejects the durable producer; a truncated
  prefix is never renamed into a final archive. Tooling files revoke the enclosing
  compiler telemetry directory, channel and capability before relabelling their diagnostic
  step. Fixture children do not inherit these observations; explicit private
  observations and nested runners acquire their own owner. Hand or explicitly
  private fixture invocations without a channel retain the process writer;
  a supplied broken channel never falls back.
  A failed process output disables every session sharing it.
  Only `runs` rules and log rules explicitly marked as gate-run roots in
  `keep.json` supply raw-cost inventory roots. After admission the
  maintenance unit runs Node cache retention, raw-cost retention, pool upkeep
  and the full count with the guarded leftover sweep, in that order
  (`tooling/full-check/upkeep.ts`). The admission measures the dispatcher and
  its owner units in their shared scope.
  Each owner runs in a unit of its own with its own `RuntimeMaxSec`, which stops the
  unit's whole cgroup. The first three bounds sum to eight minutes. The
  full count and sweep have a 30-minute bound after admission. Each owner
  journals its start, its outcome and duration, and its own lines; a timeout
  or failure names that owner and the next owner still runs. Pool upkeep
  journals each of its phases as it starts and ends. The selected controller
  tree stays shared-locked across the admitted pass. A disk admission that
  reaches its floor invokes pressure reclamation through `DiskCapacity`
  independently of the scheduled pass. Raw-cost retention
  skips summaries without raw costs or a detach receipt, validates JSON in
  bounded chunks retaining only decision facts, and rechecks the original
  byte digest before deletion. Each summary is read in full once: its
  decision facts and digest go to the root's ledger beside its collector
  lock, keyed by the summary's full lstat identity, written as each is
  learned. A pass takes an unchanged summary's decision from the ledger; a
  removal reads its summary again and requires the same decision. An
  unreadable or unknown-version ledger is rebuilt by reading, and the pass
  that rebuilds it removes nothing in that root. The hourly pass
  stops reading at a deadline inside its bound; a root with an unread summary
  removes nothing that pass, and the next pass resumes from the ledger.
  `service.ts --count-upkeep raw-costs --inventory-only` fills the ledgers
  with no deadline and removes nothing; it journals what the pass would
  release. Ranking only
  payload-bearing runs conservatively preserves at least the newest three
  completed runs overall. Non-run files and directories without summaries
  are routine. Interrupted or cleanup-failed reds do not occupy the
  completed-run window; only normally completed reds count toward it.
  Unknown/unreadable verdicts, invalid green
  completion facts, an unknown `case_costs` version, and lock, identity,
  lifecycle, hold and reader refusals remain logged.
  The hourly upkeep retains raw `costs/` for the newest three completed runs
  in each declared run root and every held, unfinished or unknown run. Older
  runs keep raw costs for a fixed time past the end their summary records
  (`started` plus `wall_s`), by why they are kept; `RAW_COST_KEEP_DAYS` in
  `tooling/full-check/cost-retention.ts` owns the ages, as an ordered list:

  | Kept because, first that applies | Raw costs kept past the run's end |
  |---|---|
  | the run's verdict is red, completed or not | 7 days |
  | a noncanonical or unknown environment (a gate run by hand) | 3 days |
  | `case_costs` missing or with reader errors | 14 days |

  The first reason a run has sets its age, never a longer later one: the
  owner chose the ages over a table that classified each run by its first
  reason, so a red hand run keeps 7 days and a hand run whose case costs
  failed keeps 3. A proof attempt's own summary is aged the same way by its
  environment and `case_costs`, not its verdict. Partial
  coverage remains in its summary and does not by itself retain raw. A
  reason whose age cannot be computed (no valid `started` or `wall_s`, or an
  end later than the wall clock) keeps raw costs as a routine keep naming the
  missing fact. An older green canonical run with materialized `case_costs`
  loses raw events at once. Known terminal schemas, closed lifecycle and any outer
  measurement state, unchanged records and physical identities, a collector
  lock and absent process/unit holders authorize every removal. A durable
  identity receipt allows an interrupted detachment to resume. Only `costs/`
  is removed: summaries and logs keep their existing retention. The journal
  names each removal with the reason whose age released it and the bytes the
  pass released.
- **Census phase CPU explains the retained step total.** TypeScript and
  test262 backend steps publish disjoint materialization, native capture and
  checking, lowering and preparation, emission, host compilation and linking,
  execution, and comparison observations. Check and emit commands share one
  compiler phase recorder. Worker self CPU comes through `HostObservations`;
  each external tool's CPU comes from its waited-child rusage. Summed worker
  wall is not step wall because workers overlap. The summary retains a signed
  unattributed difference against scope CPU, with its quantization tolerance;
  missing frames or compiler records stay unmeasured. These observations never
  alter program verdicts or replace the step's cgroup accounting. Fixtures
  supply self CPU explicitly, fixed or live; `ownMemory` defaults to fixed zero.
- **Pooled cases own their memory caps.** One case lease follows the stable
  step, backend and source path. A case waits only for its token, which is
  CPU: its step's start was the step's one wait in the machine's line, and
  the case runs under its worker scope's own kernel cap. This applies to
  every pool user, including census cases and tooling entries.
  Case-cost records retain their wall and request durations separately from
  execution. The token broker publishes the
  held-token transition to the step's execution clock before acknowledging
  admission, so a running case cannot still be charged as an excluded wait.
  The common worker owner retains
  each registered persistent scope's acquired device and inode. The worker
  subtree's floor holds those scopes' caps until a fresh cgroup filesystem
  observation proves departure; lease completion alone cannot lower it.
  Replacement or unreadability refuses. Each lease still reads actual caps
  and ancestry and resets its own peak meter. An unchanged kernel cap needs
  no manager write, and a changed parent bound updates only that sibling.
  Nested work cannot enlarge a real enclosing case cap. Each lease keeps its token
  until its final peak is retained and its workers have drained. A kill by
  an ancestor limit names that cgroup, its cap and the case cap, rather than
  claiming host-wide memory pressure.
- **Tooling entries use the common case pool.** Each test file holds its own
  lease before dispatch to a bounded resident controller. Its tests run in a
  fresh Node process with the ordinary test bootstrap and activity observer.
  The bootstrap revokes inherited census execution roles; each fixture's own
  compiler and worker owners retain their semantics beneath the file cap.
  The shared longest-first scheduler uses measured entry costs; untimed
  entries go first so an unknown cannot be left in the measured tail.
  Token requests follow that dispatch order and reach the shared pool
  concurrently. Granted files execute concurrently.
  The pool uses each worker container's local OOM count for its own budget;
  fixture descendant budgets retain their owners' completed outcomes. A
  completed assertion report survives a later memory observation failure.
  Each file reads its registered worker cap after dispatch; a controller's
  startup allowance never sizes later file scopes. Local budget and lost
  controller incidents drain the finite neighbouring work before surfacing.
  Completion retains the file's peak before the lease returns; a controller
  may then accept another entry. The accepted-source selector self-test is an
  explicit entry kind in the same pool, with its own stable source case lease
  and authenticated completion. It runs alongside test entries.
  Completed assertion failures survive an unfinished neighbour or an observation
  failure, with the separate diagnostic retained in the transcript.
- **Case retirement has an owned lifetime.** Worker `close()` starts once;
  `closed` settles after the broker acknowledges the last peak and the owned
  worker scope is removed. The parent run stays until all its workers close.
  Token completion sends done and FIN only after this drain. Command owners,
  serial re-entry and process shutdown await it before returning or removing
  state. A slow live broker delays cleanup; a departed broker or a five-minute
  wedged-peer backstop is a named `tooling-cleanup` instrument failure carrying
  the lease and group. It is never a case outcome.
- **Runner stalls have recorded observations.** `diagnostics.jsonl` retains
  timestamped CPU, memory and IO PSI `some`/`full` avg10 and cumulative
  microsecond counters for the machine, runner cgroup and worker accounting
  root. Cgroup device/inode identity and monotonic counters bind each endpoint;
  missing observations or resets fail the instrument. The worker window starts
  when that root attaches, with no observation claimed before it exists.
  `HostObservations` also owns the wall anchor and native event-loop meters.
  Run, minute and active-step histograms report their own max and p99, with
  count zero and unavailable percentiles for an empty histogram. Minute windows
  close on the first sample after the minute, retaining their actual duration;
  a blocked loop can delay that sample. Delay maxima above one second log their
  detection time and sample window. Shared pressure endpoint deltas on steps
  overlap and are exposure, not additive causal charges. Meters drain before
  terminal publication and scope removal. Imported step diagnostics stay under
  `origin` with their original source run, never as fresh measurements.
- **Resource observations belong to the run.** `HostObservations`
  (`tooling/gate/host-observations.ts`) is the resource-reading boundary for
  admission, oracle dependency capture, temporary pruning, the machine's line,
  step scheduling and the census's degraded-machine decision. Production
  uses the live adapter. A fixture supplies one complete capability through
  `gateEnvironment`'s owned `NTS_HOST_OBSERVATIONS`, together with its own
  machine line and scheduling history (`ownMemory` in
  `tooling/gate/test-memory.ts`). Children and peak samplers retain the same
  capability. It supplies disk bytes and inodes, machine memory and paging,
  process and cgroup resident charge, cgroup CPU counters, per-descriptor scope
  peak meters, each cgroup's memory protection (always the fixture's own,
  whatever its resident kind), machine width, load and a monotonic
  clock. A missing observation is a named failure; no field falls back to the
  host. Pure decisions use supplied observations. A kernel wiring control
  explicitly selects live sampling and waits for readiness in its own unit.
- **Tooling contention is checked on demand.** Run
  `node tooling/gate/tooling-load.ts --out <fresh kept-scratch directory>`
  from a named agent unit. Each invocation admits one complete round, prepares
  a fresh compiler and CLI test artifact through the existing Cargo and test
  profile owners, and runs the complete tooling inventory and CLI integration
  harness beside ready-signalled CPU load. One fresh owner-bound experiment
  slice holds the load and collector workers under the same quota; this is
  an experiment condition, never gate policy. Independent fixture units keep
  their own ownership and are identified in the retained test output.
  Completed test results decide the outcome. The tool retains full failure
  output, resource and pressure samples, quota and throttling counters, and
  waits for worker, scope and sampler drain before releasing admission or
  publishing its terminal report. Inspect the first round before requesting
  stability repeats. A loaded failure needs its actual output and resource
  evidence before it is attributed to timing assumptions or resource limits.
  Each round releases admission, so a waiting landing can go first.
- **The gate checks test host ownership.** The `test-host` step audits every
  tooling tests and each entry's dependency and launch closure, including
  generated scripts, shell payloads and Rust fixture constructors. Only named
  adapter modules may read the machine. No reporting exemption is implicit.
  Existing reads outside those owners have a module-and-kind migration count
  that can only fall (`node tooling/gate/test-host-audit.ts --record` writes
  improvements and refuses rises); a fixture environment copy is forbidden regardless of
  that count. Raw `systemd-run`, `systemctl` and `busctl` launches have a
  per-file count held to accepted main, including calls in generated commands.
  Test entry workers start with a complete synthetic
  resource packet. Poisoned launcher inputs pass through the allowlist before
  grants enter the worker; canonical execution flags keep their identity. Child environments must
  come from the allowlist owner. A fixture missing its resource packet fails
  before the production adapter can run.
  Generated child JSON records publish through `durableRecord`
  (`tooling/gate/durable-record.ts`), so existence means complete bytes.
  `test-readiness.ts` checks parsed source reaching script-file or Node eval
  sinks. Exported source factories declare the boundary with the pure
  `generatedJavaScript` brand; arbitrary data and synchronous parent setup
  are outside this rule. The sealed output-oracle driver has one inline
  `publishOracleTerminal` writer using builtins, a unique sibling temporary
  and rename. The audit verifies its complete atomic shape; no other inline
  publisher is exempt.
  Inspectors share `source-facts.ts`'s structural index for each parsed module:
  bindings, scopes, parents, calls, imports and selected generated sources.
  Parse batches hold at most sixteen leases or two MiB of source; a larger
  module is inspected alone, and each lease is released after its inspection.
  Shell command and redirection facts come from the shared shell parser.
- **Infrastructure probes are synchronous questions.**
  `tooling/gate/infrastructure-probe.ts` owns their invocation, stdin and
  output limits. One minutes-long wedged-probe guard allows slow healthy
  tools to answer under load. A timeout, signal, spawn error or missing exit
  status is a named tooling-setup instrument failure, never a case outcome
  or a reason to silently fall back. Each caller declares which ordinary
  exit codes it classifies. Fixtures replace the runner with supplied results.
  Selector preflight uses this owner for Git and historical rule self-tests.
  Ordinary missing-content
  answers retain conservative precision fallback; a failed observation escapes
  that fallback. Compare-and-delete recovery independently confirms absence
  without hiding a failed absence probe.
- **Selector endpoints are supervised independently.** Before a step clock
  exists, the synchronous selector waits for a size-limited terminal reply
  from a trusted fan-out. The fan-out uses `CommandLiveness` and the
  owned-command sampler for each endpoint's inactivity guard. On
  interruption it cancels and joins the groups before the source owner
  releases their private trees and Git pins. An ordinary nonzero exit
  refuses selection. Unavailable observations hold the landing and grant no
  scope.
- **Command supervision consumes observations.** `CommandLiveness` in
  `tooling/gate/command-liveness.ts` decides from output, CPU counters,
  busy/sleep state and monotonic time. `active-process.ts` owns the process
  group and pipes and supplies one complete `CommandObservations` capability:
  clock, CPU frequency, initial CPU baseline, activity watch and bounded-entry
  readiness. Execution inactivity begins after the worker enters its kernel
  boundary. A step-owned launch spends its step's allowance after the
  step's CPU-pressure discount. Crossing 60 seconds before entry emits a
  diagnostic with the command, scope and observed startup phase. The wide
  integrity steps keep that diagnostic in their live logs, including on
  interruption. The enclosing step owns the bound and scope drain. A
  standalone bounded launch has a wedged-launcher guard whose expiry is a
  tooling-setup failure. A pre-entry failure retains its actual launcher
  diagnostic. An injected
  capability supplies every field; none falls back to the live sampler. Group
  birth identity remains a live safety check. Decision tests replay fixed
  sequences without children. Real-process controls prove sampling, pipes and
  exit wiring behind readiness/release barriers, without asserting how quickly
  the scheduler runs them. Own-process and per-process CPU timeouts, group
  runaway and inactivity retain their distinct outcomes and precedence.
  Tooling-file guards own their clock and idle scheduler together. Timing and
  activity are separate capabilities: supplying timing keeps native acquisition,
  verification and drain. A supplied activity source acquires its complete
  frequency/watch/sample/verify/close lifetime explicitly. Each timer, watch and
  lifetime closes once; every cleanup error remains beside a completed failure.
  The shared
  test entry yields before each case to give queued reports a serialization
  opportunity before a following synchronous body blocks the worker. Its
  scheduler is captured before fixture clocks are installed; the turn changes no deadline.
  Benchmark session controls supply a budget event after child readiness, then observe
  the real named-unit stop and retained record.
  A real sampling control declares a live monotonic clock: a fixed or file
  clock does not advance while its child sleeps. A manually driven bridge
  control advances its supplied clock explicitly after readiness.
  Timer and connection-deadline tests deliver captured scheduler events rather
  than sleeping until a short timeout should have fired. A supplied scheduler
  is borrowed and stays open when its consumer closes; a default scheduler is
  owned by that consumer. Real socket and TLS controls wait on connection and
  completion events, with only a wedged-fixture hang guard.
  Compiled-call supervision supplies its Rust `Probe` with the clock and
  process observations together. After killing an owned group, cleanup waits
  for observed exit under a generous wedged-instrument backstop. Expiry names
  the group and surviving process identities; it never becomes a case verdict.
  The first cleanup result is final: later close and drop calls return it
  without observing again or spending another guard interval.
- **Test children receive an owned environment.** `fixtureEnvironment` in
  `tooling/gate/test-environment.ts` gives each test fixture private HOME, XDG,
  temporary and Git state, reused by its children and removed with the fixture.
  Its owned Git configuration disables automatic maintenance and garbage
  collection, so fixture commits never leave a detached writer in that state.
  Tools and named run, oracle and resource capabilities are allowlisted;
  unknown shell variables never reach a child. Compiler telemetry from the
  enclosing run is excluded; a fixture declares any private observations.
  Declared Node, JDK and rustup directories precede version-manager shims that
  consult HOME. Shared
  content-addressed caches are explicit named capabilities from
  `tooling/gate/cache-environment.ts`, including native dependencies, pinned Node inputs, hash-pinned source files, C
  objects, case roots, JVM CDS and Node compile caches. A fixture marker travels
  with the declared bundle. Nested fixtures inherit only declared caches; a
  missing cache fails by name before its production resolver runs. Node compile
  caches resolve lazily. Caches are never discovered through the
  fixture's private HOME. A fixture testing cache behavior declares its own
  cache capability. A generated shim declares any additional protocol fields
  or descriptors it forwards.
- **Restoring verified outranks agents' work.** The machine has four ranks,
  highest first: the landing check, the full check's culprit-search probes
  and core runs advancing stale `verified`, agents' work, and the full check's
  other runs. A search exists to restore
  `verified`, which records, benchmarks and every later search wait on, so
  the controller runs each probe at the `culprit-search` rank. The same rank
  applies to a core run when `verified` is a strict ancestor of its candidate
  and the oldest first-parent commit in `verified..candidate` has been
  unverified on main for longer than the cadence's `staleVerifiedMs` (six
  hours during the sprint, two in steady operation; since its landing), measured
  from the landing result's `at` to the supplied controller clock immediately
  before launch. `queue.ts`'s `landedTimes()` supplies each commit's arrival
  on main through `Effects`; tests supply their own observations. Equality retains full-check
  rank. A fresh change after a quiet spell, missing `verified`, a current
  `verified` or a non-descendant candidate retains full-check rank. A branch
  committed hours ago but landing now is fresh work. A missing landing record
  or invalid landing time is named in the log and keeps full-check rank;
  committer time never substitutes for landing evidence.
  `tooling/full-check/service.ts` chooses at `runPart`'s launch and passes
  the rank to `Gate.run`; it logs a promotion with the outstanding commit,
  age and bound. The choice is fresh each run and ends with it, so a green
  catch-up returns subsequent fresh core work to full-check rank. Wide runs,
  records and benchmarks keep full-check rank. Probes stay one at a time and
  all runs keep their measured runaway bounds. The bound allows a complete
  slow measured green core cycle before promoting; its
  [measured cycle basis and historical promotion frequency](records/full-check-stale-verified.md)
  distinguish ordinary completion from stale-backlog recovery. A probe of a
  commit whose own `ranks.ts` predates the rank runs at the full check's, and
  its log says so. The same eligibility orders a due core before wide, with
  one postponement per verified until the owed wide starts. Each launch
  rechecks the rank against fresh observations.
- **A contended CPU serves the ranks in the machine line's order.** The
  landing check's work comes first, a culprit search's or stale-verified
  core's second, agents'
  third, the full check's other runs last: `tooling/gate/ranks.ts` holds one
  table of what each rank gets from the kernel, its memory admission order,
  its OOM score and its CPU weight. The full check starts the measurement unit
  in the run's rank slice and with that rank's OOM score. The controller
  retains full-check rank for memory and the CPU, with an OOM score of its own. The rank travels in `NTS_MEMORY_PRIORITY`. Every rank's work runs under `nts.slice`, where
  siblings share a saturated machine by weight: each run's root slice
  carries its rank's `CPUWeight` (`startBoundSlice`, which refuses a root
  whose launcher names no rank), and so does a unit or gate command scope
  started outside a run (`toolingSliceArgs`, `gateCommand`), at the rank its
  launcher's code names. Work started outside `nts.slice` enters a scope of
  its own there at its rank, bound to the unit it was started in
  (`rankedScopeArgs`): every job `admit.ts` admits, which includes
  `with-lock.sh`'s and `inner.ts`'s (`--memory-max` caps that scope), and
  `check.ts rerun`. The landing service's unit runs under `nts.slice` at its
  rank's weight. The full check's units carry the full check's rank, and a
  probe's or stale-verified core's run slice carries the culprit-search rank.
  Signalbox starts worker units outside `nts.slice`. Their admitted work enters
  ranked scopes, and other processes stay in the worker units. Nice values still
  order the processes inside one run. A weight shares contended time only: it never
  caps a run on an idle machine, and no gate's parallelism is capped.
- **`admit.ts --status` names who holds the memory.** Beside the line and
  the started jobs, it shows the landing slice's protection and whether the
  landing service is checking a change; a protection raised while nothing is
  checked is named as raised with no landing running, since the line keeps
  what the kernel protects from every lower rank. While the service is idle,
  status names every layer that raises MemoryLow on `nts.slice` or the
  landing slice (`tooling/gate/landing-protection.ts`): the manager's
  property, the persistent and runtime control drop-ins by path, including
  files hidden from the manager's effective properties, and the kernel's
  `memory.low` of either slice whose cgroup exists. The machine line reads
  the same files, never the manager and never under its lock, as a job goes
  to wait and once its start is recorded, at most once a minute per process,
  and wakes the landing service (`check.ts
  wake-release`) when any is raised with no landing checking; the service,
  the slices' one writer, releases them as an idle drain does. Status shows
  the time, waker and outcome of the last wake.
  It shows a census (`tooling/gate/memory-holders.ts`) of
  the user's cgroups to a bounded depth: the user manager's children, with
  each slice among them (`app.slice`, `nts.slice`) expanded one level, and
  the manager's siblings in its user slice. Each row gives its resident
  charge, split into the started jobs whose measured use it holds (by rank
  and what) and the unattributed rest. A last figure is what is not available
  outside every row. A job's measure arrives as parts, each in the cgroup
  that holds it, and each part counts once, in the deepest row that contains
  it. A parent's row shows any nested excess over its own remaining growth.
  Live CPU tickets waiting outside the memory line appear under `waiting for
  measurement CPUs`. A ticket that is also waiting for memory appears in the
  memory line alone. A dead ticket owner drops out of status, and CPU tickets
  carry no forecast. It names each job peak a history keeps above the
  machine's memory, which forecasts ignore. `--json` prints the same in a
  `kind: "memory"` envelope at version 12 (`impossible_peaks`), with the CPU waiters in `measurement_waiting`. A line row
  carries its `arrived` time (its place's, which a resume keeps), the time
  it has waited since it entered the line itself (`waited_s`), and the
  started job it `resumes` after a disk wait (or null); a started row carries its `disk_pause` (what waits, since
  when and the bytes held back) or null.
  Readers check the version before reading the payload and name the received
  and expected versions when they differ. Adding, removing or retyping a
  serialized field requires a version bump. Charges and the one-level listing
  come through `HostObservations` (`cgroupCharge`, `cgroupChildren`); a missing
  observation is printed by name in place of the census. A gate run is
  measured as its run slice. The status shows the last day's Rust test
  forecast miss count beside the OOM retries.
- **Heavy work starts through the machine's one line**
  (`tooling/gate/live-admission.ts`, in `~/.cache/nts-gate/admission-trial`).
  Nothing is reserved or held for a job; the line decides when it starts.
  - The line is one file per waiter, ordered by rank and then arrival; a dead
    waiter's file is dropped. The head starts when MemAvailable less the
    growth still to come from started jobs at its rank or higher meets the
    start floor, and memory PSI `full` avg10 is under its threshold. Other
    ranks account for a running or waiting landing through its headroom: the
    landing's protection less what the landing slice holds. The protection
    is one figure read in two places, and the larger counts, never their
    sum: the landing slice's `memory.low`, which the landing service sets
    explicitly to the landing p90 while a change is checked and to zero
    otherwise, and the p90 in the line's own log while the line sees a
    landing (its slice holds a process, or a landing waits). A line of its
    own, such as a full-check candidate's run ledger, holds no landing peak
    and no landing waiter, so it keeps the landing's room through the
    kernel's figure. The reading does not rely on recursive memory
    protection: `memory.low` is read where the landing service wrote it,
    through `HostObservations`, whose fixture capability owns it, so the
    host's landing never holds a fixture's line. The kernel reclaims from
    lower ranks first.
  - A landing start counts the forecast growth of started landing jobs,
    bounded by the headroom's figure: the landing is forecast by its
    measured envelope, the larger reading of its protection, less what its
    slice holds. A sum of each step's own peak is no forecast of the joint
    peak of steps that do not peak together, so the envelope bounds it. The
    sum counts whole when it is the smaller, when there is no protection,
    when the log holds fewer landing peaks than a p90 needs (whole landings',
    with the legacy rows that floor a short history), and once the slice
    holds more than the envelope, which refutes it. A landing that grows past its envelope
    takes its memory from lower ranks, in their reclaim and OOM order: that
    overrun falls on them, never on the landing's bound. The start record,
    the wait reason and `admit.ts --status` (`landing_forecast`) name the
    sum, the envelope, which reading of the protection it is, and which
    decided.
  - A started job is registered in the line's `started/` folder until it
    ends; a dead owner's entry is dropped. The start is decided again under
    the line's lock, and the job's entry is written before its waiter leaves
    the line, so each start counts every start before it and two heavy
    starts never pass on one reading. A measurement that also takes CPUs 4–5
    waits for them outside the line, keeping its arrival, so a CPU wait holds
    nobody behind it.
  - A started job's growth still to come is its key's measured peak (the
    largest of its last few, `jobPeak` in `step-scheduling.ts`) less what it
    holds now. The peak is its tree's own; a key its tree never measured
    takes the largest peak any history on the machine has measured for it,
    and a key no history on the machine has measured counts a quarter of what
    it holds. Every written history, and each full-check run's history, is
    named in the line's `histories-v2/` register (`shareHistory`, `admissionPeaks`),
    where naming and removal take the register's lock (`histories-v2.lock`)
    and recheck the entry's version under it, so neither rewrites nor removes
    another version's entry.
    Until no revision before that lock runs, admission also reads the legacy
    `histories/` register, which those revisions write and clean; it never
    writes or removes anything there.
    A borrowed peak sizes only this growth, never a runaway bound or a CPU
    estimate. The started entry (`borrowed`, shown by `--status`) and the
    `start` record (`forecast`) name the history it came from. A job whose most held so far (its own sampler's figure for this
    start, or its charge now) has passed its key's peak has refuted that
    peak: it counts as never measured, and never less than its most held
    less its charge. The start floor is the one margin. A gate run is one started
    job, measured as its run slice, and publishes its own figure from its
    running steps (`stepsGrowth`): each step's measured peak less its charge,
    or a quarter of its charge for a step no history has measured or one past its peak. The starting job's
    own size is never charged. A job started inside another
    (`NTS_MACHINE_JOB`: a gate step's tools, an `admit.ts` command, what a
    landing's build starts) starts at once with no ticket if the same line
    still has a live start whose measure contains it. A rejected identity is
    named and the job goes through ordinary admission in its own line.
    Sibling claims publish and release under the line lock. The line counts
    the larger of the parent's own remaining growth and the sum of the
    children's remaining growth as one started job. It applies the same
    calculation at each measured scope, taking the maximum for claims on
    the same meter and adding growth from disjoint child scopes. When the sum exceeds
    the parent's forecast, the demand is logged as a `nested-forecast-miss`;
    it never joins the parent's key history, which records only what the
    parent's sampler measured (its children run inside its measure). A key's
    peak describes one job of it. One keyed job inside a started job of its
    own key is that job's own work (an oracle entry executing itself again,
    or its re-entry inside that, however deep): it claims no growth. A second
    concurrent one beside it, decided among the outermost live claims of the
    key, is refused by name (`SameKeyNesting`; `admit.ts` exits 125), so a
    wrapper of concurrent jobs takes a key of its own. A job peak
    above the machine's MemTotal is impossible, on the machine the caller's
    own host observations describe (a history names none): a record refuses
    it, a forecast ignores it, and `admit.ts --status` names each one still kept
    (`possibleJobPeak` in `step-scheduling.ts`). The parent's bound scope remains counted until it drains
    if work survives its supervisor. A gate run started inside a job keeps that job and
    the slice the job measures (`NTS_TOOLING_SLICE`, handed with it by
    `admit.ts` and by a step's environment) and roots its step slices in
    that slice, so the job measures every step; a job handed without its
    slice is refused by name before anything runs. An oracle entry checks that an inherited job is still
    registered and measures the entry process. After canonical planning the
    entry hands its admitted job to dependency capture and to the command
    it covers. The job's peak includes the capture's processes. A setup-only
    entry releases its own job and withdraws its handoff before the command
    starts. A landing's build is a started job of its own
    (`landing-build`, `tooling/landing/run.ts`), released before the
    landing's gate run starts, and that run registers as a job of its own.
  - A started job that waits for disk holds back its growth. Disk is
    admitted inside a started job (`DiskCapacity.admit`), so a job can start
    and then wait for disk rather than memory. While the wait is all the job
    does (every process its measure holds is the waiting process or one of
    its ancestors, rechecked at each disk reading), the waiting process
    pauses the outermost started entry that measures it: the entry its
    `NTS_MACHINE_JOB` names, then, while that entry's line names the entry
    it runs inside (`parent.json`, which the full-check controller writes in
    its run's own line), that entry, each one claimed as a handoff is. A
    link that does not claim stops the walk. The pause is a file beside the
    entry, written under its line's lock, that expires with the waiting
    process; the entry's growth counts nothing while it lasts, and
    `--status` names the wait and the growth held back. A gate run is never
    paused as a whole, and a wait that cannot yield (`admitSync`) pauses
    nothing. Only the process that paused a job resumes it, through the line
    that holds the entry: a waiter enters at the job's rank and its start's
    place (`place` in the entry: its arrival, then the pid and id that
    ordered equal arrivals; every rewrite of the entry keeps it). The
    waiter's `arrived` and `id` are the place's, the fields every reader of
    the line orders by, older branches' included; its `pid` stays the
    resuming process's, which every reader judges liveness by, so the
    place's pid travels in `placed`, and only on an exact tie of arrival
    can an older reader order it otherwise. An older reader, which reads no
    pause, counts the paused growth in full: it waits where it could start
    and never starts beyond its room. Only a start ahead of it goes first. The pause stays while the resume
    waits, so a queued resume charges no start ahead of it, and goes in the
    resume's own start, under the line's lock, after which every start
    counts the job's growth again. A full-check run's bound counts its resume
    in the machine's line as a memory wait. The disk is read again after
    the start, through the same paced reader, and a disk that filled
    meanwhile pauses the job again at the same arrival.
  - A job's peak is sampled on a thread of its own process every second
    (`memory-watch.ts`), on its cgroup or its owner's process tree, and is
    added to its key's history when it ends. The sampler publishes the most
    the job has held so far beside its entry, under that start's id, so a
    job started again never inherits an earlier run's figure; `--status`
    shows it, and the growth above counts it.
  - The landing owner (`tooling/landing/run.ts`) records one peak across
    preparation, checks and retries. The landing p90 uses the latest 20
    whole-landing peaks. Every selected step must reach a completed verdict.
    That includes an accepted skip or a failure at the last step. Early
    refusals, holds and cancellations leave evidence only. Until five whole
    peaks have been recorded, the live line and `MemoryLow` use the larger of
    the whole-landing p90 and the legacy p90 from unmarked rows. Sampling
    failures are reported in `landing-peak.log`. A landing without a usable
    reading leaves the cut-over sample count as it was.
  - Each rank's work runs in its own slice under `nts.slice` (ranks.ts's
    `RANK_SLICES`). `tooling/gate/rank-slices.ts` gives each slice its rank's
    CPU weight. While a landing runs, the landing's slice and `nts.slice`
    carry MemoryLow at the landing p90, so under pressure the kernel reclaims
    the lower ranks first; while none runs, every slice's MemoryLow is zero.
    No rank carries a MemoryHigh. Only the landing service writes these
    properties, persistently: it raises the protection before a landing's
    first job (on taking an entry and before recovering an interrupted one)
    and releases it whenever no landing runs: when the queue is empty, while
    a disk-held change waits for the disk, and when the drain stops with
    nothing checking. Release clears both persistent and runtime MemoryLow
    and reads back the control files, manager and live cgroups. It retries
    once if protection is still raised and reports any surviving values.
    A landing held with its check still open keeps its protection. A raise that fails is shown on the
    `checking:` line of `check.ts status` and appended to the landing's
    answer as `LANDING UNPROTECTED`. The source audit (`rank-slice-writers.ts`)
    refuses any other writer. The system units above carry the owner's
    MemoryLow.
  - If the machine itself runs out, the kernel's OOM killer takes, first to
    last: the full check's ordinary work, agents' work, a culprit search's or
    stale-verified core's, the full check's controller, the interactive
    sessions (tmux, shells, Signalbox, agent harnesses, at the user manager's
    200 in `app.slice`), and a landing's work. `OOM_SCORES` in ranks.ts holds
    that order in one table. The controller's unit runs at its own score above
    the runs it supervises; the work it starts places itself at its rank.
    Sessions outside `app.slice` run at the user manager's 0 and outlast a
    landing.
  - A gate step's slice is bounded only against runaways: at twice the step's
    measured peak, at least a block and never past what the machine could
    give the run, or at half that for a step never measured
    (`unmeasuredLimit`). A step killed at its bound, or one the kernel killed
    with no cgroup limit reached (`killCause`), is a `memory-pressure`
    instrument result, run again like any other.
  - `admit.ts` runs its command in a slice of its own, with `--memory-max` on
    that slice. A command the machine's OOM killer takes with no limit
    reached, its own or an ancestor's, is an infrastructure failure: an
    `oom-retry` record goes to the line's log (`live/<UTC day>.jsonl`), and
    the job waits in the line again at its first arrival and runs once more.
    A second such kill is recorded and ends with the command's status, as
    does a kill at its own limit. `admit.ts --status` shows the last day's
    retries.
  - The full check's controller admits each measured run in the line at its
    rank before the run's slice exists (`measure-command.ts`), and its start
    registers the run as one started job under its kind's key
    (`full-check-<label>`: `full-check-core`, `full-check-wide`,
    `full-check-core-probe`, ...), measured as its slice once that exists.
    The run's peak joins that key's history when it ends. The run's own steps
    wait in a line in its run folder, which only its own steps read. A commit
    from before this line is admitted and registered by today's code.
  - The controller republishes the run's growth still to come from what the
    run's own line counts (`nestedRunForecast`): its started jobs' growth and
    the step its gate run waits to start, bounded by the key's peak less what
    the run holds, the same smaller-of-sum-and-envelope as a landing's. The
    key's peak is refuted once the run has been seen to hold more, by the
    controller's own readings or its sampler's high-water mark, and stays
    refuted when its charge falls back. The key's figure stands
    alone while no gate run is registered in the run's line, while its gate
    run publishes no waiting step (a runner from before it, or one still
    preparing, whose oracle capture can wait in its line before any step),
    and while that
    step was never measured: a step waiting unseen in the run's line would
    otherwise let lower ranks start into the memory it waits for.
  - A gate run's entry names the step whose start waits in its line
    (`waiting`: that step's forecast, zero while none waits, null while it
    was never measured, absent while the run still prepares;
    `gateRunWaiting`). The run's own line never counts it: the waiting step
    is the one deciding. A malformed value makes the entry no started job,
    and `startedProblem` names the field.
  - A wait says what it waits behind. A gate run's entry carries its growth
    still to come by step (`parts`: each running step's part above zero,
    summing to at most its figure; `stepsGrowth`, `gateRunEntry`), and a
    nested run's entry the figure that decided it (`decided`). The wait
    reason (and so `service.ts --status`'s measuring line) and
    `admit.ts --status` name the job counted most with its largest step, or,
    for a nested run bounded by its envelope, that the figure is its key's
    peak less what it holds (`describeGrowth`). A change of the run's
    largest step is written at once at the figure last published, its parts
    the new split of that figure with what rounding leaves given to the
    sampled largest, so the wait names it (`publishRunGrowth`, `apportion`);
    the batching of its total still decides what every start counts, and a
    sample whose written split names the published step writes nothing. No
    decision reads either field: an entry without them, from an older
    runner, counts and reads as before.
  - A gate run records its joint charge as each step starts and ends, with
    the most it held since the event before (`summary.json`'s
    `memory.timeline`, sampled on the run peak's basis). It is the evidence
    for joint peaks by run phase, which no per-step peak gives.
- **CPUs 4 and 5 stay reserved for measurement;** heavy work runs at low
  priority; a process is stopped by its systemd unit, never by a PID found
  in `ps`.

## Node

`runtime/node` targets Node 26 only; Node 24 is dropped. The node work in
progress lands on `main` as it is: `runtime/node` was never fully working,
and the full check and the task list shape it from there. The one known
defect that hurts the machine (the TypeScript oracle prepares every case's
snapshot before running the first, holding about 17 GB of disk at once) is
the first node task.

## Decisions

- **The landing is protected only while it runs, and the controller outlasts
  the work it supervises** (12-03). The landing service raises the landing's
  MemoryLow before a landing's first job and releases it at the idle point. With
  `memory_recursiveprot`, the part of `nts.slice`'s protection the landing does
  not hold spreads over the other ranks in proportion to what they hold. While
  a landing runs, the spread shrinks as the landing grows, and it ends with the
  landing. The OOM order is fixed in one table (`OOM_SCORES`), checked by a pure
  test. Sessions outside `app.slice` run at the user manager's 0 and outlast a
  landing; the user manager's and `app.slice`'s scores are the owner's.
  [Decision record](records/notebooks/decisions-log.md#landing-protection-lives-with-the-landing-12-03)

- **TypeScript records are a worker proof.** When a task change owes any
  TypeScript record step, the worker runs all three backends and their shared
  oracle against the submitted commit's pin. The task reviewer verifies the
  results before the change enters the queue. The full check submits automatic
  record updates through the [Records workflow](#records).
  [Decision record](records/notebooks/decisions-log.md#typescript-records-are-a-worker-proof-12-01)

- **Proofs carry across unchanged inputs, and review asks once** (12-29). A
  proof stands for a later commit of its task when the diff between them
  touches none of its inputs, an empty diff carrying every proof. The first
  review lists every finding, ranked and marked blocking or non-blocking; a
  later round reviews only the diff since the last reviewed commit. An
  outcomes fixture's `jvm-verifies` runs at landing.
  [Decision record](records/notebooks/decisions-log.md#proofs-carry-across-unchanged-inputs-12-29)

- **Cargo data is attributed to its readers.** A Rust include names its
  exact file. A non-Rust file in a tooling package owes Rust checks through
  its build or runtime reader. Cargo's default package watch still applies
  when a build emits neither a path nor an environment watch. An unmodeled
  build watch fails by name.
  The decoder supplies fast selection. Emitted watches and dep-info
  determine parity for a landing that changes their producers.
  Landing cost buckets read compile ownership from the committed endpoints.
  Package-local runtime endpoints need a declaration even when another rule
  owes their target.
  ([log](records/notebooks/decisions-log.md#cargo-data-follows-its-readers-11-30)).

- **Derived gate inventories follow their check owners** (11-30). The landing
  publishes strict diagnostic counts and the full check records the census
  after its core run. Fallback retirements can carry forward while the
  measured census baseline remains current.
  [Decision record](records/notebooks/decisions-log.md#derived-gate-inventories-follow-their-check-owners-11-30)

- **A Rust test read that selection does not reach is a red.** Selection owes
  the Rust tests only for what their declarations reach, so the wide
  `rust-inputs` step traces the complete tests and fails on any path a test
  opened that a commit could change without owing the tests. Coverage is asked
  of selection per path; the validator's per-operation claims only propose
  candidates. Untracked paths are reported, never owed. It is wide because tracing roughly doubles the tests' time; a red
  bisects to the commit that added the read
  ([log](records/notebooks/decisions-log.md#undeclared-rust-test-reads-are-red-11-17)).

- **Presence says only who holds a tree** (11-28). Detach is recorded at once;
  it decides no disk admission, and reclamation proves a tree unused before
  removing its output. Records are written in the version-1 shape every
  reader parses, so a probe at an older commit reads them correctly. Both
  the landing service and the hourly upkeep rewrite version-2 records,
  turning a pending detach into the detach it requested.
  Plain branch switches remain named, protected mismatches
  ([log](records/notebooks/decisions-log.md#disk-admission-is-statfs-against-a-floor-11-28)).

- **Gate disk reclamation follows declared writers.** Older green raw costs
  can go only after a known materialized summary with zero reader errors,
  beyond the newest three completed runs. Red, hand-run and unmaterialized
  runs keep raw costs 7, 3 and 14 days past their recorded end, the first
  reason a run has setting its age (`RAW_COST_KEEP_DAYS`;
  [log](records/notebooks/decisions-log.md#raw-costs-expire-by-why-they-are-kept-12-19)).
  Only declared gate-run roots are
  inventoried; routine non-runs and known red policy keeps stay quiet.
  Interrupted/cleanup-failed reds stay outside the completed window; invalid
  green completion and unknown/lifecycle/hold refusals remain visible.
  Summary validation streams bounded decision facts, once per summary
  identity. The hourly survey runs outside memory admission. Pool and cache
  upkeep and the full count and sweep run in distinct bounded units inside
  the coalesced maintenance job, after admission. Pressure reclamation runs in
  `DiskCapacity`. Cargo
  `target/tmp` is metadata, outside legacy scratch retirement. Pin waits and
  pidless-lock grace use the shared monotonic clock capability. Every declared target uses its own generation for obsolete profiles;
  current output stays. Pressure and idle upkeep keep two compatible warm
  free trees. Compiler tests and interop write into explicit scratch roots;
  only clean free trees offer those roots and the bounded legacy migration
  ([reclamation decision](records/notebooks/decisions-log.md#gate-disk-deletion-policies-11-25),
  [hourly survey decision](records/notebooks/decisions-log.md#the-hourly-survey-runs-outside-the-machine-line-12-20)).


- **Service incremental state is an LRU counted in builds.** No current-unit
  set can be read back from a target (the directory name is a hash of
  rustc's), so the landing and full-check targets evict incremental crate
  directories none of the last 20 compiling builds touched, under cargo's
  own profile locks, and report the size against a bound in the hourly count
  ([log](records/notebooks/decisions-log.md#service-incremental-state-is-retained-by-builds-11-25)).

- **Pool preparation validates every registered lease.** Retired:
  superseded by **Disk admission is statfs against a floor**, which takes no
  leases or claims ([log](records/notebooks/decisions-log.md#disk-admission-is-statfs-against-a-floor-11-28)).

- **Disk-held refusals distinguish bytes from target ownership.** Retired:
  superseded by **Disk admission is statfs against a floor**; a disk-held
  answer names only the statfs reading it was set aside by (`diskHold`)
  ([log](records/notebooks/decisions-log.md#disk-admission-is-statfs-against-a-floor-11-28)).

- **Pool transactions publish state, never scan trees.** Capacity observations
  prepare outside the shared pool lock and validate a monotonic generation
  before granting. Reclamation intents and nonwaiting resource owners protect
  long work without retaining that lock. Advisory phase records never decide
  ownership or a verdict.
  ([log](records/notebooks/decisions-log.md#pool-transactions-publish-state-never-scan-trees-11-24)).

- Composed Rust selectors project targets inside one validated batch. Only
  replay answers, authority and metadata facts survive a projection; full
  snapshots do not. Every fact is revalidated before publication, and a later
  call starts fresh. Step discovery releases its inference cache before Rust
  selection; the final detached input graph remains memoized
  ([log](records/notebooks/decisions-log.md#composed-selectors-project-within-one-validation-boundary-11-23)).

- **A missed benchmark night gets the next controller start.** After a slot
  ends without a measured record, benchmarks start on the newest verified
  before another core, wide or records run. Measurement queues at full-check
  rank within the session budget; only a measured record clears the overdue
  state. Readers infer a missing marker for a stored due slot after an
  unmeasured night, preserving explicit values. Existing work finishes,
  landings retain priority, and stale cores can start beside the benchmark
  unit at their existing rank
  ([log](records/notebooks/decisions-log.md#missed-benchmark-nights-get-the-next-start-11-24),
  [state adoption](records/notebooks/decisions-log.md#stored-due-benchmark-nights-retain-their-priority-11-24)).

- **A pending whole program still declines at compile time.** Its module
  evaluation cuts and host dependence are checked before its pending answer,
  so a cut program is red, or listed, at the landing that adds it, not first
  at the records commit
  ([log](records/notebooks/decisions-log.md#a-pending-whole-program-declines-at-its-own-landing-11-23)).

- **A pending fixture's compiled run is judged at its own landing.** A calls
  fixture with no oracle row still runs its compiled side. Its declines,
  unbound calls and aborts use the same fixture allowances as recorded runs.
  A case past its CPU allowance is a timeout verdict. Any other stop is an
  instrument hold. Comparison with node waits for its record
  ([log](records/notebooks/decisions-log.md#a-pending-fixtures-compiled-run-is-judged-at-its-own-landing-12-12)).

- **Partial example coverage is judged by fixture.** A partial's prepared
  roots must match the source refusal registry, or its loss must fit a
  named policy allowance. Failures name the fixture for culprit proof.
  ([log](records/notebooks/decisions-log.md#account-for-partial-example-coverage-by-fixture-12-18)).

- **A core records regression withholds the proved oracle shards.** The controller keeps
  the owner and evidence, applies unrelated rows, and holds when attribution
  or replay is unsafe. Each withheld shard has a full-check task line with
  its owner and proof. A current fixture or generator identity change, or a
  newer owner fix active on both the measured and accepted lines, allows a
  replacement. Inverse messages can suppress fixes through full or
  abbreviated commit IDs. Landing replay checks the owner fix again
  against its base.
  The hold clears when that shard lands
  ([log](records/notebooks/decisions-log.md#withhold-program-oracle-shards-that-red-the-core-12-14),
  [replay](records/notebooks/decisions-log.md#revalidate-oracle-owner-fixes-at-landing-replay-12-14),
  [abbreviated inverses](records/notebooks/decisions-log.md#resolve-abbreviated-owner-fix-inverses-12-14),
  [task lines](records/notebooks/decisions-log.md#report-a-task-line-for-every-withheld-shard-12-14)).

- **Run temporary cleanup owns normal and forced exits.** The run's explicit
  lifetime and identity-bound systemd backstop share one guarded remover.
  Bounded diagnostics live beside the logs before scratch is discarded;
  unknown historical temporaries receive no new deletion grant
  ([log](records/notebooks/decisions-log.md#run-temporary-lifetime-11-23)).

- **A stale catch-up core precedes owed wide once per verified.** The cycle
  uses the same eligibility as launch ranking. The postponed wide retains its
  schedule and gets its next eligible turn if verified stays unchanged, across
  restarts and new red main candidates. In-flight work finishes
  ([log](records/notebooks/decisions-log.md#stale-core-precedes-wide-with-a-bounded-postponement-11-23)).

- **Gate pin retention follows live ownership.** The pin owner serializes
  publication and per-run leases with pruning, stages executable bytes outside
  the lock, and retains all held folders plus ten recent unheld ones. Unknown
  ownership protects the folder and appears in the hourly count
  ([log](records/notebooks/decisions-log.md#gate-binary-pins-follow-run-leases-11-20)).

- **Cost observations retain session identity independently of files.** Pool
  snapshots are written only on a structural change, excluding clock and rusage
  changes, or to resynchronize after an intervening state-bearing event. Compiler
  cost sessions retain explicit session keys. Their runner-owned Unix channel
  publishes one durable gzip worker stream, with per-step capabilities and
  nonblocking timed sends. Legacy process files remain available only without
  a channel. Tooling fixtures revoke the enclosing telemetry packet before
  relabelling their diagnostic step. Bounded pending appends pause producer
  sockets until the writer drains; disk load cannot fail publication. A write
  failure poisons the durable producer, which never publishes a final archive.
  Readers group sessions in the legacy logical-file order so phase
  populations and case ordering remain unchanged
  ([log](records/notebooks/decisions-log.md#runner-owned-compiler-cost-publication-11-26)).

- Mutable Node resolution sessions belong to their prepared run, independently
  of reusable dependency images. One shared locator validates the captured
  scope root and owner birth for preparation and emission. Sealed children
  borrow the parent's scope; unsealed entries own and join their own helper.
  A completed or replaced holder still refuses, without deletion or restart.

- **Held oracle records have stable classifications and behavioral identities.**
  Version-2 budgets retain phase, outcome, bound and signal; raw measurements and
  failure messages stay in run evidence. Their revision binds runtime recipe and
  validated package content, not installer implementation. Measured driver
  digests remain provenance and never schedule refreshes.

- **Cross-process fixture records are published atomically.** A consumer may
  wait for a record's existence and read its complete bytes once. Producers use
  `durableRecord`, explicitly included in their staged executable inputs;
  injected command fragments carry the `generatedJavaScript` source brand so
  the publication audit checks them before execution. Existence-only markers
  and deliberately incomplete stream controls retain their separate contracts.

- **A record root has one identity across command modes.** Recording and applying
  use the entry's single resolved root. Type-project identities classify local
  paths with relative containment, so equivalent root spellings cannot turn
  local inputs into absolute host names. A source change remains a source
  change; a trailing separator is not one.


- **Withdrawal cancels and certifies the running check.** The queue owns one
  watch on its durable withdrawal directory, armed before taking entries and
  re-read after each subscription. Watch setup failures refuse service startup;
  watch failures hold rather than silently losing cancellation. The entry's
  signal reaches admission, candidate commands and retry boundaries. One
  spawn-captured, PID/start/session-fenced process-group capability sends
  SIGTERM to the actual command group, including payloads behind GNU time.
  Candidate entries join their children; the gate's existing scope owner
  certifies its root before the landing releases and joins its started job.
  Only then is the entry answered withdrawn.

  An unproved drain retains the run, tree, hold and started job, publishes a
  named held status with the run directory, and takes no further entries.
  Later child closure resumes certification. Repeating
  `check.ts withdraw <id>` wakes a failed certification through the same watch;
  it neither creates replacement work nor declares live work withdrawn.
  Persisted spawn birth facts grant only read-only empty-group certification
  after service restart. On the same boot, emptiness excludes every live
  process with the recorded PGID and session born at or after that birth; a
  different boot proves the old processes gone. The existing dead-runner gate
  root owner alone may reap its scopes. Pending cancellation is certified
  before any warm-tree preparation, including after power loss.

  The final withdrawal read and main's compare-and-swap share the queue lock.
  A withdrawal winning that transition prevents publication; after publication
  begins it reports too late. A failed compare-and-swap returns to the
  cancellable phase. Existing cleanup guards remain unchanged
  ([log](records/notebooks/decisions-log.md#withdrawal-owns-the-live-landing-drain-11-16)).


- **The token pool decides an aborted wait's grant.** A client whose wait
  aborts after its request is sent withdraws it rather than closing the
  connection. The pool orders the withdrawal against its grant: a waiting
  request is cancelled and answered `withdrawn`; a granted one, including a
  sized grant pending behind its answer, keeps its grant and size, and its
  `go` answers the withdrawal. The caller owns that grant, and the census feed
  returns it as an offer with its path, so every grant is a dispatch or a
  returned offer. A runner gone before answering grants nothing more
  ([log](records/notebooks/decisions-log.md#the-token-pool-decides-an-aborted-waits-grant-11-17)).

### Landing attempts keep worker lifetimes asynchronous

A landing's compiler build, step attempts and contract probes use the candidate
launcher's asynchronous form. Its synchronous form remains for the full check's
synchronous measurement and record transaction contracts; both share one request
encoder and child-receipt decoder. Candidate Node, argv, environment, descriptor
passing and output limits have the same owner in both forms.

After the first step attempt, the landing releases and joins the build sampler
before starting a retry. Disk ownership spans the awaited build. A final
`landing.json` is published only after the build's started job and sampler have
drained; primary and cleanup failures both remain visible. The worker's existing
stop guard stays in force. Drain diagnostics distinguish the worker thread's own
exit-hook wall timestamp, read through shared memory, from the parent's observed
exit event. The hook timestamp is not a claim about the kernel's exact thread
death; an absent timestamp remains explicit after forced termination.

- **A run closes the oracle image it creates.** Cold preparation exclusively
  acquires an image tree and registers its directory identity with the run's
  temporary owner. A drained failed close drops only those registered trees,
  retaining identity files and reporting each removed path and allocated bytes.
  Borrowed images and pre-existing unregistered images receive no ownership
  grant. An image whose guard refuses is kept by name while valid siblings
  can drop; the failed temporary still registers its full retained bytes.
  Replacements, aliases and live holders refuse image disposal. A registered
  closed temporary cannot be acquired again: `NTS_GATE_RUN_DIR` names one run
  lifetime, and a new run needs a new directory. Live inherited handoffs and
  retries within an open run retain their existing lifetime. Interrupted-run
  discovery and recovery are not enabled
  ([log](records/notebooks/decisions-log.md#run-owned-oracle-image-disposal-11-16)).

- **Recorders compose independent families.** `record-pending.ts` is the one
  production table of record families, their check steps and recording order.
  `recorder-core.ts` owns generic audit transactions and delta transport without
  importing a family or compiler parser. Each `*-record-family.ts` owns its
  population, format rules and source identity. Command entries prepare their
  oracle explicitly, then pass the sealed environment to `recorder-command.ts`
  for supervised execution. `copyFixtureProject` stages an explicit-root
  fixture project from its unchanged config and authoritative `files` list,
  including relative runtime and local type source edges and triple-slash
  paths. The local type context grants no runtime assets and never resolves
  installed packages; those remain owned by the sealed oracle image. The
  helper uses `copyModuleClosure` and grants no installed Program. Explicit
  oracle entries seed original-owner discovery through `projectFor`; each
  owner keeps its unchanged configuration and local Program sources while
  installed facts are validated at their source and remain image-owned. A fixture
  composes the core and its own family;
  composition controls retain the complete production table
  ([log](records/notebooks/decisions-log.md#independent-record-families-11-16)).



- **Resource acquisition and option identity share their real owner.** A Node
  resolution helper launches with the explicit environment that supplied its
  expected options and reports its actual arguments and `NODE_OPTIONS`.
  A token controller validates the canonical packet before requesting a lease;
  if binding fails after a grant, it releases and drains that lease while
  retaining the binding and cleanup errors
  ([log](records/notebooks/decisions-log.md#resolver-launch-and-token-binding-ownership-11-15)).
- **Benchmark compile identities are checked before compilation.** The landing
  tree check shares the recorder's source and driver inventory comparison,
  keeps new cells pending and compiles nothing. Compiler provenance does not
  invalidate rows; case and compile-driver inputs do.
  The benchmark population is one compiled-program project-members declaration:
  its case member selects shallow directories, each own config wins, and absent
  configs use the build's declared default and generated whole-directory recipe.
  Program resolution supplies sources; compiled runtime assets remain inputs.
  A fixtureInput grant exactly naming a member population substitutes only that
  namespace: staging records its private data owner without building source
  members. The fixture validates its private cases through the same production
  member/default-config recipe; other populations retain normal discovery
  ([log](records/notebooks/decisions-log.md#2026-11-16-check-benchmark-compile-identities-at-landing-546)).

- **Project reads belong to one selection run.** The canonical step graph and
  the Rust declaration walk share physical answers within one source, installed
  TypeScript and dependency catalog view. The complete project recipe keys each
  read in that view, including its config or generated inputs, compiled-program
  nearest-config lookups and corpus policy. Each Program has its own filesystem
  transaction. Each reader validates the shared answer in its own scope and
  attaches its own reader and target provenance. Batch dispatch uses the
  caller's granted slots, with one slot running inline. Each lane lazily
  authenticates its installed TypeScript once. The selection releases its
  answers on success or failure. Standalone descriptions retain fresh reads
  ([log](records/notebooks/decisions-log.md#selection-walks-share-physical-project-reads-12-27)).

- **Rust publication belongs to one owner.** `nts-publication` stages files,
  links and immutable directories in an exclusively acquired sibling claim
  named by process ID and a process-wide serial. Collisions are retried without
  removing an existing claim. The producer creates the initially absent payload.
  Files and links publish by one rename; a host refusing replacement reports an
  error without removing the target as a fallback, including on Windows.
  Directory replacement and legacy directory-to-link conversion use a portable
  parent-directory lock, quarantine and restore. One retained lock file per
  parent bounds lock metadata as target versions change. The synchronous owner
  refuses same-thread re-entry for a canonical parent; competing threads wait
  on its process registry, and the OS lock coordinates other processes.
  A failed restore retains and names the
  recovery path. Surface staging, publication and pruning share an identity
  lock; pruning skips private namespaces and recognizes committed entries.
  Cleanup touches only the acquired claim and retains errors beside the primary
  failure. This provides atomic visibility, not fsync durability. The Rust token
  audit rejects filesystem renames outside that owner; test-only declarations
  confer no production exception
  ([log](records/notebooks/decisions-log.md#rust-publication-owns-each-writers-staging-11-15)).

- **A superset race guard is an observation, not a selection input.** Landing,
  pinned and full-check source trees are committed and clean. A guard that
  snapshots a candidate superset but compares only the eventual recipe members
  cannot depend on a non-member's content or status. `dependency-source-inputs`
  retains those reads in `runtimeFiles` and observation-only metadata for trace
  claims and full source validation; ordinary module or data visits promote
  actual members to selection `files` in either order. Installation-status
  inputs remain selection inputs, as do the installed catalog's target recipes.
  A dirty source is refused by the committed-source owner.


- **Affinity commands have their own entry.** Runner code imports the affinity
  library; shell launchers execute `tooling/gate/affinity/main.ts`. Fixtures
  stage both through their actual command roots, then may replace the command
  without changing library exports or inventing a second module layout.

- **Product type projects share tooling's diagnostic ratchet.** One registry
  supplies the existing strict gate step, read-only pending discovery and input
  declarations. Each project uses its own declarations and has independent
  per-module limits and a complete inventory. New projects follow the ordinary
  pending-record rule; the green core records cycle measures their first rows.
  A recorded project's limits never rise, including after a source edit, and a
  records delta applies only to the complete input identity it measured.
  Genuine source deletions require the owner's no-entry observation; an existing
  source omitted from its Program refuses. A rename is a deletion plus a new
  module, whose diagnostic limit starts at zero
  ([log](records/notebooks/decisions-log.md#product-projects-share-the-type-ratchet-11-15)).

- **Pinned corpora coexist by revision.** AWFY, TypeScript and test262 have
  plain revision data files under tooling/bootstrap. Rust includes those same
  files as constants; TypeScript's definition verifies its native-checker
  version before acquisition or reuse. One registry feeds bootstrap, linking
  and private fixture preparation. The shared corpus owner publishes each
  checkout under third_party/<slot>.d/<pin>, and each candidate links its own
  selected pin before running suites. Fresh bootstrap fills empty slots while
  retaining nonempty legacy directories. Existing shared checkouts never move;
  a pin change needs no manual migration. Node retains its authenticated
  immutable release/identity pair owner
  ([log](records/notebooks/decisions-log.md#pinned-corpora-coexist-by-revision-11-15)).

- **AWFY reference inputs have one corpus pin.** Bootstrap, linking and reference
  readers consume `tooling/bootstrap/awfy.pin`. The shared corpus owner takes a
  pin source, upstream URL, sparse set and slot. Acquisition publishes a fresh
  checkout at `third_party/are-we-fast-yet.d/<pin>`; an existing checkout is
  verified without moving it. Each tree links its own selected pin, while the
  legacy directory and older trees remain untouched. A pin bump needs no manual
  checkout procedure: the candidate acquires its missing pin before linking.
  Rust embeds the data pin and resolves its selected directory once during build
  setup. AWFY provenance URLs must name the pin. A missing acquired corpus gives
  both AWFY reference cells the same named unavailable reason and acquire command,
  before either reference compiler starts. Present corpus cells are unchanged.
  A pin edit reaches its benchmark readers through their data declarations
  ([log](records/notebooks/decisions-log.md#awfy-reference-corpus-is-pinned-11-15)).


- **One graph owns three file roles.** Selection retains all input `files`;
  producer identity hashes `placingFiles`; fixture reproduction copies
  `stagingFiles`. The staging role includes modules, declared data and compiler
  or Node observations. Nested source/status fence populations are inspection
  only; an explicit population entry stages itself, and any reproductive visit
  promotes a shared path. Source validation keeps the complete observations.
  Immutable fixture ownership also requires a reproductive owned visit: a data
  population cannot revive an inspection-only file's immutable ownership.
  Fixture staging finishes before private mutations.


- **Runtime module edges follow Node stripping.** Clause-level `import type` and
  `export type` do not make runtime inputs; the tooling type project owns them.
  Named type-specifier lists retain the module's side effects. Parser-free
  population, identity data and host-environment utilities have independent
  owners, so consuming them does not acquire executable preparation or Git
  fence inputs. The fences retain their own observed populations.


- **Load diagnosis uses the real test owners.** An on-demand tooling round
  shares one owner-bound quota between ready load and the real collector and
  CLI harness. It adds no gate step or elapsed-time verdict. Failures are
  inspected before stability repeats
  ([log](records/notebooks/decisions-log.md#tooling-contention-is-an-on-demand-round-11-15)).

- Tooling and measurement slices use the shared transient creator and bind to
  their actual user-manager owner unit. They retain an empty start until members
  arrive, and stop with that owner even when no process cleanup runs. Setup
  refuses with a scope rerun command when no bindable owner exists.

- The config audit builds in a temporary copy of its declared tracked workspace
  and external inputs, retaining working edits while excluding ignored outputs.
  One declaration list owns selection and staging, so an undeclared external
  reference fails the private build. The copy remains alive through diagnostic
  capture and is removed after the compiler drains.

- **Free build profiles have independent reclamation grants.** Unknown target
  siblings remain named by path and known writer. They do not veto proven
  Cargo profiles in a free tree. The warm compatible pair and each profile's
  live ownership remain protected under both locks. Admission refusals retain
  the decisions that prevented reclaiming enough space.

- **A tagless Cargo target can prove its profiles independently.** A regular
  `.cargo-lock`, Cargo fingerprint receipts and the recognized profile layout supply provenance
  when the target directory was created before Cargo wrote to it. A whole
  target needs provenance for every profile and only approved top-level
  entries. Pressure and hourly upkeep retain two compatible warm free targets.
  [Decision log](records/notebooks/decisions-log.md#reclaim-tagless-cargo-output-12-16)

- **Pressure reclamation uses ownership provenance**: only approved rebuildable
  outputs and clean unbuilt pool checkouts may be removed under the capacity
  lock. Current service builds remain, and two compatible free targets stay warm. Non-dumpable
  processes outside nts are recorded by cgroup provenance; unreadable tool
  processes or cgroups refuse
  ([log](records/notebooks/decisions-log.md#pressure-reclamation-uses-ownership-provenance-11-14)).
- **Node harness helpers belong to sealed execution.** Pure declaration and
  path helpers share the runtime inventory, byte identity and strip-only
  transform. User oracle projects retain their own config and source closure
  ([log](records/notebooks/decisions-log.md#node-harness-helpers-are-sealed-runtime-11-14)).

- Local process forwarders keep their command parameter first. The source
  audit checks that one direct forwarding hop; Git arguments at callers use
  the shared argument owner without parameter-flow inference.

- **Stall diagnostics preserve scope and time.** Native histograms retain real
  percentiles per window, and PSI retains each scope's identity and cumulative
  counters. Shared exposure is distinct from a causal step charge; all meters
  close before the terminal record
  ([log](records/notebooks/decisions-log.md#runner-delay-and-pressure-11-14)).

- **An owned root can end before its cleanup runs.** The run retains the
  acquired cgroup device and inode independently of its ownership receipt.
  Cleanup accepts the same empty root, or an absent path whose exact unit is
  inactive or unloaded. A changed, populated or live-unreadable root still
  refuses. The owner binds every pressure read, including the first, to that
  identity before and after the read; replacement or removal leaves the new
  point unaccepted. Worker PSI retains its last actual counters and observation time,
  plus the time departure was observed; it supplies no new terminal counters.
  Worker exposure ends at that real sample, and a new step cannot start after
  departure. Successful ownership cleanup leaves a canceled run interrupted
  and non-green
  ([log](records/notebooks/decisions-log.md#owned-root-departure-11-14)).

- **Conservative reach remains explicit and non-placing.** A declared wide
  namespace may retain a harness's input obligations without pretending to be
  an exact generated Program. Immutable bytes, recursive presence and reader
  context survive records and handovers; the census identifies the wider paths.
  Runtime identity components still require their captured kind/link facts
  ([log](records/notebooks/decisions-log.md#conservative-runtime-inputs-remain-visible-11-14)).
- **Fast selector records inherit derivation authority from accepted bytes.**
  Current keys alone cannot authorize a narrowed payload. Accepted-byte equality
  permits reuse after fresh input validation; stale accepted records use the
  live graph, while new records must pass actual derivation checks
  ([log](records/notebooks/decisions-log.md#selector-records-bind-accepted-derivation-11-14)).
- **Derived reader facts preserve the operation and context.** Project callbacks
  and explicitly selected Node scope discovery retain typed non-placing facts,
  alias provenance and immutable byte reads in the canonical graph. Selection
  respects byte, presence and type semantics; staging validates the source and
  refuses non-portable destination answers
  ([log](records/notebooks/decisions-log.md#derived-reader-facts-keep-their-operation-11-13)).
- **Rust input observations separate attempts from outcomes.** Cargo supplies
  source identity; the observer reads fresh task facts and joins native drain
  and stream publication before accepting coverage. Notification continuation
  proves neither a successful read nor exec
  ([log](records/notebooks/decisions-log.md#rust-input-observations-keep-unknown-outcomes-11-13)).
- **Runtime attempts keep their original anchors and ABI evidence.** Grouped
  subjects retain cwd, process identity, scalar arguments and argument positions.
  Cwd changes preserve the bound invocation source. Platform flag interpretation
  requires authenticated raw and observer receipts; missing evidence stays unknown
  ([log](records/notebooks/decisions-log.md#runtime-attempts-retain-their-own-anchors-and-abi-evidence-11-14)).
- **A Rust input capture is read once, from its raw.** The raw capture is the
  only authority: coverage validation derives its attributed rows straight from
  it, and no index of them is written or read back. The traced tests read only
  each raw's terminal record and digest, for its replay receipt; validation
  holds the receipt to the raw it derives from
  ([log](records/notebooks/decisions-log.md#a-rust-input-capture-is-read-once-from-its-raw-12-26)).

- **Test event transport gets a turn before each case.** Queued child reports
  get a serialization opportunity before later synchronous work. Completion
  still requires the parent's actual test events. The shared test entry owns
  that boundary, keeping fixture clocks separate from transport and preserving
  the existing idle guard.
  ([log](records/notebooks/decisions-log.md#test-reports-precede-synchronous-work-11-13)).

- **Tests supply scheduling decisions:** firing and cancellation are events
  supplied to the existing scheduling owner; real-process controls prove wiring
  behind readiness. This keeps a loaded machine from changing an assertion's
  meaning and makes borrowed scheduler lifetime explicit
  ([log](records/notebooks/decisions-log.md#test-scheduling-is-supplied-11-13)).

- **Oracle-preload leaves own one-file projects:** shared pure helpers reached by
  an oracle preload live in their own directory with a one-file `tsconfig.json`.
  Their callers use the same source bytes without pulling an unrelated tooling
  project into the public TypeScript compilation.

- **Every Git invocation disables optional index refresh.** One argv owner
  protects command positions without a classification of which subcommands
  only observe. Required mutation locks still work. Existing unprotected
  source sites have a tool-written ceiling that only falls
  ([log](records/notebooks/decisions-log.md#git-observers-never-refresh-another-trees-index-11-12)).

- **Owner publication and reclamation are separate atomic operations.** A
  complete hard-link publication prevents an empty owner becoming visible;
  a short reclamation flock prevents a stale dead-owner read deleting a new
  live owner. Normal ownership retains the existing process birth identity
  and old-format compatibility
  ([log](records/notebooks/decisions-log.md#owner-locks-publish-before-they-can-be-read-11-12)).

- **The full-check controller follows landed main.** The installed supervisor
  tries main's code and falls back to verified after three startup failures
  or crashes on the same main SHA. Each new main SHA gets a fresh trial.
  The supervisor takes its own updates from verified. A new controller
  adopts existing measurements, records and benchmarks by unit name before
  reusing their trees. Completed measurements keep their measured verdicts
  ([log](records/notebooks/decisions-log.md#the-full-check-controller-follows-landed-main-11-29)).

- **Verifier setup belongs to the run.** Compiling the driver is shared
  preparation; verification stays isolated by project. A reusable baseline
  requires complete facts on both admission and read, so an infrastructure
  failure cannot permanently prevent reuse after the instrument is repaired.
  ([record](records/notebooks/759-jvm-verifier.md)).

- **Oracle publication owns its emitted module closure.** A runtime import may
  add a nested leaf without editing a second module list. Parsing belongs to
  the producer; SDK-free readers consume canonical, hash-bound JavaScript
  through the pinned bootstrap.

- **Contributor proof uses the prepared inner loop.** `inner.ts` prepares the
  oracle seal and builds the compiler, then runs the gate's `tests` step over
  the Rust test targets the landing's reach selection owes, from the same
  derivation, so a change that passes it is not red in the landing's tests
  step for a target it skipped. Reach includes the backend crates for every
  change that can alter them, since a core change that passes core's tests
  has broken a backend's more than once. A failed selection runs every
  target
  ([log](records/notebooks/decisions-log.md#the-inner-loop-tests-the-landings-reach-selection-12-06)).

- **A proved core culprit survives an advance of main.** Red at the culprit
  and green at its parent stay valid at those commits. If later landings reach
  the proved failures, one targeted probe can establish a fix forward and
  give later searches a green boundary for the covered subjects. Otherwise
  the controller acts on the historical proof, composing the inverse on current
  main or publishing a conflict under the landing publication lock
  ([log](records/notebooks/decisions-log.md#a-proved-core-culprit-survives-an-advance-of-main-12-07)).

- **A proved wide culprit survives an advance of main, and an adopted probe
  decides as a live one** (12-10). The core rule above holds for wide
  culprits too. Reach is judged per failed step, never per part, and an
  unknown reach counts as reaching. The revert and the issue comment name
  the pin, the proof's pair, each later commit's reach and the deciding
  recheck. A restarted controller replays a finished starting probe at its
  pin
  ([log](records/notebooks/decisions-log.md#a-proved-wide-culprit-survives-an-advance-of-main-12-10)).
  A step that starting probe left unmeasured waits for the next run; it does
  not hold the search of the measured red steps
  ([log](records/notebooks/decisions-log.md#an-unmeasured-step-waits-and-the-measured-reds-are-searched-12-10)).

- **A search aims at the red tip's subjects** (12-05). On a step whose
  identity rows are stable subjects, a probe counts as red only when it
  fails one of the red run's own subjects. A probe whose identity cannot be
  read is skipped, never green. A standing culprit without that identity
  is judged again on its own red probe
  ([log](records/notebooks/decisions-log.md#a-search-aims-at-the-red-tips-subjects-12-05)).

- **Count bands are empirical per column:** the calibration owner writes the
  samples, observed ranges and cohort provenance into results. Native
  repeatability stays an instrument check; JIT tiering spread is reported,
  while supplied observations prove its classification. A finite empirical
  range cannot make two real JIT draws a deterministic landing verdict.
  ([log](records/notebooks/decisions-log.md#count-bands-are-empirical-per-column-11-12)).

- **Disk admission is statfs against a floor** (11-28): a job is admitted
  while the filesystem it writes is at or above its floor; there are no
  promises, claims or forecasts. Below it, reclamation runs by watermark and
  the job waits on statfs. ENOSPC is retried once as infrastructure, then held
  by name; one known only from a step's own output takes the verdict it
  failed with after that retry, and at once in the full check, which measures
  a red again before acting. Nothing sizes a step's temporary. Clippy has one declared cache on every route
  ([log](records/notebooks/decisions-log.md#disk-admission-is-statfs-against-a-floor-11-28)).

- **A started job's disk wait pauses its growth and resumes by rank** (12-25):
  the waiting process holds back the outermost entry that measures it while
  the wait is all that job does, and gives it back only through a start
  decision in that entry's line, at the job's rank and arrival, reading the
  disk again after it
  ([log](records/notebooks/decisions-log.md#a-started-jobs-disk-wait-pauses-its-growth-and-resumes-by-rank-12-25)).

- **A gate step takes its build target's disk before memory** (12-25): the
  runner admits a Cargo step's target by statfs before its slots, lock and
  line start, and reads it again once its start is committed; refused then,
  the step is requeued, holding nothing, and comes back only through a start
  decision
  ([log](records/notebooks/decisions-log.md#a-gate-step-takes-its-build-targets-disk-before-memory-12-25)).

- **Full-check disk waits and issue scratch have reported limits.** The
  measurement observes its candidate's own wait. The hourly survey raises a
  disk-wait alarm at 15 minutes and reports an issue's census usage above
  40 GiB on a device the full check's tree or target uses. The budget reports
  usage and leaves deletion to the approved retention kinds.
  ([log](records/notebooks/decisions-log.md#full-check-disk-waits-and-issue-scratch-have-reported-limits-12-21)).

- **Compiled cleanup follows observed ownership.** Inactivity and CPU decisions
  consume supplied observations; real-child controls use readiness barriers.
  Post-kill cleanup has a minutes-scale wedged-instrument guard, rather than
  treating ordinary scheduling delay as failed cleanup
  ([log](records/notebooks/decisions-log.md#compiled-cleanup-follows-observed-ownership-11-12)).

- **Every Rust test route uses one profile owner.** The shared Cargo invocation
  uses incremental `nts-dev` without debug info; the manifest, invocation and
  emitted artifact paths are checked. Inner, frontend, workspace and doctest
  routes have the same contract, and landing verdict reuse requires it
  ([log](records/notebooks/decisions-log.md#one-owner-for-rust-test-builds-11-12)).

- **Pooled cases carry their own measured memory**: stable per-case history
  governs admission, while independent hard caps bound workers. Registration
  verifies the kernel boundary before entry, and completion retains the
  token through final observation and worker drain
  ([log](records/notebooks/decisions-log.md#pooled-cases-own-memory-admission-11-12)).

- **Tooling admission is per entry.** Test files and the selector self-test
  use the common case leases and independent worker boundaries. A fresh Node
  test process preserves file isolation; resident controllers can be reused.
  The controller outside each file scope owns activity and inactivity. It
  authenticates completed assertions on that child's private channel before
  termination; a killed or over-budget file cannot publish a partial pass.
  The collector retains completed failures beside unfinished files and observer
  errors ([log](records/notebooks/decisions-log.md#tooling-files-own-their-memory-admission-11-18)).

- **Persistent scopes retain their kernel allowances across leases.** Fresh
  per-lease observations and meters remain independent of cap publication.
  Registered scope identities determine the ancestor floor until observed
  departure, and unchanged limits incur no manager call. Whole census bounds
  use measured CPU history or the committed baseline through the existing
  concurrent-run rule
  ([log](records/notebooks/decisions-log.md#persistent-worker-caps-and-measured-census-bounds-11-15)).

- **Declared readers place inputs; inference only adds reach:** module assets
  use parsed imports and named module-relative URLs. Anchors do not claim
  trees, directory claims are visible, settled areas name their external
  readers, and an unplaced-input inventory refuses silent expansion
  ([log](records/notebooks/decisions-log.md#declared-readers-place-gate-inputs-11-12)).
- **Generated provenance owes offline freshness:** one input catalog owns
  source URL, hash and version. Explicit acquisition publishes verified bytes;
  every consumer rechecks the payload without network access. Generated bytes
  are compared with the pinned oracle instead of treating a provenance string
  as execution reach
  ([log](records/notebooks/decisions-log.md#pinned-generator-inputs-are-offline-11-13)).
- **Inspection does not establish placement:** `inspectionDirectory` keeps
  immutable byte reads and their precision obligations while the shared graph
  derives placing membership from independent module, file, data and project
  declarations. Repository-wide JVM member checks belong to their declared
  tooling step, with synthetic controls of the same operation
  ([log](records/notebooks/decisions-log.md#inspection-does-not-place-inputs-11-13)).
- **Accepted revision data stays outside candidate reach:** opaque descriptors
  name only captured accepted-main blob reads through the shared Git owner.
  Working-tree readers of those paths keep their independent obligations
  ([log](records/notebooks/decisions-log.md#accepted-revision-data-is-not-candidate-data-11-15)).
- **Wide completion answers its night:** a completed green or red run of the
  current verified answers every nightly slot through its actual end, while
  any verdict retains the existing post-slot start answer. A held straddling
  run can cause only one further nightly attempt on that verified. Start
  retains the minimum-gap origin
  ([log](records/notebooks/decisions-log.md#completed-wide-runs-answer-the-night-11-15)).
- **Negative candidates and membership retain their own roles:** optional
  immutable bytes and immediate names/types share the canonical reader graph
  and fixture context without granting placement. Structural changes remain
  owed through prose shortcuts and runner handovers; the copier verifies
  metadata after genuine input staging
  ([log](records/notebooks/decisions-log.md#metadata-readers-keep-structural-obligations-11-13)).
- **Byte ownership and module traversal are separate:** an exact `fileInput`
  keeps production bytes without entering their graph. Data-directory members
  and exact byte inputs enter that graph only when an independent module edge
  reaches them
  ([log](records/notebooks/decisions-log.md#exact-input-bytes-do-not-enter-modules-11-13)).
- **Fixture contexts and discovered members are explicit:** `fixtureInput`
  carries the copier's private data grants into selection. `moduleMembers`
  shares its literal basename with runtime discovery and future path matching;
  a directly selected config uses `projectConfig`. Module text cannot infer
  dependencies, and every module context retains its immutable inputs
  ([log](records/notebooks/decisions-log.md#reader-contexts-replace-module-text-inference-11-13)).
- **Compiled entries declare their project context:** selection and staging
  consume the same explicit `projectConfig` descriptor. Discovery uses the
  oracle's existing owner and parsed inputs, with no guessed neighbouring config or
  separate copier option
  ([log](records/notebooks/decisions-log.md#compiled-readers-name-their-config-11-14)).
- **Project discovery selects the compiler-matched view.** Each native config
  parse captures its request and ordered matched file names. Selection keys
  replay those requests through the same pinned parser in one lazy, closed,
  parse-only session. Generated requests retain their literal recipe and use
  the generated-config owner. Raw matching directory reads and the metadata
  they alone cause remain acquisition race guards and native claims; they do
  not create selection reach. A read also used by an ordinary Program
  operation keeps its selection obligation, in either acquisition order.
  Compact accepted records retain this role distinction explicitly. Ignored,
  nonmatching build output leaves the key unchanged; matching source changes
  invalidate it. Step selection replays each current request at the committed
  base to retain consumers of removed matched roots. The base Git tree and
  link blobs bind logical and physical ownership names, including intermediate
  aliases, independently of working or tip links. Chains stay inside the source;
  outside or unsupported identities refuse by name. Unrelated and excluded
  deletions add no reach. Config bytes, negative resolution and alias facts retain
  their independent obligations. Compiled programs also retain the emitter's
  actual nearest-config lookups for local non-declaration modules as ordinary
  selection facts, including absent nearer configs. Queried Program modules
  witness genuine ancestor config absences outside the source; a positive
  external config refuses. Type-check-only inputs keep their declared config.
  Within a snapshot, each reader and namespace context composes the detached
  observations produced by its Program transactions. Equal answers retain the
  union of their causes; conflicting answers refuse. Typed facts share a detached
  authority descriptor
  only when it is identical; different authority or Program provenance retains
  separate rows and validation. No Program answer survives its graph scope.
  The producer canonically orders capture owners, requests and role bags, and
  consumes
  snapshots in Cargo inventory order. The codec retains its ordered byte
  contract; verification still requires exact output from that producer
  ([alias log](records/notebooks/decisions-log.md#matched-source-deletions-use-committed-alias-identities-11-19),
  [capture log](records/notebooks/decisions-log.md#reader-context-program-capture-11-19)).
- **Installed Program inputs owe their repository pins:** a declared config's
  installed reads must match the verified installation's finite package catalog,
  including aliases, membership and content hashes. Selection retains package
  identity and depends on the installation inputs and recipe closure; it neither
  installs packages nor grants runtime byte or fixture-copy authority. The source
  owner passes the catalog path and digest explicitly to private endpoints.
  Installation snapshots Git index entries, per-path status and dirty file
  hashes before parser acquisition. After the verified install it derives the
  executable recipe modules, requires tracked regular code, and rechecks only
  those members plus the input identity before publication. Clean members must
  still equal their index blobs; dirty members must equal their captured bytes.
  Unrelated data writes do not change the code generation. An unborn tree uses
  its index, while executing producer code always requires a Git source.
  Missing or stale catalogs owe all Rust targets with a structured reason;
  malformed catalogs and uncataloged positive reads refuse by name. The census
  retains that fallback separately from path reach.
  ([log](records/notebooks/decisions-log.md#installed-programs-depend-on-cataloged-packages-and-repository-pins-11-14)).
- **Unknown reach and explicit full policies have separate inventories:** only
  the unplaced fallback set is ratcheted. Full-by-policy paths name their
  governing rules, and a rule change owes the full gate
  ([log](records/notebooks/decisions-log.md#unknown-reach-is-separate-from-full-policy-11-12)).

- **Step CPU is versioned cgroup accounting:** final counters include descendants
  killed without reaping. GNU time stays a named comparison. CPU histories and
  trends never compare unlike measures, memory histories remain valid, and
  receipt reuse preserves the original CPU basis
  ([log](records/notebooks/decisions-log.md#step-cpu-is-versioned-cgroup-accounting-11-12)).

- **Census phases account for work before a cheaper design is chosen:**
  compiler commands share one recorder, child CPU is waited rusage, and a
  signed unattributed remainder reconciles known phases to scope CPU.
  Missing observations remain unknown, while worker wall stays separate
  from step wall
  ([log](records/notebooks/decisions-log.md#census-phases-explain-scope-cpu-11-12)).

- **Commands share one signal and shutdown owner:** resources lend named
  closers to the entry, cancellation preserves retirement transports, and
  terminal reports follow actual cleanup. One total wedge guard bounds a
  drain; original failures and signal statuses survive cleanup failures
  ([log](records/notebooks/decisions-log.md#one-command-owner-drains-process-resources-11-13)).

- **Imported modules evaluate synchronously:** commands share one entry owner
  without top-level await, and fixture initialization runs in test hooks.
  Runtime imports and Worker closures are checked from parsed syntax, while
  type-only imports do not evaluate their targets
  ([log](records/notebooks/decisions-log.md#imported-tooling-modules-evaluate-synchronously-11-12)).
- **One strict project checks every tooling module:** the gate validates the
  project flags and complete module inventory, and a tool-written per-module
  diagnostic ceiling accepts improvements while refusing increases
  ([log](records/notebooks/decisions-log.md#one-strict-project-for-all-tooling-11-12)).

- **Wide runs follow verified during idle time**: changed verified can start
  a wide run after a four-hour gap, when no landing is queued or running and
  no higher-priority memory waiter exists. The nightly attempt overrides
  the gap and unchanged-commit check before new benchmarks. After two hours
  past its slot it enters full-check admission without waiting for idle;
  daytime runs remain idle-only. Records and running benchmark units keep their independent
  lifecycle
  ([log](records/notebooks/decisions-log.md#wide-runs-follow-verified-during-idle-time-11-12)).
- **Step budgets count execution and expose admission waits**: an elastic
  step with no active case suspends its execution budget only for the
  runner's known memory, priority, slot or frontend wait. Token transitions
  account for short cases between polls. Case supervisors keep their own
  clocks, and a landing's independent ceiling includes all waits. The full
  check's independent run ceiling includes those waits too and holds the
  measurement when it expires
  ([log](records/notebooks/decisions-log.md#step-budgets-exclude-idle-admission-waits-11-10)).
  A step's own recorded disk wait suspends it too, fixed steps included,
  while no case of it holds a token; its CPU still spends the CPU bound
  ([log](records/notebooks/decisions-log.md#a-steps-own-disk-wait-spends-no-execution-time-11-27)).
- **This workflow** (11-06): the landing check, the full check after
  landing, tasks that land within a day, agents per task, and the fresh start
  ([log](records/notebooks/decisions-log.md#fresh-start-11-06)).
- **The full check sweeps approved leftovers** (11-08, 11-09, 11-10,
  11-29, 12-19): stopped runs' scratch past its age by `keep.json`'s rule, its own
  pins of commits that are neither `main` nor `verified`, workers' pins
  three days after their last use that nothing cites (the owner's standing
  rule of 12-19), the logs of gates
  run by hand past three days, full-check run folders past their declared
  age with the hourly sweep's retention guards, and an empty nts slice
  bound to no active unit and older than the count's hour, stopped
  by name. Every other red line stays report-only
  ([log](records/notebooks/decisions-log.md#the-full-check-sweeps-11-08),
  [log](records/notebooks/decisions-log.md#hand-run-gate-logs-are-swept-11-09),
  [log](records/notebooks/decisions-log.md#the-full-check-stops-empty-unbound-nts-slices-11-10),
  [log](records/notebooks/decisions-log.md#full-check-run-folders-are-swept-11-29),
  [log](records/notebooks/decisions-log.md#uncited-agent-pins-are-swept-12-19)).
- **Streams, groups and tasks** (11-10): a stream holds foundation and theme
  groups; a group names its design and rows or executable contracts and
  holds independently landable tasks. Only a ready leaf carries `task`.
  Creation checks the shared card and actual parent roles; the read-only
  hierarchy audit runs at coordinator checkpoints, never periodically.
  Undone work stays visible until main evidence, a retained duplicate scope
  or an adopted superseding decision accounts for it
  ([log](records/notebooks/decisions-log.md#streams-groups-and-tasks-11-10)).
- **Task lines require an acknowledgement:** a stable identity and an issue
  or named reason account for each report. Unanswered rows never age out;
  the controller preserves concurrent answers and only answered history
  expires ([log](records/notebooks/decisions-log.md#task-lines-stay-open-until-answered-11-13)).
- **Records refresh their landing answer before new recording:** the answer
  read before a long core or wide run cannot hold back rows after the previous
  commit has landed or been withdrawn. Both checks use one settlement owner
  ([log](records/notebooks/decisions-log.md#records-settle-before-new-recording-11-13)).
- **Records and the count run beside the parts** (11-09): a part's records
  run records in a unit and a tree of its own while the core runs on each new
  `main`, and a restarted controller adopts it by name; the count runs hourly
  from its own timer and writes its own file
  ([log](records/notebooks/decisions-log.md#records-and-the-count-run-beside-the-parts-11-09)).
- **The nightly benchmarks run in a unit and land on the newest `main`**
  (11-09): nts-bench measures `verified` in a unit and a tree of its own,
  which a restarted controller adopts by name, and its record is published
  on the newest `main` by `main`'s own renderer and followed as records are
  ([log](records/notebooks/decisions-log.md#the-nightly-benchmarks-run-in-a-unit-and-land-on-the-newest-main-11-09)).
- **A deadline benchmark takes a wide search's next probe boundary.** A
  due culprit-search-ranked core starts first. Wide resumes from its saved
  probes after the benchmark attempt. A due night waiting on a wide probe
  carries across one slot, and one attempt serves both slots. If the probe
  is still active at the following slot, the newest slot replaces the
  carried night and the controller reports which night went unrun.
  ([log](records/notebooks/decisions-log.md#a-wide-probe-can-carry-one-benchmark-night-12-21)).
- **One line for the machine, and no reservations** (12-01): every heavy job
  waits in one line, in rank order (a landing's work, a culprit search's or
  stale-verified core's, agents' work, the full check's other runs), and
  starts when live room less the growth still to come of the jobs already
  started covers one start floor. The start is decided again under the
  line's lock and registered before the job leaves the line. Nothing is
  reserved, held, grown or yielded; a step's limits guard against runaways
  only, a job's peak is one figure per key with no width and no per-case
  peaks, and `admit.ts` runs a command the machine's OOM killer took with no
  limit reached once more as an infrastructure failure. Two trials ran with
  no machine OOM since the overlap guard, and waits were about three times
  shorter than under the ledger's reservations
  ([log](records/notebooks/decisions-log.md#one-line-for-the-machine-and-no-reservations-12-01)).
- **Tests own their view of the host**: one complete resource capability
  reaches admission, dependency startup, the machine's line, scheduling and census
  reporting. Omission fails by name. Decision fixtures supply observations;
  kernel wiring controls opt into live sampling and use readiness barriers.
  Test children receive an allowlisted environment with private state per
  fixture; shared content-addressed caches are declared by name
  ([log](records/notebooks/decisions-log.md#tests-own-their-view-of-the-host-11-11)).
  Command liveness is a pure decision over a complete supplied activity/clock
  capability; kernel group identity and readiness-based wiring stay separate.
  Readiness arms execution inactivity. A runner-owned launch shares the
  step's pressure-adjusted allowance with execution, and a delayed launch
  emits its observed entry phase while the step runs. A standalone launch
  retains its wedged-launcher instrument guard
  ([log](records/notebooks/decisions-log.md#step-owned-worker-startup-spends-the-step-allowance-12-01)).
  The gate checks ownership across dependencies and generated launches, and
  runs tooling entries with strict fixture observations and ambient poison.

- **Tooling-file liveness begins at actual spawn.** The collector uses the
  pinned Node spawn channel to bind the executed entry, parent and PID birth
  before reporter delivery. The shared command liveness owner observes that
  entry's rooted descendants: CPU progress, runnable or I/O-blocked threads,
  and test reports renew inactivity. A file with no progress reaches the
  named five-minute hang guard. Missing identity or activity fails the
  instrument when no assertion has completed failing. A definite completed
  failure remains FAIL with the observation diagnostic retained beside it.
  The enclosing step retains its execution budget; file activity
  introduces no separate CPU cutoff. Observation subscriptions and samplers
  close with the collector; timing injection preserves that native lifetime.
  Entry completion and final drain retain every release error without replacing
  a definite completed FAIL. The existing slice owns cancellation
  ([log](records/notebooks/decisions-log.md#tooling-file-liveness-begins-at-spawn-11-14)).

- **Fixture tooling comes from its declared closure.** A private test repository
  stages command entries through `copyModuleClosure`, including their imports
  and named assets. A fixture that compiles TypeScript supplies the same
  `projectConfig` descriptor as its compiling reader. The shared project owner supplies inherited configs, references and roots;
  a compiled entry must declare its config explicitly.
  Private mutations follow staging. A fixture may grant its own populated
  namespace only at an exact declared data directory. The copier refuses an
  undeclared namespace or any replacement of module-owned bytes, and publishes
  `.nts-fixture-inputs.json` with the relative directory, declaring readers and
  fixture owner. Without a grant it stages the complete declared data input.
  Grants contain owners, never source paths or dependency lists; symlinks may
  name only exact production module inputs, never private data. Package
  installations and shell entry scripts remain explicit inputs. The source audit rejects
  selected dependency lists, manual tails and ad-hoc import discovery, including
  in shared helpers. Complete discovered namespace mirrors and byte-only
  identity fixtures are classified separately; a standalone-entry exclusion is
  checked to have no relative dependency. Supplied oracle test contexts must
  already be sealed with `sealOracleRun`, so captures retain the run's holder
  ownership ([log](records/notebooks/decisions-log.md#fixture-tooling-follows-declared-closures-11-12)).
  Data ownership is separate from module membership, so a synthetic corpus
  cannot hide a new runtime dependency
  ([log](records/notebooks/decisions-log.md#fixtures-own-only-declared-data-namespaces-11-12)).

- **Source inspectors share structural facts.** One bounded parse batch feeds
  the host, publication, fixture-copy, profile and module-lifecycle inspectors.
  A module's structural index and selected generated sources are reused rather
  than traversed separately by each rule. The complete finding inventory stays
  identical when the audit engine changes
  ([log](records/notebooks/decisions-log.md#source-inspectors-share-structural-facts-11-12)).
- **Child records publish atomically.** Generated producers use the same
  durable record owner as their parents. The source audit follows actual
  script and eval inputs and explicit source-factory brands; it rejects raw
  JSON writes. The sealed oracle's checked inline writer preserves its loader
  boundary without an inherited record pipe
  ([log](records/notebooks/decisions-log.md#child-records-publish-atomically-11-12)).
- **Infrastructure probes have one wedged-tool guard.** Short synchronous
  questions to tools use one owner, with a minutes-long bound and named
  instrument failures. They preserve synchronous selection and artifact-key
  APIs. Fixtures supply runner results; per-case product bounds stay separate
  ([log](records/notebooks/decisions-log.md#infrastructure-probes-have-one-owner-11-12)).
- **Selector preflight measures endpoint inactivity.** Git and historical
  rule self-tests use the synchronous infrastructure probe. The fan-out
  supervises each endpoint's own output, CPU counters and process state
  before returning a size-limited reply. Classified nonzero answers retain
  their meaning. Unavailable observations hold selection and grant no scope
  ([log](records/notebooks/decisions-log.md#selector-preflight-measures-endpoint-inactivity-12-01)).

- **Measurement admission takes memory and CPUs together**: a measurement
  ticket keeps its rank and arrival in the machine's line while it waits for
  the CPU mutex outside the line; it starts when it can take the mutex
  nonblocking and the line lets it start, under the line's lock. Waiting for
  memory, another measurement or quiet CPUs holds neither. The wrapper is
  the entry point. `record-oracles.ts` releases its named run's planning
  admission before starting the wrapper. A measurement inside an ancestor's job is that job's
  ([log](records/notebooks/decisions-log.md#measurement-admission-takes-memory-and-cpus-together-11-10)).
- **Case retirement is asynchronous cleanup.** A worker retains its scope
  until its final peak reaches the broker, and its parent retains the worker.
  `close()` starts the drain; owners await `closed` before teardown and token
  completion. A departed or wedged broker reports an instrument failure by
  lease and group
  ([log](records/notebooks/decisions-log.md#case-retirement-has-an-owned-lifetime-11-12)).
- **Sampler services have an explicit lifecycle.** A started job's release
  takes its final reading, leaves the line's register and records the peak
  synchronously. Its sampler starts and stops by message, replies with its
  final sample and exits itself. A scoped owner awaits `closed` before
  tearing down any state its sampler or reporter can use; process-lifetime
  jobs drain at `beforeExit`. A failed sampler's named failure is retained,
  together with any cleanup failure; a fixture consumes expected failures
  before teardown.
  `closed` certifies that shutdown; a missing reply or a wedged
  drain is named, and forced termination is only the bounded fallback. Worker
  entries and their module closures contain no top-level await; command bodies
  belong behind main() entry guards. The test-host source audit checks this
  contract ([evidence](records/notebooks/worker-termination-2026-11-12.md)).
- **Older code never rewrites newer state.** Histories return named read-only
  views, operational state refuses, and incompatible receipts fall back to
  execution. Every update or deletion verifies the version again under the
  same owner lock; exclusive-create and immutable link publication preserve
  existing entries. Missing and malformed state remain separate cases
  ([log](records/notebooks/decisions-log.md#future-state-versions-are-read-only-11-12)).
- **Pinned preparation owns only its build.** `pinned.sh` runs its initial
  shared compiler preparation through `admit.ts` with the whole-job `pinned-build`
  key and the selected target's scheduling history. That command's process
  ends before gate entry; the runner's own steps then start through the line.
  No job spans both, and the shell never passes the build's job to the gate. Preparation rusage starts
  after admission, so its duration excludes time waiting for memory
  ([log](records/notebooks/decisions-log.md#pinned-preparation-owns-only-its-build-11-13)).
- **Doctests execute an already prepared Cargo graph.** The shared build
  owner compiles their selected libraries and dev dependencies in `nts-dev`
  before step scopes. Execution requires the matching successful receipt and
  fresh artifacts. Compiler changes cannot charge a cold library build to the
  warm doctest step. Selection still decides whether preparation is owed
  ([log](records/notebooks/decisions-log.md#doctest-compilation-belongs-to-admitted-preparation-11-20)).
- **Doctests do not need the build.** No doc example runs the compiler, and
  their routes withhold `NTS_BIN` and `NTS_SUITE_BIN`, so the step table gives
  `doctests` no dependency on `build`. A change owing doctests alone prepares
  their libraries without building the compiler. In a gate run they follow
  the build step (`after`), which keeps it first on the critical path
  ([log](records/notebooks/decisions-log.md#doctests-do-not-need-the-build-11-29)).
- **Proof jobs have stable history keys**: `hir-compare`, `perf-count` and
  `test262-records` name the prepared-HIR corpus comparison, instruction
  counts and five test262 records. Issue numbers belong in labels and logs,
  so a fresh task can use the warm tree's observations
  ([log](records/notebooks/decisions-log.md#unmeasured-jobs-use-live-accounting-11-10)).
  `tooling/conformance/refusal-diff.ts` starts each project as its own
  `hir-compare` job, so a run holds only its running projects.
  `record-oracles-plan` measures oracle planning, including a named run's
  planner build and preparation. `record-oracles` measures oracle recording
  under the CPU lock.
- **A landing's selection starts at its caller's rank** (11-21): selecting
  a commit's steps is a `landing-selection` job in the machine's line at a
  landing's rank for the service and an agent's for `--dry-run`, and it ends
  before the work it chose starts
  ([log](records/notebooks/decisions-log.md#a-landings-selection-is-ledgered-at-its-callers-rank-11-21)).
- **Memory limits guard against runaways only.** A step's supervisor and
  workers have separate sibling boundaries, each with only a MemoryMax, twice
  what the step was measured to hold, at least a block, with no MemoryHigh and
  no swap, so nothing throttles a step. A step killed at its bound records
  memory pressure. If the machine itself runs out, the kernel kills the full
  check's ordinary work first, then agents', then a culprit search's, and a
  landing's last
  ([log](records/notebooks/decisions-log.md#memory-limits-guard-against-runaways-only-11-10)).
- **CPU ranks follow the memory ranks** (11-17): the CPU scheduler shares a
  contended machine by the line's ranks, as cgroup CPU weights from one
  table, because every run's steps share `nts.slice` and nice alone, set by
  whoever launched a run, left an agent's run equal to a landing's. All of a
  rank's work, including jobs started from agents' shells, runs under
  `nts.slice` at its rank's weight
  ([log](records/notebooks/decisions-log.md#cpu-ranks-follow-the-memory-ranks-11-17)).
- **Worker pressure preserves its supervisor.** The retained step root accounts
  for both sibling subtrees. A worker group has `memory.oom.group` enabled,
  so its process family is killed together. The supervisor stays outside
  the workers' cap and records the outcome. Active commands, instruction
  counters and tooling-test workers use the same worker boundary
  ([log](records/notebooks/decisions-log.md#worker-supervisors-outside-case-pressure-11-11)).

- **A landing closes its issue, and a revert reopens it** (11-09): the
  landing adds `Fixes #N` from the branch unless the change names its issue,
  and the full check comments on and reopens the issue a reverted commit
  names
  ([log](records/notebooks/decisions-log.md#a-landing-closes-its-issue-and-a-revert-reopens-it-11-09)).
- **Records are evidence, never instructions** (11-09): `docs/records/` is read
  when a page, an issue or a code comment links it, a page holds where the two
  disagree, and search tools skip it through `.ignore`
  ([log](records/notebooks/decisions-log.md#records-are-evidence-never-instructions-11-09)).
- **The landing check is its own tool** (11-07): `tooling/landing/` checks one
  change at a time against the newest `main`, and reuses the step runner, the
  path rules and the canonical environment; which platforms may stay unrun is
  standing policy in
  `tooling/gate/verdict-policy.ts`
  ([log](records/notebooks/decisions-log.md#the-switch-11-07)).
- **Counting is the full check's own hourly step** (11-07), never a gate step:
  the machine's state must not turn a landing red or start a culprit search
  with no culprit ([log](records/notebooks/decisions-log.md#the-switch-11-07)).
- **A cloud agent works through pull requests** under
  [cloud-agents.md](contributing/cloud-agents.md) (10-28,
  [log](records/notebooks/decisions-log.md#contributors-and-packages-10-28)).
- **Reporting:** every benchmark result is shown as it is produced, with its
  ratios against node and Bun, the machine's conditions and the verdict
  (regression, improvement or noise), losing rows included. A fix that adds a
  run-time cost is read for what the compiler could prove instead
  ([log](records/notebooks/decisions-log.md#the-bar)).
- **Measuring** (10-28,
  [log](records/notebooks/decisions-log.md#performance-and-process-10-28)):
  rounds of before, after and before again, over at least 5 processes;
  instruction counts decide regressions; wall time has a floor of max(3%,
  twice the spread); where a row's layout range exceeds the effect, the
  layout-interval instrument decides: at least 20 independent code and heap
  layouts per arm, A/B/A brackets in each, and a 99% bootstrap interval over
  the layouts. An interval wholly below zero is an improvement, wholly above
  zero a regression, and one containing zero is noise
  ([how to run it](../tooling/bench/README.md#layout-intervals)). Every
  comparator's version is pinned (node, Bun, the JDK and clang), and every
  report records the machine's load.
- **Every benchmark run is kept** (10-29,
  [log](records/notebooks/decisions-log.md#the-bar)): each run writes one
  record under `results/benchmarks/runs/`, never edited afterwards, with
  every cell (time, spread, checksum, status), the bar's verdict per
  comparator, and the run's metadata. `results/benchmarks/full.md` is
  rendered from the newest complete run. Each backend/comparator's within-run
  ratio is compared with its best compatible prior ratio, using the same
  machine, workload/input and harness contract. A change beyond max(1.05, the
  product of the four current/prior cell spreads) is a ratio loss. The report
  shows the comparator, all four spreads, their product and the prior run.
  Individual timing factors are shown for timed pairs. Missing or unverified
  pairs remain unestablished. A backend regression requires at least one
  established pair and support from every established comparator.
  The nightly reader consumes the backend verdict.
  Workload identity uses an explicit validated semantic encoding: omitted
  default fields and explicit default values have the same identity, and a
  new field requires an identity decision before the producer can publish it.
  The workload declaration is retained beside its source capture. An
  owner-approved correction to a published record must name
  its exact original and replacement Git blobs in the migrations ledger;
  every other byte change remains forbidden.
  The benchmark JSON summary uses this same model.
- **The full check's later additions** (10-28): a sanitized,
  reference-counted differential run over the corpus; the compile-time guard
  extended to code generation and link time. Not built yet. Native
  instruction counts gated per benchmark row against the noise band are
  built, as a core step against verified's snapshot in the full check's own
  storage
  ([log](records/notebooks/decisions-log.md#native-counts-against-verifieds-snapshot-11-29)).
- **Verified count seeds use the controller's recipe.** The controller
  builds the measured checkout in admitted preparation and runs its own
  pin owner. Core candidates own their preparation and runner
  ([log](records/notebooks/decisions-log.md#verified-count-seeds-use-the-controllers-recipe-11-30)).
- **Native count comparisons replay the accepted work size.** Each
  comparable backend uses the accepted repetitions for its warmup,
  measured work and every repeat. The comparison validates the repetitions
  before using the existing count band. New rows and changed identities
  calibrate their work
  ([log](records/notebooks/decisions-log.md#native-count-comparisons-replay-equal-work-12-02)).
- **Culprit count probes use the pinned controller's instrument.** The
  controller supplies the count driver, bands and comparison policy. The
  candidate supplies the compiler, runtime and benchmark sources and runs
  every other culprit step. The count probe key binds the declared closure of
  the count instrument as sorted path and blob pairs, the controller's build
  recipe digest, the verified snapshot digest and the approval fingerprint.
  The controller revision identifies the execution. A controller restart
  with the same inputs can reuse a finished verdict. Compile outcome tables
  belong to the compile recorder
  ([log](records/notebooks/decisions-log.md#culprit-count-probes-use-the-pinned-controllers-instrument-12-03),
  [reuse](records/notebooks/decisions-log.md#culprit-count-probe-reuse-follows-instrument-inputs-12-03)).
- **Owner approvals rebase native counts one cell at a time.** A reviewed
  count, identity and evidence binding applies in both the core and its culprit
  probes. Reusing a probe also requires the same approval record and matching
  evidence for its active entries. An evidence failure holds the search
  until the inputs validate. A verified snapshot absorbs the approval before
  its entry is removed
  ([log](records/notebooks/decisions-log.md#owner-approved-native-count-rises-12-03)).
- **A count driver change settles its approvals.** The change that moves the
  count driver retires every approval at accepted main's driver identity in
  the same commit when verified's snapshot is at another driver, and re-bases
  it with a fresh count when verified is at the new one; the landing refuses
  one left behind, comparing identities under one host's tools. A full-check
  culprit revert, verified by its trailers and its tree (main's with the
  culprit's diff reversed, a deleted pending-when-absent record left absent),
  passes and names the
  approvals it strands and their remedy for the reopened culprit's task
  ([log](records/notebooks/decisions-log.md#a-count-driver-change-settles-its-approvals-12-09)).
- **Landing verdict reuse** (11-11): the core accepts complete landing
  verdicts for the exact checked commit and canonical environment, then
  executes its remaining obligations. The combined result keeps each
  outcome's origin. The wide part executes its full plan on verified.
  ([log](records/notebooks/decisions-log.md#landing-verdict-reuse-11-11)).
- **Platforms:** Apple and Windows programs may stay unrun when their only
  refusals are platform skips. A red that only affects the JVM is recorded in
  `tooling/conformance/jvm-declines.known` and fixed afterwards.

- **Oracle records own their identity inputs.** The fast records check
  validates the inputs available from the tree and explicitly names those
  requiring native planning. A source-owned population change deletes the
  stale fixture record. Independent completed benchmark updates survive
  another case's incomplete measurement without hiding that failure.

- **Issue scratch retention is derived.** Open issue state and citations keep
  issue-named scratch without per-task keeper edits: any mention on main, in
  an open issue's branch or in an open issue's text. Missing observations
  keep it by name. The hourly sweep removes an uncited folder three days
  after a close by hand, or three days after `verified` first contained the
  commit that closed it, once the folder is settled and unused. The same
  guarded sweep owns manual whole-folder removal. The count report is
  inventory. Removal requires a durable receipt and fresh local guards
  after publication. The sweep records completion after deletion
  ([log](records/notebooks/decisions-log.md#issue-scratch-retention-is-derived-11-15),
  [sweep](records/notebooks/decisions-log.md#closed-issues-uncited-scratch-is-swept-11-29),
  [receipts](records/notebooks/decisions-log.md#issue-scratch-removal-requires-a-durable-receipt-12-01)).
  A cited folder of a closed issue loses only its regenerable build output,
  told by content, outside the paths and digests its citations name
  (deletion kind 15); it is never removed whole
  ([log](records/notebooks/decisions-log.md#a-cited-closed-issues-scratch-loses-its-regenerable-build-output-12-28)).

- **Closed issues' scratch is pruned to its citations.** On the user's yes per
  issue, a closed issue's folder keeps exactly what committed records cite,
  plus one hop of digest bindings. A dry run is posted on the issue first,
  and the apply removes only that list
  ([log](records/notebooks/decisions-log.md#closed-issue-scratch-is-pruned-to-its-citations-11-27)).

- **Cargo configuration is empty and checked.** The shared Cargo home keeps
  its complete cache protocol. Cargo's two configuration spellings must be
  absent throughout every checked cwd chain before launch and after drain;
  an outside file refuses the run by name rather than changing the build.
  More generally, current parents retain this same guard around historical
  endpoint and pinned-run lifetimes without changing the historical source
  ([log](records/notebooks/decisions-log.md#cargo-configuration-is-checked-11-15)).

- **Own-best benchmark verdicts compare ratios.** Each backend/comparator
  retains a compatible prior within-run ratio. The four current/prior cell
  spreads compound into its allowance, with a 1.05 floor. Markdown and the
  versioned benchmark JSON summary expose the same comparator, factors and
  provenance. At least one established pair and agreement across every
  established comparator decide the backend and nightly row verdict
  ([log](records/notebooks/decisions-log.md#own-best-benchmarks-compare-ratios-11-15)).

- **Timed own-best verdicts require backend timing evidence.** The comparator
  digest, version and commit must match. A timed pair supports SLOWER when
  the ratio exceeds the four-spread allowance and its backend time factor
  exceeds max(1.05, the product of the two backend spreads). The report
  retains both timing factors and other ratio losses
  ([log](records/notebooks/decisions-log.md#timed-own-best-verdicts-require-backend-timing-evidence-12-01)).

- **Benchmark build CPU has an explicit basis.** External stages reuse the
  waited-child owner beneath case-bound; nts's sequential compiler phases
  use calling-thread CPU, excluding shared checker work. Missing final
  accounting after a bound kill is distinct from the supervisor's last
  sampled own CPU. Optional versioned row details survive failures and
  journal recovery without changing old records or throughput verdicts
  ([log](records/notebooks/decisions-log.md#benchmark-build-cpu-has-an-explicit-basis-11-15)).

- **Oracle consumers never produce dependency images.** The canonical parent
  prepares and seals them before tests. Missing preparation refuses with the
  owned command; cold/hit and resource proofs execute only in the tooling
  group's staged producer fixture. Installed third-party packages are sealed;
  workspace implementations come from each consumer's live captured closure,
  while metadata and named command targets own the installation identity
  ([log](records/notebooks/decisions-log.md#oracle-consumers-require-prepared-images-11-15)).

- **Standalone oracle preparation belongs to the command entry.** Entries
  share the gate parent's preparation and sealing owner, reuse valid inherited
  seals and hold admission through complete child and infrastructure drain.
  A different source can reuse the parent's image only after producer,
  lockfile and complete installation-input validation; its own canonical
  handoff supplies the source binding. Mismatching inputs prepare normally.
  Versioned seals bind that source and revision in both runtime consumers.
  No cross-run store or fixture-only rebinding API participates.
  Internal commands accept only a sealed-parent handoff. The source audit
  inventories entries and shell Node programs; report-only imports stay in
  pure leaves rather than acquiring preparation or an audit exception
  ([log](records/notebooks/decisions-log.md#standalone-oracle-entry-ownership-11-15)).

- **Compiler project readers name their execution role.** Each project
  descriptor requires `type-check` or `compiled-program`. Type checking owns
  exactly the pinned Program's captured files and observations; runtime URL
  assets and descriptors in checked sources do not execute. A compiled program
  keeps those runtime assets as well as its Program inputs. Distinct role and
  project contexts preserve both visits independently of discovery order.
- **Resolution helper acquisition owns failure cleanup from spawn.** The
  starter joins only its newly spawned helper on failed readiness or session
  validation before releasing output or admission. Successful callers may
  transfer that ownership; reused parent helpers remain owned by their parent.
  A foreign standalone entry with gate admission allocates its entry subtree
  inside the authenticated gate temporary and removes only that subtree after
  child, helper and admission drain. A cold image follows the same lifetime as
  a parent-image hit.

- **Oracle image disposal uses the run's process observations.** Both green
  discard and failed-close disposal consume the required process-users view in
  `HostObservations`. Production retains the existing live ownership scanner
  and its unreadable-process refusal. Fixtures own an empty proc tree or state
  the exact child PIDs they observe live; unrelated machine processes cannot
  decide their cleanup assertions. `gateEnvironment` validates the complete
  named view before creating a run temporary, without sampling its resources,
  and holds that in-process capability through close. A candidate launcher
  acquires its supplied observation packet before invoking another version's
  factory, retains it when that factory has no in-process observation field,
  and refuses a factory that rewrites the descriptor. Direct temporary owners
  acquire an omitted view only inside the image guard that needs it: a failed
  view keeps that image by name and still registers the closed root. A close
  reports each complete image disposition before a fixture checks whether the
  image still exists.


- **Memory census records are observations.** Their versioned program-input
  and static recipe identity requests fresh rows after a recipe or source change;
  home changes have no ordering. Malformed, foreign and corrupted records
  remain errors. The full check publishes each canonical memory-group
  program's observation after landing, through the shared records transaction.
  The landing checks structure, identity and integrity; the core records run
  natively rederives requested rows after each green core and replaces differing
  observations; a row whose source, recipe and known current clean-pin provenance
  all match requests no redundant refresh. Current rows emit distinct refresh requests, and the controller
  starts records on refresh-only green logs; `pending` remains missing/stale.
  Compiler commit and binary identity are provenance only.
  Recording identity uses the shared Program reader; declarative benchmark
  reach belongs to the shared `projectMembers` owner. Until the census reader
  declares those inputs, an imported file outside the case can miss the landing
  census check; green-core native refresh still covers every row.

- **A step's bound spends no CPU that other work takes from it.** The runner
  samples the step slice's `cpu.pressure` `full`, never `some`, whose own
  threads would excuse an oversubscribed step. The excuse is a lower bound,
  never scaled by an estimate. A CPU bound of the bound times the step's width
  backs it, and the bound has no separate stall limit
  ([log](records/notebooks/decisions-log.md#a-steps-bound-spends-no-cpu-that-other-work-takes-11-24)).

- **The full check's run bound measures progress, not wall time.** A run is
  held when it has stalled outside its own waits for its stall bound, when no
  step has run, started or finished for its lifecycle bound, or when it has
  used its CPU bound. Its own step starts waiting in its line excuse it, and
  CPU that higher ranks take spends nothing.
  No wall bound remains; the live progress receipt makes an endless wait
  visible in the status
  ([log](records/notebooks/decisions-log.md#the-full-checks-run-bound-measures-progress-11-19)).

- **A temporary's disk wait is named, never excused.** One owner waits
  (`TemporaryAdmission.acquire`) and records the waiting request with the
  holders of the disk it needs. The run bound, its receipt and its held reason
  name it; the wait spends the stall bound, because a build promise held by an
  idle tree never ends on its own
  ([log](records/notebooks/decisions-log.md#a-temporarys-disk-wait-is-named-never-excused-11-23)).

- **A culprit search outranks agents' work.** Its probes run at a rank of
  their own, below a landing and above agents' work, chosen by the
  controller per probe run
  ([log](records/notebooks/decisions-log.md#a-culprit-search-outranks-agents-work-11-21)).

- **Core work advancing stale verified shares the culprit-search rank.** At
  launch the controller requires a strict ancestor `verified` and an oldest
  outstanding first-parent commit unverified on main for longer than the
  cadence's `staleVerifiedMs` since its recorded landing. Missing or invalid landing evidence is named
  and retains full-check rank; committer time is no substitute.
  The rank ends with the run; fresh core work, wide runs, records and
  benchmarks keep full-check rank. The bound follows the
  [measured core cycles](records/full-check-stale-verified.md)
  ([log](records/notebooks/decisions-log.md#landing-time-owns-stale-verified-age-11-21)).

- **Stopped exec vectors share the kernel budget.** The native reader owns
  growing argv and environment storage through serialization, bounded by the
  combined exec limit and each string's limit. Protocol-owned definitions keep
  producer, frame and versioned row bounds consistent. An unreadable vector
  remains a named unavailable receipt
  ([log](records/notebooks/decisions-log.md#stopped-exec-vectors-share-the-kernel-budget-11-19)).

- **A landing stops at its first red step; a refused step is rerun.** A
  red step's verdict is known when it is recorded, so a landing cancels its
  other steps then, bounded by the step drain, and names the step and what it
  cancelled; the full check still runs every step for the culprit search. A
  refused step is diagnosed by running that step again in the caller's tree
  with the landing's recorded environment and narrowing, never by replaying
  the whole landing through a second landing path: the replay, its checkout
  parking and restore receipts are gone
  ([log](records/notebooks/decisions-log.md#a-landing-stops-at-its-first-red-step-a-refused-step-is-rerun-11-28)).

- **A dry run runs the owed tree checks** (11-29): the owed landing steps the
  step table marks `treeOnly` run in the dry run through the landing's
  runner, on the same candidate as the landing, so a source audit a dry run
  shows green cannot refuse the landing. The timing lint is such a step,
  `test-timing`, rather than a whole-tree assertion inside the tooling suite
  ([log](records/notebooks/decisions-log.md#a-dry-run-runs-the-owed-tree-checks-11-29)).

- **Cores run on a six-hour cadence during the sprint** (12-29). A core
  holds 16-22 GiB for about an hour, and seven to ten a day kept agents'
  compile jobs waiting over 100 minutes. For the sprint a core on a newer
  `main` starts at least six hours after the last green core started, and an
  unverified `main` outranks agents only after six hours. Probes,
  confirmations, the cores after a red and the core before the nightly
  benchmarks keep their timing. A sprint measure, to be reviewed about
  2027-01-05: ending it sets `CADENCE = STEADY_CADENCE`
  ([log](records/notebooks/decisions-log.md#cores-run-on-a-six-hour-cadence-during-the-sprint-12-29)).

- **A long run's own holding bounds its growth** (12-29). A started job that
  has run an hour counts at most the most it has held in this run, plus half,
  less what it holds now; its key's peak decides before that. Counting the
  largest growth whole and the others' at a share waits for eviction
  ([log](records/notebooks/decisions-log.md#a-long-runs-own-holding-bounds-its-growth-12-29)).

- **Only young jobs count, and a short machine evicts an agent's job**
  (12-29). A start counts the growth of jobs younger than three minutes; the
  eviction watch stops the newest admit.ts job of the full check's rank,
  else of an agent's, when available memory stays below 3 GiB for 3 s or
  pressure reaches its bound, and runs it again in its first place. It is on
  trial for 48 hours against the forecasts, which one switch restores
  ([log](records/notebooks/decisions-log.md#only-young-jobs-count-and-a-short-machine-evicts-an-agents-job-12-29)).

- **A core runs the tooling tests its range reaches, and every file once a
  day** (12-29). The core's tooling step held up to 16.6 GiB and 2.6
  CPU-hours on every core, compiler-only changes included. A missed tooling
  problem can take up to a day to show, until the daily complete run
  ([log](records/notebooks/decisions-log.md#a-core-runs-the-tooling-tests-its-range-reaches-12-29)).

- **The landing check is a tooling change's tree and test proof** (12-29).
  The landing runs every owed tree check and the owed tooling files, which
  never move to the full check, so a worker submits with its focused tests.
  `--dry-run` and `--owed-tests` are diagnosis tools at agent rank
  ([log](records/notebooks/decisions-log.md#the-landing-check-is-a-tooling-changes-tree-and-test-proof-12-29)).

- **A step is forecast by its whole peak at full width, and a nested run by
  what its own line counts** (12-18). An elastic step's per-token peak times
  its width over-forecast steps whose workers all start at once; a run at
  full width is the evidence instead. A full-check run in the
  machine's line counts the smaller of its key's peak less its charge and what
  its own line counts with the step it waits to start. Joint peaks by run
  phase wait for the run's recorded timeline
  ([log](records/notebooks/decisions-log.md#a-step-is-forecast-by-its-whole-peak-at-full-width-12-18)).

- **A key's history holds only measured peaks of one job of the key**
  (12-25). A nested demand above its parent's forecast is logged, never
  recorded; one keyed job inside a started job of its own key is that job's
  own work and claims nothing, and a second concurrent one is refused; a
  peak above the machine's memory is refused at record and ignored when read.
  A tree that has not rebased onto this still records forecasts until it does
  ([log](records/notebooks/decisions-log.md#a-keys-history-holds-only-measured-peaks-of-one-job-12-25)).
