# Memory management (native)

**Status:** decided (M1–M5 below); the new analysis is not built yet. This
page covers C and LLVM; the JVM uses its host's garbage collector, as
Wasm's design does.

How nts decides where every object lives and when its memory comes back, so
that compiled TypeScript allocates less, frees faster and stays smaller than
node and Bun.

Terms used below:

| term | meaning |
|---|---|
| **RC** (reference counting) | each heap object counts the references to it, and is freed when the count reaches zero |
| **retain / release** | add one to / take one from a count |
| **borrow** | use a reference without a count of its own, because something else provably keeps the object alive |
| **move** | hand a reference on without touching the count; the giver stops using it |
| **frame placement** | an object lives in its function's stack frame because nothing outlives the call |
| **region** | memory that many objects are allocated into by bumping a pointer and that is freed all at once (a *reset*) |
| **cohort** | the objects that die together at one reset |
| **reuse** | building a new value in the memory of a dying one, when a run-time check shows nothing else refers to it (Perceus) |
| **cycle collector** | the backstop that frees groups of objects that refer to each other and so never reach a count of zero |

## Where nts stands

**Built, and working well:**

- **Ownership, one answer per value** ([record 0024](../records/0024-one-ownership-answer-per-value.md)):
  borrowing inferred across the whole program, moves, consuming parameters.
  `tests/memory` ratchets counted operations and allocations, with an argument
  for each floor and an explicit account of remaining avoidable work.
- **Objects that never leave a function live in its frame**
  ([record 0006](../records/0006-objects-and-their-lifetimes.md)); objects whose
  every use is a field read or write become plain values.
- **Strings grow in place** when nothing else refers to them
  ([record 0029](../records/0029-a-string-that-grows.md)), and a string only
  appended is written straight into its destination.
- **An inline retain/release fast path,** and a cycle collector (Bacon and
  Rajan's trial deletion) that skips every type proved unable to form a cycle.
- **Releases specialized by type** ([record](../records/memory-typed-release-878.md)):
  releasing a reference whose static type names an acyclic layout with no
  erased field calls that layout's own release. It checks the object's
  descriptor against the layout's (a subtype falls back to the generic
  release), and at zero releases each field through its own typed release, to
  a fixed depth. The collector walks a layout's fields through its own trace.
- **Call regions:** a call whose allocations all stay inside its result runs
  in a region that is reset when the result dies.

**Where the cost is now:**

- **Freeing a dead structure one object at a time.** json-parse spends about
  28% of its cycles tearing down the previous document. A region per parse
  measured −50% wall time: from 1.58x to 0.78x node, and from 1.35x to 0.67x Bun.
- **Count traffic in sorts:** a sort that moves elements without counting them
  measured −11.7% on `map-entries-top-k`.
- **Fat objects:** 40 bytes of header and allocator bookkeeping before an
  object's first field.

**What the experiments taught:**

| experiment | result | lesson |
|---|---|---|
| never freeing containers | slower on every row (join +74%, memory 18 → 328 MiB) | freeing at once and reusing the block immediately keeps hot data in the cache; RC is the right base |
| a region for everything in a call | parse −50%, but append +7–9% | regions pay for objects that die together, and lose for short-lived temporaries: placement must be **per allocation site** |
| growing strings with `realloc` | memory up to 816 MiB; join +65% | the allocator's per-size free lists never give memory back to other sizes; the allocator, not reuse, was the problem |
| a region API that no call uses | +0.8% instructions on join | a mechanism no site selects must cost nothing: decide it at build time |

**The structural problem:** four passes (`escape.rs`, `own.rs`, `regions.rs`
and the unlanded R4(b) analysis) each answer "who can reach this object, and
until when" with their own model. R4(b) works on code after counts are
inserted and reconstructs ownership from them; after 5,800 lines, all 372
allocation sites in json-parse are still undecided.

**The defects behind these rules** (each found on `main`, now fixed and held
by its fixture):

| defect | effect |
|---|---|
| a region clone is compiled without counting, but the array and map helpers it may call keep their counting contracts: a push stores without a retain, a truncation releases | memory corruption: a `build(s)` that pushes the caller's string and then sets `a.length = 0` double-frees it |
| `escape.rs` and `regions.rs` start optimistic and stop after a round cap (32, 256) without checking that they converged | an object passed down a call chain longer than the cap and stored in a global is put in the caller's frame: a dangling stack pointer |
| an allocation inside a loop may share one frame slot when its container is also allocated in a loop, though their instances overlap | a wrong answer: an inner loop's objects stored into an outer loop's array all become the last one |

These shape the rules below: no analysis publishes an unfinished answer, a
frame slot needs a proof that instances never overlap, and every runtime
helper a region calls has an ownership contract for references from outside
it.

## Against the state of the art

| system | strengths | what it relies on that TypeScript lacks |
|---|---|---|
| **Koka (Perceus)** | counts placed exactly; in-place reuse of dying values; rbtree within 10% of C++ | immutable data; no cycle collector at all |
| **Lean 4** | borrowed parameters; reset/reuse | purity; no cycles |
| **Nim ARC/ORC** | moves, borrowing, a Bacon–Rajan cycle collector that skips acyclic types: **nts's closest relative**, reached independently | it must assume every non-final class can form cycles, and offers an unchecked "acyclic" annotation |
| **Swift** | ownership SSA, copy-on-write, stack promotion | atomic counts everywhere; no cycle collection |
| **Lobster** | single owner chosen at the first store; ~95% of counts removed | single-threaded; cycles only reported |
| **High-performance RC runtimes** (RC Immix, LXR) | deferred and coalesced counting | stack maps and write barriers, which a C backend cannot provide cheaply |
| **MLKit and later region inference** (Tofte–Talpin; Aiken, Fähndrich and Levien) | regions inferred by the compiler, with multiplicity and allocation/reset placement | ML's types and effects; the MLKit team found regions without a collector fragile under program change |
| **Elsman, PLDI 2023** ("Garbage-Collection Safety for Region-Based Type-Polymorphic Programs") | shows a real unsoundness: a collector following a pointer into a reclaimed region that the program itself never reads again | — it applies to nts directly: the cycle collector walks references |
| **Oxidizing OCaml** (ICFP 2024) | locality, uniqueness and affinity inferred as separate properties | a modal type system |
| **Iso** (PLDI 2025) | request-private collection by tracking visibility at run time | a tracing collector; a possible hybrid if static cohorts stall |

How nts compares:

- **Allocation: ahead.** None of them chooses frame, region or heap per
  allocation site from a whole-program analysis.
- **Counting: about level.**
- **Reuse: behind.** Perceus reuses any dying value of the right size; nts
  reuses only strings.
- **nts can never be as simple:** TypeScript objects are mutable, shared and
  can form cycles, so some uniqueness checks stay at run time and a cycle
  collector stays as a backstop. The realistic floor is what C++ pays with
  `shared_ptr`: counts only on references that are genuinely shared and
  long-lived. How far static analysis shrinks both is in
  [How small the dynamic part can get](#how-small-the-dynamic-part-can-get).
- **Influences:** record 0024 names Perceus's reuse as the next step; the code
  cites Swift's ownership model, Lobster and Bacon–Rajan. Lean, Nim, Koka and
  Roc were not used.

## The design

**Keep reference counting as the base. Give every allocation site one home,
chosen by one whole-program analysis run before counts are inserted. Then
reuse dying values in place, and let the cycle collector see only what none of
that could prove.**

### Principles

1. **One answer per allocation,** as record 0024 gave one answer per value.
   Passes read it; none re-derives it.
2. **Proved, never declared.** A fact not proved falls back to the counted
   heap, which is always correct. No user-visible memory annotations.
3. **Decide statically; check cheaply at run time where aliasing hides the
   answer:** in-place writes stay behind a "count is one" test, as in Koka,
   Lean and Swift.
4. **Per site, not per type:** one type has short-lived and long-lived
   instances.
5. **A mechanism no site selects costs nothing.**
6. **The cycle collector is the backstop,** seeing only what can form cycles.
7. **Frame-limited:** a transformation may keep extra memory alive only up to
   a bound per active call (Lorenzen and Leijen's frame-limited criterion);
   reuse, borrows and anchors included.
8. **Fail closed:** an analysis that runs out of rounds or budget answers
   "heap" (with a named reason) for everything it did not finish. It never
   publishes an unfinished optimistic answer.

### The ladder of homes

| home | lifetime | cost per object | status |
|---|---|---|---|
| registers | no object at all | none | built |
| stack frame | dies before its function returns | a store or two | the shared memory analysis places objects and bounded strings when their instances cannot overlap |
| cohort region | survives exactly until a chosen reset | a pointer bump; nothing at death | built per loop iteration from the analysis's plan, and per call by the older call-region rewrite until the plan covers a call's arrival |
| counted heap | everything else | an allocation, counts, a free at zero | built |
| immortal | the whole run (literals, constant data) | nothing | built |

An allocation in a weak alias class can keep its frame when every instance
is bounded by its own frame and the repetition proof establishes one live
instance per activation. A class reached through a holding slot of an
incoming object, or from live producer or loop feedback values, counts as
reaching each member.

Inside the counted heap, in order: counts removed by borrowing and moves
(built); reuse of a dying unique value (strings built, arrays and objects
next); cycle collection only for what can form cycles.

**A dispatch slot's implementations are the product's supply contract.** A
virtual call's outcome, and so whether a value it keeps live can stay in its
frame, is the join of the bodies the slot can run. A native product's slot is
complete from the program's layout rows and interface defaults: its tables are
emitted from those rows with static descriptors. Its objects are made only by
compiled code: a C host or a Node addon receives instances from compiled
constructors, a foreign function cannot return a class object, and a
`declare class` has no native constructor. So a receiver from outside the
program still runs one of the program's rows. A host-collected product's slots
are open, because a host class may extend a published class. A row naming a
body the program does not contain, or a body with no executable code, leaves
the slot unsealed in every product. The join covers every executable row of
the slot, whichever layouts the receivers were allocated from. The call index,
the dispatch links and the outcome fences read one target authority.

### The memory census

`nts regions <project> --census --rc --backend c` projects the existing stage-2
report into a versioned JSON schema. It retains each SiteId and source origin,
every context's home and obligations, multiplicity and retention frontier.
Unknown byte bounds and failures remain explicit. The report leaves placement
and ownership decisions unchanged. The [CLI contract](../reference/cli.md#inspecting)
defines its join key and summaries; the [records contract](../workflow.md#records)
defines when observations are refreshed. Each program in the canonical memory
group has a tool-written record under `results/memory-census/`; missing or
changed-input observations land pending and are written by the full check.
The static graph does not yet seal runtime footprints, so an unknown byte
bound cannot establish the frame-limited retention bound of principle 7.

With `--memory-census`, native emitters carry site IDs into the existing
allocation calls. The paired runtime measures allocation events, requested
byte volume, live peaks, bytes given back at region resets, and current and
peak allocator reservations. A region block's first attributed site owns its
capacity through reset and caching. While the block is active, other sites
reserve their occupied slices. On reuse, the first attributed site in the
new activation takes ownership. Blocks awaiting their first attributed site
have a shared reservation total. Runtime-owned collector buffers and native
frame slots without a site count as unattributed.

The measured cases are `array-copying-methods`, `cyclic-churn`,
`immutable-update`, `record-word-counts`, `release-acyclic`, `sort-objects`
and `tree-teardown`. For each case, the census uses the benchmark harness's
shared workload selector to resolve the exported function and its numeric
seed. It runs that call once on C and LLVM and compares both answers with
Node. Each measurement joins the backend's counters to the static graph
emitted from the same preparation.

### The one memory analysis

One whole-program analysis over allocation sites, run before counting, at the
level `escape.rs` and `regions.rs` already work on. It generalizes escape
analysis from "does this outlive its frame?" to "which scope does this outlive?",
as Go's and HotSpot's escape analyses do. It produces, once:

- which values denote the same object;
- which sites, parameters or globals each object field, array element and
  closure capture may hold;
- per function: which parameters escape, are stored, returned or captured, and
  which fields it writes;
- for each allocation, what its fields, elements and map values can hold at
  run time: the possible kinds of value, and number facts. These are joined
  over every write through every alias, and become unknown at any writer the
  program cannot see. Releases, number specialization and bounds read this
  one summary, never a declared element or value type;
- **the home of each site**, per calling context, and the site's one
  placement: one emitted operation serves every context, so a site is frame
  only if every context proves frame, and otherwise takes the heap reason of
  the context that decided it.

**How it is formulated** (the review of 2026-10-27 showed that naming the
outputs is not enough):

| part | treatment |
|---|---|
| aliases | inclusion-based may-point-to (directional); unification only as the fallback when a budget runs out |
| locals | flow-sensitive, over SSA |
| object fields | field-sensitive edges; a strong update only for an object proved to be a single instance |
| arrays and maps | one summary element at first, refined only where a row needs it |
| dynamic instances | a site's most recent instance tracked apart from its summary; repetition domains and multiplicity, so that "allocated in a loop" says how many instances can be live at once |
| calls | parametric summaries: returned aliases, stores, captures, callbacks, exceptions, suspension, reentrancy |
| context | bounded and selective; one shared summary per recursive component, solved bottom-up over the call graph's strongly connected components. Past the bound, the virtual and closure calls of one slot and arity share one dispatch summary, which reaches each implementation's merged context once, so linking costs calls plus implementations, not their product |
| roots and continuations | closure environments, generator and async frames, promise reactions, module slots, erased payloads, raised values, and the runtime's own roots (cycle candidates, weak structures) are graph nodes with their real lifetimes. A cycle candidate is exactly what the collector can buffer: under counting, a heap-placed allocation whose descriptor is cyclic, asked of the same `Cycles` the backends emit from. Everything it reaches, through acyclic containers too, stays on the heap, and a site it reaches becomes heap, which makes the site's other contexts candidates in turn |
| placement | derived from reachability, lifetime, multiplicity and the runtime contracts together; **one site can have short-lived instances and one survivor** (a loop that keeps its last match), and such a site stays on the heap unless a proof splits its instances |
| budgets | unfinished proofs fail closed to the heap with the budget reason in the report. Withhold `WeakUnionBudget` when every instance has an own-frame bound and the repetition proof establishes one live instance per activation over the widened graph |

It runs after the transformations that create closures and coroutine frames,
and a later rewrite that changes them invalidates its facts.

Frame placement reads the proof before reference counts are inserted. The
same alias graph proves that no older instance is reachable from live values
before the producer or on the feedback edges that every repetition crosses.
The collector walks the graph with both abstract instances. A cycle of frame
objects has no buffered member. A buffered heap root that reaches a candidate
keeps it on the heap and can make it a root in turn.

The next consumer is per-site region placement. The migration comparison follows
each site's contexts into the emitted variants and groups any differences by
their witnesses. `tooling/records/memory-comparison.ts` runs it over the
registered corpora on C and LLVM with both memory providers. Each placement
stands on its own proof.

**R4(b) is redirected into it:** its result types, report, budgets, fixtures and
reset audits are kept; its analysis of already-counted code is not.

### What it unlocks

- **Regions per site:** inside a cohort, only the sites whose objects survive
  to the reset use the region; short-lived temporaries stay on the heap, where
  their memory is reused at once (the append lesson, decided statically). The
  held arena API lands with its first caller here.
- **Count leftovers:** a release specialized by the object's known type; a sort
  that moves references; a map key counted once; and anchors released at their
  last borrow instead of at function exit (today a list built, walked and then
  idle stays alive to the end of the function).
- **Reuse for arrays and objects:** `xs = xs.toSorted(c)`, `xs = xs.map(f)`,
  `xs = [...xs, v]` and `state = { ...state, k: v }` can reuse the old value's
  storage. TypeScript's immutable-update style gets C-like cost. Being the only
  counted reference is **not** enough to overwrite the source while the
  operation runs:
  - `map`'s callback receives the original array and can read it
    (`xs.map((x, i, o) => o[0])`);
  - a comparator or callback can read `xs` through a closure;
  - getters run during an object spread;
  - a throw part-way must leave `xs` holding its old value
    (`try { xs = xs.map(...throws...) } catch {}`).

  So there are two mechanisms. **Overwriting in place** applies only where no
  callback, getter or iterator can observe the source and no throw can expose
  a half-updated value. **Recycling the storage** of a value proved dead after
  the operation into the next allocation of its size class is Perceus's reuse
  token, and is always safe. Start with the proved subset.
- **A page-based allocator** (try vendored mimalloc first, as Koka, Lean and
  CPython ship): one size per page, empty pages shared by all sizes, which
  removes the cause of the `realloc` failures; then a 16-byte header instead of
  40 bytes of overhead. What the 2026-10-27 research changed in the
  experiment:
  - **Hot reuse is not guaranteed.** mimalloc keeps a page's freshly freed
    blocks on a separate list until allocation runs out, so the block just
    freed is not necessarily the next one returned. nts's measured advantage is
    exactly that immediate reuse, so the experiment measures reuse distance,
    not only time.
  - **Size:** in a standalone probe (GCC 13, `-O2 -flto`, gc-sections,
    stripped; measured by the reviewer), a program grew from 14 KB with libc to
    119 KB with mimalloc v2 and 127–152 KB with v3; rpmalloc was 35 KB. nts's
    hello world is about 16 KB, so allocator size is a decision criterion, and
    rpmalloc joins as a comparator. The size is measured on nts's own programs.
  - **Isolate the allocator:** keep today's header, prefix and accounting.
    Route every storage family through the adapter (objects, array buffers,
    side allocations), and remove nts's own free lists for what is
    substituted, or frees never reach the allocator. Use the explicit
    per-thread heap API, not a malloc override. Regions keep their bump
    allocation and take their chunks from the allocator.
  - **The header comes later and separately.** The prefix holds a free link
    (fine in dead storage) and the cycle collector's candidate index (live
    metadata). Moving the index into the count word clashes with destruction,
    which writes the dying-list pointer into that word before unbuffering
    (`nts_destroy`).
  - **Today's state, corrected:** blocks above the pooled sizes already go
    back to libc's `free`; only pooled sizes are kept.
- **Weak references:** `WeakRef`, `WeakMap`, `WeakSet` and
  `FinalizationRegistry`, as decided, including the cycles that run through a
  `WeakMap` (ephemerons). Their rules constrain everything before them, so
  they are in the contract from stage 0:
  - a target made or read through `WeakRef` stays alive until the current job
    ends (the specification's kept list);
  - cleanup callbacks run as jobs, never inside a release or a collection;
  - a registry's held values are strong;
  - a value's reference back to its own `WeakMap` key does not keep the entry
    alive;
  - an object that can be weakly observed is always on the heap, never in a
    frame or region, and its storage is never reused while a weak reference
    can still name it;
  - the object header and the allocator leave room for a weak flag and a side
    table.

### Resetting a region is safe only if nothing can still walk into it

Elsman (PLDI 2023) found the failure that region schemes over a collector hit:
the program never reads a pointer again, but the collector follows it into
reclaimed memory. nts's cycle collector walks references, so a reset proof must
cover the runtime too: no cycle candidate, collector work list, weak structure
or traced field can reach reclaimed storage, or those edges are cleared first.
Source-level last use alone is not a proof. A use after reset is caught at
run time: under ASan regions keep no blocks and free lists stop recycling, and
under `NTS_POISON` a reset fills its blocks with a pattern, checks membership,
and aborts if a buffered cycle candidate lies in the region or points into it.

### A region needs two proofs

A site goes into a region only with two proofs, and without either it stays on
the counted heap:

- **Lifetime:** no reference to an object outlives its region. This is what the
  analysis above proves.
- **Retention:** the region adds only bounded dead memory compared with the
  counted heap. The count covers object bodies, the backing stores of arrays
  and strings, regions kept alive past their reset, and heap objects held
  through the fields of dead region objects, since a small region can hold the
  only reference to a large heap graph. A size cap per region does not bound
  it. In a loop that leaves one survivor per iteration, a dead temporary in each
  iteration's region that still points at the previous survivor keeps every
  earlier region alive, while the program's live data stays small.

### A loop iteration's cohort

The analysis proves a cohort for one iteration of a natural loop
(`hir::memory`'s cohort proof), from the same solved graph, lifetimes and
collector roots that frame placement reads. Only a site whose frame proof
failed for its repetition or its storage bound alone is considered: any other
obligation is a route out of its frame, and so out of any iteration. A
considered site joins only with a witness against each route below, and
otherwise keeps the heap with the obstacle named in the memory report:

| route out of the iteration | the obligation that closes it |
|---|---|
| returned, stored in a module binding, raised, handed to the runtime (a callback, a promise reaction) | bound to its own frame, with no other obligation |
| walked by the collector | no collector root reaches it |
| stored in an object the iteration did not make | every slot that may hold a member belongs to a member |
| holding an object the iteration did not make | every slot of a member holds members or immortal objects |
| carried to the next iteration or past the loop in a value | no value naming a member is live into the block each iteration enters, and the block dominates every hold |
| named by a value reference counting could release after the reset | each value naming a member is a member or a field or element load from one |
| suspended in an await or a yield | its function does not suspend; a generator's state crosses a yield only in its frame object, which the iteration did not make |
| dropped or overwritten before the iteration ends | every repeated instance reaches one append-only batch array through a guaranteed append or a unique store into a fresh holder |
| an array shrunk, overwritten, or grown on the heap | a member array is only read, measured and appended to by a member append that names the allocation itself, every member append grows a member array, and no other function names it |

A retaining store follows the allocation in the same straight-line block.
A direct callee can supply the store through its acyclic entry block when
its actual operands name the fresh objects. A parametric leaf summary
provides the same guarantee for stores of its actual arguments. The shared
exceptional-outcome facts must seal the path to the store. A conditional
store, a store after a join, and a caught exception that can continue the
batch after skipping a store leave the affected sites on the heap.

One array anchors every repeated object until the common last-use frontier.
It is made once per activation, retains each appended instance, and shares
the cohort's exit frontier. Member loads borrow through block-local slot
reads. Independent batches may die at different frontiers. Other fixed-layout
objects can add at most one body per site per activation.

An append in a region leaves its previous backing there. Doubling bounds the
abandoned backing below the final backing, separately from the live array
and its objects. An iteration with no repeated site stays on the heap because
opening and resetting a region would cost more than freeing its objects.

Each selected site names its own home, as a frame allocation does: placement
makes the region's handle first in the block each iteration enters once and
hands it to each member allocation as an operand (`nts_object_new_in`,
`nts_array_new_in`); once counting is placed, each append to a member array
names the handle too (`nts_array_push_in` and its `_ref` and `_value` forms)
and grows the array there. Nothing switches where other allocations go: the
region is never the active one, so no heap object is made in it and no member
on the heap, whatever runs between two members. The verifier holds every
named home to a cohort's handle that dominates it, and every append in a
region to an array made in that region. Placement holds the handle after the
last read of anything a member made; reference counting's release of the
handle is the reset, on every normal and exceptional path. A value that names
a member is immortal to ownership, so no release follows the reset. A function
holding a cohort is never also a call region's callee, and throw-only code
that names a cohort's region stays in its function.

A site's home is fixed at compile time. A run-time quota that sent a region
site to the heap when full would need both homes' counting code at every use,
so nts has none: a site whose retention is not proved bounded stays on the
heap.

Speed and space are separate acceptance criteria. Each stage 3 row is
measured at three input sizes and iteration counts. Its retained bytes (region
bytes, regions kept alive, heap bytes held through region fields) must not
grow faster than the counted heap's live bytes. A speedup at one size proves
nothing about space.

### Taken slots

A load from a slot that a later store overwrites takes the slot's reference:
the count moves into the loaded value, and the store loads and releases
nothing. Until that store the slot names an object it does not count, and the
cycle collector walks slots.

**A collection never sees a slot that nothing counts.** While the loaded value
holds the count, a walk is safe. The container is alive for the store, so
something outside the walk holds it, and restoring the counts from there
reaches the object. Between the operation where the count leaves the value and
the store, the first of these that holds keeps every collection out
(`compiler/core/src/hir/own/taken_slots.rs`):

| answer | when | what counting does |
|---|---|---|
| undisturbed | no operation on the way can start a collection, and only strings and scalars are read, made or replaced, across any blocks | nothing |
| quiet | the way lies in one block, and no operation in it can start a collection by itself | the releases that belong there follow the store |
| held | otherwise | the value keeps its count to the store |

Every release of anything but a string can start a collection, an acyclic
object's included, since a destruction drain ends by asking for one. A string's
release and an allocation cannot. A call can, unless the callee is a function
already counted that holds none of these, or a runtime helper listed as
releasing nothing but strings. Functions are therefore counted callees first,
and an unlisted helper or operation counts as one that collects.

A take exists only where every way out of the window reaches the store, finds
the slot null, or ends the program. A block that ends the program gives no count
back. A program that counts foreign handles takes only where the window is
undisturbed: a release of a handle can run program code, and moving it past its
value's last use would run that code where nothing expects it.

### Moved into a slot

A store hands its value's count to the slot when the value is not read past the
block: `const items = [item]` counts nothing. A read of the value after the
store then leans on the slot.

**A count moves only where nothing reads the value afterwards, or where the
slot provably keeps it through the last such read.** Everywhere else the store
takes a count of its own, and the value gives its count back after its last read
(`compiler/core/src/hir/own/moved_slots.rs`). A read of the value is also a read
of anything that leans on it: a field borrowed from it, a view of it, a value
whose count moved into it, the block's own way out.

A slot keeps its value through a read when both of these hold.

- **Nothing on the way may write it.** Writes are told apart by storage and
  followed through calls, the same facts a take uses. A store over a slot that
  is still zero replaces nothing. No call writes a `readonly` slot, and a
  closure's captures are `readonly`. A suspension queues the resumption, which
  runs after the function has returned, so it writes nothing here. A load that
  takes the slot's count ends what the slot keeps.
- **Its container is alive.** A count this function holds does that, since its
  release waits for the same read; so does the caller's, for a parameter. A
  container that moved into a slot itself, or was loaded out of one, lasts as
  long as that slot keeps it, and the question repeats there.

A count handed to a call goes to a container the caller cannot name. It moves
only where nothing reads the value after the call and the call is given the
value nowhere else, whether as another argument or as what another argument was
loaded out of.

A program that counts foreign handles keeps a value only in a `readonly` slot:
a release of a handle can run program code, which can write any other.

### Children stored in their owner

Native placement can put a child's fields in the allocation of its owner.
The owner has the one managed header. A child field access becomes an access
at the corresponding offset in that allocation. If the child's back edge
always names the owner, the access uses the owner's reference directly.
Neither edge appears in the descriptor's list of counted references.

The solved memory graph identifies the possible allocation at each access
and the slots that can hold it. A construction witness pairs the instances
by requiring both allocations and the establishing stores on one straight
path before either object is published. A read may use the child only to
access payload fields or test presence. A separate holder, writes to either
established link, an uncovered call or observer, an exceptional or suspended
construction, and an incompatible layout keep ordinary objects. The native
rewrite verifies that every use of a removed reference has disappeared
before counting.

The current placement rewrites one always present, scalar-payload child per
owner layout. A distinct child layout can still be allocated on its own
elsewhere. All allocations and accesses that use the rewritten owner layout
must agree on the placement.

### Records held by an array

The array's element slot can be the owner in the same placement proof. A
dense array of proved records keeps the payloads consecutively in its element
storage. The array has one managed header. Each slot has the target ABI's
record alignment and stride, with no object header or element count. A
field-only borrow names one slot in the current storage and keeps the array
alive through its last access. Array growth still copies the storage, so a
borrow must end before a write that can replace the record or move that
storage. The move into the slot occurs after construction has evaluated the
values of the fields.

An earlier checking read can prove a replacement index where the paths to
the write all passed through a read of that same slot. The bounds proof
can exclude predecessors using the comparison facts at the write and stops
before a definition could belong to an earlier loop iteration. This proof
requires the private array's operations to leave its length monotone.

The proof joins every allocation and use the memory graph reaches. A record
must have exactly one installing array slot on any execution that publishes
it, and an element read must have only field uses. A second holder, an
identity or erased use, an escaped array, a layout with open dispatch, or a
suspended lifetime keeps the ordinary representation. A hole or null element
also keeps that representation. Checked reads still perform the original
index check. A guarded presence test still reads the array's length, and
iteration lowered to length and indexed reads uses the same slot proof.

Native placement handles scalar payloads, dense construction, append and
indexed replacement. A record's embedded scalar child can be part of the same
payload. For a payload with reference fields, the slot owns the fields'
references and the descriptor walks them in each initialized slot. Replacing
or destroying a slot releases its fields. A storage move transfers those
fields with the slot.

An operation that removes or moves slots needs every affected borrow to have
ended. `pop` releases an unused payload, and a field-only use of its result
can take the fields before the slot disappears. `splice` can transfer
removed payloads when the receiving array proves the same storage and
ownership, and moves the survivors as complete records. `sort` permutes
complete records stably. Its comparator may borrow them for the duration of a
comparison when its effects prove that it cannot publish them or observe or
modify the array during the reorder. Each operation still observes JavaScript
absence and length semantics. The first native form leaves these operations
on the ordinary representation.

A call can carry an inline array only when it has a sealed entry for that
storage and its summary covers every use of the array and its slots. Passing
an array to an unproved entry keeps its ordinary representation. The same
proof can select parallel primitive arrays on the JVM, with one common
extent and each field indexed by the same slot number.

### Closed pairs

A release that leaves one count can reclaim a fixed-layout self edge or a
pair of reciprocal owned fields. The tested edges must account for the whole
count of each member. The native emitters generate bounded tests from the
same physical field plan. The plan excludes the frames of suspended
functions, which the runtime writes. Every operation that can store into an
object is named in the plan (`compiler/core/src/hir/closed_pairs.rs`), so one
it does not know leaves the program without tests. Foreign ownership and a
collection in progress also leave the release on the ordinary path.

A licence pays only where the compiler sees a path that links the same
instances and can leave their links intact at a return or around a loop.
The plan weighs the collector visits those cycles can save against the
reachable release checks and tests, weighting sites by loop nesting in
the body and its direct callers. A store through an alias or a call that
may write a link ends the evidence that the link still holds. A pair
always broken on those paths offers no collector work to save.

The tests trust what the cycle collector trusts: each traced field of a live
object is one count, held by the slot or by the value a load
[took it into](#taken-slots). A candidate release can start a collection, so an
uncounted pointer that a closed pair could leave dangling is already an error
at that release. During a destruction drain the collector waits, and a closed
pair only joins the drain's list.

An owned root keeps a borrow alive through its last read. A slot overwrite
within that window gives the borrow a count of its own. A live borrow
therefore has an outside count behind it when a closed pair is tested.

A matching test clears the reciprocal edges before destruction. Both
members leave the candidate buffer and are marked dying before the drain
releases their other fields. A self edge clears one slot and queues one
object. The memory counters record these deaths separately from the cycle
collector. Programs with no generated test use the ordinary runtime.

### How small the dynamic part can get

Static analysis cannot remove the run-time checks and the cycle collector for
every program: whether two references can denote the same object is
undecidable in general, so any analysis must answer "maybe" somewhere, and
"maybe" needs a run-time answer. Languages that avoid both do it by
restricting the language (Rust's ownership types, Koka's and Lean's immutable
data), which TypeScript does not allow. What the compiler can do is make both
rare and cheap:

- **Uniqueness:** a value the program has not yet stored, captured or passed to
  unknown code is unique by construction; the memory analysis reports it, and
  its in-place updates skip the test. The test remains only where a value came
  from a container or a caller, and there it is one comparison (Koka measured
  about 1%).
- **Cycles:** the collector only ever sees heap objects of a type that can form
  a cycle, after a decrement that left them alive or a
  [move that can close one](#a-move-that-closes-a-cycle).
  - Whole-program type analysis already removes most types (nts sees every
    class, so it needs none of Nim's "any subclass may close a cycle").
  - Stage 8 proves trees from how they are built. Being unpublished is not
    enough: `x.next = x`, or two fresh objects linked both ways, closes a
    cycle before either escapes. The proof is an order: every reference
    stored into a field points to an object created strictly earlier, with no
    field rewritten afterwards, covering self-edges, aliases, erased stores and
    calls made during construction.
  - A cyclic structure in a cohort region needs no collector at all: the reset
    frees it whole.

  What remains is a program that genuinely builds cycles on the long-lived heap
  (doubly linked lists, parent pointers, graphs), and there the collector is
  the right tool.

### Threads

One heap per thread, with plain (non-atomic) counts permanently. JavaScript
workers share no objects, only `SharedArrayBuffer` bytes, so no program can
tell. Atomic counts cost 5–59% in Koka and 1.13–2.31x in Lean.

Later, sending can avoid the structured clone where the compiler proves it
safe:

- **A move:** the sender never touches the sent graph again, so the whole graph
  changes owner in one step, as Nim's `Isolated[T]`, Pony's `iso` and Verona's
  regions do.
- **Frozen sharing:** the graph is never written after it is sent, so both
  sides read one copy. It cannot carry per-object counts then; it is shared as
  one unit with one count, or as immortal data.

Both wait for workers (stage 9).

### A move that closes a cycle

Trial deletion starts from objects that lost a reference from outside a cycle.
A decrement is one way to lose it. A move is another: the count goes from a
running job into a slot, and nothing falls. The moved object is garbage from
then on only if its new holder was itself reached through the object, so the
question for each move is **whether the container is held by what moves into
it**. A container held by anything else loses that holder later, by a decrement
or by a move that asks the question again.

Where it can be, the move offers the object as a release would, polling the
collector with it (`nts_promise_suspend`).

| move | answer |
|---|---|
| a suspended frame into a promise's reaction | **offers.** The frame holds the promise it waits on. |
| an adoption into the inner promise's reaction (`return promise`) | **offers.** The adoption holds the inner promise. |
| a reaction's callback (`then`, `catch`, `finally`) | cannot. The callback object is fresh and takes its own count of the closure; the caller's count of the closure and of the promise falls afterwards. |
| one element's job of `Promise.all` or `Promise.race` | cannot. Each job takes its own count of the shared state, and its maker releases the first count after subscribing; the caller holds the sources. |
| an object into a program's own slot, array or call | cannot. Counting keeps a count where the move would close a cycle ([moved into a slot](#moved-into-a-slot)). |
| reactions into the microtask queue, a tick, a posted task, a timer | cannot. The queue and the host are outside every cycle. |
| a reason into the raise slot, a rejected promise into the report list | cannot. Both are roots, and leave by a release. |
| elements moved by `splice`, `pop`, `reverse`, a sort, or the growth of an array, a map or a queue | cannot. They stay with their holder, or go to a fresh result the caller holds. |

An async generator's waiting requests hang on its frame, so the frame's own
offer covers them.

### Cycles through foreign objects

Every native host nts binds counts references too: Objective-C and Core
Foundation (retain/release), GObject (`g_object_ref`/`unref`), COM and WinRT
(`AddRef`/`Release`). nts holds a host object through a wrapper that owns one
host reference. The collector cannot see references the host holds, so a
cycle through a host object, such as a closure capturing the object that holds
it, is invisible to it unless the host's side is made visible.

The mechanism exists: `NtsHolders` in `runtime/c/nts_runtime.h`. A family
makes each host object that holds nts closures a node of the trace, counted by
the host's own count, and severs a garbage node by making the host let go of
its closures.

| host | today | tested |
|---|---|---|
| GTK (GObject) | **collected.** The one family registered: a GObject's signal handlers are its held closures, its `ref_count` is read at checkpoints, and a garbage cycle is severed by disconnecting the handlers. | `tests/interop/gtk-cycles`: no cycle, a cycle through itself, the same inside a window that is then destroyed |
| Windows (WinRT, COM) | **leaks until the program unsubscribes.** An event handler that captures its source keeps both alive. The async bindings avoid it by handing the handler the object instead of capturing it. | `tests/interop/windows-winrt` pins the leak: one delegate alive without `remove_Closed`, none with it |
| Apple (Objective-C, CF) | **not collected.** Classes nts defines keep their state in an ivar released at `dealloc`, blocks capture nts closures, and no family is registered. AppKit's delegates and targets are weak by convention, which avoids the commonest cycles; a stored block or handler that captures its owner leaks. | no cycle test |

The two missing families differ in what the host lets nts count:
- **WinRT delegates** are COM objects nts implements, so their
  `AddRef`/`Release` are nts's own and the count is exact. That gives a family
  like GObject's, severed by dropping the delegate's closure.
- **Objective-C** retain counts are not observable in general (side tables,
  tagged pointers). The classes nts creates can count their own retains by
  implementing `retain` and `release`, at a cost to measure; blocks have no
  public count. Until a design settles blocks, their cycles need weak
  references or explicit invalidation.

### Our own JSON parser needs one change

`runtime/web-platform/src/json/parse.ts` starts every open container with
*shared* empty arrays it never pushes to, guarded by `isArray`. No analysis
that does not follow that flag can tell those pushes from pushes into a global.
The fix is in our own code: `null` instead of the shared arrays, which saves
the same allocation. nts and node run the same changed source, so the
comparison stays fair; the analysis's report names such stores by site, so a
user's code written the same way can be fixed the same way. It is not the whole
story: the parser also reuses frames across containers and shares key
templates between results, and the analysis must still tell those lifetimes
apart.

### Measuring the cycle collector

M6 keeps trial deletion and measures it first. The counters, per collection:
candidates and their age; nodes, edges and bytes visited; bytes reclaimed;
repeat visits to graphs that stay live; and time split between traversal,
destruction and freeing. A program's end-to-end latency is reported apart
from the collector's pauses. Four workloads cover what a candidate count
misrepresents: a large live cyclic graph under frequent decrements, a large
cycle that has just become unreachable, a dense graph, and a small cycle
holding a large acyclic payload.

Collecting incrementally needs a progress policy, and a protocol for the
program's mutations between slices. Stopping after a fixed amount of work
turns collection debt into retained memory. CPython 3.14.0 to 3.14.4 shipped an
incremental collector that shortened pauses and raised peak memory in
production, and 3.14.5 reverted it
([release](https://www.python.org/downloads/release/python-3145/)).

## Build order

Each stage is measured on CPU 4 under `with-lock`, paired, on C and LLVM, with
node and Bun in the same sitting.

| stage | work | rows it must move |
|---|---|---|
| 0 | the three defects above (*fixed*); the runtime contract as a record (ownership of every edge kind: region to region, region to heap, heap to region; helpers that may return an argument; weak observation; collector-safe resets); a memory census (sites by home and reason, counts by site, allocation volume, peak live bytes, bytes held until reset, allocator-reserved bytes); land the six Are We Fast Yet ports; new rows (`tree-teardown`, `sort-objects`, `release-acyclic`, `immutable-update`, `array-copying-methods`, `cyclic-churn`); startup time, executable size and peak RSS rows against node and Bun; a macOS cycle test like `gtk-cycles`, recording today's behaviour (it runs when a Mac is available again; there is none now) | none: instruments and fixes |
| 1 | release specialized by type; count-free sort; erased-value releases; one count per map key; anchors held only to the last borrow | `sort-objects` below node and Bun (the merge loop's counting is its cost); `release-acyclic` and `cyclic-churn` lose their generic-walker share; `map-entries-top-k` about −5% more; `awfy-towers` below Bun |
| 2 | the one memory analysis as formulated above, including the frame placement for objects and bounded strings | each placement difference has a proof or a named heap obligation |
| 3 | per-site regions; the arena API lands; the JSON parser's `null` placeholders | json-parse below 1.0x node and about 0.75x Bun; `release-acyclic` below node and Bun; `json-build-append` must not regress |
| 4 | borrowed region inputs | `record-word-counts` and `json-stringify-doc` a few percent |
| 5 | reuse for arrays and objects | `immutable-update`, `array-copying-methods` below node and Bun; stop if they don't move |
| 6 | page allocator: mimalloc v3 (v2 as control) and rpmalloc against today's, with today's object layout; then the 16-byte header, measured separately; in-place growth for large buffers | `json-build-append` below Bun; memory of every allocating row; reuse distance; executable size; RSS retained by long-running programs |
| 7 | weak references, on the contract fixed in stage 0; holder families for WinRT delegates and for the Objective-C classes nts defines (blocks: design open); Chromium's joint collection; an N-API family once record 0356's live references exist | test262's `WeakRef`, `WeakMap`, `WeakSet`, `FinalizationRegistry`; `windows-winrt` keeps no delegate without `remove_Closed`; the macOS cycle test collects |
| 8 | proving types acyclic from how they are built, only if a row needs it | cycle-candidate traffic |
| 9 | workers as isolated heaps, behind the web `Worker` API; `SharedArrayBuffer` and `Atomics` on C11 atomics | a message row against node's `worker_threads` |

Stages 1 and 2 run side by side; 3 needs 2; 4 needs 3; 5 and 6 are
independent; 7 needs the stage 0 contract.

**`release-acyclic` is held to stage 3, not stage 1.** Once release is
specialized by type, finding a dying object's fields costs almost nothing.
What remains is freeing each object on its own: loading its header and
descriptor, then returning it to its pool. No change to the release loop can
remove that per-object work; a tree that dies at once, kept in one region and
freed at once, can.

**The riskiest stage is 3, general per-site cohorts:** the most work for the
least certain payoff. Next is 5, because callbacks and observable sources
narrow what may be overwritten. Stage 3 succeeds when its rows move; when a
cohort would hold too much memory, the heap is a successful answer, not a
failure.

## Decisions

The user's, as written ([log](../records/notebooks/decisions-log.md#memory-management-10-27)). Earlier ones still
hold ([log](../records/notebooks/decisions-log.md#memory-and-vendored-code-10-22-10-23)): `NoGc` is for testing only,
and shipped native programs count references; region clones are fine where a
benchmark row pays for them, with a code-size check; acyclic types are proved,
never declared.

| # | decision | why |
|---|---|---|
| M1 | **Redirect R4(b)** into the one pre-counting analysis, keeping its types, report, budgets and fixtures, and change our JSON parser's shared placeholder arrays to `null` | Placement must be decided before counting, from one model of aliasing. It matches the user's 2026-10-23 rule that json-parse is fixed at the general cause, not by the JSON builtin. |
| M2 | **Workers are isolated heaps with non-atomic counts, permanently** | Node and browsers behave the same, so no program can tell. Sending without a copy, by a proved move or frozen sharing, is a later refinement. |
| M3 | **Weak references follow the specification exactly,** with finalization that can run earlier than in node | The alternative is a `WeakMap` that leaks whenever a value refers to its key. The specification allows the earlier timing. |
| M4 | **Vendor mimalloc for the native heap if it wins the rows,** otherwise our own page allocator | Tried first in stage 6. Koka, Lean and CPython ship it. |
| M5 | **No memory annotations in the language:** no user-visible arena, unique or acyclic markers | It extends decision 12. Go's explicit arenas stalled because they "do not compose well". |
| M6 | **The cycle collector stays trial deletion for now.** Its next step is measurement only (per-phase counters, pause and retained-memory distributions, batch-size and candidate-filter controls); an exact tracing backstop waits until stages 2 and 3 have moved the allocation side | Even removing all collector work would leave the cycle-heavy row well behind node, because allocation and the program's own work remain. An exact tracing backstop needs precise roots for C and LLVM frames and a heap registry, the largest architecture change on offer. |
| M7 | **A managed sort moves a permutation without counts when the target prefix still matches its snapshot; mutations use counted reconciliation.** `toSorted` permutes its private owner by cycles | Moving the same set of references creates no ownership. The snapshot keeps comparator arguments alive through mutations, collections and throws. See [arrays](objects.md#arrays) and the [decision log](../records/notebooks/decisions-log.md#adaptive-managed-sorting-11-19). |
| M8 | **Emission's cyclic layouts and buffered allocation descriptors are bounded by the pre-placement `Cycles` proof.** Native preparation checks the completed program with the emitters' descriptor query and refuses growth. On failure it replays the late rewrites to name the first pass that grows the bound. | A newly buffered allocation could let the collector reach a frame object after its owner returned. Cold outlining rematerializes terminal-only tags from their payload so its synthetic call preserves the erased-source bound. |
| M9 | **The product's entry contract governs the lifetime of an uncaught payload.** A terminal `nts_uncaught` never returns, never jumps past its caller and keeps no payload. Standalone executables are terminal. Libraries and Node addons are resuming because a host may hold a `NtsLanding`. | A resuming `nts_uncaught` hands the payload to the landing and unwinds the allocating frame. Placement and the cold-region verifier use the same product contract. |
| M10 | **The product's supply contract governs a dispatch slot's outcome.** A native product's slot is complete from the program's layout rows and interface defaults, wherever its receiver came from. A host-collected product's slots are open. An unfinished row set or a body without code stays unsealed everywhere. | No native host can make or extend a compiled class, so an outside receiver runs a compiled row. Separating receiver provenance from slot completeness lets an exported loop keep its objects in their frames. |
| M11 | **A widened allocation can keep its frame with an own-frame bound for every instance and a proof of one live instance per activation.** The proof walks holding slots by class representative and reaching a class counts as reaching each member. | Weak aliasing bounds the points-to solve. Joined lifetimes and negative reachability over the solved graph can still establish frame safety. [Decision log](../records/notebooks/decisions-log.md#a-weak-alias-class-can-contain-a-frame-allocation-12-28) |

Incoming null-slot facts are contracts of an entry, rather than a promise
shared by incompatible call shapes. The slot owner may give direct callers a
private entry for their proven incoming fields, and separate a loop's first
arrival from its backedge where that join loses the proof. Ownership is rebuilt
from the rewritten call graph before counting. Unknown and published arrivals
receive no additional promise.

Each original callee has at most four additional entries; each original caller
has at most one first-arrival copy. Copies are never candidates for another
versioning round. The sum of copied placed operations, block parameters and
terminators cannot exceed the original pre-count HIR. A version must remove an
additional old-slot release opportunity in its body or its redirected callers,
and its accounting names that gain. Planning uses a program-sized work budget;
exhaustion keeps ordinary entries. These are ceilings, not growth targets.

Slot effects consume the runtime's shared storage/callback contract. A
consuming string helper may retire only its consumed leaf string, never an
object or foreign handle and never through a callback; in-place byte reuse
requires unique ownership. Retiring a shared string decrements a non-cyclic
object without polling collection; its final free is leaf cleanup. A collection
left due inside a region waits for the next new cyclic candidate release,
checkpoint or explicit collection. Pending roots cannot grow without candidate
releases and offering moves, which poll; non-cyclic-only releases add no roots. Its consumption
remains part of the ownership contract. Native retains, releases and cleanup
keep their before/after invalidations. A field write may limit explicit-fact
invalidation to its static alias ceiling only while its writer is a confined
allocation; publication ends
that proof. Explicit facts are indexed by slot and alias component, so a write
visits affected facts rather than every unrelated allocation. Ordinary debug
verification has a fixed small fact bound; unit tests and an opt-in verifier
check the index exhaustively.

From the open-questions audit (10-28,
[log](../records/notebooks/decisions-log.md#memory-concurrency-and-interop-10-28)):

- **The bound on what a region or reuse may keep alive** (principle 7) is set
  from the memory census's numbers (M-1).
- **Where the cycle collector's candidate index goes in the 16-byte header**
  is decided in stage 6, by measurement (M-2).
- **M5 covers the language, not binding declarations:** what a binding
  generated from a platform's metadata states about ownership, which
  ResourceFlow checks, is not a memory annotation in the language (I-5). A
  binding from a plain C header states no ownership at all
  ([Calling C](../targets/calling-c.md#handles)).
- **Startup time, executable size and peak RSS are rows,** against node and
  Bun, built as stage 0 instruments (P-2,
  [log](../records/notebooks/decisions-log.md#performance-and-process-10-28)).
- **Analysis budgets scale with program size,** and every exhausted budget is
  reported by name, as principle 8 fails closed (P-7,
  [log](../records/notebooks/decisions-log.md#performance-and-process-10-28)).

From the calling-C audit (10-30,
[record 0361](../records/0361-calling-c-from-a-header.md#the-audit)):

- **A value lent to C is released no earlier than the end of its block,** the
  one exception to releasing at the last use: C may still hold its address
  when the program's last use has passed. That covers a struct object,
  `CArray`, `Ref`, typed array and its buffer, and the root of a nested
  reference or an `addrOf`. A parameter lives to the function's end and a
  temporary to the end of its statement; the frame slot of such a value is not
  shared before then, and one live across an `await` lives on the heap
  ([Calling C](../targets/calling-c.md#structs-and-unions)). The cost is
  memory held to the block's end, for lent values only.

## Evidence

The study behind this page, with its measurements, the comparison with 15
systems and about 70 sources, is [in the records](../records/notebooks/studies/memory.md).

## Rows

### memory

- `array-copying-methods`
- `awfy-towers`
- `cyclic-churn`
- `event-state`
- `immutable-update`
- `json-build-append`
- `json-stringify-doc`
- `map-entries-top-k`
- `module-loop-retained`
- `objects`
- `pipeline`
- `record-word-counts`
- `release-acyclic`
- `sort-objects`
- `sort-objects-runs`
- `sort-objects-shuffled`
- `string-sort-control`
- `tree-teardown`

### startup

- `startup-empty`
- `startup-hello`
- `startup-builtins`

### peak-rss

- `rss-clbg-binary-trees-10`
- `rss-clbg-binary-trees-12`
- `rss-clbg-binary-trees-14`
- `rss-clbg-fasta-8192`
- `rss-clbg-fasta-16384`
- `rss-clbg-fasta-32768`
- `rss-clbg-k-nucleotide-8192`
- `rss-clbg-k-nucleotide-16384`
- `rss-clbg-k-nucleotide-32768`

### executable-size

- `size-hello`
- `size-json`
- `size-flight-planner`
