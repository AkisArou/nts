# Benchmarks

```sh
cargo build --release -p nts-bench
./target/release/nts-bench          # everything
./target/release/nts-bench fib      # one case
```

Needs `clang` and `node` on `PATH`.

## What is being compared

Each case is one TypeScript source compiled four ways. The numbers that matter
are the gaps between them, not any single column.

| Variant   | What it is                                          | What the gap means                    |
| --------- | --------------------------------------------------- | ------------------------------------- |
| `C++`     | hand-written C++, what a C++ programmer would write | the ceiling                           |
| `nts`     | `src/main.ts`, compiled by this compiler            | —                                     |
| `nts f64` | the same, with number specialization **off**        | the gap is what the analysis is worth |
| `node`    | the same `.ts`, run on V8                           | the thing being replaced              |

`nts f64` is the column that makes a speedup a measurement rather than a claim:
one program, compiled two ways, run against each other.

**One reference per case, and it is C++.** There used to be two, `C (double)`
and `C (int)`, because it was not obvious which was a fair ceiling — and this
file carried a footnote apologising for that. The double one was really
answering "what does the conservative lowering cost", and `nts f64` answers that
better: it measures the compiler's actual output rather than a hand-written
simulation of it. So the reference is singular now and means one thing — what a
C++ programmer writes — and each `ref.cpp` says in a comment why that is what it
is for that program.

That makes `nts/C++` a ratio worth printing. It is not always reachable: `fib`'s
C++ uses `int64_t`, which nts cannot choose from the type `number` because
`fib(93)` overflows it. The row shows the gap rather than hiding it behind a
choice of reference. `fib` is also where that ratio was decomposed rather than
guessed at — compiling the reference a second time with an `int32_t` parameter
and a `double` result gives 485.93us against its own 301.96us, so 1.61x of its
1.70x is the representation and 6.5% is this compiler.

## Three kinds of row, and only one is about real programs

The table mixes three things and they are not the same evidence.

**Ported.** The eight `awfy-*` rows are Are We Fast Yet's own programs,
transcribed rather than rewritten, and its C++ port is the reference. Nobody
here chose what they do.

**Probes.** `elementwise` exists to ask whether the loop counter narrows to an
integer; `checksum` whether integer work stays integer; `erasure-*` what a
tagged value costs, in pairs where the two programs differ in exactly one thing.
These are diagnostics. They are worth having and they are *not* evidence about
real code, because the program was chosen knowing what would be measured.

**Real code.** `node-utf8` is the first: `runtime/node/internal/utf8.ts`,
imported unmodified, which is 176 lines of the Node implementation in this
repository written to *be* Node. It had been compiled only for reach — the
profile asks whether it lowers and nothing ever ran it.

It earned its place immediately. It was refused on the first attempt, because
`String.fromCharCode(a, b)` was not lowered and that is how the decoder writes a
surrogate pair. And it is the only row in the table where this compiler is
**3.03x behind node and 3.40x behind bun** — the generated C has thirteen
`nts_concat` calls in the decode loop, so `out += …` allocates a fresh string
and copies the whole prefix every time, where both engines use a cons-string and
flatten once.

**A real-code case may have no `ref.cpp`.** Transcribing a WHATWG decoder into
C++ so there is something to divide by is a second implementation to keep
correct — it would have to match this one's exact placement of U+FFFD on
malformed input or the checksum gate rejects it. The `nts/C++` column prints
`--` and the row is worth having against node and bun without one.

Two languages go into each binary. The harness and the reference are C++; the
generated program and the runtime are C. They are compiled separately rather
than by letting one driver guess from file extensions, and the `nts.cpp` shim
declares the generated entry point `extern "C"`.

Node strips TypeScript types natively, so `bench.mjs` imports the same
`src/main.ts` the compiler consumes. There is no second copy of the program to
drift out of step.

## Providers

**Every case runs under reference counting** -- what a shipped program uses.
NoGC never frees and is for testing only (the user, 2026-10-22: "I do not
think anyone should ship like this"), and `nts build` counts by default, so
the table measures the same thing. Until then a case chose: a `provider` file
saying `rc` beside an allocating one, NoGC otherwise, and `NTS_BENCH_RC=1` to
count everywhere -- so most rows measured a program nobody would run.

### What NoGC hid, when it was first asked

The middle column is what NoGC was hiding. The right one is what elision
recovered, in one night, from a pass that had none:

| row | NoGC vs C++ | RC, before elision | RC, the night after | RC, 2026-09-10 |
|---|---:|---:|---:|---:|
| `awfy-list` | 1.07x | **12.97x** | 1.79x | **1.84x** (0.84x node) |
| `awfy-queens` | 1.40x | 3.85x | 1.32x | **1.31x** |
| `awfy-permute` | 1.33x | 3.07x | 1.34x | **1.08x** |
| `awfy-nbody` | 1.14x | 2.13x | 1.87x | **1.11x** |
| `awfy-bounce` | 1.55x | 4.06x | 3.96x | **1.14x** |
| `awfy-towers` | 1.31x | 8.67x | 7.82x | **1.59x** |
| `accumulate`, `checksum`, `closures`, `dispatch`, `elementwise`, `loop`, `mandelbrot` | | *unchanged* | | |

Every row that moved allocates; every row that did not, does not. On `queens`
and `permute` reference counting now costs **nothing** — both land at their own
NoGC baselines, so reclamation is free on them.

**The fourth column is a column because the third was wrong for weeks and read as
current.** Four of the six had moved and nobody had re-run the table:
`awfy-bounce` by 3.5x and `awfy-towers` by 4.9x, the two rows this section goes
on to single out as the ones elision *failed* on. A reader — including the
author of this file, later that week — would have taken 7.82x as a fact about
the compiler in front of them.

So the columns are dated now rather than replaced. A row that is "1.79x" with no
date is a claim that ages into a falsehood without changing, which is the one
failure mode a number in a document has.

Measured 2026-09-10 on a quiet machine, both other lanes idle by arrangement, 58
of 60 cases clean; `generator` and `json-build-join` were spoiled by a third
session and are not in this table. `publish()` declined to rewrite the root
`README.md` for that reason, which is what it is for.

Three changes did that, and all three came from reading the generated C rather
than reasoning about the pass: `counted()` was counting compile-time nulls (65%
of `awfy-list`'s operations); a function that contains no store, no call and no
allocation cannot invalidate a borrow anywhere in its body, so it needs no
counting at all; and a store *into* a container cannot invalidate the container.
Then an interprocedural summary let a borrow survive a call to a function that
stores nothing, which took `Element#length` to zero operations.

`awfy-towers` was the row that refused all three, and the paragraph that used to
stand here explained why at 7.82x: `NTS_COLLECT_THRESHOLD` at infinity moved it
98.50us to 98.25us so the collector was not the cost, disabling candidate
buffering — unsound, and reverted — moved it to 81.5us, and what was left was the
sheer number of operations. Its hot pair call nothing, so the interprocedural
summary could not reach them; what blocked them was a store, and the open
question was whether that store could alias the slot the borrow came from.

**That row is now 1.59x and the question was measured and answered: no.** The
refinement is one line — a `FieldSet` on a different *field index* cannot
overwrite the slot a borrow was read from, whatever the objects turn out to be,
so `disk.next = top` cannot invalidate a borrow of `this.piles`. It is sound and
free and it was implemented:

    awfy-towers (rc)                       19.68 us without   20.17 us with
    retain/release, ten allocating cases   identical, every one

**Zero.** The borrows it would have helped are already elided by the
interprocedural summary and by the rule that a function containing no store, no
call and no allocation cannot invalidate anything. Reverted, and written down
here rather than in a commit message so the next reader of this paragraph does
not implement it twice.

Which leaves `awfy-towers` at 1.59x with no identified remaining cost, and this
section without a row that reference counting is visibly failing on.

### `objects` and what a column can and cannot say

`objects` is the case where the loop body is three arithmetic operations wrapped
in an allocation. clang removes a `malloc`/`free` pair whose result does not
escape, and V8 scalar-replaces the object; nts allocates anyway. Neither of them
is cheating — both are what those compilers do with a program whose objects are
provably local, and allocating anyway is a real gap rather than an artifact.

## Rules the harness enforces

Every existing reference source is declared once in its case's versioned
`ref.provenance.json`, under `references` by filename. An `nts-authored`
reference keeps `-Wall -Wextra -Werror`; a `third-party` reference lists its
`upstream` URLs and keeps the same optimization, LTO, CPU and loop flags with
`-Wno-error`. Its warnings are printed, and its source stays unchanged. Missing,
duplicate, unknown and stale declarations fail the harness check.


**Workload domains narrow generated inputs only, never what nts compiles.**
Beside an entry such as `case.ts` or `main.ts`, an optional `case.domains.json`
or `main.domains.json` declares `{"version":1,"functions":{"work":{"n":{"max":32768,"allowNaN":true,"reason":"bounded generated output"}}}}`.
Each exported function names its numeric parameters; every declaration requires
a nonempty `reason`, with optional finite `min`/`max`, `integer` and `allowNaN`
(both flags default to false). The differential clips boundary inputs to the
domain, preserves signed zero, retains NaN only when explicitly allowed, and
removes duplicate clipped values. Every backend and the Node oracle use that
same complete population. Unknown names, nonnumeric parameters and contradictory
bounds are errors. Subjects without a sidecar keep their existing inputs and
oracle identities.
Plans and records carry each declared domain and its constraint identity;
rewording a reason leaves that identity unchanged. The recorder tracks each
function's population separately: a smaller nonempty population requires a
change to that function's constraints, and a declaration for one function
cannot authorize lost coverage in another. Before migrating a legacy record
without function coverage metadata, re-record that subject's unchanged
population; only subjects acquiring or changing domains need re-recording.

**Every variant returns a checksum and the runner compares them.** A benchmark
that measured only time would reward a backend for computing the wrong answer
quickly. A case whose variants disagree fails instead of reporting.

**Inputs are opaque.** Each C variant reads its input through a `volatile`, and
each JS variant takes it from `argv`. A workload whose input is a compile-time
constant can be folded to a constant, and then reports an impressive zero.

**An event-loop workload answers with a promise.** A case's `work` has the
contract `(number) => number`, or `(number) => Promise<number>` for work that
runs on the event loop: timers, promise jobs and I/O completions run only after
the call returns, so the call is done when its promise settles. The contract is
read from the checker's type, so an inferred `async` return counts and a
program's own class named `Promise` does not. Every column waits for each
call's promise: node and Bun through `measureAsync` in `common/bench.mjs`, the
same warm-up, calibration, best of five and counting bracket with each call
awaited; the native columns through `common/settle.c`, which installs the
libuv host a standalone program's `main` installs and joins the promise on it,
ending the run by name when it does not fulfil with a number. libuv is built
from Node's bundled sources into the shared native dependency cache, with the
harness's own flags. The JVM's `common/BenchPromise.java` joins each promise
on `NtsEnv` and returns its number to the shared Java measurement loop.
A promised row does a fixed amount of work per call and never waits on the
clock, because a call's wall time is its cell: the `event-loop` group's rows
([async](../docs/language/async.md#rows)) say how each avoids the wait.

**Everything is built with `-flto`.** Not for speed — for fairness. A reference
variant defines its workload and `bench_run` in one translation unit, so clang
would inline one into the other; nts output is necessarily in a separate unit
and could not be. That gap would show up as a codegen defect that does not
exist.

**Node is timed inside its own process.** `bench.mjs` warms up for 20,000
iterations to reach a JIT steady state, then times a calibrated loop with
`process.hrtime.bigint()` and prints nanoseconds per operation. The runner
parses that number; it never measures the wall-clock of `node bench.mjs`, so
process startup and warm-up are excluded.

**The JVM warms until compilation is quiet.** `Bench.java` keeps the same floor
(20,000 iterations or 300 ms) and then warms on until a 200 ms window adds no
compilation time (`CompilationMXBean.getTotalCompilationTime`, no JVM flag),
capped at 5 s, after which the row is timed anyway and marked `warm-capped`
beside the table. A fixed warm-up timed C1 code wherever C2 landed late: five
JSON rows and `array-mutations` read 0.30-0.54 of their old figures once it did
not (2026-10-21).

**Some node rows are bimodal, and the table takes node at its best.** V8
settles `closures` at 3.3 or 7.1 us, about half the runs each; `strings` runs
1.6x slow about one time in eight; `array-from` spans 650-952 us (2026-10-21).
Best of five processes usually reaches node's fast mode, so a ratio is against
node at its best, the conservative comparison -- and a node swing between
sittings is node's, not ours.

**A question the compiler answers must cost an engine nothing.** The engine
columns run the same TypeScript the compiler reads, so source written for the
compiler is source node and Bun run. `runtime/web-platform/src/json/text.ts`
once asked `typeof nts_json_quote === "function"` in every call: free on every
nts backend, where the answer is a constant of the backend, and on Bun a lookup
of a name nothing declares, which it could not cache and which left the asking
functions unoptimised. Bun's `json-build-append` read 130.69 us against 7.06
without the question, `json-build-join` 135.61 against 12.25, and node paid
10-15% on the same rows (2026-10-23, CPU 4). Such a question is asked once, in
a module `const`, which the compiler reads as the question wherever the `const`
is read. The node and Bun columns of the rows importing `text.ts` measured
between 98b3c67be and the commit that says so are void.

**Best of five, after calibrating to ~100 ms of work.** The minimum is the run
least contaminated by the scheduler; a mean measures the machine's other tenants
as much as the code.

## Suite coverage

The [performance plan](../docs/plan.md#benchmarks) defines the benchmark
instrument and its workload scope.

### Octane 2.0

| Member or separate score | Row or exclusion |
| --- | --- |
| Richards | `octane-richards` measures Octane's prototype dispatcher. `awfy-richards` measures AWFY's class-based port. |
| DeltaBlue | The [Octane file header](https://github.com/chromium/octane/blob/570ad1ccfe86e3eecba0636c8f932ac08edec517/deltablue.js) specifies GPL-2.0-or-later, outside the [plan's licence scope](../docs/plan.md#benchmarks). The constraint solver also has an `awfy-deltablue` row. |
| Crypto | `octane-crypto` |
| RayTrace | `octane-raytrace` |
| EarleyBoyer | The [Octane file](https://github.com/chromium/octane/blob/570ad1ccfe86e3eecba0636c8f932ac08edec517/earley-boyer.js) is Scheme2JS output and embeds a runtime with no independent licence grant in the pinned source. The [plan's licence scope](../docs/plan.md#benchmarks) excludes unlicensed workloads. |
| RegExp | `jetstream-regexp-octane` |
| Splay | `octane-splay` |
| SplayLatency | Octane's separate [GC latency score](https://chromium.github.io/octane/) uses pause samples outside the [harness's fixed-work throughput contract](#rules-the-harness-enforces). |
| NavierStokes | `octane-navier-stokes` |
| pdf.js | The [Octane file header](https://github.com/chromium/octane/blob/570ad1ccfe86e3eecba0636c8f932ac08edec517/pdfjs.js) specifies GPL-2.0-or-later, outside the [plan's licence scope](../docs/plan.md#benchmarks). |
| Mandreel | The [Octane workload](https://github.com/chromium/octane/blob/570ad1ccfe86e3eecba0636c8f932ac08edec517/mandreel.js) is Emscripten output, outside the source-language workload scope also applied in the [JetStream inventory](cases/jetstream-json-stringify-inspector/inventory.json). |
| MandreelLatency | This [separate compiler latency score](https://chromium.github.io/octane/) uses the same Emscripten output as Mandreel and falls outside the [harness's fixed-work throughput contract](#rules-the-harness-enforces). |
| GB Emulator | The headers for [part 1](https://github.com/chromium/octane/blob/570ad1ccfe86e3eecba0636c8f932ac08edec517/gbemu-part1.js) and [part 2](https://github.com/chromium/octane/blob/570ad1ccfe86e3eecba0636c8f932ac08edec517/gbemu-part2.js) specify GPL-2.0, outside the [plan's licence scope](../docs/plan.md#benchmarks). |
| CodeLoad | This [loading and parsing workload](https://github.com/chromium/octane/blob/570ad1ccfe86e3eecba0636c8f932ac08edec517/code-load.js) measures runtime `eval`, outside the [plan's workload scope](../docs/plan.md#benchmarks). |
| Box2DWeb | `octane-box2d` |
| zlib | The [Octane driver](https://github.com/chromium/octane/blob/570ad1ccfe86e3eecba0636c8f932ac08edec517/zlib.js) loads generated asm.js through `eval`, outside the [plan's workload scope](../docs/plan.md#benchmarks). |
| TypeScript | `jetstream-typescript-octane` |

### Computer Language Benchmarks Game

| Member | Row |
| --- | --- |
| binary-trees | `clbg-binary-trees` |
| fannkuch-redux | `clbg-fannkuch-redux` |
| fasta | `clbg-fasta` |
| k-nucleotide | `clbg-k-nucleotide` |
| mandelbrot | `clbg-mandelbrot` |
| n-body | `clbg-nbody` |
| pidigits | `clbg-pidigits` |
| regex-redux | `clbg-regex-redux` |
| reverse-complement | `clbg-reverse-complement` |
| spectral-norm | `clbg-spectral-norm` |

### ARES-6

| Member | Row |
| --- | --- |
| Air | `ares6-air` |
| Babylon | `ares6-babylon` |
| Basic | `ares6-basic` |
| ML | `ares6-ml` |

## Adding a case

A directory under `cases/` with `tsconfig.json`, `src/index.ts`, and:

- `nts.c` — declares the generated function and calls it through a `volatile`
- `ref-double.c` — the same algorithm by hand, in doubles
- `ref-int.c` — the same algorithm by hand, in native integers
- `bench.mjs` — imports `./src/main.ts` and calls `measure`

Each C file defines `double bench_run(void)`; `common/main.c` supplies `main`.
