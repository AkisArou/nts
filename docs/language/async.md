# Async

How promises, `async` functions, generators, timers and the event loop behave
in a program nts compiles, and which loop runs the program on each target. For
anyone writing asynchronous TypeScript for nts, or bringing up a new host.
Rejections that end the program are also in [errors.md](errors.md); the
targets themselves are in [targets/](../targets/README.md).

## Three layers

| Layer | Who owns it | How many |
|---|---|---|
| `async`/`await` and generators | the compiler | one lowering, shared by every backend |
| promise semantics, microtasks and the checkpoint | the runtime | two implementations built, one contract: the C runtime (for C and LLVM) and the JVM's (`nts.rt.NtsPromise`); a third is designed to be generated into each Wasm module |
| the loop, timers and I/O completions | the host | one per environment (table below) |

Promise ordering is specified and observable, so it is never handed to a
platform primitive with an ordering of its own. The one exception is a
Chromium renderer, where nts uses Blink's microtask queue rather than run a
second one beside it. The three runtime implementations keep one contract by
cross-reference, checked by ordering fixtures compared with node; one contract
for every backend, enforced by shared ordering fixtures, is decided
([Decisions](#decisions)).

## Promises

- A promise settles once; a second resolution is ignored.
- Reactions run in the order they were added, each as a microtask. Subscribing
  to a promise that has already settled queues a microtask; it never runs the
  reaction inline.
- Resolving with a promise adopts it in two microtasks. Resolution reads a
  thenable's `then` synchronously, including any getter, and saves the callable
  for its job. A getter that throws rejects immediately. Once the job starts,
  the first resolve or reject callback claims the pair, and a throw from
  `then` rejects only while that pair is still open. Plain values fulfil directly.
- `.then`, `.catch` and `.finally` work as methods on any promise, with one
  function type per handler; a `finally` callback that can return a promise is
  refused. `Promise.resolve`, `reject`, `all`, `race` and `withResolvers` are
  provided. `Promise.resolve(p)` of a promise is `p` itself. `all` and `race`
  take arrays, tuples, sets, strings, and builtin key or value iterators. They
  accept values as well as promises. `all` settles one microtask after its
  last element, as node's does. Iterators with user-defined steps and map
  entry pairs are refused (NTS1001). `Promise.allSettled`, `any` and `try`
  are not provided (NTS1100).
- For a fixed tuple, `Promise.all` shares one typed state record across the
  element jobs. It saves the source promises in input order. The first
  rejecting job rejects the result, and the final fulfilling job reads each
  source at its payload type and builds the result tuple. A repeated promise
  still registers one job per input position.
- In the native array path, the element jobs share one state allocation with
  a slot per input position. The result array's layout determines how the job
  writes its fulfilled value.
- `new Promise(executor)` compiles where the executor is an arrow written at
  the call: it runs synchronously, and `resolve(v)` settles the promise. A
  `resolve` or `reject` stored, captured or passed on is one function object
  per executor, and the first of the pair to be called wins. An executor that
  is not an arrow written at the call is refused.

## Async functions

An `async` function, method or arrow compiles to a state machine whose locals
live in a frame object, so nothing is held on a suspended native stack:

- The body runs synchronously up to its first `await`.
- `await p` on a promise resumes one turn after `p` settles, as node's does.
  `await v` on any other value takes one turn, and on a thenable one turn more.
- `return p` with a promise adopts it, two turns later.
- A `throw` rejects the function's promise, and a rejection is an edge into a
  `catch` around the `await`; a `finally` that spans an `await` runs on every
  way out.
- `await` at the top level of a module makes the module wait; see
  [modules.md](modules.md#top-level-await).

## Generators

`function*` declarations and expressions, `yield` and `yield*` (as statements),
generator methods (including `*[Symbol.iterator]()`) and a generator read through
`Generator<T>` compile, as do the `next()`, `return()` and `throw()` methods. A
`for...of` over a generator allocates nothing per element, and one left early
closes the generator, which runs every `finally` around the `yield` it stopped
at. A throw that escapes a resumption completes the generator and reaches
the handler of the walk or the resumption call, or a caller.
A subsequent `next()` answers done. If a throw already left a walk's body,
it takes precedence over a throw from closing the generator.

`it.throw(reason)` raises the reason at the suspended `yield`. The generator's
catch and finally blocks run as they would for a throw written there. For an
unstarted or completed generator the reason goes straight to the requester.

Refused, by name:

- the value of a `yield` (`const v = yield x`, a two-way generator, and the
  `next(v)` that sends it) and the value of a `yield*`;
- `throw()` on a synchronous generator that may delegate with `yield*`.

## Async generators and `for await`

An `async function*` compiles, walked by `for await...of` or asked by hand:
`next()`, `return()` and `throw()` each answer a promise of their own, and a
request made while another is being served waits its turn. `yield` awaits its
operand and `return` its value, and `yield*` over another async generator hands
every request on to it.

Which of two shapes a generator's frame takes is decided per `AsyncGenerator`
type, before any body is lowered (`hir::lower::queued_generators`):

| | where | a step |
|---|---|---|
| direct | everything that holds one can only walk it, one walk at a time | the walk makes a promise, the body settles it with *done*, and the element stays in the frame |
| queued | something calls `next()`, `return()` or `throw()`, the generator escapes, or a host can hand one to an exported function | a request: its own promise and its own `IteratorResult`, served in order |

The body settles, not whoever resumes it: nothing is standing around a
resumption when it ends. A `for await` left early closes its generator and
waits for it, as `return()` does.

`for await` over a **synchronous** sequence walks it as `for...of` does and
spends the microtasks the language's `AsyncFromSyncIterator` would
(`hir::lower::for_await`). It makes no object for one. It awaits the value
from a written iterator's `next()` even when the result says it is done, and
the value from `return()` when the loop closes it. An error that leaves the
loop still takes precedence over a rejection from `return()`.

Awaiting a plain value costs its microtask and no promise allocation
(`hir::settled`). Refused, by name:

- `for await` over an `AsyncIterable` object, as ``NTS1001 a `for...of` over `AsyncIterable` ``;
- the value of a `yield*`, and the value a finished generator returned;
- a `throw()` that `yield*` would hand to a synchronous iterator, and a `yield*`
  in an async generator over a synchronous iterator with a `return`;
- a request of a generic async generator with more than one element type.

## The checkpoint

Compiled code runs inside an entry and an exit. When the outermost exit is
reached, after the module's top-level code and after every task the loop runs,
the runtime runs a **checkpoint**:

```text
checkpoint:
    do {
        run every queued tick
        run microtasks until the queue is empty
    } while (ticks are queued)
```

A tick queued by a microtask runs in a second pass of the same checkpoint,
before any macrotask. Hosts run every task through the runtime (`nts_task_run`),
which adds the entry and exit around it, so a host cannot skip a checkpoint.
On GTK, Apple and Windows a callback from the platform's own loop that returns
to it is a checkpoint too.

The tick queue exists on every runtime, ahead of the microtasks, as node's
`process.nextTick` queue is. Nothing a compiled program writes reaches it yet:
`process.nextTick` is not provided.

`queueMicrotask(f)` puts `f` in the microtask queue behind the promise
reactions already there. A Chromium program takes it from Blink.

## The event loop on each target

On native targets the host provides the loop and timers through one
interface, `NtsHost` in `runtime/c/nts_runtime.h`: posting a task, posting a
delayed or repeating task and cancelling it, posting from another thread, the
owner-thread test, and optional entries: running one turn of the loop,
counting operations the program still awaits (so a loop that ends when it runs
out of work does not end early), and, for Blink alone, taking over the
microtask queue, plus access to a native libuv loop for I/O primitives.

| Target | The loop | Timers |
|---|---|---|
| a native command-line program (C, LLVM) | libuv's default loop (`runtime/c/nts_uv_host.c`) | libuv's |
| GTK | a GLib source on the default main context turns libuv's loop (`nts_glib_host.c`) | libuv's |
| Apple, in a program that uses Objective-C or a framework | the main `CFRunLoop`, so `NSApplication`'s too, turns libuv's loop (`nts_cf_host.c`); other programs use plain libuv | libuv's |
| Windows | libuv's, with a watcher thread on its completion port and a message-only window (`nts_win_host.c`) | libuv's |
| Chromium (opt-in, Linux x86-64) | Blink's; nts uses Blink's microtask queue | Blink's, through `nts:dom` |
| a Node addon | none of nts's: the addon installs no host, so a timer the program posts stops it by name ("before a host was installed"); `runtime/node`'s own modules use node's timers | none ([node addons](../targets/node-addon.md)) |
| the JVM | the program's own thread runs the runtime's queue and timer heap (`NtsEnv`) | the runtime's, on a virtual clock in the default environment |
| Wasm (Binaryen design) | the JavaScript host's | the host's `setTimeout` and `setInterval` |

`nts check` links a deterministic test host instead, with virtual time and no
I/O, so promise ordering is reproducible.

A standalone libuv runner installs its host with a null loop. The first
task, timer, pending operation or request for the backend creates the default
loop and its handles. Native Node I/O asks the installed host for that loop;
a Node-API addon uses its explicit hosted loop first. An unused host runs and
shuts down without creating them. A foreign completion posted before activation stays queued and can run
on the owner without creating a loop. Explicit loops, including the GTK,
CoreFoundation and Win32 adapters, are installed eagerly.

On supported dynamic ELF links, a scoped `--as-needed -lm` follows all library
inputs. ThinLTO clang links retain libm only when live code needs it; non-LTO
GCC links can still retain it through dead runtime math references. Scoping is
decided once from the driver command before adding library flags. Initially
static drivers and Zig preserve their existing math flags.

Activation replaces only callbacks read by the owner thread. The foreign-post
entry, owner query, checkpoint policy, native-loop accessor and state stay fixed
after installation.
The foreign queue's mutex publishes its wakeup target after the async handle
is initialized and signals any posts already queued. Such posts may arrive
while the owner runs a previously detached foreign batch; activation must wake
them before the loop can block. Task, timer and pending-operation callbacks then execute
without an activation check. Promise and microtask processing stays in the
runtime's existing queues and checkpoint.

On the JVM, the default environment (the one a runnable jar uses) advances a
virtual clock: a timer fires when nothing else is runnable, in deadline order,
without waiting out its delay as node would. A promise does not cross a Node addon's boundary
yet ([node addons](../targets/node-addon.md#decisions)), and on Wasm, by
design, a promise an export returns becomes a JavaScript promise, whose
reactions run on the host's queue (register
[C-5](../open-questions.md#4-concurrency-and-async)).

## Timers

`setTimeout`, `setInterval`, `clearTimeout` and `clearInterval` are provided on
C, LLVM and the JVM, and designed for Wasm.

- **The timer handle** follows the checked declaration. The DOM overloads use
  numeric handles. Node's overloads use the runtime's `Timeout` class, with
  object identity and the same storage and method dispatch as other classes.
  Either clearing function accepts a `Timeout` from either scheduling
  function. The Node source provider owns timer policy, including reference
  state and refresh, and drives its duration queues with one host timer.
- **The numeric timer delay**, on native targets and the JVM, is node's: under
  1 ms, `NaN` or past 2^31 - 1 is read as 1, so `setTimeout(a, 1);
  setTimeout(b, 0)` runs `a` first (`nts_set_timeout`). The runtime truncates
  what every host is given to whole milliseconds, by one rule (`nts_delay`)
  rather than in each host. Wasm, by design, hands the delay
  to the JavaScript host, and Chromium applies HTML's rule.
- **Equal deadlines** fire in the order the timers were created.
- **Refused:** a timer that forwards arguments to its callback
  (`setTimeout(f, 10, x)`), a callback that is not a function, and a
  `clearTimeout` with no argument.

`setImmediate` is a node global, absent from the default library.

## Unhandled rejections

A promise rejected with no handler is a candidate; at the end of the outermost
checkpoint, the first candidate still unhandled, in the order they rejected,
ends the program as an uncaught error. A candidate that gets a handler before
then is released while the drain runs, so a loop that catches a rejected `await`
each turn holds a bounded number of them. On C, LLVM and the JVM the line names the actual object's class and its
fixed string `message` field (`nts: uncaught RangeError: boom`), or prints the
thrown primitive value itself. The exit status is 1. On Wasm, by design, the
reason is thrown to the JavaScript host.

## Threads

Compiled code runs on one thread, the one that owns its runtime. A completion
from any other thread reaches the heap only by posting through the host
(`post_from_any_thread`). Under libuv the owner is the thread that installed
the host, and a callback entering compiled code from another thread stops the
program by name. With no host installed, as in a Node addon or a library, the
owner test answers true and a foreign thread is not detected; the runtime is
decided to check every entry from a thread it does not own
([Decisions](#decisions)). There are no workers yet, and no
`SharedArrayBuffer` or `Atomics`; what they are to be is decided
([Decisions](#decisions)).

## Decisions

- **A standalone libuv host acquires its loop on demand.** Explicit-loop
  embedders stay eager; activation changes owner-only callbacks and publishes
  the foreign wakeup under its queue mutex
  ([log](../records/notebooks/decisions-log.md#native-loop-initialization-follows-scheduled-work-11-20)).

- An unhandled promise rejection follows the same per-target split as an
  exception escaping a host callback ([errors.md](errors.md#callbacks-a-host-invokes);
  10-27,
  [Language and hosts](../records/notebooks/decisions-log.md#language-and-hosts-10-27)).
- Workers are isolated heaps with non-atomic reference counts, permanently;
  sending without a copy may come later (10-27, M2,
  [Memory management](../records/notebooks/decisions-log.md#memory-management-10-27)).
- The clock and randomness come from the environment, with a virtual clock and
  seeded randomness under the differential tests (10-22, decision 2,
  [Builtins and runtimes](../records/notebooks/decisions-log.md#builtins-and-runtimes-10-22)).
  The JVM's virtual clock in a runnable jar is not that.
- **A worker is the web `Worker` API first:** a thread per worker, an
  isolated environment, structured clone and transfer, and literal hashes per
  thread; node's `worker_threads` maps onto it later (C-1; 10-28,
  [log](../records/notebooks/decisions-log.md#memory-concurrency-and-interop-10-28)).
- **`SharedArrayBuffer` and `Atomics` rest on C11 atomics,** in memory stage 9.
  `Atomics.wait` works on the main thread on native, as in node, and is
  refused in browsers and Chromium, as HTML has it (C-2; 10-28,
  [log](../records/notebooks/decisions-log.md#memory-concurrency-and-interop-10-28)).
  On Android they need API 33 ([JVM](../targets/jvm.md#decisions)).
- **One rule for threads nts does not own:** the runtime checks every entry
  from such a thread; a callback is carried to the owner thread; a call that
  must return a value from another thread is refused (C-3, I-3, record
  [0018](../records/0018-module-evaluation-and-the-library-abi.md); 10-28,
  [log](../records/notebooks/decisions-log.md#memory-concurrency-and-interop-10-28)).
  Partly built: under libuv a foreign entry stops by name; with no host
  installed, nothing is checked.
- **One async ordering contract for every backend,** enforced by shared
  ordering fixtures (C-4; 10-28,
  [log](../records/notebooks/decisions-log.md#memory-concurrency-and-interop-10-28)).
- **Native `setTimeout` clamps its delay as node does,** and browsers and
  Chromium as HTML does; a two-arm fixture pins both (C-6; 10-28,
  [log](../records/notebooks/decisions-log.md#memory-concurrency-and-interop-10-28)).
  Built for native and the JVM (`tests/programs/a-timer-delay-under-one`).
- **Generators, the iteration protocol and `using`** get the full protocol,
  built in phase 3 (L16; 10-28,
  [log](../records/notebooks/decisions-log.md#language-10-28)).

## Rows

### event-loop

Each row's call answers with a promise of its checksum, and every column
waits for it: node and Bun by `await`, the native columns by joining it on
the libuv host. A row does a fixed amount of work per call and never waits
on the clock. Timers that fire after `setTimeout(f, 0)` are not a row,
because the 1 ms floor would time the loop's idle wait.

- `event-loop-promises`: await in a loop and a Promise.all fan-out, the microtask path
- `promise-all-tuple`: Promise.all over three values of different types, taken apart as a tuple
- `promise-all-over-set` collects values from a set
- `promise-race-over-set` settles with the first result from a set
- `event-loop-timers`: setImmediate turns, each arming and cancelling timeouts
- `event-loop-files`: writes, reads and removals through node:fs/promises, sixteen at once
