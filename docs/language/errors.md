# Errors

How exceptions behave in a program nts compiles: what `throw` and `try` do,
which errors a program can catch, how an uncaught error is reported, what
happens when a callback the host invokes throws, and what is missing. For
anyone writing TypeScript for nts, or porting a program that relies on
exceptions. Promise rejections are also in [async.md](async.md).

## Exceptions

`throw`, `try`, `catch` and `finally` mean what they mean in JavaScript:

- any value can be thrown, and `catch (e)` receives it as `unknown`; a bare
  `catch { }` is allowed;
- a `finally` runs on every way out of its `try`, and a `return`, `break` or
  `throw` inside it replaces the completion that was leaving;
- a `throw` in an `async` function rejects the promise it returns, and a
  rejection reaches a `catch` around the `await` that receives it;
- a `throw` that escapes a generator reaches the caller that resumed it. A
  synchronous `it.throw(reason)` raises the reason at the suspended yield.

The provided error classes are `Error`, `TypeError`, `RangeError`,
`SyntaxError`, `ReferenceError`, `EvalError`, `URIError` and `AggregateError`,
each with `message` and `name`. `new Error(message, { cause })` keeps `cause`.
An `AggregateError` stores its `errors`, but reading them back is refused. A
program's own classes may extend any of these, and `instanceof` tells them
apart. `SuppressedError` and `Error.captureStackTrace` are not provided.

## How a throw travels

A `throw` inside a `try` of the same function is a jump to its handler. A
throw that has to cross calls travels by ordinary returns: each function on
the way from a `try` down to code that can throw is compiled a second time, as
a **raising copy**. In a raising copy a `throw` records the value and returns,
and each caller tests for it after the call and either jumps to its own handler
or returns in turn. There is no unwinder and no stack walk: the cost is a test
after each call that can raise, and the releases reference counting inserts
run on the way out as on any other return (record
[0343](../records/0343-a-handler-edge-across-a-call.md)).

Both runtime transfer points, `nts_raise` and `nts_uncaught`, take ownership of
the thrown value. A borrowed value acquires its own reference; an owned
temporary moves. A handler or surviving host boundary releases that reference
after using the value. The process-exit path need not release it.

## Which run-time errors a program can catch

Every explicit `throw` is catchable. So are the errors compiled code raises
itself, with node's class and message:

- `ReferenceError` for a binding read before its initialization, and for
  `this` in a derived constructor before `super()`;
- `TypeError` for an assignment to a `const`, and for a failed checked
  assertion (`v as T` on an erased value, `x!` on a reference) where the
  function can carry a throw ([types.md](types.md#casts));
- `RangeError` and `TypeError` for the preconditions of `ArrayBuffer`,
  `DataView` and the typed arrays (an invalid length, a misaligned offset, a
  detached buffer);
- `RangeError` for a `bigint` divided by zero or raised to a negative power,
  and for a 64-bit integer a native function hands over as a number
  (`AsNumber`, [numbers.md](numbers.md#scalar-types)) past 2<sup>53</sup>;
- errors thrown by library code written in TypeScript;
- `RangeError: Maximum call stack size exceeded` for compiled recursion that
  exhausts the stack, on C and LLVM ([Decisions](#decisions)). The JVM throws
  its `StackOverflowError` instead (#1141), and a runtime helper written in C
  that recurses (an array's text) is not checked and stops by name.

Other errors JavaScript throws are not catchable today. The program stops by
name instead, whether or not a `catch` surrounds the site:

| What happens | node | nts |
|---|---|---|
| a frame or a C runtime helper deeper than the stack check's margin | `RangeError: Maximum call stack size exceeded` | `nts: refused: the call stack is exhausted: unbounded recursion, ...`; no handler on Windows |
| a `bigint` result past 128 bits | (node's bigints are unbounded) | `nts: refused at run time: a bigint past 128 bits, which this runtime does not hold` |
| `BigInt(1.5)` | `RangeError` | `nts: refused: 1.5 is not an integer, so it has no bigint` |
| an index past the end, where the type says the element exists | `undefined` | `nts: refused: index 5 is outside [0, 3)` ([types.md](types.md#when-a-types-claim-is-false-at-run-time)) |
| a `this` that is not the declared `this:` type | reads on, or throws later | stops by name ([functions.md](functions.md#this)) |

These stops end the process with `abort` (status 134), as do the run-time
refusals the compiler emits where it cannot carry a construct further
(`nts: refused at run time: ...`). A failed checked assertion that no handler
can receive is the exception: it prints `nts: refused: ...` and exits with
status 1. Everything JavaScript throws is decided to be catchable
([Decisions](#decisions)).

## Throws that escape a `try`

A raising copy exists only where the compiler can see which function a call
reaches. Where it cannot, the throw is not carried to the handler: it ends the
program as an uncaught error, where node would catch it. This is a silent wrong
answer, recorded as an outcome on C, LLVM and the JVM:

| The call inside the `try` | Recorded as |
|---|---|
| a generator made by another function, stepped here | `tests/outcomes/a-generator-passed-in-and-stepped-inside-a-try-ends-the-program` |

A call through a value is carried: a callee held in a parameter, a variable
(`const g = make(); g()`, `f.bind(...)`), a class field (`h.f()`), an object's
field or an optional field is asked whether it can raise, and a `try` around
it keeps its handler.

A getter or setter is a call too, and its throw is carried however the member is
reached: by name, `static` or through `super`, by a key the run decides, through
an interface that one class implements with a getter and another with a field, and
by the reads that name no member (`Object.values`, `Object.entries`, a spread, a
pattern).

Where a function's raising copy cannot
be built at all, a `try` that would need it is refused at compile time
instead, as ``a function that itself calls something whose `throw` cannot be
carried``.
The fix is decided: a raising flag in the calling convention of every indirect
call, as Swift has ([Decisions](#decisions)).

## Uncaught errors

A throw no handler catches ends the program. On C, LLVM and the JVM the report
is one line on standard error, and the exit status is 1, as node's is:

```text
nts: uncaught Error: boom
```

The line names the class and the message of an error object, or prints a
thrown string, number, boolean, `null` or `undefined` as itself. Output the
program wrote before the throw is kept. Node also prints the throwing source
line and the stack; nts has neither (below). A promise rejection that no
handler takes by the end of its turn is reported the same way, including the
actual object's fixed string `message` field (`nts: uncaught RangeError: boom`;
[async.md](async.md#unhandled-rejections)). Node's report format is decided,
its cost measured first ([Decisions](#decisions)).

For a compiled throw with no handler, a host landing receives the original
value. Terminal reports use the runtime's fixed message projection for errors
with plain fields. For an error with a name or message getter, the terminal
report reads `name` once and then `message` once through the receiver, and
prints the resulting Error text. If a getter throws, the report stops reading
members, prints `nts: uncaught [object Error]` and exits with status 1. Node's
constructor label and additional reads during inspection belong to its stack
report format, which is deferred with stack traces.

## Callbacks a host invokes

An exception that escapes a callback a host invokes (a GTK signal, a Windows
Runtime event, a timer) is the program's uncaught error, and the target
decides what that does:

| Target | The rule | Built |
|---|---|---|
| a command-line program | the error is printed as node prints it, and the process exits with status 1 | the stop and status 1 are built; the line is `nts: a callback threw across a C boundary that cannot carry it: <message>`, not yet node's |
| a Node addon | the error crosses into node as a JavaScript exception, and node's own rules apply | built for an exported function node calls: the thrown error arrives in node with its properties, such as `code` |
| GTK, Apple, Windows UI, Chromium | the error is reported with the same text, and the event loop keeps running, as browsers and GJS do | not built: these stop as a command-line program does |
| any target | a handler can observe it: `process.on("uncaughtException")` where `node:process` is provided, the web's `error` event elsewhere | not built |

Two parts of the rule hold everywhere. The error never unwinds through the
host's frames: the boundary catches it. And a callback that must return a
value to the host (a comparator, a C function with a result) and throws
instead is fatal on every target, since no value can be made up.

A plain C function pointer is fatal on every target too, whatever it returns:
C cannot be told that a callback failed, and carrying on would leave it
working with whatever it believes the callback did. The error is printed as a
command-line program prints it, naming the C boundary, and the process ends
([Calling C](../targets/calling-c.md#callbacks)). An unhandled
promise rejection follows the same split.

## Stack traces

Reading `e.stack` is refused, naming the reason:
``NTS1001 `stack`, which this compiler's `Error` does not have — a compiled
binary keeps no record of its frames``. Compiled programs carry no line tables
yet, so neither a stack trace nor the source line of an uncaught error can be
printed. Line tables in every build are decided
([native](../targets/native.md#decisions)), and `stack` is to be symbolized
from them on demand ([Decisions](#decisions)).

## Decisions

- `nts_raise` and `nts_uncaught` both take ownership of the thrown value.
  The handler or surviving host releases it after delivery; the ownership
  contract is independent of the product
  ([log](../records/notebooks/decisions-log.md#uncaught-payload-handover-11-23)).
- Uncaught throws and unhandled rejections read the actual object's fixed
  string `message` field through one layout-owned projection. Reporting invokes
  no getter or coercion and keeps no separate promise-side message. Capture,
  cell, frame and box storage fields are not object properties
  ([log](../records/notebooks/decisions-log.md#stored-callbacks-and-rejected-message-objects-11-21)).
  Uncaught lowering leaves that read to the runtime so the original reference
  can move into the thrown value
  ([log](../records/notebooks/decisions-log.md#uncaught-messages-come-from-the-handed-over-value-11-23)).
- An exception that escapes a callback a host invokes is the program's
  uncaught error, handled per target as the table above states, and never
  unwinds through the host's frames (10-27, on the user's delegation,
  [Language and hosts](../records/notebooks/decisions-log.md#language-and-hosts-10-27)).
- Everything JavaScript throws is catchable: a raising flag in the calling
  convention of every indirect call, as Swift has, and stack exhaustion as a
  `RangeError` once the cost of its check is measured (L14, L15; 10-28,
  [log](../records/notebooks/decisions-log.md#language-10-28)). Stack
  exhaustion is built; the raising flag of every indirect call is not.
- **Stack exhaustion is a check before each call that can close a cycle**, on
  the native backends (`hir/stack_checks.rs`). The cycles are the prepared
  program's: each call enters a set of bodies -- a direct call its callee, a
  closure call whose receiver can hold one closure that closure's body (the
  resolution that later makes the call direct), any other call through a
  closure or virtual slot every implementation the class tables hold for it, a
  C function the closures C can call back through a bridge, a
  runtime call handed an object every `toString` the runtime can print it with
  -- and a call is checked when one of those is in the caller's strongly
  connected component. So a call through a value whose closures never come
  back, or a body on no cycle, is not checked, and a recursion through an
  unnamed callback a builtin calls (`sort`, `map`, `Map#forEach`) is. One
  check on every path covers a frame, whose stack pointer does not move. The
  throw is node's at the callee's entry, before the callee runs, and it takes
  the call's own raise route: the `nts_raising` test's handler, or the body's
  raise, rejection or uncaught exit. Lowering makes every named synchronous
  body on a cycle of its own call graph a raiser, `async` bodies' calls
  included; a cycle through a value or a builtin already passes a body that
  raises for its unresolved callee, and a body that raises nothing is called
  from no `try`, so its throw is uncaught. A guard page and a signal handler
  were the alternative: they cost nothing on a call, but a fault is not a
  point a raise can start from, so it cannot be caught.
  - **Before the call, not at entry:** a read of the stack pointer counts as a
    use of the frame to LLVM's shrink-wrapping, so an entry check moved every
    recursion's prologue onto its frameless base case.
  - **One compare and one branch** against a `_Thread_local` limit, which an
    executable addresses as directly as a global. An addon reaches it through
    the default TLS model, a `__tls_get_addr` call per check.
    `initial-exec` would put the library's whole thread-local block in
    glibc's fixed static TLS surplus, and a host that `dlopen`s several such
    libraries fails a load once that is spent. Whether an addon, which only
    node loads, takes `initial-exec` is #1174. A limit per thread, because
    an addon runs on node's main thread and its workers' own stacks; set on
    each thread's first check from that thread's stack. The cold half keeps
    every register its caller holds (`preserve_most`), so the frame saves
    nothing more for it, and where nothing can catch the throw the check is
    one call that returns while there is room (`nts_stack_check_or_exit`): a
    block that ends the process leaves shrink-wrapping no restore point, and
    the prologue would move onto the base case again.
  - **The margin:** the limit is a fixed headroom above the end of the
    thread's stack, so a program keeps the whole stack it had before any
    check; depth is not node's contract, and a cap near node's own depth made
    test262's tail-call cases, 100,000 frames deep, throw. The headroom
    belongs to what runs below the last check -- one callee frame, the
    acyclic bodies that never check, the C helpers they call, and the throw
    -- all bounded by the program's text. Deeper than that still meets the
    guard page, which the fault handler names.
  - **The check keeps every borrow:** it and the uncaught stop store nothing
    and run no program code (`runtime::READS_THE_STACK`), so a field passed
    to the next call (`sum(tree.left)`) is not retained across the check.
  - **The thrown error is a class the program has:** lowering lays out the
    provided `RangeError`, through the path a builtin's thrown error takes,
    in every program whose calls can close a cycle, so every decision
    lowering makes of a class covers it: a caught overflow prints as node
    prints it, is `instanceof RangeError` and `Error`, and a cast to either
    holds. Only preparation knows where a check goes, so lowering asks a
    superset of its question (`stack_checks::can_overflow`): a call through
    a slot enters every body taking that kind of receiver, and a runtime
    call handed an object every class's own `toString`. A program with no
    such cycle carries no class it never throws. Preparation, on every
    backend, holds each cycle it finds to lowering's answer and stops as a
    compiler defect where lowering had none. The stack checks only look the
    class up.
  - **The thrown error leaves any call region whole:** it is built from
    immortal strings and moved to the heap by `nts_region_detach` when a
    region made it, so a recursive allocator keeps its region. The region
    pass accepts that helper for that error alone.
  - **A call in tail position may stay a tail call.** The C and LLVM
    optimisers turn self tail recursion into a loop, which grows no stack:
    the proper tail calls of strict mode, which test262's `tco` cases test,
    where node grows its stack and throws. A tail call a `try` can see is
    followed by its raise test, so it is not in tail position, and throws.
  - Checks are not elided yet where recursion is provably bounded; each
    benchmark row's cost is in its record
    ([log](../records/notebooks/decisions-log.md#stack-exhaustion-is-checked-before-cycle-closing-calls-11-28)).
- `Error.stack` is symbolized from the line tables on demand, and an uncaught
  error is reported in node's format, with its source line and stack; the
  cost is measured first (X-2; 10-28,
  [log](../records/notebooks/decisions-log.md#debugging-security-and-versioning-10-28)).
  Not built.
- Every host error (a `GError`, an `NSError` or `NSException`, an `HRESULT`, a
  C++ or Java exception) becomes a catchable `Error` carrying the host value;
  how to unwind through C frames is researched first (I-2; 10-28,
  [log](../records/notebooks/decisions-log.md#memory-concurrency-and-interop-10-28)).
  `GError`, `NSError` and `HRESULT` already reach a `catch`; the others do
  not.
