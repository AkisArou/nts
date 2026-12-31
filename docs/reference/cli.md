# The nts commands

Every `nts` command, its flags, what it prints and its exit status. For anyone
building with nts, and for tools that read its output. What a build produces is
declared in [`nts.config.ts`](nts-config.md); this page covers the commands
that read it.

## Usage

```text
nts <command> [project] [options]
```

- **`project`** is a directory, its `tsconfig.json`, its `nts.config.ts`, or
  another tsconfig file named outright. It defaults to the current directory.
  A directory or an `nts.config.ts` means the config's `tsconfig` field, else
  the `tsconfig.json` beside it.
- **Options are long flags**, `--flag value`. Only `-h` is a short flag.
  `--flag=value` is accepted only where a flag below says so.
- **Flags are checked before anything runs.** An unknown flag, or a flag
  missing its value, is an error that lists the command's valid flags. A value
  may not begin with `-`, except `bind-c`'s `--clang`.
- **`--help` or `-h`**, anywhere on the line, prints the usage. So do `nts`
  alone and `nts help`.
- **Dependencies are acquired first.** Every command that compiles a project
  with a `package.json` beside its tsconfig first does what [`nts deps`](#nts-deps)
  does, and compiles against the generated config. `--no-acquire`, or
  `NTS_NO_ACQUIRE=1` for a whole shell, skips it.

## Exit status

| status | meaning |
|---|---|
| 0 | the command did what it says; each entry below says what that is |
| 1 | an error, printed on stderr as `Error: <message>` |
| 2 | `nts frontend` only: the capture completed and the checker reported type errors |

## Refusals, by command

A **refusal** is a construct the compiler does not compile, named with its
reason. The commands treat refusals differently, by design: the inspection
commands compile what they can, and `nts build` refuses to ship a program that
does less than its source says.

| command | a lowering refusal (`NTS1001`, ...) | a builtin nothing provides (`NTS1100`, `NTS1101`) | a backend decline |
|---|---|---|---|
| `build` | **fails**, naming each refusal; with `--partial`, the artifact is built without it and recorded as partial | **stops before anything is written**, with or without `--partial` | **fails**, as a lowering refusal does; with `--partial`, recorded as partial |
| `emit-c` | printed on stderr; exit 0 | printed on stderr; exit 0 | fatal where it leaves the C inconsistent |
| `emit-llvm` | printed on stderr; exit 0 | printed on stderr; exit 0 | printed on stderr; with `--out`, fatal |
| `emit-jvm` | printed on stderr; exit 0 | printed on stderr; exit 0 | printed as `declined:` on stderr; exit 0 |
| `emit-wasm` | being rebuilt: always the notice below, exit 1, nothing written | the same | the same |
| `check` | printed on stderr as `refused:`; the rest is compared | the same | the same |
| `hir`, `refusals`, `stats` | listed in the output | listed | not reached |

Any refusal fails `nts build`: a refused function, a cut top-level statement,
a backend's own refusal, or a Node-API surface the bridge cannot publish. An
entry that only explains a declaration nothing calls is not a refusal.
A method of a module's helper object that nothing reaches is not compiled, so
nothing in it is refused ([the rule](../language/boundaries.md#code-nothing-reaches)).
`--partial` builds the program without the refused parts instead, for
experiments: a `build-manifest.json` beside each target's artifacts records
the build as partial and lists its refusals, and the summary line says
`PARTIAL`. A clean build's artifacts are unchanged by it.

## Shared flags

| flag | taken by | effect |
|---|---|---|
| `--no-acquire` | every command that compiles a project | skip dependency acquisition |
| `--checkers <n>` | the same, and `deps` | the native checker pool's size, 1 to 256; overrides `NTS_CHECKERS` |
| `--out <path>` | `build`, `emit-*`, `bind*` | where output goes; each command gives its default |
| `--entry <name[,name]>` | `build`, `emit-*`, `hir`, `stats`, `regions`, `expect-ir` | the reachability roots, by function name; repeatable. Module evaluation stays a root |
| `--product <name>` | the same | the product of `nts.config.ts` to use where it declares several |
| `--rc` | the same, and `check` | count references (C and LLVM). The JVM refuses it: `NTS2001`, memory belongs to the host's collector |
| `--main` | `emit-*`, `hir`, `stats`, `regions`, `expect-ir` | the program is an executable: module evaluation is the root, and `emit-*` writes an entry point |
| `--napi` | the same | the program is a Node addon: `emit-c` writes the Node-API wrapper |
| `--profile <id>` | the same | the provider profile a bare emission resolves under, default `native`: it decides the event loop (`gtk` runs GLib's main loop) for the backend and OS emitted for; the JVM runs none. An executable (`--main`) under a profile with no loop is refused before anything is written. A build takes each target's own |
| `--backend c\|llvm\|jvm` | `hir`, `stats`, `regions` | whose preparation to show; default `c` |

**Memory provider.** `nts build` counts references, because that is what
ships; `--nogc` builds the never-freeing provider instead, which is for tests
only. Every other command uses the never-freeing provider unless given `--rc`.
See [memory](../foundations/memory.md).

**Roots.** Without `--entry` or `--main`, a project whose config declares one
product is rooted at what that product's entry exports; a project with no
config is rooted at every `export`. For an application product, pass `--main`
to inspect what its build keeps. Names given with `--entry` are closed roots
only for an executable (`--main`, or an application product), where nothing
outside calls into the program. For an addon (`--napi`) or a library they are
the surface its host calls, so what they return stays callable: a returned or
exported closure keeps its call entry, and a generator keeps its resume.

## Building

### `nts build`

Builds every product `nts.config.ts` declares, for every target each names.

| flag | effect |
|---|---|
| `--product <name>` | build that product only |
| `--os <os>` | build only the targets whose `os` is this; an error if a product has none |
| `--out <dir>` | the output root; default `<project>/.nts/build` |
| `--nogc` | the never-freeing provider (tests only) |
| `--rc` | reference counting, already the default |
| `--entry <names>` | root the program at these functions instead of the product's entry |

- **Needs a config.** With no `nts.config.ts` beside the tsconfig it stops. A
  config with no products builds nothing, except that a package declaring
  native headers and `targets` generates the bindings its own sources import.
- **Each target's output** goes to `<out>/<product>/<target id>[-<arch>]/`.
- **Refuses before writing:** a kind the target cannot package, an app bundle
  with no `id`, a missing Android SDK or toolchain, a package that does not
  claim the target, a dependency resolver the build cannot read. Each names the
  product, the target and the fix.
- **Then, per target:** bindings for the `c:` modules the program imports,
  generated from the headers packages declare; emission; compilation through an
  object cache (`build.cache` in the config); linking; packaging.
- **Prints** ``building `<product>` for <target> into <dir>``, each artifact's
  path, notes from dependency claims, and finally `<n> artifact(s) under
  <root>`, with `missing <k> refused function(s)` when lowering refused any.
- **The event loop** is `host:loop`, resolved under the target's profile
  ([builtins](../foundations/builtins.md#resolution-at-build-time)): libuv's
  for `target.linux()`, GLib's for `target.gtk()`, the Win32 message loop on
  Windows, the main `CFRunLoop` on macOS and iOS. A product that links GLib
  under a profile whose loop is not GLib's stops with NTS1104, naming the
  packages that brought it and the gtk target.
- **Writes the build-system hooks** `integrate` names, after the artifacts.
- **Exit status:** 0 when every target built; 1 at the first that could not.
- **Reproducible.** The same source, compiler and options give the same bytes
  on every backend, whatever the project's directory, the working directory,
  `TMPDIR`, the time zone or the time of day: native objects, libraries and
  executables, class files and jars. Native tools
  run in the build directory with relative inputs, a bare absolute shared
  library keeps its path, jar entries carry one fixed date, and source names
  are relative to the project root. A test builds a fixture twice under
  different conditions on every backend and compares every artifact
  (`tooling/cli/tests/determinism.rs`).

### `nts check`

Compiles the project, runs the compiled program and node on generated inputs,
and compares the answers.

- **What it compares:** every function the entry module exports whose
  parameters and result are numbers, booleans or strings (a result may also be
  a promise of one, or of nothing). Inputs come from pools chosen to reach the
  edges: both zeros, the `int32` and `uint32` boundaries, the largest exact
  integer, fractions and `NaN`; empty, wide and astral strings.
- **How:** by bit pattern. The `Math` functions the specification leaves
  approximate match within 4 ULP ([numbers](../foundations/numbers.md#math)).
- **Backend:** `NTS_BACKEND` (`c` by default, or `llvm`, `jvm`).
  References are counted under `--rc` or `NTS_RC=1`.
- **Prints** the number of cases checked, up to 20 disagreements (`nts` and
  `node` lines), up to 5 aborts, and separate counts for cases the program
  declined, cases that timed out, and cases matched only within the tolerance.
  It ends with `agreed on every case`, or `agreed on every case it compared: <n>
  of <m>`.
- **A program with nothing to call is compared whole.** When no exported
  function qualifies, the program runs once under node and once on the
  backend, and the two must print the same stdout, byte for byte, and end with
  the same exit status; stderr is not compared. An uncaught throw ends both
  with status 1, which is an answer. A signal is an abort, a refusal the
  program reports at run time compares nothing, and a run past the
  compiled-call allowance is a timeout. A fixture records node's answer as a
  `program` row (stdout digest, length and exit status, beside its source
  digest); a `no-oracle` row is the only way to leave one uncompared.
- **Which program runs whole.** On C and LLVM, the check's own build: the
  program with the deterministic host (virtual time, one thread), whose `main`
  evaluates the module and runs the loop until nothing is runnable and no
  timer is pending. It is not the executable `nts build` ships, whose `main`
  installs the libuv host. On the JVM, the shipped entry `nts.rt.NtsMain` on
  the same classes. What the deterministic host cannot run as the shipped
  program would is refused by name before anything runs: any refusal that
  changes what module evaluation runs (a clock, `process.exit`, a construct a
  called function needs), and native code or another platform's loop. A
  refusal no evaluation reaches, such as an exported generic nothing
  instantiates, changes nothing the program prints, and it is compared. The shipped executable is held to node by each launch row's checksum
  agreement ([benchmarks](../../tooling/bench/README.md)).
- **Exit status:** 1 on a disagreement, an abort that is not the program
  declining its input, or when no case could be compared; 0 otherwise,
  including `nothing to check` when a `no-oracle` row exempts the program.
- Needs `node` on `PATH`.

## Emitting

The `emit-*` commands render one backend's output without a config's packaging.
They are what tests, harnesses and people reading generated code use.

### `nts emit`

Emits several backends from one frontend capture and one raw lowering.

| flag | effect |
|---|---|
| `--backends <list>` | required: a comma-separated subset of `c,llvm,jvm`, each once; also `--backends=<list>` |
| `--out <dir>` | required: each backend writes into `<out>/<backend>/`; also `--out=<dir>` |
| `--os <os>` | the LLVM backend's target OS |
| `--text` | the JVM listing |

Each backend's output is printed with a `[<backend>]` prefix, and
`<out>/emit.json` records each backend's directory, status (`completed`,
`failed` or `blocked`), exit code, stdout and stderr. Exit 1 if any backend
failed.

### `nts emit-c`

Renders the program as C.

- Without `--out`, prints the program's C on stdout: readable, not buildable.
- **`--out <dir>`** writes `program.c`, `program.h` and the runtime files the
  program needs (`nts_runtime.c`, the Unicode tables where it converts case,
  and so on), and `native_witness.c` where a native binding is reachable.
  - With `--main`, also `main.c` and the event-loop host (`nts_uv_host.c`, or
    GLib's under `--profile gtk`), and it prints the `cc` line that builds
    them.
  - With `--napi`, also the Node-API wrapper `addon.c`, naming each export it
    cannot wrap.
  - Under `--rc` it prints `compile the runtime with -DNTS_PROVIDER_RC`, which
    the runtime needs to free.
- **Exit status:** 0, refusals included (on stderr). 1 when an emitter decline
  would leave the C inconsistent, or when `--main` is given and the program's
  top-level code was declined.

### `nts emit-llvm`

Renders the program as textual LLVM IR.

- Without `--out`, prints the IR on stdout; declines are printed on stderr.
- **`--out <dir>`** writes a buildable program as `emit-c --out` does, with
  `program.ll` in place of `program.c`. A declined function is then fatal.
- **`--os <os>`** renders for another OS's calling convention (`windows`,
  `macos`, ...), so it can be read without a machine that runs it.

### `nts emit-jvm`

Renders the program as class files.

- **`--out <dir>`** writes the classes, under the package path (`nts/gen` by
  default), and `nts-runtime.jar` beside them. Without it nothing is written.
- **`--text`** prints each class and its methods with their descriptors,
  disassembled from the bytes written.
- Declines are printed as `declined: <code> <message>` on stderr; exit 0.

### `nts emit-wasm`

Being rebuilt on Binaryen IR. Every invocation, whatever its arguments, prints `the Wasm backend
is being rebuilt on Binaryen; see docs/targets/wasm.md` on stderr and exits
1, writing nothing; `nts build --target wasm` fails the same way. Naming
`wasm` as a backend anywhere else (`--backend`, `--backends`,
`NTS_BACKEND`) is an unknown-backend error. The design the Binaryen backend
will build is [Wasm](../targets/wasm.md).

## Bindings

Each binder writes TypeScript declarations for a foreign surface. The same
generators also run without being asked: `nts build` binds the `c:` modules a
program imports from the headers its packages declare, and every compiling
command generates the platform surfaces (`objc:`, GIR, Windows) its imports
need ([nts.config.ts](nts-config.md#platform-type-surfaces)).

### `nts bind-c`

Generates a declaration module from C headers, for named items only.

| flag | effect |
|---|---|
| `--module <name>` | required: the module the declaration file declares |
| `--header <header>` | a header to read; repeatable |
| `--define <macro>` | defined before every include; repeatable |
| `--record <tag>` | a struct or union to describe; repeatable |
| `--fn <name>` | a function to declare; repeatable |
| `--const <NAME[:brand]>` | a constant to read out of the headers, typed `c_int` unless a brand is given |
| `--no-escape <function:parameter>` | an argument the caller asserts is not retained, which lets a call pass frame storage |
| `--alias <tag=Name>` | the TypeScript name for a record tag |
| `--clang <argument>` | passed to clang, such as `-I`; may begin with `-` |
| `--out <path>` | where the declarations go; default stdout |
| `--constants-out <path>` | where the constants module (a `.ts`) goes; default stdout |

It runs clang as a subprocess (`NTS_BIND_CC`, else `CC`, else `clang`), reads
`-ast-dump=json` for the structure and checks the result against
`-fdump-record-layouts`. It derives signatures only: what a function keeps is
the author's claim (`--no-escape`). A build compiles the binding's witness
against the real headers.

Decided, not built: `bind-c` binds a library's whole headers per target, with
C shims for function-like macros and `static inline` functions and a
`node:ffi` implementation beside each binding, and generated bindings carry no
facts, so `--no-escape` stays for bindings written by hand
([C headers](../targets/c-headers.md#whole-headers)).

### `nts bind-objc`

Generates an `objc:` declaration module from macOS framework headers.

- **`--module objc:<name>`** and at least one **`--framework <name>`** are
  required, with a `--class`, a `--name` or `--package`.
- `--class`, `--protocol`, `--function` and `--name` select what to bind;
  `--package` binds the first framework whole, as a package of its own,
  re-exporting the classes it takes from the frameworks named after it.
- `--sdk <path>` is the SDK (else `NTS_APPLE_SDK`, else
  `~/.cache/nts/apple/MacOSX.sdk`); `--target <triple>` defaults to
  `x86_64-apple-macos13`. Swift names come from the SDK's symbol graphs, or
  `--symbols <dir>`.
- `--header <path>` with `--project-symbols <dir>` binds a project's own
  header (`--include` and `--framework-search` add search paths).
- `--witness <path>` and `--values <path>` write the witness and the values
  module; `--out <path>` the declarations, else stdout.

### `nts bind-gir`

`nts bind-gir <Namespace-Version>` binds a GObject-introspection namespace
(`Gtk-4.0`) and every namespace it includes: one `.d.ts`, one `.values.ts` and
one `.refused.txt` each, into `--out` (default `.`).

- **`--gir-dir <dir>`** is searched first, then `GI_GIR_PATH`, `XDG_DATA_DIRS`
  and the system directories.
- **`--header`, `--package`, `--define`**, each `<Namespace-Version>:<value>`,
  add headers, pkg-config packages and macros the GIR does not name.
- Each declaration is checked against the installed headers, so the output
  depends on the machine as well as the GIR.

### `nts bind-winmd`

`nts bind-winmd <namespace>...` binds Win32 metadata namespaces, and declares
every type they reach in its own namespace's module: one `.d.ts`, one
`.values.ts` and one `.refused.txt` each. `--winmd <file>` names the metadata,
`--arch <arch>` the architecture (default `x86_64`), `--out <dir>` the output
(default `.`).

### `nts bind`

Generates declarations for a Java package from class files.

| flag | effect |
|---|---|
| `--jar <path>` or `--classes <dir>` | the input, exactly one of them; a jar is unpacked with `unzip` |
| `--package <name>` | required: the package to bind (anonymous classes excluded) |
| `--out <dir>` | required: receives `<package>.d.ts` |
| `--prelude` | write a namespace, `<package>.prelude.d.ts`, instead of a module |
| `--self-contained` | leave out members that name classes outside the input, and say how many |
| `--members <file>` | bind only the members listed; blank lines and `#` comments allowed |
| `--overrides <file>` | references the class files do not mark non-null that are |

A class it cannot represent is refused by name, never half bound. JVM calling
contracts travel in the declarations' JSDoc (`@ntsJvm`).

### `nts deps`

Acquires the TypeScript behind the project's npm dependencies and reports what
could not be acquired: no JavaScript fallback exists, so a dependency without
TypeScript is named here rather than refused later. It writes
`<workspace>/.nts/` and publishes `<project>/tsconfig.nts.json`, which
extends the selected config and adds the acquired dependency mappings.
Acquire the desired config before compiling the published file with
`--no-acquire`.

| flag | effect |
|---|---|
| `--dry-run` | report only; write nothing |
| `--verbose` | show every specifier mapping |
| `--json` | the same report, for a machine |

## Inspecting

### `nts bench-workload <case.ts> <tsconfig.json> --json`

Reads the benchmark harness's numeric call from the named case and its
prepared TypeScript project. It typechecks the project and reports the call
without lowering or emitting it. The JSON object contains `callee` (the
exported function name), `seed` (its one finite numeric argument), and
`answer` (`"Returned"` for a number or `"Promised"` for a promise of a
number). It exits 1 if the case has no generated numeric call or its source
fails the workload contract.

Each reads the project through the same frontend a build uses. `hir`,
`stats`, `regions`, `expect-ir`, `facts`, `refusals` and `layouts` stop with
exit 1, `the program does not typecheck`, when the checker reports an error;
the others report what the frontend captured either way.

| command | prints |
|---|---|
| `providers` | what provides each builtin. Without a project: each provider in the compiler's catalogue (feature, package, kind, what it admits, `experimental` or `recorded`), then, per profile and backend, the provider each feature resolves to and why (`pin`, `preference <rank>`), or why none applies. `--profile <id>` lists one profile; `--census` prints the resolution census as TSV (the `provider-resolution-census` gate step compares it with `tests/providers/resolution-census.tsv`), `--census --write <path>` writes it, and `--census --json` prints its rows. With a project: per product and target, its profile, its `host:loop` and each builtin it reaches at run time from the roots `nts build` gives it (the module evaluation that runs at startup, and a library's or addon's entry exports; a module only an `import()` reaches, where a reached `import()` evaluates it), with the provider whose claim covers the uses and members the product takes, or why none does (naming what a claim leaves out). A row names the target's architecture where the target declares one. A product whose roots cannot be read, or whose reach walk fails, says why on its own rows and the command exits non-zero. `--product <name>` takes one product and `--profile <id>` the targets under one profile, before any product is read. `--json` prints either listing as JSON |
| `frontend` | the capture: files, nodes, types, symbols, modules, resolved calls, folded constants, time, the snapshot's digest, what is reachable, and every diagnostic. Exit 0 clean, 2 with type errors, 1 when the capture failed |
| `types` | every type the frontend resolved, as the semantic schema records it, then base types, signatures and bound DOM types |
| `hir` | the lowered program, function by function, with each refusal as `-- <location> <code> <message>` and a summary. Raw lowering by default, with a builtin's TypeScript provider kept to what the program reaches; **`--prepared`** shows the program a backend receives, headed `preparation: backend=<b> provider=<p>`, for `--backend` (default `c`). `--rc` implies `--prepared` |
| `stats` | what preparation did, as `key value` lines in a fixed order: functions, layouts, ops, refusals, specialized values, removed and kept checks, calls by kind, and the counting and region figures under `--rc` |
| `regions` | under `--rc`, which calls a region could serve and the first reason each other candidate cannot, ranked, then every site and allocation placement. `--census` prints only the versioned JSON projection of the stage-2 pre-counting graph (C or LLVM); `--compare` prints only the comparison of that graph's homes with today's placement (below); host-GC has no such graph and fails by name |
| `expect-ir` | checks the `// expect-ir:` facts in the project's own sources against the program each named backend receives: one `PASS` line per fact that holds, `FAIL` or `UNRESOLVED` per backend where it does not. Exit 1 if any fails, or if there are none |
| `facts` | per function, each numeric value's representation (`i32`, `i64` or `f64`), its range and flags (`whole`, `nan?`, `-0?`). `--prepared` for the prepared program; `--obligations` for every store into a written scalar type and whether it is proved (`--tsv` for tools); `--strict` for the strict check's errors and their count |
| `refusals` | one line per refused function of the prepared program, `name<TAB>reason` |
| `layouts` | every object layout: its name and type ids, the interfaces it implements, its base, its fields with their types and its methods; what an addon would publish; `BROKEN` where a base is not a prefix of its subclass |
| `modules` | the module graph and its evaluation order |
| `erasure` | what the program does with its `any` and `unknown` values, by declaration kind, beside a per-site control; `--sites` lists each site |
| `receivers` | every field access, by what its receiver is typed as, per file; `--sites` lists each |

`nts regions <project> --census --rc --backend c` observes the existing
stage-2 report without changing preparation. Its wire contract is
`census.schema: 2`, independent of the solver. A change to a field's meaning
or to a closed set of values for a field bumps that version. `sources` maps
origin file indices to stable source URIs and
content digests; origin spans are half-open UTF-16 offsets. Each site is keyed
by `{function, value, storage}` (the graph's SiteId) together with its complete
source origin, within one program and producer revision. All calling contexts
remain separate under that site. This is the join key for runtime site counts;
a context's numeric identity is local to this observation.

Each context reports its stage-2 home, owner for a region, primary heap reason,
all unsealed obligations, multiplicity and witness, retention frontier, and
bytes held to it. The `frame_release_unproved` reason identifies an allocation
whose references cannot be released through proved RC names. A runtime helper
case names the helper and the operation that stored or exposed the reference.
Byte bounds are decimal strings, or `null` with an explicit
unknown witness; they include backing storage and transitively held graphs.
The analysis's failure remains explicit even when no sites exist. Refused
functions are counted by `uncompiled_functions`: the census describes the
remaining graph, without claiming that refused code allocates nothing.

`by_home` and `by_reason` count distinct sites and context rows separately.
Reason groups overlap: one context contributes once to every reason kind it
has, including its primary reason. A source site with different contextual
homes contributes to each home's group. The report supplies no additive byte
total: shared retained graphs make a sum of per-site bounds misleading.
For runtime counts, use `nts emit-c <project> --out <dir> --rc --memory-census`
or the equivalent `emit-llvm` command. The emitter writes `memory-census.json`
alongside the program. Compile the runtime with `-DNTS_PROVIDER_RC
-DNTS_MEMORY_CENSUS` and run the program with `NTS_MEMORY_CENSUS_OUTPUT`
set to a result file. The instrumented program and runtime require each
other's symbols at link time.

The runtime reports one-based ordinals into that manifest, including sites
that allocated zero times. Byte and count fields are decimal strings.
Allocation volume adds requested bytes and in-place growth. Live bytes
follow allocator ownership through release or region reset. Frame slots
count once per function activation. Reservation includes allocator block
capacity and retained free-list blocks. Shared region capacity and
allocations with no census site have named totals. The measurements cover
the managed allocator, backing stores, generated native allocations,
frame slots, and the event-loop hosts' storage (libuv, GLib, CoreFoundation
and the Windows Runtime), whichever thread allocates or frees it. Storage a
host keeps past any one operation (its timers, queues and tables) and
storage made off the program's thread count as unattributed; a host's
scratch is charged to the active site, as backing stores are. Compile each
host source with the same definitions as the runtime. The counters' own
storage lies outside that accounting.

Frame slots include the storage the LLVM backend's native call ABI takes
(by-value argument copies, Win64 scratch, records an entry point receives),
counted as unattributed.

`nts regions <project> --compare [--rc] --backend c|llvm` projects the same
report's comparison with today's placement, under the same envelope
(`preparation`, `sources`, `uncompiled_functions`) with `comparison.schema: 4`. Each
calling context is judged by its site's placement, the one home emission
applies to every context of the site: frame only if every context proves
frame, otherwise the heap reason of the context that decided it. A context
agrees when that placement is the kind of home today's placement gives every
emitted variant the context reaches. `contexts` and
`agreeing` count them; every other context is one row of `differences`,
keyed by its site (`id`, `origin`) and `context_id`:

- `agreement`: `conservative` (a heap placement where today uses a frame or
  call region), `proved` (a frame, region or immortal placement where today
  uses the heap or another kind), or `unmapped` (a variant the context reaches
  could not be observed, named by `today_unknown`; such a context is never
  compared on the variants that were);
- `home`, `owner` and `reason`, the context's own home, spelled as in the
  census; `placement`, the site's joined `home`, `owner` and `reason`, with
  its number of `contexts` and the `deciding` context when they disagree; and
  `today`, each reached variant with its home: `frame`, `call-region`, `heap`
  or `host`;
- `witness`: every obligation, the multiplicity and its witness, the retention
  frontier, the last `edge` that raised the bound (with its hold for a store),
  the proof chain's `root`, every holder, and the lifetime `proofs` behind the
  bound, whose rows (and the proofs they rest on) are listed once in `proofs`.

`node tooling/records/memory-comparison.ts` runs it over `tests/memory`,
`tests/programs` and `benchmarks/cases` on C and LLVM, with and without
counting, each project prepared as its own harness prepares it.

## Other

- **`nts version`** prints the version, the semantic snapshot's schema
  version, the frontend's tsrs version and commit, the TypeScript commit, each
  local tsrs patch with its digest, and the binary's path and link time (epoch
  seconds: below a commit's time means the binary predates the commit).
- **`nts help`** prints the usage.

## Environment

| variable | read by | effect |
|---|---|---|
| `NTS_CHECKERS` | every compiling command | the checker pool's size, 1 to 256 |
| `NTS_NO_ACQUIRE` | every compiling command | `1` skips dependency acquisition |
| `NTS_BACKEND` | `check` | the backend: `c`, `llvm` or `jvm`; an unknown name is an error |
| `NTS_RC` | `check` | `1` counts references |
| `NTS_NODE` | anything that reads `nts.config.ts` | the node that evaluates the config; default `node` |
| `CC` | `build` | the C compiler command line, such as `zig cc`; default `clang`. The LLVM backend requires a Clang-family driver (`clang` or `zig cc`, including wrappers); other drivers refuse before binding generation or compilation. ThinLTO only when it is clang. PIC builds detect GCC through predefined macros and compile nts-owned units with `-fno-semantic-interposition` ([native policy](../targets/native.md#the-c-runtime)) |
| `NTS_BIND_CC` | `bind-c`, `build` | the compiler that parses headers; else `CC`, else `clang` |
| `ANDROID_HOME`, `ANDROID_SDK_ROOT` | `build` | the Android SDK; default `~/Android/Sdk`. Set and not a directory is an error |
| `GRADLE_USER_HOME` | `build` | the Gradle cache searched for pinned jars |
| `NTS_APPLE_ROOT`, `NTS_APPLE_SDK`, `NTS_IOS_SIMULATOR_SDK` | `build`, `bind-objc` | Apple sysroots and libuv; default root `~/.cache/nts/apple` |
| `NTS_WINDOWS_ROOT` | `build` | Windows libuv per architecture; default `~/.cache/nts/windows` |
| `NTS_TYPES_ROOT` | every compiling command | the store of generated platform surfaces; default `~/.cache/nts/types` |
| `NTS_NAPI_INCLUDE` | `build` | the Node-API headers an addon compiles against |

## Decisions

- **Any refusal fails `nts build`;** `--partial` writes the program without
  the refused parts, for experiments, and says so (10-27,
  [log](../records/notebooks/decisions-log.md#language-and-hosts-10-27)).
- **Shipped native programs count references;** never-freeing is for tests
  only, which is why `nts build` counts by default
  ([log](../records/notebooks/decisions-log.md#memory-and-vendored-code-10-22-10-23)).
- **Benchmarks build exactly as `nts build` does, and `nts build` uses
  ThinLTO** ([log](../records/notebooks/decisions-log.md#numbers-and-json-10-22)).
- **A missing builtin is `NTS1100`, "not on this target",** checked per target
  against one full lib ([log](../records/notebooks/decisions-log.md#builtins-and-runtimes-10-22),
  decision 11).
- **A diagnostic registry** lists every code the commands print, with its
  meaning, whether it is permanent or "not yet", and its message; the missing
  early errors are completed in phase 3 (L21; 10-28,
  [log](../records/notebooks/decisions-log.md#language-10-28)). Not built.
