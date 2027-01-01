# The decisions log

Every decision the user has made, with its date and, where quoted, the user's
words. Each one is also written into the page it governs, in that page's
`## Decisions` section, which is where it is read; this log is where it is
dated. A decision changes only when the user changes it: then the old entry
stays, marked superseded, with the new one beside it. The evidence behind each
is in [the records](..).

Dates are 2026.

## A refused statement at module scope (12-31)

For #1955, the coordinator approved what a program does after a module
statement is refused. The statement is skipped. No function that reads a
binding it would have assigned is compiled, followed through every binding
that is lost in turn. An executable's own module statement that reads one for
an effect stops the program there, with the refusal's words. An imported
module, a library or an addon goes on without its statement: stopping there
would end every program that imports `node:process`, whose last statement
reads the `process` its refused constructor never made. Stopping at the
refused statement itself was rejected, because 77 of `tests/programs` have one
and run usefully past it.
[Boundaries](../../language/boundaries.md#a-refused-statement-at-module-scope)
## A refused function held as a value (12-31)

For #1970. A table made in module evaluation used to keep a null where a
refused function stood, and calling it was a SIGSEGV. The function now has a
body that stops the program with its name and its refusal, at the signature its
own body had. The rejected form tests for null at each call through a function
value, which every program would pay for. A function that makes a refused one is
still refused whole, so its callers are known when the program is built. Outside
an entry module a statement that passes one to code that may call it is skipped,
as a call by its name is.
[Boundaries](../../language/boundaries.md#a-refused-statement-at-module-scope)
## Whether an object has a run-time key (12-31)

For #1957, `hasOwnProperty`, `Object.hasOwn`, `propertyIsEnumerable` and `in`
with a computed key are answered from the kind of object the descriptor names,
with one list of names for each kind. The rejected forms are a table of keys in
every descriptor, which programs that never ask would carry, and the names of
the type the object is held at, which answered false for the fields of a wider
object behind an interface. The page is
[objects](../../foundations/objects.md#whether-an-object-has-a-run-time-key).

## A field named by a run-time key (12-31)

For #1943, the coordinator approved reading and writing `table[key]` as an
ordinary access for each name the key's type lists, chosen by the key's
position in that list. The rejected form loads a field at a computed offset,
which every analysis of fields would have to learn. A key outside the list
reads as `undefined` only where the object has nothing under it. The page is
[objects](../../foundations/objects.md#a-field-named-by-a-run-time-key).

Sharing one function between sites was measured with 40 sites of one access and
clang at `-O2`, in bytes a site:

| access | 2 names | 8 names | 30 names | 30 names, shared |
|---|---:|---:|---:|---:|
| read, fields of one type | 267 | 305 | 313 | not shared |
| read, fields of two types | 361 | 476 | 887 | 491 |
| write, fields of two types | 376 | 662 | 1833 | 407 |

## Read-only builtin objects (12-29)

For #1861 and #1490, the coordinator approved extending the compiler's builtin
catalogue with the ECMAScript initial objects, their properties, and their
call and construct entries. Reachable value reads determine which identities
and metadata are emitted on C, LLVM and the JVM. An observed intrinsic is one
immutable object with the ordinary reference identity of its target. The
compiler refuses mutation by name. Program fixtures and the pinned Node
oracle check reads and call behavior, and the original test262 cases keep
their harness and outcomes. Compare the direct-call control's C, LLVM and JVM
class files byte for byte.
[Builtins](../../foundations/builtins.md#read-only-builtin-objects)
[Objects](../../foundations/objects.md#static-intrinsic-objects)

## Incoming null-slot contracts (11-27)

Issue #1049's approved design separates incoming null-slot shapes with private
entries and a loop's first arrival with one CFG copy. Each original callee has
at most four additional entries; each original caller has one arrival copy;
total copied pre-count HIR is bounded by the original. Every version records
positive removed-operation opportunities. Planning visits original bodies only
and has a linear work budget. Ownership is recomputed after rewriting.

The runtime's consuming-string family is one canonical contract shared by
`keeps` and `stores_nothing`. All seven helpers reuse bytes only when unshared;
retirement decrements or frees the consumed leaf string, never an object,
handle or callback. Slots consume that existing owner while retaining every
native before/after/cleanup invalidation. A confined allocation's field write
invalidates explicit facts only within its static alias ceiling; publication
ends confinement immediately. Index explicit facts by slot and alias component.
Ordinary debug builds compare invalidations with a full scan only up to 64 total
facts, counted in constant time; unit tests and `verify-slot-index` compare every
invalidation. The corpus, native wrong-accept controls and compile tripwires
are required evidence. The current contract is in
[memory management](../../foundations/memory.md#decisions).

## Pressure reclamation uses ownership provenance (11-14)

Issue #709 retains the user's deletion grant: free pool build output keeping
two warm targets, idle whole profile generations, and clean unbuilt checkouts.
DiskCapacity owns explicit pressure reclamation under its pool lock, with
hysteresis from the measured cold build. Service current output is protected;
Git removes checkouts. Every deletion records its root, byte observations and
fresh ownership checks. Non-dumpable user-manager/session processes outside
nts or agent cgroups do not block reclamation; their readable PID/birth/cgroup
provenance remains in the audit. Unreadable tool processes and unreadable
cgroups refuse. Unknown roots, local work, evidence and shared corpora are kept.

## Owned root departure (11-14)

Issue #775: a named cancellation can remove a run's bound worker root before
the runner samples pressure or closes its root receipt. The root owner keeps
its acquired device/inode identity and accepts departure only after the
manager is inactive or unloaded and the path remains absent. Missing live
reads and changed/populated roots remain failures. An owned endpoint binds
every pressure read to the acquired identity before and after the callback;
replacement/removal supplies no newly accepted point. Diagnostics retain the last
real worker pressure point with its observation time and a separately observed
departure time, ending that exposure at the real point. Cleanup success does
not turn interruption into a green run. Readiness barriers cover the original
sample/close errors and actual normal/canceled runner summaries.

## Tooling-file liveness begins at spawn (11-14)

Issue #756: a silent tooling entry can remain CPU-active beyond the collector's
inactivity window. The pinned Node spawn diagnostics bind the real entry's
ChildProcess, parent and birth before any report. CommandActivitySampler
attributes rooted descendants independently, and CommandLiveness combines
that activity with actual test events. Its file policy explicitly delegates
CPU limits to the enclosing step. Missing observations stay named instrument
failures; the existing five-minute inactivity guard, completed-failure
accounting and tooling-slice cancellation remain owned by the collector.
An incomplete observation retains a separately validated diagnostic beside a
definite completed FAIL and cannot replace that result with INSTRUMENT.
The spawn subscription and sampler registrations close after its stream drains.

## Measurement admission takes memory and CPUs together (11-10)

Issue #640: a measurement waiting behind the nightly benchmark held an unused
memory reservation for hours. CPU tickets now retain priority and arrival
without a memory promise. A ready ticket enters the memory queue; under the
ledger lock the memory decision takes the CPU mutex nonblocking only if
memory fits. A CPU-blocked ticket leaves the memory queue, and quiet-core
observation holds neither resource. The nightly calls the wrapper directly
with its key. The legacy directory mutex remains compatible with measurements
running older commits. The owning shell keeps the joint grant through its
payload and releases the mutex on exit.

## Unmeasured jobs use live accounting (11-10)

Issue #641: an unrelated job's measured peak is not a forecast for an
unmeasured job. Its first run asks for the margin on its current use; while
it runs, ledger decisions charge current use and that margin. The watcher
records its peak for the next run, including when a unit ends its remaining
processes after the command exits. Measured jobs keep their existing peak
reservations. Live descendants draw on a fixed ancestor's unused forecast
as their use changes, while a live ancestor promises no unused forecast.
The prepared-HIR comparison, instruction counts and five test262 records
use the stable keys hir-compare, perf-count and test262-records.

## The bar

- **Performance is the reason nts exists:** beat node **and Bun** by a wide
  margin on every benchmark row, and come as close as possible to each target's
  own language: C++ for C and LLVM, C++ compiled to Wasm for Wasm, Java for the
  JVM (10-22).
- **"Performance and clean-code and best architecture is a must for our
  product"** (10-24). No hacks or workarounds standing in for a fix at the
  cause.
- **Nothing is fixed:** "we can refactor as much as needed, to reach our goal.
  Noone uses our project yet!" Slow ported code, runtimes or representations
  are replaced outright (10-22).
- **"Beats" means at most 0.8× of node's and Bun's time on a row,** for now;
  each row's bar is set again when that row is worked on (10-27).
- **The bar names the ahead-of-time compilers** (10-29): "faster than node,
  faster or at least tie with scriptc and bun aot". Bun's JIT stays a
  must-beat column, like node, at 0.8×. A tie with Bun AOT or ScriptC "should
  be row dependent I think. Nonetheless I think ~5%". The bar does not end the
  work on a row: "we should always investigate what we can do better,
  leverage profiling tools", and "beating node matters ofcourse, but beating
  ourself matters too!"
- **Every benchmark run is kept** (10-29): the user found
  `results/benchmarks/` stale and proposed "full.md always populated with the
  latest run, and keep an json file or something, with all runs with the
  appropriate metadata"; agreed with the coordinator's refinement of one
  immutable record per run rather than one growing file, so parallel landings
  do not conflict and each run can be cited. `full.md` is rendered from the
  newest complete run with nts's own best per row
  ([workflow](../../workflow.md#decisions)).
- **Losses are expected while the compiler is unfinished** (10-29): "we might
  lose, but we have to profile and see why, note it, and possibly
  add/update/modify the plan." Each loss is profiled, its cause recorded, and
  it is mapped to the plan item that covers it; the plan changes where none
  does.
- **Show every benchmark result** as it is produced: ratios against node and
  Bun, the machine's conditions, and the verdict, losing rows included (10-07,
  10-21).
- **Keep the user in the loop** on progress, especially benchmark and
  optimization results (10-24).
- **"We should leverage the typescript compiler and static analysis as much
  and as sane we can"** (10-27). What the checker knows is the first source of
  facts; where TypeScript is unsound by design, the compiler proves the fact,
  checks it at run time, or refuses.
- **A fix that adds a run-time cost asks what the compiler could prove
  instead** (10-29). The merge-bound fix put back bounds checks that a wrong
  proof had removed. The user asked to "be smarter where, when and how we
  place those checks", leveraging TypeScript's static analysis, then made it
  part of the coordinator's role: "when something needs 'fixing' like this
  case with the bounds case, always wonder what we can do to leverage the
  compiler and be optimized". The fix still lands first, since a check a wrong
  proof removed is a memory-safety hole; the proof that would remove the cost
  is recorded as an idea or a plan item. The bounds ideas are in
  [bounds-check placement](bounds-check-placement.md); the role is in
  [workflow](../../workflow.md).
- **An obvious winner is built first** (10-28): where a faster
  implementation is obvious or much expected (SIMD, a native library, code the
  compiler generates per type), it is the first one built, not a later
  replacement for a slower one. "We should be AS FAST AS POSSIBLE! as close
  to C/C++ and beat node/bun by the biggest margin we can! Again, I am saying
  that only if something is obvious/much expected." Applied the same day:
  `structuredClone` and `console`'s walk over a typed value are generated per
  type; UTF-8 and base64 conversions are SIMD in `runtime/c`; compression
  goes through a vendored library ([builtins](../../foundations/builtins.md#which-kind-of-provider)).
- **Always the best architecture** (10-28): when the right design is known,
  build it, never an interim step inside the wrong one. The coordinator had
  staged a faster `Map` getter that kept numbers as boxed doubles, with the
  layout change left for later. The user: "if we know that an unnecessary
  conversion is happening, why ignore it?", then "Please follow this
  principle from now on. always best architecture." Applied at once: maps
  are stored by the proven layout of their values, raw int32 where the
  values are proved int32, with boxed values only where they are genuinely
  dynamic. The rule is now at the top of `AGENTS.md`.
- **Apple's SDKs are used only on Apple hardware** (10-28; the user asked the
  coordinator to decide): bindings are generated on a Mac or a hosted macOS
  runner, and only nts's generated declarations reach other machines. Zig
  carries the C library's headers, not the frameworks', so it does not change
  this.

## Priorities and order

- **Silent wrong answers first, wherever they are found** (10-28): a program
  that compiles and computes a wrong result comes before any refusal, and
  refusals follow in the order of how much real code they block. Asked
  whether the TypeScript suite's new soundness cases take precedence over
  test262, the user agreed with that ordering ("ok perfect"): the soundness
  wrong answers come first, and test262's wrong results stay pinned by its
  records until the foundations reach them.
- **Primitives before test262** (10-22): test262 records keep gating, but no new
  test262 family starts until the foundations are solid. Now the
  [foundations](../../foundations) plan.
- **Native (C and LLVM) first** (10-22, confirmed 10-27): the JVM and Wasm are
  kept in mind and designed after native.
- **Land everything worth keeping before new work** (10-26): "whatever work is
  done by MainCodex, tsrs, tsrs-helper, compiler and runtime agents ... to be
  leveraged and land into main. When main settles, then we move to new
  implementations."
- **Features and conformance first; compile time is guarded, not chased**
  (10-07): a per-module compile-time tripwire in the gate, and super-linear
  blow-ups fixed when found.
- **A builtin must not mask a compiler gap** (10-23): a row that loses because
  nts compiles ordinary TypeScript badly is fixed at the general cause first;
  a specialized builtin comes after, on top.
- **A red that only affects the paused JVM does not block a landing** (10-26):
  it is recorded in `tooling/conformance/jvm-declines.known` and fixed after,
  in parallel.

## Team and process

- **MainClaude is the coordinator and head agent** from the end of the tsrs
  switch's gate (10-27): it decides, designs and reviews; the Codex agents
  implement and measure.
- **The earlier Codex work's archived branches** (`refs/archive/codex/...`) are
  a quarry: port an independent fix with its own fixture and gate; never land
  a branch wholesale.
- **Wasm (10-27):** `stringref` is rejected (W3), and erased values keep i31 for
  small integers (W4), from [the JVM and Wasm page](../../foundations/jvm-and-wasm.md);
  its other proposals wait for research.
- **Branch and worktree cleanup is the coordinator's call** (10-27): no need to
  ask. Landed branches are deleted; branches with unique work are archived
  (`refs/archive/...` plus an `archive.tsv` row), so nothing is lost; worktrees
  go when they are clean, idle and their branch is done. The Chromium checkout
  and that lane's branches stay.
- **Docs go straight to main** (10-27): the coordinator writes documentation
  in `~/Projects/nts` itself, with no docs branch or worktree, and commits it
  without a gate whenever no landing train is running. The user reads the docs
  there.
- **Landings are organized for speed** (10-27): changes that owe the full gate
  for hygiene reasons (comment sweeps over gate scripts, unmatched paths) are
  split from urgent work and scheduled into quiet windows.
- **Apple and Windows programs may stay unrun** when a landing's only refusals
  are their platform skips; fix platform issues when they surface (10-23).
- **Disposable under disk pressure:** `~/.cache/node-compile-cache` and a paused
  lane's build output; never an active agent's (10-23).
- **The git cleanup** (inventory, archive, delete) was approved and executed
  (10-23).
- **Upstream code stays as upstream wrote it** (node's tests, React,
  test262): a test nts cannot pass is a gap to report, never code to edit.

## Frontend: tsrs

- **tsrs replaces tsgo**, called in-process (10-22: "YES about tsrs!!").
- **"NO tsgo or tsrs --api intermediate steps"** (10-23): no staged switch, no
  tsgo bump, no digest comparison with tsgo; once validated, tsgo and its
  transport are deleted with no compatibility leftovers. _Supersedes_ the
  staged plan of 10-22.
- **Temporary local tsrs patch allowed** (10-24) to unblock the landing, for the
  two checker crashes, after first moving to the latest upstream tsrs; it is
  removed when an official upstream release fixes both. _Supersedes_ "no local
  patches to vendored tsrs" for that case only.

## Builtins and runtimes (10-22)

1. Intl is in scope, with locale subsets keeping it small.
2. The clock and randomness (`Date.now`, `new Date()`, local time, `Math.random`,
   `performance.now`, `crypto.getRandomValues`) come from the environment,
   with a virtual clock and seeded randomness under the differential tests.
3. On JS hosts (Wasm in a browser or node, Chromium) take the host's builtins,
   starting with Intl and RegExp; on native and standalone Wasm use ours. Each
   feature is chosen by its benchmark row and conformance record.
4. `WeakRef` and `FinalizationRegistry` are represented, not designed around.
5. RegExp: matchers generated at compile time for literal patterns, plus the
   TypeScript interpreter for dynamic ones and as the oracle. No second native
   engine.
6. Apps may override a provider in `nts.config.ts`, but only with a provider
   that has a conformance record.
7. `typeof X === "undefined"` folds where a target lacks X.
8. `node:*` APIs are native-only for now, and never in a Chromium renderer.
9. Only `@nts/*` packages provide `es:*` and `web:*` features; third-party
   packages may provide `host:*` capabilities and their own modules.
10. The canonical `URLSearchParams`, `Blob` and `File` are web-platform's;
    runtime/node re-exports them.
11. Types: one full lib (ESNext plus DOM), with the NTS1100 "not on this
    target" error, not per-target libs.

## Numbers and JSON (10-22)

- **CPU level:** native x86-64 builds default to x86-64-v3 (AVX2), with a clear
  error on an older CPU, a portable opt-out (`cpu: "baseline"`), run-time
  dispatch kept in vendored SIMD kernels, 32-byte array alignment, and
  `-ffp-contract=off`.
- **`Math` is bit-identical to node:** ship V8's fdlibm-derived `ieee754`.
- **BigInt past 128 bits:** wrapping 64-bit now (`asUintN(64)`), real bignums
  after. _The code went further:_ BigInt is exact to 128 bits on every
  backend, and a result past 128 bits stops by name.
- **Benchmarks build exactly as `nts build` does,** and `nts build` uses ThinLTO.
- **`JSON.parse(text) as T` that does not match `T`:** a `TypeError` naming the
  JSON path; invalid JSON is always a `SyntaxError` first.
- **Key order and undeclared keys** are kept only where the program can observe
  them.
- **A class as `T`** in `JSON.parse(...) as T` is refused for now; plain object
  types only.
- **simdjson's C++ runtime is linked statically** (about +0.6 MB per program).
- **Our own structural scan** for non-ASCII strings, beside simdjson's.
- **No nesting-depth limit** beyond memory.

## Memory and vendored code (10-22, 10-23)

- **NoGc is for testing only** ("I do not think anyone should ship like this");
  shipped native programs count references.
- **Region clones** are fine where a benchmark row pays for them, with a
  code-size check.
- **Acyclic types are proved, never declared** (10-23): no user-visible or
  internal acyclic marker.
- **C++ in a vendored corner of the runtime,** with no C++ standard library
  linked (an exception for Intl: D3 below).
- **The text codec's size:** aim for +51 KB with LTO, at most about 200 KB.
- **Vendored sources are baked into the `nts` binary;** no network at build
  time.
- **ICU:** locale subsets by default, full data opt-in.
- **OpenSSL 3.5 is vendored,** replacing the system libcrypto.
- **The TypeScript URL and HTTP parsers stay** for now, with ada and llhttp as
  C++ references in benchmark rows; replaced only where a row loses.
- **nts never depends on a system package;** a missing toolchain package is
  installed with `paru`.

## Objects (10-22)

- **String hashing takes a random seed per process,** against hash flooding.
  _Not yet true on main_: see the [map](../../foundations/README.md).
- **Map and Set tables compact deleted entries,** with a list of live cursors
  so iteration stays correct.

## Strings (10-22)

The string design was approved: the microbenchmark matrix first, then the
number formatter, destination passing, allocation, the header (hash and
flags), the escape primitive, Wasm strings, parse regions. Never UTF-8
storage; no run-time ropes unless a row proves them.

## Wasm (10-24, 10-25)

- The question asked was "if our Wasm compiler is not faster than LLVM-IR ->
  wasm, we can ditch our wasm and use emscripten", with the pros and cons of
  each approach.
- **The answer:** one WasmGC backend, browser-first (DOM and JS integration as
  the first milestone), with JS-hosted and standalone profiles. The compiler
  hands code directly to Binaryen, which does the optimizing; linear memory is
  only for buffers and kernels ([`wasm.md`](../../targets/wasm.md)). No backward
  compatibility with the current emitter is owed.
- test262 runs on every backend, the JVM and Wasm included (10-14).
- **The direct Wasm implementation is removed** (the user, 10-27): it is removed from
  the tree, the workspace and the gate, and archived at
  `refs/archive/wasm/direct-backend`, rather than kept in the tree unbuilt.
  The Binaryen backend replaces it later and starts from the design. Until
  then, fixtures and agreement cover C, LLVM and the JVM, and the gate loses
  the Wasm steps, which were often the longest step of a core train.
- **WebAssembly is a target and always will be** (the user, 10-28):
  "WebAssembly IS a target and will always be, like before. we just deleted
  the previous implementation because we are gonna build it on top of
  binaryen-IR". The 10-27 removal was of the implementation, not the target.

## Unicode (10-27)

From [`foundations/unicode.md`](../../foundations/unicode.md):

- **D1:** the compiler owns the Unicode data, generated from Unicode's own
  files.
- **D2:** the Unicode version is node's.
- **D3:** Intl on native uses ICU4C, with a static C++ standard library only in
  programs that use Intl.
- **D4:** the JVM uses nts's tables.
- **D5 (amended the same day):** the word-break dictionaries ship whenever a
  program uses word segmentation, unless its input is proved free of those
  scripts, because ICU picks a dictionary from the text, not the locale.
  _Superseded:_ "word-break dictionaries only for declared locales".
- **D6:** no Intl on standalone Wasm for now.

QuickJS goes entirely (10-22).

## Memory management (10-27)

From [`foundations/memory.md`](../../foundations/memory.md):

- **M1:** one analysis before counting gives every allocation site one home;
  R4(b) is redirected into it, and our JSON parser's shared placeholders
  become `null`.
- **M2:** workers are isolated heaps with non-atomic counts, permanently.
  Sending without a copy, by a proved move or frozen sharing, may come later.
- **M3:** weak references follow the specification exactly.
- **M4:** mimalloc is tried first as the native allocator.
- **M5:** no memory annotations in the language.
- **Build order** (MainClaude, from the stage 1.1 profile): `release-acyclic`
  moves from stage 1 to stage 3. After release by type, its drain is mostly
  loading each dying object's header and descriptor, and the explicit list
  work is about 6% of the run, so no drain change closes its gap with node.
  The profile is in `~/.cache/nts-scratch/runtime-20261027/typed-release-ab/profile/split.md`.
- **M6** (the user, on MainClaude's recommendation): the cycle collector stays
  trial deletion; its next step is measurement only, and an exact tracing
  backstop waits until stages 2 and 3. After typed visitors, `cyclic-churn`'s
  collection pass is 42–46% of its cycles, and even removing all attributed
  collector work would leave it about 3× node. The options page is
  `~/.cache/nts-scratch/runtime-20261027/m3-collector-options.md`.

## Language and hosts (10-27)

- **When a type's claim is false at run time** (register L6, with L4): an
  erased value (from `any`, `unknown`, JSON or foreign code) asserted to a
  type it does not have throws a catchable `TypeError`, the one documented
  difference from node, as Static Hermes does and as the JSON.parse decision
  of 10-22 already says. Everything else TypeScript gets wrong (holes,
  uninitialized fields, reads past the end) behaves exactly as node does.
  Chosen: "Catchable TypeError".
- **Any refusal fails `nts build`** (register L20); a `--partial` flag still
  writes the cut program for experiments, marked as such. Chosen: "Fail, with
  an opt-in flag".
- **`globalThis`, `Proxy` with `Reflect`, and object integrity**
  (`Object.freeze`, `seal`, `preventExtensions` and their predicates) are in
  scope, deferred, and so is the property-descriptor family
  (`Object.defineProperty`, `defineProperties`, `getOwnPropertyDescriptor`,
  `getOwnPropertyDescriptors`), on which `Reflect` and the integrity levels
  are defined ("yes, descriptors included"). Each is to cost nothing where a program does not use it,
  with the compiler proving which values a use can reach
  ([open questions](../../open-questions.md) L24 to L26).
- **An exception that escapes a callback a host invokes** (a GTK signal, a
  WinRT event, a C function pointer, a timer) is the program's uncaught error,
  and the target decides what that does. _Decided by the coordinator, on the
  user's delegation._
  - On a command-line program it is printed as node prints it, and the process
    exits with status 1.
  - In a Node addon it crosses into node as a JavaScript exception, so node's
    own rules apply.
  - On UI targets (GTK, Apple, Windows UI, Chromium) it is reported with the
    same text, and the event loop keeps running, as browsers and GJS do.
  - A handler can observe it: `process.on("uncaughtException")` where
    `node:process` is provided, the web's `error` event elsewhere.
  - It never unwinds through the host's frames: the boundary catches it. A
    callback that must return a value to the host, and throws instead, is
    fatal on every target, since no value can be made up.
  - An unhandled promise rejection follows the same split.

- **The dynamic features come later:** "we should include those dynamic
  features later, with great care for performance. First lets tackle the solid
  typescript things as we did up until now. at some point when we feel
  confident that those dynamic features wont pollute our performance oriented
  static design, we discuss." Their test262 cases stay excluded until then.
- **A function's source text** (L27): kept only for functions whose
  `toString` the compiler can see is called, so no other program pays for it
  ("go with L27 as recommended").

## Builtins mechanism (10-28)

- **The builtins design is approved as a whole** (register G1,
  `foundations/builtins.md`): "I agree to all docs/foundations/builtins.md!".
  Asked why a package declares what it provides in `package.json` rather than
  in `nts.config.ts` per target: what a package can provide belongs to the
  package and must be readable as data without running any dependency's code
  (most providers have no `nts.config.ts`); each target's preference is its
  profile's; an app's own choice is its `nts.config.ts` override.
- **WinterTC's Minimum Common Web API is the web floor on native and the JVM**
  (register G5, G7): "I agree about WinterTC's Minimum Common Web API!".
- **The floor includes the `WebAssembly` JavaScript API** (register G5, G7,
  added later the same day): `compile`, `instantiate`, `validate`, `Module`,
  `Instance`, `Memory`, `Table`, `Global` and the error types. On native and
  the JVM, a program that uses it gets an embedded Wasm engine, chosen under the
  dependency policy (register D-1) and linked only into programs that reach
  `WebAssembly`, so programs that do not pay nothing. It comes last in the
  web-floor work. Asked whether to leave it out of the floor, the user
  answered "Yes we want that!", keeping it in.
- **One package per spec family:** `es:*` in `runtime/ecmascript`, `web:*` in
  `runtime/web-platform`, `node:*` in `runtime/node`; JSON and `URL` move
  accordingly: "they should move to the appropriate dirs".
- **No WebSocket server:** asked why nts had one, the user answered "drop it
  entirely". No specification nts follows defines a WebSocket server: the
  WHATWG WebSockets Standard defines the client, WinterTC's Minimum Common Web
  API has no server APIs, and node ships only the client. A program that
  serves WebSockets uses a library for it ("something like uWebSockets"). The
  server code in `runtime/web-platform/src/websocket` came with the original
  web-platform delivery, whose integration plan called a public server "a
  required Node/server extension"; this replaces that line. The client
  (`WebSocket`, `WebSocketStream`) stays; its conformance tests need a peer to
  talk to, and that is decided with the tests, not provided by the runtime.
- **The WebSocket client's test peer is the `ws` package,** a dev dependency
  of the test tree that no compiled program links. It replaces the removed
  server code as the WebSocket peer of the WPT resource server. Asked, the
  user answered "Yes I am ok with the ws dev dependency".
- **`runtime/node`'s C becomes TypeScript** (10-29, agreed in principle; its
  plan is made next): the user proposed replacing the hand-written C under
  `runtime/node` with TypeScript that nts compiles, keeping C only in
  libraries such as OpenSSL, "this way we can dog-food our compiler, in a real
  world project", and agreed ("I agree with what you said!!") to this shape:
  the `node:*` glue becomes TypeScript calling the libraries built from node's
  sources; `runtime/c`, the language core it relies on (reference counting,
  allocation, the cycle collector, object and string representations), stays
  C for now; C remains only for third-party libraries, that core, and a
  primitive a benchmark proves faster in C, whose gap the compiler then closes.
  It needs typed bindings generated from the libraries' headers, ownership of
  their handles and callbacks from C into TypeScript first; then each module
  moves with node's own tests and its benchmark rows, deleting its C.
- **Brotli and Web Crypto's Modern Algorithms are scheduled.** Asked whether
  each is in its specification and whether node or Chrome supports it, the
  user answered "If so, yes we should schedule it and add it to our plan for
  implementation whenever you think we should". `"brotli"` is a
  `CompressionFormat` of the WHATWG Compression Standard; node accepts it from
  v24.7.0 and v22.20.0, and Firefox ships it. The Modern Algorithms are a WICG
  extension of the Web Cryptography API. Node implements it from v24.7.0
  (ML-KEM, ML-DSA, SHA-3, cSHAKE, AES-OCB, ChaCha20-Poly1305, `getPublicKey`,
  `supports`), adding KMAC and Argon2 in v24.8.0, TurboSHAKE and KangarooTwelve
  in v25.9.0, and hybrid KEMs in v26.10.0; Chrome is still experimenting with
  it. Its scope in nts is what node implements. Both are native, over the
  brotli and OpenSSL that nts builds from node's sources.

## Contributors and packages (10-28)

- **nts's licence is Apache-2.0 WITH LLVM-exception,** LLVM's exact licence:
  nts's own code compiled into a program (its runtime) owes nothing there, so
  a program that links nothing third-party owes no notice at all. Third-party
  components a program links (libuv, OpenSSL, ICU) owe their own notices,
  which `nts build` is to write for exactly what it linked; at equal quality,
  a component whose licence needs no notice in programs is preferred. Asked
  whether Apache-2.0 is the best licence, and whether users must ship notices
  anyway, the user chose this. The copy of Apple's SDKs on the shared machine
  is kept for now.
- **Cloud agents contribute through pull requests,** starting with the
  WinterTC floor's missing APIs in `runtime/web-platform`: plain TypeScript
  implementing published specifications, tested under node; a local agent
  compiles each with nts, gates and lands it. The user proposed ChatGPT for
  "typescript library code" in `runtime/{ecmascript,web-platform,nodejs}`,
  and chose the WinterTC gaps over `runtime/sdk` as the start.
- **No GPL code in the repository** (the coordinator, asked by the user to
  decide): sources nts carries are permissively licensed. Octane's Box2D
  port came with Octane's GPL-2.0-or-later driver around the zlib-licensed
  engine; the engine stays, the driver is replaced with an original scene.
  The rule is in `docs/contributing/cloud-agents.md`.
- **A second cloud task takes the Web Cryptography API** (the coordinator,
  asked by the user for a second, larger cloud task): its specification
  steps (algorithm normalization, key formats, usages, errors, the
  `CryptoKey`'s slots) are shared TypeScript in
  `runtime/web-platform/src/crypto`, over a primitive interface,
  `host:crypto`, that OpenSSL and the JCA implement; its test is WPT's
  `WebCryptoAPI` at the revision node 24.20 vendors. RegExp and Temporal
  were too far along to need one: on the host, RegExp passed 1,874 of
  test262's 1,896 RegExp tests that day, and Temporal's recorded result is
  4,567 of 4,603.
- **`runtime/sdk` becomes `runtime/app` (`@nts/app`):** its web-standard
  parts (`Notification`, the Async Clipboard, Web Share, Geolocation, the
  sensors) move to `runtime/web-platform` as `web:` features, with each
  platform's part a `host:` capability in its runtime; its lib subset is
  retired (decision 11); what no standard covers (the photo library, document
  grants, background tasks, scheduled notifications, secure storage, contacts,
  calendars, haptics, desktop windows and the tray) stays as nts's own
  application API, `@nts/app`. Asked where notifications belong, the user
  chose this over a `runtime/dom`: the DOM is the document tree, which these
  APIs are not.

## Compiler settings (10-28)

- **A program compiles only under `strict`** (register L8): every flag
  `strict` turns on must be on in effect, whether set through `strict` or one
  by one, and a project with any of them off is refused, naming the flags and
  the tsconfig that sets them. Asked "Require `strict` in a project's
  tsconfig?", the user answered "Yes, strict!".

## Language (10-28)

From the open-questions audit; each is the register's recommendation unless
the entry says otherwise.

- **The specification decides the language, and node what it leaves to the
  host** (register L23). test262 settles what a program means; node settles
  node's APIs, `console`'s format, timer order and the report of an uncaught
  error. Where node lacks a feature the specification has (proper tail calls,
  `Temporal`), nts provides it, so code that works on node behaves the same
  and some programs that fail on node run. Asked which oracle wins when
  test262 and node disagree, the user answered "I guess we should probably
  follow the real js specs, right?". _Revises_ the register's recommendation,
  which was node.
- **Proper tail calls are implemented** (register L3), as L23 implies: a self
  tail call becomes a loop; other tail calls are guaranteed tail calls (LLVM's
  `musttail`, clang's attribute in C), with trampolines where a backend has
  none (the JVM); stack traces omit tail frames, as Safari's do. _Revises_ the
  register's recommendation, which followed node and left them out of the
  denominator.
- **`eval` and `new Function` of run-time strings are a permanent boundary**
  (register L1). Source the compiler proves constant may be compiled later, as
  an optimization; the `eval` tests leave test262's denominator.
- **The `arguments` object is implemented,** unaliased, as strict mode has it
  (register L2).
- **Member reads on `any` and `unknown` by a run-time key** are supported
  (register L7): a table of member names per type, read through the value's
  run-time descriptor, while typed code stays direct. This unlocks untyped JSON
  and npm JavaScript.
- **Decorators are refused by name** until the TC39 standard semantics are
  implemented, later (register L10).
- **JSX is compiled in the compiler's core,** for any JSX library and not only
  through React's transform, with TypeScript's own JSX emit as the oracle
  (register L10).
- **Namespaces holding values, and declaration merging,** are implemented as
  TypeScript emits them (register L11).
- **Run-time identity matches JavaScript** (register L12): a class object per
  evaluation, `o.m === o.m` by caching method values per class, `new.target`,
  `#x in o`.
- **`declare` names something the environment provides,** through a builtin
  provider; C functions are reached only through explicit `c:` imports
  (register L13).
- **Everything JavaScript throws is catchable** (registers L14, L15): a raising
  flag on every indirect call, as Swift has, and stack exhaustion as a
  `RangeError`, its cost measured first (L14's research stays open).
- **Generators, the iteration protocol and `using`** get the full protocol,
  built in phase 3 (register L16).
- **Top-level `await`, `import.meta`, and JSON and text modules** are
  implemented (register L17), with `import.meta.url` as `bun build --compile`
  defines it, which is checked first.
- **Sources are strict ES modules** (register L18): CommonJS dependencies come
  in through an interop layer, and nothing is compiled in sloppy mode.
- **The TypeScript version follows tsrs's releases of stable TypeScript,** each
  upgrade gated by the four conformance suites (register L19).
- **A diagnostic registry, now** (register L21): every code with its meaning,
  whether it is permanent or "not yet", and its message. The missing early
  errors are completed in phase 3.
- **A container's narrow representation needs a proof, and arrays follow
  `Map` and `Set`** (later that day, not from the audit). A `Map<K, number>`
  that a wider alias filled with strings read those strings back as numbers in
  12 ways of reading a `Map` or `Set` (29 of 58 cases each), on every backend.
  The fix keeps a read value's run-time type unless the compiler proves that
  every writer stores the narrow type. Asked whether arrays should get the same
  design, accepting a `number[]` widened to `unknown[]` instead of refusing it
  (NTS1001, L5), the user answered "Yes on arrays, after the Map version lands
  and is measured".

## Builtins and globals (10-28)

From the open-questions audit; each is the register's recommendation.

- **nts's own implementation by default** (register G2); the host's only where
  a decision says so (Intl and RegExp on JS hosts, decision 3 of 10-22), each
  chosen by its benchmark row and conformance record.
- **Feature detection folds per target at compile time,** in both forms,
  `typeof X === "undefined"` and `"X" in globalThis` (register G3);
  `globalThis` itself stays deferred (L24).
- **`types: ["node"]` wherever a target's profile provides `node:*`** (register
  G4): native programs see node's types, timers included, and Chromium and
  browsers see the DOM's.
- **Chromium's overlay is injected by `target.chromium()`,** checked against
  lib.dom, and Blink's errors surface as `DOMException` (register G6).
- **The TypeScript JSON parser,** moving to `runtime/ecmascript`, serves an
  untyped `JSON.parse` until the compiler has its own untyped parser, and then
  becomes the test oracle (register G9).
- **All 28 `node:*` modules are owed on native,** with a `node:` resolver and
  the `process` and `Buffer` globals in the native profile (register G10).
- **A Node addon uses nts's own builtins,** one semantics; revisited if the
  size cost shows (register G11).
- **Builtins node lacks, such as `Temporal`, are provided wherever the host
  lacks them,** node included (register G15). Browser support, for Wasm, is
  still to be researched.
- **Randomness and crypto:** the OS's secure random generator on each target;
  `crypto.subtle` from the vendored OpenSSL on native, the JCA on the JVM, and
  the host on JS hosts (register G16).
- **`console` formats values as node's `util.inspect` does,** in shared
  TypeScript, written to each platform's log (register G18).
- **`SharedArrayBuffer` and `Atomics` on Android need API 33:** they are
  refused below it, and the Android floor stays API 29 (register G19).

## Memory, concurrency and interop (10-28)

From the open-questions audit; each is the register's recommendation unless
the entry says otherwise.

- **The bound on what a region or reuse may keep alive** is set from the memory
  census's numbers (register M-1).
- **Where the cycle collector's candidate index goes in the 16-byte header** is
  decided in memory stage 6, by measurement (register M-2).
- **A worker is the web `Worker` API first** (register C-1): a thread per
  worker, an isolated environment, structured clone and transfer, and literal
  hashes per thread. Node's `worker_threads` maps onto it later.
- **`SharedArrayBuffer` and `Atomics` rest on C11 atomics,** in memory stage 9
  (register C-2). `Atomics.wait` works on the main thread on native, as in
  node, and is refused in browsers and Chromium, as HTML has it. _Revises_ the
  register's recommendation, which refused it on the main thread, as browsers
  do.
- **One rule for threads nts does not own** (registers C-3, I-3): the runtime
  checks every entry from such a thread; callbacks are carried to the owner
  thread; a call that must return a value from another thread is refused
  (record 0018).
- **One async ordering contract for every backend,** enforced by shared
  ordering fixtures (register C-4).
- **Native `setTimeout` clamps its delay as node does,** browsers and Chromium
  as HTML does, and a two-arm fixture pins both (register C-6).
- **Every host error becomes a catchable `Error` carrying the host value**
  (register I-2); unwinding through C frames is researched first.
- **Promises cross boundaries** (register I-4): through N-API as a deferred
  plus a threadsafe function, and for C embedders through a documented
  `nts_checkpoint`.
- **ResourceFlow is built, with its enforcement** (register I-5), and the pages
  state that the memory model (M5) covers the language, not binding
  declarations.
- **Cycles through host objects are collected in memory stage 7** (register
  I-6), with Chromium's joint collection, and with an N-API family once record
  0356's references exist.
- **One nts instance per process,** for now, a second refused clearly
  (register I-7); the instance becomes a parameter with workers.
- **nts is a Node-API host,** a new decision rather than a register question:
  a program compiled for a native target (C, LLVM) can load a Node-API addon,
  a `.node` file, the way node, Bun and Deno do, so npm packages that ship
  native addons, such as `sharp`, run. The JVM and browsers load no native
  code. It is distinct from the Node addon target, in which nts builds addons
  that node loads. The user: "We should also implement N-API too (I do not
  mean generating NAPI like we currently do. I mean like nodejs, bun, hermes
  do, so we can run packages like sharp etc)!". What is still to design is
  register I-10.

## Products, toolchains and dependencies (10-28)

From the open-questions audit; each is the register's recommendation unless
the entry says otherwise.

- **`bind-c` binds whole headers,** with an overrides file, after ResourceFlow
  (register B-1).
- **The per-target intersection type check is implemented** (register B-2).
- **Platform surface packages are generated locally by default;** only the
  permissively licensed ones are published (GIR, the Win32 metadata), and
  Apple's stay local (register B-3).
- **Wasm products:** `target.web()` and `target.wasi()`, with ES-module and
  component products, after the Binaryen backend (register S-1).
- **Library surfaces:** objects cross the C ABI as opaque handles now;
  generated Swift, Kotlin and Java wrappers come later (register S-2).
- **npm distribution is prebuilt binaries per platform,** as esbuild and swc
  ship (register S-3).
- **A Chromium app is a separate app process with IPC,** as in Electron: the
  renderer program handles the DOM, and the app process holds system access
  (register S-4).
- **The compiler runs on Linux, then macOS on Apple silicon, then native
  Windows;** WSL works meanwhile (register T-3). Asked about the register's
  recommendation, Windows through WSL, the user answered "Shouldn't we support
  windows properly though?". _Revises_ that recommendation, and _supersedes_
  "nts itself never runs on Windows" ([Lanes](#lanes-09-23-09-24)). The
  bundled toolchain (register T-1) is to be put to the user separately.
- **A dependency policy, as a foundations page** (register D-1): exact against
  node, a permissive licence, a measured size, built from vendored source, and
  linked only when a program uses it. Platform SDKs are not "system packages".
- **ICU is bundled,** for exactness (D2, D3); revisited for mobile size
  (register D-3).
- **npm packages that ship only JavaScript:** their `.js` is compiled against
  their JSDoc and `.d.ts` types (record 0011) as the main path, plus hand
  ports of the top packages (register D-4).
- **No hardware is bought yet** (register A-1, the user's call on spending):
  Apple, Windows and arm64 builds stay unrun at landing. When the macOS host
  work begins, an Apple-silicon Mac mini is bought first; a Windows machine and
  an arm64 device come later.

## Performance and process (10-28)

From the open-questions audit; each is the register's recommendation.

- **Startup time, executable size and peak RSS become rows** now, against node
  and Bun, as memory stage 0 instruments (register P-2).
- **The noise rule** (register P-3): rounds of before, after and before again,
  over at least 5 processes; instruction counts decide regressions; wall time
  has a floor of max(3%, twice the spread); and where a row's layout range
  exceeds the effect, the mean over seeded code layouts decides.
- **Every comparator's version is pinned:** node, Bun, the JDK and clang
  (register P-4). Every report records the machine's load, and reference
  numbers are taken whenever the landing lock is free and the load is low.
- **Native instruction counts per benchmark row gate the full run,** against
  the noise band, starting with the counting drivers (register P-5).
- **The compile-time guard adds backend code generation and link time**
  (register P-6).
- **Analysis budgets scale with program size,** and every exhaustion is
  reported by name (register P-7).
- **A nightly full run, and a weekly one with result caches off** (register
  Q-3); `--touching` selects tests only after a test proves that it selects
  deterministically.
- **A per-case ratchet on conformance records** (register Q-4): each case may
  only move toward passing, and a record changes only through a reviewed
  `results:` commit.
- **The node pin moves with node's LTS releases,** together with the Unicode
  pin (D2); node's own tests gate once the node lane resumes (register Q-5).
- **A differential program fuzzer is built now,** as a phase 2 instrument
  (register Q-6).
- **Every full run includes a sanitized, reference-counted differential run
  over the whole corpus** (register Q-7).

## Debugging, security and versioning (10-28)

From the open-questions audit; each is the register's recommendation.

- **Line tables in every build** (register X-1): `#line` and line tables by
  default, frame pointers on if they measure cheap, and an unoptimized debug
  profile.
- **`Error.stack` is symbolized from the line tables on demand,** and an
  uncaught error is reported in node's format; the cost is measured first
  (register X-2).
- **Hashing is keyed and seeded, with a tree fallback,** adopted once its
  pending A/B shows the cost, and J2 on the JVM (register X-4).
- **The bounds rule is written into the specification** (register X-5): every
  index is proved in range or checked, and an out-of-range read gives
  `undefined` (L4).
- **The library ABI version is built now** (register X-7), and result caches
  key on the schema, compiler and runtime digests.
- **Vendored assertions stay in release builds** (register X-8) unless a
  benchmark row shows their cost; then it is decided per library.

## Gate and landing (10-27)

- **The fast landing model,** all three parts ("yes I agree with all those 3
  parts about the gate. lets do it this way!"):
  1. a change owes only the checks it can affect, and a change that owes only
     tree checks lands at once;
  2. the gate itself is made fast: its waiting fixed, results cached by their
     inputs, and only the cases a change can affect run;
  3. land, then verify: code lands after a short check, a verifier gates
     `main` behind it, and a red landing is reverted automatically. Changes to
     the gate itself stay strict.

  It replaces "land only through the gate" for code once its tools exist.

## Lanes (09-23, 09-24)

- **Apple (09-23, 09-24):** macOS and AppKit first, iOS later. A Swift-shaped
  surface replaced the NativeScript-shaped one (09-24). There is no Mac
  hardware and no hosted CI: a local quickemu VM.
- **Windows (09-24):** Win32 first, then WinRT and COM, then WinUI 3. The
  mingw ABI through zig now, MSVC later. A quickemu Windows 11 VM; nts itself
  never runs on Windows. _Superseded 10-28:_ the compiler is to run on native
  Windows, after Linux and macOS
  ([register T-3](#products-toolchains-and-dependencies-10-28)).
- **React (09-24):** React gets its own runtime with typed internals; upstream
  React is the reference and the oracle only, never shipped.

## test262 (09-29, 10-02)

- **Done** means every ECMA-262 strict-lane file passes or sits under a named
  permanent boundary.
- **The permanent boundaries** are property descriptors, the metaobject
  protocol, the global object and realms, and three Symbol redirect hooks
  (`Symbol.toPrimitive`, `Symbol.hasInstance`, `Symbol.unscopables`).
  _Partly superseded 10-27:_ `globalThis`, `Proxy` with `Reflect`, object
  integrity and the descriptors they are defined by are in scope (Language and
  hosts, above).
- **Module tests** are in the lane (10-02), reversing 09-29.

## Wasm exports (10-14)

- **Objects cross an exported boundary by proof:** copied where the copy is
  invisible, live otherwise, through a cached wrapper; typed-array bytes are
  borrowed; never a silent copy
  ([record 0356](../0356-objects-cross-an-exported-boundary-by-proof-copied-where-invisible-live-otherwise.md)).

## Language (10-29)

- **A literal type is tested where an erased value enters it, and is never a
  proof.** Found when the parameter-arrival fix showed `claimed(value: 64)`
  returning 65 for every input, and a local array indexed by a `0 | 1 | 2 | 3`
  parameter skipping its bounds check under ASan. The user decided that an
  erased value (from `any`, `unknown`, JSON or foreign code) asserted to a
  literal type or an `enum` tests its value as well as its tag, as
  `JSON.parse(text) as T` already does: "yes, make erased values test the
  literal value". Asked about `number as 64`, the coordinator recommended no
  test, as in node: the value keeps its storage, method parameters admit such
  values without a cast, and the compiler takes values, ranges and bounds only
  from a proof over every arrival. Casts that change storage (a union member,
  a subclass) already test and throw. ScriptC draws the same line: it
  validates casts from run-time-typed values and between program classes, and
  documents no check for a cast between static types. Recorded in
  [types.md](../../language/types.md#decisions).

## Compiler (10-29)

- **C's number types are aliases where C's type is the same everywhere.**
  The user asked whether nts's scalars and C's types could be
  interchangeable, sketching one `Scalar<number, "label">` per kind, and
  agreed to the coordinator's recommendation:
  - a C type whose width and signedness are the same on every target nts
    builds for is an alias of the fixed-width kind (`c_int = Int32`,
    `c_short = Int16`, `c_longlong = BigInt64`, `c_double = Float64` and the
    rest), so the two mix in arrays, function types and overrides;
  - a C type that depends on the target (`char`, `long`, the pointer-wide
    integers, `wchar_t`) is a kind of its own;
  - each fixed width keeps an optional label of its own. TypeScript 7.0.2
    rejects a `Uint8` where a `Uint16` is written when the kinds share one
    label with a value per kind, and accepts it with separate labels;
  - a binding keeps the C type it was written with, for the witness and the
    emitted C.
  The missing names are built first. The page is
  [C headers](../../targets/c-headers.md#cs-number-types); the scalar table
  in `language/numbers.md` follows it.

- **Delegated decisions, late 10-29.** The user handed the coordinator the
  open questions of the evening: "take the best decisions you think we
  should make for all those issues you have mentioned". The coordinator
  decided:
  - the carried yield repair matches the JavaScript-era TypeScript's result
    for mixed valid and invalid yields if that compiler gives one, and is
    kept as it is otherwise; it goes when an official fix passes the
    controls;
  - the delegated `yield*` crash gets no patch; it goes into the upstream
    report, filed with microsoft/typescript-go as the root cause and then
    noted to tsrs, posted only after the user approves the exact text;
  - nts reports any internal panic, in the checker or the compiler, as one
    clear internal-error report with its phase, file and message and a
    distinct exit code, never continuing after it;
  - a solver's structural backstop asserts in debug and test builds even
    where an optional caller declines in release;
  - the super-linear lowering work (layouts and override tables rebuilt per
    function, the hierarchy cloned per entry, `in` scanning every type) is
    replaced by one shared context built once, after the memory-safety
    series and before the validation build's activation;
  - the licence guard's 36 s cost once a CC-BY input is declared is
    accepted, and narrowing it to projects that can reach an input is a
    follow-up;
  - if Babel cannot read caniuse-lite's data as a plain input without
    compiling its unpacking code, the Babel row stays blocked and recorded;
  - each worktree keeps only the cargo profiles its workflow builds
    (AGENTS.md), and `lane status` shows each tree's target size.

- **Every analysis converges or fails closed, compiler-wide.** Two silent
  wrong answers on `main` that day came from analyses that stopped at a
  round cap and handed on an unfinished optimistic result: `flow`'s fixpoint
  and `zero_sign`'s observed set, which lost a negative zero after a chain of
  72 steps. The coordinator asked the compiler lane to audit every capped
  loop in core. It found five more that do the same: legacy liveness and
  object-name closure, ownership freshness, the erased-only check before
  reference counting, class depth (which orders `instanceof` arms) and the
  suppliers of an inherited `this`. The rule `memory.md` already set for its
  analyses now holds for all of them (written into
  [architecture](../../architecture.md#decisions)). Each site becomes a
  worklist that converges, or a conservative answer on exhaustion, with a
  test at the old cap. The memory-safety sites go first.

- **Bounds checks are placed by one relational analysis.** The merge-bound
  fix put back checks that a wrong proof had removed. The user asked for
  smarter placement using TypeScript's static analysis, then left the design
  to the coordinator: "you decide about bounds check, no discussion needed
  anymore. its up to you." The decision, written into
  [objects.md](../../foundations/objects.md#arrays):
  - one analysis in `compiler/core` serves every backend. It tracks relations
    between values with constant offsets, learned from dominating branches,
    induction variables, allocations and, for a function no outside code can
    call, its call sites;
  - only an effect that can change a length ends a length fact, directly or
    through a call's whole-program effect summary. An element write ends
    none, and a call whose target is unknown ends them all;
  - loops it cannot clear are versioned, through the integral regions' loop
    versioning;
  - checks on one array merge;
  - the out-of-range path produces NaN where every use is numeric, and shares
    one branch with the program's own test for `undefined`;
  - every removed check is re-checked by name in the validation build;
  - it is bounded, from the compiler lane's review: a sparse worklist of
    difference constraints with a work budget, never an all-pairs closure, so
    a chain through many lengths cannot grow quadratically. A relation left
    unproved when the budget runs out keeps its check.

  Why: the census and the machine code
  ([notebook](bounds-check-placement.md)) show that a check left in the HIR
  costs a backend only where its own optimizer cannot finish the proof. clang
  removes `spectral-norm`'s `u[j]` check after inlining, while the LLVM
  backend keeps it in both inner loops. A proof made once in the core gives
  every backend the same result. Go's `prove` pass and LLVM's constraint
  elimination are the known designs.

  Order: the compiler lane builds it after the flow fixes have landed and the
  validation build's mode exists, and runtime2's loop versioning takes bounds
  as its second client.
- **LLVM is the frontier native backend, and C is held equally.** The user:
  "LLVM is the frontier native lane. C of-course equally." Both meet the bar
  on every row, and a row where LLVM is slower than C is a defect. In the
  10-29 comparator sitting the two are even on average (LLVM over C, geomean
  1.009 over 101 rows), but LLVM is more than 5% slower on 15 rows:
  `awfy-sieve` 1.31, `json-scan` 1.29, `upcast` 1.21, `awfy-permute` 1.14,
  `array-methods` 1.13. A likely general cause, found the same day: for
  `awfy-sieve`, nts's LLVM IR (before optimization) has no `nsw` or `nuw` on
  its integer arithmetic, no `inbounds` on its address computations, no
  function attributes or CPU, and no `!range`. It does carry 15 TBAA tags and
  6 `noalias`. The IR clang makes from nts's C (after `-O2`, so the counts are
  only a guide) has 54 `nsw`/`nuw`, 21 `inbounds`, 12 attribute groups with
  the CPU, 7 `!range` and 36 TBAA tags. The coordinator's guess that these
  missing facts cause the gap was measured the same day and refuted for the
  four worst rows. runtime added each fact to the IR by hand and counted
  instructions over a fixed amount of work (CPU 4, five repeats). No arm
  changed any count. LLVM over C in instructions is 0.992 for `awfy-sieve`,
  0.983 for `awfy-permute`, 1.000 for `array-methods` and 1.218 for
  `json-scan`, against 1.31, 1.14, 1.13 and 1.29 in wall time. So three rows
  run the same or fewer instructions more slowly, which the cycle counters
  and the layout-interval instrument are to explain, and only `json-scan`
  executes more. The LLVM IR is still to state what nts proves
  ([native](../../targets/native.md#two-backends-one-runtime)), as the design
  that lets it pass C, but not as the explanation of these rows.
- **Two LLVM-backend causes, found and decided for building** (10-29, the
  coordinator, on runtime's measurements at CPU 4 under the lock). The
  layout-interval instrument (20 layouts per arm, 99% bootstrap) shows the
  wall-time gaps are real: `awfy-sieve` +28.3%, `awfy-permute` +7.6%,
  `array-methods` +4.5%.
  - `awfy-sieve`: with the same instruction count, LLVM took 8.524M cycles
    and 98.2K branch misses against C's 6.995M and 27.9K. The misses sit on
    the data-dependent `flags[i - 1]` test. With `nsw`/`nuw` added by hand,
    LLVM took 6.584M cycles and 29.3K misses, 5.9% under C, because the
    no-overflow fact changes the loop's shape. The compiler lane's soundness
    review licenses only `nsw`, from the same exactness map
    (`core::exact`) that lets C use signed arithmetic, so the shipped
    change carries `nsw` alone, confirmed by a sitting of its own.
  - `json-scan`: link-time optimization internalized `scanNumber` on the
    C path and specialized it to the program's one JSON text, while the
    LLVM path kept it public and generic. Marked `internal` by hand, LLVM
    ran 10.431M instructions against C's 10.651M and its own 12.972M. The
    coordinator first attributed the difference to `dso_local`. runtime
    measured that alone and refuted it: with `dso_local` and identical
    linker resolutions, the LLVM path still kept the function external.

  Both are built: `nsw` from the exactness map, and a product-aware
  linkage rule decided by the coordinator on the compiler and runtime
  lanes' proposal. In an executable, a definition is external only if
  something outside resolves it by name: entry points, names the product
  publishes, names a loader or by-name registry looks up, and symbols
  native code links against. Everything else, including a module's exports
  the product does not publish (`scanNumber` is exported but not public
  API), is `internal` in LLVM and `static` in C, from one shared decision.
  Generic and shared outputs keep their external ABI. No hidden visibility,
  and nothing left to link-time internalization. The first wording also
  made external every function whose address goes to native code. The
  Objective-C snapshots caught that: the compiler lane showed that
  `Counter__bump` and `Held__state` are reached through static shims whose
  addresses are registered, so a pointer-only callback is kept but stays
  private.

## Contributors and packages (10-29)

- **CC-BY-4.0 data may be a benchmark's input.** The Babel workload of the
  Web Tooling Benchmark needs caniuse-lite, which is CC-BY-4.0 and outside
  the permissive list. The user allowed it as a benchmark input only:
  attributed, kept under `benchmarks/`, and never linked into nts or into a
  program nts builds. Recorded in
  [cloud-agents](../../contributing/cloud-agents.md).
- **The worker-budget patch is removed; tsrs stays as upstream wrote it.**
  The patch gave the vendored checker one thread limit, set once by nts, so
  that compile work measured the same on any CPU mask. The coordinator
  approved it on 10-28 without checking the 10-24 rule, which allows one
  temporary patch, for the two checker crashes only. The user approved
  offering it to oxc-project/tsrs, with the pull request itself approved by
  the user before it opens, but upstream's contribution guide keeps pull
  requests closed, so nothing was sent. Asked for an alternative that leaves
  tsrs unchanged, the coordinator found upstream already has what
  measurement needs:
  - the checker count and a single-threaded mode, both of which nts already
    sets;
  - `RAYON_NUM_THREADS` for the parsing threads, which tsrs's own benchmarks
    set to 1 when they count instructions.
  The user decided to remove the patch. Measured compiles run
  single-threaded, with that variable fixed by the gate's environment, and
  the compile-time record refuses a measurement taken otherwise. nts's
  `--workers` option goes, or becomes what upstream lets nts control. The
  crash patch's read-only hook for two tests is the remaining addition
  outside the rule, and the user keeps it for now.

## Plan (10-29): the Bun and ScriptC studies

- **The studies are audited, not adopted wholesale.** Two cloud agents studied
  Bun's ahead-of-time compiler (oven-sh/bun #45631) and ScriptC; the user
  asked for an audit, experiments where an idea's value is unknown, and the
  outcome in the plan. The coordinator held new optimization starts, not the
  whole team, during the audit: correctness, infrastructure and web work went
  on. The merged table is [the audit](aot-studies-audit.md); the decisions
  are in [plan.md](../../plan.md#from-the-bun-and-scriptc-studies).
- **Comparators:** the user replaced Bun's JIT with the two ahead-of-time
  compilers: "add scriptc and bun with AOT this time instead of plain bun".
  ScriptC runs with its automatic Node islands off, so every column compares
  native code. The coordinator noted that Bun's author reports AOT losing to
  its JIT in places, so the JIT may be the stronger rival on some rows.
- **The validation build checks numbers inductively** (10-29, the
  coordinator, on the compiler lane's prototype). Three ways to check
  narrowed numbers were measured by hand on emitted C under the production
  flags: re-checking the removed bounds checks only; a full double shadow of
  every number; and the inductive oracle, which checks each narrowed value
  where it is defined against the original double operation recomputed from
  operands already checked. Instructions per normal build, on the arrays,
  elementwise and sieve workloads:
  - bounds only: 5.1, 10.0 and 1.0 times;
  - full shadow: 17.2, 94.1 and 11.4 times;
  - inductive: 5.2, 52.8 and 3.3 times.

  The inductive oracle checks every narrowed number at a fraction of the
  shadow's cost, and every sabotage control (a bypassed entry, corrupted
  `i32`, `i64` and phi values, a lost bit above 2^53, an `INT64_MIN - 1`
  overflow) traps by its name. The prototype also caught the merge-bound bug
  on main by its trap, where ASan read allocator padding without complaint.
  Its corpus cost is not yet known; it decides the mode's place in the
  nightly run ([plan](../../plan.md#from-the-bun-and-scriptc-studies)).

## Calling C (10-30)

The user, the coordinator, four research reports and the measurements in
[record 0361](../0361-calling-c-from-a-header.md) settled how TypeScript
calls C. The specification is [Calling C](../../targets/calling-c.md).

- **No generated layer that needs metadata.** A first proposal generated a
  "plain layer" from a per-library file of facts. The user: "I think I do not
  like the plain layer. It needs extra metadata." Refined APIs come instead
  from TypeScript packages written over a binding, and from Node-API addons
  once nts loads them (I-10).
- **The binding is the C API as the header declares it,** written with
  TypeScript's values: "when binding a C library from a header, the
  developer would expect the same API like it is in C, but write it with
  JS/TS semantics." `bind-c` binds whole headers per target, with no file of
  facts. This replaces the overrides file of B-1.
- **The rules,** accepted by the user ("I accept your recommendations"):
  - struct classes over C memory at a fixed address, `new T({...})`
    zero-filling, read-only nested fields, copies by `Object.assign` and
    copy constructors; `local<T>()` removed;
  - `Ref<T>` for out-parameters, since TypeScript's checker cannot see C
    write to a variable (measured with TypeScript 7.0.2);
  - `addrOf` on fields and elements, only as a direct argument;
  - typed arrays and `CArray<T>` as C memory, plain arrays only where C just
    reads, and pointer fields that keep their targets alive;
  - a `string` for `const char *` for the call, an interior zero as a
    `TypeError`, results as pointers read with `stringFrom`, and `cstring`
    for strings C keeps;
  - handles opaque and nullable, released by the program;
  - return codes as values, `errno()` saved as each call returns, and C
    adapters for `longjmp` libraries;
  - callbacks as functions that capture nothing, data through the context
    pointer or a `Handle`, and an escaping throw as the program's uncaught
    error;
  - every pointer and handle nullable unless the header says non-null, and a
    NULL non-null result as a `TypeError`;
  - enums open unless declared closed, C shims for function-like macros and
    `static inline` functions, and variadic calls typed per call with
    `format` checked;
  - a checking build that runs tests under AddressSanitizer and poisons what
    each call was lent.
- **ResourceFlow (I-5) and the fact tags.** ResourceFlow keeps checking the
  ownership facts a platform's metadata states (GObject, Objective-C, COM,
  Windows). For plain C, a header states no ownership, so its work is the
  checks above. The fact tags (`@ntsNoEscape`, `@ntsFree`, the closure kinds,
  `Counted` and the rest) stay only where metadata generates them.
- **`node:ffi`.** The user: "we should also support it at some point, because
  we are gonna update our nodejs version." nts implements `node:ffi`,
  compiling literal definitions to direct C calls, and generates a
  `node:ffi` implementation of each binding so that C-interop programs are
  compared with node. The node reference moves from Node 24 to Node 26, the
  latest LTS line.
- **The plan.** The user: "I think it should placed directly into our plan
  and be built in parallel." It is phase 2, item 9 of
  [the plan](../../plan.md), with owners for each stage.
- **The audit's fixes.** The user had asked for "one last audit" and accepted
  the coordinator's recommendations. The audit
  ([report](c-interop-research/audit.md)) found four rules that let ordinary
  TypeScript reach freed memory, and the coordinator took its fixes into
  [Calling C](../../targets/calling-c.md): a value lent to C lives to its
  block's end; a buffer once lent cannot be detached; nested references hold
  their root, with `CArray` indexes checked; handles are checked integer
  tokens. With them: a C call ends what the program knew about memory C can
  reach; stored pointers are held by their object; the generated types are
  stated; plain-C callbacks run only on the owner thread inside a C call, and
  TypeScript signal and exit handlers and `setjmp` are refused; struct
  classes are branded, with their fields as own properties and `copy` as C's
  struct assignment; header attributes such as `counted_by` are read;
  variadic arguments carry a C kind; `CFunction`, `unsafeCast` and pointer
  constants; `errno()` and `lastError()` are saved only where read. The
  coordinator departed from the audit in three places
  ([record 0361](../0361-calling-c-from-a-header.md#the-audit)). Five decided
  pages changed with it: native.md (stored pointers are held), errors.md (a
  throw escaping a C callback ends the process on every target), gtk.md and
  windows.md (a zero inside a string throws) and memory.md (a lent value's
  lifetime).
- **`node:ffi` later.** The user, after the decision: "we will tackle node:ffi
  at some point later. no need to integrate it now. we just have to keep it in
  mind." It leaves the plan's stages, and the design keeps room for it
  ([Calling C](../../targets/calling-c.md#later-nodeffi)).
- **Node 26 later.** The user: "No need to interact with Node 26 yet though.
  Why do it? node ffi later, update to node 26 later." The node reference
  stays on Node 24; the move waits with `node:ffi`, and the work started for
  it is kept, unlanded.

## Contributors and language (10-30)

- **A handoff may assign a cloud agent any path.** The user: "yes chatgpt
  agents can work to whatever we need to". The paths a handoff names are that
  task's exception to the default out-of-scope list. The first such task is
  the program generator, in `tooling/census/generate/`
  ([cloud-agents](../../contributing/cloud-agents.md#decisions)).
- **Tests are written naturally, never around a compiler gap.** The user:
  "we should avoid adding eval and new Function etc... but normal typescript
  that we are supposed to eventually support, should be written as it should
  be, with no hacks or compromises because we have a compiler gap. the
  compiler gap should be noted, and when it is the right time, we support
  it".
  - The coordinator had asked the proofs suite's author to steer around
    three shapes nts refuses today: a `const` reading a module-scope loop's
    variable, some `bind` and `apply` forms, and a per-iteration `let` that
    closures capture. All three requests were withdrawn.
  - The module-scope loop gap went to the compiler's queue, with the
    suite's refused cases as its guards.
- **Reflection may yet be supported.** The user: "Reflection MIGHT eventually
  be supported though. We will do an investigation when we have our compiler
  bulletproof." The investigation covers what the boundaries page refuses
  today, the prototype chain's reflection and the redirect hooks, beside the
  set already in scope for later. `eval`, and `Function` given run-time
  source text, stay a permanent boundary
  ([boundaries](../../language/boundaries.md#decisions)).
- **WHATWG text in source code is BSD-3-Clause; MDN's prose is CC-BY-SA.**
  - WHATWG's standards state: "To the extent portions of it are incorporated
    into source code, such portions in the source code are licensed under the
    BSD 3-Clause License instead."
  - MDN's documentation is CC-BY-SA 2.5 or later, which the permitted list
    leaves out.
  - So the JetStream TypeScript-library port (#118) stays blocked, since it
    embeds TypeScript's DOM library, MDN-derived comments included, in its
    program's source.
  - nts's own binary embeds the same library files through the vendored
    checker, so their MDN attribution is owed in the top-level `NOTICE`
    before nts is distributed.

## Node 26 (10-31)

- **The move.** The user: "nodejs 26.13.0 is no[w] the LTS version. I think
  it is time to 'migrate' to it." This ends the 10-30 deferral
  ([Calling C](#calling-c-10-30)); `node:ffi` stays for later.
- **The approach.** The user: "I think we should just mechanically 'update'
  third_party deps and .tool-versions node version and do no check. I think
  there is no point to gate or benchmark anything yet. I think there is
  higher value to see how we are gonna update/migrate/enhance our
  runtime/node code. The procedure and the 'migration' would be interesting.
  Then we [can] only run the nodejs test suite."
  - The node lane resumes for it, on one branch
    ([plan](../../plan.md#now)). A mechanical commit moves the pin, node's
    sources, and the bundled libraries' recipe and licence records.
  - `runtime/node` then moves module by module, each against node's own
    changes between the two versions. Node 26's tests on both lanes check
    it.
  - `zlib` is the pilot that settles the procedure, and the procedure is
    reported to the user before the other modules follow.
  - The branch lands once, through one gate, and the benchmarks run after.
  - Each tree links the node inputs its own `.tool-versions` names, from
    directories keyed by version, so trees on both versions coexist during
    the move.

## JVM class archive (10-31)

- **The decision.** The user approved shipping a JVM program with a class
  archive, on the coordinator's recommendation. `nts build` writes the archive
  from the classes it emitted, without running the program. The program uses
  it on the Java that built it and runs the same without it on any other.
- **Why.** A runnable jar's first call pays to load and parse its classes. In
  a probe on the four case-conversion rows, an archive cut nts's first-call
  CPU time 5–6× on every row. That was enough to beat Java's own first call on
  the `œ`, Greek and CJK rows; ASCII, Latin-1 and unchanged text still lost.
- **How it lands.** As its own change with startup rows, after D4's
  corrections; helper2 builds it and runtime3 reviews it as the JVM's owner.
  The design note first settles three things:
  - how the archive reaches the JVM, since a runnable jar's manifest cannot
    name JVM options;
  - what a different Java does with it, verified rather than assumed;
  - whether the archive is reproducible byte for byte.

## Native export names (10-31)

- **The decision.** An export's derived C spelling is the published contract:
  literal and never escaped, with the existing keyword suffix (`bool_`) as the
  only change. Any public spelling in nts's reserved `__nts_` namespace is
  refused with NTS2007, whether or not it collides with a generated name
  today. Private names that only look reserved get a reversible escape that
  never reaches a header. The coordinator decided this under the user's
  delegation; runtime3 built it, and it landed in 4dcd0a422.
- **Documented.** The user approved the page line on 10-31, apart from the
  C-interop docs still being worked out.

## Language (11-01)

- **A type predicate or an assertion function over an erased value asserts
  as `as` does.** Found when compiler4, building the per-type property plan
  for the guarded-Record memory hole, asked what sixteen soundness cases
  should give. In each, a lying `value is { value: number }` or
  `asserts value is ...` narrows an `unknown` holding `{ value: "7" }`, and
  the case expects node's string. The coordinator decided under the user's
  10-27 choice ("Catchable TypeError", register L6) that `x is T` and
  `asserts x is T` are TypeScript's other two ways to claim a type for an
  erased value without proof. The same lie throws the same `TypeError`
  however it is spelled. Keeping node's string would leave every value read
  through such a guard erased, the representation cost that decision chose
  not to pay. The check sits at the first field or element read that needs
  the narrowed representation, never at the predicate call. A false
  predicate over a typed value (an `A | B` narrowed to `B`) behaves as node
  does. Recorded in [types.md](../../language/types.md#decisions).

## Typed-array subclasses (11-01)

- **The decision.** A class extending a typed array is its own class with the
  view's representation. The coordinator decided it under the user's
  delegation, on ClaudeHelper's design note:
  - its own descriptor, the runtime view's in everything but name and
    methods, and a descriptor kind for views, which `instanceof Uint8Array`,
    `ArrayBuffer.isView` and native hand-off read;
  - `instanceof Bytes` takes the ordinary class path, no longer folded to
    `false`;
  - the view is made with its class where `super(...)` makes it: in C through
    a creation helper that takes the descriptor, and on the JVM as a
    generated class extending the element's view class, since a Java object
    cannot change its class;
  - species through a slot every view descriptor has. A chain with no
    declared constructor makes the same view with the receiver's descriptor.
    A declared constructor is called as JavaScript calls it, with
    `(buffer, byteOffset, length)` from `subarray` and `(length)` from
    `slice`, through construction by identity. The call is direct wherever
    the closed world proves the receiver's class, so a plain `Uint8Array`
    costs nothing; only an open receiver loads the slot. A
    `static [Symbol.species]` that names a known class makes it, and any
    other species getter is refused by name;
  - names: `[object Uint8Array]` from the element type, and `Bytes` from
    `constructor.name` and inspect, with a guard per printer.
- **Species through a declared constructor,** ruled on ClaudeHelper's
  question while building it. Each class with a declared constructor in its
  chain gets two species entries, synthesized calls of its constructor copy
  keyed on the class. They are reached through synthetic call sites in the
  copy planner, so a union parameter gets its member copy. Where the declared
  parameters do not accept the species arguments (`constructor(length:
  number)` reached by `subarray`'s buffer), the target is still node's
  answer, since a false type claim on a typed value behaves as node does. It
  is the same problem as a bivariant method argument, and it lifts with the
  representation taken from proved arrivals. Until then that `subarray` or
  `slice` call is refused by name, with a refusal fixture and an accepting
  control.
- **Why.** `new Bytes(4) instanceof Bytes` was folded to `false`, and
  `subarray` and `slice` lost the class: silent wrong answers, recorded in the
  builtin-identity family. The class had no descriptor, so the test had
  nothing to compare.
- **Cost.** A program without typed-array subclasses changes only a view test,
  from one pointer compare to a kind load, on erased paths. The typed-array
  benchmark rows are measured as an A/B against main.
- **How it lands.** Construction by identity (#144) makes the subclass's
  constructor run. ClaudeHelper builds the rest on it: the failing fixtures
  first, then the runtime kind, descriptors and creation, species, the JVM
  classes, and the records last.

## Team and priorities (11-01)

- **Foundations and correctness in parallel.** The ChatGPT families
  recorded 264 silent wrong answers in the TypeScript suite on C, and under
  "silent wrong answers first" both compiler agents had moved to them, so
  the memory analysis, bounds-check placement, regions and the builtins
  mechanism's stage 3 stood still for four days. The user: "we should work
  parallely on correctness and foundations. the tests that the chatgpt
  agents bring are nice yes, but I started chatgpts so we can leverage them
  to write 'boilerplate' tests lets say. not try to pass every test. this
  is like running test262. We should focus more on getting the foundations
  close to our planned result/performance! Of course there will be bugs and
  we should fix them." So the foundations are the main line; bugs are fixed
  beside them, a silent wrong answer before a refusal and both by how much
  real code they affect; and the families' failures are recorded, as
  test262's are, without setting the order of work.
- **compiler3 returns to the foundations track** once its module-scope loop
  fix (#164) lands (memory stage 2, then bounds-check placement, then
  memory stage 3) and stays there. compiler4 and ClaudeHelper fix bugs;
  compiler4 takes the typed containers' remaining wrong answers (#158) after
  #159, since they are the foundation's own.
- **Stage 3 of the builtins mechanism** has had no owner since runtime2
  left. It goes to the runtime agent once its compile-time fix (#168) lands.

## JVM class archive (11-02)

- **The decision.** The user approved, on the coordinator's recommendation,
  an archive that belongs to its installation, revising the 10-31 entry,
  which expected one archive shipped with the program. An explicit build or
  install step writes a classic CDS archive at the jar's final absolute path,
  from the emitted classes and without running the program. The jar stays the
  reproducible, portable product. The archive repeats byte for byte at the
  same path and differs between installation roots. A launcher supplies it
  only when the selected Java's `release` file matches the one recorded when
  it was written, and otherwise runs the plain `java -jar` route. A moved or
  changed jar falls back the same way until the archive is written again.
  With it, a program the build proves can start no threads of its own (no
  Java interop, no host provider that starts threads) returns from `main`
  after its work drains with status zero, instead of calling `System.exit`.
  Every other program keeps the exit path.
- **Why.** helper2's design note measured the alternatives on 409dd, on eight
  CLI-built jars under Corretto 21 and OpenJDK 27. The installed archive won
  on every row. A first-run cache costs about 330 ms on its first launch, 8–12
  times a warm start, which a one-shot program never earns back. JDK 27's AOT
  cache regressed four rows and was neither relocatable nor byte-reproducible.
  A relative-path classic archive reproduces across roots but fails from
  another working directory. With the clean return, startup falls to
  0.71–0.82 of today's on all eight rows. The remaining gap to plain Java is
  2–4 ms of entry reflection and initialization.
- **How it lands.** helper2 builds it as its own change with startup rows,
  runtime3 reviews it as the JVM's owner, and the launcher is qualified on
  each platform it ships for. The design note goes into `docs/records/` with
  the change.

## JVM generated names (11-03)

- **The decision.** On the coordinator's review, generated JVM members use
  `¢nts$`, a namespace outside TypeScript identifier syntax and outside the
  mangler's image for authored names. Authored `nts$` members remain valid. One
  closed member catalogue generates the compiler, runtime and tooling
  bindings; freshness and exclusivity checks prevent a second naming producer.
- **Identity and spelling.** Available source identity is encoded readably and
  injectively, rather than replaced by encounter-order ordinals. Property-key
  domains remain separate, dispatch retains its hierarchy-owned relation, and
  static values retain their producer-owned declaration. Anonymous identities
  are explicit. The catalogue covers members only. Generated classes retain a
  separate authority for declarations and instantiations and one publisher,
  which reuses a request from the same owner and rejects a different owner
  under the same name
  before generation.
- **Why.** Compiler protocols must not override an authored member or hide an
  inherited Java facade. Readable source identities also keep stack traces and
  verifier records useful when unrelated declarations are inserted. Observers
  consume structured method identities and compiler-owned raising relations,
  so a rename cannot silently disable their checks. The contract is in
  [JVM and Android](../../targets/jvm.md#decisions).

## Lanes hold for the new workflow (11-03)

- **The decision.** After the usage limit stopped every Codex lane on the
  morning of 11-03, the user resumed them: each lane finishes its current
  job to landing, at the same bar and without hurry, and then holds. New
  work goes through the new project workflow instead of long-lived agents.
- **Who is still working.** compiler4 (#159), nodejs (#193, then Node 26),
  tsrs2 (the gate tooling) and the Codex chromium agent. The others hold.

## Chromium performance bar (11-05)

- **The decision.** The user set the Chromium lane's bar: compiled TypeScript
  calling Blink is as fast as Blink's own C++ calling it directly. The
  `blink-intrinsic` lane of `tooling/chromium/benchmark.ts` is the target on
  every kernel and every shape, entries included. V8's page script stays as a
  reference column.
- **Why.** The lane exists to remove the JavaScript layer between a program
  and Blink, so the cost left to remove is everything the compiled side pays
  beyond Blink's own calls. Beating V8 is not enough: on 11-05 the compiled
  canvas call already beat V8 at one entry per call (0.94 times), while its
  entry still cost about 61 ns more than Blink's own C++. The contract is in
  [Chromium](../../targets/chromium.md#decisions).

## Language boundaries (11-05)

- **The decision.** The user: "I think we should only skip support for eval,
  new Function and with (I might forget something that is really unsafe like
  with and super dynamic like eval). for the rest, we have to find the best
  representation/performant solution when it is time to." Two permanent
  boundaries remain:
  - code made from text while the program runs: `eval`, direct or indirect,
    the `Function` family's constructors given source text, and a timer given
    a string of code;
  - sloppy mode, which includes `with`. `Symbol.unscopables` acts only inside
    `with`, so it goes with it.
- **Everything else is in scope.** The prototype chain's reflection and
  replacement, realms, `Symbol.toPrimitive` and `Symbol.hasInstance` join
  `globalThis`, `Proxy`, `Reflect`, object integrity and the descriptors. Each
  is built after the static foundations, with the best representation the
  compiler can prove, and costs nothing where a program does not use it.
- **What it replaces.** The test262 boundary list of 09-29, and the 10-30
  "reflection may yet be supported", which this answers with yes.
- **test262.** Only the two boundaries leave the denominator. The exclusion
  files are narrowed to them as planned work. The contract is in
  [Boundaries](../../language/boundaries.md#decisions).
- **A third boundary, the same evening.** The user: "this should not be
  supported: changing an object's prototype at run time." So
  `Object.setPrototypeOf`, `Reflect.setPrototypeOf` and assigning `__proto__`
  are refused permanently. Reading a prototype and choosing one when an object
  is made (`Object.getPrototypeOf`, `Object.create` given a prototype,
  `__proto__` in an object literal) stay in scope.

## Tests-only landings (11-05)

- **The decision.** The user: "Why do we need the gate for those test
  fixtures. I guess we should revise our rule for the gate? Just land them!
  They are just test fixtures." A change that only adds or edits test
  fixtures lands without a gate run, like documentation.
- **Why the records still come with it.** A fixture's record is the gate's
  verdict on it, and a fixture without one turns the next train red for
  someone else. So the coordinator records new fixtures with the gate's own
  recorders on main's official pin, twice and identical, and checks that only
  new rows appear. The contract is in `AGENTS.md`.
- **Failing tests land too.** The user, the same evening: "of course they
  should be included in our main. it is normal for tests to fail. they are
  tests." A test is never held out because nts cannot build it. The record
  gains a build-failure outcome (#228), so the failure is pinned the way a
  wrong answer is, and the four existing hold-out commits are reverted once
  it lands.
- **First use.** The thirteen ChatGPT families of PRs #391 to #454, 3,118
  files: 3,110 tonight, and the 8 that nts cannot build yet once #228 lands.
- **The gate's tooling.** The same evening the user asked for a survey of
  mature build and test tools, such as Bazel, Buck2, Nx, Turborepo, tup and
  BuildXL, before more bespoke work. The file-access recorder (#245) is held
  at a WIP checkpoint until the survey's verdict.

## TypeScript oracle ownership and public emit (11-04)

- **The decision.** The pinned public TypeScript API creates the configured
  checking program with noEmit semantics and emits its source-resolved program
  through `ORACLE_EMIT_OPTIONS`. Complete files, import edges, raw input byte
  hashes and diagnostics are checked before publication. The producer's
  sourceFileName relation owns outputs; source maps only present coordinates.
- **Owner imports.** Imported ordinary sources keep their nearest project,
  including nested owners. Full configured checking context stays intact while
  only the requested closure is published in a source-layout mirror. Reference
  overlays change output locations only. An emission-only TS2877 is accepted
  only through its exact checker relation and its target owner's executable;
  both consumers validate that relation and all raw diagnostics remain bound.
- **Reuse.** Owner emission is shared only within a registered run and replays
  every recorded observation on reuse, including failed lookups and directory
  reads. Changed inputs require re-emission. Binding injection uses published
  source identity and the captured namespace's present, absent or unknown
  answer.
- **Scope.** Authored JavaScript CommonJS runs as plain Node outside the capture
  claim and is reported separately. Transitions into TypeScript, ESM or
  providers require captured ownership; unproved governed requests hold before
  Node resolves them. General CommonJS replay belongs below Node.
- **Execution ownership.** Fresh execution owners retain read descriptors from
  before launch; loaders retain validated append descriptors. Exact child
  delegation carries the validated environment and paired reservation/ready
  records, so caught bootstrap failures hold their owner. Descriptors close on
  every path, and drained results belong to one execution.
- **Why.** One program authority preserves source checking and resolution, while
  explicit captured ownership prevents omitted inputs from becoming ordinary
  missing files. The specification is in
  [TypeScript](../../conformance/typescript.md#decisions).

## TypeScript emitter authority, runtime target and run seal (11-04)

- **The decision.** TypeScript's own emit, run by Node, defines the oracle's
  answer where native type stripping differs. Our negative-zero enum case
  follows the emitter's folding to positive zero. One ES2026 emit target serves
  Node 24 and 26, with the owner's module and class-field defaults carried and
  its original library inputs preserved.
- **Why.** Neither supported Node parses the emitted ESNext decorators. The
  pinned compiler rejects RegExp modifiers at ES2024 with TS18062, while the
  permanent syntax controls run the ES2026 output on both Nodes. The public
  compiler's own programs pin every accepted target's effective defaults.
- **Run ownership.** A canonical parent validates the dependency image once and
  hands consumers a version-specific ready-record seal. Each acquisition
  checks that inode and its exact stat identity; metadata hashes and actual-use
  bytes, links, kinds and query domains remain checked. A changed seal is a
  named instrument hold, not evidence against a landing. Outside a run,
  acquisitions keep full validation. The specification is in
  [TypeScript](../../conformance/typescript.md#decisions).

## Oracle snapshots and Node resolution (11-05)

- **The decision.** A preparation validates all original observations before
  publication and again after its consumers drain, before any measured row or
  cleanup. A final difference holds the entire session. Children authenticate
  the compact index and the exact bytes they load, without replaying originals.
- **Resolution.** One dedicated process per Node version and run batches public
  hook queries without evaluating targets. Children replay authenticated answers
  only with the same effective options and executable identity; a live holder
  pins the binary and its process birth. Unrecorded requests retain the bounded
  live path and its complete domain proof.
- **Maps and startup.** Map options come from the owner; the oracle adds none.
  Generated type-free runtime assets live only in run scratch and are checked
  before evaluation. Parent-only capture code stays out of children.
- **Worker ownership.** A closed, captured driver gets private context through
  workerData. Reservations record begin and ready; a parent closes a failed
  launch only before begin. Incomplete bootstrap and invalid handoffs are named
  instrument holds even when test code catches the error.
- **Why.** Repeating complete proofs in each process makes work depend on the
  snapshot's size. The parent establishes one snapshot for the run; children pay
  for the authenticated paths and bytes they use. The specification is in
  [TypeScript](../../conformance/typescript.md#decisions).

## Fresh start (11-06)

- **The decision.** The user approved the workflow in
  [`docs/workflow.md`](../../workflow.md) and a fresh start of the machine:
  "for sure remove every branch/worktree that is not needed", keeping the
  Chromium build caches. On archiving the rest: "by archiving it, we for sure
  will forget it." On the Codex archive: "I think we should just ditch them."
- **What replaced archiving.** No new `refs/archive/` refs. Unfinished work
  stays on a branch only while a task in [`plan.md`](../../plan.md) names it;
  everything else is deleted. Two reviews read every branch the old rules
  would have archived: the retired lanes' resume notes, and every finished
  commit since 10-20 that no task cited. Their still-wanted work became
  tasks with branches.
- **Citations stay resolvable.** A commit that a record or result on `main`
  cites by hash, and that `main` does not contain, gets `refs/cited/<sha>`, a
  pointer at that commit alone (272 on the day), so deleting branches never
  breaks a citation.
- **The Codex archive is gone.** Its 140 refs dated from 10-03 to 10-12;
  `main` had moved 2,850 commits since, one fix had been taken from it in a
  month, and a bug it fixed that still exists shows up as a failing case.
  The quarry rule left `CLAUDE.md` and
  [the workflow page](../../workflow.md), which replaced the old one.

## The switch (11-07)

- **Records follow landing** (user, 11-06: "shouldn't tests and benchmarks
  land directly?"). Every record check lists a case with no row as pending
  and does not fail it; `tooling/records/record-pending.ts` writes the rows
  after landing. The ratchet ranks a silent wrong answer below a loud defect,
  so a wrong answer that becomes an abort passes as an improvement; a case
  refused before and after, for other reasons, is accepted, because lifting
  one refusal exposes the next on every compiler improvement. Any other
  change within a rank still fails.
- **The landing check is its own tool**, `tooling/landing/`, not a mode of the
  old lander: one change at a time against the newest `main`, so trains,
  halving, attribution and holds had nothing left to do. It reuses the step
  runner, the path rules and the canonical environment. The old lander and
  the lane machinery were removed with the switch.
- **Counting is the full check's own hourly step**, not a gate step: inside a
  landing, the machine's state would turn a good change red, and inside the
  core it would start a culprit search with no culprit.
- **A test that starts a real gate runner owns its memory reading and its
  unit.** On 11-07 a stacked train went red on a tooling test whose inner run
  read the host's memory inside a full gate and waited silently past the
  tooling runner's watchdog, and a runner orphaned by a proof spun a core in
  the tmux pane's own cgroup, where no unit could stop it.
- **A gate step may not wait forever.** On 11-07 the `dex` step compiled one
  benchmark port for 4.6 hours at full CPU, and the queue waited with it.
  Every step and every per-case compile gets a time bound, and a timeout is
  a recorded outcome.


## TypeScript case transform and shared answer (11-07)

The single-file TypeScript case suite uses the pinned public `transpileModule`
API. Node judges the resulting JavaScript; nts performs the case's type checking
and compilation. A checking Program adds work that the reference execution does
not need. The syntax-only path also covers the corpus's const enums and internal
namespace aliases, with permanent controls following those constructs.

The run measures one answer per case and shares it across the backend steps.
Preparation stays inside admitted worker lifetimes, and each executable snapshot
is finalized and released before the worker takes its next case. Original input
facts and the authenticated result remain run-owned. Reuse validates every
recorded observation, including failed lookups and directory listings. The
captured-JavaScript loader retains its unknown-domain holds.

Named populations are selected before sampling. Omitted recorded cases are not
missing, selected unrecorded cases remain pending, and selected recorded cases
still pass through their ordinary comparison. The full check's writer measures
pending cases. General project graphs retain their owner-program checking and
emission contract.

## Baselines for the gaps Node 26 exposed (11-08)

Four wide steps were red after the Node 26 runtime: definitions in five
modules, zlib's compile time on both providers, and the refusal profile. Each
loss is pinned by a refusal fixture with a control and a plan task. The user
accepted today's numbers as the new baselines: the five definitions floors at
their counts, zlib's compile-time baseline re-recorded (five repeats, the 1.10
tripwire kept) and the profile ceiling at 1,929 (1,889 plus the usual 40).
These floors are kept by hand, so the task that restores the functions raises
them back.

## The old workflow's history stays (11-08)

Asked how far the cleanup of old-workflow references should go, the user chose
"leave history, move notebooks": instructions, the workflow's tools and data
notes say only the current way of working; provenance written in the old
lanes' words ("Found by the JVM lane") stays as written; dated notebook pages
outside `docs/` move to `docs/records/notebooks/`.

## The full check sweeps (11-08)

The user approved the full check removing, each hour, two kinds of leftover
its count reports, and nothing else. The count had only reported: on 11-08 it
named 52 red lines, which the user removed with a reviewed script, and by the
evening runs stopped since had left 38 more folders, and the full check's own
records runs had left two pins of commits no longer `main` or `verified`.

What it removes: a folder a stopped run left in a scratch root of `keep.json`
past that root's age, when nothing inside it changed since (a run may still
be writing it otherwise); and a pin whose provenance says the full check
built it, for a commit that is neither `main` nor `verified`, a day old and
named by no task in `docs/plan.md`. A link is never followed and nothing
outside `~/.cache` is touched. What stays report-only: folders no rule keeps,
pins anyone else built (a peer's evidence), the node test roots, branches and
worktrees.

## Hand-run gate logs are swept (11-09)

The user approved a third kind for the full check's hourly sweep: the logs of
gates run by hand (`~/.cache/nts-gate/runs`, from `all.sh` and `pinned.sh`)
once they are past three days. The landing and full checks prune their own
runs; a gate run by hand has no service to prune it, so its logs stayed until
someone removed them, and the count was red each time one passed three days
(the first on 11-09, a run of 11-06).

A run's folder goes when it is past three days and nothing inside it changed
for those three days, so a run still writing is never removed; `latest`, the
link to the newest run, is never followed. Everything else the count reports
stays report-only.

## The full check stops empty, unbound nts slices (11-10)

A fourth kind for the hourly sweep, from #633, whose card the user took: an
empty nts slice bound to no active unit is stopped by name
(`systemctl --user stop <slice>`, never by PID). A census's slices bound to
nothing, so a census killed without closing left them loaded for ever — 44
top-level census slices on 11-10, 255 empty unbound nts slices when the
count first read them.

With it: a run's slices bind to the unit their process runs in (a census's
aggregate, each worker to its aggregate), as a gate step's do, so a stopped
unit takes its slices with it. Only a slice active longer than the count's
own hour is stopped: a run on older code (a pin, the full check's verified
tree) still creates its slice unbound, and it is empty for a moment before
its first scope starts. A younger one is a note in the count, kept until a
later count can prove it old. Everything else the count reports stays
report-only.

## Records are evidence, never instructions (11-09)

The user asked whether `docs/records/` helps or harms an agent: 457 files and
143,000 lines, of which 58 records are linked from code, tests and pages, and
339 of the 363 numbered records are linked from nothing. Much of it describes
tools, workflows and designs that have changed since, and a search for a name
returned as many hits there as in the live tree (a search for `tsgo`: 49 files
in the records, 105 elsewhere).

Decided: the records stay as the evidence store; AGENTS.md says they are
history, read when something links them, with the page holding where the two
disagree; and a repository `.ignore` keeps search tools out of them unless the
path is named. The 339 unlinked records stay where they are for now.

## Tasks are GitHub issues (11-09)

The user decided that tasks move from `docs/plan.md` into GitHub issues, with
the local board for chores, and that the plan shrinks to the priorities and
the order of the streams. The plan had grown to 764 lines holding tasks, their
state and their order together, which a coordinator had to reread and edit by
hand as work moved.

Decided with it:
- one issue per task, a sub-issue of its stream's parent issue;
- every issue made by `tooling/tasks/new.ts` against one spec: the labels in
  `.github/labels.json` (`task`, exactly one `area:`, exactly one `kind:`, at
  most one `state:`) and the card's sections;
- GitHub's default labels deleted, so its labels are the file's;
- a task's branch is `<N>` or `<N>-<slug>` (`tooling/tasks/branch.ts`), and the
  hourly count names it while issue N is open;
- no periodic check reads the open issues' content: the user ruled it out as
  too much.

131 issues were made from the plan on 11-09 (#467 to #597), after a check
against `main` that dropped two finished tasks and rewrote nine.

## A landing closes its issue, and a revert reopens it (11-09)

The user approved that a task's issue follows its change: the landing service
closes the issue when the task lands, and the full check reopens it, with a
comment, when it reverts the task's commit.

As built (#597):
- a change from issue N's branch that names the issue neither as closed (a
  GitHub closing keyword) nor as `Part of #N` lands with `Fixes #N` added to
  its last commit, ahead of its trailers; GitHub closes the issue when `main`
  reaches the commit;
- a slice that leaves its task open says `Part of #N`, so a task landed in
  several slices closes with its last;
- the full check reads the issues a culprit's message names and comments on
  each (the red steps, their logs, the culprit search and the revert), then
  reopens it; a culprit that names none, or an issue `gh` cannot reach,
  leaves a task line in the full check's status instead.

## Records and the count run beside the parts (11-09)

The user asked (#611) that the core keep running on every new `main` while a
records run records: on 11-09 the records run for be64f8805's 127 pending rows
began at 18:14 UTC and held the controller's cycle for over 70 minutes, while
main gained five commits no core run checked; and the count, which the cycle
ran only when nothing else was due, last ran ten hours before.

As built:
- background work runs in a systemd user unit of its own, named for its kind
  (`tooling/full-check/background.ts`): the controller writes the unit's name
  and its outcome's file into its state before the unit starts, and a
  controller that restarts finds it by that name, waiting while it runs,
  reading the outcome once it ends, and starting it once more, then giving
  it up as a task, when it ended without one; the nightly benchmarks are to
  use the same units (#604);
- a part's records run records in `nts-full-check-records-<part>`, in a
  records tree of that part's (`~/.cache/nts-full-check/records/<part>`, its
  cargo target its own), on that tree's own code at the run's commit, with the
  run's pin made before the next core run builds over it; the controller
  applies the delta on the newest main in the same tree once the unit ends,
  and stays the only writer of its state, of main and of the queue; a tree
  per part, so the core's records and the wide steps' never wait for each
  other;
- the count runs from its own hourly timer (`nts-full-check-count.timer`,
  `service.ts --count`), writes its own file, which the status's `count`
  reads in the same shape, and keeps the pin a records unit records with out
  of its sweep; it holds the controller's tree's lock shared while it reads
  that tree, and the controller moves the tree to `verified` only while
  nobody holds it.

## The nightly benchmarks run in a unit and land on the newest main (11-09)

The user asked (#604) that the nightly measurement survive a controller
restart and that its results land: on 11-08 and 11-09 the nightly attempts
kept nothing, a hang and then a restart of the controller, which ran nts-bench
as its own child for the two to three hours a run of 165 cases takes; and a
results commit built on `verified` was refused once main's `full.md` renderer
or results had moved, with nobody reading the answer.

As built:
- the run measures in `nts-full-check-bench` (background.ts), in a bench tree
  of its own at `verified`, on that tree's own code, so `with-lock.sh`, a
  shell script read as it runs, is never the controller's, whose tree moves
  to `verified` under a running unit; the session's memory is reserved first
  (`admit.ts --key bench-session`, at full-check priority, by the gate
  target's scheduling history, where earlier sessions' peaks are), then the
  measurement lock admits it;
- nts-bench is built by the gate's build step at `verified`, as before, and
  copied into the run's folder, since the next core run builds over the
  gate's target while it measures;
- a restarted controller adopts the unit by name; a unit gone without an
  outcome is started once more, then the night is a task; an eight-hour hang
  guard stops a unit that never finishes, which is then not measured;
- the run's record is published on the newest main by main's own
  `run-record.ts publish`, in the bench tree, and that results-only commit is
  followed by the loop that follows records (`followLanding`): published
  again after a refusal, a held one at once, three attempts in all, then a
  task; one night's run is in flight at a time, and a nightly slot that comes
  while a run measures waits for it.

## One memory ledger for the machine (11-09)

The user asked for one memory admission pool for the machine ("fix it", #590),
after the full check's core was held three times on 11-09 by a nested
oracle preparation that waited for host memory its own gate run was using.

As built:
- `tooling/gate/memory-ledger.ts` keeps one queue for every heavy job: the
  landing check, then agents' work, then the full check, first come first
  served within a priority. A request is admitted when the memory free beside
  what admitted jobs may still take covers it, with 2 GiB kept for the system.
- A gate run holds one reservation, measured by its own cgroup, that grows in
  1 GiB blocks as its steps and tokens need it and shrinks as they end; a run
  outranked by a waiting request of higher priority starts nothing new and
  gives back what it does not use, so the request waits only for running work.
- Tools inside a step run inside its reservation; standalone, a job reserves
  once (`reserveJob`), and `node tooling/gate/admit.ts --bytes <N> -- <command>`
  runs any command through the ledger. The 12/14 GB host waits are gone.
- Each step's memory peak is recorded, for sizing the reservations from
  measurement rather than the step table's declared numbers.

## Reservations are measured peaks (11-09)

The coordinator decided, on #590, that what a step or job reserves in the
memory ledger comes from what it was measured to hold, not from numbers the
step table declared: in the core run at be64f8805 most steps held a small
part of their row (jvm 0.2 GiB of 8) and some held more than it (tooling 5.3
GiB of 0.5).

As built:
- the gate's scheduling history (`<target>/gate-costs/steps.json`, version
  3) keeps, beside each step's CPU seconds, the charged peaks of its last
  five runs per unit (the step, or one token of an elastic step), and the
  peaks of jobs that reserve outside a step (`reserveJob`, `admit.ts --key`)
  per worker; every canonical gate run and every job writes it, and it is per
  target, so a landing tree learns its own builds;
- a unit reserves 1.25 times the largest kept peak, at least 128 MiB; a key
  never measured in its history reserves the largest of its kind there, and
  with none its share of the machine (MemTotal times its width over the
  slots);
- the runner samples each step's slice every 250 ms on the ledger's basis;
  a step that held more than it was counted for is `over` in its summary row
  and in the ledger's status, which also names the keys sized unmeasured;
- a step's census aggregate runs under twice its reservation, never below its
  share or one census worker's own cap, so a case replayed alone meets only
  its own limit in a fresh tree as in a warm one; a cap that grows with its
  grant while the step runs is #609;
- the step table's `mem`, the hand calibration (memory-calibration.ts and
  results/gate-memory-calibration.json) and its warning are gone;
- the nightly benchmark reserves its session at the full check's priority
  before the measurement lock admits it, so a wait in the ledger never holds
  the lock.

## Reservations yield to a request that outranks them (11-09)

The coordinator decided, on #615, that a reservation of lower priority yields
to a waiting request that outranks it whatever code holds it, and that a
landing's build hands its reservation to its gate run. In the landing of
#590's slice 3a on 11-09 the build waited 394 s behind agents' fixed
`admit.ts --bytes 12G` jobs, which only gate runs' code had made yield, and
the gate run's growth 413 s behind one admitted in the four seconds between
the build's reservation ending and the run's first request.

As built:
- the decision on a request counts each admitted reservation of lower
  priority as its use and a margin (what a measured unit reserves for that
  use, never more than it reserved), not all it has not used; nothing is
  rewritten or stopped, and its whole promise counts again once nothing
  outranks it. The ledger stays accounting only: such a job can grow back to
  its whole reservation after the request was admitted on the smaller
  figure, which a kernel cap equal to its grant bounds (#609);
- a request can take over a reservation whose measure counts its memory
  (`replaces`): the decision that admits it ends that one under the ledger's
  lock. The landing check reserves its build's memory in its own process and
  hands it to its gate run (NTS_MEMORY_HANDOVER), which takes it over with its
  first request and hands it to nothing it starts;
- the ledger's status counts as the decision on the queue's head does.

## The full check writes the test262 records (11-09)

test262's records were written at 7e18d0845b23 (the built-ins slice at
35be2d8d04f5) and had fallen 173 compiler or runtime commits behind (#599).
Their population is the cases that already ran, so nothing but a full run by
hand found a new pass, and the floors in tooling/gate/all.sh were raised by
hand. The coordinator approved the design with three conditions. As built:
- census steps (test262-census-c, -llvm and -jvm, in the wide part) run each
  directory whole against its record and list each case that runs now (a
  pending line naming the record: pass, or fail with what it threw) and each
  recorded fail that passes (an improved line); a regressed, changed or
  missing recorded case still fails them;
- record-pending.ts's test262 kind records after the wide part, and its
  pending cases are the ones the census listed; the writer measures exactly
  those cases three more times from scratch on the run's pin, writes a row
  only where every repeat agrees, and writes nothing from a degraded machine;
- a new fail row is pending and recorded, never silently: the full check
  names every one in a task line, by record and directory, with the full list
  beside the run (test262-new-fails.tsv), because a case gone from refused to
  failing may be a soundness loss;
- the floors left all.sh because every record was at least as strong at
  8ff9de50edee: language 6,982 passes against a floor of 6,935, built-ins 887
  against 824, annexB 9, staging 53 and harness 17 against floors of the same;
  accepted negatives 1,315 against a ceiling of 1,353, and 185, 1, 3 and 0
  against ceilings of the same. No test262 floor had been lowered for a pinned
  gap: 11-08's baselines were the definitions, zlib and the profile;
- placed by measured cost, on a pin of bcfa40808012: the five directories run
  whole cost 2,827 CPU s on C (8 min 55 s at 8 workers), 2,482 on LLVM and
  1,985 on the JVM (about 9.5 and 8 minutes at 8 slots), so the three run in
  the wide part. On main they listed 34, 35 and 34 cases that pass now and 2,
  6 and 2 that fail now, and nothing regressed, changed or went missing.

## A reservation made inside another job's draws on it first (11-10)

The coordinator decided, on #621, that a request made from inside another
job's reservation draws on that one's unused part first and asks the ledger
only for the rest. #615's yield had ended the deadlock across priorities, but
at one priority the same shape still waited for ever: an agent's admit.ts
holder whose gate run (run.mjs holds a reservation of its own) needed more
than the room left beside the holder, while the holder ended only when its
run did.

As built:
- a request draws on the reservation it names (`drawsOn`: a gate run names
  the one it was started inside, which may be its own process's, as when
  admit.ts became its shell), else on its nearest ancestor process's, as when
  a launcher's canonical environment dropped the name (inner.ts, check.ts
  --here); one the other covers whole asks the queue nothing and waits behind
  nobody;
- while it holds what it drew, that is lent: the other promises that much
  less, and its measure leaves out what the drawing reservation measures
  itself; a growth draws as its reservation did, and a shrink gives back the
  drawer's own part first;
- what a gate run's own process reserves before its steps (the oracle
  dependency capture) runs inside the reservation the run was started inside;
- a takeover (`replaces`) never draws on what it takes over;
- the ledger's status shows each drawing reservation beneath the one it draws
  on, with its share of it.

## A step's grant is its slice's limit, and grows while it runs (11-10)

The coordinator decided, on #609, that each gate step's slice is held to the
memory the ledger granted it, with the grant grown while the step runs, so the
ledger promises only what the kernel enforces. Step slices had no limit of
their own: only a census aggregate was capped, at twice its reservation, so
several steps growing past their reservations together could squeeze work
already admitted, and an outranked run could grow back past what a landing
had been admitted beside (#615's caveat).

As built:
- a running step's grant -- a fixed step its reservation, an elastic step one
  token's share per token it holds, each with what it grew by -- is its
  slice's MemoryHigh, where the kernel throttles and reclaims and nothing
  dies (an elastic step holding no token is allowed one token's share for
  its idle workers, uncounted); MemoryMax is a hard bound above it, a block or a quarter of
  the grant, with no swap, for a runaway; the run counts each step at its
  grant, and a throttled burst briefly past it is bounded by that margin;
- every 250 ms the runner grows a step whose charge nears its grant, or
  passed it, by what it is over by and a quarter of its grant, at least 64
  MiB, from the reservation's slack or a growth of it, and both limits rise
  together; the
  charge leaves out page cache, so the kernel reclaiming a step's cache at its
  grant never grows it;
- a step killed at its own hard bound, one stopped holding more than the
  ledger could ever give, and one still throttled for a growth not given by
  its bound are memory pressure (held, retried), never FAIL;
- a census inside a step has no aggregate cap of its own: it verifies the
  step slice's, and a case killed there is pressure, requeued;
- a gate run's reservation is capped, and the ledger promises a capped one
  all it has not used instead of #615's use and a margin; jobs that are not
  capped keep that yield (#627 caps them);
- only a waiting request that could fit were every admitted job to end makes
  a job yield.

## Memory limits guard against runaways only (11-10)

The user decided, on #635, to keep the memory ledger (admission, priorities,
measured-peak reservations, the yield, nested draws) and the per-case caps
that define memory-cap verdicts, and to stop holding steps and jobs to their
grants with kernel limits. #627's probe found that anonymous memory past
MemoryHigh with no swap does not slow but stops (94% stalled on memory,
stuck for five minutes), so a stalled process's wall clock runs on and can
fabricate a timeout; and the journal showed no machine-wide OOM kill on 11-09
or 11-10, most of it under an accounting-only ledger. #627 (capped jobs) was
closed as superseded.

As built:
- a step's slice has MemoryMax alone, at twice what the step was measured to
  hold (its grant over the reservation's 1.25), never below its grant and a
  block or a quarter of it more, and never past what the ledger could give
  the run; no MemoryHigh, swap 0;
- the runner still grows a step's grant from its sampled charge, for the
  ledger's accounting, and the bound follows the grant; nothing waits for a
  growth;
- a step killed at its bound is memory pressure, held as an INSTRUMENT;
- gate runs' reservations are no longer capped: #615's use-and-margin yield
  holds for every job again, and #609's rule that only a waiter that could
  fit makes a job yield stays;
- the OOM score adjustment ranks work by priority: the landing check's unit
  100 (a user unit asking 0 is given the user manager's own 100), agents'
  work 300 (admit.ts and agent-priority gate runs raise themselves, since an
  agent's shell sits at 0), the full check 500.

## The compiler is made fast, not cached (11-10)

The user decided that the compiler's speed comes from the compiler itself,
and that caching its work is the last resort. The compiler already kept none
of its own work between runs: the frontend's semantic snapshot cache had been
deleted after it kept a missing sibling module missing once the file
appeared.

As recorded:
- no cache of the compiler's own work (snapshots, HIR, results) between runs;
  memoization inside one compile stays, since it is work done once;
- caches of another tool's work stay, each keyed on every byte the tool
  reads: `build.cache`'s clang objects, and the compiled runtime objects the
  differential checks and the test262 census reuse (in one `nts check`,
  clang took 2.03 s of 2.06);
- the full check's planned result caches, and the weekly run with them off,
  are dropped: it never reuses a verdict;
- open question L22 no longer plans a validated cache.

## Streams, groups and tasks (11-10)

The user approved the whole-project issue organization and its maintenance:

- The plan's streams are `kind:parent` issues. Each foundation or coherent
  theme is a `kind:group` under its stream, with its governing design and
  acceptance rows or executable contract tests. One independently landable
  change is a task under a group, for one agent, small enough to land within
  a day.
- `task` marks a ready leaf only. Unscoped and held or parked work stays
  open without it; groups are never assigned to agents. Labels retain one
  area, one kind and at most one state. A landed task closes itself and
  leaves an unfinished group open.
- Close wanted work only when it is on main, its remaining scope is retained
  in a duplicate's destination, or an adopted decision supersedes it. Name
  the evidence. Age is never a reason to close it.
- The creation tool checks the shared cards and actual parent roles in both
  its CLI and batch forms. The read-only hierarchy audit runs at coordinator
  checkpoints, never as a timer or a network dependency of the compiler's
  gate. This keeps the no-periodic-issue-audit decision; the machine count's
  existing minimum open-number lookup is unchanged.
- Benchmark row lists are owned by their design pages and shared by group
  selection and reporting. A new row is planned until its instrument exists;
  no results or oracle counts are invented before landing.

This replaces the direct stream-to-task hierarchy in the 11-09 task decision.
Priorities, native-first ordering, phase holds and the measuring decision are
unchanged: instruction counts decide regressions, and wall time counts only
past max(3%, twice the spread).

## Step budgets exclude idle admission waits (11-10)

The wide test262 census used most of its stated hour waiting for memory or
higher-priority work, and its wall timer stopped it before its records were
checked. An elastic step now spends its execution budget while a case holds
a token or its script works. With no active case, only a known gate-owned
memory, priority, slot or frontend wait suspends that budget. Token
transitions account for short cases between polls; a script without a
request and an eligible but unanswered request still spend the budget.

Every case supervisor retains its own clocks. Fixed steps retain their wall
bounds, and a landing's ceiling independently bounds wall time including
waits. Step summaries and logs separate execution and admission waits; the
census streams progress and reports its worker count and directory time.

## Worker supervisors outside case pressure (11-11)

A retained accounting root holds sibling supervisor and worker subtrees. Each
subtree has the step's dynamic runaway bound. The worker subtree's cap excludes
the supervisor, which survives to record the kernel's result. Each case scope
sets OOMPolicy=kill and verifies memory.oom.group=1 before executing work, so a
native command and its child processes form one OOM victim group.

Census pools, oracle preparation and execution, and compiler case workers share
MemoryRun's scope entry. Plain active commands and instruction counters use the
same resource boundary. Resource setup surrounds perf, preserving counts from
the measured command's exec. Activity observation lives in a separate leaf
module, so prebounded compiler invocations can reuse it without another scope.
Tooling-test workers enter the retained worker subtree while their collector
remains outside its cap. The accounting root still owns memory sampling,
priority, dynamic grant updates, drain proof and cancellation.

The old shared cap killed a pressure worker and then its supervisor before the
victim's anonymous pages had drained. A higher victim score cannot protect a
supervisor that remains in that OOM domain. The kernel hierarchy now excludes it.

## Full-check wall backstop (11-11)

The full check's measured command has a controller-owned wall ceiling, including
when it runs a historical runner. It is three times the last canonical green
run's measured wall with a fifteen-minute floor. Where that evidence is absent,
the longest requested step's measured wall supplies the baseline. The command
and its detached tooling units share an owned slice. Expiry stops that slice and
writes a named hold that overrides any premature summary. Known admission waits
continue to leave a tokened step's execution allowance intact.

A priority recheck reached the scheduler before oracle setup completed, released
the run's reservation against its empty startup queue, and allowed setup to
resume into workers whose tokens could no longer obtain memory. Scheduling now
starts after setup and token initialization. Loss of a live run's reservation
stops and names its unfinished work.


## Tests own their view of the host (11-11)

The resource contract lives in [workflow](../../workflow.md#the-machine) and
AGENTS.md. #695 introduces one complete HostObservations capability for each
fixture, propagated through gateEnvironment to dependencies, child processes
and peak samplers. It supplies disk space and inodes, memory, paging, resident
charge, machine width, load and a monotonic clock. Missing observations fail by
name instead of selecting the live host. Production uses the live adapter;
pure decisions receive observations, while kernel wiring controls explicitly
select live sampling and wait on readiness in their own units.

The priority-admission control's synthetic memory did not cover oracle startup's
real disk admission. It waited below the disk floor before reaching its fake
execution clock. The inventory and landing-run evidence are attached to #694;
#695 is the resource capability slice of that group.

#696 makes command liveness a pure state machine over output, CPU counters,
busy/sleep state and monotonic time. active-process.ts retains process-group
and pipe ownership behind one complete observation capability; fixture holes
never select a live reader. Group birth identity remains a kernel safety
check. The integrity control that failed under load now replays observations;
real children prove only sampling and exit wiring behind named barriers.
The [supervision inventory](../tooling-host-tests-696.tsv) maps all 127 rows
to supplied decisions, readiness controls or existing broad wiring guards.
The benchmark session's former 500 ms race also receives a supplied budget
event after child readiness; its real unit stop and retained prefix remain
observed.

#697 owns test children's environments through an allowlist. HOME, XDG,
temporary and Git state belong to each TestContext and are reused by its
children. Node, JDK and rustup directories are resolved ahead of shims that
consult HOME: the asdf Java shim exited 126 under a private HOME, while the
declared JDK binary succeeded. Run, oracle and resource handoffs are named,
and independent resource fixtures revoke reservations in both the environment
and its canonical context.

Isolation does not imply cold caches. An early per-child environment produced
42 private native archive caches and a 473 s, 2,469 CPU-s tooling step, against
#695's 234 s and 1,865 CPU-s. Content-addressed caches are declared by name,
separately from private mutable state, so native dependencies, pinned Node inputs, C objects, case
roots and JVM CDS retain their shared inputs. #702 separately owns making the
native archive's identity and bytes independent of extraction paths.

#697 also makes fixture cache lookup strict: a missing declared cache fails by
name before a production account-home resolver can run. The fixture marker
travels with the cache bundle; nested fixtures inherit only its declared
entries. Node compile cache resolution is lazy, so importing an owner cannot
read the account's cache behind a fixture's private HOME.

### Test host ownership is checked across dependencies (11-11)

The test-host gate step audits tooling source, generated children, shell
launches and Rust host-fixture constructors. Machine reads belong to named
adapter modules. Existing reads outside them are recorded by module and kind
and may only decrease; fixture environment copying is always forbidden. Test
workers own complete resource observations. Their setup sends poisoned launcher
inputs through the environment allowlist before installing resource/cache grants;
mutable child state remains private to each fixture. The source inventory is
in `docs/records/tooling-host-tests-698.tsv`.

## Landing verdict reuse (11-11)

The user decided that the full check's core takes the landing service's
green step verdicts for the exact commit it checked under the same canonical
environment contract, then executes the remaining obligations. A commit
without matching evidence receives the complete core. This supersedes the
earlier prohibition on result reuse. The governing contract is in
[workflow](../../workflow.md#after-landing-the-full-check).

The receipt preserves the checked tip, actual outcomes and coverage,
environment identity, producing profile, binary identities and record notices
before main advances. Combined core results retain provenance and distinguish
executed CPU from the cost of imported outcomes. The wide part still executes
its plan on verified, and culprit search consumes the combined observations
for each actual commit. Failing-step confirmations execute independently.

The coordinator accepted the existing `nts-dev` workspace test verdict for the
core's development-profile test obligation because both retain overflow checks
and debug assertions. This equivalence expires when every test route uses one
named profile. Release artifacts remain tied to the measured commit.

Comparing the live services' environment reports found launcher-dependent PATH
entries and ordering. The coordinator directed #701 to construct the canonical
PATH from the shared toolchain-directory resolver and fixed system directories.
The receipt contract keeps strict PATH equality. Explicit fixture tool inputs
remain owned by their fixture's source.

## One strict project for all tooling (11-12)

The tooling gate checks one project containing every tooling `.ts` and `.mjs`
module, with strict flags, `allowJs` and `checkJs`. It validates both flags and
file coverage. The root fixture base's inherited default glob had nominally
covered tooling without any gate route checking that project. The base now
excludes its own tooling subtree; parser controls also prove child fixtures
keep discovering their sources. A tool-written per-module diagnostic record
may only fall, so cleanup can proceed by directory while every new module is
checked at once. Diagnostics in imported compiler and runtime sources remain
with their own projects. Governs [the machine](../../workflow.md#the-machine);
implemented by #711 under #710.

## Admitted work keeps its rank and place (11-12)

The nested reservation replay found two stalls: a full-check borrower yielded
at its own rank while its agent ancestor's unused promise blocked the outside
agent, and same-rank growth waited behind a later new job that could not fit.
The latter was already netted correctly against ancestor bytes; the earlier
claim of missing netting was wrong. Top-level growth also took a new ticket,
and empty queues let multiple admitted jobs receive the same sequence.

An admitted job now grows at its admission place before later arrivals of
**equal rank**, and a borrower follows its live admitted ancestor chain for
both rank and order. Higher-rank landings still preempt admitted agent jobs;
only those jobs' own lifetimes delay later equal-rank work. Fresh independent
requests retain FIFO. One owner feeds admission, yield, status and handoffs.
The ledger allocates unique order across live admitted and waiting entries.
The coordinator chose finishing admitted work over surrendering its forecast
mid-run to begin a later job. Governs [the machine](../../workflow.md#the-machine);
implemented by #718, with both captured configurations and the top-level growth
control replayed through fixture-owned observations.

## Wide runs follow verified during idle time (11-12)

The user replaced fixed daytime wide slots with a trigger on verified
advancement, while retaining the nightly run before benchmarks (#716).
The coordinator chose a four-hour minimum between actual wide starts and
an idle start condition: no queued/running landing and no live
higher-priority memory request. A proposed two-hour gap allowed roughly
three times the observed daily CPU cost, so it was rejected. The nightly
attempt can cross the gap and repeat an unchanged commit. Its idle wait
ends two hours after the nightly slot; it then enters ordinary full-check
admission, preserving the ledger's priorities. Daytime starts retain the
idle condition. Eligible changes coalesce; a blocked opportunity does not
consume a start. Background records and benchmark units keep their existing
lifecycle. The governing contract is in
[workflow](../../workflow.md#after-landing-the-full-check).

## Step CPU is versioned cgroup accounting (11-12)

A same-run #720 control spent at least half a CPU second in a descendant, then
killed it without reaping. GNU time counted 0.10 CPU-s; the retained step cgroup
counted 0.660816 CPU-s. The earlier #711 typecheck also reported only 0.17 CPU-s
through rusage while its standalone unit counted 3.754 CPU-s in a separate run.

Final step CPU comes from cpu.stat after the cgroup is empty and before it is
removed, through the complete HostObservations capability. Fixtures supply
counters; kernel wiring controls select live CPU explicitly. Missing counters
fail the instrument, without a fallback. cgroup-v2-scope-v1 is authoritative;
wait4-rusage-v1 remains an explicitly versioned comparison. Version 4 scheduling
history keeps memory peaks and drops legacy CPU; baseline and landing-cost
readers accept CPU only from the matching measure. Receipts preserve their
basis, imported work has zero executed CPU in both comparisons, and combined
summaries partition mixed-basis totals. Separate build preparation retains its
named rusage basis. Governs [the machine](../../workflow.md#the-machine).

## Declared readers place gate inputs (11-12)

The #722 fixture's `${configDir}/tooling/**/*` string discharged an unknown
tool's full-gate obligation. #723 separates placement from inferred reach:
canonical step inputs, collected tests, parsed imports and named module-relative
URL assets place files; quoted-text inference can only add checks. Dot-only
URL positions are anchors. Directory assets place tracked members and the
census reports each reader and breadth. Traced areas with no gate runner have
settled rules naming their standalone readers. Untraced paths keep the full
fallback, held by a tool-written inventory that can only fall.
Canonical step directories declare data membership without parsing corpus
programs as host modules. Parsed references and indexes live for one selector
invocation only; a new run reads fresh source and configuration bytes.

The whole-tree investigation found that a fixture's runtime wildcard and the
migration destination table had been claiming unrelated trees. Removing all
module-text inference would also remove real reader edges, so that conversion
is separate work (#728). #723 retains its additive reach. A new exact reader
may retire an old fallback; shared selector, toolchain and supervision policy
keeps full reach explicitly. Governs
[landing selection](../../workflow.md#landing-the-landing-check).

## Bounded entry precedes execution inactivity (11-12)

The benchmark build tests installed a real 200 ms inactivity window around
systemd startup. A controlled 600 ms launcher delay reproduced the pre-entry
failure three times on unchanged main, although entry writes readiness before
exec. The generic failure then discarded the supervisor's reason.

CommandLiveness now consumes bounded readiness as an observation. Its startup
phase has a separate wedged-launcher bound, and execution inactivity starts
only at entry. Startup exhaustion is tooling-setup, NOT MEASURED, and a failed
launcher retains its actual diagnostic. Both plain bounded commands and
standalone compiler scopes use the same phases. Build decision fixtures replay
fixed counters and clocks through the shared model. Kernel wiring controls
explicitly select live observations and release a launcher barrier after it
has outlasted its execution idle window. Governs [the machine](../../workflow.md#the-machine).

## Sampler services stop by message (11-12)

#735 reduced a Node 26.13.0 Worker termination abort to builtins only: 16/16
processes aborted with an async dependency, while the synchronous control
had zero aborts. The sampler now starts and stops by message, while the parent
records its peak and releases memory synchronously. A separate closed promise
certifies reply and exit, including natural reservation completion. Scoped
owners await it before tearing down reporter-owned state. Termination is only
a named bounded fallback. A
source rule rejects top-level await in Worker entry closures. Governs
[the machine](../../workflow.md#the-machine); the
[reduction](worker-termination-2026-11-12.md) is retained outside sweeps.


## CLI memory peaks survive command-unit shutdown (11-12)

The detached CLI watcher samples outside the command service under the run's
tooling slice. At owner exit it moves its own PID to a fresh collected scope,
whose one-minute RuntimeMaxUSec bounds only the history flush. A sampling
scope that cannot start refuses before command execution; every history write
failure is named. See [the reproduction](exit-peak-2026-11-12.md) and
[the contract](../../workflow.md#decisions).

## Child records publish atomically (11-12)

A generated producer uses `durableRecord`, rather than exposing a file while
its bytes are still being written. The test-host audit parses source at script
and eval sinks and at explicitly branded source factories. Its one sealed
oracle exception is verified as a unique temporary followed by rename. A record
pipe was rejected because an inheriting grandchild can hold it open after the
subject exits. See [the contract](../../workflow.md#the-machine).
## Infrastructure probes have one owner (11-12)

Short spawnSync questions to git, systemctl and tool versions use one
synchronous owner and a five-minute wedged-tool guard. Timeout, signal or
launch errors name their purpose and fail the instrument before a fallback or
case classification. Fixtures inject runner results. A shared Worker bridge
was rejected as unnecessary machinery for these synchronous questions; their
existing APIs and product-specific case bounds remain intact. See
[the contract](../../workflow.md#the-machine).
## Pooled cases own memory admission (11-12)

The benches A* LLVM compile and dex flight-planner emit-jvm were killed by
forecast-derived step worker limits below their own case caps. Both were
reported as system pressure, although the kernel named an ancestor cgroup.

One runner-owned case lease now uses stable step, backend and source-path
history. Known cases ask for their measured peaks; unknown cases are charged
live use and the ledger margin. The token pool admits their sum inside the
run reservation and requests growth for a case larger than the initial grant.
A separate worker-boundary registration raises the enclosing worker subtree
before execution without enlarging any real enclosing case cap. The lease
keeps its token through final peak capture and worker drain. Local ancestor
OOM counters identify the firing cgroup and both limits. JavaScript pools,
resident feeds and shell pools share this owner. Governs
[the machine](../../workflow.md#the-machine).

## Unknown reach is separate from full policy (11-12)

The input inventory had combined unplaced fallback paths with explicit full
policies. Moving the shared token scheduler from JavaScript to TypeScript
therefore failed the path-set ratchet even though its reviewed full policy
moved with it and its declared readers remained present.

The census now lists the two populations separately. Only unplaced fallback
paths are ratcheted, and replacing one with another still fails. Full-by-policy
paths retain each governing rule name; the rules in owed.mjs govern their
reach, and editing that selector owes the full gate. The tool-owned writer
migrates the mixed record to the split format. This refines
[declared reader placement](#declared-readers-place-gate-inputs-11-12) and governs
[landing selection](../../workflow.md#landing-the-landing-check).

## Future state versions are read-only (11-12)

#725 follows a mixed-version scheduling-history replay: a v4 writer retained
memory peaks, then a stale v3 publication reset the file it could not read.
Every versioned shared state owner now recognizes future headers before schema
validation and rechecks under its publication/deletion lock. Histories decline
to record, operational state refuses, and future receipts run the requested
checks. Synchronous ledger cleanup leaves a named warning and an entry for
dead-owner reclamation when its lock cannot be acquired. See
[the inventory](../future-state-2026-11-12.tsv) and
[the replay](future-state-2026-11-12.md). Governs
[the machine](../../workflow.md#the-machine).
## Fixture tooling follows declared closures (11-12)

#743 replaces fixture dependency lists and one-level import discovery with
`copyModuleClosure`, then applies private mutations. The source audit follows
raw copy/write inputs through parsed bindings, including shared helpers.
Whole-namespace mirrors are exempt only at their discovered namespace; standalone
entry exceptions expire when an import or asset is added. Closure staging exposed
undeclared Node launch drivers, now declared at their readers for #728. The oracle
recipe owner remains byte-identical because it hashes its own source. A supplied
unsealed oracle context now refuses by name instead of silently changing holder
ownership. Governs [the workflow](../../workflow.md#decisions).

## Job keys keep their measurement basis (11-12)

#733 binds each memory-history key to a whole job or a worker before admission,
under its existing flock. Every sample retains its whole peak and measured
width. A caller changing the meaning of `--workers` refuses by name, and the
writer checks again while locked. `steps-v5.json` imports the old file only
before first publication: historical candidates can still write their old
namespace. Compatible step rows survive. Legacy job observations have no
recoverable basis or width, so the migration names how many it rejected and
each job measures one live-accounting run. Governs
## Imported tooling modules evaluate synchronously (11-12)

A guarded top-level await still makes every importer's graph asynchronous.
The no-await source rule therefore covers runtime imports as well as Worker
closures. Commands share `runAsCommand`, preserving their own handled
diagnostics and exit codes; asynchronous fixture setup belongs in test hooks.
Import-for-execution becomes an explicit exported function call. Type-only
imports are erased and do not make an execution graph asynchronous. Governs
[the machine](../../workflow.md#the-machine).
## One owner for Rust test builds (11-12)

Every Cargo test route now goes through `tooling/gate/test-profile.ts`, which
constructs the arguments and environment, validates the manifest and checks
Cargo's emitted artifact paths. The profile is incremental `nts-dev` with
`debug = 0`, overflow checks and debug assertions. Conflicting profile or
incremental settings refuse by name, and the source audit rejects direct test
builds outside the owner. The inner loop, frontend's native invariants,
workspace replay and doctests share it. The temporary dev/nts-dev equivalence
in landing receipts ends; producer and importing core name the same profile.

The frontend's bare Cargo call built a second debug artifact set, and the
workspace runner's incremental override made another variant of the same
profile. One invocation owner prevents both from returning. Existing obsolete
profile generations stay under the separately approved reclamation policy.
 
## Count bands are empirical per column (11-12)

The count header reads a tool-written results record, with retained samples
and provenance, instead of one source constant shared by all columns. The
recording owner derives each observed range from that column's own cohort.
The real wiring control requires counts and accepted checksums from every
column and tight native repeatability; it reports JIT spreads without refusing.
Supplied-count controls prove that native drift refuses and JIT tiering draws
do not. The initial cohort has twenty unchanged `fib` runs; its numbers live
in `results/benchmarks/count-bands.json`.

JIT tiering moved instruction counts with load and refused unrelated landings.
Increasing a finite band would leave the same probabilistic verdict in place.

## Active build disk promises (11-12)

The disk capacity owner counts only active Git leases and live build claims.
Its cold forecast is measured from the declared nts-dev and Clippy outputs;
partial allocations consume it, completed compatible owners release it, and
free checkouts promise nothing. Pool takes and build claims use the same lock;
temporary admission reads the same floor and outstanding promises. All Clippy
routes share target/clippy. [Contract](../../workflow.md#the-machine).
## Step handoffs retain the next demand (11-12)

The gate's give-back calculation retains the larger of its next known demand
and its active grants, withheld memory and slack. Higher-rank yield keeps its
existing rule. The ledger's admission order cannot protect growth that the
runner has not published yet: releasing memory first gave a later neighbour
a real window to enter at a step boundary.

The forced-handoff controls pause only a private staged runner. With the old
calculation the neighbour enters in that window; with the fixed calculation
it waits until the admitted run's next step completes. The higher-rank yield
control still passes. The original refusal was the ordering control in landing
run `61cb59a50b5c-1794494563299`; it was a handoff defect, not a verdict based
on elapsed time.


## Compiled cleanup follows observed ownership (11-12)

A landing unrelated to the compiled-call supervisor failed because a SIGKILLed
owned group did not disappear within three seconds on a loaded machine. The
supervisor now waits for observed group exit with a five-minute wedged-cleanup
backstop, whose instrument error names the group and remaining PID/state/start
identities. Its clock is part of the process probe, and inactivity, progress,
runaway and delayed-cleanup controls replay supplied observations. A real
owned-group control crosses the former bound on supplied time after a readiness
barrier; the C and JVM protocol controls retain generous hang guards. #744.


## Compiled cleanup is one attempt (11-12)

A close error can be followed by another close and then Drop. Re-entering the
wedged-cleanup wait at each call would multiply the declared backstop. The
compiled-child owner now retains the first cleanup success or named failure,
and later calls return it without another observation, signal or wait. A
supplied-state control checks both terminal outcomes. #744.

## Source inspectors share structural facts (11-12)

The test-host audit shares one structural index per module across its
inspectors, including lexical bindings, parents, calls and declared module
edges. Selected generated sources share their own index. Parser leases are
batched at sixteen modules or two MiB, with an oversized module inspected
alone and leases released immediately after use. Shell command facts retain
redirections without adding another policy.

Separate inspector walks had grown the audit's cost each time a rule joined
it. The fixed-tree inventory is unchanged, and locked instruction counts show
the shared index removes work. The higher bounded peak is accepted at its
measured size. [Measurement](../shared-source-facts-747.md). #747.

## Case retirement has an owned lifetime (11-12)

Worker close starts once and exposes a closed promise. The worker keeps its
scope until its final peak reaches the case broker; its parent stays until
every worker has drained. Token completion sends done and FIN after that
drain. Commands, resident pools, serial re-entry and shutdown await the same
boundary. A departed broker and the five-minute wedged-peer guard produce
named cleanup instrument failures, never product failures.

The runner's contended ledger cleanup waits asynchronously in flock while the
parent retains the lock's open file description. The free-lock path still
deletes immediately. This keeps the broker's event loop serving retirement
requests instead of waiting synchronously for the directory lock.

The old thirty-second synchronous retirement refused the full check's types
and example-refusals steps. The retained investigation and matched controls
are in [the retirement record](../case-retirement-752.md).
## A revert requires a fresh as-is main probe (11-12)

The full check bisected an older JVM-verifier failure after its host-infrastructure
handoff had been fixed forward. It could ask for a partial revert of the case
lease work even though newest main already had the fix. The search now probes
the failed steps on newest main with every culprit left in, records a green
as fixed forward, and bisects only steps still red. The deciding probe remains
valid across unrelated changes by the endpoint-union owed rules; changed inputs
allow two re-probes before a named hold. Unknown reach fails closed.

A flaky green that temporarily says fixed forward is accepted: the next core
catches it again, while a wrong revert removes working code. Fix attribution
names the deciding main commit instead of spending more suite runs finding the
first fixing commit. #754.

## Historical culprit observations belong to one search (11-12)

A changed-input main probe must not repeat an immutable historical bisection.
Within one search, retain observations per step and reuse the same red-step
set's result. Attribution stays per step: if c2 breaks A and c5 breaks B, a
main fix for A cannot turn c2 into B's culprit by filtering the union result.
A remaining step with no established culprit gets its own search, reusing
only established observations. No memo survives the search. #754.

## Contributor proof uses the prepared inner loop (11-12)

Contributors run `inner.ts --no-agree` for the Rust proof. It seals the oracle
environment, builds the compiler and sets NTS_BIN, installs the scratch runner,
and passes the touched crates plus all backends to the shared test invocation
owner with NTS_CHECKERS=1 and --no-fail-fast. The direct invocation owner does
not prepare runtime services, so its former documentation produced differential
test failures for missing setup. The dependency fixture also declares its
normal standalone oracle setup hook. Part of #753.

## Controller adoption precedes scheduling (11-12)

The follow-verified check could decline to move a locked controller tree and
then let the old controller start another run. Its later planned exit left
that run with a false held verdict. Pending adoption now stops scheduling
independently of the tree move: each cycle and core, wide or probe launch
checks it. The status names the verified target while the lock is busy.
In-flight work finishes, and independent records and benchmark units remain
adoptable. A restart request produces no held result. Fixes #755.
## Oracle records own their identity inputs (11-12)

A CLBG workload declaration changed the generated population while its older
budget record remained. The native reader correctly refused the stale key,
but the retained record hid the need for fresh recording. The fast records
check now classifies all row identity inputs, validates the cheap tree inputs,
and names native-plan gaps. A changed input deletes the stale fixture record
in the same change, making it pending. Reasons and formatting are not workload
constraints; measured body-only edits keep their count promise.

One incomplete benchmark also made finishBenchmarks return before publishing
its independently completed rows. Completed pending and accepted updates now
publish before the batch reports its remaining failure. The parent already
published audited deltas despite recorder errors; that behavior stays.
#592.

## Owner locks publish before they can be read (11-12)

The wx-then-write owner file let a contender read an empty file and remove a
live lock. Atomic link publication closes that window. A second barrier showed
that publication alone still allowed a stale dead-owner read to unlink a new
live owner. Reclamation now holds a short sibling flock, rereads, and removes
only the same still-dead identity. Normal holders retain the boot/PID/start
lifetime and hold no inherited descriptor. Malformed owners are named and
preserved for explicit recovery. The old valid format remains readable across
the landing service's restart. Unpublished candidates from dead PIDs are
collected under the same reclamation flock, including when the crash happened
before any public owner existed. A reused PID conservatively delays cleanup.
Fixes #762.
## Verifier setup belongs to the run (11-12)

The JVM verification step repeatedly compiled its driver through the Java
source launcher. It now compiles once in run-local storage and launches one
isolated JVM per project's emitted output. The driver source, javac identity
and compiled classes enter the artifact key. Full-population comparisons
retain identical verifier facts and decline summaries.

The zero reuse hits came from baselines containing an earlier pre-entry
DBUS/XDG failure. The shared store had kept those first observations forever,
even after verification completed. Only complete verifier facts now enter
it; the same validator discards invalid existing baselines under a repair
lock, leaving future formats untouched. Run logs retain infrastructure
failures. The controlled before, after and repeated runs, with their separate
CPU bases, are in the #759 proof summaries and comparison record. Fixes #759.

## Git observers never refresh another tree's index (11-12)

The pool's status path could run Git's optional index refresh while another
agent wrote that index. Git arguments now have one pure owner that disables
optional locks for observation and mutation alike; required mutation locks
remain enabled. A syntactic rule checks command positions and selected
generated sources, using the shared facts. Remaining sites have exact
source-keyed counts that only fall, so removing one cannot permit a new one.
The control forces a stale index with optional locks explicitly enabled,
proves a private before variant refreshes it, then checks unchanged bytes and
write statistics with the argv owner. Production owners are the first slice.
Part of #763.

## Oracle-preload leaves own one-file projects (11-12)

The pure Git argument owner moves to its own directory and project, as
command-entry did. An import from oracle-dependencies otherwise compiles the
whole gate project and reaches cross-directory roots outside its rootDir.
Shared leaves reached by an oracle preload each own a one-file tsconfig.
Part of #763.
## Fixtures own only declared data namespaces (11-12)

Reader declarations distinguish module-owned inputs from branded data
directories. A fixture grant substitutes only an already-declared directory
at its own destination, names its fixture owner, and records that owner with
the declaring readers in the staged manifest. Imports, entries and URL-declared
module inputs always retain production bytes. Without a grant the copier
stages every declared data member. This lets reader declarations grow without
either copying a real corpus into every small fixture or reviving dependency
lists. Shell/Python launches retain the parsed JavaScript continuation while
inferred edges remain unable to discharge an unknown path's full gate.
Part of #728.

## Pending growth follows current demand (11-13)

A supported local check had finished its running steps and needed one more
GiB, but its queued growth still asked for eleven GiB from when Rust was
running. The larger request could not fit, so the empty run waited for itself.
The runner computes the rounded, capacity-limited current gap before inspecting
the pending ticket, withdraws an excess, and schedules a replacement only after
the old promise settles. Useful partial grants remain queued. A grant racing
cancellation is retained once and its excess is returned through normal shrink.
The admitted ancestor's rank and order remain unchanged. The private before
replay fails on the observed stale state; the corrected runner completes without
any host-memory change or elapsed-time verdict. Fixes #769.
## Census phases explain scope CPU (11-12)

The TypeScript and test262 backend steps had no phase attribution, leaving
native analysis, emission, host compilation and execution indistinguishable.
They now report exclusive phases from one compiler recorder and each
worker's own CPU capability. External tool CPU is waited-child rusage.
The step's retained cgroup total remains authoritative; the signed
unattributed remainder exposes startup, dispatch, cleanup and missing
observations, and negative excess is visible rather than clamped away.
Summed worker wall overlaps and is not subtracted from step wall.
Missing telemetry never changes a program's verdict. Fixture CPU is supplied,
with fixed zero explicitly owned by ownMemory. #760.


## Records settle before new recording (11-13)

A records commit can land while a core or wide run is executing. #768 refreshes
that part's previous landing through the existing followLanding owner before
writeRecords checks whether its rows still wait. Landed and withdrawn answers
settle in the current cycle; a waiting answer still prevents duplicate work.
The cycle-entry and post-run checks share the same retry and settlement rules.

## Exact input bytes do not enter modules (11-13)

Part of #728. The reader-input owner adds fileInput for immutable files read as text or data. InputSnapshot keeps byte ownership separate from the set of entered modules, so a launcher audit reading a TypeScript source cannot execute its import graph in the selector. The copier still refuses replacement of those bytes under a private data grant. A later module edge upgrades either exact bytes or data-directory membership to real traversal, regardless of entry order. The language-neutral declaration rows carry the distinction for non-JavaScript readers too.


## Task lines stay open until answered (11-13)

#765 replaces the full check's last-fifty window with stable task identities
and explicit acknowledgements by issue or reason. Open tasks never expire;
answered rows remain for thirty days. The answer CLI uses the state file flock,
not the controller lifetime lock, and controller writes merge concurrent answers
only when their immutable task identity agrees. A monotonic retention boundary
prevents stale snapshots from restoring expired history. The controller imports
legacy state once into state-v2.json; older writers keep their original path,
and the answer command waits for the new controller's first publication.


## Published task sequences survive answered history (11-13)

Review of #765 found that retention time alone cannot distinguish a task retired
after an answer from a stale snapshot taken before that answer. The preceding
entry's boundary was therefore insufficient on its own. Each report now has a
validated publication sequence; the high-water remains after rows expire. A
missing old sequence stays retired, while a new unpublished report survives.
State publication also restores any omitted current reports before applying
the answered-only retention rule. A pre-answer/answer/expiry/stale-publication
replay covers the defect, alongside a new unpublished report and sequence checks.
## Sampler failures still drain reservations (11-13)

A scoped job's terminal boundary waits for both its sampler and the locked
ledger deletion even when the sampler fails. The release barrier observes the
ledger's closure after release has assigned it. Named failures remain visible;
multiple failures retain both causes. Fixtures await and consume expected
terminal failures before removing their reports or private observations.

A landing of #765 passed the missing-observation control's assertions and then
failed on its sampler rejection after teardown. That fixture omitted `closed`,
and the sampled job's rejection path also skipped pending ledger cleanup.
The private-lock control waits for the real sampler's named error, retains the
lock through release, and proves the terminal boundary cannot bypass it. #772.
## Compiled entry projects are declared (11-13)

Part of #728. projectInput carries one compiled-entry descriptor to the runtime copier and the parsed selector. The existing project-discovery and pinned-parser implementation moves into one shared owner; owningProject is removed. Actual config reads remain leaf bytes and declared roots enter modules, including when ordinary, data or byte ownership reached the entry first. The preload fixture declares the typed runtime entry it compiles, so its project context is selected and staged by the same snapshot. Generic adjacent tsconfig strings remain distinct from actual discovery.


## Reader contexts replace module-text inference (11-13)

Part of #728. Module imports, literal relative import(), declared URL assets and
reader descriptors own the module input graph; quoted paths and printed commands
in module text no longer create dependencies. Shell/Python launch adapters keep
their parsed continuation into JavaScript without placing unknown paths.

fixtureInput carries the actual copier grants into that graph. Grants are
validated against each child's own declared data directories, and traversal
keeps namespace contexts separate so production reach is never suppressed by a
fixture-first walk. Module-owned bytes remain immutable. A records fixture can
therefore run a production validator against its private observations without
making every production observation a tooling input.

moduleMembers supplies one literal recursive basename to runtime discovery,
tracked module snapshots and added/deleted path matching. Hidden and installed
dependency paths stay excluded. Its explicit data role preserves metadata/data
populations while selected modules retain ownership. projectConfig selects a
compiler command's exact config through the existing pinned parser; projectInput
continues to discover a compiled entry's project through OracleFilesystem.
The config audit keeps its metadata populations and declares its workspace
solution build, rather than spending uncertain coverage to remove the scanner.

## Pinned generator inputs are offline (11-13)

Finishes #728's remaining URL-host generator freshness obligation. Generated
provenance no longer makes the consuming backend suites execute a generator.
The declared unicode-freshness step instead checks the transcription itself.

One tooling/inputs catalog owns its source URL, hash and Unicode version.
Acquisition is explicit and reuses the existing lock and durable publication
owners; cache consumption verifies the actual payload every time and cannot
fetch. A fixture receives a named cache capability, never a private-HOME lookup.
Future cache headers refuse before their payload is interpreted. The existing
data-dir route keeps the same hash and source-version validation.

The previous and current generators were compared on the same pinned source;
the byte identity, selection census, failure controls and proof are retained
with the reader-input records.
## One command owner drains process resources (11-13)

#758 replaces import-order-dependent signal handlers with the command entry's
single lifetime. Resources register named closers, cancellation stops acquisition
before destruction, and one terminal drain awaits final replies and reporter
completion. A single wedge guard bounds cleanup. Signals keep their conventional
statuses; original errors and named cleanup failures remain visible. Unsettled
commands still drain resources and retain Node's exit 13 at actual exit.

The gate runner now publishes its summary and releases its tree lock after all
physical cleanup: an injected late broker or ledger failure previously left a
green summary beside exit 2. Its retained control now requires a non-green
scope_cleanup result and an empty ledger. A private startup barrier also proves
Chromium cancellation after profile acquisition removes the profile without
launching a child. The source audit borrows the shared lexical facts and rejects
signal listeners, aliases and unknown event names outside the entry owner.

## Test scheduling is supplied (11-13)

#756 moves timer expiry and cancellation in the Java networking controls to
captured tasks supplied through the existing scheduler interface. The default
scheduler remains owned; an injected scheduler is borrowed. The real TLS cases
wait for connections and completion under a wedged-fixture guard, rather than
requiring a handshake to beat a short deadline. Bounded-entry wiring likewise
keeps readiness and observed exit separate from its supplied inactivity policy.
The native addon control validates ownership before it acquires workers, and
distinguishes a guard/KILL result from a native crash.
## Prepared test invocations verify a leaf seal (11-13)

#753's invocation preflight checks the complete existing run seal and the
compiler path before Cargo or disk admission. The verifier moves unchanged
into differential/oracle-seal/main.ts, with its own one-file project so oracle
preloads and Rust test selection never inherit the launchers. Canonical
environment classification remains at its boundary; both callers share the
same verifier. The exact contributor command remains printed as runnable text.

The runtime recipe includes the leaf. This intentionally changes budget
freshness, while oracle count population identity is unchanged.

## Oracle publication owns its emitted module closure (11-13)

#753's verifier extraction exposed two fixed-three runtime publishers: the
result reader missed the nested seal, and ordinary children still relied on
Node stripping it. Both now use a producer-only closure compiler over stripped
ESM imports and re-exports. The result writer is separate from its SDK-free
reader. Canonical relative module maps remain bound to the existing root or
snapshot authentication, with checked loaded bytes and fixed required entries.
Typed bootstrap source is erased before encoding the pinned startup argument.
The source inventories authenticate the publisher and compiler in JavaScript
and Rust. A publication owns fresh traversal state, a bounded module map and
one parser lease at a time.

## Test reports precede synchronous work (11-13)

#773 reduced a file guard naming a completed async test while later synchronous
work was running. Node's child reporter serializes test events asynchronously;
that work can remain queued when the next body blocks the worker. A real TCP
release control reproduces the stale report without a short scheduling window.

The existing shared test bootstrap now yields before every case through a
captured scheduler. Fixture timer mocks do not own that transport turn. The
turn offers queued reports a serialization opportunity; the parent still
decides completion from actual test events, and the idle guard is unchanged.

## Pinned preparation owns only its build (11-13)

#774 puts `admit.ts` around pinned.sh's initial Cargo command, rather than around
its whole build-and-gate chain. Canonical entry does not carry an outer job's
reservation into the gate. The build command keeps the selected target's own
whole-job sizing history, ends before the runner starts, and is retired by the
next admission decision. GNU preparation accounting runs inside admission.
The staged route proves a live build owner and its absence at gate entry,
including a Cargo failure that never enters the gate.

## Rust input observations keep unknown outcomes (11-13)

Part of #761 adds an opt-in census through the supported local landing route.
Cargo artifacts bind binaries to target sources, and rustdoc's temporary
executables stay in the original traced Cargo lifetime. A non-ptrace seccomp
observer preserves sanitizer operation and records fresh task facts without
claiming syscall results from notification continuation. Raw bytes and bounded
attributed line records retain unknown outcomes, and their owners join drain,
checked compression and publication before accepting a complete census.
Completed Rust failures keep their product verdict when observation also fails.

This slice adds observation and publication machinery only. Runtime reader
declarations and removal of Rust checks from ALWAYS remain a separate review.


## Inspection does not place inputs (11-13)

Part of #761 moves generated JVM member freshness and repository exclusivity
from two Rust wrappers into the strict `jvm-members` owner and its synthetic
controls. Its actual three-root byte population is an `inspectionDirectory`,
not a data namespace or execution declaration. The shared graph publishes
placing membership independently of immutable ownership and module traversal,
including project configs and inherited configs. Inspection cannot discharge
fallback or authorize private substitution; byte consumers remain owed through
prose precision and explicit execution-reader overrides. The public census
retains each directory's role. Rust runtime declarations and ALWAYS retirement
remain separate work.

## Metadata readers keep structural obligations (11-13)

Part of #761 adds shared optional-file and shallow directory-membership roles.
The canonical graph retains immutable candidate bytes or their exact absence,
and immediate physical child names/types, without treating either metadata role
as placement or a fixture grant. Existing owned inputs are staged first; strict
ancestor/type checks then verify metadata without inventing children. Private
data contexts retain their declared namespace boundary. Unsupported types refuse
rather than sharing an undifferentiated type.

The selector compares complete endpoint membership before prose/records
shortcuts and propagates metadata through its existing parsed runner handovers.
Root membership is explicit; ordinary dot-only anchors remain non-readers.
Runtime declarations, operation-aware trace coverage and removal of Rust checks
from ALWAYS remain separate review boundaries.


## Derived reader facts keep their operation (11-13)

Project parsing now retains its actual filesystem callback answers through the
existing OracleFilesystem owner. Explicit Node 26 host capture shares the
existing package-scope protocol; compiled roots and erased type imports do not
become host entries. The canonical graph keeps typed non-placing facts, original
callback provenance and actual alias/target dependencies per fixture context.
Presence/type changes and byte changes retain separate selection semantics.
The copier validates original source facts and replays destination answers after
staging genuine inputs, refusing non-portable stat values rather than certifying
a copied object's source timestamp. Source-file ownership checks share only the
graph's parsed-source lifetime; protocol observations remain freshly read.
Runtime Cargo declarations, operation coverage and removal of ALWAYS remain
separate work under #761.


## Runtime attempts retain their own anchors and ABI evidence (11-14)

The Rust input index now groups original subjects by native attempt and retains
actual cwd, scalar arguments, pathname/dirfd positions and process identity.
Normalization cannot replace kernel path-component order. Cwd-only observations
preserve the bound invocation source and an already entered doctest. The footer
retains the raw artifact digest/length; a prepared observer receipt retains the
source and executable digests plus ELF ABI. Coverage must authenticate those
receipts before interpreting requested open flags. Missing legacy ABI evidence
stays unknown, and descriptor creation grants no later byte or enumeration
access. Runtime declarations, operation coverage and ALWAYS retirement remain
separate work under #761.
## Runner delay and pressure (11-14)

The run records native event-loop histograms and machine, runner and worker-root
PSI through its HostObservations capability. A fresh paired wall/monotonic
anchor precedes synchronous setup; the worker pressure window attaches only
when that root exists. Histograms belong to run, minute and step windows so p99
is never reconstructed from percentiles. Pressure deltas retain scope identity
and cumulative counter continuity. They describe overlapping shared exposure,
not a causal step allocation. Missing facts are named instrument failures.
Meters drain before the final timeline record and before scopes disappear;
reused diagnostics preserve the original source run under origin.

## Command-first process forwarders (11-14)

A local function that forwards its own parameter directly to the command
position of child_process spawn/execFile takes it first. The existing Git
caller audit then checks the same syntactic argument position everywhere;
it does not infer argument flow or interpret ordinary string data. Both the
host audit and standalone Git audit enforce the convention, including selected
generated launch sources. Benchmark and verification helpers use that form.

## Selector preflight is bounded (11-14)

Range selection runs before the landing's step clocks. Its synchronous Git,
endpoint and historical self-test questions now use the existing infrastructure
probe owner, including content precision queries. Classified ordinary exits
retain conservative fallback or compare-and-delete meaning; a wedged or broken
instrument propagates a named selection failure and grants no scope. This
closes an unbounded production wait under #773 without attributing the earlier
concurrent preflight hang to a particular operation.

## Collector timing and activity lifetimes (11-14)

The tooling collector accepts timing and acquired activity as separate capabilities.
Supplying now/scheduleIdle retains native entry acquisition and terminal verification.
A supplied activity source owns a complete frequency/watch/sample/verify/close lifetime.
Per-entry completion, timer renewal and final drain retain all release failures; a
completed assertion remains FAIL with observation cleanup recorded separately.
Missing-identity controls advance supplied time from readiness and deliver only the
idle arm’s callback, so scheduling delay cannot turn pass/fail completion into idle.


2026-11-14: #779 makes nightly benchmark measurement a hard exclusion for wide
work and wide culprit probes, including after the nightly idle deadline. Core
work and core probes continue beside benchmarks as previously specified; their
measurement methodology remains a separate user decision. The controller checks
retained ownership and the actual benchmark unit, refusing an unreadable
observation. Between-cycle waits use command-owned awaited timers so shutdown
can clear them without starting another cycle. The real active synchronous
measurement stop control did not justify an asynchronous gate/search refactor.

## Node harness helpers are sealed runtime (11-14)

2026-11-14: #783 moves preload declarations and harness paths into the oracle's
sealed runtime inventory. The #761 full-Program observation comparison exposed
their accidental compilation as ordinary conformance-project roots, including
Node type packages and failed ancestor searches. The helper operations need
only type stripping; strict tooling checks already own their types. Prepared
consumers use the authenticated loader export, while the three existing direct
probe callers retain the same pinned Node strip-only source semantics. Output
identity and cold-capture cost remain explicit proof obligations.

## Committed records are written evidence (11-14)

The user agreed that committed evidence is the written Markdown plus its
decision-relevant table. Raw machine output stays in kept scratch, cited by path
and SHA-256. #786 puts the rule in AGENTS.md and the records audit, bounds new
standalone tables at 16 KiB, and records legacy non-Markdown sizes through the
audit's sole --record writer. Existing records are retained; deleting one needs
the user's approval.

## Persistent worker caps and measured census bounds (11-15)

2026-11-15: #789 attributed leased-case delay to repeated manager writes of
unchanged caps, followed by ancestor updates tied to active lease totals.
Persistent worker registrations now retain acquired cgroup device/inode and
their kernel allowance until filesystem observation proves departure. Every
lease still reads real limits and ancestry and resets its own peak meter;
replacement and unreadability refuse. Only changed limits are published, and
only the changed parent sibling is updated.

The whole Test262 censuses use the existing derived bound, with tool-written
CPU baselines and the concurrent run's cost share, rather than a fixed hour.
Adjacent release C and LLVM comparisons calibrate performance; the JVM pair
overlapped a scheduled wide run unevenly and supplies sizing data and a
supportive load control. Its timing is not a calibrated speed claim. Raw
measurements stay in kept scratch; the task's written record retains the
decision tables and artifact identities.

## Config audit builds only its declared inputs in private (11-15)

2026-11-15: #790 found that the config audit's forced solution build wrote
incremental caches, declarations and a package link into the source workspace.
The audit now builds in its run temporary from one list: the existing workspace
data namespace and the external libc/scalars declarations. Staging copies
current tracked bytes, including dirty edits and tracked siblings, preserving
repository-relative paths and omitting ignored outputs. The compiler asks fresh
filesystem questions in that copy. A future undeclared external reference fails
there instead of silently escaping step selection. Diagnostic capture is held
inside the copy's lifetime, and cleanup preserves a primary error alongside any
release failure. Full-Program discovery remains an independent selection owner;
the explicit byte declarations also provide the inputs needed for staging.

## Tooling slices are bound before their first member (11-15)

2026-11-15: #782's actual systemd probe found that an empty transient slice with
StopWhenUnneeded immediately stops and loses that policy before its first member
can arrive. The shared transient creator instead binds the slice with BindsTo
and After to the creating process's real user-manager scope or service, keeping
StopWhenUnneeded false. Tooling, measurements, gate roots and step boundaries
share this owner. Normal cleanup stays explicit; an owner unit's death stops
the complete nested hierarchy without relying on a process closer. A shell
outside a bindable user-manager unit receives the exact scope rerun command.
The historical empty-slice population was cleared by the power-cut reboot; no
foreign or populated slice is reclaimed by this change.
## Temporary disk admission claims capacity (11-14)

TemporaryAdmission previously checked disk space without reserving it, so two
captures could both spend the same bytes above the floor. DiskCapacity now
checks and publishes a PID/birth-bound claim under its existing capacity lock.
Captures receive an explicit lease, retain it through publication and resource
drain, and release it in finally. Separate versioned temporary state preserves
older build writers' schema; all new capacity decisions include live temporary
promises. Owner death reclaims an abandoned claim. Resource fixtures pass their
own complete capacity namespace rather than discovering the machine's pool.

## Issue scratch retention is derived (11-15)

Per-task keep.json rows made otherwise independent landings conflict. Issue-named
scratch now derives retention from open issue state or a path citation in committed
records on main. Unknown observations keep the folder by name. Closed, uncited
folders are reported after the existing grace period; deleting them remains held
for the user. Non-issue exceptions stay explicit. The same change corrects the
full-check and pinned-input writers and declares inner logs and Chromium bus
scratch through their existing retention kinds.

## Accepted revision data is not candidate data (11-15)

Count reads its plan and record citations from captured main Git blobs, so a
working-tree data declaration falsely owed ordinary tests for candidate edits.
The acceptedRevisionData kind instead carries an opaque descriptor to one
show/grep owner, which resolves main itself and always supplies that captured
commit rather than accepting a caller's candidate revision. The audit refuses
other uses, including conversion to a working-tree path. The selector and copier
create no candidate obligations for this kind; independent working-tree data
readers remain authoritative for the same paths. Count and service keep their
existing module boundaries.

## Completed wide runs answer the night (11-15)

Using a wide run's start to answer the nightly slot repeated a green run on the
same verified when it straddled the slot. Wide records now retain the actual
measurement end independently of the start. A green or red completion on that
verified at or after the latest slot answers the night. Every verdict also
retains the existing answer when its start is at or after the slot, so a held
straddling run leaves at most one extra attempt owed instead of a repeat loop.
Missing or invalid end facts use the start rule alone.
Start-based gap and moved-verified eligibility stay
with the existing scheduler. Benchmark eligibility remains independent, so it
can proceed after the completed wide run without another identical attempt.

## Cargo configuration is checked (11-15)

Gate and test Cargo invocations refuse either configuration spelling in their
working-directory ancestor chain or declared Cargo home, before start and after
drain. Stable Cargo merges explicit configuration with that search, so an empty
override cannot remove arbitrary environment or array settings. The complete
shared Cargo home remains the content cache, including Cargo's own locks and
garbage-collection state. The owner does not split, copy or relocate it. Rust
Cargo children keep the checked cwd contract instead of implementing a second
configuration scanner. A file appearing during an invocation refuses its result;
an edit followed by an identical restoration between observations is not detected.
The same guard asks rustup to parse its directory overrides under the declared
Rustup home, refusing applicable ancestor overrides, incoming toolchain variables
and command-line toolchain shorthand. Both complete caches remain shared.
Current-source calls use the owner at each invocation. Current parents retain
the same before/after guard around historical endpoint queries and pinned-run
lifetimes, checking the tree and supplied scratch roots without rewriting old
code. A newly checked-out tree is verified before historical code executes.

## Own-best benchmarks compare ratios (11-15)

Each backend's ratio to each available comparator is compared with its best
compatible prior ratio, using the same machine, workload/input and harness
contract. A regression exceeds max(1.05, the product of the current backend,
current comparator, prior backend and prior comparator spreads). The common
model retains the comparator, all four factors, their product and prior-run
provenance for Markdown and the benchmark JSON summary. Missing or unverified
pairs are unestablished; absolute times remain information. The backend verdict
requires every established comparator to regress and at least one established
pair; a lone comparator outlier remains a visible observation. The nightly
reader consumes the shared backend marker. The benchmark
summary contract takes version 2 while conformance retains version 1. Immutable
run records and the standing within-run bar keep their existing contracts.


## Tooling contention is an on-demand round (11-15)

For #669, reuse the complete tooling collector and the Rust test-profile and per-binary scratch owners. Admit one round at a time, wait for load readiness, and keep load and collector under one fresh owner-bound experiment quota. The first round supplies actual failure output and resource readings; inspect and fix or file those causes before stability repeats. Release admission between rounds so a waiting landing goes first. The harness is an on-demand tool, not a gate step, and no wall-time comparison decides a test.

## Observe case admission before its acknowledgement (11-15)

The token broker observes the held-token transition before answering a grant.
A client can run immediately on its acknowledgement, so observation after
the reply can charge running time as excluded admission wait and miss the
step's execution bound. Unsized, synchronous sized and asynchronous sized
grants share the same order. The real census control keeps its original
assertions; a supplied socket/clock interleaving checks the boundary directly.
## Benchmark build CPU has an explicit basis (11-15)

Benchmark build stages retain exact waited child rusage through the existing
child-rusage/phase-child owner, under case-bound's unchanged CPU and activity
policy. The observer is prepared once per run. A bound kill can leave final
waited accounting unavailable; its last sampled own CPU is labelled separately.
Sequential in-process nts phases retain calling-thread CPU and exclude shared
checker CPU. One explicit per-row recorder carries optional versioned details
through success, failure and journal recovery. Old immutable records and
throughput verdicts stay unchanged.

## AWFY reference corpus is pinned (11-15)

The reference corpus uses one revision data file beside acquisition. Rust reads
it through `include_str!`, TypeScript reads it directly, and bootstrap/linking
and Android/JVM reference routes use one corpus owner. Its pin source, upstream,
sparse set and slot select a pin-addressed checkout, so different candidate pins
coexist without moving the legacy shared directory or old links. A pin bump
acquires its missing checkout automatically. Missing acquired corpus inputs give
both AWFY reference cells one unavailable reason before compilation. The
provenance audit binds recorded reference origins to the same pin.

## Pinned corpora coexist by revision (11-15)

TypeScript and test262 join AWFY's existing corpus acquisition owner and one
production registry. Their pins are plain data included by Rust constants;
the TypeScript/native checker equality remains an independent verification.
Each candidate acquires and links its own revision without moving legacy
directories or another tree's checkout. Bootstrap fills fresh slots while
retaining existing legacy directories. Private linker fixtures pre-acquire
that same registry and change only their own pin/native metadata. Node's
authenticated release/identity pair owner stays unchanged.

## Rust publication owns each writer's staging (11-15)

Production Rust file, link and directory publication share the std-only
nts-publication leaf. Each producer exclusively creates a sibling claim named
by process ID plus one process-wide serial, retries collisions without deleting
them, and creates its own initially absent payload. File/link commit uses one
rename and refuses unsupported host replacement without a destructive fallback.
Portable parent-directory locks protect immutable-directory reuse and invalid-target
quarantine; failed publication restores the old target or retains and names its
recovery directory. The same mechanism converts legacy directory copies to
links without a remove-before-write race. Surface staging and pruning share
the identity lock and exclude private namespaces. Existing Node archive locks
and archive-before-completion ordering remain. The source audit follows Rust
tokens and test-only module ownership, with no caller allowance list. Atomic
visibility here makes no fsync durability claim.
One permanent lock file per parent bounds lock metadata; versioned targets do
not leave one persistent lock per old key. Directory publications in that
parent serialize, which is appropriate for these uncommon operations.
The synchronous owner tracks canonical parents by ThreadId in one process
registry. Same-thread re-entry refuses by name; other threads wait on its
Condvar, with the OS lock still coordinating processes. The thread-bound Lock
releases the OS lock before removing and notifying its registry claim.

## Native dependency content identity (11-15)

The native invocation owner maps embedded source locations to
`/nts/node-deps/<bundle SHA>` for file macros and debug information, and probes
that contract on every admitted compiler route. Caller prefix maps refuse by
name in flags, leading arguments and configs. The identity includes the mapping
policy and virtual root; bundle observations replay against the current
extraction root while external observations retain their path and hash checks.
Deterministic archive metadata and member order preserve full-byte identity.
Shipped assertions name the virtual source path. Old native cache generations
remain untouched; eviction is a separate deletion policy requiring the user's
decision.

## Gate memory adjustment retains pending demand (11-16)

A running step's pending want remains part of the reservation target until
sampling feeds it into the step's grant. Shrink must retain that same demand
that growth requests. Otherwise a granted growth can be immediately given back
and requested again. Growth completion schedules one re-evaluation on the next
event-loop turn, allowing sampling and child completion to interleave. This
changes no capacity, bound or verdict policy. See #800.
## Conservative runtime inputs remain visible (11-14)

The shared graph now has an explicit conservative directory role for generated
private programs whose exact repository dependencies are not yet modelled.
Current regular bytes remain immutable and non-placing; recursive names/kinds,
absent roots and reader contexts remain independently checked. The copier
cannot fabricate metadata or substitute those bytes. Runtime assessment checks
captured component kinds and links before any generic namespace authority, so
an introduced alias or a file/directory replaced by a link stays uncovered.
The full-gate census lists unique tracked paths intersecting these roots with
reader and step provenance, without claiming they have no other precise reader.
The coordinator authorized the wider dependency declarations; #778 holds precise
private-source modelling and #777 holds shared directory-config recipes.

## Selector records bind accepted derivation (11-14)

The committed Rust selector projection interns only the roles selection uses.
Its validation key covers actual source bytes and modes, compiler/engine/Cargo
identities, typed callback answers, negative candidates, aliases and populations.
Reuse also requires equality with an independently acquired accepted main blob.
An unchanged accepted stale record stays pending and selection builds live;
record-pending refreshes it after landing. A changed record must pass actual
rebuild equality before it can become future accepted authority. Recomputed
self hashes cannot authorize a narrowed payload, including one made stale first
and later made key-current again. The bounded Node-only read does not acquire a
Program. Runtime validation and copying keep using their live graph boundaries.

2026-11-14: #761 uses collision-checked 48-bit routing IDs for paths, roles and
ordered blocks, with full SHA256 payload/key authentication unchanged. The
positional format's actual Rust comment rewrite added 715 bytes to isolated
packed history, but its selected fixture addition added 111,762 bytes. The
saved-record stable-ID comparison added 452 and 1,338 bytes respectively, at
about 4.81 MB uncompressed. This measured rewrite basis replaces the speculative
2 MiB file target with a 6 MiB descriptor-read/publication bound. The real writer
cohort remains separately required before integration; this diagnostic comparison
does not claim live derivation or coverage.

The real stable-ID CLI writer cohort subsequently validated all 55 targets
after each write. Its Rust edit and selected fixture addition added 782 and
1,894 bytes to an isolated packed history including the changed source blobs;
the three records were 4,811,332, 4,811,332 and 4,811,695 bytes. This is the
accepted rewrite basis. The saved-record transform remains a separate
diagnostic, and the earlier positional cohort remains retained.

## Compiled readers name their config (11-14)

After #783 moved the Node harness into the sealed runtime, no production reader
declared an unconfigured compiled entry. #761 removes the unused projectInput
descriptor, fixed compiler options and entry discovery arm. Compiled readers and
fixture staging use explicit projectConfig or generatedProject declarations; a
future compiled entry names its config rather than acquiring an ambient policy.

## Installed Programs depend on cataloged packages and repository pins (11-14)

2026-11-14: #761 records a declared config or generated Program's installed
reads against the existing dependency inventory algorithm. The verified frozen
installation atomically publishes its finite catalog beside its identity; the
source selection owner supplies its path and digest explicitly to private
endpoints. Package names, versions and content hashes remain metadata, while
selection depends on identity.inputs and the actual producer recipe closure.
No selector installs an image or gives package bytes runtime or fixture-copy
authority. Missing or stale catalogs conservatively owe all Rust targets, with
the changed pin named in the structured decision and census. Uncataloged
positive reads and malformed catalogs refuse. The three real declared configs
replay with this boundary; the real installation and exact inventory-repeat
measurements remain separate evidence rather than an installation speed claim.

## Exact ENOTDIR readers retain their regular blocker (11-14)

2026-11-14: #761's source replay retains an exact negative below a recorded
regular file when that blocking component belongs to the same reader, protocol,
context and original callback cause. Replay checks the live component and
rejects aliases, a directory or symlink replacement, a positive answer and
foreign provenance. Changing the blocking file's bytes does not change the
negative traversal answer. This grants no leaf bytes or fixture-copy authority.

## Installation attribution fences source state before parser acquisition (11-14)

2026-11-14: #761's fresh endpoint exposed that recipe discovery cannot require
TypeScript before the frozen install provides it. The existing installer now
captures producer HEAD, exact porcelain-v2 output and the digest of its binary
working diff before installation. The diff also distinguishes edits to a file
that was already dirty. Target state observes tracked source bytes and its
independently verified installation inputs; new untracked installation output
is not target source. After the verified install, the existing parser derives
the closure, and present producer and target recipe members must be tracked.
Both state endpoints and the installation identity are checked immediately
before atomic catalog publication. Main accepted the attribution fence's
inability to detect an edit reverted to identical state during the transaction;
it grants no record trust, package authority or reuse exemption.

## Endpoint catalog trust comes from the prepared base (11-15)

2026-11-15: #761's range owner acquires the installation catalog after the
base endpoint's existing verified offline install, then passes that exact path
and digest to both endpoints. The source checkout's installation is not an
authority for those endpoints. The ordinary installer still verifies offline
on every call and republishes a missing catalog, including an identity-current
installation. Both endpoints' installation receipts are collected with the
range. A tip with different pinning inputs retains the named all-Rust fallback.
Structured trusted-record decisions report when the catalog is current.

## Selector records are derived from clean committed source (11-15)

2026-11-15: #761's landing-shaped route found ignored tsconfig.tsbuildinfo
outputs in the pool writer's exact directory answers. The writer, pending
inspection, mandatory derivation and record-delta key check now share the
selector's existing pinned private source preparation and verified catalog.
They observe committed HEAD, refuse uncommitted source changes, and retain the
caller's independent bounded candidate body. Ignored output is not copied or
filtered out of an answer. Source preparation and all receipts/pins drain
before publication. #790 separately owns the config audit's in-place build-info
writer; this contract does not depend on its repair.

## Installation attribution fences executable members per path (11-15)

2026-11-15: #761's ordinary and traced controls both exposed that whole-tree
Git state rejects unrelated writes in a live gate tree, and that the closure's
scheduling data is not installation code. The parser-free snapshot now captures
index entries, exact per-path porcelain-v2 state and dirty working hashes.
After the verified install, the shared graph supplies only executable module
members. Each clean member must retain its index blob, and each dirty member
its captured hash; both index and status entries must also remain unchanged.
Untracked or ignored recipe code refuses. An unborn target uses its index.
Staged producer fixtures track the same executable inventory before committing.
Unrelated data writes and commits cannot invalidate unchanged producer code;
installation data remains independently bound by identity.inputs. All production
installer callers execute from Git trees or a HEAD-bound cap.source helper;
the image target is explicitly initialized with an unborn index.

## Gate-inputs assesses Rust records on committed source (11-15)

2026-11-15: #761's warm-tree trace found that ignored compiler build-info outputs
could make gate-inputs derive the Rust graph live although the writer and mandatory
derivation assessed clean committed inputs. Gate-inputs now shares their fenced
source preparation. Only its Rust arm uses the prepared source and catalog,
passed explicitly with the tree and revision in the graph's memo context.
Accepted main is acquired from the original repository and the candidate remains
the caller's independently bounded working record. The non-Rust graph and census
publication stay on the caller tree. A clean source cannot authorize changed
candidate bytes or suppress non-Rust working-tree observations.

## Selector controls use small landing fixtures and a wide population (11-15)

2026-11-15: #761's range controls repeatedly derived the full repository when
their copied record was stale. Landing controls now keep the real selector,
policy, verified catalog and one Rust crate in an owned fixture. Base/tip union,
dirty-policy exclusion and new-leaf precision retain their assertions. The
complete source-population control runs under the existing wide integrity step,
using the exact tooling-test ownership table and scoped runner. Discovery counts
that file under its named owner, and edits to it owe integrity. This separates
selection soundness from the cost of repeatedly discovering the whole graph.

## Oracle consumers require prepared images (11-15)

Rust tests and TypeScript oracle consumers use the canonical parent's sealed
dependency image and refuse when it is unprepared. They do not invoke an
installer fallback. Provider selection consumes the inherited seal; acquisition
and resource proofs belong to one tooling producer fixture executing from its
own staged Git source. The Git-fence populations and their ignore/attribute
controls are declared at those execution owners, rather than making every
Rust test depend on all tooling source through an incidental cold install.
Installation inputs are metadata and named command targets, rather than whole
importer directories. The image retains verified workspace alias layout while
oracle snapshots project selected implementations from the live consumer
closure. Unread workspace code does not invalidate installation or gain a runtime
grant; command-target bytes remain inputs because pnpm reads their shebangs.

## Runtime input edges and preparation owners (11-15)

Runtime module declarations exclude erased clause-level type imports and
exports. Named type specifiers preserve side-effect imports under Node's
verbatim stripping. Type checking owns its complete project independently.
Population, identity data and host-environment utilities are separate leaves;
only executable source and installation fences declare their Git populations.

## Selection, producer and fixture file roles (11-15)

The graph publishes selection files, producer placement files and reproduction
staging files independently. Only nested source/status fence observations are
omitted from reproduction; explicit population entries and reproductive roles
retain their bytes, regardless of visit order. Compiler and Node observations
remain reproductive. The copier validates full source facts before applying its
staging projection. Fixtures complete staging before private mutations.

## Affinity library and command ownership (11-15)

Affinity CPU/scope policy stays in its library. The shell argv entry lives in
its own runAsCommand module, so private setup-command stand-ins preserve the
real runner's library exports. Flag output, exit codes and lock forwarding keep
the same owners. Fixtures stage before changing only their command entry.

## Superset race-guard observation roles (11-15)

On committed, clean source trees, a race guard which snapshots a superset and
compares only eventual recipe members selects only those members. The source
candidate descriptor retains its wider reads as runtime claims and complete
source-validation facts, separately from selection and fixture staging roles.
Normal module/data visits promote a member in either order. Installation status
still selects manifests and bin targets, and installation consumers also select
the catalog's target recipes. The committed-source owner refuses dirty trees.

## Standalone oracle entry ownership (11-15)

Consume-only oracles exposed standalone entry gaps, including the full check's
post-landing recorder. One withPreparedOracle owner at command boundaries uses
canonical preparation and sealing under the entry's admission. Ambient entries
re-enter in a sealed child; explicit callbacks receive the environment. Valid
parent seals for the same source are consumed directly. A copied source goes
through the ordinary preparer's producer, lockfile and installation-input
validation before reusing the parent's immutable image with its own canonical
source binding. Mismatches prepare normally. This adds neither a cross-run
store nor a fixture rebinding API, and leaves the live parent's record identity
and helper lifetime untouched. Seal version 2 explicitly binds source and
revision; the shared TypeScript predicate and native consumer refuse old seals
and mismatching source packets, including packets whose canonical fields were
all updated together. Children, newly started resolution services
and admission drain in ownership order. Internal workers require their parent
seal. The entry audit and shared shell observer cover imports, command entries,
prefixed Node commands and inline programs. Report/identity readers use pure
leaves; moved-name checks include executable generated and shell Node programs.
Identity-verifying resume and report modes use that preparation boundary too:
their recipe identity must equal the sealed writer's. Only modes that compute
or compare no oracle identity skip preparation; recipe derivation remains owned
by preparation, without a second graph or identity reader in the child runtime.
Canonical re-entry also preserves the entry's explicitly validated command
options. An inherited option that differs from its owner and is not declared
by the entry refuses before admission, including the already sealed fast path.
This prevents backend comparisons from silently comparing two default-C arms.
Source owners bind later environment changes to that same packet, including
run roots, step and worker handoffs. The token controller marks descendant
coordination after an actual grant, rather than merely on module import;
cancelled and failed acquisitions issue no marker.


## Project execution roles and failed oracle acquisition (11-15)

Project descriptors require an explicit type-check or compiled-program role.
Only executing compiled programs acquire runtime URL/data obligations from
Program source. Existing native project declarations retain their compiled
program role. Resolution helpers become owned at spawn, including failed
readiness and invalid session paths; cleanup joins them before releasing their
namespace. Gate-owned foreign command entries keep both cold captures and
reused-image handoffs inside their enclosing gate temporary's lifetime.

## Resolver launch and token binding ownership (11-15)

The resolver starter receives its planned environment explicitly. Its helper
reports actual Node arguments and received NODE_OPTIONS instead of copying the
parent's intended options; validation compares the two. This fixes an existing
main defect shared by gate and standalone preparation, where an ambient
launcher condition could change resolution under a claimed canonical identity.
The token controller checks its owned-value packet before requesting capacity.
If the packet changes and binding fails after a grant, the controller releases
and joins the actual lease before propagating the binding error, retaining any
cleanup error alongside it. The grant remains the marker's timing boundary.

## Run-owned oracle image disposal (11-16)

An image is regenerable; its ready and semantic records and call ledger are
failure evidence. New cold preparations exclusively create and register their
image tree under the actual run temporary, separately from disk admission.
Failed close authenticates that acquisition and its ancestors, refuses live
users or replacements, and removes only the registered tree. Both the close
report and failed-retention row name the removed path and allocated bytes.
An image whose guard refuses is recorded as kept while valid siblings drop;
the temporary remains registered with its complete retained-byte measurement.
Borrowed parent images and existing ready hits never acquire an ownership
grant. A registered closed temporary refuses fresh acquisition, including an
explicit reused NTS_GATE_RUN_DIR, because reopening retained evidence mixes
lifetimes and races its own prune. Live inherited use and open-run retries are
unchanged. Dead-owner recovery remains a separate, unimplemented deletion kind
awaiting the user's approval.



## Fixture Git writers share the fixture lifetime (11-16)

The common test-environment owner supplies its own command-scope Git settings:
maintenance.auto=false and gc.auto=0. The owned-value packet and generated
handoffs carry those settings, while inherited Git configuration is discarded.
Fixture commits therefore start no detached automatic maintenance writer;
cleanup retains its real-directory and live-user guards.

## Independent record families (11-16)

The full-check recorder has a parser-free transaction core and independent
family handlers, composed once by its thin production entry. A family fixture
stages its own handler and the shared command owner, retaining explicit entry
preparation and the normal supervisor. Pure delta application prepares no
oracle. This avoids pulling every family's inputs into a consumer of one
family, while retaining the existing record formats, row rules and order.
## Started work may drain past a non-fitting higher request (11-16)
## Started work may drain past a non-fitting head (11-16)

#804's supplied state has a non-fitting agent growth ahead of a fitting full-
check growth. Both retain started work, so strict prefix admission and global
yield prevent either from completing. Returning idle surplus alone preserves
the exact deficit; ticket age also misses the reverse arrival order.

The runner owns the finite cohort: steps already started when it yields may
finish their case lists, but pending steps cannot start. Only that cohort's
growth is marked draining, with pending-step reservations and withhold excluded.
The ledger may backfill fitting draining growth of admitted owners at equal or lower priority while
the head does not fit. New admissions and ordinary growth retain the strict
priority/FIFO rule. Mixed tickets are joined before drain-only replacement.

The reservation tracks outstanding drained bytes separately. They retain a
full promise for higher decisions, ordinary growth cannot downgrade them, and
shrink returns them first. They cannot be lent to fresh fixed or live borrowers;
inherited work measured in the same reservation may use them. Observed physical
use still subtracts once. The marker clears at zero. No capacity, floor, step
bound or width changes, and #800's next-turn scheduling remains.

The runner also excludes outstanding drained bytes from capacity offered to new
starts, independently of a priority-yield signal. Otherwise an equal-rank owner
could spend a drain grant on a pending step before its running want or token
consumed it. Running wants and tokens retain the full reservation; an empty
cohort returns its drain grant before scheduling a successor on the next turn.

The draining ticket marker grants eligibility, not automatic protection. The
queue plan distinguishes an ordinary prefix grant from one that actually
backfills a blocked head. Only the latter adds protected drained bytes; normal
growth remains ordinary capacity and preserves any earlier drain debt.

Outstanding protected promises publish ledger entry version 3; the owner
returns to the compatible version 2 when its drained amount reaches zero.
Readers predating #804 refuse a version-3 entry by FutureStateVersionError
rather than silently discounting it. The main reader is measured through a
separate proof-only module URL against a private 2-to-3-to-2 transition.
The old resume-log control is replaced by eight final-case receipts after
physical higher admission, retaining the outcome, yield and shrink assertions.
## Product projects share the type ratchet (11-15)

The existing tooling-types owner also checks each registered product project
under its own declarations. Project and module inventories, including clean
modules, prevent coverage from disappearing as an apparent improvement. Each
project has independent may-only-fall diagnostic limits. New projects land
pending; the normal green core records cycle writes their first measurements.
The checker recipe and actual project input graph identify each measurement,
so a stale delta cannot apply after a product input changes. Real product type
defects remain debt for their owners rather than behavior changes in tooling.
The checker and record audit accept a removed inventory member only when the
shared owner observes no directory entry for its source. Existing omitted files
remain coverage refusals. Renaming a file with diagnostics deletes one module
and creates another whose initial limit is zero, so it refuses until those
errors are fixed, as under the existing tooling policy.


### 2026-11-16: join landing build samplers before retries (#806)

The landing's candidate commands run asynchronously, with one shared wire codec
for the retained synchronous full-check contracts. The build reservation's close
is joined before any retry and before final verdict publication. Its disk guard
also spans the awaited child. The sampler stop guard remains 60 seconds; supplied
clock and real Worker controls distinguish an actual wedge from parent event-loop
starvation without a long test sleep. Shared worker exit-hook timestamps and
parent-observed exit times are diagnostic facts with distinct labels, not a claim
of exact kernel thread-death time. The synchronous full-check measurement,
record/apply and benchmark publication contracts are retained rather than making
the controller's transaction APIs asynchronous in this correction.
## Pooled priority yield releases idle memory (11-16)

The #808 stalemate retained warm census workers while a non-fitting higher
landing growth waited. Pausing dispatch did not release their memory; the
started census still had hundreds of seconds of cases remaining. The common
feed therefore closes and joins idle worker generations before its priority
wait, then lazily reconstructs them after normal memory admission and a case
lease. Active cases finish normally. Exact reserved offers survive startup
pressure without becoming dispatched cases or losing their queue positions.

Only the reservation's real owner returns promises: standalone jobs trim their
own idle forecast and retain a restore obligation, inherited handles do not
mutate their parent, and the gate returns an idle elastic step's historical
extra beyond its observed charge and the existing margin. The direct benchmark
compile feed uses the same shared pause/resume boundary. Restart measurements
and repeated higher arrivals are reported without introducing a new policy,
changing a bound, or making elapsed time a verdict.

## Withdrawal owns the live landing drain (11-16)

#807 replaces the marker-only withdrawal boundary with cancellation through
the active entry's admission, candidate command and retry lifetimes. A directly
captured group owns the single SIGTERM, so a GNU time wrapper cannot orphan its
payload. The existing gate scope owner and joined reservation certify completion
before withdrawn. Failed certification is visibly held with all live ownership,
and stops subsequent checks. Child closure or a repeated durable withdrawal wakes
that same lifetime; no cancellation poll timer is added.

Read-only persisted birth observations let a restarted service certify a pending
cancellation before preparing its warm tree, including when a power cut removed
all prior processes. They cannot reconstruct a signal capability. Publication
and the last marker read share the queue lock, giving an honest too-late answer
after the irreversible transition. This changes no memory, timeout or verdict
policy and retains the existing cleanup guards.

## 2026-11-16: Type-project identity ignores root spelling (#719)

The records entry resolves one root for recording and applying. The type checker
uses relative containment when normalizing Program reads and options, independent
of the caller's separator spelling. The first real delta's five product digests
were exact across the main move; their apply misses came from the trailing slash
alone, not an overbroad Program. The six-project transport control holds both
root spellings to the same identities and accepted rows.

## Complete fixture readiness publication (11-16)

The departure fixture's injected runner barrier published `ready.json` with a
plain write, while its parent waited only for existence before parsing. A
landing observed the created file before its payload and failed on empty JSON.
Both readiness and signal records now use the existing durable publication
owner, staged explicitly. The same generated barrier source serves the real
normal/cancellation controls and an adversarial child whose payload write is
paused after opening. The final path stays absent until publication; the
consumer still reads once after existence, without parse retries. Branding
the injected fragment lets the existing publication audit inspect code placed
through a source replacement. Other structured fixture handoffs already use
the owner; marker-only and joined-completion cases keep their contracts.

## Oracle image process observations (11-16)

A #797 producer fixture failed in the root-identity landing because its image
remained after a failed close. The close registered the retained temporary,
but the fixture asserted image absence before printing its per-image
disposition, then removed its private registry. The particular vetoing process
or guard cannot be recovered from that run. Its cleanup did depend on a live
scan of every same-user process, contrary to the owned-fixture contract.

Process-user observations now belong to the run's required `HostObservations`
capability. Both image-disposal paths consume that view through the unchanged
tree ownership guard. Production scans live processes and keeps unreadable
ownership fail-closed; fixtures supply their own proc tree or explicitly
observe only captured child PIDs. Missing observations refuse by name. Tests
check full dispositions before path existence and pair a supplied holder with
an empty owned view. This changes neither image retention policy nor recovery.
The canonical acquisition owner validates the descriptor before allocating a
temporary and retains that same capability through close. Construction samples
nothing. Direct temporary callers acquire an omitted view lazily within each
image guard, so a malformed view cannot prevent closed-root accounting.
A candidate launcher acquires its own supplied resource packet before calling
a downlevel factory, uses the candidate's held object when present and its own
when absent, and refuses a rewritten descriptor. A downlevel return never
grants permission to substitute the wrapper's ambient observation.

The full-tooling repeat exposed #808's latent idle-pressure accounting flake:
an uncommitted startup offer can return and acquire another token without
becoming a committed case replay. The resident pool summary now reports those
joined returns separately as production telemetry. The fixture's exact grant
equation includes that counter, bounds it to zero or one here, and reports
per-path token history on failure. Dispatch, admission and retry policy stay
unchanged; the dedicated forced-startup control requires exactly one return.
## Stable held oracle classifications (11-16)

Budget records persist version-2 classifications without CPU readings or error
transcripts. Their refresh revision binds runtime package content and the oracle
recipe; installer implementation remains acquisition authority. Measured driver
digests remain recording provenance, with complete counts checked by executions.
Only the held jetstream row converts; measured and no-oracle rows are unchanged.

## Disk build refusal is unmeasured work (11-16)

A build denied by DiskCapacity emits one typed instrument result in every
route. Its run drains and releases memory; it never waits for disk while
holding that reservation. The full check holds without a culprit search and
uses its existing retry. The landing service leaves disk-held entries beside
the queue so no-build work can pass, and restores their original arrival when
an actual capacity-changing event triggers a non-negative owner snapshot.
Readiness has no cached projection or periodic polling. Claim releases, pool
lease changes, upkeep and reclaim supply events; upkeep also bounds detection
of disk freed outside those owners. The floor, promises and reclamation policy
are unchanged.
## Run-owned oracle resolution scopes (11-16)

Unsealed sibling oracle commands reuse immutable package images but acquire
separate mutable resolution scopes under their own temporaries. The canonical
handoff pins the private scope root identity and actual owner birth, and the
same Node-only locator serves preparation and emission. Sealed children borrow
the exact parent's live scope. Completed holders remain terminal evidence;
dead-holder and reused-holder refusals and consume-only seals remain.

## The token pool decides an aborted wait's grant (11-17)

Issue #821: the census pool's aggregate-pressure case counted six grants
against five expected under a CPU hog. A worker's close aborted its feed wait
while the pool was granting it; the client destroyed the connection and
resolved `null`, so the pool counted a grant and a release and the feed counted
nothing. Only the pool can order a grant against an abort, so the client now
withdraws a sent request and the pool's answer decides: `withdrawn` (one
cancellation) or the grant's `go`, which the caller owns and the feed returns
as an offer. The feed's existing returned-offer transition counts it; the
assertion `grant = 4 + isolated replays + returned offers` is unchanged. The
pool reads every buffered line of a connection, so a request and its
withdrawal in one write are both read.
## CPU ranks follow the memory ranks (11-17)

On 2026-11-17 the landing check refused three changes on timing-sensitive
tooling tests while two agents' `check.ts --here` runs and the full check ran
beside it (#823). Every gate run's steps live in a root slice under
`nts.slice`, where the CPU controller was off: all runs formed one flat group,
ordered only by each process's inherited nice, which the landing service left
at 0 and an agent's launcher at 0 unless it remembered 19. Builds and admitted
jobs ran in the launcher's unit under `app.slice`, which splits the machine
with all of `nts.slice` whatever the rank.

Decision: the memory ledger's ranks also rank CPU, from one table
(`tooling/gate/ranks.ts`: landing 1000, agent 100, full check 10). Every root
under `nts.slice` carries its rank's `CPUWeight`; a unit started outside a run
goes under `nts.slice` at its rank; a job started outside `nts.slice`
(`admit.ts`, `check.ts --here`) enters a scope of its own there, bound to its
launcher's unit; the landing service runs under `nts.slice` at the landing's
weight. Weights share contended time only, so an idle machine's runs and the
gate's parallelism are unchanged. Wall-clock bounds that the full check's work
runs under can be stretched by its low weight; each such bound is its own
task, not a reason to raise the weight.

## A memory wait names its holders (11-17)

#823's landing waited 1775 s for 19 GiB. Its line printed 14.3 GiB available
and 3.1 GiB promised to running jobs, and was read as about 17 GiB held outside
the ledger. The census (#824, `docs/records/memory-holders-824.md`) showed
otherwise. Lower-rank ledgered work held the bulk: #822's `check.ts --here`
`tests` step, 8.9 GiB until its step bound, and the full check's core run.
Both yielded, but steps already running keep their memory. The line omitted
their live use, which MemAvailable already excludes.

Decision: a waiting request's line is followed by a census of the user's
cgroups, by resident charge, split into ledgered jobs and unledgered processes,
repeated every 300 s while it waits. `admit.ts --status` shows the same table.
The one ledger gap the census found, a gate run's runner outside its own
measure, is closed at its owner: `OwnerSpec` takes `tree: true` beside
`cgroup`, and `run.mjs` uses it. Agent sessions and controllers stay
unledgered and named. They are standing processes that cannot yield, and
MemAvailable already excludes them. Whether a landing may stop or cap
lower-rank steps that are already running is a separate, design-first
question.
## Undeclared Rust test reads are red (11-17)

Issue #761, slice 1. Removing `clippy` and `tests` from the steps every change
owes is safe only if the declared runtime inputs are complete, and until now
nothing failed when a test opened an undeclared file: the post-run validator
was called only by scratch scripts. The wide `rust-inputs` step now runs the
workspace tests under the file observer and fails on any path a test opened
that a commit could change without owing the tests. The validator's claims are
per operation (a readlink needs a link claim, a stat a metadata claim); at
1e421fac88 it left 3,950 tracked candidates, all but one of which selection
already reaches as a path (the record is
[rust-input-coverage-761](rust-input-coverage-761.md)). So the decision is selection's, asked as a change:
an edit for a file, an added child for a listed directory, an addition for an
absent lookup. It runs in the
full check's wide part rather than in the core because tracing took the tests
from about 300 s to 900 s at 1e421fac88; a red there bisects to the commit that
added the read, which is the culprit whenever the trace runs. The switch of
`ALWAYS` itself is the issue's second slice, submitted once this step is green
on main.


## Tooling files own their memory admission (11-18)

Tooling uses the common case pool for each test entry and the selector self-test,
so admission follows each file's measured peak instead of the complete suite's
historical peak. Each resident controller has an independent worker cap, while
each entry still gets a fresh Node test process. Completed assertions remain
failures beside unfinished work or observer errors. The supplied-observation
controls cover admission beside two agent jobs, a genuinely full machine, and
lease completion through final peak retention and worker drain.

The test bootstrap revokes inherited census execution roles as it revokes the
parent memory reservation. Fixture compiler owners keep their own budgets
under the finite file slice and scope; the test itself is not a census worker.

The common longest-first ordering owner also schedules tooling entries. It
retains measured file costs and uses source-file size before the first timing,
so costly entries can start before the last part of the pool empties.

Tooling order starts untimed entries first, then uses their measured costs.
Source size does not forecast a test entry’s wall time.

The shared resident pool uses the worker’s local OOM counter for every
producer. Hierarchical events remain diagnostic and pressure observations;
a completed row survives interpretation of later incidents. Census role
setters and tooling bootstrap revocation share the worker-identity owner,
as do resident worker name generation and tooling ancestry validation.

A tooling controller reads the registered kernel cap at file dispatch, after
the broker handshake, rather than retaining its startup allowance. A local
budget incident or lost active controller drains finite neighbours before
the pool raises it; completed results remain authoritative.

Tooling admission follows dispatch order. Only one request awaits its grant
at a time, so a smaller later file cannot overtake a waiting earlier one.
Granted files continue concurrently under their existing leases and caps.
The runner refuses a head forecast beyond its complete budget by name.

The accepted-source selector self-test is an explicit entry kind in that same
pool. Its stable source key, registered cap and nonce completion retain their
owners; its completed check failure remains FAIL, and an incomplete or failed
observation remains INSTRUMENT. The CLI and fresh worker call one exported
source-owner function. The self-test overlaps the other admitted entries.
Fresh execution workers import the test engine and protocol without loading
the scope launcher and admission controller for every file.

Each tooling file now runs directly in one fresh scoped process. Its resident
controller owns activity and inactivity outside that scope, and accepts
completed assertions only on the child's nonce-bound descriptor before
termination. Killing a ready entry or its finite cap yields a named file
failure, retaining earlier assertions; malformed evidence cannot create a pass.
This replaces a fresh API wrapper that launched a second file process.

Review of the interleaved pairs showed that strict admission order clustered
heavy leases and blocked fitting work, while the pool's token limit was not
binding. Main's common token pool already selected fitting later requests
without a backfill limit; tooling's wrapper hid those requests. Removing the
wrapper exposes them, while the shared pool's starvation bound restricts that
existing backfill to one cohort: the constructor's fixed token width (`SLOTS`
in the gate), counted in grants. The allowance is independent of arrival-time
availability and never replenishes. Once exhausted, the earlier request
is a barrier until granted or withdrawn. Running cases can finish and release
their leases. This applies to census and every other common-pool user, and
changes no machine-ledger ordering or growth admission. Tooling sends its
requests concurrently to this owner rather than serializing acquires itself.
Barrier start/end observations and case-cost duration summaries make the
restriction visible for every producer. A later review's zero-free-at-arrival
control replaces the initial availability-based allowance with that fixed width.
### Memory census observations (2026-11-17)

The static census (#835, M-1) projects the existing stage-2 Report with a
separate versioned wire contract keyed by SiteId and source origin. Preparation
is unchanged. Its records are observations, not an outcome ratchet: source or
compiler changes request fresh rows after landing, while malformed, foreign
or corrupted records remain red. The identity binds program input namespaces,
recipe, producer and schema version; exact compiler and payload digests remain
provenance. The current contract is in `docs/workflow.md`'s Records section
and `docs/reference/cli.md`'s Inspecting section.

The census landing check validates structure, identity and integrity only.
The core records run natively rederives every row, including those with a
current identity, and replaces differing observations. An unchanged accepted-main
row with an older identity requests refresh; an edited or new row with a
foreign source or recipe identity remains red even when its payload SHA agrees.

The producer identity is the static projection and CLI recipe, distinct from
the exact compiler binary provenance. Source inputs cover the memory group's
benchmark, shared and ECMAScript runtime namespaces. Other compiler changes
are covered by mandatory native rederivation of every row. This keeps unrelated
compiler and Chromium bytes out of the landing records check's inputs.

Installation and toolchain declarations are compiler provenance inputs, rather
than source inputs of the memory group's local programs. The records check
does not stage an installation just to validate their source identity.

### Census selection and compiler provenance (2026-11-18)

Supersedes the namespace-based source identity in the memory census decision
above. #835 derives program inputs through the shared real Program owner,
including selected roots, imports and inherited configuration. The instrument's
static projection, CLI and records recipe are exact inputs; no hand-picked
namespace or whole compiler/runtime tree selects an observation. Compiler
commit and binary SHA-256 are provenance only. The landing check validates
structure, selection identity and integrity; after each green core, the full
check rederives every row natively, including rows with a current selection
identity. The record envelope advances to version 2 to record compiler commit;
the native census wire remains version 1.

### Explicit native observation refresh requests (2026-11-18)

Corrects the missing trigger in #835's census refresh claim: a family's
`refresh` hook cannot start a records unit by itself. Current census rows now
emit a shared `refresh requested` line, separate from pending and accepted
changes. The green-core controller reads those requests and starts records
even when no other family has pending work. Within the unit, the census uses
the existing `refresh`/`refreshLine` hooks; `pending` means missing or stale.
Compiler commit and binary SHA remain provenance, and a compiler-only change
therefore rederives all rows without a compiler build in the landing records
check. Rust projects every reason/storage/home wire kind against a shared JSON
fixture that the TypeScript validator also checks, keeping their vocabularies
and detail-bearing reasons in agreement.

### Census publication and declarative reach (2026-11-18)

#835 publishes the instrument in two slices. The first keeps the census,
CLI, records family and workflow rule, deriving row identity through the
existing `projectInputOwner.read()`. Its exact producer recipe includes
`memory.rs`, `memory/report.rs`, `memory/census.rs` and the CLI path.
It lands as `Part of #835`. The census reader does not yet declare its Program
inputs to owed, so an imported file outside the case can miss the landing
census check. Native rederivation after each green core still covers every
row; a census observation decides no better/worse verdict. After #546 lands,
the second slice consumes its shared `projectMembers` declaration over shallow
`case.ts` populations, using each case's own config or the default whole-directory
project. It adds the external-import reach control and closes #835. No second
benchmark Program owner is introduced.


### Native refresh requests and matching provenance (2026-11-18)

#835 names the family, case and record in a shared `refresh requested` line.
The parser and full-check controller use it without a census special case.
Missing or stale rows remain pending; current rows use the existing family
refresh hooks. A current row whose source, recipe, compiler commit and binary
digest match a known clean current pin requests no redundant native run.
Unknown or unpinned compiler provenance still requests refresh: the tree-only
records step can run before build and does not acquire a compiler dependency.
The native recorder receives the green-run pin through its prepared environment.
The ready summary carries the refresh-only run's cost and the fifteen-row
native rederivation time, and names the service/state hunks shared with #841
and #825. This remains the first slice, `Part of #835`.
## Compiler-matched project discovery (11-16)

Issue #798: Program config discovery records the actual pinned native parser's
matched file names and replays the same query through a closed parse-only
session. Raw matching directory observations retain their race and native
claim roles, while selection consumes the matched view. Shared ordinary
directory reads promote before selection, independent of order. Generated
requests reuse the literal config owner and store its recipe, never its
temporary path. Compact selector records carry the role and schema identity.
Compiled programs retain the emitter's nearest-config probes independently
of matching, with queried modules witnessing genuine external ancestor
absences. A positive external owner refuses. Type checks keep their fixed
config and do not acquire an oracle ownership walk.

Acquisition-only observations stay in the live snapshot and are omitted by the
shared selector-role projection. The compact encoding shares two fixed levels
of ordered reference blocks through the same bounded chunk and pool algorithm;
it preserves ordinary role order and multiplicity without raising the file
limit. Both changes have their own schema identity.

## Compiler-matched source fences (11-17)

Issue #798 retains native project queries in the key-scoped source fence.
Structural working changes replay the same query against committed and working
sources, so a stale candidate's old match cannot supply the baseline. Typed
filesystem metadata is replayed separately: observing a directory's identity or
kind does not observe every descendant's membership. Exact byte and alias
paths, declared memberships, Cargo names, the run's own-write ledger and the
HEAD fence retain their independent protections. A staged nonmatching file
passes; a staged matching source and hand dirt on an observed source refuse.

## Matched source deletions use committed alias identities (11-19)

Issue #798 extends the compiler-matched source fences (11-17) to deletion
attribution. Native matching can name a logical alias while Git names its
physical target. The committed base's tree and link blobs bind both names and
intermediate aliases, without consulting live links or the host. Bounded chains
stay within the source; unsupported or outside identities refuse by name.
Retargeting can keep a logical match while replacing a physical source, so the
base identity stays independent of tip aliases. Native matching retains all
extension and pattern authority; raw directory reads remain acquisition guards.

## Reader-context Program capture (11-19)

Issue #798 captures all Programs of one reader and namespace context in one
snapshot transaction. Program callbacks and compiled nearest-config probes keep
their actual answers and union their causes; an ordinary cause promotes a
config-only fact in either order, and conflicting answers refuse. SDK,
dependency and pin facts coalesce only under identical authority. Detached
descriptors are shared within their owner, while different authority and Program
provenance retain separate rows and validation. Native reads still run, and no
Program or capture is cached across snapshots. This removes repeated per-target
facts without dropping the necessary new nearest-config observations. The
separate cost of retaining 57 snapshots remains with #857.

The producer gives merged facts and role bags a canonical order and consumes
snapshots in Cargo inventory order. It also orders key maps independently of
acquisition. The wire codec still preserves its input sequence, and verification
still authenticates the exact producer output. Old repeated and new coalesced
producers select identically and each verify against their own output;
candidate-only duplication or permutation remains a derivation mismatch.

## Stopped exec vectors share the kernel budget (11-19)

The stopped-exec observer uses growing owned storage for argv and environment
under Linux's combined exec string budget and per-string limit. Both buffers
remain live until serialization and are then freed. The protocol module supplies
all native limits and derives the finite frame and row bounds from hex expansion
plus metadata. Raw version 7 and index version 10 retain the larger rows;
historical versions keep their earlier bound. Genuine unreadability remains a
named unavailable child-loader receipt. This removes the fixed 64 KiB vector
limit whose truncation depended on the canonical environment's path lengths.

## The full check's run bound measures progress (11-19)

Approved by the coordinator for #825. On 2026-11-17 the core run at
19bee248e2b0 was held on every step at its wall ceiling of 4412 s, although it
was progressing. It was outranked, as the ledger's ranks and #823's CPU weights
require. One of its steps logged 809 s of execution beside 3,339 s of admission
waits. In #823's contended batch its slice ran 76.8 cpu-s in 982 s, while each
agent load ran about 7,760. The ceiling was a plain wall clock, so it counted
ledger waits and CPU taken by higher ranks as if the run had hung.

The bound now has one owner shared with the step clock (`ProgressBound`,
tooling/gate/step-bound.ts). It splits each interval into declared waits, CPU
lost (cpu.pressure `some`), used time, and stalled time (used time the slice did
not run). The full check holds a run at a stall bound of three times its last
green wall, unchanged, and at a CPU bound of three times its last green
measured CPU. The CPU bound is justified separately: a spinner never stalls,
and outranking lowers CPU per wall second, never in total. IO and memory
pressure are not progress, because an IO hang could excuse itself for ever.

The wall bound and the scope's RuntimeMaxSec are removed. Review found two
liveness gaps, and both are closed:

- A yield to higher-ranked requests excuses the run only while the ledger's
  own decision (`admissionPlan`, shared with `decide`) would admit none of
  them even were the run's reservations and requests to end. Testing each
  request alone was wrong: the queue admits nothing behind a blocked head. A bare excuse for
  being outranked would be circular: a hung holder of memory that a
  higher-ranked request waits on would excuse itself for ever. Its own request
  excuses it only if it could fit were every admitted job to end; one that
  could not waits for memory nobody reserved, which nothing bounds.
- A lifecycle bound in the same owner holds a spinner outside every step's own
  bound: in setup, in the release build, or after the last step. Without it,
  only the CPU bound would hold that spinner, after hours. The runner publishes
  its step starts and finishes (run-lifecycle.ts). Time with no step running
  and no step event, outside the run's own waits and the CPU that higher ranks
  take, is bounded by the stall bound, at least 45 minutes so that a cold
  release build fits. A build outranked for the CPUs is not held for it.

As the coordinator's guard asked, the run's progress receipt is kept live, and
`service.ts --status` names the run's ledger wait (its own request and what is
queued ahead of it, or the request it yields to) and since when.

## Memory stages 1 and 2 start on their own instruments (11-19)

Decided by the coordinator with the owner's assistant, on the owner's request:
memory stages 1 and 2 start once their own instruments exist, beside the
remaining instruments, instead of after all of them
([plan](../../plan.md#foundations-in-order)). Stage 1's target rows already run
nightly and are measured by instruction counts; stage 2 needs the memory
census, whose tool is on main (bd0ac043bd, part of #835); its rows are pending
and are written after landing. None of #838, #839, #836 or the differential
fuzzer (Q-6) gates either stage. The nightly runs from 10-30 to 11-19 show every
memory row flat against ScriptC while the targets of stages 1 and 3 are unmet:
in the 11-19 nightly (run 2026-11-19-ae4898abff47), `sort-objects` was 1.22x
node, `cyclic-churn` 8.75x and `release-acyclic` 2.33x, and the node ratios
swing widely from night to night. Two of stage 1's mechanisms are already built: the count-free sort
(be0ca2e1b7, 10-27) and release specialized by physical layout (1612a840bb,
10-27). Stage 1's first tasks are #876, the sort cost that remains on top of
the count-free sort, and #877, the count inventory; #878 is re-cut from #877's
result.

## Doctest compilation belongs to admitted preparation (11-20)

For #890, the coordinator approved preparing the selected doctest Cargo graph
through the shared compiler build owner with `-- --list`, in the same
`nts-dev` profile and target used by execution. A release build does not prepare
those artifacts. Pinned preparation and landing own this compilation; a direct
selection uses the same admitted owner before step scopes. The preparation
receipt binds working directory, selected crates, profile and target. Cargo's
freshness check validates current inputs and stops at the first non-fresh artifact.
A doctests-only landing retains preparation evidence on its selected doctest row,
without compiler binary identities or an unselected build row. Unselected
doctests perform no preparation. The build's
disk claim includes `nts-dev` and merges with that target's existing claims.

This extends [the existing build lifetime](#pinned-preparation-owns-only-its-build-11-13)
without carrying its reservation into the gate. A scheduled build is itself warm
after pinned preparation, so moving the compile there would only relocate the
reservation mismatch. No reservation formula, measured allowance or runaway
boundary changes.

## Cost telemetry records changes and process sessions (11-20)

For #841 the coordinator approved writing the initial pool snapshot and only
structural changes thereafter. Advancing sample epochs and runner rusage do
not themselves change the pool. All token lifecycle events remain recorded.
Compiler cost sessions append to one file per process with a session key on
every row; readers accept the old per-session format and retain legacy logical
file order when grouping interleaved sessions. The recorded compiler trace
replay compares the complete derived summary exactly.

The [baseline measurement](../841-gate-disk.md) showed that every check file in
one real core run belonged to a different PID, and redundant pool snapshots
were a small part of its disk footprint. The coordinator approved further
worker-owned publication and lossless compressed-stream slices for those
measured causes. Those follow separately from this session-format contract.

## Pool snapshots resynchronize after every state observation (11-20)

Review of #841 found that wait causes consume all events carrying pool state,
including token events. A snapshot is therefore redundant only until another
state-bearing event intervenes. That event invalidates the snapshot comparison,
so a later poll can restore the reader's state even when its snapshot bytes
match an earlier snapshot. The summary reports polling cadence, without
promising periodic raw samples. This refines [the process-session decision](#cost-telemetry-records-changes-and-process-sessions-11-20).
A write failure also poisons the shared process output for every session;
no later record can append to its partial final row.
## Adaptive managed sorting (11-19)

Issue #876 keeps a counted owner of comparator inputs and sorts only uint32
indices. Natural runs, strict descending reversal, stable binary insertion to
minimum runs and powersort merge ordering replace fixed-width merge passes.
The same lowering serves C, LLVM and the JVM. Completed sorts compare the target
prefix with their snapshot before moving references without counts; a changed
prefix takes the counted reconciliation path. A throwing comparator never
commits the permutation. `toSorted` uses its private result as its owner and
applies cycles without another snapshot. The coordinator approved the design
with shuffled, partially ordered and string controls and a galloping comparison.

The matched policy experiment selects minrun normalization at 32, bounds-based
binary insertion, and adaptive galloping. Ordinary cursors use u32 exclusive
ends throughout JavaScript's length domain, independently of the current dense
allocation cap; power coordinates widen to i64. The proof executes the emitter's
arithmetic near both 2³¹ and 2³²−1 without allocating element buffers.

## Typed sort helper methods (11-20)

Adaptive comparator sorts use shared compiler-generated functions for run
detection, insertion, merging and direction/stability-specialized galloping.
Families are keyed by resolved element/callback types, dispatch entry,
argument type, raise mode and substitution; equal contracts reuse one family.
The source caller retains the snapshot, permutation, merge scratch and power
stack. Helpers borrow those inputs and immediately propagate the existing
raise flag to the caller's handler before write-back. Phase boundaries keep
JVM methods under its default huge-method limit; native shipping compilation
may inline the calls. Production VM flags remain unchanged.

## Gate binary pins follow run leases (11-20)

Gate executable retention belongs to `tooling/gate/binary-pins.ts`. Each run
holds a versioned lease bound to its run directory, unique token and process
boot/PID/start identity. Publication and lease acquisition share the same
cache-wide lock as recency, release and pruning; copying and hashing happen
before the lock. Every held folder survives, alongside ten recent unheld
folders. Normal completion, failure and signal release only after resource
drain. A killed process leaves reclamation to proof of its original identity's
departure, never elapsed time. Unknown or invalid ownership protects its folder
and is named by the hourly count. Terminal reports acquire no lease.
The leased cache is the sibling `nts-gate/bin-v2` namespace, so a gate running
historical count-only retention cannot delete its folders. Legacy `bin` folders
are report-only leftovers under their `kept` rule; no age-based sweep owns them.
The bundle identity covers every sorted executable name and SHA-256 pair,
including an nts-only set. Companion-only changes get a new immutable folder.
Compiler provenance retains its own digest; the summary also records bundle
and member digests. Reuse verifies every member after leasing, outside the
lock, and never overwrites a published executable.

## Gate staging names publish ownership atomically (11-20)

Private gate binary staging directories encode a version, complete boot/PID/start
identity and unique token in the name created before any payload bytes. The pin
owner reclaims them under its cache lock only after proving that owner gone and
rechecking the directory name and device/inode. Live preparation is a named
notice; unknown, malformed and earlier anonymous stages remain protected warnings.
One typed diagnostic view supplies both to the count. This completes the killed
publisher lifecycle of [gate binary leases](#gate-binary-pins-follow-run-leases-11-20).

Detected member corruption publishes a versioned diagnostic prepared outside the
cache lock. Neither failed verification nor diagnostic publication refreshes
recency, and count names the diagnostic without hashing executable bytes under
the lock. Malformed and future diagnostic versions are never overwritten or
removed by retention.
## Native loop initialization follows scheduled work (11-20)

The standalone libuv host installs without creating a default loop or handles.
Tasks, timers, pending operations and backend access activate it once. Explicit
loops and GUI adapters remain eager. The runtime transitions only owner-thread
callbacks, leaving the foreign entry, owner query, checkpoint policy, native-loop
accessor and state immutable. Native Node I/O acquires that installed host loop;
Node-API addons retain their explicit hosted-loop fast path. The foreign
queue's mutex publishes a wakeup function after async handle initialization and
signals any inherited queued posts, including those posted while an earlier
detached foreign batch runs. This preserves posts before and during activation
without an activation branch on each completion. Supported dynamic ELF links
place one scoped `--as-needed -lm` after every library input. On the ThinLTO
clang route this retains libm only when live code needs it; non-LTO GCC links
can retain it through dead runtime math references.
Static and Zig links retain their original flags. The measured launch
cost and controls are recorded in [0870](../0870-native-launch.md).

## Math link scoping precedes library inputs (11-21)

The application linker decides scoping once from its initial driver command,
before any library input. The bundled dependency filter and final libm emission
use that same value. A dependency's later `-static` cannot remove both the
plain and scoped math flags. This refines
[the native loop decision](#native-loop-initialization-follows-scheduled-work-11-20):
ThinLTO clang can discard unused libm, while non-LTO GCC can retain it through
dead runtime math references. Initially static drivers and Zig preserve their
original math flags. The regression control varies a pkg-config `Libs` field
by one late `-static` flag.

### Free build profiles have independent reclamation grants (11-21)

Issue #919: a mixed target's unknown sibling cannot veto independently proven
Cargo profiles. Reclaim those profiles under the pool and tree locks, retaining
two compatible warm targets and preserving unknown siblings. Refusals include
reclamation decisions; count reports retained sibling paths and known writers.
Attached cold holds keep their promises until explicit worker detachment.

### A culprit search outranks agents' work (11-21)

Issue #924: on 2026-11-20 and 21 the core culprit search for a red at
e60a93b9b2 ran over six hours, 30 to 45 minutes a probe, because its probes
ranked below four busy agents; `verified` stayed 68 commits behind, records
waited and the nightly benchmark did not start. A new rank, `culprit-search`,
sits between the landing check and agents' work in `tooling/gate/ranks.ts`
(OOM score 200, CPU weight 300). The controller passes it to each probe run
only. A candidate whose own table lacks it is probed at the full check's
rank. Entries at the rank are ledger version 4, so pre-#924 readers fail
closed with a future-version refusal until rebased. It composes with #827
and #829 by rank order, without special cases. It takes effect once
`verified` contains #924, because the controller runs `verified`'s code;
the search that motivated it was not sped up.

### A landing's selection is ledgered at its caller's rank (11-21)

Issue #829: #824's holders census (2026-11-17) found the selector outside the
ledger: a `check.ts --dry-run` unit peaked at 3.1 GiB in the journal, and the
landing service's selection held up to 2.05 GiB unledgered before its gate run
reserved. A dry run at main 8f810b3da3 measured again on 2026-11-21 peaked at
1.9 GiB over 2 min 35 s. Selection now reserves through `reserveJob` under the
stable key `landing-selection`, sized only from its measured history, at the
rank its caller's code names (`tooling/landing/selection-memory.ts`). The
service's selection hands its reservation to the landing build through the
ledger's existing `replaces` takeover, or to the gate run when nothing is
built, as the build already hands to the run. #826 may shrink the peak; this
makes the selection accountable whatever its size.
## 2026-11-15: Check benchmark compile identities at landing (#546)
## 2026-11-16: Check benchmark compile identities at landing (#546)

The compile recorder exposes an identity-only mode before compiler binary,
environment, admission and observation work. One landing tree step compares
resolved benchmark source identities and the unchanged compile-driver key
against compile-scope rows for C, LLVM and JVM. New cells stay pending; stale
source/driver identities and missing recorded cases fail. Compiler source and
binary identities remain provenance and cannot invalidate current rows. The
mode writes no records or counts and invokes no compiler, linker or workload.

The shared project-members owner accepts the literal case member, default config
and include recipe. Discovery delegates to the existing generated-project owner
so an own config takes precedence, .js imports resolve through the real Program,
unimported whole-directory roots remain inputs and compiled runtime assets stay
obligations. The compile producer and diagnostic key sources remain unchanged.

An exact fixtureInput population grant records private data ownership without
acquiring production member Programs for that namespace. It does not apply to
other populations or ungranted contexts. The identity CLI fixture stages first,
then supplies and validates private cases through the exported production recipe.

## Project reads belong to one selection run (11-18)

#546's benchmark member declaration exposed repeated Program acquisition in
selection. Canonical step entries, inferred modules and shell-launched modules
asked the same project questions in separate graph walks. The attribution and
controlled comparisons are retained in
[the selection-cost record](benchmark-identities-selection-cost.md).

The coordinator's final scope decision selected the existing synchronous batch for
the ordinary JS step graph's three description sites. The Rust selector retains
its independent batch. The graph fixes source root, SDK and catalog view;
each query includes the complete request, entry and namespace. Its first use
acquires a fresh real Program, and repeats reuse that scope's detached answer.
No separate frozen-answer wrapper or cross-view cache is retained.
Independent cases are not combined into a population Program: an ambient
declaration from another case can change module resolution. No native module
resolution cache is introduced.

The existing graph batch lifetime also supports adaptive synchronous walks.
The original batch state retains every fence, including negative lookups,
optional presence, directory membership, ownership and parsed-source hashes.
The callback closes when its body returns, before return-value inspection and
validation; escaped readers cannot answer there or after the scope. Query maps
clear on every exit, and the graph still closes its API owners. No extra
snapshot copies or deferred wrapper closures are retained. Separate endpoint
and catalog views never join by a relative config name. Standalone graph
consumers keep their existing fresh-read transactions.

### Core work advancing stale verified shares the culprit-search rank (11-21)

Issue #929 extends [#924's probe rank](#a-culprit-search-outranks-agents-work-11-21)
to the ordinary core run that can restore stale `verified`. Immediately before
`Gate.run`, `tooling/full-check/service.ts`'s `runPart` resolves `verified`,
requires it to be a strict ancestor of the candidate, and promotes only if the
oldest first-parent commit in that range is more than two hours old by Git
committer time and the controller's supplied clock. A recent change after a
quiet spell remains ordinary work. The choice ends with the run and is made
again next time, so a green catch-up returns fresh core work to full-check rank.
Wide runs, records and benchmarks keep full-check rank. No rank or ledger
protocol changes. The [cycle cohort and launch replay](../full-check-stale-verified.md)
state the bound's measured basis and firing frequency. Like #924, this takes
effect only once `verified` contains it: the controller runs `verified`'s code.

### Landing time owns stale-verified age (11-21)

Issue #929 corrects the age source in
[the earlier rank decision](#core-work-advancing-stale-verified-shares-the-culprit-search-rank-11-21).
A commit can be old when it first lands: committer time incorrectly promoted
`78265f88bace` just 55 seconds after its landing. The controller instead takes
the oldest outstanding first-parent commit's landing result `at` from
`queue.ts`'s `landedTimes()`, supplied through `Effects`. A missing record or
invalid time is named and keeps full-check rank; no committer-time fallback
is allowed. The two-hour boundary, strict-ancestor/current/missing verified
guards, per-run rank lifetime and other full-check work's rank remain as stated.
The [corrected replay](../full-check-stale-verified.md) uses landing results
and preserves the earlier raw cohort as evidence. A control commits a branch
three hours ago, lands it now, and requires full-check rank.
## Stored callbacks and rejected message objects (11-21)

#478's reaction-site guard correctly rejects a reaction's result when its
callback throws. Its original landing exposed an unhandled-rejection reporter
that retained the thrown object but could not read its message. The guard and
the stored-callback catch analysis remain.

`Layout::message_field()` owns membership of the fixed string field. C and
LLVM publish its byte offset in the allocation's descriptor; JVM allocation
classes implement the reserved `NtsThrownMessage` protocol. The common uncaught
reporters read this projection from the actual value when no explicit detail
was supplied. There is no separate promise message, getter call or coercion.
The namespace and provider transport changes from 3e8c1cab3 stay out.

The contract is in [errors](../../language/errors.md#decisions); reproduction,
controls and descriptor evidence are in
[the task record](../0478-stored-callbacks-and-catch-roles.md).

## Native PIC interposition (11-21)

#917 reproduces GCC refusing the runtime's `always_inline` helpers in a
`library.native` build under `-fPIC`: the body can be overwritten at link time.
The final version script cannot inform compile-time inlining.

The CLI owns one policy for every nts-owned translation unit in a PIC product,
including the generated program and bundled runtime. It reads predefined macros
from the resolved command once before compiling those units, including wrapper
arguments. GCC receives `-fno-semantic-interposition`; clang's arguments remain
unchanged. A failed probe is a named build failure. Foreign C sources and the
link do not receive the flag. The object cache includes the resulting arguments.

Visibility stays with the linker's published surface. Compile-time hidden
visibility was not chosen because it would require export annotations in
`runtime/c` and generated public declarations; the runtime's current declarations
and exported ABI remain unchanged. GCC's policy allows inlining under the
assumption that an interposed definition preserves semantics, as documented in
[GCC's optimization options](https://gcc.gnu.org/onlinedocs/gcc/Optimize-Options.html#index-fsemantic-interposition).

The contract is in [native](../../targets/native.md#decisions).

### LLVM build driver (11-22)

The LLVM backend compiles IR with the Clang-family driver named by `CC`, including
wrappers around `clang` and `zig cc`. Toolchain selection reuses the resolved
command's predefined-macro identification for both LLVM preflight and PIC policy.
A non-Clang driver refuses before binding generation, compilation or linking,
naming the product, command and supported drivers. `CC` remains authoritative;
substituting a different driver would change its target and argument contract.
A future nts-owned IR compiler would change this requirement.

The contract is in [native](../../targets/native.md#decisions).

## Program transactions produce reader identities once (11-22)

#826 profiled a stale Rust selector record. The canonical graph resolved each
Program request once in its batch, but captured its physical reader identities
again for each Cargo consumer. Program transactions now produce context-free
reader and pin facts once; compiled-program requests also produce the emitter's
nearest-config facts. Graph snapshots compose them with independent reader,
namespace and target provenance, retaining cause unions and rejecting conflicts.
Scope-end answer, match, ownership and population validation remains mandatory.
There is no persistent Program or projection cache, and stale accepted records
still require live projection.

The owed CLI also gives its self-test and requested selection one committed
Rust-source lifetime and trust context. The JS view keeps working bytes and the
Rust view keeps committed bytes. Rendering and running the selection follow
the source fence and cleanup. Independent endpoints retain separate lifetimes.

The contract is in [workflow](../../workflow.md#landing-the-landing-check).

## Exports named like libc functions (11-23)

#972: an addon exporting `error` called glibc's `error(status, errnum, format,
...)` from its own wrapper and recursion, and exited node. The emitted program's
ABI-public definitions had default visibility, so on ELF each was an exported,
preemptible symbol bound by scope order, where libc came first. A library a
host `dlopen`ed lost its own calls the same way, and one a host linked first
took glibc's place for every other object's `error@GLIBC_2.2.5`, because
glibc's loader accepts an unversioned definition for a versioned reference.

`addon.c` now declares the program symbols it reaches inside a hidden
visibility region, so the linker makes them local to the addon from either
backend. A shared library's version script names a version node, the soname
or file name, so its own references require its own version and others'
versioned references skip it; exported names are unchanged. Protected
visibility was measured and rejected: it does not stop the library preempting
others, and a non-PIE host taking an export's address gets pointer inequality
from ld.bfd and `cannot preempt symbol` from lld. Build flags were rejected
because the CLI's addon build was the one that lacked them. musl's loader, and
bionic's before API 23, ignore version names; that case remains open. The
measurements are in
[libc-named-exports-972](../libc-named-exports-972.md).

The contract is in [native](../../targets/native.md#decisions),
[node-addon](../../targets/node-addon.md#decisions) and
[nts-config](../../reference/nts-config.md#what-every-native-library-carries).
## A temporary's disk wait is named, never excused (11-23)

Approved by the coordinator for #942. On 2026-11-21 four culprit-search probes
of ca63c805525a were held at their stall bound, while the hold reason said
only "made no progress outside waits". None of them started test262-llvm. The
run-level oracle dependency capture sat in its own retry loop over a refused
temporary disk admission. That loop was silent and was not a ledger wait.
Records in the runs' folders show it: the probes published no step lifecycle
event and the token pool never admitted a case. One capture call lasted the
whole gate wall and ended held, and the last probe failed inside the disk
capacity's worktree scan. The measurement is in kept scratch
(`~/.cache/nts-scratch/942/cadence.txt`, SHA-256
`0a255cbb131476d7245754cca3cc3fb9e4ad828959679501f3a7ad83d56fd2d4`). It also
shows that when test262-llvm runs, its stall stays far below the bound, so
per-case progress events would move no bound.

`TemporaryAdmission.acquire` is now the only loop that waits for a temporary's
disk, and its single attempt is private. While refused, it records the request
in the disk capacity's waits file. The record holds the owner's birth identity
and cgroup, what is asked, since when, and the holders of the disk: build
promises by tree root and temporary claims by path, with their bytes. The
record is published atomically under the capacity lock, expires once its owner
is proven gone, and is removed on admission or abort. The full check's run
bound reads the wait owned in the run's slice, keeps it in the progress
receipt, and names it with its share of the stall in a held reason. The wait
is not excused, because a build promise held by an idle tree is not bounded
by any other work. Who may hold disk promises and at which rank is #981's.

The contract is in [workflow](../../workflow.md#landing-the-landing-check).

## Uncaught payload handover (11-23)

`nts_uncaught` takes ownership of its thrown argument, as `nts_raise` does.
A landing moves it into `landing->thrown`; the Node-API wrapper converts the
value and releases it exactly once. Argument cleanup owns a separate reference.
An unhandled promise rejection retains its borrowed reason before delivery;
the callback path already takes its owned value from `nts_raise_take`.
The process-exit path need not release the transferred value. Its possible
retain is accepted on that path, including in standalone and JVM programs:
a runtime helper has one ownership convention on every product.

Preparation retains the backend identity beside the product roots. `Func::raises`
is required in each constructor, published from the builder's existing mode,
and preserved by clones and adapters. These metadata additions activate no
new carrying forms or body sharing.

The contracts are in [errors](../../language/errors.md#how-a-throw-travels) and
[Node addons](../../targets/node-addon.md#errors).

## Uncaught messages come from the handed-over value (11-23)

An uncaught throw passes no separately loaded message. The runtime uses #478's
descriptor `message_offset`, or the JVM's existing `NtsThrownMessage` protocol.
Reading a message after erasing the object kept the original reference alive
beside the runtime's reference, and the landing skipped its local release.
The descriptor's fixed string field remains the only message authority: no
getter, conversion, or storage-layout message projection. Slice 1 of #912
includes this ownership change and checks uncaught output on all three
backends as well as the Node-API payload's releases.

## Preparation has no implicit backend (11-23)

Review of #912's foundation found that a default C identity could silently put
JVM preparations on the native path once activation reads it. Both preparation
option constructors and the convenience preparation call require a backend;
neither options type implements `Default`. Table-entry capability is derived
from that backend and the memory provider rather than supplied independently.

Older native ABI fixtures may share prepared C and LLVM bodies while an equality
test over their representative sources and the addon payload source proves every
operation and analysis answer equal, apart from the requested backend identity.
The control covers native providers and open and closed roots. A future native
backend distinction fails this control and requires the fixtures to split.
JVM fixtures prepare their own branches now. The payload fixture prepares once
per emitted backend.

The contract is in [architecture](../../architecture.md#the-pipeline).
## Preparation names the product's uncaught exit (11-23)

The region helper contract distinguishes ownership transfer from escape to a
surviving host. `nts_raise` always records a value for a caller. `nts_uncaught`
ends an ordinary executable or library process, so its owned value need not
escape a region there; a Node-API addon installs a landing and its host resumes,
so the value must escape there.

`EntryUnwind::{Terminal, Resuming}` is therefore required at every preparation
boundary beside Backend, with no Default. The product Shape supplies the fact
once; backend and reachability roots cannot decide it. An ordinary C shared
library with EveryExport roots is terminal. Tests name the product contract,
and raw HIR with no contract cannot license an uncaught helper as region-safe.

The contract is in [architecture](../../architecture.md#the-pipeline).
## Stale core precedes wide with a bounded postponement (11-23)

Approved by the coordinator for #983. The controller chose due wide before
checking whether a due core could advance stale verified. The core's launch
rank could not help until the controller finished wide. Among five retained
wide starts, three blocked a newly due candidate already beyond the stale
bound, for 383.10 minutes of wide execution in total. Including an overdue
held-core retry makes four starts and 440.87 minutes. These candidates could
advance verified if green; their success was not assumed. Follow-up culprit
probes are excluded. The remaining start had a newly due candidate still
inside the stale bound. The read-only measurement joins retained run starts
and completion observations with landing answers; its script is
`~/.cache/nts-scratch/983/measure.py`, and its output is
`~/.cache/nts-scratch/983/measure.log`, SHA-256
`b907ab7fd0630ff176b19e343a760e4dc2e9b9e4429154a45814c2ab88937d35`.

One eligibility owner now serves cycle ordering and fresh launch ranking.
A due stale core displaces owed wide once for its full verified SHA. The
optional state field survives restart, preventing repeated red cores on
moving main from starving wide. A different verified ignores and clears the
field; verified advancement or a wide start clears it. Postponement changes
no start time, gap or nightly idle deadline. Wide then uses the newest
verified. An in-flight run finishes, and current verified keeps the usual
wide slot. The controller runs verified's code, so the new ordering begins
only after verified contains it.

The contract is in [workflow](../../workflow.md#after-landing-the-full-check).

## The corpus comparison is sized per project (11-23)

Approved by the coordinator for #937. On 11-21 one `hir-compare` run held
8.1 GiB for over an hour while using about 300 MiB between corpora, and two
landing proofs waited behind it. There were two causes. A whole-job key reserves its
heaviest moment for the whole run. The one key was also shared by
hand-written scripts of very different size, so the largest of them sized
every run: this tree's history reserved 16.8 GiB from a 13.4 GB sample. One
refusal-diff run over the 29 runtime projects (4 at a time) peaked at
3.24 GB, while one project held 50 MiB to 1.19 GiB (median 597 MiB).

`hir-compare` is now a case-sized key declared in code. Each admission names
one project and reserves that project's own peaks from the case history.
refusal-diff admits each project as its own case. The basis change is a
declaration, so the key's whole-job samples are dropped by name and never
reinterpreted. No file format changed.

On the leased tool's second run (pins 126ef371 to 7a8d566), all 118 case
entries in 76 ledger samples sat at their own forecast. Reservations
averaged 1.53 GiB, where whole-job sizing of the same job holds 3.77 GiB
throughout. The most held at once was 4.55 GiB, when the four largest
projects overlapped, each with its own margin. Cases also queue between
projects: on a busy machine nine of them waited 2,436 s in total, and the run
took 18.8 minutes, against 11.5 for the first. The unwrapped parent's own
high-water mark was 99.5 MiB, under the least live margin of 128 MiB.
Output was byte-identical to the previous tool on both runs, 3,152 lines.
The evidence is in `~/.cache/nts-scratch/937/`: `old.out`, `new1.out` and
`new2.out` (each SHA-256
`98e11c326d0a7a8452800c5ee5791477d2105b25bd4a614439b77dfd6c0b9e02`),
`ledger-samples-run2.jsonl`
(`35fd186655e9d9aad556622fb5ea6f141fc6b9a7679ca5fc589dafa6e01533bc`) and
`measure-per-project.jsonl`
(`7c00e890938439d281dec0b431d0acd69ba6879a52751d0960cc7b95677a7829`).

The contract is in [workflow](../../workflow.md#the-machine).

## A pending whole program declines at its own landing (11-23)

Approved by the coordinator for #980. The full check's core run at 0543c12dd787
red-flagged launch-agree for size-flight-planner and size-json on C, LLVM and
the JVM: "lowering changed what its module evaluation runs". Neither program
regressed. Both have been refused since b1acfe0bc2 added them
([record](../980-launch-rows-born-refused.md)). Their rows
were pending until the records commit 83f0bc8e42 wrote node's answers, and a
pending row used to answer before the whole-program check read its cuts. So
the first red was that records commit's, and the culprit search reverted it.

A whole program's compile-time declines now come before its pending answer,
through one owner used whether or not its row exists. A whole-program row
added with a cut is red at its own landing unless it is listed. size-json is
listed under #886, like startup-builtins, and size-flight-planner under #991.

The contract is in [workflow](../../workflow.md#records).

## Runtime symbols are their product's own (11-23)

Approved by the coordinator for #977. Every nts product links its own copy of
the C runtime, and its definitions had default visibility. An `nts build`
addon, which has no version script, published about 500 runtime symbols beside
its Node-API entry points. With two addons loaded `RTLD_GLOBAL` in one node, 57
of the second one's references bound to the first one's runtime: `nts_alloc`,
`nts_release`, `nts_promise_subscribe` and `nts_desc_string1` among them. A
static archive's runtime entered the dynamic table of any shared object that
linked it in the same way.

`nts_runtime.h` now defines the runtime's visibility once, as
`NTS_RUNTIME_SYMBOLS_BEGIN` and `_END`: hidden on ELF and Mach-O, nothing on
COFF. The header and every runtime source bracket their own declarations and
definitions with it. zmij's source re-includes `<assert.h>`, so it stays
outside the region and takes hidden from its API header inside. No runtime
symbol needed exporting. Hosts reach a product through its published names,
and an addon through the Node-API entry points. A shared library's embedding
API is not exported, and if it ever is, it will carry per-library names
(#978). This replaces the 11-21 position that visibility remains the linker's
published surface. The measurements are in
[runtime-visibility-977](../runtime-visibility-977.md).

The contract is in [native](../../targets/native.md#decisions) and
[node-addon](../../targets/node-addon.md#decisions).

## A step's bound spends no CPU that other work takes (11-24)

Approved by the coordinator for #889. A gate step's execution bound counted
every second outside the runner's declared admission waits. A full-check step
runs at CPU weight 10, so when outranked it spent its bound while it barely
ran. The runner now samples the step slice's `cpu.stat` and `cpu.pressure`
`full` on the bound's 500 ms tick and at the step's end. `ProgressBound`
divides the undeclared time between two samples at the second one. Lost CPU
spends nothing, and declared waits stay exact.

`full` was chosen over `some` by measurement: a self-oversubscribed step had
58% of its time excused under `some` and 15% under `full`. The excuse is a stated
lower bound: the kernel averages a cgroup's stall over the CPUs it was busy
on, so a step spread over several CPUs has roughly a third to a half of its
real loss still counted. It is not scaled by any estimate. The full check's
run bound keeps `some` and under-counts in the same, safe direction. A CPU
bound of the bound times the step's width backs the execution bound, and the
bound has no separate stall limit. The measurements and controls are in
[step-bound-lost-cpu-889](../step-bound-lost-cpu-889.md).

The contract is in [the workflow](../../workflow.md#decisions).

## Composed selectors project within one validation boundary (11-23)

Approved by the coordinator for #857 and #780. A composed Rust selector consumes
each target's complete snapshot into its existing compact roles before visiting
the next target. Its batch owns only the distinct observation answers, authority
descriptors, project matches and physical membership facts required for final
replay. Callback causes and complete target snapshots do not survive solely for
validation. Every captured answer is revalidated before any result is published;
failed scopes release their validation state. Full-snapshot APIs keep their
independent return values and later calls construct fresh transactions.

The role/provenance, mutation, private generated-context, native-owner cleanup and
snapshot-lifetime controls guard the boundary. The measurements and the retained
#761 evidence are in [the record](../857-tooling-retention.md).

The contract is in [workflow](../../workflow.md#landing-the-landing-check).

## Step inference ends before Rust selection (11-24)

Approved by the coordinator for #857. The step-discovery loop alone reuses
its per-module inference snapshots. It clears that cache on success and failure
before entering Rust selection, after every step has consumed its facts. The
final detached graph and its memoized identity remain; a later selector call
reuses that graph without repeating discovery. The lifetime control observes
the actual cache, before the Rust phase, and releases its first completed
snapshot and any failed discovery's snapshot.

The contract is in [workflow](../../workflow.md#decisions), with measured
retainers and the committed-source counterfactual in [the record](../857-tooling-retention.md).

## Keep parser residency until the owner can avoid repeated parsing (11-24)

The coordinator dropped #857's experimental parser retirement when its stop
rule found 223 parser starts and 168 one-source sessions in a partial heavy
entry. The batch and inference lifetime fixes remain. About 770 MB of idle
parser residency is recorded as a remaining holder; #1003 owns its removal
through existing Program ASTs or a measured reuse design, with facts equality
and bounded starts. No native retirement is part of #857.

The evidence is in [the record](../857-tooling-retention.md).
## Missed benchmark nights get the next start (11-24)

Approved by the coordinator for #965. The full-check controller retains an
unmeasured night's overdue state across restarts and unsuccessful attempts.
At the next slot, benchmarks on the newest verified start before another
core, wide or records run. A running run finishes. This orders controller
starts only: a stale-verified core keeps its culprit-search rank and can run
beside the benchmark unit; landing and culprit-search admission retain their
priority. Only a measured record clears the overdue state.

The session asks with-lock for --wait at full-check priority, within its
standing seven-and-a-half-hour observation budget and eight-hour unit guard.
Waiting spends that budget; expiry while waiting records an unmeasured night
and its refusal reason. Refused attempts keep their logs and outcomes, with
the reason and path in status. No separate day-long admission budget is added.

The contract is in [workflow](../../workflow.md#benchmarks).

## Stored due benchmark nights retain their priority (11-24)

Approved by the coordinator for #965. Existing controller state can already
contain a due current night and an unmeasured prior night while lacking the
new overdue marker. The normal state reader infers that missing marker, and
the next ordinary write persists it. This is a reader contract, not a one-off
migration command. Explicit stored values remain authoritative; a measured
prior night does not infer overdue. Future and unknown state versions remain
protected before adoption. This brings the existing starved controller under
the same next-start bound immediately after the change lands.

The contract is in [workflow](../../workflow.md#benchmarks).
## Static libraries read their C symbol prefix (11-24)

Approved by the coordinator for #978. A static archive's unprefixed source
exports entered its host executable's namespace, where `error` could preempt
libc throughout the process. The documented `prefix` field was never parsed.

Static products now resolve `prefix`, defaulting to their product name escaped
as a C identifier, before
emission. SourceSymbols freezes `<prefix>_<C name>` for public source functions
and globals, including the module initializer and retained sibling exports.
Both native backends, the C header and the publication list consume those
names; the load-time constructor calls the same frozen initializer. Invalid
explicit prefixes refuse with their value: the namespace must be a nonempty C identifier
outside `__nts_` and `_` followed by an uppercase letter. Raw emit commands,
apps, executables, addons and shared libraries keep their current names.
The shared-library policy is tracked separately in #1005.

The default normalizes nonidentifier characters to `_`, escapes an empty name,
an invalid initial character or a reserved namespace with `product_`, then
applies the C keyword/header escaping. `probe-llvm` and `probe_llvm` both give
`probe_llvm`; the mapping is deliberately not injective, and an explicit
prefix distinguishes products whose defaults collide.

The regression builds default and explicit prefixes on C and LLVM, inspects
the archive with nm, links a host through the generated header, compares the
library's `error`/`throwError` pair and exported state with node, and observes
libc's `error()` from both that host and another library. Host-owned helper
names coexist with the archive's source functions.

The contract is in [nts-config](../../reference/nts-config.md#decisions).

## C prefixes are identifier fragments (11-24)

Approved by the coordinator for #978. This supersedes the keyword/header
escaping and standalone-identifier validation in the earlier
[static-library prefix decision](#static-libraries-read-their-c-symbol-prefix-11-24).
A prefix is always followed by `_` and a name; it is never a standalone symbol.
Both explicit and default prefixes therefore use the same ASCII fragment
rule, `[A-Za-z_][A-Za-z0-9_]*`, with the reserved-namespace guards. `main` and
keyword fragments such as `int` are valid. A product named `int` gives
`int_error`, as an explicit `int` would. Default punctuation normalization and
the `product_` escape for an empty name, an invalid first character or a
reserved namespace remain unchanged. Unit controls cover `main` and `int` in
both routes, and the C/LLVM host regression uses them as explicit prefixes.

The contract is in [nts-config](../../reference/nts-config.md#decisions).

## Native prefix fragments reserve the runtime namespace and separator (11-24)

Review of #978 found that a prefix fragment must reserve namespaces after its
separating underscore is included. `nts` and `nts_*` can otherwise name runtime
symbols such as `nts_checkpoint`, `nts_release` and `nts_str_slice`; `_` can
produce `__error`. The fragment owner now refuses explicit `nts`, `nts_*`, `_`,
`__*` and `_` followed by uppercase, with the value in the refusal. Defaults
escape these fragments with `product_`, through the same rule. `main` and `int`
remain valid fragments. Unit and CLI controls cover explicit refusals and
escaped defaults, with runtime-colliding source exports linked on C and LLVM.

The brownfield SDK config uses `prefix: "acme"` for both native library kinds,
expressing the added `_` separator; shared-library emission remains #1005.
The contract is in [nts-config](../../reference/nts-config.md#decisions).

## Run temporary lifetime (11-23)

Issue #841 slice (b). The approved owner removes an authenticated run temporary
on every terminal outcome, after worker, resolution helper, scope and admission
drain. A systemd-owned backstop binds the creating unit and invocation and
runs its post-stop hook after it stops. Acquisition joins activation before
payload readiness, including when a later stop interrupts startup. The run token and the directory and parent device/inode
identities authenticate removal; a mismatch or live holder refuses by name.
Every removal reports its run, path and allocated bytes. No historical scan
receives a deletion grant.

Failed inputs, stderr, reproducers and existing cores retain relative paths
beside the run logs, with a mapping manifest. The per-run limits are 64 MiB
and 4,096 files, with explicit cap diagnostics. Only authenticated dependency image
payloads are excluded; capture stderr and failure metadata remain. Core dumps remain disabled. Backstop
shutdown is requested without a synchronous wait behind the creating unit's
own stop order; a completed receipt makes the later callback idempotent.
Diagnostic copies stage inside the authenticated temporary, with a flushed
manifest and directory identity in the receipt before atomic publication.
The backstop resumes interrupted copying or publication; replacements refuse
removal, and incomplete copies never become retained evidence.
Process and unit ownership share the complete HostObservations capability.
Production uses the existing live guards; fixtures explicitly supply their
unit inventory and process view. Missing or malformed observations refuse by
name. Only the temporary closer adopts this unit observation in this slice.
The observation owner returns typed live or fixed data without importing the
reclamation owner. The closer alone applies its existing unit guards, so
resource observations do not add reclamation dependencies to every consumer.

The contract is in [workflow](../../workflow.md#the-machine).

## Prepared run temporaries are adopted by identity (11-24)

An older landing service or verified full-check controller may prepare a run's
temporary before its candidate lifetime owner starts. Adoption authenticates
the owned physical `run/tmp`, its parent and device/inode identities, and the
absence of an existing lifetime receipt. The owner takes the whole directory,
including setup and compiler scratch. Its contents do not decide adoption;
the normal holder, identity and diagnostic guards govern terminal disposal.

The compatibility path retires once both services and the verified controller
run the #841 lifetime-owning code. Follow-up #1009 tracks that removal.
The contract is in [workflow](../../workflow.md#the-machine).

## Prepared temporary adoption is a landing-service handoff (11-25)

This corrects the route attribution and retirement condition in
[Prepared run temporaries are adopted by identity (11-24)](#prepared-run-temporaries-are-adopted-by-identity-11-24).
The demonstrated adopting route is the older landing service's direct runner
handoff. The verified full-check controller's measured `pinnedGate` route
instead disposes its setup temporary and creates a fresh candidate lifetime.
The v11 control observed no adoption and does not prove that controller
handing a populated root to the adoption path. Its fresh-lifetime cleanup
facts remain valid; the distinction is recorded in
[the slice evidence](../841-gate-disk.md).

Identity-based adoption and its disposal guards are unchanged. Follow-up
#1009 removes the compatibility path once the landing service runs the #841
lifetime-owning launcher and no pre-lifetime landing service can invoke the
direct runner with a prepared root. Both facts must be proved at deletion;
the verified-controller route is outside that condition.
The contract is in [workflow](../../workflow.md#the-machine).
## Pool transactions publish state, never scan trees (11-24)

Approved by the coordinator for #1013. The shared pool and disk-capacity lock
protects authoritative generation, claim and intent publication. Allocation,
Git, unit/process ownership, checkout moves, payload deletion and reclamation
log finalization run outside it. Admission prepares an observation without the
lock and compares its monotonic generation before publication, so restoring
old bytes cannot validate an intervening mutation. Reclamation intents and
resource fences exclude conflicting ownership until detachment. Pool work
retains old and prospective promises under a separate nonwaiting owner.

Current-transaction sidecars are advisory: complete temporary-file publication,
holder birth checks, and unknown/stale diagnostics on damage or mismatch. They
never grant ownership or decide a verdict. Structural controls use supplied
clocks and event order; real lock-wait counterfactuals remain private scratch.

The contract is in [workflow](../../workflow.md#the-machine).

## Disk-held refusals distinguish bytes from target ownership (11-24)

Approved by the coordinator for #1013, refining the pool-transaction decision.
A disk-held refusal is a discriminated union. A `shortfall` carries strictly
positive byte figures satisfying the capacity equation; `target-fenced`
carries the intent token, target and holder birth identity with no byte figures.
Encoders and decoders reject mixed records and unknown variants by name.
Both variants use the existing disk-held queue route. Readiness rechecks live
capacity and intents, and status renders the variant it observed. A refused
attempt publishes no claim and does not advance the capacity generation.

The contract is in [workflow](../../workflow.md#the-machine).


## Claim release precedes its timing failure (11-24)

Approved by the coordinator for #1013. A required clock failure cannot prevent
claim removal: release transactions complete their authoritative mutation and
unlock, then raise the original named observation error. They substitute no
clock and report no invented duration. Capture, admission and intent creation
still refuse before mutation if their initial clock observation fails. Fixtures
release their leases before removing the supplied observation capability.

The contract is in [workflow](../../workflow.md#the-machine).


## Mixed owners commit detachment atomically (11-24)

Approved by the coordinator for #1013 after identifying the interval between
validation and an outside-lock move. Claims and worker presence retain schema
v1, so main's code and older trees keep reading and writing the same promises.
The separate capacity generation is supplemented by immutable claim-publication
receipts and bounded Git/registration/ref/presence receipts. The old and new
writers share the pool lock at the detach commit: revalidate, rename the output,
update the two small checkout linking files where applicable, and publish a
pre-rendered durable detach record. Scans, Git commands, permissions, deletion
and log finalization stay outside. A later admission acts on a fresh target;
a changed preparation is cancelled and repeated. No global protocol activation
or presence-schema fence is needed.

The contract is in [workflow](../../workflow.md#the-machine); the bounded
receipt owner is `tooling/gate/disk-preparation.ts`.


## A pool operation pins its tree through publication (11-24)

Approved by the coordinator for #1013. A short shared-lock transaction opens a
directory descriptor before outside-lock Git work and holds it through lease,
presence and input publication. Main's existing process-user rule observes
this pin and refuses concurrent reset. An operation's ownership observations
ignore exactly its own PID/birth/descriptor capability, continuing to other
FDs of that same process. Every exit closes it, and the kernel closes it on
process death. A prospective slot's empty placeholder is removed only with
its created identity and a final atomic emptiness check.

The contract is in [workflow](../../workflow.md#the-machine); the kernel
capability owner is `tooling/landing/tree-pin.ts`.


## Pool preparation validates every registered lease (11-25)

Approved by the coordinator for #1013. A pool operation fences only its selected
tree; old and prospective leases remain capacity protection without fencing
unrelated targets. A legacy take may publish a Git lease without a claim or
capacity generation, so preparation receipts cover every registered pool tree,
including free slots. Capture and recheck read the shallow worktree registration
namespace and its small gitdir, HEAD and optional locked files under the shared
lock, comparing names, targets and inode identities. Per-tree HEAD/ref/presence
receipts complete validation. Any mismatch cancels and retries; no checkout
traversal or Git subprocess runs in that transaction.

Only changed claims, intents or leases advance the generation. Pin publication,
placeholder retirement and duplicate releases/protections do not. Preparation
rows expose attempts, retries, invalidation causes and elapsed time while churn
continues. The disk-held reader normalizes main's exact kind-less v1 shortfall
row before consuming or storing it, while malformed, mixed and unknown variants
still refuse by name. This preserves queued retry entries across service restart.

The contract is in [workflow](../../workflow.md#the-machine); owners are
`tooling/gate/disk-capacity.ts`, `disk-preparation.ts`, `disk-transaction.ts`,
`tooling/landing/pool.ts`, `tooling/differential/command-entry/instrument.ts`
and `tooling/gate/step-result.ts`.


## Capacity receipts tolerate Git initialization and observe lease identity (11-25)

The second review of #1013 found that complete-only registration parsing made
unrelated partial Git registrations fail every pool admission, while full
all-tree receipts retried on ordinary index and input changes. Registration
capture now records missing files and disappearing entries as values, so changes
cancel and retry. Stable missing/empty gitdir entries name no lease, matching
Git's worktree listing. No shared registration repair or prune is performed.

Other trees contribute lease-defining metadata only; their directory sizes,
index and build inputs cannot invalidate an admission. Captured registrations
supply their admin paths even while a new checkout's Git pointer is empty,
retaining HEAD/ref validation through that initialization window. The request and reclaim
candidate retain full provenance receipts. HEAD/ref, landed ref, presence and
namespace identity still invalidate preparations across legacy writes.

The contract is in [workflow](../../workflow.md#the-machine); the receipt owner
is `tooling/gate/disk-preparation.ts`, selected by `disk-capacity.ts`.

An identified pool lease whose HEAD is incomplete invalidates preparation until
its identity can be observed. This differs from an unidentified stable entry
with no usable gitdir, which names no lease and cannot hold pool admission.


## Stable broken HEADs are capacity observations (11-25)

The third review of #1013 corrects the preceding entry's incomplete-HEAD rule.
A stable empty/missing HEAD or unparsable ref is an observed value, not evidence
of a read race. Its receipt compares by equality and names no lease, matching
Git's listing and activeLeases. Later HEAD publication changes the bytes and
invalidates the preparation once. Only a disappearing entry or a real read race
marks a receipt intrinsically unstable. Candidate/request provenance retains its
existing refusal for a missing or invalid HEAD.

Persistent-state controls cover snapshot, temporary admission, build admission
and readiness, using transaction counts rather than elapsed time; the existing
completes-during-preparation control remains. The contract is in
[workflow](../../workflow.md#the-machine); the owner is
`tooling/gate/disk-preparation.ts`.


## Service incremental state is retained by builds (11-25)

#1022. On 11-25 the landing target held 29 GB of `nts-dev/incremental` in 1,031
crate directories and 7.6 GiB of `clippy/debug/incremental` in 1,139, the
full check's 10.2 and 2.4 GiB; one generation of current units is about 61
directories (2.3 GiB with one session each). rustc keys each unit's directory
by its StableCrateId and collects only inside it; cargo 1.99 has no target-dir
collector, so orphans from metadata changes accumulate. The current set cannot
be read back from fingerprints or artifacts, so retention is least-recently
used, counted in compiling builds (20), holding cargo's profile locks, with
each session's rustc lock taken before removal, rustc's own collection rule.
The bound in the count makes a stopped retention red. Pool trees and pins are
out of scope. The contract is in [workflow](../../workflow.md#the-machine); the
owner is `tooling/gate/incremental-retention.ts`. Measurement:
`~/.cache/nts-scratch/1022/measurement-20261125.md`.


## Gate disk deletion policies (11-25)

#841 slice (d). The owner approved older green raw-cost deletion on 2026-11-20:
keep the newest three completed runs and every red, held, unfinished or unknown
run; prune only `costs/` after complete `summary.json.case_costs` exists, keeping
summaries and logs. All targets declared in `tooling/full-check/keep.json`,
including pins, hand gates, records and benchmarks, join the existing guarded
obsolete-profile reclamation, judged against their own trees' generations.

On 2026-11-25 the owner answered Signalbox question
`disk-warm-trees-20261125`: retain **one** compatible warm free tree under disk
pressure, with two retained during ordinary idle upkeep. The same day's owner
decision authorizes deletion of leftover compiler-test and interop scratch in
clean free trees. Writers now own `target/test-scratch` and `target/interop`;
the inventory declares those roots and names `compiler/test-support/scratch.rs`
and `tooling/gate/all.sh`. Explicit custom fixture parents outside target and
scoped test scratch retain their existing lifetimes. The source guard rejects
raw top-level compiler scratch paths. A temporary `legacy-scratch` removal kind
covers the old declared compiler namespaces and `interop-*` only in free trees;
remove this migration once no free tree carries the old layout. Unknown siblings
and held/service scratch remain protected. The workflow's machine contract
states these policies; all removals retain identity, locks, claims and live
process/unit guards. No node compile-cache policy changes.


## Pin reclamation shares the writer mutex (11-25)

#841 slice (d). The coordinator approved taking the pin writer's existing
`withBuildLock` with zero wait around reclamation of its declared target.
`keep.json` records the lock path and its owner beside the target mapping;
no second mutex and no pin writer behavior change is introduced. Acquisition
is outside the pool transaction. A held lock keeps the candidate by name,
and a focused control proves both refusal and later removal under that same
owner lock. This closes the idle gap between pin writer child commands where
process and unit path observations alone might see no user.


## Standalone interop uses the declared scratch root (11-25)

#841 slice (d). The owner-root rule also covers interop projects invoked
outside the gate dispatcher. Their standalone writer defaults and verifier
reader defaults use `target/interop/<project>`, preserving an explicitly
supplied output argument. The source drift control inspects both writers and
readers, so a new legacy default cannot keep the migration alive silently.
The native-buffer README follows the same output location. Scenario logic
is unchanged.


## Legacy scratch retirement includes held trees and trash (11-25)

Clarification of #841's gate disk deletion entry: deletion is limited to clean
free pool trees, while retirement waits until **every** pool tree, held trees
included, is free of the old layout and no `legacy-scratch` trash entry remains.
The earlier wording about no free tree carrying it was too narrow: a held tree
can become free later, and an interrupted detachment still owes its drain.


## Pin mutex is a small shared owner (11-25)

#841 clarification of "Pin reclamation shares the writer mutex" above. The
coordinator approved extracting the existing mutex and its holder-liveness
helper into `tooling/conformance/pin-lock.ts`. `pin.ts` uses and re-exports the
same `PINS` and `withBuildLock` API, with its production defaults and diagnostic
preserved; the reclaimer imports that small owner. `keep.json` names
`pin-lock.ts` as the lock owner and `pin.ts` remains its writer user. There is
one mutex implementation. Wall time is supplied by `HostObservations.wallNow`,
with the reclaimer forwarding its existing capability; production retains the
same wall clock and fixtures own their observations. No clock-debt allowance
was added. Importing the whole builder had unnecessarily pulled build/linker
inputs into every gate environment and exposed its legacy type diagnostics.


## Gate disk inventory stays bounded and quiet (11-25)

2026-11-25, #841 review of bf9906ee. Raw-cost roots come only from `runs`
rules and logs explicitly marked `gateRunRoot` in `keep.json`; `nts-inner`
is not a run root. Non-run files, absent summaries and absent raw payloads
are routine keeps; collector, identity, terminal and reader refusals remain
visible. The count reserves measured memory through the existing ledger.
Summary JSON is validated and hashed in bounded chunks, retaining only fixed
decision facts; the final guard hashes bytes without a second parse. Runs
with neither costs nor a detach receipt are skipped before summary reads;
ranking the remaining completed runs preserves at least the newest three
overall, possibly retaining additional older raw evidence.

Cargo recreates `target/tmp` for integration-test builds: it is Cargo metadata,
not legacy compiler scratch, and cannot delay legacy-layout retirement.
Pin wait bounds and unchanged pidless-lock grace use the monotonic capability,
with wall time still recognising old pidless locks immediately. A fixture that
freezes monotonic time must advance it for a positive wait, or use wait zero.
There remains one pin mutex and no change to pin writer paths or output.


## Known red raw-cost keeps are routine (11-25)

2026-11-25, #841 review of a5e9928b. Once the terminal lifecycle/measurement
and a known summary schema/verdict are readable, red is a routine non-green
policy keep even after interruption or cleanup failure. The implementation at
2ded90cd incorrectly let interrupted/cleanup-failed reds with valid timestamps
occupy the completed window. The original statement that this was unchanged
was wrong; the completed-window correction below restores their exclusion.
Only normally completed reds count; a red without an ordering timestamp is
also routinely kept outside that ordering. Green interruption/incomplete cleanup,
unknown/unreadable verdicts, and lifecycle/hold refusals remain visible. Every
such run keeps its raw evidence. The earlier inventory's interruption/cleanup
refusals included closed red runs; describing them as unfinished was incorrect.

The memory reservation deliberately covers all hourly count upkeep at
full-check rank. Pool upkeep, the aged-scratch sweep and stray-slice stopping
may wait behind higher-rank ledger work. Pressure reclamation has its separate
DiskCapacity route and does not depend on the hourly timer being admitted.


## Red policy keeps preserve the completed window (11-25)

2026-11-25, #841 review of 2ded90cd. Routine classification must not widen the
set of completed runs used by raw-cost retention. Interrupted/cleanup-failed
reds are routine keeps outside the ordering, matching the behavior before the
classification fix. Normally completed reds with valid timestamps still count.
The prior implementation and its inverted ordering test could delete green
raw evidence early; the record and the earlier decision description now name
that mistake explicitly. The new controls preserve green D behind three newer
stopped reds, plus individual completion-failure arms and a normal-red control.
## Q-6 names the compiled program generators (11-25)

#1040, under #550. Q-6 is `fuzz-expressions.mjs` plus
`fuzz-statements.mjs`, sharing `fuzz-runtime.mjs`: node supplies scalar values
that assertions check after `emit-c`, C compilation and execution. Its current
route covers C only. The deep-equality and timer fuzzers execute TypeScript
runtime code under node; `differential-*` generates module API inputs. These
remain separate instruments. The contract and its gaps are in
[conformance](../../conformance/README.md#decisions); the
[inventory](../q6-generator-inventory.md) records grammar, oracle, verdict,
reduction and routing gaps as input to #1041.

## Q-6 inventory includes the deterministic program sweep (11-25)

#1040 review extends the preceding Q-6 inventory: `tooling/sweep/sweep.mjs`
generates a fixed cross-product program compared with node on C and the JVM
through the shared differential harness. It complements Q-6's seeded
expression/statement fuzzers. Its existing JVM route is part of the inventory
for #1041. The inventory also distinguishes the harness's per-function
argument pools from source generation. The current contract is in
[conformance](../../conformance/README.md#decisions); the
[inventory](../q6-generator-inventory.md) names the concrete C/JVM routes.
## An executable's command line (11-25)

#871, approved by the coordinator. A compiled executable's `process.argv`,
`argv0` and `execArgv` follow node's single-executable rule: node's
`FixupArgsForSEA` (src/node_sea.cc) repeats `argv[0]` in slot 1, and
`patchProcessObject` (lib/internal/process/pre_execution.js) then sets slot 0
to `execPath` and, called with `expandArgv1` false by the embedding entry,
leaves slot 1 as invoked. The runtime captures `main`'s `argc` and `argv`
(`nts_command_line_capture`); the TypeScript surface waits for the
`node:process` provider (builtins stage 9), so `process.argv` stays NTS1100.
The contract is in [native](../../targets/native.md#products).

## Typed JSON.parse on C and LLVM (11-26)

#1037, design approved by the coordinator. `JSON.parse(text) as T` with `T` a
plain object type is one boundary decision (`typed_parse`) that cast-face
collection, assertion lowering and synchronous effects read; a generated reader
per type walks a tape from a scan that checks the whole text first, so a
`SyntaxError` (V8's text word for word) precedes any path `TypeError`. A parse
whose objects' key order or undeclared keys the program can observe is refused
by name, conservatively wherever the type does not decide (generic, indexed,
erased operands, exports, native calls, erased stores), until #650's key-order
part keeps them. simdjson's stage 1 for ASCII text lands as a second slice.
The contract is in [JSON](../../foundations/json.md#decisions).

## Runner-owned compiler cost publication (11-26)

For #841 slice (e), the coordinator approved the runner as the sole check-stream
writer, using `durableRecordStream` with gzip immediately. Standalone compiler
processes make process-local aggregation ineffective at reducing files. A separate
Unix telemetry socket preserves the existing policy broker. A random per-step
publication capability is its authority; claimed PID scope membership is a
consistency check, not authenticated identity. A proposed SO_PEERCRED requirement
was withdrawn before implementation because it would add a native addon to each
run without a justified threat model.

Completed phase rows use nonblocking sends and a bounded queue so aborts retain
sent phases without blocking a measured region. Only the last active total's
completion permits a blocking flush. Acceptance, acknowledgement, drain and peer
closure end the waits without local wall deadlines; ordinary step stall and
process bounds cover a runner which hangs. The runner drains after scope reap,
names leftover open connections without a wall deadline, and joins durable gzip
publication before summary derivation. Readers preserve the complete legacy
summary, including floating-point values and case ordering.

Review of slice (e) excludes enclosing compiler telemetry from tooling fixture
handoffs. The file worker revokes its directory, channel and capability before
relabelling the diagnostic step; private fixture observations remain explicit.
Synthetic checks therefore cannot publish into the enclosing run or silently
use its directory for the legacy writer. Publication queue exhaustion and write
failure reject the durable producer and prevent a final rename, rather than
leaving a valid gzip prefix that later readers could mistake for complete data.

Sign-off review replaces the publication-queue exhaustion verdict with socket
backpressure. Slow storage must not fail a run's telemetry. Before admitting a
row would cross 8 MiB of pending appends, the runner pauses every producer;
after joining the writes below the 4 MiB low-water mark it resumes them. Complete
frames held at EOF remain owned until admitted, and reap joins successive
batches without a wall deadline. Actual write failures still poison publication
and release paused producers so their final flush can end. Compiler-side bounded
queue loss remains a named session error, never a reason to abort other sessions'
publication.

## A worker detach is a durable request (11-26)

A parked task can outlive its pane through its own build units. Rejecting
its detach until those owners end let a host exhaust retries and leave an
attached promise indefinitely. `pool.ts detach` instead publishes a v2
`detach-pending` request bound to branch and physical tree identity, with
request UUID, timestamp and requester birth identity. It exits zero once
that request or completed detach is durable; otherwise it fails visibly.

Pending releases only the unused pool build promise. Live build and temporary
claims remain counted; pending grants no output reclamation. Upkeep completes
the same request only after process, unit, claim and resource guards certify
absence. The request survives its requester's exit. Resume restores its
promise through admission and cancels the pending request; publication
receipts prevent stale observations from detaching resumed workers.
Pending resume does not wait for a builder's resource lock: pending grants
no reclamation, and the pool operation owner serializes resume with upkeep.
Completed detaches and landed holds retain the resource-lock guard.
Readers accept v1, writers use v2, and unknown or mismatched records stay
protected. A plain branch switch without presence publication is diagnosed
by name, never repaired by a reader. The host's terminal-effect handling is
owned outside nts.

## Closed issue scratch is pruned to its citations (11-27)

Owner decision 2026-11-26 (Signalbox scratch-prune-closed-cited-20261126):
"Yes: prune the six closed issues' scratch to cited files (dry run first)".
The six were #916, #900, #798, #760, #702 and #728, about 80 GB, with the
disk at 43-56 GB free against the gate's 40 GiB floor. The coordinator
approved #1078's design on 11-27:
- The folder root is an anchor, not a directory citation.
- A cited subdirectory stays whole, `900/guard-experiment/` included;
  narrowing it is the owner's call.
- A directly cited manifest's digest bindings are followed one hop within
  the folder.
- The review of the first candidate added a fifth form, the citation by
  content: a record digest keeps any file of the folder with that SHA-256.
  It also added link-count-aware removal of hard links.
- The second review added linked companion files to the citing records,
  one hop. A record can give its digests in a file it links that never
  names the folder: #728's typescript.json gives the digests of two captures.
  The dry run also gained an informational list of removed files whose digest
  any committed file gives.

Pruning stays a hand-run tool on issues named by number. It is not a sweep
kind of the full check.


## Semantic benchmark identities and visible own-best coverage (11-25)

2026-11-25, #1032. Workload identity is an explicit validated semantic encoding,
independent of producer field order and the presence of default values. The
omitted or Returned answer retains the original synchronous encoding; Promised
has a distinct identity. Unknown fields and answer values refuse until their
identity semantics are decided. New observations retain the workload declaration.

Own-best coverage is established/total per backend over current verified,
rankable backend/comparator rows. At least one compatible prior comparison
establishes a row. Coverage below 80% is red; no eligible rows is unavailable.
The nightly reader reports missing, red or unavailable coverage independently
of slower rows, and status preserves the per-backend counts.

The owner approved migrating the published 11-24 record through Signalbox
question 1032-record-migration ("Yes, migrate the 11-24 record"). The 11-26
and 11-27 records, published by the unfixed function before the fix landed,
are migrated the same way (Signalbox bench-identity-migration-1032-20261127). The migration
recomputes identities from journal-derived workload declarations and the
record's original source captures, checks the original identities and matching
journal captures, and re-renders the report. The immutability checker permits
only the exact original/replacement blob transition recorded in its ledger.
## A step's own disk wait spends no execution time (11-27)

Issue #761, the coordinator's decision on review: a step whose own process
waits for a temporary's disk (`TemporaryAdmission.acquire`, the one waiting
owner) spends none of its execution bound while the wait is recorded, fixed
steps included; an elastic step's case holding a token still spends it. The
runner reads the recorded waits and takes the one whose process runs in the
step's slice. The CPU bound still counts all CPU, so a step that spins while
it waits is still stopped, and a landing's ceiling and the full check's run
bound still spend the wait's time: a temporary's disk wait stays named, never
excused, at the run's level. The rust-inputs step's 12 GiB capture claim had
held its wide runs inside its own 5400 s bound on a machine near the floor.

## Fixed steps reserve memory by phase (11-27)

For #1074, the coordinator approved ordered memory phases owned by the gate
runner. The runner keeps the whole-step forecast while a phase has no memory
history. A measured phase uses its own recent cgroup charge peaks. The next
phase can proceed after any growth is admitted and the runner verifies the
kernel bounds. The smaller grant returns obsolete bytes through the existing
locked ledger shrink. The step keeps its disk lease and overall execution
budget. A kernel kill at a phase's runaway bound is memory pressure.
## Disk admission is statfs against a floor (11-28)

For #1137 (tooling sprint card D), the coordinator approved replacing the disk
capacity equation (statfs free less a 40 GiB floor, every attached unlanded
tree's measured cold-build promise and every temporary claim) with statfs free
against a per-filesystem floor alone. The equation held 28 runs for 231 min in
5.4 days while statfs showed room, and a culprit probe at 0cd07c4baf18 waited
with 59.9 GiB free under 35.5 GiB of phantom promises: its older presence
reader took version-2 records for attached cold builds. The floors and
watermarks are per filesystem (root: floor 40 GiB, reclaim below 52 GiB up to
64 GiB; the low watermark is one real cold target, 12.8 GB, above the floor).
Builds and temporaries wait below the floor instead of refusing, and the
landing service starts no run there. Presence keeps only who holds a tree, in
the version-1 shape every reader since 11-20 parses; probes from before 11-20
read the pool path #1139 moves. ENOSPC counts only an error's structure or a
process's own error output, and is retried once after readmission, then held
by name; a test that prints the strerror text cannot loop. The run.mjs step
disk sizing and its log classification follow card C's run.mjs change.

### 2026-11-28 — Step disk sizing deleted; ENOSPC by output takes its verdict (#1137 slice 2)

After card C's run.mjs change landed, the coordinator approved deleting the
gate runner's per-step disk sizing: the claim bytes, measured and unmeasured
peaks, the 1.25 margin, the per-step look time (#1155's flaky test went with
it) and the stop for a temporary that outgrew its claim. A step's temporary
is admitted by paced statfs alone; old scheduling histories' disk peaks are
read past and dropped on the next write. A failure with no instrument is
disk-full only when the tail of its own output carries the strerror text. It
runs again once after readmission; a second disk-full known only from text
takes the verdict it failed with, and a second known from an errno is held by
name. The full check reads a text-only disk-full as the verdict it failed with
at once: it measures a red again at the tip and the last green before acting,
and holding it would hold a deterministic failure that prints the text for
ever (review of 366524af83). The bare token `ENOSPC` is no evidence; test
names and assertions carry it. A refused step reads statfs again before it is
weighed for slots or memory, so it withholds nothing (deab31e322's property,
kept without the look time). The landing's disk-held answer names the statfs reading (`diskHold`)
in place of the shortfall row, and the `disk-capacity` instrument kind and its
readers are gone. "Disk-held refusals distinguish bytes from target ownership"
and "Pool preparation validates every registered lease" are retired, pointing
at the statfs entry above.

### 2026-11-28 — Leaf decrements do not poll collection (#1049 review)

The earlier #1049 consuming-string audit missed a collector poll in
`nts_release_counted` after a shared string decrement. A collection deferred
inside a region can release unrelated foreign handles and run program code.
The surviving-count slow path now buffers and polls only cyclic descriptors,
matching `nts_release`'s inline path. String retirement remains leaf cleanup,
so the approved seven-helper `CONSUMES_STRING` contract remains shared by
ownership, slots, bounds and placement. Due roots wait for a new cyclic
candidate, checkpoint or explicit collection; non-cyclic decrements add no roots.
Native controls cover all seven appends, foreign finalization, a long leaf-only
loop and both checkpoint and cyclic-release service. The coordinator approved
this runtime correction and removal of the four temporary red control and
restoration commits; their cited refs remain scratch provenance.

## A landing stops at its first red step; a refused step is rerun (11-28)

For #1143 (tooling sprint change 4), the coordinator approved two changes to
the landing check. A landing runs the gate fail-fast: the first FAIL cancels
the remaining steps, each running scope killed and drained within the step
drain bound, and the refusal names the failing step and the cancelled ones.
Measured before: red runs kept running after the failure was known, about
260 minutes over 12 runs, one ending 32 minutes after its first red. The full
check keeps running every step, so culprit search still sees every red. A
cancellation for any other reason is named in words, where it had printed
`[object Object]`.

`check.ts <commit> --here` replayed the landing in the agent's tree, with a
checkout, installation parking and restore receipts of its own: a second
landing path that cost about 870 minutes of worker wall a day (211 runs
against 101 landings), 14 of them held with an unreadable reason and 10
missing `JAVA_HOME` or `ANDROID_HOME` inside an agent's unit. It is replaced
by `check.ts rerun <id> --step <name>`, which runs one step of the refused
landing at the caller's HEAD with the landing's recorded host environment,
narrowing and ceiling, and never lands anything. No restore receipt was on
disk when the replay was deleted.

## Doctests do not need the build (11-29)

For #934, the coordinator approved dropping `needs: ["build"]` from the
`doctests` step. #890 had replaced `after` with `needs` when it moved doctest
compilation into admitted preparation, yet that preparation never reads the
build step's output. The `needs` made `landingSelection` add `build` to every
owed doctests, so the doctests-only route never ran in production
(241 retained landings, none without the build, in
`~/.cache/nts-scratch/897/production-route-audit.json`).

The measurement: a direct `NTS_GATE_STEPS=doctests` gate over the whole
workspace, with `target/release/nts` absent and `target/nts-dev/nts` replaced
by a tripwire, passed all 13 doctests (every one `compile_fail`). The tripwire
never fired, and an execve trace showed no compiler run
(`~/.cache/nts-scratch/934/execve.trace`, SHA-256
27819a92fc7003b9c359bc8617049d31c1a6ea83285a2362467433f81b47b319). The
doctest routes now withhold `NTS_BIN` and `NTS_SUITE_BIN`, so a future example
that reached for the compiler fails by name instead of running a stale build.
In review the coordinator replaced the planned "cargo lock alone" ordering with
`after: ["build"]`: without it the runner starts doctests first (their CPU
history over width outranks the warm build's), they take the cargo lock, and
every step that drives `nts` waits doctests' wall time longer for the build.
`after` waits for the build whatever its verdict, and `landingSelection` reads
only `needs`, so owed doctests still never bring the build.

## Gate measurements own their service lifetime (11-29)

#1181 moves core, wide and culprit-probe measurements into a named service
with the requested rank's slice and OOM score. The controller stays at
full-check rank. A global OOM killed the controller while the stale-verified
core was running at culprit rank. The measurement scope was bound to the
controller service, so systemd stopped it too. The measurement scope now
follows the independent service's lifetime, and the controller adopts its
saved request and completed verdict before scheduling or moving its tree.

## Legacy gate pins are swept (11-20)

The owner approved the deletion of the pre-#907 compiler copies in
`~/.cache/nts-gate/bin` as a standing sweep kind (question
legacy-gate-bin-sweep-907, "Yes, as a standing sweep kind"); #920 built it.
#907 moved `run.mjs` to the leased `bin-v2` root in 9eac32c47a, which left the
old root with no lease to prove its runners gone. The sweep removes its
content folders only while `verified` contains that commit and no pre-move
`run.mjs` is alive, and no process uses the root, under the tree-users rule.
A runner is found by its executable, command line and working directory. It
is proved post-move by its file's bytes (a version `main` held only after the
move, which also covers fixtures' copies outside any git tree) or by its tree
(HEAD contains the move, the file clean), and only when the file is unchanged
since the process started. Both facts are read again before each removal, and anything
unknown keeps every folder. In review the coordinator added: only real
directories of this user at exactly `bin/<64 hex>` (no link, realpath equal),
a pre-move runner counts alive before it opens anything under the root, and
each removal's line names its size and the facts seen at removal.

## Native counts against verified's snapshot (11-29)
For #1083, the coordinator approved per-row native instruction counts as a
full-check core step, `native-counts`, compared with a snapshot accepted at
`verified` rather than with a committed `results/benchmarks/counts/` record
(the card's first shape). A committed snapshot per main revision would add a
main commit, and a landing, just to describe the previous revision, and each
comparison needs that exact base anyway. The snapshots live in the full
check's own storage, one directory per accepted revision; the store keeps
verified's and the one before it. `results/benchmarks/count-bands.json`
stays the band owner. Conditions of the approval: one owner of the record
and the contract in docs/workflow.md; a lost or corrupt base is measured
again explicitly, never compared with a neighbour; `--status` names the
accepted revision, pending rows and red rows with their band; a rise past the
band reds the core and takes the bisect and revert route; a lost count is red
when the row ran, held when the instrument failed; the C plus LLVM cost per
main is measured, and LLVM's place decided from it.

## Full-check run folders are swept (11-29)

The owner approved aged full-check run folders as a standing sweep kind on
11-20 (`fullcheck-old-runs-disk-20261120`). #922 moved removal from the
controller to the hourly sweep. A folder and its entries must stay unchanged
for the three days declared in `keep.json`. The sweep keeps the latest target,
controller run references, and runs with a live unit or process owner. Human
citations in committed `docs/records/` or in open issues and their comments
also protect runs. Tool-written benchmark results can retain executable paths
as provenance after their run folders expire. A wildcard citation requires a
named run prefix. The sweep refreshes citations once per batch and local
guards before each removal. An unavailable observation keeps the folder.

## Closed issues' uncited scratch is swept (11-29)

The owner approved closed issues' uncited scratch as a standing sweep kind on
11-21 (`closed-issue-scratch-sweep-20261121`). #925 joins the hourly sweep's
protocol beside full-check runs (#922) and legacy gate pins (#920). The record
readers alone missed real citations: code and fixtures on main cite closed
issues' folders, and so do open tasks' unlanded branches and open issues'
comments. Retention therefore reads any bounded mention of the folder in a
committed file on main, in a file an open issue's local branch changed
against main, or in an open issue's body or comments. A folder goes once its
issue or pull request is closed and its three days have passed, nothing in
it changed for three days and no live process uses it.

The three days changed in review. A landing closes its issue before the full
check verifies it, and a red full check reverts the culprit and reopens the
issue. So an issue closed by a commit waits until `verified` contains that
commit, and its three days start when `verified` first did, read from the
ref's reflog: the full check is its one writer, and each advance records
the commit and the time. A close by hand keeps the close time, and a commit
main has reverted keeps its folder. An unresolved closer, the verified ref or
reflog, and the revert read are notes when they cannot be read. The open
issues' texts are read once per sweep, shared with the run folders' guard;
every other guard is read again before each removal. The hand pruner of cited
folders keeps its record reader.

## A dry run runs the owed tree checks (11-29)

On 11-29 five tooling changes were refused after a green dry run: two on
test-host (#1108, #1195) and three on the timing lint (#1199, #1115, #1197).
The dry run listed those audits without running them, though each takes
seconds. #1207 makes the dry run run the owed landing steps the step table
marks `treeOnly`, through the landing's runner, as `rerun` runs a step, so no
second audit path can drift from the landing's. The step table's property
chooses them, not a list. The timing lint, a whole-tree source audit that ran
as one assertion inside the tooling suite, became the `test-timing` step,
owed by the test files and fixture modules it reads and by its own modules;
its unit cases stay in the suite. A dry run's tree checks run to the end
(no fail-fast) so one run names every red audit; the landing keeps fail-fast.

## The full-check controller follows landed main (11-29)

The owner chose landed main as the controller's source. Five stalls in two
days came from requiring verified to contain repairs to the controller
before it could use them to advance verified. This supersedes the previous
controller adoption rule. Landings touching the full check already run its
tests and the services smoke. Culprit reverts still require the separate
proof.

The installed supervisor joins each controller child before changing its
checkout. It falls back to a distinct verified revision after three failed
starts or crashes on the same main SHA. Five minutes of ready uptime clear
the streak. Status names the fallback and failed main. The next landing
gives main a fresh trial. The supervisor takes its own updates from
verified. Measurements, records and benchmarks keep their independent
unit lifetimes and are adopted by name.

## Verified count seeds use the controller's recipe (11-30)

#1240 records the count executable in the gate's leased bundle beside
`nts`. Release preparation builds the whole workspace for every selection
because the nightly benchmark route also needs both executables from one
build. A seed derives the baseline from verified's sources with the
controller's release preparation and runner. Preparation uses the existing
`pinned-build` admission and the seed summary names the measured revision,
controller recipe and executable bytes. The measured checkout's count
step checks the executable's embedded source digest. A core uses its
candidate's preparation and runner.

## Derived gate inventories follow their check owners (11-30)

#1241 removes contributor re-recording of the full-gate fallback and strict
diagnostic inventories. The coordinator approved regenerating diagnostics in
landing and collecting the census from the full check's core run. The dry run
of the initial shared landing route measured `gate-inputs` at 206 s wall
and 367 CPU seconds. Running it for every landing would also have required
three censuses for a culprit revert. The split keeps the existing core census
verdict and makes that run's writer bytes available to the records route.

Review showed that tying fallback retirement to the whole measured tree would
drop it whenever another landing moved main. The coordinator approved carrying
forward authenticated, removal-only retirements while the measured census
baseline is still accepted. Policy updates still require the measured source.
The full check caches the exact historical revert delta by culprit SHA so it
can reuse the two historical observations across core runs and probes.

## Cargo data follows its readers (11-30)

The landing cohort showed that package location selected Rust tests for
tooling-only edits without a Rust reader. The coordinator approved exact
include and build-watch ownership and retained Cargo's default watch for a
package whose build emits no path watch. The benchmark and compiler source
digests use the production source recipes, with historical pins checked
against the recipe at their measured revision. The wide Rust input audit
requires package-local runtime declarations independently of other selection
rules. A wide red goes to culprit search. Landing estimates use the compile
ownership reported by the two committed endpoints of the selection.
The landing's Cargo watch parity step checks a producer change against the
build's actual output and dep-info. Static decoding remains the selection
path. The checker reports disagreement in either watch set by path.

## Step-owned worker startup spends the step allowance (12-01)

#1255 revises the bounded-entry decision for runner-owned case launches.
The failed wide integrity run created both HIR scopes within 14 seconds of
the first matching token grant. Its journal could place the 60-second miss
after scope creation, with the exact startup phase unresolved.

Startup spends the same pressure-adjusted allowance as step execution.
The runner counts an interval as startup when every live lease it holds is
still entering. A step-bound hold names the command, scope and current
phase of each pending worker. The 60-second observation emits a diagnostic
while the integrity step runs. A standalone bounded launch retains its own
wedged-launcher guard.

## Selector preflight measures endpoint inactivity (12-01)

#1058 revises [the selector preflight bound](#selector-preflight-is-bounded-11-14).
A loaded selector on #1040 hit the 300-second deadline while its TypeScript
children were working. Git and historical rule self-tests keep the generic
infrastructure probe. The synchronous range selector waits for a bounded
reply from a fan-out that observes each endpoint's process group separately.
An endpoint holds the landing by revision after five minutes of silence
without CPU-counter movement or a busy thread. Interruption drains the
groups before source cleanup. Ordinary nonzero exits retain their refusal
classification.

## Timed own-best verdicts require backend timing evidence (12-01)

#1268 decomposed the nightly report's 15 flagged rows. The coordinator approved
matching the comparator build for timed history and requiring both the
existing ratio allowance and the backend's own timing allowance to be crossed.
The record displays comparator-driven and combined ratio losses on their own.
The retained backend leads go to counts and paired timings.
[Measurement and replay](../nightly-own-best-1268.md)

## Gate reservations measure the steps slice (12-01)

#1261 revises [the gate runner's attribution](#a-memory-wait-names-its-holders-11-17).
The production replay left the landing waiting after the controller exited.
The gate kept yielding because the ledger counted the runner's process as
releasable, and the full check held it at its 20-second stall bound. The
coordinator approved measuring the steps' slice alone. MemAvailable reflects the runner's
base charge, and the holders census shows it with its enclosing cgroup's
unledgered memory. A head that needs the base charge lets the gate finish its
remaining steps and exit. A head that fits when the steps drain still makes
the gate yield.

The replay with a controlled measurement clock reached the same stall bound.
The fixed arm held the successor open until the ledger sampled the
controller-exit snapshot with the runner alive.

- `/home/akisarou/.cache/nts-scratch/1261/baseline-confirm.log`
  SHA-256 `1ccfbc8ad6487ff1ee7ab0f0c5f504882fbffae68fcda71c35e72cc2dff7198e`
- `/home/akisarou/.cache/nts-scratch/1261/final-replay.log`
  SHA-256 `f925d5a3654acb920156cb51c497ef9ec55e12073254948fabc9440de4c4bafb`
- `/home/akisarou/.cache/nts-scratch/1261/review-baseline.log`
  SHA-256 `8ae5ee792f59ce9a2a9c77330d93c7aa6041c8a360659fe7e447173b9f81543c`
- `/home/akisarou/.cache/nts-scratch/1261/review-replay.log`
  SHA-256 `a541b7ca906a0d1099963b1ccc05d0ef60e35d1dcc5d47bfe0b4f915e28b2aed`

## Issue scratch removal requires a durable receipt (12-01)

#1280 extends [the issue scratch sweep decision](#closed-issues-uncited-scratch-is-swept-11-29).
The coordinator approved routing manual whole-folder removal through the
guarded sweep. Count output is inventory and can outlive its observations.
The sweep publishes a durable receipt before touching the folder and keeps
it if publication fails. It checks the folder's identity, settled contents
and live use again after publication, then records completion after deletion.
## Stack exhaustion is checked before cycle-closing calls (11-28)

For #885 (slice 1, under #486), the coordinator approved the native design in
`docs/language/errors.md`'s Decisions: a check of the stack pointer against a
per-thread limit before every call that can close a cycle, throwing
`RangeError: Maximum call stack size exceeded` through the existing raise
routes. The prototype checked at the entry of every recursive body. Its
instruction counts showed the entry check pinning the prologue: LLVM's
shrink-wrapping counts a read of the stack pointer as a use of the frame, so
`fib`'s frameless base case gained a push, a pop and a frame adjustment. A
check before the call needs nothing the call does not already need. The
prototype also lost the call regions of `clbg-binary-trees`, `tree-teardown`
and `awfy-list`: the region pass refused the unclassified check, and a raise
of an error the region made. The check is now a region read, and the error is
moved out of the region by `nts_region_detach`, which the pass accepts for
that error alone. A guard page and fault handler cost nothing per call but
cannot start a catchable raise, so the existing handler only names what is
left: a frame or C runtime helper deeper than the margin.

The first all-row count of the slice found four more costs, each fixed at its
cause. A call through a value was checked wherever lowering called its body
recursive, so non-recursive rows paid (`closure-merge` 15x, `uniform-callback`
3.4x, `optional-chain` +42%): placement now reads the prepared program's
cycles, with a slot's implementations, a bridge's callbacks and the runtime's
printers as edges, and lowering only names the raisers. The same move closed a
coverage hole: a recursion through an unnamed callback of `sort`, `map` or
`forEach` reached the guard page, because lowering's symbol graph has no node
for the callback. `tree-teardown` (+27%) retained `tree.left` across the
check, which now stores nothing as far as ownership is concerned. And `fib`
(+35%) had lost its frameless base case again: a check whose failure ends the
process left shrink-wrapping no restore point, so that check is now one call
that returns while there is room, and the slow halves keep their caller's
registers. The second count found `module-closures` at 5.5x: placement runs
before closure calls are made direct, so a call whose receiver can hold only
one closure was read as its whole slot, and every closure of one signature
shared a cycle. The cycle graph now resolves such a call the way
devirtualization does (`fields::resolved_closure_calls`). The per-row costs
and the elision work they leave are in `docs/records/0885-native-stack-checks.md`.

The review found three more. A caught overflow's class tests were wrong where
the program made no `RangeError` of its own: lowering pruned each class test
to the classes laid out by its end, and the stack checks lay out `RangeError`
later, so `e instanceof RangeError` was `false` and `e as Error` failed its
assertion. That held for a named recursion, one through a `sort` callback and
one caught at module scope alike, so lowering's raisers could not decide it:
only the prepared program's cycles know where a check goes. The prune moved
to preparation, after the stack checks
(`tests/outcomes/a-caught-stack-overflow-is-a-range-error-no-source-made`).
The second review found that this fixed one decision and left the cause:
`String(e)` of the same caught value refused, because lowering decides each
class's printer, like its tests, identity and record parent, from the layouts
at its end. So lowering now lays out the provided `RangeError` in every program,
through the same `provided_class` path `"x".repeat(-1)`'s error takes. Every
one of those decisions sees it, the prune is back where it was, and the stack
checks look the class up (`tests/outcomes/a-caught-stack-overflow-prints-as-node-prints-it-no-source-made`).
Whether something can catch the overflow depends on the backend and product,
which a lowered program does not know, so the class is in every program.
The limit keeps the default TLS model, a change from the approval, which
named `initial-exec`. `initial-exec` puts a library's whole thread-local
block in glibc's static TLS surplus: a C host failed its fourth load of a
544-byte block, while node loaded sixty, so the risk is shown for a C host
and not for node. An addon pays for the default: a `-fPIC -shared` fib calls
`__tls_get_addr` on every check, 2.05x main's instructions where an executable
pays 1.03x, and TLS descriptors would make it 1.32x (#1174). And a recursive
builder's tree is now held for the builder's own raise, not for its caller's
interval, because the memory report does not read liveness on a raise edge: a
precision gap of the report, #1173, with a test pinning it.

Laying the class out in every program cost every program its printer, and
every JVM program a `RangeError` class nothing throws; six core and JVM tests
of lowering caught it. Lowering now lays the class out only where its calls
can close a cycle, asked of the lowered program through a reading widened to
a superset of the prepared program's (`stack_checks::can_overflow`): its
tables are not complete when classes are laid out, so a call through a slot
enters every body taking that kind of receiver, and a runtime call handed an
object every class's own `toString` the implicit-call plan names.
Preparation holds each cycle it finds to that answer, on every backend, and
stops as a compiler defect where lowering had none. The cases each kind of
call closes are `compiler/core/tests/stack_overflow_class.rs`.

## TypeScript records are a worker proof (12-01)

For #1286 the owner chose the worker proof on 2026-12-01. The task reviewer
checks the four step verdicts against the submitted commit. Landing keeps
its existing schedule.

Over two weeks, ending Dec 1 at 17:15 UTC, all 69 compiler landings reached
the three TypeScript record steps. Including runtime and TypeScript corpus
paths gave 72 reaches in 73 landings. The landing archive had zero
measurements of those steps. Of the 72, ten finished within 600 seconds
without them and the median was 875 seconds. The full-check gate-costs
history gave 1,516 CPU seconds for C, 1,177 for LLVM, 881 for the JVM and
1,646 for their shared oracle. At eight workers per step those costs put
the oracle-to-C path at about 395 seconds at full utilization. Across 74
completed full-check measurements per step within the same two-week window,
median wall and CPU seconds were 385 and 1,372 for C, 361 and 1,091 for
LLVM, 329 and 833 for the JVM, and 205 and 1,381 for the shared oracle.

The original #479 landing of `65ae32852f` took 821 seconds. Its parent
`a7d552dd4a4f` passed the oracle and all three TypeScript checks with zero
changed or regressed rows. The core at `d5db34b113` reported 22 C, 22 LLVM
and 19 JVM regressed rows. The identity control pairs the archived #479
checkout SHA with the parent's binary digest and a fixture parent pin.
The reviewer rule rejects that pairing even though the checkout SHA matches.

- `/home/akisarou/.cache/nts-scratch/1286/landing-cohort.json` retains
  the two-week landing population, changed paths in scope and recorded
  selection. SHA-256 `4395d90e52bf35b2a24d6d7ce5f1a7d32db70ba4b4cac39a6463d2881c13b4fb`.
- `/home/akisarou/.cache/nts-scratch/1286/timing-cohort.json` retains
  the exact time records for completed PASS and FAIL measurements,
  source paths, and the gate-costs snapshot.
  SHA-256 `c3996f4fb48aa958f57b753efa72973ac138e8ff7ec1c38882678b7119f91f6c`.
- `/home/akisarou/.cache/nts-scratch/1286/review-controls.zip` retains
  the archived backend logs, timing files, summary excerpts and stale-pin
  control. SHA-256 `e4193dab06bdcf579f306709a80cb6a0f773759a7ef907df74d8a4afbdb76343`.
- `/home/akisarou/.cache/nts-scratch/1286/collect-evidence.py` extracts
  the archives and asserts the controls.
  SHA-256 `7c441b861a1ad2322ad4a292c5ca20250d6f72a156e332b86389a606c62b389f`.
## One line for the machine, and no reservations (12-01)

#1147 replaces [the one memory ledger](#one-memory-ledger-for-the-machine-11-09),
[measured-peak reservations](#reservations-are-measured-peaks-11-09) and
[yields to an outranking request](#reservations-yield-to-a-request-that-outranks-them-11-09).
The owner decided on 2026-12-01 to delete the ledger's reservations now. The
two memory trials ([#1144](../memory-trial-1144.md),
[#1200](../memory-trial-1200.md)) had no machine-wide OOM once the overlap
guard (#1199) landed, and waits fell about threefold. #1200's case for
keeping reservations rested on an overlap the trial never observed; waiting
for one could postpone the deletion indefinitely, and the deletion is one
revert away.

What replaces it:

- Every heavy job waits in the live line by rank and arrival, and starts when
  MemAvailable less the landing's headroom and the growth still to come of
  the jobs already started covers the 4 GiB start floor, with low memory
  pressure. The start is decided again under the line's lock and registered
  in the line's `started/` register before the job leaves the line, so the
  overlap guard's two-heavy-starts replay waits on the second start as
  before.
- A started job's growth is its key's measured peak less what it holds now,
  or a quarter of its charge when never measured. A gate run publishes its
  own from its running steps.
- A step's slice is bounded only against runaways, at twice its measured
  peak, or half the machine when never measured. The coordinator approved
  dropping a key's width and the per-case peaks with it. The runaway cap
  from a key's largest recent whole peak is looser than a per-case one, so it
  cannot kill a case that per-case sizing let live: the 11-12 A* and
  flight-planner kills came from step-average sizing, not from a cap.
- The landing service is the one writer of the rank slices' kernel
  properties, set persistently when it starts serving and after each
  landing; a source audit refuses any other writer.
- `admit.ts` runs its command in a slice of its own and reads its memory
  events. A kill by the machine's OOM killer with no limit reached is
  recorded as an `oom-retry` line in the line's log and run once more after
  waiting its turn again; a second one ends the command.

## Native count comparisons replay equal work (12-02)

On 2026-12-02 the coordinator approved #1313. Perf's FIFO handshake
varied the empty bracket used to pick repetitions. With the same release
compiler, the stateful `event-state` workload then measured different
sections of the event sequence, enough to move its C count past the 1 bp
band. Replaying the accepted repetitions in two environments brought both
counts within the existing band.

Each comparable native column takes its warmup and counted repetitions
from the accepted snapshot, which already carries them. Every counted
repeat for a comparable cell is checked against that work size, including a
repeat prompted by another column. New or incompatible rows still
calibrate. The decision keeps the existing bands and snapshot format.

## Culprit count probes use the pinned controller's instrument (12-03)

On 2026-12-03 the coordinator approved #1320. After #1313, historical probes
still used each candidate's count driver and could reproduce the `event-state`
C false rise that the controller had already fixed.

The pinned controller supplies the count driver, bands and comparison policy.
The candidate supplies the compiler, runtime, benchmark sources and
the runner for every other probe step. Probe reuse binds the controller
revision and a digest of the accepted snapshot's contents. A mismatch in
the snapshot digest or the count instrument's identity holds the probe.

Modern benchmark binaries take the count driver path directly. Older binaries
use a private Node launcher that redirects the exact driver command and
delegates other calls from the candidate checkout. Each reported native count
requires a matching redirect receipt. A launch-only selection can finish
with zero redirects. The gate's run temporary owns the launcher and its
receipts, including cleanup after a forced stop.

## Owner-approved native count rises (12-03)

On 2026-12-03 the owner chose option 1 in Signalbox question
`towers-llvm-rise-1272-final`. Keep #1272's bounds proof and rebase
awfy-towers LLVM at 657,380 instructions per operation. #1338 tracks the
LLVM count recovery. #1337 records this approval in the count policy
shared by core and culprit probes.

The core at `273a036e8ef96969e8518ca81b9ad2d2ad9da50b` measured the row
against verified `fd85afd3229bc430352471e55a0eebb0b6e12cb4`. Its LLVM
count and repeat were 101,236,528 and 101,236,531 instructions over 154
repetitions each, both 657,380 per operation when rounded. The core log
and raw rows are in `~/.cache/nts-scratch/1337/evidence/`.

| File | SHA-256 |
|---|---|
| `native-counts.log` | `137a5167b4ce6a63e5cbdbac024aeb3a2ac189a15f3a842d321372276a6063a9` |
| `awfy-towers.jsonl` | `895e86d718a49dadec63fecb728d6185916645611dcd3e385de5d051204f5eb5` |
| `awfy-towers.repeat.jsonl` | `29d2d5b63674b9ebdeea2c2a70e1a7c301887fa555e414e7e88c190b4aad80cc` |

## Culprit count probe reuse follows instrument inputs (12-03)

On 2026-12-03 the coordinator approved #1336, superseding the reuse rule
in [the pinned controller decision](#culprit-count-probes-use-the-pinned-controllers-instrument-12-03).
Controller updates had repeatedly sent the full check back to the same
first probe. A reused verdict now binds the count instrument's declared
closure by path and blob, the controller's build recipe digest, the verified
snapshot digest and the approval fingerprint. The controller revision
continues to identify which code executed the probe.

The count instrument and compile recorder share benchmark discovery, source
identity and cell scheduling. The compile recorder owns the compile outcome
tables. Updating those tables alone, as in `58a22f3923`, leaves the count
instrument's identity unchanged.
## Tooling changes prove their owed tests before landing (12-03)

On 2026-12-03 the coordinator approved #1344. Three tooling landings passed
their dry runs and then failed on owed tests absent from the workers'
focused runs. The landing tooling steps took 53.145 s for #1337, 46.268 s
for #1330 and 239.401 s for #1329.

The summaries from `~/.cache/nts-landing/runs/` are retained byte-for-byte in
`~/.cache/nts-scratch/1344/landing-timing/`.

| Issue | Raw summary relative to the retained directory | SHA-256 |
|---|---|---|
| #1337 | `81732c1fe55a-1796297882127/summary.json` | `4cfa10da3940709075fceea952de99a74b43211877101d99574582b957acce3d` |
| #1330 | `eceba39ff9f9-1796298034572/summary.json` | `76ddc9774afa3ee128828ad9822d13c0ef78c1d5645ac267bdb83723bb52a7b9` |
| #1329 | `b606d09d5c1a-1796298338946/summary.json` | `c77e9c0eb4ba7790a58260a3beddce5db71890c8f54b99a0dd156fae909a2f66` |

The tooling-only proof uses both `check.ts <commit> --dry-run` for the
tree audits and `check.ts <commit> --owed-tests` for the tests. The latter
uses the landing selection, slow-list deferrals and tooling runner at agent
rank in the caller's clean pool tree. The landing runs its own tooling step.

## Green culprit probes end the search at the pin (12-03)

On 2026-12-03 the coordinator approved #1350, refining
[the fresh main proof decision](#a-revert-requires-a-fresh-as-is-main-probe-11-12).
A green starting probe ends the search at its measured commit. The next
full core evaluates current main and decides whether to advance verified.
After a handoff, the search keeps its pin only when the exact starting
request has complete, usable evidence. A red proof can establish a revert
only while its starting pin is current.

## Landing protection lives with the landing (12-03)

On 2026-12-03 the coordinator approved #1351's design. Five global OOMs
(17:53:54Z, 18:17, 18:54, 19:17 and 19:33Z) killed the full-check controller
and other work. At each one, swap and inactive page cache were still
plentiful, and the line saw 13–16 GiB available just before. Each OOM fell
inside an episode where the kernel had marked the node hopeless. Kernel 7.3
clears that mark only when kswapd balances the zone against a high watermark
that includes the watermark boost. Only kswapd clears the boost, so while it
is skipped the boost stays at its cap and every allocation goes to direct
reclaim. Under MGLRU, the reclaim protection each cgroup gets is computed only
by kswapd, so it went stale. Three settings of ours made this hurt:

| Factor | Evidence | Change |
|---|---|---|
| With no landing running, `nts.slice`'s MemoryLow (the landing p90, capped at 12 GiB) spread over every rank through `memory_recursiveprot` | Every OOM report says `low protection 12582912kB` | Protection only while a landing runs (`rank-slices.ts`, `landing/service.ts`) |
| The controller, at 500, was the largest holder at the full check's score | The OOM kills and their scores | One ordered table: full-check work 700, agent 500, culprit/stale core 350, controller 250, sessions 200 (the user manager's), landing 100 |
| `MemorySwapMax=0` on bounded steps left most anonymous memory unswappable | 10.3 of 14.9 GB anon in a snapshot | Kept; revisited if the vmscan trace implicates it |

The owner set `vm.watermark_boost_factor=0`
(`/etc/sysctl.d/40-nts-no-watermark-boost.conf`).

A wrong accept was named: releasing the protection anywhere a landing can
still run. The service keeps it raised while a check is open, through holds,
retries and restarts, and releases it whenever nothing is checking: when the
queue is empty, during a disk wait, and when the drain stops.
While a landing runs, the spread to other ranks remains, shrinking as the
landing grows.

Evidence is in `~/.cache/nts-scratch/1351/`:

| File | SHA-256 |
|---|---|
| `kernel.log` (17:53Z OOM) | `f351dcdd00fcc5dafa48086ed062072ded58afcf285394bdd4e09bd5244aae50` |
| `kernel-2017.log` | `4ca3d4e32098ad9a6264c942eb51c11ee766b96a42c6bb21f898aad9f8e73fe1` |
| `kernel-2054.log` | `236f9e61651bbf701cfd9b1e38ba03e261036953fee660b57bb13259b57994e7` |
| `host-hopeless-episodes.txt` | `cf24d93f4ea9adfa41e401bfdbdd32488c7abbc5d89b82d196c4a9983b8adeb3` |
| `oom-adj-snapshot.tsv` | `0acde35bf708f6a6aa5ba0f5facbd531535de6231e689c0d51d25244108ea36c` |
| `vm-matrix.tsv` (VM cells; the latch did not reproduce) | `ca471fcb77679e60c22b0c77432bf43a5846831164b50608b5a56b18744181e8` |

## Foundations first; correctness only where it blocks them (12-04)

The owner set the order: the tooling finishes first, then the foundations as
the plan orders them, then the compiler's correctness and conformance work.
MainClaude relayed it after discussing it with the coordinator.

- **Foundations** means the best representation of each primitive, plus the
  instruments that verify it: benchmarks, the memory census, instruction
  counts, and the startup, size and peak-RSS rows.
- **Correctness during the foundations:** a bug is fixed only when it lies in
  a primitive or foundation being built, or blocks running. Blocking running
  means the compiler crashes, a program cannot build or run, or the core is
  red. An unrelated wrong answer is "100% expected" at this stage and waits
  for phase 3, because correct primitives are what the rest of correctness
  builds on. This replaces "bugs beside, by reach" (11-01).
- **The differential program fuzzer (Q-6)** is a correctness tool. It moves
  from the foundations' instruments to phase 3's generated-programs suite.
- **The tooling stream** takes only what its exit criteria still need, and
  ends by 12-07 at the latest. The exit criteria:
  - no OOM kills for a day;
  - no flake-caused red for 24 h, with each flake its own task;
  - `verified` under 2 h behind for a day;
  - the nightly benchmarks publish;
  - the approved deletions have landed.

  The tooling line count is reported, not gated. After the stream ends, a
  tooling change that does not fix a landing blocker or a red core must not
  grow tooling, net of its own deletions. Tests that pin a fixed defect are
  exempt.

Why the owner decided this: tooling's share of commits was 33% overall since
August, 54% in November and 48% in the first days of December. Meanwhile the
plan's "correctness beside the foundations" had filled the worker queue with
compiler bugs outside the primitives.

What changed on the same day:
- The worker shares were set to tooling 60, foundations 40 and correctness 0.
  Foundations go to 100 once the out-of-memory and flake blockers land.
- The coordinator cancelled 71 queued assignments that meet neither
  condition. Every one of those issues stays open.

## String facts are proved over a prefix (12-05)

The coordinator approved this for #1129 (strings stage D), replacing two
earlier forms of the content flags (ASCII, JSON-clean, NUL-free,
well-formed):

- **Kept per append** (the first stage D commit): every append updated the
  facts and stored a terminator, which cost `str-append-loop` about 14% more
  instructions than before stage D.
- **Settled when a consumer recorded a fact:** appends were free again, but
  a consumer inside an append loop settled the string, so the next append
  copied it, which is quadratic in the loop's length.

The chosen form keeps the proved length `L` in the unused hash word of a
growing string, with the facts exact over `[0, L)`. A consumer scans
`[L, length)` and moves `L`, so an append loop with a consumer in it does
work in proportion to what was appended. Termination moved to the C borrow,
which writes the terminator into storage every allocator already reserves.
The interleaved-consumer harness (`runtime/c/tests/string_interleave.c`)
holds the claim.

Instruction counts then decided three narrower points, each against the
cost of carrying a fact on a hot path:

- **Concatenation carries no fact.** Even the cheapest AND of the sides'
  flags cost `str-concat-pair` about 3.6%; the result's first consumer
  scans it once instead.
- **A grown copy starts with no proved prefix.** Carrying the source's
  prefix cost every growth about ten instructions; the consumer instead
  rescans at most once per doubling, which stays linear.
- **A fresh string proves nothing by its length.** Only the empty string
  had facts that way, and every allocation paid the test.

## The string data pointer is the final layout (12-05)

The owner decided, relayed by the coordinator for #1129, that the
always-valid data pointer in the native string header is the final layout.
After the rework, five rows stay above the layout before it:
`str-concat-pair`, `str-slice-keep`, `str-slice-keep-huge`, `str-template`
and `clbg-k-nucleotide`. Their cost is the pointer's own: a store when a
string is made, a load when one is read, and a slice's owner released with
it. That residual is accepted as the price of one read path for inline,
literal, slice and adopted strings.

- No tagged-layout measurement runs (#1416 closed).
- The compiler gets no storage-kind fact that would let a proved-inline
  string's readers skip the pointer: in these rows the strings arrive
  through arrays, maps and parameters, where such a fact is lost.

## A search aims at the red tip's subjects (12-05)

On 12-05 the wide culprit search for interop named 6e80ebef5c63 (#1413).
The tip's red was `java-from-ts`. 6e80ebef5c63 failed `ts-from-java`, which
had been fixed again before the tip. Interop had no failure identity, and
the bisection judged every probe by the step's verdict, so two different
failures counted as one. The coordinator approved the fix:

- Interop identity is read from all.sh's own fixed rows: each `FAILED`
  project, checked against the step's count. Historical probes cannot emit
  a frame, so a reader of the gate's fixed text is what makes their logs
  usable.
- The search aims at the red run's rows where those rows are stable
  subjects: interop, tooling and gate-inputs. Census and framed rows carry
  verdict or output detail. Aiming on them would name the commit that
  changed a failure's detail rather than the one that made it fail, so
  those steps keep verdict bisection until their reporters give subjects.
- An unreadable identity is never green.
- A standing culprit recorded without such an identity is judged again on
  its red run and its own red probe. This is how 6e80ebef5c63's record is
  withdrawn, by the controller and not by editing state.


## The inner loop tests the landing's reach selection (12-06)

Supersedes "Contributor proof uses the prepared inner loop (11-12)" for the
tests it runs. `inner.ts` tested the touched crates plus the three backends.
The landing tests the targets its reach selection owes. On 12-05 two
landings, #1045's and #1129's, went red in `tooling/cli`'s harness, which reach
owes for a core or runtime change and inner never ran. The coordinator approved #1417's
design: inner reads the landing's selection (`owedRustTestTargets` over
`selectRange`, the uncommitted work as one unreferenced commit) and runs the
gate's own `tests` step with it. The backends are no longer added: reach
includes them for every change that can alter them. A selection that fails
or runs past its bound runs every target, never fewer.

## Hourly upkeep precedes count admission (12-06)

For #1424, the coordinator approved separating upkeep from the hourly count's
memory admission. This supersedes the shared admission for hourly upkeep
associated with [Gate disk deletion policies (11-25)](#gate-disk-deletion-policies-11-25).
Pool upkeep, raw-cost retention and Node cache retention run first in a
bounded child while the hourly unit holds the controller tree lock shared.
The inventory, its dependent sweep and its recount request admission at
full-check rank. The unit's 30-minute activation bound covers both phases
and the admission wait.

## A proved core culprit survives an advance of main (12-07)

For #1455, this supersedes the moving-main deferral in
[Green culprit probes end the search at the pin (12-03)](#green-culprit-probes-end-the-search-at-the-pin-12-03)
for proved core culprits. The same culprit and parent were measured five
times while `verified` stalled. The red and green receipts belong to those
commits. A single recheck of reached failures can record a fix forward.
An inconclusive recheck leaves the historical proof in force, and the next
full core owns the newer tip's verdict. A green recheck retains its run as
a boundary for the measured subjects until a full green core reaches that
commit. The controller composes the inverse on current main and publishes
a conflict under the landing publication lock.

## Collection contents at the provider boundary (12-07)

The coordinator approved the pipeline for #1046. Reference-counted preparation
versions entries and slots and prunes before solving contents. Other providers
solve at the equivalent preparation boundary. Native table layout and numeric
accumulators plan from that shared revision, apply their rewrites, and lower
the new optional erasures before counts are inserted. The requested placement
census keeps its earlier pre-placement revision.
## Exact decimal digits for Number widths (12-09)

For #1131, the coordinator approved the same bounded base-10⁹ coefficient
algorithm for every built backend. Native code uses stack storage and the JVM
reuses per-thread scratch. The instruction probe found a saving on exact
eighth fractions at small widths. The half-up Ryu-printf adaptation used
fewer instructions on mixed inputs and on wide results at deep exponents.
Small-width cost and the footprint of the power tables decided the choice.
The probe and its sources are retained under
`~/.cache/nts-scratch/1131/ryu-comparison/`. Its `counts.log` has SHA-256
`0cecdbd42283c2338e93cd7934cfcb3bd01a9993b08064343ba342f8319919c1`.

The JVM probe compared per-thread scratch, local arrays and the previous
BigDecimal path. It also checked the outputs at every supported `toFixed`
width against BigDecimal, including exact ties and their binary neighbours.
Its allocation and control log is `~/.cache/nts-scratch/1131/jvm-scratch-probe.log`,
SHA-256 `d30a28c6d22ff5a2ddbda6ff79fe188557b24460e193efcd3a92c3651fe91c76`.

The counts and locked before-and-after timings for existing rows and the
Node and Bun standing of `number-format-significant` are retained in
`~/.cache/nts-scratch/1131/`. The timing comparison is `timing-comparison.tsv`,
SHA-256 `0ced2910129321bda9315750edafe32a906aeb80bad0101d0fdc4a07e66987f9`.

A locked JVM timing comparison alternated the base and candidate in
base, candidate, candidate, base order for the five JSON rows flagged in
review, with `loop` and `uniform-callback` as controls. Every paired JVM/Node
repeat range overlapped. The raw JVM minima for `json-stringify-doc` were
within one percent in both pairs, while Node varied enough to move its ratio.
The three document serializers already had larger instruction rises at the
explicit-width commit, when shortest formatting still used its original
scratch. The repeat timings show no slowdown outside the observed spread.
The measurements do not identify the cause of the count rises. The JVM uses
thread-owned scratch for concurrent shortest formatting.
The evidence is in `~/.cache/nts-scratch/1131/json-signoff/paired-reviewed/`.
The `comparison.tsv` SHA-256 is
`e373e16b85635a618177d3850c8824aff5f1fd419d32c80a63743694037b7963`, and
`sittings.sha256` has SHA-256
`66370d8e934b9e0d3732cde24ab0c385a3762ddd87b3d1ff21046f410ca0505d`.
The earlier instruction counts by revision are in
`~/.cache/nts-scratch/1131/json-signoff/previous-counts.tsv`, SHA-256
`c4e3b8ada43a4b7199c13ecd9c376577c411da54a6c89aa986018fcfae60fa31`.

## A count driver change settles its approvals (12-09)

For #1518, the coordinator approved holding native count approvals to the
count driver before landing. #1420 (3aa670f26c) changed the count driver's
committed inputs and left 33 approvals at the old driver identity. Every row
was recorded fresh at the next core run, so no approval could accept a rise,
and each was dropped red (evidence
`~/.cache/nts-scratch/coordinator/evidence-driver-approvals/native-counts.log`,
SHA-256 `af4d768ba71353b0fe81f92bd6b40ee59806d1604a3476069e1839256c72829e`).
A change that moves the driver now settles, in the same commit, every
approval at accepted main's driver identity, and the landing's
`benchmark-identities` tree check refuses one left behind. Both identities are
computed under the same host tools, so a host clang or perf update never
fails a landing. An approval at any other identity stays the full check's to
judge. Accepted main's driver listing is read through the accepted-revision
owner's tree listing.

Review found that this alone would refuse the full check's own revert of a
driver change once a later approval names that change's identity, as #1402's
did for #1420: an automatic revert cannot retire it. The coordinator decided
that a commit is a full-check culprit revert only when it carries the
controller's `Full-check-run` and `Full-check-step` trailers and its tree is
accepted main's with the named culprit's diff reversed, verified from the
trees. Such a revert passes and names each approval it strands at the
reverted identity. The same diff without the trailers, or a claim whose tree
does not verify, is an ordinary change.

The remedy follows verified's snapshot driver, the base native counts compare
with, since a row is recorded fresh only when its driver differs from its base
row's. When verified is at another driver than the change's, the approval is
retired: the fresh row holds its rise, and an approval moved to the new driver
would be inert only until verified reached a snapshot there, then accept a
later rise up to its count. When verified is at the change's driver, rows are
compared again and the approval is re-based there with a fresh count. Review
of the first version, which said "retire" for every stranded row, showed the
usual culprit revert is the second case: verified never passes the red
culprit, so the revert restores verified's driver. #1402's row at 031a815f
would then be dropped red and its rise unapproved against verified's 04d81548
row, and retiring it leaves the rise red; only a fresh count re-based to
04d81548 is green. The coordinator decided the general rule, computed from
`refs/heads/verified` under the landing host's tools, for the ordinary
refusal and the stranded note alike.

## A proved wide culprit survives an advance of main (12-10)

For #1366, the coordinator approved two rules. This supersedes the wide part
of [Green culprit probes end the search at the pin (12-03)](#green-culprit-probes-end-the-search-at-the-pin-12-03):
"A red proof can establish a revert only while its starting pin is current"
no longer holds for wide searches. It extends
[A proved core culprit survives an advance of main (12-07)](#a-proved-core-culprit-survives-an-advance-of-main-12-07)
to wide culprits.

On 12-04 a controller restart for new controller code fell inside a wide
culprit search. The restarted controller adopted the running probe at
4ca4a918be1f (its six red rows in `state-v2.json` are stamped
01:58:41.801Z), then refused it as the search's start because rust-inputs
was INSTRUMENT, and probed the newer main 01e93688b392 again. Had the start
been complete, the replayed bisection would have found its culprit and then
dropped it: a wide culprit was deferred whenever main had moved past the
pin, which a restart for controller code always means. Evidence:
`~/.cache/nts-scratch/coordinator/wide-probe-restart-20261204/controller-journal.txt`
(SHA-256 10c4df7fc704a026c49ed7eaea209ca46946ae45bce933c9dc3dd357ea530f6d).

- An adopted probe decides the search as its live finish would. A finished
  starting receipt is replayed at its pin, with or without unmeasured steps;
  only a start that measured nothing is measured again at current main.
  Holding the search on one unmeasured step is #1380's question.
- A proved wide culprit survives an advance of main. Landings since the pin
  are judged per failed step by the owed rules, and an unknown reach counts
  as reaching. The reached steps alone are checked once at the captured tip;
  a green one is fixed forward with a wide green boundary, and the rest keep
  the historical proof. The revert's message and the culprit issue's comment
  name the pin, the red and green pair, each commit's reach and the deciding
  recheck run.

## An unmeasured step waits, and the measured reds are searched (12-10)

For #1380, the coordinator approved this refinement of
[A proved wide culprit survives an advance of main (12-10)](#a-proved-wide-culprit-survives-an-advance-of-main-12-10).
On 12-04 the wide run `~/.cache/nts-full-check/runs/wide-93bdc5ecd4bd-20261204T000758Z`
was red on seven steps. At newest main 01e93688b392 rust-inputs had no
verdict (INSTRUMENT), and the search held for all seven: "could not be
measured: no verdict for rust-inputs". The six measured red steps went
unattributed for about a day.

- The search takes up the red steps newest main measured red, with their
  usual identity checks and fresh red and parent proofs. A step without a
  verdict, or without the failure identity the search is aimed at, is named
  in the result's note and waits for the next run: it is neither cleared,
  fixed forward nor flaky.
- The search still holds when no measured red step remains. A changed
  initial identity still confirms the original tip on every step.

## A pending fixture's compiled run is judged at its own landing (12-12)

Approved by the coordinator for #1480. #1128 added `tests/programs/normalize-forms`
and `normalize-canonical` without oracle rows, as the records policy allows.
A calls fixture with no row went straight to a pending report: its compiled
program never ran, so its 7 runtime declines each (#1479) were seen by no
step. The full check's records commit 5900b4fecd recorded both, which took
the "compared only part of their cases" count to 24 against a ceiling of 23 on
llvm, llvm-rc and jvm (`~/.cache/nts-full-check/runs/core-5900b4fecd94-20261207T214226Z/llvm.log`).
The culprit search reverted all 590 rows (3f12aa3858), and the next records
run, 594afd1c15, went red the same way.

- A pending calls fixture now runs its compiled side. The report (version 5)
  carries what that run decided alone, with no count and no oracle; node is
  not run.
- The llvm, llvm-rc and jvm examples steps count such a fixture's declines
  toward the partial ceiling (the step is red when the count passes it), and
  hold its aborts to a recorded run's rule. A stopped compiled run is sorted
  as a recorded stop is: a case past its CPU allowance is a red timeout
  verdict, any other supervisor stop an instrument hold. The C examples and
  rc steps fail it only when its compiled run is not measured. It never
  counts toward the agreement floor.
- The records policy is unchanged: a missing row is pending, and nothing
  lands red for lacking one. Whole programs already worked this way
  ([11-23](#a-pending-whole-program-declines-at-its-own-landing-11-23)).
- The landing's cost estimate may still defer llvm, llvm-rc and jvm to the
  full check; its core then judges the fixture's own commit, which is the
  right culprit.

The contract is in [workflow](../../workflow.md#records).

## Throw-only code leaves its function (12-10)

For #1481, the coordinator approved moving each function's doomed blocks
(blocks that cannot reach a normal return through any edge, exceptional ones
included) into a function of their own during native preparation, rendered
`cold` and never inlined on C and LLVM. The JVM keeps its functions whole.
A raise its own function catches is not doomed. Storage placed in either
frame stays on its side of the call, which the verifier checks
(`OutlinedFrameStorage`). Outlined functions are never values, carry their
caller's origins, and are named in `Program.outlined`.

The control was `json-parse-typed` with only one thrown message in
`TypedReader#finish` changed, measured on main without #1130. With the pass
off, `parseTypedDocument`'s disassembly differed in 178 lines on C and 112 on
LLVM. With it on, it was byte-identical on both. The files are in
`~/.cache/nts-scratch/1481/asm/`: `on-base-c.ptd.asm` and `on-cold-c.ptd.asm`
both have SHA-256
`be17314e3ea5e758c229184cbf6b80c3edc197f52dcc8e1c320ba84aeb1dcb51`, and
`on-base-llvm.ptd.asm` and `on-cold-llvm.ptd.asm` both have
`7ef1636aa45d8198078d370308c16d9b488a71fbc38a82a1d0ae84f296d55548`.
The all-row instruction comparison, pass off against on, is
`~/.cache/nts-scratch/1481/counts/compare.txt`, SHA-256
`61388c5312c8b26acbed8c909b0e8852f093365ca720b9069bc9310b283cbd0b`.
Three of its rises are inlining decisions that the smaller callers now permit
(`json-parse-typed` on C, `awfy-richards` on C and LLVM). The fourth,
`symbol-keyed-map` on LLVM, emits an identical program in both arms. The `.text` sizes of the JSON rows,
`jetstream-gaussian-blur` and `jetstream-stanford-crypto-aes` are
`~/.cache/nts-scratch/1481/sizes/text.tsv`, SHA-256
`f696856f862a6afbb5935a8e27af7a2d01e16c246c7bccfb018b608b392ea616`.

Two defects surfaced in the TypeScript records. A `never` function raises by a
bare return, so a stub now ends as its region did. `nts_dataview_byte_length`
was `pure` while it stops by name on a fixed-length view over a shrunk buffer:
once a closure reading it inlined, C deleted the unused call and its stop.
It moved to `runtime::READS_OR_STOPS`, which keeps borrows across a call
without permitting its deletion.

## Withhold program oracle shards that red the core (12-14)

The coordinator approved this completion of #1480. A native abort after
the last answer reaches the C examples and rc verdict before the fixture
has an oracle row. Its failure identity is the same with a row.

The green parent probe for 5900b4fecd had 22 partial fixtures against a
ceiling of 23 on llvm, llvm-rc and jvm. That records commit added two
partials. Stable fixture-path order would keep `normalize-canonical` as
partial 23 and withhold `normalize-forms`. The other 589 rows would stay
applied, including `array-copying-methods.json`, whose stale parent version
made the whole inverse 3f12aa3858dc fail landing.

The controller withholds the proved shards by fixture and generator identity,
keeps their owner and evidence, and filters later delta applications. A
changed fixture or generator identity that matches main, or a newer accepted
fix naming the owner issue and present in the measured revision, permits a
new row. Acknowledging the issue alone leaves the shard withheld. The
contract is in [workflow](../../workflow.md#records).

## Settle withheld oracle shards from the landing receipt (12-14)

The #1480 review reproduced an unchanged shard becoming eligible after its
owner fix was reverted. The fix must be active on both the measured and
accepted lines. A new identity or active fix allows submission, and the
hold clears when the replacement shard lands. If landing replay drops a
stale shard while applying other rows, its original hold still applies.
The partial ceiling gives room in fixture-path order, including when one
fixture name prefixes another.

## Revalidate oracle owner fixes at landing replay (12-14)

A records commit carries the owner-fix requirement of each submitted shard
that relies on one. Replay checks that the same fix is active on both the
measured and landing lines. If an inverse landed while the records commit
waited, replay leaves that shard pending and applies independent rows. The
hold remains until a qualifying shard lands.

## Resolve abbreviated owner-fix inverses (12-14)

The review reproduced both false release decisions in the accepted #479
history. The inverse 501c6bc1a7 names the same issue as its target and uses
the abbreviated target 65ae32852f. Full-check apply and landing replay
both resolve abbreviated inverse targets. An inverse's issue mention
supplies no positive fix evidence.

## Report a task line for every withheld shard (12-14)

The #1480 review showed that a successful owner-issue notification left
the coordinator without a task line. The reservation now keeps one task per
withheld shard with its owner and proof. When the source change has no
unique owner, the coordinator can assign one by answering that task.

## Cache native symbol hashes at creation (12-14)

Each native symbol caches the shared mixer's hash of its environment's
creation ordinal in the symbol domain. Typed and erased tables read the
same cached value. Equality still follows the symbol's cell. Once hashing
is keyed, fixed keys in count runs keep probe placement reproducible for a
given creation sequence.

The five-repeat counts against parent `00274ab5aa8f`, including the
32-bit pointer-mixer control, are in
`~/.cache/nts-scratch/1178/rebased-focused.tsv` (SHA-256
`44e6c5890e684173b156a9945186f23b73acdfcfc0eaf55dce25eb6f565a996e`).
The pointer mixer kept address-dependent probe work. The cached hash stayed
inside both native bands in every repeat and lowered the symbol Map's
instruction count and CPU-4 time. The all-row count verdict is
`~/.cache/nts-scratch/1178/rebased-candidate-gate/verdict.json` (SHA-256
`97dd2c17c5ce3cc993fd5116bd88b3d4cece6f94b00598cac411916047abaaf7`).
The locked timing summary is
`~/.cache/nts-scratch/1178/rebased-timing-summary.tsv` (SHA-256
`a6a72a048712fe172b8790983a000490649fa6b4ea523f062dbdc3917426679d`).
The object-key control still varies with allocation placement (#1583).

## Reclaim tagless Cargo output (12-16)

The 02:00 UTC hourly upkeep in #1619 rejected Cargo profiles in the ten
pool slots that the coordinator later cleared. Cargo writes `CACHEDIR.TAG`
when it creates `target/`. Tooling can create that directory first, so the
absence of a tag cannot decide whether its profiles are Cargo output.

The collector verifies a physical `.cargo-lock`, Cargo fingerprint receipts
and the recognized layout of individual profiles, then repeats the checks
before detach. A markerless Clippy cache uses its nested tag and the same
profile checks for `debug`. Clippy's scheduling history in the cache wrapper
survives an independent reclaim of that debug profile. Unknown target
siblings keep their own paths.
Pressure now retains two compatible free targets, as hourly upkeep does,
and then offers build output from held trees with explicitly detached workers.

## Accept the k-nucleotide peak RSS rise (12-17)

The owner accepted #1581's peak RSS rise from the native string data
pointer in #1129. The first landing moved the C peak from 21.76 to
23.49 MB at 16,384 and from 40.57 to 43.21 MB at 32,768. LLVM moved by
the same amount within the run's spread. The [peak RSS record](../1581-k-nucleotide-peak-rss.md)
gives the pinned comparisons and attributes the extra bytes to the
materialized substring keys.

The owner asked for a follow-up to probe the Map with a borrowed span and
materialize the key when it is stored.
[#1653](https://github.com/AkisArou/nts/issues/1653)
## Pack relative relocations within the existing glibc floor (12-17)

The owner approved using ELF RELR for x86-64 GNU/Linux PIE executables.
The loader can decode the static string data pointers from compact relative
entries while the program retains its always-valid pointer layout. The
binary's independent glibc version needs decide whether packing fits its
existing deployment floor. An eligible link uses the packed artifact.
Products with an older or unknown floor get the ordinary link.
Speculation uses the unchanged driver checked by the bundled archive owner.
Custom driver or resolver arguments retain the original invocation because
they can select relocation policy and request outputs deriving their names
from the executable path.
## Share Node's maximum string length across backends (12-15)

The owner approved Node's maximum of 536,870,888 UTF-16 code units for C,
LLVM, N-API, the JVM and the rebuilt Wasm backend in #1478. One compiler
constant governs the language limit across those backends. Runtime storage
keeps its own bound. A length check stays at its original operation even
when a concat chain allocates and copies only at its final link. [Strings](../../foundations/strings.md#decisions)

## A refusal is one immortal string (12-16)

The coordinator decided in #1478 that a native string-building helper past the
limit answers one immortal refused string rather than null. Its length past
the limit makes each later append or concatenation refuse on the path it
already takes past the limit, so the path with room gains no instruction, and
the compiler tests once where a run's string is first seen
(`hir::refusal_spans`). That test reads the answer's length rather than
comparing its address: the address compare held a register across the run and
made `str-concat-pair` count 155 bp more. A later test stands for an earlier
one only where it throws to the same handler with the same values: review
found an inner `catch` skipped and a handler reading a local as it was after
the refusing operation. Lowering `s === ""` to a length test was rejected. The
limit is a program's, threaded to the runtimes, so a backend's tests reach it
in kilobytes. [Strings](../../foundations/strings.md#decisions)

## Synthesized strings carry their refusal to one test (12-17)

Review of #1478 found strings the compiler builds itself never tested: the
JSON writers' text, an error's `name: message` and a console line. Past the
limit they crashed natively and threw `NullPointerException` on the JVM. The
JSON writers and the error printer now carry the refusal to their answer, and
`JSON.stringify` and the conversion of an object test it once. A console
line joins with tests, and a program's own call of a refusing runtime helper is tested.
`string_limit::untested` rejects a lowered program in which a string that may
be refused reaches anything but a test, a carrier or a tested answer.
[Strings](../../foundations/strings.md#decisions)

## Account for partial example coverage by fixture (12-18)

The coordinator approved sharing C's example refusal registry with the
LLVM, LLVM-RC and JVM examples steps in #1680. The aggregate ceiling rejected
#1661's registered module cuts and let an unrelated fixture lose coverage
within the unused room. Missing bindings have to match the fixture's
registered roots. The remaining coverage gaps have named limits and owners
in the verdict policy, and a new loss supplies the fixture identity to
culprit proof. [Records](../../workflow.md#records)
## A step is forecast by its whole peak at full width (12-18)

The coordinator approved #1678's design. Its replay of the full check's runs
from 12-10 to 12-18 found that most elastic steps hold nearly the same at two
tokens as at eight, so a run that peaked at three tokens, scaled to eight,
over-forecast them two to three times and held whole runs in their own line.
An elastic step is now forecast by the largest whole peak of its kept runs
once one held its full width at its memory peak (`stepForecast`), the
history at v10 keeping the tokens of each peak's own sample. A full-check
run in the machine's line is counted by the smaller of its key's peak less
its charge and what its own line counts with the step it waits to start, the
form #1669 gave the landing; the key's peak stays refuted once the run has
held more. A pooled cap on the token budget was
rejected: below the recorded peaks at 836 of 2,666 starts. Runs record their
joint charge at step boundaries, so a phase envelope can be measured before
it is built. [Replay record](../admission-replay-1678.md),
[workflow](../../workflow.md#decisions)

## Raw costs expire by why they are kept (12-19)

The owner answered #1699 on 12-19: raw `costs/` of a red run are kept 7 days,
of a gate run by hand (noncanonical or unknown environment) 3 days, and of a
run whose case costs did not materialize 14 days, each counted from the end
its summary records. The question's table classified each run by its first
reason (red, then environment, then case costs), so the first reason a run
has sets its age: most hand runs also carry case-cost reader errors, and a
longest-wins rule would have held 49 of them (6.2 GB) 14 days instead of 3.
Before, every such run kept its raw events forever,
32.6 GB over the three declared run roots on 12-19
(`~/.cache/nts-scratch/1632/reasons.tsv`), while the disk fell under its
floor twice on 12-18. The summaries already hold the materialized case
costs, so raw events are evidence only while someone may debug the failure.
`RAW_COST_KEEP_DAYS` in `tooling/full-check/cost-retention.ts` holds the
ordered ages; the ledger records each summary's facts and the policy ages them, and
every removal still re-reads the summary and rechecks its digest.
[Workflow](../../workflow.md#decisions)

## Uncited agent pins are swept (12-19)

The owner approved a standing sweep kind on 12-19 (#1716): the hourly sweep
removes a worker's compiler pin under `~/.cache/nts-pins` once all of these
hold. Its commit is neither main's nor verified's. It has not been used for
three days. Nothing uses it. Nothing cites it: no open issue's text or
comments, no open issue's branch, no file on main, no file under an open
issue's scratch, and no run summary. The pins held 749 folders and 51 GB
that were neither main's nor verified's, and only the full check's own pins
were ever removed. Citation decides, not age, because on 10-15 an age-only
delete removed a bisect pin a lane was still citing. A pin can be rebuilt
from its commit with `tooling/conformance/pin.ts`.

The design reads the open issues' scratch (127 GB, 1.2M files on 12-19)
through a per-file index. A full grep of it took four and a half minutes
inside an hourly count that was already near its 30-minute bound. pin.ts
stamps a pin when it hands it out again, so the three days count from its
last use. [Workflow](../../workflow.md#decisions)

## The hourly survey runs outside the machine line (12-20)

For #1633 the owner approved an hourly survey of branches, worktrees, cache
roots, slices and disk outside memory admission. The population reads and
published disk census took under one CPU second and peaked at 84 MiB.
The full inventory alone, with a private pin citation index and no
removals, took 167 CPU seconds and peaked at 2.55 GiB. Separate systemd
accounting reported 3.5 GiB for pool upkeep and up to 4.2 GiB for raw-cost
retention. The underlying output is `~/.cache/nts-scratch/1633/measurements.log`
(SHA-256 `88f585b075a36ab157595450b06463e6ca38b2e10e1313e4053e8f39090cb56e`).
The old oneshot expired at 30 minutes while
waiting in the line, leaving no verdict. A separate Type=exec maintenance
unit coalesces hourly requests, waits at full-check rank without the
controller lock and runs the existing bounded owners plus the full count
and sweep after admission. Hourly decisions name failed observations or
skips. They report the last full count, last sweep and the queue blocker,
and fail after six hours without a completed maintenance pass. Status
retains the last deep findings with their age. This supersedes the
[hourly admission decision of 12-06](#hourly-upkeep-precedes-count-admission-12-06).
[Workflow](../../workflow.md#after-landing-the-full-check)

## One keyed hash and lazy literal hashes (12-19)

The coordinator approved #1524's design, hashing's step 2. Every native table
hash is the generated keyed function over a domain tag and the value's
16-bit units, under one process key that a load-time constructor draws from
`getrandom`, `arc4random_buf` or `BCryptGenRandom` before any program code
runs; a refused draw stops the program. A BigInt hashes its whole value in
order, and typed and erased tables agree, so widening keeps every hash.
A literal's hash is filled on first use by relaxed atomic stores of
identical bits: this replaces "per-thread metadata or a hash at startup" for
a shared literal. Compiled literals stay constant and their hash word holds
an index into a program-wide `.bss` table of hash words, installed by a
constructor after the key is drawn. Writable literals were built first and
counted: clang stopped folding work over literal text, so `strings` ran
15.8 times the instructions and `absences` 9.8 times. A pointer from each
literal to its word was measured against the index on a program of 20,000
literals: the pointer added 20,000 relative relocations and 40% to the
binary, the index neither. The runtime's own static strings were first left
writable with the hash in their own word; choosing between the two places
cost every literal-key lookup a flag test (`map-literal-keys` 902,144 against
836,592 instructions per call without it, base 754,657), so they take the
table's first 258 words instead and are constant again. What remains on a
literal key, an index load and a zero test, is the price of a hash that is
no longer a compile-time constant. Testing the static flag before the hashed
one saved a literal key two more instructions but cost dynamic keys more
(`map-word-counts` +3.5k per call), so the hashed flag stays first.
Objects keep address hashing, keyed: no header word is free for an identity
token. `NTS_HASH_KEY` fixes the key for `nts-bench --count` only; the gate
refuses a caller's. rapidhash v3 is the default until the A/B.
[Hashing](../../foundations/hashing.md#decisions)
## A wide probe can carry one benchmark night (12-21)

For #1737 the coordinator approved a wide search yielding to a deadline
benchmark at its next probe boundary. Back-to-back wide searches had
held nightly measurements past rollover, leaving no nightly record.
A due culprit-search-ranked core keeps the first turn at the boundary.
The probe in flight finishes, the controller keeps its receipts across
restarts, and wide resumes after the benchmark attempt. One due night
can carry across a slot while the probe finishes. A single attempt serves
both slots. If the next slot also arrives while the probe is still active,
the newest slot replaces the carried night and the controller names the
night that went unrun. [Workflow](../../workflow.md#benchmarks)

## Full-check disk waits and issue scratch have reported limits (12-21)

For #1739 the coordinator approved observing the candidate's own disk wait,
with the device's latest published census attached to the measurement receipt.
The hourly count raises a named red line for a wait of at least 15 minutes and
reports each issue whose measured scratch exceeds 40 GiB on a device used by
the full check's tree or target. The budget authorizes no deletion and leaves
admission to the existing disk floor. [Workflow](../../workflow.md#the-machine)

## Holes in an array of references (12-21)

For #1421 the coordinator approved V8's packed and holey elements kinds,
chosen by proof rather than at run time. `a.length = n` growing an array of
references fills the new slots with one immortal sentinel, `NTS_ARRAY_HOLE`,
and sets `NTS_ARRAY_HOLEY` in the header. An element type is holey only where
a growth by `length` not proved to shrink reaches an array of it; a packed type
compiles as before. In a holey type, a read whose type admits `undefined`
answers it, the skipping walks skip the sentinel, `slice` and `concat` carry
the flag, and a read whose type excludes `undefined` or an operation that does
not know holes stops by name. The coordinator chose that stop over widening
the read after lowering, since the lowering has already folded its uses on
the type; the read that may be undefined despite its type is its own task.
Number, boolean and erased holes, nullable holes, `in` on arrays, delete,
stores past the length, `new Array(n)` holes and the walks that read a hole remain follow-ups under #488 (#1742 to #1748).
[Objects](../../foundations/objects.md#holes)

Review of the first build found two gaps, both closed in the same change. A
`Sub[]` passed where a `Base[]` is wanted kept its element type packed while
the growth made `Base` holey, so its reads walked the sentinel: the element
types every edge relates are now joined before the decision, rather than
keyed alone. And a spread or `Array.from` copy, made with `slice`, kept the
holes that iteration reads as `undefined`: a copy by iteration now fills them
where its element type admits `undefined` and stops by name where it does
not.

## A started job's disk wait pauses its growth and resumes by rank (12-25)

For #1787 the coordinator approved keeping a disk-waiting job's started
entry, holding back its growth while it waits, and resuming it only through
a new start decision at its rank and arrival. On 12-24 a culprit search's
full-check run waited 4403 s for disk with 17.6 GiB still to come by its key,
and every agent waited behind that figure. In the full-check run logs of
12-18 to 12-24 four of six such waits came at a job's first action (release
builds of 432 s, 1007 s and 4403 s, an oracle capture of 177 s) and two in a
gate step's build. A pause that resumes without a decision lets the resumed
build grow into memory started meanwhile, and leaving the register loses the
entry's measure, children and status. The coordinator required that only the
waiting process pauses, that it resumes the same entry in the line holding
it (so lines name the entry they run inside), and that the disk is read again
after the resume. Review kept the pause until the resume's own start under
the line's lock, so a queued resume charges no start ahead of it. Because
pool branches cut before this change read the same line for weeks, the
resume carries its start's arrival and id in the fields every reader orders
by and keeps its own pid for liveness; an older reader counts a paused job
in full, which only makes it wait longer, and can order a resume otherwise
only on an exact tie of arrival, where neither reader over-commits. A gate
step's own disk wait is a follow-up.
[Workflow](../../workflow.md#the-machine)

## A gate step takes its build target's disk before memory (12-25)

For #1792 the coordinator approved admitting a Cargo step's build target by
statfs before its slots, lock and start in the machine's line, the route a
step's own temporary already took. In the full-check logs of 12-18 to 12-24
both disk waits inside a gate step were `doctests` waiting on its target
as its first act (0.4 s and 0.2 s of execution, then 4594 s and 10004 s for
disk), holding its four slots, the Cargo lock and its part of the run's
forecast. A live pause and resume between a step and its runner was
rejected: no measured wait needed it. The gap between the runner's reading
and the step's own is closed by a second reading in the runner, once the
start is committed and before the step is spawned: refused, the step is
requeued as a step that ends releases what it holds, and its part comes
back only in its next start's commit. Requeueing from the step's own
admission was rejected, since some steps print before it, one's shell
folds its status and the release build admits nothing. A wait inside a
step after it began is not handled; one found is reported as its own task.
[Workflow](../../workflow.md#the-machine)

## A key's history holds only measured peaks of one job (12-25)

For #1802 the coordinator approved recording only what a job's sampler
measured as its key's peak. On 12-25 from 18:22Z one agent job, a corpus HIR
comparison run as `admit.ts --key hir-compare` around `refusal-diff.ts`,
showed 82.9 GiB peak and 328.2 GiB to come on a 31 GiB machine, and every
agent and full-check job waited behind it for 25 to 48 minutes. A started
job had recorded the larger of its sampled peak and its nested children's
summed forecasts (#1101's forecast miss), and refusal-diff's four workers
each forecast the wrapper's whole peak under the same key, so tree 36's
recorded hir-compare peak went 1.2, 5.1, 20.6, 82.9 and 331.8 GiB in five
runs, while the job held at most 3.9 GiB. The same forecast misses inflated
other keys: gate-local 33.7, examples 31.2, local-gate 30.0 GiB. The demand
is now only logged. A key's peak describes one job of it, so one keyed job
inside a started job of its own key is that job's own work and claims no
growth (agree.mjs and the canonical environment's oracle entries execute
themselves again under their own key), and a second concurrent one beside it
is refused by name. A peak above
MemTotal is refused at record, ignored by a forecast and named by
`admit.ts --status` (JSON version 12, which no installed unit parses). The
claim sum already counted only live children, so it was left as it was. A
tree that has not rebased still records forecasts and still borrows the
impossible rows until it does. The 150 forecast rows the histories kept on
12-25 (matched to the byte with the log's miss high-water marks) are removed
only by `tooling/gate/forget-forecasts.ts --apply <sha256>` of a reviewed dry
run, with the owner's approval.
[Workflow](../../workflow.md#the-machine)

## Holes in an array of references: implementation reverted (12-23)

#1766 reverted #1421's landing (5e81110992), and with it
[the 12-21 entry](#holes-in-an-array-of-references-12-21), because core's
`c-compiles` went red
(`~/.cache/nts-full-check/runs/core-1c41f1e63eb7-20261222T163625Z`): the
proof joined the element types of any two arrays that met, so a `number[]` or
erased array beside a grown `string[]` became holey, and C refused the
reference hole check on a double or an `NtsValue` in `runtime/node` and
`runtime/web-platform`. The decision stood. #1421 relanded it (04929e3a8c)
and joined two element types only where their arrays can be one object, the
same type or two references (e283910917).
[Objects](../../foundations/objects.md#holes)

## A Rust input capture is read once, from its raw (12-26)

#1784: the wide check's rust-inputs step passed its wall bound on three runs in
a row with flat CPU. Each traced binary's raw capture was decoded three times:
the traced tests derived an attributed index from it and compressed it, and
coverage read that index back and derived the raw again to authenticate the
index, hashing every row on both sides. Only the validation pass between them
was the coverage's own work. Nothing else read the index. Coverage now derives
the rows straight from the raw, which needs no authentication against itself;
the index format, its reader and the authentication pass are deleted, and the
checks of the index reader that guarded a raw fact (child loader receipts bound
to their image and stopped request) moved into the derivation. The traced tests
read only each raw's terminal record and digest, in one streaming pass, for the
replay receipt that validation holds to the raw. Validation reports are version
7, without the index binding; version 6 reports still read. Reading reports
back shares their parsed table values instead of copying each on every lookup.

## Frame placement seals the collector descriptors (12-22)

For #1045 the coordinator approved placing native frames from the shared
memory analysis. The prepared program's cyclic layouts and buffered
allocations must stay within the analysis's descriptor proof. Native
preparation checks emission's descriptor answer and refuses growth. It
replays late rewrites only on failure to name the first pass that grew the
bound. Cold outlining reconstructs a terminal-only tag in the outlined body
to keep the synthetic call within that bound. [Memory](../../foundations/memory.md#decisions)

## Outlined payloads follow the product entry contract (12-22)

For #1045 the coordinator approved sharing the product's exit contract
between placement and verification of outlined bodies. A terminal
`nts_uncaught` can read its payload in the outlined frame until exit.
A library or Node addon can be called with a `NtsLanding`. It keeps the
payload past the frame and must use heap storage. [Memory](../../foundations/memory.md#decisions)
## Selection walks share physical project reads (12-27)

#1806 profiled decision time on the retained wide Rust input trace. Serial
native Program builds dominated the selector graph. The canonical step graph
and Rust declaration walk now share reads of the same project recipe within
one source, installed TypeScript and dependency catalog view. For example,
`example-refusals` and `compiler/core/tests/member_names.rs` both declare
`tests/programs/accessors/tsconfig.json`. They share its physical answer and
each retains its own validation and provenance. The caller supplies the slot
grant. A one-slot caller runs inline. Each lane lazily authenticates the
installation once and opens a separate Program transaction for each request.
This updates the
[11-18 scope decision](#project-reads-belong-to-one-selection-run-11-18)
and keeps the
[11-22 reader identity boundary](#program-transactions-produce-reader-identities-once-11-22).
[Workflow](../../workflow.md#decisions)

## A dispatch slot's outcome follows the product's supply contract (12-28)

For #1768 the coordinator approved separating where a virtual call's receiver
came from from whether its slot's implementation set is complete. A native
product's slot is complete from the program's layout rows and interface
defaults. The issue's premise that a Node addon imports implementations was
disproved: an addon instance crosses only as the receiver of its own methods,
and a foreign function returning a class object is refused (NTS1001). A
host-collected product keeps its slots open. Narrowing the join to the
receivers' allocated layouts is left to #1835. [Memory](../../foundations/memory.md#decisions)

## One ISA selection for native ThinLTO (12-28)

For #1837 the coordinator approved one native ISA selection for the runtime
and program compiles and the ThinLTO link. Clang's LTO backend uses the
driver's CPU for program IR that carries no per-function CPU attributes.
Passing the selected ISA lets the LTO optimizer inline runtime helpers into
that program. The CLI and benchmark harness instantiate the same selection.
Loop alignment keeps its compile and linker spellings. Baseline uses the
driver's baseline ISA, and the automatic cross recipes retain their target
defaults. [Native](../../targets/native.md#decisions)

The coordinator accepted the extra link work on the LLVM launch row
`rss-clbg-k-nucleotide-8192`. At parent `5de11c0addfc`, seven interleaved
links of the same objects took a median 2.713042 CPU seconds with the driver
default and 3.019749 with the selected ISA (1.113×). The corresponding
selected C link took 3.333737 CPU seconds. LLVM's launch instructions fell
from 156,566,152 to 121,607,342, with the same Node checksum. The added
link work pays for cross-unit inlining, and the compile-time tripwire keeps
its existing scope. Evidence: `~/.cache/nts-scratch/1837/launch-8192-decision.tsv`,
SHA-256 `ccd8155f15aa733ac1051a8567a8048ddc0c522acf84137b95e614e42b3b4f40`.

For the largest LLVM benchmark link the coordinator accepted the
matched-ISA cost at parity with C, with growth linear in runtime-helper
call sites. The selected `clbg-k-nucleotide` LLVM link took 1.674192 CPU
seconds versus 1.642088 for C. Across the retained program bitcode, the
extra CPU per direct `nts_*` call site spans 1.42×.

| Row | Program bitcode bytes | Extra link CPU s | Runtime call sites | Extra CPU µs per site |
|---|---:|---:|---:|---:|
| growth-grown | 5,044 | 0.011073 | 6 | 1,845.500 |
| rss-clbg-k-nucleotide-8192 | 45,564 | 0.306707 | 167 | 1,836.569 |
| rss-clbg-k-nucleotide-16384 | 45,568 | 0.312983 | 167 | 1,874.150 |
| rss-clbg-k-nucleotide-32768 | 45,564 | 0.433973 | 167 | 2,598.641 |
| clbg-k-nucleotide | 45,904 | 0.346728 | 162 | 2,140.296 |

[Measurement record](../native-thinlto-isa-proof-1837.md)

## Proofs carry across unchanged inputs (12-29)

For #1846 the owner approved on 2026-12-29 three workflow changes from the
coordinator's report of 12-28. A proof run at an earlier commit of a task
carries to the submitted commit when `git diff --name-only` between them
touches none of the proof's inputs; an empty diff, such as a reword, carries
every proof. The heavy proofs (the TypeScript and test262 records,
hir-compare, counts and `inner.ts`) read every path outside `docs/` and the
root's Markdown files, counts by group also `docs/foundations/`; the list was
checked against the static import closure of their drivers, whose only
`docs/` readers are the scratch keeper (no verdict) and the benchmark groups.

The first review lists every finding, ranked and marked blocking or
non-blocking, and a review with only non-blocking findings accepts; later
rounds review only the diff since the last reviewed commit. Minor defects in
code that never worked go to one `kind:backlog` batch issue per area.

From 12-14 to 12-28 about a fifth of tasks took three or more review rounds,
each rerunning every exact-commit proof. Since 12-22, core runs went red on
`jvm` or `jvm-verifies` five times, from two fixtures: a `tests/programs/`
fixture added with a compiler change (`81651a5f5709`) and a `tests/outcomes/`
fixture added alone (`b0f4b864bd12`), whose dispatch decline had no
`jvm-declines.known` row. An outcomes fixture now owes `jvm-verifies` at
landing, which needs no program oracles. The program steps, `jvm` among
them, need `program-oracles`, which the landing record measured at 1,158 s
wall for the whole corpus, more than the budget alone. A dry run of a sample
fixture change at `a8966cc85f` deferred them over the budget, with the fixed
`tests` step alone at 10.4 minutes. Running `jvm` at landing needs the
oracle capture and its consumers scoped to the changed fixtures, which no
landing scope does yet. [Workflow](../../workflow.md#decisions)

## The landing check is a tooling change's tree and test proof (12-29)

For #1846 the coordinator, under the owner's approval of the day, retired the
worker proofs of [12-03](#tooling-changes-prove-their-owed-tests-before-landing-12-03).
`check.ts --dry-run` runs `treeCheckSteps`, the `treeOnly` members of the
landing's own `landingSteps`; `--owed-tests` runs the landing's `tooling`
step with the same scope. The landing service runs every step of
`landingSteps`, and the `tree` and `as-is` forms never move to the full
check, so no tree check or owed tooling test is covered by the two commands
alone. #1844's worker queued about two hours over three attempts for a dry
run, and #1841's more than 34 minutes, before the landing ran the same
steps at its own rank. Both commands remain diagnosis tools.
[Workflow](../../workflow.md#decisions)
## A cited closed issue's scratch loses its regenerable build output (12-28)

On 12-28 a culprit-search core stalled for about an hour below the 40 GiB disk
floor while closed issues' scratch was kept whole for one cited file (#1740:
16 GiB of uncited objects and executables). The owner's deletion kind 15
(12-27: regenerable build output of closed issues may go without asking) is
now automated in the hourly sweep (#1840). The coordinator approved the design
with these terms:
- Build output is told by content, never by name.
- Citations count by path and by SHA-256.
- A cited folder is never removed whole.
- The receipt is written before anything goes, and each entry's identity is
  checked again before it is removed.
- Unknown state keeps the folder.
- Dry first: a count announces each entry, and only a later count's sweep
  removes it.

Emitted C or IR with no object beside it stays: text is often the evidence a
record reads. Review then required each removal to check the entry's physical
ancestry, a cargo target's whole inventory, and the same-directory rule at the
moment of removal. It also required that an unreadable linked companion keeps
the folder. [Workflow](../../workflow.md#decisions)

## Cores run on a six-hour cadence during the sprint (12-29)

For #1853 the coordinator, with the owner's approval, spaced the full check's
cores for the sprint. Measured on 2026-12-29: a core held 16-22 GiB for about
65 minutes (worst 3.5 hours), seven to ten times a day, and after two hours
unverified it outranked agents, whose compile jobs waited over 100 minutes.
A core on a newer `main` now starts at least six hours after the last green
core started, covering every landing since, and the stale-verified promotion
moved from two hours to six. Culprit probes, a red's confirmation, the cores
after a red and the core in the two hours before the nightly benchmarks are
not delayed. Both values are `CADENCE` in `tooling/full-check/schedule.ts`;
ending the sprint sets it back to `STEADY_CADENCE`. To be reviewed about
2027-01-05.

Later the same day the sprint's cadence also turned wide work off (#1882):
after every green core the controller went on to a wide run or a wide culprit
search, an hour or more each beside agents' work. An open wide search keeps its
probes. The nightly benchmark stays with the controller, in the night only: it
starts within three hours of its slot, and a night missed is not made up in the
daytime.
[Workflow](../../workflow.md#decisions)

## A long run's own holding bounds its growth (12-29)

For #1864 the coordinator asked the line to stop holding jobs for forecasts
that do not come true: a job's key peak is the largest of its runs, and a
long run that stays far below it kept others waiting with memory free. A
started job that has run an hour now counts at most the most it has held in
this run, plus half, less what it holds now. The setting is the one whose
shortfall in eight days of the line's log stayed inside the start floor (2 of
457 readings, 2.4 GiB at most); twenty minutes and a quarter more fell short
at one reading in eight, by up to 10.5 GiB. Counting the largest growth whole
and the others at half saved the most waiting in the replay but added the
most moments out of memory, so it waits for eviction. Each start's log now
records the counted jobs' charges.
[Record](admission-own-run-20261229.md) [Workflow](../../workflow.md#decisions)

## A landing waits by the same rule as every job (12-29)

The owner reminded the coordinator that waiting for a forecast of memory had
been decided against: a landing's steps now count only young jobs' growth,
as every rank's do, and no rank keeps the landing's p90 free, so a job waits
only while memory is short now. The landing's envelope and headroom, the
line's reading of the landing slice's charge and the trial's
`ADMISSION_RULE` switch went from the line, with the hour-old job's own-run
bound, which counted nothing under the young rule. A landing keeps its first
place in the line, the eviction watch never stops its jobs, and its slice
keeps `memory.low` at the landing p90. The watch now also counts a landing
step's 30 s wait for room, first in line, as a short machine, the owner's
idea that a landing takes what it needs without a reserve, and it stops the
next job 5 s after the last, not 15, while the machine stays short. The
landing's wait evicts only while available memory itself is below the start
floor: a wait for its own young run's growth ends within three minutes with
the memory there. In the replay of 12-26 to 12-29 the
landing steps' waiting fell from 333 to about 54 minutes and agents' by
4.5%, for 99 more evictions and 239 more minutes thrown away; no landing
job would be stopped.
[Record](admission-own-run-20261229.md) [Workflow](../../workflow.md#decisions)

## A nested claim adds nothing to its parent's growth (12-29)

The coordinator asked for the forecast code that can go before the young
rule's trial ends. A nested claim no longer adds to its parent's growth: the
parent's key peak was measured with its children inside its measure, and
the claims are kept only to refuse a second concurrent job of the parent's
key. Its `nested-forecast-miss` record, the Rust test `forecast-miss`
record, their `--status` lines and the one-time repair that read the nested
misses (`forget-forecasts.ts`, applied on 12-26) went with it. Borrowing a
key's peak from another tree's history stays: replayed without it, agents'
waiting fell a further 5% but one moment was left with 0.4 GiB available,
where the young rule alone kept 3.0 GiB.
[Record](admission-own-run-20261229.md) [Workflow](../../workflow.md#decisions)

## Only young jobs count, and a short machine evicts an agent's job (12-29)

The owner approved replacing the line's growth forecasts with measured
pressure and eviction (the tooling research of 12-29, trial 1). A start now
counts the growth of jobs younger than three minutes at their key's peak; a
watch held by whichever admit.ts holds the line's watch lock evicts the
newest admit.ts job of the full check's rank, else of an agent's, when
available memory stays below 3 GiB for 3 s or pressure reaches the line's
bound, and admit.ts runs it again in its first place. After two evictions a
job starts when its own forecast fits, or at the start floor when no other
agent or full-check job runs, and is not evicted again. In the
replay of 12-26 to 12-29 agents' waiting fell 21% with no moment out of
memory; pressure alone cut 37% but left five moments no eviction could
catch, so it was rejected. The 48-hour trial passes when agents' waiting is
at least 15% lower for a comparable load, no landing or measurement is
killed, the kernel kills nothing, the median landing takes at most 10%
longer and evictions throw away under 5% of job time; then the forecast
code listed in the record goes.
[Record](admission-own-run-20261229.md) [Workflow](../../workflow.md#decisions)

## A core runs the tooling tests its range reaches (12-29)

For #1854 the coordinator, with the owner told of the plan and its cost,
narrowed the core's tooling step. It held up to 16.6 GiB and 2.6 CPU-hours
and ran every test file on every core. A core now runs the files the changes
since the last green core reach, by the landing's selection, with the slow
list under the same rule, and every file on the first core after the daily
mark and whenever the reach is unknown. A tooling red is searched from the
last green core that ran every file. The cost: a tooling break no rule
reaches, such as #1852's tests that stage modules by a plain path string,
can take up to a day to show.
[Workflow](../../workflow.md#decisions)

## Scratch, runs and pins are cleaned by age (12-29)

For #1867 the owner approved replacing the disk cleanup that proved, from
citations, what could go, with cleanup by age, on one condition: the evidence
that matters is first copied to `~/.cache/nts-scratch/keep/`. The proofs were
about 9,000 lines with their tests, and each new citation form needed another
rule. `tooling/full-check/cleanup.ts` now removes a whole folder once nothing
inside it has changed for its root's days. systemd-tmpfiles was considered
and declined: it ages the files inside a folder one by one, which leaves half
a folder. The decisions it supersedes are the sweep's (11-08, 11-09, 11-29,
12-19), issue scratch retention (11-15, 11-27, 11-29, 12-01, 12-28) and raw
cost retention (12-19), with the nightly disk census. The coordinator reviewed
the first dry run before `CLEANUP_REMOVES` was set.

The first pass removed some cited folders: the hand-made list of evidence to
copy had left out citations of a whole folder and those in closed issues. So
the cleanup itself now looks for a folder's name before it goes (#1874), and
keeps and names one that is cited and not in `keep/index.tsv`. It proves
nothing from a citation: a mention it cannot place keeps the whole folder.
[Workflow](../../workflow.md#decisions)

## A weak alias class can contain a frame allocation (12-28)

For #1767 the coordinator approved keeping bounded alias widening and using
the solved graph to prove frame placement for its members. Each instance
needs a bound at its own frame and the repetition proof must establish one
live instance per activation. A path to a class counts as a path to each
member. The walk and the member scans use the existing work budget.
[Memory](../../foundations/memory.md#decisions)
## Sparse native table index (12-28)

For #1702, the coordinator adopted a sparse index of entry IDs and a
baseline-SIMD scan of the cached hashes for tiny reads. Narrow IDs buy lower
occupancy for the same index bytes. Wide IDs preserve the same byte budget.
The probe selects the width before scanning. A paired update carries a
resolved entry position on a hit and the insertion slot on a miss, so
reusing a hit bypasses the index. Every structural change invalidates the
generation token. The tree switch in #1833 owns the absolute probe budget.
[Hashing](../../foundations/hashing.md#decisions)
[Native index comparison](../native-table-index.md)
## One coarse table chooses a landing's steps (12-29)

For #1866 the owner approved replacing the traced selection with one table
from folders to steps (`tooling/gate/change-steps.ts`). Over the last 60
landings the traced selection took 66 to 588 s and several GiB, and chose 41
to 43 of 58 Rust targets for a typical compiler change, whose run is about as
long as all 58. The table answers in about a second. Over the same 60 it runs
the Rust tests for the same 43 landings, whole. The cost: a Rust test that
reads a file outside the table's rows is caught by the full check instead of
the landing, as is a Rust test reached only through the modules of a tool it
launches.
[Workflow](../../workflow.md#decisions)

## Waiting changes land together (12-29)

For #1865 the owner agreed to shared landings. A landing had checked one
change at a time, at about nine minutes and 15 GiB each, and ready branches
were being combined by hand. The landing service now stacks up to four
waiting changes and checks the stack once, with the union of their steps. A
red prefix only locates the change; the refusal comes from that change by
itself on main, since a red that needs another change is not its fault. The
rest is always checked again as a whole, which costs a second run after each
red. A jar conflict in the JVM runtime is built away in the replay.
## Nothing traces what a test reads (12-29)

For #1866 the owner approved deleting the machinery behind the traced
selection: the selector (`owed.mjs`), the recorded Rust reader inputs and
their audits (the `rust-inputs`, `gate-inputs`, `rust-runtime-structure` and
`cargo-watch-parity` steps), the file observer, the worker proofs, the
artifact shadow and the tooling load experiment. The separate `doctests` step
goes too: the `tests` step already runs every doc example in Cargo's first
pass, and a failing one fails it. The landing's table and the full check's
whole core replace all of it. The declared inputs stay, because fixtures, the
oracle's dependency identity and the records runs read them; the descriptors
and graph options only the selector used are gone. This supersedes the entries on
undeclared Rust reads, Rust input captures, selector records, doctest
preparation and the dry run's tree checks.
[Workflow](../../workflow.md#decisions)

## Pressure alone neither holds a start nor evicts, and no job waits for its whole forecast (12-29)

For #1864 the coordinator, under the owner's approval of direct workflow
changes, had memory pressure count only with memory short. On 12-29 the
watch evicted 30 jobs for pressure alone with 3.8 to 12.5 GiB available,
throwing away 4,047 s of runs, and the same bound held landing steps and
agents' starts for minutes with up to 15.7 GiB free. Pressure now evicts
only with available memory below the 4 GiB start floor (one of the 30
remains), and holds no start, since below the floor the floor already holds
it. The pressure with memory free came from reclaim and refaults spread over
the machine's work. A job evicted twice had waited for room for its whole
forecast, in strict order: from 07:57Z one with a 19.5 GiB forecast held 13
jobs behind it, the longest 22 minutes, with 10.8 GiB free. It now starts
by the same rule as every job and is not evicted again; a kernel kill of it
is recorded as any other.
[Record](admission-own-run-20261229.md) [Workflow](../../workflow.md#decisions)

## A landing's gate step never waits for its own run, and a narrowed step has its own forecast (12-29)

For #1864 the coordinator, under the owner's approval of direct workflow
changes, kept the three-minute forecast, which matched what arrived on 12-29
(196 GiB counted, 185 GiB fell), and removed two causes of waiting behind
it. A landing's gate step leaves out its own run's growth: at 08:09Z a
landing's `tests` step waited for its own landing's 12.9 GiB with 14.4 GiB
available. Only at the landing rank: there a wrong start is paid by
evicting agents' jobs, while a core's or an agent's run has nothing the
watch can evict, and its whole tooling (up to 17.8 GB) and Rust tests could
start in one second on 10 GiB of room and be ended by the kernel. A narrowed step keeps its peaks under its own key
(`tooling-reached`) in its tree's history: the landing's reached `tooling`,
which held up to 9.5 GB, had been forecast from the full check's whole
runs at 17.8 GB.
[Record](admission-own-run-20261229.md) [Workflow](../../workflow.md#decisions)

## AGENTS.md stays within what Codex reads (12-29)

For #1866 the coordinator, under the owner's approval of direct workflow
changes, bounded `AGENTS.md` at 32,768 bytes. Codex loads that much by
default and drops the rest without a word: at 36,648 bytes a session lost the end
of "The machine", which holds the measurement CPUs, core dumps, benchmarks and
"never edit a running gate script". Signalbox's own Codex workers have had a
higher limit since that morning; a Codex started any other way has not. The machine's safety rules now come before
landing, the mechanisms moved to the workflow page, and the `records` step
refuses a longer file.
## A benchmark record and its evidence are two files (12-29)

For #1866. The 66 committed runs held 1,029 MB in every checkout, and the
newest 38.6 MB: nearly all of it raw samples, build commands and logs that no
verdict, page or summary reads. A record now keeps what they read, about
2 MB for a nightly, and names one compressed evidence file of about 0.9 MB in
`~/.cache/nts-scratch/keep/nts-benchmarks/`. On the 66 runs, each taken as the
current one, the page, the summary and every own-best verdict are
byte-identical to the old reader's. Refusal reasons stay whole, though they
are 45% of a record. Rejected: keeping the evidence beside the record in Git,
which every checkout pays for; and shortening reasons. The existing records
are unchanged.
[Workflow](../../workflow.md#decisions)

## The committed benchmark runs are split too (12-29)

For #1866 the owner answered "Yes, convert the 66 old runs" (Signalbox
convert-old-benchmark-runs-1229) to moving the raw samples of the runs already
committed into the same kept folder. The publisher split them, so an old run
has the form of a new one. Every kept file unpacks to exactly the bytes git
held (`UNPACKED-SHA256SUMS` beside them, and the whole files stay in git's
history). The migrations ledger holds each file's blob before and after, and
its SHA-256 before, which a record may cite. The store now holds records only:
a whole run in it is refused, so the raw samples cannot return to checkouts.
[Workflow](../../workflow.md#decisions)

## The Rust test step's admission forecast is what its runs held (12-29)

For #1866 the coordinator, under the owner's approval of direct workflow
changes, removed the pad from the Rust `tests` step's admission forecast.
The forecast is the largest of the last five recorded whole-step charges of
the same workload, as for every step. The pad added the worst past
increase rounded up to a power of two, 2 GiB on 12-29, to forecasts of 6.2
GiB for steps that held 5.2 to 6.2 GiB. It dated from 12-02 (#1299), when
the line reserved memory for a landing. Replayed over the 68 recorded runs,
it cut shortfalls from 16 to 8. It did not prevent the largest, 0.97 GiB,
and none was beyond the 4 GiB start floor. It over-forecast by
0.88 GiB on average against 0.33 GiB without it.
[Record](admission-own-run-20261229.md) [Workflow](../../workflow.md#decisions)

## Oracle recording runs through the machine's line (12-29)

For #1866. `record-oracles.ts` recorded under `with-lock.sh`, the measurement
CPUs' mutex and quiet-core wait, and pinned each node run to CPU 4. On 12-29
three recordings waited more than five minutes for CPUs 4-5 while kswapd kept
them busy. What a recording keeps is node's answer, its count, and whether a
run used more than half of its CPU-seconds bound (15 s for a test, 60 s for a
benchmark); a row keeps no CPU figure. CPU seconds are what the process used,
not wall time, so waiting for another job adds nothing to them; the core they
run on does. They rise on an efficiency core or beside a busy hyperthread
sibling: `benchmarks/cases/jetstream-lazy-collections` records 32-40 s on CPU 4
and over 60 s in the gate. A quiet core is therefore not needed, and the
margin must be judged where the gate runs the oracle: anywhere in its mask,
efficiency cores included, so CPU 4, the machine's fastest core, was the least
careful place to judge it. The 31 drivers recorded in the 26 recordings still
in `~/.cache/nts-oracle-record` used at most 0.101 s, against a margin of 7.5 s
(`~/.cache/nts-scratch/keep/nts-scratch/1866-oracle-recording-cpu.tsv`, SHA-256
`4fc22f803ad1a6b5f11d724239d561b70bde273b7acf7bd506121682cc4b2546`).
Recording now starts through `admit.ts --key record-oracles`, keeping its
memory forecast and its place in the line, and its runs inherit the job's mask.
Rejected: pinning the runs to the efficiency cores, which ties the recorder to
one machine's layout when the job's mask is already where the gate runs.
[Workflow](../../workflow.md#decisions)

## The controller searches core reds; a person asks for the rest (12-29)

For #1866. The automatic wide culprit search and the culprit count probes
are removed. On the full check's journal since 12-26, the wide search ran 8
probes over 2.2 hours and was still open when the controller stopped: its
base had been held back past the last green wide run, so its range was 1,493
commits instead of 115, and it was set up 82 times, 79 of them refused by the
benchmark unit (`~/.cache/nts-scratch/1866/compare/table.md`, SHA-256
`0a2cebfacd64dd2e4a414db2e411f1530c668b07b6d74002da5c95dede0da1b8`). Its tip
check, carried benchmark nights and stale-rank yielding existed only for it.
A count is deterministic and takes no lock, and the core's own count runs
already narrow a count red's range, so a pinned-controller count probe in a
historical checkout measured what one `nts-bench --count` at each end shows.
Now the controller searches a core red's other steps as before. Each red wide
step and a red count step is kept in `state.reds` with its names, its range
and the command that follows it up, and `news` moves when a name first
appears. `bisect.ts` asks the controller for a search, keyed by steps, green
and red, which waits for every owed core and a deadline benchmark at each
probe boundary, survives restarts from its receipts, ends with a named
result, reverts only a proved culprit still on main when asked, and is
dropped only by `--withdraw`. A count red keeps the core red until it is
fixed, reverted or approved; nothing reverts it by itself, and `bisect.ts`
refuses the count step with the counting command.
Rejected: keeping the pinned-instrument count probes for the controller's
search, which cost about 170 lines for an answer two counts give.
[Workflow](../../workflow.md#decisions)

### Packed relative relocations on GNU Linux (12-30)

Native x86-64 GNU/Linux executable links may use packed ELF relative
relocations when a hard glibc requirement already establishes a loader
floor of 2.36 or later. The executable carries the loader's
`GLIBC_ABI_DT_RELR` marker. Plain relocations preserve the existing floor
when the packed link cannot establish that contract. Custom link policies
and cross targets keep their driver arguments. The bundled dependency
scanner reads resolved tool and operand paths and stores scalar switches
in the invocation identity.

See [Native](../../targets/native.md#decisions).

### Generic non-null assertions (12-30)

A non-null assertion on a type parameter keeps its representation. A move
into a slot of that parameter checks only the absences the slot cannot hold.
A failed check stops by name, so it cannot direct control to a handler. An
operation that JavaScript requires to throw on absence may raise its usual
TypeError.

See [Types](../../language/types.md#decisions).
### Class identity belongs to each evaluation (12-30)

For #1914. Evaluations of one declaration share instance layouts and member
bodies. A repeated evaluation gets its own constructor and class record,
with storage for its statics and the identities reached from its instances.
A proof that the class can run at most once preserves the existing static
representation, including direct calls and static slots.
[Objects](../../foundations/objects.md#class-evaluation)

### Generic results and receivers (12-31)

For #1935 and #1931. The checker types `f<number | null>(xs)` as `number`
where nobody wrote `f`'s result and its body returns `xs[1]!`, and it types the
`x` of `x?.n` as the constraint of `x`'s type parameter. Both answers are about
what a program may write, not about what the copy holds. One projection asks
the copy's bindings instead: the result of a call, the binding it fills and the
receiver of a member read. An unwritten result the checker leaves unexpanded is
the type of the body's one `return`, and a tagged value where several `return`s
differ.

See [Types](../../language/types.md#decisions).

### Falsy operands of a type parameter (12-31)

For #1945. The checker knows no falsy part of a type parameter, so it types
`x && y` with `x: T` as `y` alone. #1934 answered the direct uses by looking
back at the operator; a `let`, a result and a parameter lost the value. The
operator's own operands now decide what it answers in each copy, once, and a
fixed point over the program gives each name, parameter and result the answer
of what is put in it. No consumer looks at the operator. A program without such
an `&&` skips the walk.

See [Types](../../language/types.md#decisions).

### Missing record entries (12-31)

For #1951. Without `noUncheckedIndexedAccess` the checker types `rec[k]` of a
`Record<string, Cell>` as `Cell`, so a comparison with `undefined` folded to
false and a member read followed a null pointer. The absence is a fact of the
read, not of its type: the read of a string record answers it, and so does
every name, parameter and direct call's answer the program's syntax shows it
can reach. Passing it on is not stopped, because node does not stop there
either and a program may never look at it.

See [Types](../../language/types.md#decisions).

### Modules that wait (12-31)

For #1963. ECMAScript's async module evaluation counts pending dependencies at
run time because a host may not know the graph; nts does, so which modules
wait, for what and in which order is decided when the program is compiled, and
the program keeps one outcome for each import cycle. A module that waits is an
executable's: the coordinator decided that a library, a Node addon and a JVM
class refuse it by name, since the call that loads them returns first. Node's
warning about an unsettled `await` is printed without the source line, which the
program does not carry.

See [Modules](../../language/modules.md#decisions).
### Loops stay on 32-byte boundaries (12-31)

For #1978, decided by the coordinator. On a 64-byte boundary a function keeps
its place within the line in every link, and `printer-erased`, `node-utf8` and
`str-join` lose their slow links. Over every native row that is worth 0.5% of
the time. It costs 5.7% more code, 166 columns with a higher count, all of it
executed padding, and `dispatch` at the slower of its two speeds in every link.
Aligning only innermost loops, and bounding the padding, each left a row slow.

See [Numbers](../../foundations/numbers.md#how-native-code-is-built) and
[the measurements](../loop-alignment-1978.md).
### Fields only promised to be written (12-31)

For #1974. `class H { t!: T }` starts `t` as `undefined`, and a read before the
write followed a null pointer or answered zero. Marking every such field as
absent would tag its number and test its reference on every read, though most
programs write it at once. So the write is proved where the program's syntax
shows it, for every place that makes the object, and only a field without that
proof is a claim. Its reads are the missing record entry's (#1951): the same
tests, the same messages, the same folding of a test already answered. No
benchmark row declares one.

`declare t: T` has the same gap and is left with it. The converted benchmark
programs declare about 5,000 fields this way, and the proof covers few in some
of them: none of 472 in esprima-next, 28 of 217 in babylon, 140 of 377 in
espree, 70 of 179 in acorn. The rest would be tagged or tested in the loops
those rows measure. It waits for a representation of an absent number that
costs a number's own reads nothing.

See [Types](../../language/types.md#decisions).
### A parse's type is its place's (12-31)

For #1972, agreed with the coordinator. Only `JSON.parse(text) as T` was read
by a generated parser. An annotation, a result or an argument was refused, and
a cast one step after the parse read the untyped tree's storage as the fields
of `T`: garbage or a fault. The place a call is written into now gives it its
type, before lowering, so every form is the one parser. This supersedes
"[typed `JSON.parse` on C and LLVM](#typed-jsonparse-on-c-and-llvm-11-26)" in one
point: a parse whose objects' keys the program lists was refused, and is now
read with a check that the text has the type's own keys in its order. A text
that has not is a `TypeError` the program can catch, because one request with
an extra key must not end a server.

A dictionary or an array of tagged values that a parse built, typed or not, is
no object, tuple or `T[]`, so reading one as such stops by name. An empty array holds
nothing of another kind and is not stopped.

See [JSON](../../foundations/json.md#decisions).


### Observed JSON keeps the text's keys (01-01)

For #1977, the ordinary reader checks order on its slot-position walk where
keys are observable. The first difference takes the path that builds the
ordered record. Matching objects keep the ordinary layout. An extended
layout owns the record alongside the typed slots, so key observers read live
declared values and the record retains undeclared values. Unobserved typed
reads use the regular walk.

The coordinator assigned structured console inspection separately. It can
use the same ordered record as the other observers.

See [JSON](../../foundations/json.md#decisions).
### Arrays read out of an `any` (12-31)

For #1961. `v as string[]` out of an `any` believed that whatever array arrived
had a `string[]`'s slots, so an `any[]` behind it was read at the wrong width:
a crash or a wrong sum on C and LLVM and a `ClassCastException` on the JVM. A
check alone would have stopped programs that answered right, such as an empty
`any[]` a typed reader fills. So the array is built for its reader where the
program shows it can be, and the check is only for the rest. Widening the reader
instead would slow every typed array that reaches it, so a reader takes tagged
slots only where no typed array does.

Following every field, entry and element would be a second type system, so they
are one place. That alone checked reads in programs typed throughout: a
`number[] | null` field beside a `string[] | null` one went from 42 to 77
instructions a read on C. Believing the declared type there brings back the crash
for a slot an `any` was stored in. What separates the two is whether the source
has a conversion that looks at nothing, so those are collected and a read is
asked about only where one claims its type. A check at the store instead would
miss what a container holds, which only a read of it sees.

An empty array in a field or a dictionary has nothing for a check to find wrong,
and stopping there stopped programs that answered right. Its kind is not known
until something is put in it, so the array says so itself, by a descriptor of its
own. The first reader gave it its kind at first, which stopped a loop over an
empty field as an `unknown[]` before the field was filled with strings, and one
empty default shared by readers of two kinds. So only a write does, and a name
that outlives it is asked again. Keeping the first kind for good stopped one
scratch array that was cleared and filled as another kind, so an array made of no
kind is of none whenever it is empty. Giving the kind in the runtime, where an
array grows, would have cost every array that grows a comparison; the compiler
knows which names can be of one. Only an array that would have been checked anyway
can be one, and the comparison that passes a typed array is the one that sends
this to the slow path, so it costs no other read anything. Giving every `any[]` that state was
not taken: a later name of another kind could then stop a program whose `any[]`
name had already filled it.

The check found one array main itself built wrong: `[1, 2]` written for the
`(number | string)[]` of a tuple whose positions differ was a `number[]`, since
the erased slot says nothing of it. A literal written for one array type is now
built as that, as one written for a union already was.

See [Arrays under two element types](../../foundations/objects.md#arrays-under-two-element-types).
