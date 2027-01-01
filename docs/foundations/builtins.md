# Builtins

**Status:** approved by the user; stages 1 to 3 are built.
It carries out the eleven decisions listed at the end. The study it comes from,
with its 51 probes, is [in the records](../records/notebooks/studies/builtins.md),
with [its prior art](../records/notebooks/studies/builtins-prior-art.md).

A **builtin** is a name a program uses without implementing it: a global
(`JSON`, `fetch`, `document`) or a module (`node:fs`).
[`../targets.md`](../targets/README.md) lists what each target offers today. This
page covers how a target says what it provides, and how a build picks one
implementation of each builtin.

## Where nts stands

| | today |
|---|---|
| **What exists** | One table in the compiler decides which globals and members exist, for every target at once: `ROOTS` in `compiler/core/src/hir/features/compiler.rs`, with the error and typed-array rows taken from `ERRORS` and `TYPED_ARRAYS` in `hir/builtin.rs`. It is published as the compiler's manifest, `compiler/core/providers/manifest.json`, which a test regenerates and compares byte for byte. Today's providers are that manifest (`@nts/compiler`) and `@nts/runtime`'s `host:loop` binding; each target names its profile, and the build resolves `host:loop` and source calls against them. |
| **A missing builtin** | NTS1100 names it and its feature: `` `Date.now` (es:Date) is not provided by this compiler ``. It stops `nts build` before anything is written. NTS1101 is a builtin no target will provide (`eval`). The inspection commands still compile what they can. |
| **Feature identity** | Each symbol records its type/member library (`SymbolRecord::library`) and independent checked value provenance (`value_provenance`). `Library::of_path` classifies `es`, `dom`, `node`, or a package. `GLOBAL_VALUE` and `GLOBAL_TYPE` identify the checker's global meanings. Intrinsics require the resolved global value and its library declaration. Emitting source declarations shadow it; interface augmentations and merged ambient declarations do not. A separate source-file ambient binding reaches the global of the same name when their checked types are identical. A bare read of an erased namespace-local ambient resolves to the nearest checked binding that emits in its lexical environment, or to the checked global if there is none. A link to a library global requires an identical checked type, and an incompatible supplier type refuses by name. Direct member accesses through redirected class or namespace names use the supplier's members. A checked singleton key selects the member layout. Computed keys evaluate in source order unless the same literal value is proved from the expression or from initialized constant bindings. Erased ambient declarations cannot supply that proof. Static class identities follow immutable aliases and class expressions held by a constant binding. Class heritage evaluates its checked constructor operand before static elements run. An `instanceof` test evaluates its constructor operand after the left operand. Both preserve binding initialization checks and evaluate computed namespace keys in order. An operand containing an erased-ambient read requires a supported constructor reference, and other expression forms refuse by name. Exported namespace properties keep their own identity. Source-file ambient function declarations retain nts's external-function contract. A substituted const enum access uses the checked enum constant. Import aliases follow their checked supplier. |
| **Per-backend helpers** | A source can test `typeof nts_helper === "function"` on an `@ntsAbi intrinsic` declaration. Each backend's preparation answers it from that backend's own helper table (`hir/features.rs`). So one TypeScript source calls a native helper where it exists and runs its own body elsewhere. |
| **Chromium** | 374 `@ntsBoundBy` tags bind lib.dom's declarations to Blink through `nts:dom`. Whether a tag or the compiler's own intrinsic wins depends on whether the overlay file is in the program, and on code order in lowering. |
| **The event loop** | The target's profile resolves `host:loop` to one of `@nts/runtime`'s loop adapters (`Builtins::event_loop` in `build/src/features/builtins.rs`). |
| **nts's own implementations** | `runtime/ecmascript` has Intl, Temporal, a dynamic RegExp interpreter and a full Date; `runtime/web-platform` has JSON, TextEncoder, streams, fetch and WebSocket, and `runtime/node/url` has `URL`. Date's UTC operations are bound to source on C, LLVM and JVM. |
| **RegExp literals** | The C, LLVM and JVM backends generate matchers from the same compile-time representation for literal patterns using characters, classes, anchors, alternatives, groups and quantifiers, under the `g`, `y`, `i`, `u` and `v` flags. Under `v` a class is a class set expression: nested classes, `&&`, `--`, `\q{...}` and the properties of strings, whose strings match longest first through a trie. Native `test` compiles bounded deterministic states where the pattern needs no capture or repeat state. The states preserve alternative order and advance all viable starts together, keeping only the preferred match end. Other patterns use continuation code with backtracking. `test` uses UTF-16 indices, with per-instance `lastIndex` for `g` and `y`. |
| **`node:*`** | 28 modules are in `runtime/node`, but no resolver exists, so a native program cannot `import "node:fs"`. |

What this costs:
- **A target cannot add what its host has, or say what it lacks.** Wasm in a
  browser refuses `JSON.parse`, although the host has it.
- **Source provider bindings are still missing.** Intl, dynamic RegExp
  construction and most of Temporal's classes refuse at their use sites.
- **Duplicates have no rule choosing between them:** two Dates, two
  `URLSearchParams`, and two each of `Blob` and `File`.
- **A helper a backend lacks fails late,** in that backend's own words. Each
  new helper also owes rows in hand-kept tables in four crates.

## Terms

- **Feature:** one thing a program names and does not implement. Its identity
  comes from the library that declares it, which `SymbolRecord::library`
  already records.
  - a global: `es:JSON`, `es:Intl`, `web:fetch`, `web:setTimeout`,
    `dom:document`;
  - a module: `node:fs`, or a platform library (`objc:AppKit`, `gi:Gtk-4.0`);
  - a capability that providers need: `host:loop`, `host:clock`,
    `host:random`, `host:tz`, `host:tcp`, `host:tls`, `host:icu`.
- **Provider:** one implementation of a feature. There are three kinds:
  - **compiler:** the compiler owns the representation (`Map`, `Promise`, typed
    arrays), and each backend runs its helpers. It is available on a backend
    only where every helper it needs exists. A feature whose work depends on
    the layout of the values it is given is the compiler's: `JSON.stringify`
    and `structuredClone` are generated per type, with a runtime helper for
    erased values, and `MessagePort` messages are structured clones.
  - **source:** a TypeScript module of nts's whose exports carry the global's
    names. It is compiled and tree-shaken with the program, like
    `runtime/web-platform`'s `TextEncoder`.
  - **binding:** a declaration module implemented outside nts. Either the
    **host** implements it (Blink, the Wasm JS host, node for an addon), or a
    **linked** library does (ICU4C, libuv, OpenSSL, the JDK). The FFI tags
    (`@ntsJvm`, `@ntsSelector` and the rest) stay; they say how to call a
    binding.
- **Profile:** a target's ordered list of preferred providers, with pins and
  denials.

## The design

### Which kind of provider

A feature's provider kind follows from what its work depends on, and an
implementation known to win is the first one built, never a later
replacement for a slower one:

| kind | when | features |
|---|---|---|
| **compiler** | the work depends on the layout of the values it is given | `Map`, `Set`, arrays and strings; `JSON.stringify` and typed `JSON.parse`; `structuredClone`, and the messages `MessagePort` carries; the walk `console` does over a typed value; `RegExp` literal patterns, matched by code generated at compile time |
| **native, from the start** | a native implementation is known to win | converting between strings and bytes, with SIMD in `runtime/c`: UTF-8 for `TextEncoder` and `TextDecoder`, base64 for `atob` and `btoa`, UTF-8 validation for WebSocket text; compression through a vendored library (`CompressionStream`); the primitives under `crypto` through OpenSSL; `Intl` through ICU; `WebAssembly` through an engine. On the JVM the JDK's own (intrinsified) code, on JS hosts the host's |
| **source** | everything else | API surfaces, protocol state machines and policy: Fetch, Streams, HTTP, cookies, events, forms, `Temporal`'s calendar arithmetic |

A native feature's TypeScript is its API surface over a `host:` capability
(`host:utf8`, `host:base64`, `host:zlib`, `host:crypto`), so one surface
serves every target. Each feature is held to a benchmark row against node and Bun, and a
source provider that loses is fixed in the compiler first, where the same
weakness slows ordinary programs too. URL parsing is expected to need native
code as well, as node's Ada parser shows; its benchmark row decides.

### Manifests

A package that provides features declares them in one manifest:
`package.json`'s `nts.provides`.

```jsonc
"nts": { "provides": {
  "web:AbortController": { "source": "./src/core/abort.ts" },
  "web:TextEncoder": { "source": "./src/core/encoding.ts", "requires": ["host:utf8"] },
  "web:fetch":       { "source": "./src/fetch/index.ts",
                       "requires": ["host:tcp", "host:tls", "host:random", "host:loop"] },
  "es:Intl":         { "source": "./src/intl/index.ts", "requires": ["host:icu"] },
  "host:icu":        { "binding": "c:nts_icu", "backends": ["c", "llvm"] }
} }
```

- **A source provider exports each name the lib declares,** and the export is
  checked against that declaration.
- **`members` narrows a claim** to part of a global: their calls and reads.
  A method taken as a value, `const f = Math.floor`, is claimed apart, by
  listing it in `extracted` too. A namespace's class listed there may be held
  as a value, with its static methods.
- **A feature has one identity:** a re-export names where the canonical copy
  lives. Decision 10 makes web-platform's `URLSearchParams`, `Blob` and `File`
  canonical; `runtime/node` re-exports them.
- **Only `@nts/*` packages provide `es:*` and `web:*` features.** Other
  packages may provide `host:*` capabilities and their own modules
  (decision 9).
- **The compiler's own provider uses the same form,** generated from its Rust
  table, with a test that the two agree.

### Profiles

A profile is code in `@nts/config`, one per target:

| profile | prefers | pinned or denied |
|---|---|---|
| `native` (Linux) | the compiler, then `@nts/ecmascript`, `@nts/web-platform`, `@nts/node`, then linked libraries | `host:loop` is libuv |
| `gtk`, `macos`, `windows` | as `native` | `host:loop` is GLib, CFRunLoop or the Win32 message loop |
| `chromium` | `@nts/chromium` (Blink), then as `native` | `node:*` denied (decision 8) |
| `jvm`, `android` | the compiler, then nts's sources, then the JDK and the Android SDK | `node:*` denied for now (decision 8) |
| `wasm-js` (browsers, node) | the host's Intl and RegExp (decision 3), then nts's sources; another host builtin only where a decision names it (G2) | `node:*` denied for now |
| `wasm-standalone` | the compiler, then nts's sources | Intl not provided (D6) |
| `node-addon` | as `native` | `host:loop` is node's |

**A profile is one per target,** named by its constructor in `@nts/config`
(`Target.profile`): `target.linux()` is `native`, `target.gtk()` is `gtk`,
`target.macos()` and `target.ios()` are `macos`, `target.windows()` is
`windows`, `target.chromium()` is `chromium`, `target.node()` is `node-addon`,
`target.jvm()` is `jvm` and `target.android()` is `android`. `target.gtk()`
and `target.linux()` share an id, OS and type surface; they differ only in
the profile. A bare emission names its profile with `--profile` (default
`native`).

**The loop is the profile's pin.** `native` runs libuv's loop; `gtk` attaches
libuv to GLib's main loop and runs that; `windows` attaches it to the thread's
Win32 message queue; `macos` attaches it to the main `CFRunLoop`. Under
`macos` the loop `main` runs is libuv's either way, and the attachment is glue
that lets libuv turn while a program's own `[NSApp run]` or `CFRunLoopRun`
holds the thread. A program that reaches no Apple framework (it sends no
message and calls no framework function) cannot start that run loop, so the
glue is unreachable and is pruned: no `nts_cf_host` and no CoreFoundation in
its link (`LoopHost::for_program`). Pruning drops unreached glue; it never
changes the pinned choice. `chromium` and `node-addon` provide no loop of
nts's: the renderer's or node's runs, so neither builds a standalone program.

**A standalone program demands the loop; a library does not.** A program's
entry point runs its profile's loop, so a profile with none cannot build
one. A library is built under whatever loop its profile pins, because that is
the loop its host runs and its callbacks return to (whether such a return is
a checkpoint is the loop's to say), and with none where the profile pins
none. A bare emission resolves the loop for the backend and OS it emits for,
and an executable's emission under a profile with no loop is refused before
anything is written; the JVM runs no loop of nts's and demands none.

**A product that links GLib is built for `target.gtk()`.** GLib in a
product's link, a library's included, (`-lglib-2.0`, from a pkg-config dependency or a binding's
`@ntsPackage`) under a profile whose loop is not GLib's is refused (NTS1104),
naming the packages that brought it: otherwise nothing turns libuv while
`g_application_run` holds the thread.

Where both the host and nts implement a feature, nts's own is the default, and
the host's is taken only where a decision says so; each such choice is made
by the feature's benchmark row and conformance record (decision 3, G2).

A product may override a choice in `nts.config.ts`, but only with a provider
that has a conformance record (decision 6):

```ts
providers: { "es:Intl": { use: "@nts/ecmascript", options: { locales: ["en", "el"] } } }
```

### Resolution at build time

1. **What the program reaches:** each feature named by the library of a symbol
   the program reaches.
2. **Candidates:** the providers whose backends and host admit the target.
3. **The choice:** the product's override first, then the profile's pin, then
   the first preferred provider. Two equal candidates are an error, never a
   guess.
4. **Requirements resolve the same way.** A linked library joins the link only
   when something the program reaches requires it.
5. **One provider per feature per program.**
6. **A guard folds:** `typeof X === "undefined"` and `"X" in globalThis` on a
   feature the target lacks become constants, and the branch they rule out is
   pruned (decision 7, G3); `globalThis` itself is deferred (L24).
   `features.rs` already does this for helpers.
7. **Provider modules join the captured graph.** The frontend checks the selected
   bundled sources in a private TypeScript project. Reached calls inside those
   sources can select further providers until the graph is closed.

**A provider with no record is experimental.** Its manifest claim is the
whole of its coverage and its `requires` the whole of its closure, and every
listing says `experimental`. A provider that has records is held to them: a
stale record rejects it, and it never falls back to experimental. An
override (decision 6) selects only a recorded provider. No provider has a
record yet.

**Source calls.** The checked reach walk identifies a direct call by
its library declaration and member path. The frontend keeps the application's
checked calls, roots and ambient declarations. It appends the checked provider
modules and links the calls to the selected exports before lowering. Each
provider project has its own libraries and includes only its bundled source
closure. Diagnostics in that closure report an internal provider error.
A module exports the global's function under its name. For
operations on a compiler-owned layout the module exports qualified functions
such as `Date$UTC` or `Date$prototype$getUTCDay`. Instance entries receive the
layout's representation before the written arguments. A selected call lowers
to an ordinary direct call, with the source function's effects.

**Source classes.** A library class that a source provider supplies is the
provider's class. Where a reached use names a member of a library namespace
(`Temporal.PlainTime`) that the manifest claims, the namespace's global is
linked to the provider's module, whose exports carry the members' names.
Before lowering makes any layout, its copy of the snapshot is rewritten into
what the checker would have answered had the program imported that module:

- **Types:** the library's interface of the class, its constructor's type and
  each call's selected signature are the class's own, so construction, statics,
  methods, getters, `instanceof`, subclasses, unions and containers are an
  ordinary class's. There is no box, no second representation and no rule per
  class.
- **Identity is the declaration's:** a library type is recognized by its library
  file and its place there, never by name or shape. A program's own `Temporal`,
  or its own `OverflowOptions`, stays its own.
- **The provider's own tests narrow:** the provider is checked against the
  library's interfaces, so an `instanceof` of its class also removes that
  interface from what a name can be.
- **The checker's view of the application stays the library's.** Parameters a
  provider adds after the library's are never filled from a call's arguments.
- **An argument is one the parameter declares.** The provider's body tells its
  parameter's arms apart by class and `typeof`, and reads a record at the layout
  the parameter's type has. An application's record of another layout, an `any`
  or a function in such a place is refused by name; a literal written in place
  and a variable of the declared type take that layout.
- **A class the manifest does not claim** has its type linked and its name
  refused: another class can return one, and the program can hold it.

A provider's code is in the program only where something reaches it, by the
call graph's own walk. An unreached body goes before any pass pays for it, a
module constant made of literals is evaluated only if something reads it, and a
body lowering refuses is reported only where something reaches it: a call, a
dispatch row, a printer or a conversion the runtime calls. The application's
own functions and refusals are unaffected.

`nts providers` prints each provider in the catalogue and what each profile
chooses for every feature, and why. `nts providers <project>` prints, per
product and target (by OS, the architecture the target declares, if any,
and backend), its profile, its loop, and each feature the product reaches
from the roots `nts build` gives it, with the provider chosen for what the
product takes of it: the uses (call, construct, value) and members it
reaches, and the methods among them it takes as values. A provider whose
manifest claim does not cover them does not provide the feature to that
product, and the row names what the claim leaves out. The value wrappers
lowering sees through (parentheses, `as`, `!`, `satisfies`) change nothing:
`(Math as Math).floor(n)` takes what `Math.floor(n)` does. A well-known
symbol naming a member, `[Symbol.iterator]() {}`, is a key the compiler
resolves, not a member taken from `Symbol`. Every product is rooted at the module evaluation
that runs at startup, and a library or addon also at its entry's exports. A
module only an `import()` reaches counts where a reached `import()` evaluates
it; an `import()` whose options are rejected before the lookup evaluates
nothing. A library or addon whose entry the
program does not contain, or whose reach walk fails, says why on its rows, the rest still
lists, and the command exits non-zero. `--profile <id>` filters the products
before any is read. `--json` prints either as JSON, and the notices of
bindings generated on the way go to stderr. Sizes (`--sizes`) come with the first source providers.

### Diagnostics

| code | meaning | state |
|---|---|---|
| NTS1100 | No provider on this target supplies the feature. The message names the target, each candidate and why it does not apply, and the fix. | Built, without the target and candidates; stops `nts build`. |
| NTS1101 | No target will provide the feature (`eval`). | Built. |
| NTS1102 | An override names a provider that does not apply here, or has no record. | New. |
| NTS1103 | A warning: a host provider's results follow the host, such as Intl's data on a JS host. | New. |
| NTS1104 | The product links GLib, and its target's profile runs another loop. The message names the profile, the packages that brought GLib, and the fix: the gtk target. | Built; stops `nts build`. |

NTS1001 stays for real lowering gaps.

### Types

Every target uses one full lib, ESNext plus DOM, with `types: ["node"]` where
the profile provides `node:*`, so native programs see node's types, timers
included, and Chromium and browsers see the DOM's (G4). NTS1100 is the
per-target check (decision 11). Upstream declarations stay as written.

### Size

- **A feature the program does not reach costs nothing.** A source provider is
  ordinary code, tree-shaken.
- **A host binding costs only its glue.** Intl from a browser is 0 bytes,
  against about 33 MB for nts's own ICU with every locale.
- **A provider's `options` choose its data,** such as Intl's locales (G14).
  `nts providers --sizes` reports the bytes.

### Read-only builtin objects

The realm catalogue covers the Number, Array and String constructors and
prototypes, their methods, the shared `parseFloat` and `parseInt`
identities, and the callable `Object.prototype.hasOwnProperty`. Lowering uses it
for direct function metadata reads and for `Object.keys`,
`Object.getOwnPropertyNames`, and `Object.hasOwn` when their operands prove
the identity and any property key. A key list is a fresh array on each call.
These reads do not need to materialize the receiver.

The compiler catalogue also describes the initial objects of the ECMAScript
realm. A global, its prototype, and each function that a property can return
have intrinsic identities. Two properties that the specification initializes
with the same function share one identity. This includes `Set.prototype.keys`
and `Set.prototype.values`. The global constructor and the value of its
prototype's `constructor` property also share one identity. Checked library
provenance locates the intrinsic through aliases and inherited reads. Source
bindings, overrides, and evaluation of the receiver and key follow the usual
lowering rules.

Each object has a parent and an ordered inventory of its own properties. Each
property has a string or well-known symbol key and either a data value and
writable bit or getter and setter identities, plus enumerable and configurable
bits. The function entry records its initial `name` and `length`, whether it
implements `[[Construct]]`, and where the selected provider implements its call
and construction. A property can be present in the ECMAScript inventory while
its implementation has a narrower set of admitted calls. Call admission uses
the existing provider selection and its representation checks.

A method row supplies its property and canonical function entry together.
Aliases point to that same entry. Array's extracted `at` reads the actual
receiver's length and indexed storage through the erased array reader.
Other Array receivers need the generic indexed-object implementation.
Array and String entries use the catalogue's numeric argument contracts and
the shared number conversion, including the number hint for object arguments.
String helpers check the receiver, use the shared implicit string conversion,
and convert positional arguments in order. Extracted `indexOf` and
`lastIndexOf` convert the search string before the position. Extracted `at`
and `codePointAt` return `undefined` for a missing element, while
`charCodeAt` returns NaN. Extracted `repeat` checks the converted count and
result length through the same guards as a direct call. Binding a supported
String method stores its receiver and the consumed prefix of its arguments.
The method performs its conversions when the bound function is invoked.
String's `valueOf` and `toString`
read the primitive payload of a String receiver or its immutable wrapper.
Lowering refuses unsupported calls when the function and receiver are known.
Uniform entries check receivers whose representations arrive through erasure.

[ECMA-262's builtin defaults][builtin-defaults] determine the usual function
names, required arities, construction, parents and attributes. Each intrinsic's
clause supplies its exceptions, alias identities, accessor names, and internal
slots. The [own-key algorithms][own-keys] determine reflection order. A
catalogue oracle generates the expected inventory with the pinned Node by
walking complete own key lists, reading descriptors, and recording function
identity, parent identity, and constructibility. The test discovers the keys
from Node independently of the compiler catalogue. It compares the ordered
rows, including the attributes of `name` and `length`, with the catalogue.

`Object.getOwnPropertyDescriptor` and `Object.getOwnPropertyDescriptors` read
this inventory and return fresh descriptor objects, with `undefined` for a
missing individual descriptor. Accessor descriptors expose their getter and
setter without invoking either. `Object.getOwnPropertyNames` lists own string
keys, `Object.keys` lists enumerable own string keys, and `hasOwnProperty`
tests the own inventory. The `in` operator also searches the parent chain.
`typeof` uses the ordinary value representation, and `name` and `length` are
ordinary reads of the corresponding catalogue properties.

The write boundary covers assignment, update, delete, property definition,
integrity operations, and calls that mutate an intrinsic used as their receiver
or target. For every newly admitted value the compiler follows its identity
through erasure, generic bindings, containers and calls. A write that can reach
an intrinsic is refused by name, or stopped by a named check before the write
when the destination is decided at run time. A read of enumerable properties
such as `Object.assign(target, Array.prototype)` is admitted under the usual
rules for `target`. The existing direct pipelines, including builtin callbacks
handled by array lowering, keep their original code and admission.

The [static intrinsic representation](objects.md#static-intrinsic-objects)
emits the object, metadata, and callable entries only where a reachable
expression can observe them. The direct-call artifact comparison checks emitted
C, LLVM IR and the JVM class tree byte for byte between the parent and candidate
compilers. It runs the same direct-call control and benchmark inputs with the
same options and compares their refusal inventories as well. Benchmark
instruction counts and binary sizes hold the built programs to the same rule.

[builtin-defaults]: https://tc39.es/ecma262/multipage/ecmascript-standard-built-in-objects.html
[own-keys]: https://tc39.es/ecma262/#sec-ordinaryownpropertykeys

### Testing

- **Each provider runs, compiled, against its standard's own suite:**
  test262's `built-ins/<Name>` for `es:*`, the web-platform tests for `web:*`,
  and node's `test/parallel` for `node:*`.
- **A record per provider, backend and host,** in `tests/providers/`.
- **The resolution census reports each selected provider's standing.** An
  unrecorded claim can resolve with `experimental` standing. A provider with
  records is held to them, and an explicit override requires a valid record.
- **A resolution census:** the `provider-resolution-census` gate step
  compares `nts providers --census` with
  `tests/providers/resolution-census.tsv`. Its rows are, per profile and
  backend, every feature a provider claims or a profile pins or denies by
  name, with the provider chosen, why, and its standing, or why none
  applies; then each denial the profile declares (`node:*` included). It
  catches any change to what a profile chooses or refuses.
  `nts providers --census --write <path>` regenerates it.
- **A probe census** runs one compiled probe per feature and profile. Still
  to come.
- **A benchmark row** for each provider of a hot feature.

## The clock and randomness

Decision 2 says `Date.now`, `new Date()`, local time, `Math.random`,
`performance.now` and `crypto.getRandomValues` come from the environment, with
a virtual clock and seeded randomness under the differential tests.

In this mechanism each is a capability with two providers:
- **the real provider,** which every product gets;
- **a deterministic provider,** which only the test profile pins.

So a production program contains no test provider and reads no test switch.

| | real provider | under the differential tests |
|---|---|---|
| **`host:clock`:** `Date.now`, `new Date()`, `performance.now`, timers | `clock_gettime` (Linux, macOS); `GetSystemTimePreciseAsFileTime` and `QueryPerformanceCounter` (Windows); `System.currentTimeMillis` and `nanoTime` (JVM); the host's `Date.now` and `performance.now` (JS hosts); WASI's clocks | A virtual clock: it starts at a fixed instant and moves only when a timer fires, to that timer's due time. Node gets the same clock from a preload in the differential harness. |
| **`Math.random`** | V8's generator, bit for bit (below), seeded once from `host:random` | The same generator with the test's seed. This reproduces `node --random-seed=N`, so differential tests compare programs that use `Math.random`, with no stub. |
| **`host:random`:** `crypto.getRandomValues`, `randomUUID`, TLS | The OS's generator (`getrandom`, `arc4random_buf`, `BCryptGenRandom`, `SecureRandom`, the host's `crypto`); never seeded | A seeded stream, the same on both sides through the preload. |
| **`host:tz`:** local time | The time-zone data (G13) and the process's zone | A fixed zone, UTC. |

**Why V8's generator.** "`Math` is bit-identical to node" is decided
([decisions](../records/notebooks/decisions-log.md#builtins-and-runtimes-10-22), "Numbers and JSON"), and the generator can
match exactly.

**What V8's generator is:**
- xorshift128+;
- the state seeded from MurmurHash3's finalizer of the seed and of its
  complement;
- refilled 64 values at a time and read from the end;
- each value is `(s0 >> 11) / 2^53`.

**Checked.** A TypeScript model reproduces node 24.20.0's
`--random-seed=N` exactly: 1,000 of 1,000 values at each of four seeds,
including a negative one and the largest. So node's startup draws nothing
before the program's first call. In node, seed 0 means unseeded. The model and
its result are [in the records](../records/notebooks/studies/v8-math-random.md).

## Where each piece lives

- **The resolver:** `build/src/features/`; today's catalogue, the loop's
  resolution and the resolution census in `builtins.rs` there.
- **The compiler's provider table:** `compiler/core/src/hir/features/compiler.rs`.
  `cargo run -p nts-differential --bin compiler-providers -- --write` publishes
  it as `compiler/core/providers/manifest.json`.
- **The binding table:** `compiler/core/src/hir/features.rs`, grown from
  today's helper slice. It replaces the name lists spread through lowering
  (`primitive_builtin`, `intrinsic_of`, `console_method`, `math_member` and the
  rest).
- **Profiles:** `tooling/config/src/profiles.ts`.
- **Records:** `tests/providers/`, beside the resolution census.

## What it replaces

- the `@ntsBoundBy` overlay and its accidental precedence;
- `loop_host()` and `--glib` (replaced in stage 3 by `host:loop` and the
  gtk target); the Objective-C test remains only as pruning of the macOS
  adapter's unreachable glue;
- `Target.surface`, and the four ways declarations arrive today;
- the global `nts_jvm_web_*` declarations;
- `runtime/node`'s `build.sh` linking and its `@nts/runtime/*` alias;
- the tsconfig `paths` swaps, and `runtime/sdk`'s `availability()`;
- about twelve refusal sentences, replaced by one NTS1100.

## Stages, smallest first

| # | stage | state |
|---|---|---|
| 1 | One diagnostic: NTS1100, fatal on every backend. The study's 51 probes become refusal fixtures, each with a control. `hir::Provider` is renamed `hir::Memory`. | built: NTS1100 and NTS1101, fatal for `nts build`; the rename; all 51 probes under `tests/refusals/builtin-study-*`, each with a control program. A probe whose builtin also meets a lowering gap refuses with the gap's diagnostic until stage 3's classifier tells a missing provider from a lowering gap; a probe the compiler now lowers stays as a guard |
| 2 | Feature identity, and the compiler's table | built: `SymbolRecord::library` and the global identity marks; the helper slice of `features.rs`; the compiler's provider table, with its members and limits |
| 3 | Manifests, profiles and the resolver, encoding exactly what exists today. `host:loop` replaces `loop_host()`. `nts providers` and a census step. | built: `@nts/compiler` and `@nts/runtime` as the catalogue, unrecorded providers experimental; a profile per target, with `target.gtk()`; `host:loop` demanded by every native program and read by every native library, NTS1104; `nts providers`; the resolution census step. The probe census is still to come |
| 4 | One binding table in lowering. `nts:dom` binds by name, and the overlay goes. | open |
| 5 | The first providers: `AbortController` and the event classes as source; `TextEncoder`, `TextDecoder`, `atob` and `btoa` over `runtime/c`'s SIMD conversions (`host:utf8`, `host:base64`); `JSON.stringify`, which the compiler already generates per type, through the provider table | open |
| 6 | The clock and randomness (above) | designed |
| 7 | Wasm host providers | decided (decision 3) |
| 8 | `runtime/ecmascript` as Intl, Temporal, RegExp and the full Date. `host:icu` is ICU4C on native and ICU4J on the JVM. | open |
| 9 | `node:*` for native programs, with a resolver and the `process` and `Buffer` globals (G10) | open |
| 10 | Platform providers for the network (G8) | open |
| 11 | Editors and libraries: the language server shows NTS1100, and a library resolves against each of its targets | open |
| 12 | One helper registry with a column per backend, replacing the per-crate tables | open |

Stages 1 to 6 need no decision beyond approving this page.

## Still open

These are in [`../open-questions.md`](../open-questions.md#2-builtins-and-globals),
with recommendations:
- G8: platform network stacks beside the shared engine (stage 10);
- G13: time zones without Intl;
- G14: Intl's locales, and what each costs;
- G15: whether browsers provide `Temporal` to Wasm;
- G17: the DOM in a browser, for Wasm.

## Decisions

- **Observable builtin objects come from the compiler catalogue.** Their
  initial identities and properties are shared by all backends. Read demand
  determines which objects and entries a program carries. Writes to these
  objects refuse by name. [Read-only builtin objects](#read-only-builtin-objects).
- **`runtime/sdk` becomes `runtime/app` (`@nts/app`):** web standards it
  covers (`Notification`, the Async Clipboard, Web Share, Geolocation, the
  sensors) are `web:` features of `runtime/web-platform`, each platform's part
  a `host:` capability; its lib subset is retired (decision 11); what no
  standard covers stays as nts's own application API (10-28,
  [log](../records/notebooks/decisions-log.md#contributors-and-packages-10-28)).
This page is approved as a whole (10-28,
[log](../records/notebooks/decisions-log.md#builtins-mechanism-10-28)): a package declares
what it can provide in its `package.json`, each target's profile orders the
providers, and an app's `nts.config.ts` may override a choice. With it, also
10-28:

- **The web floor on native and the JVM is WinterTC's Minimum Common Web
  API:** every API in it is provided there (register G5, G7).
- **The floor includes the `WebAssembly` JavaScript API** (`compile`,
  `instantiate`, `validate`, `Module`, `Instance`, `Memory`, `Table`, `Global`
  and the error types). On native and the JVM a program that reaches
  `WebAssembly` gets an embedded Wasm engine, chosen under the dependency
  policy (D-1, [foundations](README.md#decisions)) and linked only into that
  program; a program that does not reach it pays nothing. It comes last in the
  web-floor work.
- **One package per spec family:** `es:*` features live in
  `runtime/ecmascript`, `web:*` in `runtime/web-platform` and `node:*` in
  `runtime/node`. So JSON (ECMAScript) moves to `runtime/ecmascript` and `URL`
  (WHATWG) to `runtime/web-platform`.
- **WebSocket is the client only:** `WebSocket` and `WebSocketStream`, as the
  WHATWG standard defines them and node ships them. No specification nts
  follows defines a WebSocket server, so nts provides none: a program that
  serves WebSockets uses a library for it. The client's conformance tests talk
  to the `ws` package, a dev dependency of the test tree that no compiled
  program links.
- **`runtime/node` is TypeScript over native libraries** (agreed in principle;
  its plan is made next): the `node:*` glue is TypeScript that calls the
  libraries built from node's sources through typed bindings generated from
  their headers, with owned handles and callbacks into TypeScript. C remains
  only for third-party libraries, `runtime/c`'s language core, and a primitive
  a benchmark proves faster in C, until the compiler closes that gap.
- **Brotli and Web Crypto's Modern Algorithms:** `CompressionStream` and
  `DecompressionStream` take `"brotli"`, as the Compression Standard defines
  and node ships. Web Crypto gains the Modern Algorithms extension (ML-KEM,
  ML-DSA, SHA-3 and its extendable-output functions, KMAC, AES-OCB,
  ChaCha20-Poly1305, Argon2, `getPublicKey`, `supports`), scoped to what node
  implements. Both are native, over the brotli and OpenSSL built from node's
  sources.

From the open-questions audit, also 10-28
([log](../records/notebooks/decisions-log.md#builtins-and-globals-10-28)):

- **nts's own implementation is the default;** the host's only where a
  decision says so, as decision 3 does for Intl and RegExp on JS hosts, each
  chosen by its benchmark row and conformance record (G2).
- **Feature detection folds per target at compile time,** in both forms:
  `typeof X === "undefined"` and `"X" in globalThis` (G3).
- **`types: ["node"]` wherever a profile provides `node:*`:** native programs
  see node's types, timers included; Chromium and browsers see the DOM's (G4).
- **Randomness and crypto:** the OS's secure random generator on each target,
  as `host:random`. `crypto.subtle` is shared TypeScript in
  `runtime/web-platform`, owning every step the specification defines, over
  primitives from the vendored OpenSSL on native and the JCA on the JVM
  (`host:crypto`); on JS hosts it is the host's (G16).
- **`console` formats values as node's `util.inspect` does,** and writes to
  each platform's log (G18). The walk over a typed value is generated per
  type by the compiler; the formatting rules are shared TypeScript.

### Inspection descriptions

Each concrete layout reached by inspection has a generated description. It
supplies the value's kind and display name, its own keys in JavaScript order,
and the ordinary typed read for each data property. A property entry includes
its key kind, enumerability, and whether it is data or an accessor. Optional
keys consult the object's presence bits. Inspecting an accessor prints its
getter and setter labels without invoking either. Described symbol keys
follow the string keys in insertion order. A parsed object that records its
own keys supplies that order through the same walk. An array supplies its
length, the presence of each index, and its typed element read. A typed array
supplies its view name and elements, and an ArrayBuffer supplies its byte
length and contents. A Map or Set uses the
table's live-entry cursor and preserves insertion order through deletion and
reinsertion. Class descriptions supply the constructor's display name, including
when a class reaches the walk through a base type. An error supplies the
name and message of its stack header.

The description is executable. Its walk supplies one child at a time to the
formatter, using a typed entry for each scalar and the child's walk for a
known aggregate. A genuinely erased value selects its entry by tag and
layout. The formatter can stop the walk at its depth or entry limit. It uses
the original reference identity to track ancestors and number circular
references. Key and value spelling, indentation, and line breaking belong to
the shared TypeScript formatter in `runtime/node/util`. When arrays group
elements into columns, the formatter measures the displayed column widths.

Inspection adds no per-object state. A layout's walk is emitted only where a
reachable call needs it. Ordinary primitive logging retains its direct
spelling and output path.

When a first string argument supplies format directives, the call evaluates
each operand before formatting it. A literal format emits the directives
that consume operands. A runtime format scans for directives against the
available operands. Numeric directives use JavaScript coercion, `%j` uses
the JSON writer, and `%s`, `%o` and `%O` select the inspection depth and
property visibility for the operand they consume.

### Target decisions

Each target's own choices are on its page: Chromium's overlay (G6) on
[Chromium](../targets/chromium.md#decisions), a Node addon's builtins (G11) on
[Node addon](../targets/node-addon.md#decisions), `SharedArrayBuffer` on
Android (G19) on [the JVM](../targets/jvm.md#decisions); the untyped JSON
parser (G9) is on [JSON](json.md#decisions), `node:*` (G10) on
[modules](../language/modules.md#decisions), and `Temporal` (G15) on
[time and Intl](time-and-intl.md#decisions).

Also 10-28, a new decision
([log](../records/notebooks/decisions-log.md#memory-concurrency-and-interop-10-28)):

- **nts is a Node-API host on native targets**
  ([native](../targets/native.md#decisions)). In the `node:*` surface, a
  `require` of a `.node` file and `process.dlopen` resolve to that host, so an
  npm package that ships a native addon, such as `sharp`, runs. Not built;
  what is still to design is register
  [I-10](../open-questions.md#5-interop-and-hosts).

From the user ([log](../records/notebooks/decisions-log.md#builtins-and-runtimes-10-22)):

1. Intl is in scope, with locale subsets keeping it small.
2. The clock and randomness come from the environment, with a virtual clock and
   seeded randomness under the differential tests.
3. On JS hosts (Wasm in a browser or node, Chromium) take the host's builtins,
   starting with Intl and RegExp; on native and standalone Wasm use nts's own.
   Each feature is chosen by its benchmark row and conformance record.
4. `WeakRef` and `FinalizationRegistry` are represented, not designed around.
5. RegExp: matchers generated at compile time for literal patterns, plus the
   TypeScript interpreter for dynamic ones and as the oracle. No second native
   engine.
6. Apps may override a provider in `nts.config.ts`, but only with one that has
   a conformance record.
7. `typeof X === "undefined"` folds where a target lacks `X`.
8. `node:*` APIs are native-only for now, and never in a Chromium renderer.
9. Only `@nts/*` packages provide `es:*` and `web:*` features; others may
   provide `host:*` capabilities and their own modules.
10. The canonical `URLSearchParams`, `Blob` and `File` are web-platform's;
    `runtime/node` re-exports them.
11. One full lib (ESNext plus DOM) for every target, with NTS1100 as the
    per-target error, not per-target libs.

## Rows

### console

- `console-inspect` prints 10,000 small objects.
