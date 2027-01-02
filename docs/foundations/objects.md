# Objects, arrays and functions

How objects, classes, arrays, functions as values and dynamic values are
represented on native (C and LLVM), and what a field access, a method call and
an element read cost. For compiler and runtime work. What these mean in the
language (types as layouts, casts, `any` and `unknown`, interfaces by shape)
is [language/types.md](../language/types.md); closures and `this` are
[language/functions.md](../language/functions.md). `Map`, `Set` and objects
used as dictionaries are [hashing](hashing.md); strings are
[strings](strings.md); when storage is freed is [memory](memory.md).

## The header and the descriptor

Every managed object, array and string starts with one **header**
(`NtsHeader`, 24 bytes):

| field | holds |
|---|---|
| `descriptor` | the object's descriptor: its type at run time |
| `reserved` | the memory provider's word: the reference count under counting, unused otherwise |
| `flags` | per-object bits, such as a string's width, whether it has grown or been hashed, and an immutable array |
| `length` | for arrays and strings, the element count |

With the allocator's own bookkeeping, 40 bytes precede an object's first
field. A 16-byte header is planned, measured separately
([memory](memory.md)).

A **descriptor** (`NtsDescriptor`) is emitted by the compiler, one per layout,
read-only. It holds the object's kind and size; the byte offsets of its
reference fields, for counting and tracing; whether the type can be part of a
reference cycle, which the compiler proves per type and which keeps the cycle
collector away from types that cannot; the method table; the name; where its
tagged values and counted foreign objects are; an array's element kind; how
the object prints; and a function's `name`. An absent entry means *refuse*,
never a guess: a type nobody taught to print stops by name rather than
printing `[object Object]`.

## Conversion to a primitive

An operator or builtin asks for a primitive with a default, number, or string
hint. Number and default try `valueOf` first on ordinary objects. String tries
`toString` first. The first primitive result is used, including null,
undefined and Symbol. An object result lets the next method run. A thrown
value leaves the conversion immediately and follows the enclosing exception
handler. If neither method returns a primitive, the conversion throws
`TypeError`.

A typed receiver calls its declared method directly or uses the method's
existing override slot. An erased receiver reads the descriptor's conversion
entries. A String hint calls the existing printer directly when its result
is a string. Native descriptors carry an additional hook table only where
ordinary conversion needs one. A class can have a direct printer and a
`valueOf` entry for number and default hints. A class with a stored hook or
a `toString` that may return a different type selects the slow printer.
The JVM class makes the same choices. It returns an ordinary printer's
string directly. A value proved primitive keeps its original representation.

`new Number`, `new String` and `new Boolean` allocate ordinary objects with an
immutable, natively typed payload. A wrapper is truthy and has its own
identity. Its conversion methods read the payload, and the number and
boolean string methods format it.

## Classes

**One fixed layout per class,** and per object-literal shape and closure
class. `hir::layout` places the fields by the platform C ABI's rule for a
struct (each field at the next multiple of its alignment), so the C and LLVM
backends read one answer; the C backend checks every offset against clang with
a `_Static_assert`. Structurally identical layouts are merged; `nts layouts`
prints the result ([cli](../reference/cli.md#inspecting)).

- **Base first.** A subclass's layout begins with its base's fields, so a
  pointer to the subclass is a pointer to the base and an upcast costs
  nothing. Two layouts share a field's storage exactly when they agree up to
  and including it, which makes aliasing through a base pointer exact and
  cheap to reason about.
- **Fields have their proved width.** A field holds the join of every store
  the program makes into it, so a numeric field is an integer where every
  store proves one ([numbers](numbers.md#integers-proved-from-doubles)). A
  field code outside the program can write keeps its declared width.
- **A field access is one load or store at a fixed offset** wherever the
  object's class is known, or every class that can arrive holds the field at
  the same offset.
- **`x instanceof C`** compares the descriptor once per class in `C`'s
  hierarchy, which is closed: a compiled program gains no subclasses, so
  there is no chain to walk. Natively, an object known to be there is one load
  and one compare per class (`hir::class_tests`). It is known where the program
  made it or read through it on every path to the test, and where a missing one
  would be read through next, before anything else could be noticed. An erased
  value, or an object that may be null, is asked through `nts_is_class`, which
  answers `false` for a value with no class. A class nothing makes is not
  asked for: a test left with none is `false`, and its arm is not compiled
  (`hir::unmade_classes`). *Designed, not built:* a single class-id range test.
- **Own keys** (`Object.keys`, `values`, `entries`, `for...in`) are the
  layout's fields in the order the program's literals write them. A literal
  with a spread writes its source's keys, then its own new ones; that is the
  layout's order where only copies write those keys and no class, implemented
  interface or optional property has a say (`hir/lower/copied_orders.rs`). An
  optional property is listed where the object has it, which one bit of the object's
  header records; the bit is kept only for the properties some code asks about.
  Refused by name where one order cannot be every object's: literals that
  disagree, or a key other than the last that the program adds or deletes after
  construction (`hir/lower/own_keys.rs`). Refused, too, for a copy (`{ ...o }`)
  that has not the keys, in the order, that JavaScript's has: of an object with
  more keys than its type names, or written in another order
  (`hir/lower/copied_keys.rs`).
- **Object rest** (`const { taken, ...rest } = source`) makes a fresh record
  from the remaining own enumerable keys. It reads a known layout's slots and
  getters in own-key order, including symbol keys after strings. It tests the
  source's presence bit before copying an optional field. Where several
  layouts can reach the source, a descriptor test selects the field copy.
  Rest shares spread's rules for listing the result's keys.
- A direct loop over a bounded own-key list uses that same order and presence
  information. With a proved layout it passes constant keys and data-slot
  values into the body without building the result array or entry pairs.
  Values for `Object.entries` and `Object.values` are read before the body runs.
  A use that needs the array itself, or a walk whose shape or key mutations
  require a materialized snapshot, uses the array path. `Object.keys(o).length`
  counts the present keys directly.
- **An error's enumerable keys** are its classes' fields. `message`, `cause`,
  `errors` and `stack` are non-enumerable. Construction installs `message` for
  a non-undefined message argument and `cause` when the options supply one.
  Membership reads their presence from the error. `name` is inherited, and is a key
  where a class declares it, at the field's place, or where a constructor always
  assigns `this.name`, after that class's fields. Both are read from the program,
  so nothing is recorded in the object (`hir/lower/error_keys.rs`). Refused by
  name where another write of one of them may reach an error of the class.
- **A copy of an error** (`{ ...error }`) has those keys and no others, with what
  its literal writes. The checker gives its type the error's `message` and
  `name` as well, so the type is corrected before anything reads it: the copy
  has no such field, and a read of one is refused by name, being `undefined`
  where the type says a string (`hir/lower/error_copies.rs`).
- **An array's or a typed array's own keys** are its occupied indices as
  strings. `Object.keys`, `Object.entries` and `Object.values` visit them in
  ascending order, including elements holding `undefined`
  (`hir/lower/array_own_keys.rs`).
- **Presence** (`"k" in o`, `Object.hasOwn`, a key's place in the list above,
  and `{ k: 1, ...o }`, which keeps its own `k` where `o` has none) reads the
  same bit. Its position is a fact about the layout, so every type of one shape
  agrees on it, and an object whose own type requires `k` records it too where
  a type of the same shape may lack it (`hir/presence.rs`).
- Ordinary class layouts defer general prototypes as values, property
  descriptors and new properties added at run time
  ([language boundaries](../language/boundaries.md)). Builtin prototypes and
  their own descriptors use the [static intrinsic representation](#static-intrinsic-objects).
  `Object.freeze`, `seal` and `preventExtensions`, `Proxy` with `Reflect`, and
  `globalThis` are in scope and deferred, each to cost nothing where a program
  does not use it (L24–L26 in [open questions](../open-questions.md)).
- *Designed, not built:* nullable fields.

### Class evaluation

The compiler distinguishes a class declaration's layout and code from the
identity created when its syntax is evaluated. Module evaluation runs once.
A class at module scope has at most one evaluation when the path to its
syntax crosses no loop or re-enterable body. Within a callable body the same
proof requires an at-most-once invocation, including calls through aliases,
callbacks and recursion. An unknown invocation count requires the
per-evaluation representation.

A class proved to run at most once uses static storage for its fields, a
static descriptor, and the same direct entries and method objects as a
module-level class. It emits the same code and data as a class with no
per-evaluation representation.

Each other evaluation creates one class record at the class expression or
declaration, with typed static slots and the constructor, prototype and
private brand identities of that evaluation. It records the evaluated base
when there is one. Evaluations of one declaration share field offsets,
tracing metadata and method bodies. An object's descriptor provides the
record for its class and the records of its evaluated bases. Statically
resolved calls still use the shared body and supply the record required by
that body. Static initialization writes that evaluation's slots in source
order. Private access and `instanceof` use the relevant evaluation identity.

A method value is materialized on first use in the record of its declaring
evaluation, and subsequent reads return that callable. Calling it uses the
invocation's receiver. The record and anything it references participate in
ordinary object ownership and cycle tracing. Code, slots and links for these
operations are emitted only where a reachable class evaluation needs them.
Direct construction uses the shared body and descriptor when the compiler
proves that the evaluation's state and identities are unobservable.

### Static members and the class they are reached through

A static method runs with `this` being the class before the dot, so `B.m()`
runs the `m` that `A` declares with `B`. The class is known at almost every such
place, and there the compiler writes the answer into the program before it
lowers anything (`hir/lower/static_receivers.rs`). Nothing is looked up at run
time.

- **A copy per receiving class, only where the classes answer differently.** A
  static method or accessor is compiled again for a subclass when some use of
  its receiver (`this.x`, `this.n()`, `super.x`, `new this()`, `this` as a
  value) reaches something else through that subclass. One that never uses its
  receiver, or whose uses all reach the same members, keeps one body. The copy
  is an ordinary static member, so calls to it are direct.
- **An inherited static field is the base's storage** until something writes it
  through the subclass, which in JavaScript makes a property of the subclass's
  own. A field the program writes so has a slot for that subclass and one bit
  saying that it is defined; a read takes the subclass's slot or the base's by
  the bit. The same holds for a subclass's own field that code can read before
  its definition runs. Every other static field has one slot and no bit.
- **A class held in a value** (`T: typeof A`) is compared with the classes that
  can be there, where the member differs between them: `T === B ? B.m() :
  A.m()`, each arm bound as above. The value is evaluated once. The classes that
  can be there fit the type, and the program puts them somewhere declared
  another type than their own (`static_receivers/candidates.rs`); a parameter
  declared `T extends typeof A` is declared at `A`, whatever the call gives.
  Where they all reach one member, the access names it and nothing is compared.
  No name stands for a class evaluated more than once, so it is not compared
  with: it is what is left when the value is none of the others.
  The value is evaluated even so, and asked to be there with the check any
  member's receiver has, unless it is a name whose type has no absence. A store
  asks after its value, as the place of any store does. Behind a `?.` the value
  is compared with `null` first, and an absent one skips the whole chain.
  A union of classes (`typeof A | typeof C`) is compared the same way.
- **A private static** belongs to the class declaring it. Reaching it through a
  subclass is JavaScript's `TypeError`.
- **A class value holds no fields.** Its statics are the module's storage and
  functions. A written or computed string asks for a name from the class's
  body, or from the slot a write gives it. `in` also asks the known base classes
  and the function prototype. A written name with a settled answer folds at
  the site.

Refused by name: a copy of a body that declares a class or an object with
methods; a class held in a value where two classes it may be are evaluated more
than once and reach different members, or one runs a copy made for it, or where
the base of one is not known; such a class
asserted to be there inside an optional chain (`c!?.m()`, `o?.c!.m()`); a static
field of it as the target of a destructuring or a loop, where the member
differs; a member of a union of a class and an
object; a class where an interface declares a field that the program
reads; and `Object.hasOwn` of a class held in a value, unless no class declares
the name.

## Interfaces satisfied by shape

A class satisfies an interface by having its members; `implements` is optional.
Before it numbers dispatch slots, the compiler infers every class-to-interface
edge for the whole program (`infer_implements`). Each interface method gets a
slot, and every class that fits fills it. An edge for a class no value ever
brings to the interface fills a row nothing reads, and is harmless.

**Methods through an interface** are one indexed load from the descriptor's
method table and an indirect call, the same as a virtual call. Where a class's
method is specialized differently from the interface's signature (an `int32`
result where the interface says `number`), its row is an adapter. On native
the tables keep only the columns some call reads (`hir::native_dispatch`), and
descriptors with identical rows share one table.

**An object literal behind an interface** is laid out as the interface it is
written for: the type its whole expression goes to, past every conditional, `??`,
`||`, `&&`, comma, assertion and grouping (`literal_context`). The collector of
its methods and the allocation ask that one question, so a method is always
declared for the type the object is built as.

- One literal's method fills the interface's own row.
- Where the interface's table cannot say what its literals have (two write the
  method, one captures, one leaves an optional method out) and nothing but
  literals arrives, the method is a field holding a closure.
- Where a class arrives there too, or such a method reads `this`, each literal is
  laid out at its own type with its own row, as a class is
  (`hir::lower::member_layouts`).
- So is one literal beside a class that keeps a field of the interface at another
  place. The interface then has no object of its own, and nothing has to ask
  which layout an access through it finds.

`o.m?.()`, `o.m !== undefined` and `"m" in o` ask the object's class whether it
has the method. A class that declares it has it, and so does an object whose
literal writes it.

**Fields through an interface:**

- **Direct** where the object's class is known, or where every class that can
  arrive keeps the field where the interface's own layout does. A function
  taking an interface and called with a known class is copied for that class,
  so its accesses are direct (record 0294).
- **Otherwise a field family:** each class that keeps the field elsewhere gets
  a row in the slot (a getter, and a setter where the interface is writable);
  every other object takes the slot's default, the interface's positional read.
  A lookup is two null tests (`nts_family_row`), then a call. A layout that has
  no such member at all takes a named stop.
- **A small set is tested instead:** where at most two classes move the field,
  the access tests for each and calls its row directly, which the C compiler
  can inline (`hir::small_dispatch`). Past two, the table: one load at any size.

**An object kept in a table** (a `Map`, a `Set` or a record) is erased, and a
read gives it back at the table's entry type. An object whose fields that type
keeps elsewhere may be stored where nothing depends on the difference: finding
it, counting it, listing its keys and reading it back at its own type all go by
the object. The store is refused by name where no family carries the object and
the entry can reach a type some code reads a field of by position
(`hir::lower::table_reads`). An entry the analysis loses track of counts as
read.

The JVM writes the inferred `implements` into each class file and calls through
`invokeinterface`; field families on the JVM are declined by name (`NTS4001`)
until its stateful interfaces exist. Wasm, by design, dispatches through
typed references.
The design, its measurements and its alternatives (Go's itabs, Java's
itables) are in [the interfaces notebook](../records/notebooks/interfaces-by-shape.md).

**A union discriminant** uses a direct shared load where all of its layouts
agree on the field's location and representation. For a required discriminant
of string and number literals stored differently across layouts, the compiler
resolves the slot in each layout and shares the read among sites with that
layout set. The read selects the layout, loads the field at its stored type,
and returns the value in the union's tagged representation.

## A field named by a run-time key

`table[key]` on a fixed-layout object. A literal union, `keyof` an interface,
an enum, or `K extends keyof T` lists the possible names. A key typed `string`
uses the names of the receiver's actual layout.

- **The key becomes a position, and each position has its own ordinary access.**
  `OpKind::KeyIndex` answers where the key stands in the list of names, or -1.
  It reads no field. Each name's arm is the access `o.name` lowers to, so every
  analysis of fields, getters and setters sees plain reads and writes.
- **The search is chosen by the length of the list.** A key the program writes,
  or takes from an object's own keys, is the literal itself, so up to four names
  are compared by address first. Any other key is read once, as its first and
  last bytes and its length: they pick its slot in a constant table and are
  compared with what the slot holds, so the cost does not grow with the list.
  The JVM switches on the string's hash. A numeric enum's key is compared as a
  number.
- **Repeated closed-key arms can share one function.** The native optimizer can
  fold homogeneous arms to an indexed load or store. Arms of more than one form
  over more than eight names, repeated at two places or more, are one function
  those places call (`hir::keyed_arms`).
- **A write evaluates the object and the key once,** before the right side:
  `t[k] += 1` and `t[k] ??= v` read and write through one position.
- **A generic copy holds `T[K]` as what holds every field it may be:** unboxed
  where the fields agree, a tagged value where they do not. A container of a
  mixed `T[K]` is refused, because a caller that knows the key lays it out
  differently.
- **A key outside its type's list** arrives only through an assertion. Where the object
  has nothing under it the read is `undefined`, and where the use has no room
  for `undefined` it stops by name. Where the object has a value under it (a
  method, a private field, a field of a wider class, a member of
  `Object.prototype`), the read stops by name. What an object may have is decided
  by the types alone: a name counts as absent only where no type of the program
  with every member this one requires has it (`hir/lower/held_members.rs`). The
  flows the compiler records are not asked, because one it did not record would
  answer `undefined` for a value the object has. Nothing counts as absent where
  the object may be a copy (`{ ...source }`) or a typed `JSON.parse` result:
  those are laid out at the type they are held at, without the members it does
  not name, and the object does not say so. A write stops by name too: a fixed
  layout has no room for a new property.

An open string key uses the same layout dispatch and shared functions as the
membership queries below. A native read dispatches a program literal by its
static string slot and confirms its address. For other short one-byte keys,
the length and a distinguishing byte pick the candidates, then the units
confirm equality. The general lookup handles keys outside those paths.
The JVM can map cached string hashes to a dense jump table and checks the
selected name with `String.equals`.

The selected data slot keeps its own storage type.
A read joins the field values and `undefined` for a missing key, using the
ordinary tagged representation when the result includes a scalar and
`undefined` or the fields have different representations. Optional fields use
the recorded presence bit. A write checks the selected field's value contract
and stops by name when it cannot store the value or the property is absent.
A name whose value needs an accessor or a method also stops by name.

## Whether an object has a run-time key

`Object.hasOwn(o, k)`, `o.hasOwnProperty(k)`,
`Object.prototype.hasOwnProperty.call(o, k)`, `propertyIsEnumerable` in the same
spellings, and `k in o`. All of them are one question with one lowering
(`hir/lower/key_membership.rs`). A read of the standard
`Object.prototype.hasOwnProperty` as a value uses the builtin callable
representation. Calling that value asks the same question of its receiver.

- **What made the object answers, never the type it is held at.** The kinds of
  object the value may be are a closed set: the classes, whose fields are own
  and whose methods and accessors are inherited, and the literals, which own all
  they write. The object's descriptor says which kind it is, and each kind has
  its own list of names (`hir/lower/layout_keys.rs`).
- **The key becomes a position in that list,** by the same `OpKind::KeyIndex`
  that chooses a field. Names every object of the kind has are answered by the
  position; an optional one's position is its presence bit's, which is read.
- **The tests are a function's,** one for each question and set of objects, which
  every site that asks it calls (`hir/lower/key_answers.rs`): they grow with the
  program's types, not with those times its questions. The function runs none of
  the program's code and writes nothing. What needs no test is answered in place.
- **An array, a typed array or a string** is asked for an index where the key is
  a number's own text, and otherwise for `length` and, by `in`, for its
  prototype's members. A dictionary is asked its table. An index is refused
  where the elements may be `undefined` and a slot has no room for a hole.
- **An object of a generic is listed at the types its copies make,** a class's
  and a literal's alike, never at the one it is written as: each copy lays that
  one out as its own, so naming it in two copies would make their layouts one.
- **What the object does not record stops by name:** a getter that only some of
  the literals of one layout write, a property a copy left behind, a key past the
  room for presence bits.
- **A function's declaration determines its keys.** Authored functions own
  `length` and `name`, and ordinary and generator functions also own
  `prototype`. A class without statics or heritage has those same three
  own keys. A computed string searches the same names that a literal key
  tests at compile time. `in` also searches the inherited names. A function
  held by its signature stops by name when the answer depends on its kind.
- **A key the source writes** folds to a constant or a presence bit, as its type
  says. A kind of object the type is wrong about, such as a wider literal behind
  an interface, is tested for first, and only where the program has one.

## Calls

| call | how | cost |
|---|---|---|
| a function, or a method nothing overrides | direct | a call the C compiler can inline |
| a method some subclass overrides | through the descriptor's method table | two dependent loads and an indirect call |
| through a function value or an overridden method, where the whole program proves the receiver is one of at most two classes | a test per class, then a direct call each (`hir::class_sets`) | a compare and a predictable branch per class; the bodies can inline, and arguments can stay borrowed across the call |
| a function handed a closure | cloned per closure class it is handed, up to ten clones (`hir::monomorphize`) | inside the clone the call is direct |
| a generic function | one copy per instantiation | no erased fallback exists (L9) |
| a static method, through the class that declares it or a subclass | direct, to one body or to the subclass's copy ([static members](#static-members-and-the-class-they-are-reached-through)) | a call the C compiler can inline |
| a static method of a class held in a value | a comparison per class that answers differently, then a direct call each | a compare and a branch per class |

Where nothing is overridden and no interface slot is read, a class's
descriptor has no method table and its methods are plain functions. Where a
dispatch stays indirect, every implementation of the slot is entered through
one signature, so implementations that disagree about a parameter's
representation are refused rather than called at the wrong one
(`hir::dispatch`).

## Arrays

An array (`NtsArray`) is a header, a capacity, a pointer to its elements, and
padding that keeps its size a multiple of 16. The elements sit **inline**,
right after the header, until the array first grows; then they move to a block
of their own. The pointer is loop-invariant, so the C compiler hoists its load.
**Every element block starts on a 32-byte boundary,** one AVX2 register.

**Element kinds.** The descriptor says what a slot holds: a reference, a
16-byte tagged value, a float (4 or 8 bytes), a signed or unsigned integer, a
boolean, a counted foreign object, or an unboxed 128-bit bigint. `number[]` is
an array of doubles unless every array of that element type in the program is
proved to hold integers, when it is `int32_t` or `int64_t` (`hir::elements`).

**Sorting managed elements.** Comparator sorts keep a private owner of the
input references and sort a uint32 permutation. Comparators borrow from that
owner; scratch buffers contain indices, so partial merges never change the
collector's edges. Strict descending runs reverse, short runs extend by stable
binary insertion to a computed minimum of 16–32 elements (the whole input
below 32), and powersort orders the merges. Galloping skips winning spans in
partially ordered merges. All backends share this lowering and the same
write-back contract. Typed run, insertion, merge and galloping helpers share
identical comparator contracts; the caller keeps ownership of all buffers.
A raised callback result propagates across each helper call before any result
is used or a permutation is committed.

After comparisons finish, an unchanged target prefix accepts the permutation
without retaining or releasing elements. A changed prefix uses counted writes
from the snapshot, restoring slots removed by the comparator and preserving an
appended tail. A throw performs no write-back. `toSorted` owns its private copy
already and applies the permutation by cycles without another snapshot.

**Reads and writes:**

- **A bounds check unless it is proved away** (`hir::bounds`). Today a check
  is removed where the index's range lies below the array's least length, or
  where the same array's length guards the index:
  `for (i = 0; i < xs.length; i++)`, a relation rather than a range. Any call
  that can run code ends such a relation. A length read before the guard still
  bounds the index where nothing on the way from that read may have made an
  array shorter, by a whole-program summary of what each function and method
  can reach (`hir::stale_lengths`). An unproved check is one unsigned
  compare and a branch, inline.
- **Where checks go** (decided, not built). One analysis in `compiler/core`
  places every check, so every backend gets the same answer instead of
  depending on how much its own optimizer inlines:
  - **relations between values, with constant offsets** (`i + 1 < xs.length`,
    `j < i < n`). They are learned from the branches that dominate an access,
    from induction variables, and from allocations: `new Array(n)` has length
    `n`, and `xs.map(f)` has `xs`'s length. A function that no outside code
    can call also learns them from every one of its call sites. A length fact
    belongs to one array or buffer, by its identity.
  - **The analysis is bounded:** a sparse worklist of difference
    constraints, with a work budget charged for each edge it adds or relaxes
    and each join, and bounded offsets. It never closes over all pairs. A
    relation it cannot prove within the budget is unknown, and its check
    stays.
  - **Only an effect that can change a length ends a length fact:** `push`,
    `pop`, `shift`, `unshift`, `splice`, assigning `length`, a store that can
    grow, or a buffer resized or detached. It may happen directly, or inside a
    call whose whole-program summary says it may. Writing an element ends no
    length fact, and a call whose target is unknown ends them all.
  - **A loop whose checks the facts cannot remove is versioned:** one test
    before the loop proves every index in range and runs a copy without
    checks, and otherwise the checked loop runs. This is the integral regions'
    loop versioning, with bounds as its second client.
  - **Checks on one array merge:** `a[i]`, `a[i + 1]` and `a[i + 2]` become a
    test of `i >= 0` and one of `i + 2`.
  - **TypeScript's facts are used where they are sound:** the function a call
    resolves to, a `const` binding, the container's kind, literal indices. A
    tuple's length, `readonly` and `noUncheckedIndexedAccess` are claims,
    used only with a proof over every writer.
  - **Every removed check is re-checked by name** in the validation build.
- **A read out of range takes the absence arm** where its uses test the read
  for truthiness, nullishness or its run-time type. The range test runs after
  both operands. Its successful edge loads the slot at its own type, so
  the value is available for reuse on that edge. The bounds analysis can
  remove the range test with the same proof it uses for a trapping read.
  An untested read past the end stops by name. Producing NaN directly for
  a read whose only uses convert it to a number is decided.
- **A write at `length` appends** to an array of numbers or other uncounted
  elements, with growth behind a call; a write further out stops by name,
  since a hole has no representation in a dense array. An array of references
  or counted objects does not grow by index, because counting reads a slot's
  old value before it stores; it grows through `push`.
- **A hole in an array of numbers reads as 0** on C and LLVM, a recorded wrong
  answer (`tests/outcomes/a-hole-in-an-array-of-numbers-reads-as-zero`). A
  reserved NaN marking holes is proposed (X1 in
  [the JVM and Wasm](jvm-and-wasm.md)). Where assigning to `length` is proven
  to grow the allocation, its slots hold tagged values for the holes. Growing
  a packed array stops by name.
- **Holes in an array of references** are [their own section](#holes).
- **Tuples** of mixed element types are laid out as structs, and
  `Array.isArray` is true of them.

### Holes

`a.length = n` with `n` above the length leaves holes: slots the array does
not have, which read as `undefined`, which `forEach`, `some`, `every`,
`filter` and a seeded `reduce` skip, and which `slice` and `concat` keep. An
array of references (`string[]`, `C[]`, `(C | undefined)[]`) marks each with
one immortal sentinel, `NTS_ARRAY_HOLE`, distinct from a stored `undefined`
(the null pointer), and sets `NTS_ARRAY_HOLEY` in the array's header. An array
of erased values marks its own ([below](#holes-in-an-array-of-erased-values)).
A known growth of an ordinary number or boolean array may thus choose tagged
slots before it grows. A length store that would grow any remaining packed
kind stops by name.

**Packed and holey, by proof** (`hir::holes::holey`). An element type is
*holey* where a growth by `length` not proved to shrink (a constant 0 is
proved) reaches an array of it, and *packed* otherwise; keyed by the element
type, as [element kinds](#arrays) are. An array of references is seen under
more than one element type: a `Sub[]` passes where a `Base[]` is wanted with
no conversion between. So the element types every such edge relates are
joined first (`hir::holes::views`), and a growth makes its whole class holey:
a call's arguments and its callees' parameters (every implementation of a
virtual or closure slot), returns, block edges, field, global and element
stores and loads, conversions, a runtime helper's arrays, and each erased type
with each compatible unerased one. Positions are matched inside the two types:
an array's element, a payload, an object's fields by index. Two element types
join only where their arrays can be one object: the same type, or two
references, whose slots are one pointer whatever the type says. An array's
element width is its storage, so a `number[]` or an `unknown[]` that meets a
grown `string[]` (an erased object's fields matched by index, say) is another
array, never holey with it. A packed type
compiles as if holes did not exist. `nts stats` lists a program's holey element
types and what holding them cost.

| Where | Packed type | Holey type |
| --- | --- | --- |
| a read whose type admits `undefined` | the read | the sentinel reads as `undefined` |
| any other element read | the read | stops by name on the sentinel |
| `forEach`, `some`, `every`, `filter`, seeded `reduce` | every slot | the sentinel is skipped |
| `slice`, `concat` | the copy | the copy carries `NTS_ARRAY_HOLEY` |
| a spread, `Array.from`, a rest element, a rest parameter or argument a call spreads into | the copy, the argument | holes become `undefined` where the element type admits it; stops by name otherwise |
| `push`, `length`, stores, identity | as written | as written |
| any other operation | as written | stops by name where `NTS_ARRAY_HOLEY` is set |

A read whose type excludes `undefined` stops, rather than answering it,
because the lowering has already folded its uses on that type's word; it
gives `undefined` once a read may be undefined despite its type, the same
change that turns an out-of-range read into `undefined`. The JVM's arrays
refuse to grow by `length`, so every type is packed there.

Storing through a covariant array alias (a `Sub[]` seen as a `Base[]`) is
decided: an array's narrow storage will need a proof that every writer stores
the narrow type, as a `Map`'s and a `Set`'s contents do
([types](../language/types.md#decisions)).

#### Holes in an array of erased values

A slot of an `unknown[]` or a `(number | string)[]` is a tagged value, which has
room for `undefined`, so its hole needs no stop at a read: it is an `undefined`
whose payload is `NTS_ARRAY_HOLE` (on the JVM, the null slot nothing was stored
in). Everything that asks the tag reads it as `undefined`. An elision,
`new Array(n)`, growth by `length`, and an indexed store beyond the length
can all make holes. A store at the length appends, and a store further out
writes a hole to each intervening slot on the failed side of its existing
bounds check. A single store may leave at most 2,097,152 holes and must
stay within the JVM's maximum array length. A program that makes no holes
compiles as if they did not exist (`hir::holes::values`); in one that does:

| Where | What a hole does |
| --- | --- |
| an element read, `at`, `pop`, `shift`, `find`, `includes`, `join` | is `undefined`; the mark is dropped, so storing what was read stores an element |
| `i in xs`, `Object.hasOwn(xs, i)`, `indexOf`, `lastIndexOf` | is not there |
| `forEach`, `some`, `every`, `filter`, `reduce` | is skipped; a `reduce` with no seed starts from the first element there is, and throws where there is none |
| `map` | is skipped, and is a hole in the result ([below](#a-map-that-leaves-holes)) |
| `slice`, `concat`, `splice`, `reverse` | stays a hole |
| a spread, `Array.from`, a rest, `toReversed` | becomes `undefined` |
| `sort`, `toSorted` | stops by name |

### Arrays under two element types

TypeScript lets one array be a `number[]` and an `unknown[]`, and a write
through either name reaches the other, so nothing is copied. The array has one
kind of slot, chosen for the whole program (`hir::widened_arrays`): every value,
parameter, result, binding, field and element an array flows through is joined
into one class, and a class named both ways holds tagged values. A class with
one name for its slots compiles as if the other did not exist, so an ordinary
`number[]` is always an array of doubles.

In a class that holds values, a store through the narrow name tags what it
stores, and a read through it is a claim, as a `Map` walk's is
([types](../language/types.md#decisions)): `typeof`, a comparison with
`undefined` or `null`, a conversion to text and a use that takes any value read
the slot as it is; arithmetic reads `undefined` as `NaN`; every other use tests
the tag and stops by name. A module's `number` or `boolean` that stores a claim
is erased too, so what it stored reads back the same.

Refused at the place one name becomes the other: an array whose slots the
program does not choose; one sorted by a comparator through its narrow name;
one whose element a `??`, a `?.` or a default takes as never absent; and any
pair but numbers or booleans with tagged values, since a reference's slot does
not say which absence it holds.

**An array behind an `any`** has no type between the name it was built under and
the name it is read by: `const e: any = [2, 3]; sum(e as number[])`. The program
is followed instead (`hir::erased_arrays`): through every binding, parameter,
result and helper that carries an erased value, which arrays reach each read,
and which reads each array reaches. The two then agree in the first way of these
that holds (`hir::widened_arrays::claimed`):

| The arrays that reach a read | The read |
|---|---|
| every one has the slots it names, or no unchecked conversion of the program reaches the type it names | is free |
| an `any[]` kept in bindings, parameters and results, whose every reader names one kind and which only ever holds that kind | is free: the array is built as that kind, and its `any[]` name erases what it reads |
| an `any[]` made empty, whose readers cannot be told apart or name two kinds | is checked, and the first write gives the array its kind |
| only `any[]`s, read as numbers or booleans | takes each slot as a claim, as a narrow name of a tagged array does |
| anything else: a typed array beside a tagged one, an `any[]` in a field or another array, a host's, what an untyped `JSON.parse` made | is checked, and an array of other slots stops by name |

An empty array that nothing at its making gives a kind is made of none
(`nts_array_unset`): `items: any = []` in a field, or an entry of a dictionary
that keeps a `string[]` under one key and a `number[]` under another. Its
descriptor is one no fast path takes, so a typed array pays nothing for it. **What
is first written says what it holds.** An empty array is right under every name,
so a read passes it and leaves it as it was, and the check before a write replaces
the descriptor with that of the writer's kind (`widened_arrays::unset`):

| What a name of one does | Checks |
|---|---|
| reads a slot | once where the name is made, and again after anything that may have filled the array under another name since |
| writes, or may make a slot | before the first write, which gives the array the kind, and again after another name may have written |
| sets its length to zero, or shortens it as an `unknown[]` | none: what the array holds says what is released, and the name is asked at its next use. A longer `unknown[]` is asked for its slots as it grows |
| is copied by `concat`, whose result is made like it | takes an empty array of the name's kind in its place |
| is kept in a field, an element or a binding | none: it is asked when it is read back |

An array made of no kind is of none again once it is empty, so one scratch array
may hold names, be cleared, and then hold sizes. It carries that it was made so
(`NTS_ARRAY_KINDLESS`), and one made as a `string[]` stays one.

A function is handed, and answers, only a name asked since. A program that makes
no such array has none of these checks, and in one that does, neither has a name
no such array can reach. The JVM holds numbers and booleans in classes of their
own, which an array already made is not, so there a `number[]` or `boolean[]` name
of one stops by name where its bytecode needs the class.

An `any[]` is built as another kind only where no slot of it can be missing,
counting what is written through every name it has. A store past the end leaves
the slots before it missing, so an array is built as another kind only where
every indexed store is into a slot it has or the one after
(`widened_arrays::gaps`): what it was made with, an index the store before has
written, a count that only a store steps, or one a length or a guard proves. The
rest stay tagged, and answer a read that asks no slot. A null slot of a reference is
the absence its readers say it is, `undefined` in a `(string | undefined)[]` and
`null` in a `(string | null)[]`, and none in a `string[]`. Two readers of numbers
that share an array take all of theirs alike, so rebuilding one array never
stops the read of another. So do two that share one made of no kind: where one joins or
sorts it, both keep plain numbers in it.

The check asks the array's descriptor for its slot layout. References share
that layout. A reference array whose construction can reach a checked read
under a different reference family carries its family in the array header,
including when it is empty. The checked read uses that family where present
and can otherwise ask the first element there is. A row of a nested array is
checked as it is read. Two object types share a family. The three backends ask
one table (`counting::checked_slots`) what to check.

**A read that uses no slot is no claim about one**, and is not checked: a row of
a `string[][]` read as an `unknown[][]` for its `length`, its `join` or an
element, which ask the array's own descriptor, or one handed to a function that
needs no more. The reader is followed into the functions it is handed to
(`erased_arrays::Needs`), and an array that goes on under its false name is
checked at the next read that does use its slots. The JVM still asks such a
reader its class, which its bytecode names, and stops by name on another.

What a field, an entry, an element or a promise holds is not followed one by one:
an array that goes into any of them may come out of another. So a program with
both a `number[] | null` field and a `string[] | null` one would have every read
of either checked, though their types say which is where. A type is false only
where some conversion of the source gave it to an array nobody looked at, so
those are collected first (`lower::array_claims`), and only a read at an array
type one of them claims is asked about:

| A conversion | Claims |
|---|---|
| an `any` or `unknown` to a type: a store, a cast, an argument, a type guard | every array type inside it |
| `any[]` to `string[]`, or any array to one of other slots | the second |
| one container to another of it (`Map<string, any>`, `Box<T>`, `Row[]`, an object) | the same of what they hold, both ways, since either name can write |
| a method to the one it overrides, a function to a wider one | the same of its parameters, backwards |
| `number[]` to `(number \| string)[] \| null`, which keeps its own slots | the union's arrays |
| an object to a type without one of its members, and later to a type that names it again | the same of that member's two types |
| a value written in a form the walk does not know | every array type |

`Object.create(null)` is `any` to TypeScript and is built as the dictionary it is
written for, so it claims nothing. A program with none of these is the code it
would be without the question. A checked read asks the array's descriptor in
line, and calls the runtime only for what that does not settle.

A host chooses the slots of every array it makes or reads. That is an exported
function's parameters and result, an exported binding or class, and what a
function outside the program and its runtime takes or answers, together with
every array inside them: the rows of a `number[][]`, a field, what a promise
settles with, `number[] | undefined`, and what a method takes and answers. A
runtime helper moves what a container holds as references, so it chooses only
for an array it takes or answers itself.

#### A `map` that leaves holes

`map` answers an array as long as the one it walks, so an index with no element
is a hole in the result. The slots of a `number[]` or a `boolean[]` cannot say
that, so a result that may get one holds tagged values, as an array with two
names does. Every other result is dense, and its walk asks nothing. A result may
get a hole only where one of these is proved over the whole program
(`hir::widened_arrays::walks`):

- the callback takes elements off an array of the walked kind: an operation in
  the walk's own loop, or a direct call to a function that does;
- the walked array holds tagged values, and the program makes a hole in such an
  array: an elision, a `new Array(n)` read before it is filled, a growth by
  `length`, or another `map` that leaves one.

So `xs.map(f)` over a `number[]` stays an array of doubles unless `f` is seen to
shorten one. A call nothing can name (a stored closure, a virtual method) counts
as not shortening: the walk stays dense and pays nothing, and where that call
did shorten the array, the checked read past the end stops by name.

The same proof lets `forEach`, `some`, `every`, `filter` and `reduce` over
numbers skip what a callback removed. A `map` into references, or into an array
a host reads, stops by name at the missing element.

### Typed arrays

| type | representation |
|---|---|
| `ArrayBuffer` | a byte length and the bytes, in aligned storage |
| `Int8Array`, `Uint8Array`, `Uint8ClampedArray`, `Int16Array`, `Uint16Array`, `Int32Array`, `Uint32Array`, `Float32Array`, `Float64Array` | a view: a window onto a buffer, read and written at its element's width |
| `ArrayBufferView` | a view whose element type the declaration does not say: `byteLength`, `byteOffset` and `buffer` work, and it can be handed to native code; an indexed read is refused |
| `DataView` | a window with no element type: the width and endianness are chosen per access |

- **Views alias:** every view of one buffer reads the same bytes. `subarray`
  shares the buffer; `slice` copies into a new one. A view made without a
  length follows its buffer through a resize. A typed array outside its
  buffer's current bounds or over a detached buffer reports length and
  byte offset 0.
  A numeric index read that can observe absence shares the erased array read:
  an invalid index or an index past the current length yields `undefined`.
  Proved indices still load at the element's width. Callback methods walk
  the length they started with and visit later indices removed by the
  callback as `undefined`.
- **A class extending a typed array** (`class Bytes extends Uint8Array {}`)
  is a view with a class of its own. Its constructor runs, and its
  `super(...)` call makes the view, so `new Bytes(8)` answers `true` to both
  `instanceof Bytes` and `instanceof Uint8Array`.
  - Its descriptor is the view's in everything but its name and methods: the
    same struct, size and printer. A run-time test for a view reads the
    descriptor's kind, so a subclass is a view wherever one is asked for,
    native code included.
  - A method that makes a typed array from another makes one of the
    receiver's class, as JavaScript's species rule does. A class that
    declares a constructor has it called as JavaScript calls it: `subarray`
    passes `(buffer, byteOffset, length)` and `slice` passes `(length)`, and a
    `slice` result shorter than that length is a `TypeError`. A constructor
    whose declared parameters do not accept those arguments still receives
    them, as node passes them, since a false type claim behaves as node does
    ([types](../language/types.md#decisions)); until a parameter's
    representation comes from the values that arrive, such a call is refused
    by name. A `static [Symbol.species]` that names a known class makes that
    class; any other species is refused by name.
  - `Object.prototype.toString` names the element type
    (`[object Uint8Array]`), as JavaScript does; `constructor.name` names the
    class.
  - A subclass with fields of its own, or a constructor that writes elements
    through `this`, is refused by name. The constructor runs today; the class
    test and species are decided and not built yet.
- `Uint8ClampedArray` stores into the same byte layout as `Uint8Array`. A store
  clamps to 0–255 and rounds ties to even. An integer proved in range stores
  directly.
- `BigInt64Array` and `BigUint64Array` store eight bytes per element.
  Stores take the low 64 bits. Reads produce a signed or unsigned bigint
  according to the view kind. A copy between the two kinds moves bytes,
  including when their windows overlap.
- **Not provided:** `Float16Array`.
- Native code loads any width at any offset. A backend whose arrays are typed
  (Wasm GC) can store a view's elements at their own type where it is proved
  that nothing else sees the bytes (`hir::views`).

## Functions as values

**A closure is an object with one method.** Its captured state is its fields,
laid out base first with the function's signature type, which has no fields,
as the base: a closure pointer is a signature pointer. It therefore gets every
object mechanism as written: escape analysis keeps a closure that does not
outlive its call in the frame, with no allocation, and counting treats it as
any object.

- **Captures.** A variable nothing writes is copied into the closure. A
  variable something writes moves into a cell, and the closure holds the cell,
  which is JavaScript's capture by reference. A per-iteration `let` that a
  closure captures and the loop writes is refused by name, since one cell
  would give every closure the loop's last value.
- **Two entries per closure class:** its own `call`, at the signature's types,
  and a uniform entry whose parameters and result are tagged values and which
  takes the call's `this`. A call that knows only the signature uses the
  uniform entry; one where the class becomes known is turned into a direct
  call.
- **The call costs** what the [calls](#calls) table says: direct where the
  closure's class is known, a test per class for two, otherwise an indirect
  call through the shared slot.
- *Designed, not built:* class sets carried through fields and return values,
  splitting call sites, typed adapters.

A class method read as a value uses a receiverless callable with the
method's declaration identity. It takes the invocation's receiver through
the ordinary callable entry. A class with only direct method calls needs
no method-value objects or entries. Per-evaluation class identity will give
each evaluation its own method values.

A bare invocation supplies undefined. An erased value keeps that tag. A
typed object boundary checks that the receiver is present before it stores
or passes the value as an object. A method result requested as a typed
object checks presence at the call. A discarded result needs no check.

## Static intrinsic objects

A program has one object per observed builtin identity, including functions
and prototype objects. The [catalogue](builtins.md#read-only-builtin-objects)
gives its own properties and its prototype link. A prototype's lookup ancestry
and its internal slots are independent. `Number.prototype` carries the number
`+0`, `String.prototype` carries the empty string, and `Array.prototype` is an
empty array with its specified own `length`. `Map.prototype` and `Set.prototype`
lack the collection instance slots. A builtin method inherited by an instance
has the same identity as the corresponding property on its prototype.

On C an intrinsic is an aligned, static `const` object with an immortal
header and a read-only descriptor. LLVM gives it the same ABI and a constant
with a significant address. On the JVM a private static final field holds
the generated singleton with immutable state. Typed and erased references
carry the same identity. Equality uses the address on C and LLVM, and JVM
reference equality on the JVM. Metadata lookups can use the catalogue
directly when the object and key are proved.

An intrinsic function uses the existing callable object's uniform entry. It
receives the actual `this` and the evaluated arguments. A method read leaves
the receiver unbound, so a call through a stored value gets the receiver from
the invocation, `.call`, or `.apply`, and a bare call receives `undefined`.
The entry applies the intrinsic's receiver algorithm before the argument
conversions that follow it. Map and Set require their internal slots, while
Number accepts a number primitive or a receiver with the Number internal slot.
An invalid receiver raises a catchable JavaScript `TypeError`. `new` evaluates
the callee and arguments and uses the construction entry if present. With no
`[[Construct]]` it raises a catchable `TypeError`. A supported entry reuses the
provider's typed implementation after the checks required by that operation.

Static intrinsic objects can be captured, stored in containers, and referenced
weakly. Their headers never change. Counting, cycle collection and debugging
recognize their immortal lifetime before attempting a header write. Identity
hashing and weak-reference support keep any auxiliary state separate from
the object. A test using the reference-counted provider exercises collection,
closures, and strong and weak containers with an intrinsic value.

Object, metadata and entry demand comes from reachable HIR. An identity-only
use needs no property table or call adapter. A named lookup can demand a single
property, while enumeration demands the corresponding whole key set. Ordinary
layouts and direct call sites carry no new fields or slots for this feature.

## Dynamic values

A value whose type is decided at run time (`any`, `unknown`, a union of
unlike representations) is a 16-byte **tagged value** (`NtsValue`): a 32-bit
tag and an 8-byte payload holding a double, a boolean or a reference.

On C and LLVM, an internal call passes each tagged argument as two scalar
parameters in tag, payload order. This lets the target ABI assign registers
and stack slots to the two parts independently. Tagged storage and results
keep their aggregate form, as do calls across the native public ABI.

- **The tags are `typeof`'s answers:** `undefined`, `boolean`, `number`,
  `string`, `function`, `symbol`, `object`, `null`, `bigint` (in an owned box),
  and a block of eight for foreign objects (GObject, Objective-C, COM, a host's
  objects), which answer `"object"`. Reading the tag is `typeof`, and
  `typeof x === "object"` is one range test.
- **A union that a pointer can carry stays a pointer:** `T | null` and
  `T | undefined` are a pointer with one absent value. `null` and `undefined`
  together need the tagged form, since they are different values.
- **A member read on an erased value by a key known only at run time** is
  refused today. It is decided to go through a table of member names per type,
  found through the value's run-time descriptor, while typed code stays direct
  ([types](../language/types.md#decisions)). Dictionaries already answer a
  computed key through their table, including those produced by the untyped
  [JSON reader](json.md).

## Objects at an exported boundary

Record 0356 decides how an object crosses an exported boundary (a Node addon's
entry, a Wasm module's glue): copied in where the copy cannot be noticed, a
live reference to the caller's object otherwise, a cached wrapper for an
object nts made, borrowed bytes for a typed array, and never a silent copy.
Most of it is not built: an object parameter at an addon's export is refused
by name today ([Node addon](../targets/node-addon.md#what-crosses) lists what
crosses).

## Evidence

The measurements behind the dispatch choices are in records 0201, 0294, 0346
and 0348, and in the [calls](../records/notebooks/studies/primitives-calls.md)
and [objects](../records/notebooks/studies/primitives-objects.md) studies.

## Decisions

- **Class layout belongs to the declaration and class identity belongs to the
  evaluation.** A proof of at most one evaluation permits static storage.
  [Class evaluation](#class-evaluation).
- **Each observed builtin has one immutable object identity.** This includes
  builtin functions, prototype objects and constructor references. Its emitted
  metadata and call entries follow use. [Static intrinsic objects](#static-intrinsic-objects).
- **Collection contents are proved on the last uncounted HIR revision.**
  Reference-counted preparation versions ownership entries and slots and
  prunes their unreachable bodies first. One memory analysis supplies the
  writer union to native table layout selection and numeric accumulator
  planning before either rewrites HIR. Preparation lowers the optional
  erasures those rewrites introduce before inserting counts. The explicit
  placement census observes the earlier revision before legacy placement.
  [Decision log](../records/notebooks/decisions-log.md#collection-contents-at-the-provider-boundary-12-07).
- **Managed comparator sorts permute indices under a private owner**, with
  natural runs, stable binary insertion and powersort merges. Write-back moves
  unchanged ownership and reconciles mutations with counts
  ([log](../records/notebooks/decisions-log.md#adaptive-managed-sorting-11-19)).
- **`globalThis`, `Proxy` with `Reflect`, and object integrity** (`freeze`,
  `seal`, `preventExtensions` and their predicates) are in scope, deferred, and
  each costs nothing where a program does not use it
  ([log](../records/notebooks/decisions-log.md#language-and-hosts-10-27)).
- **Acyclic types are proved, never declared:** no marker, internal or
  user-visible, so the descriptor's cycle flag is the compiler's proof
  ([log](../records/notebooks/decisions-log.md#memory-and-vendored-code-10-22-10-23)).
- **Objects cross an exported boundary by proof,** copied where invisible and
  live otherwise (the user's decision, record
  [0356](../records/0356-objects-cross-an-exported-boundary-by-proof-copied-where-invisible-live-otherwise.md)).
- **A run-time key chooses between ordinary accesses.** No operation loads a
  field at a computed offset, so no analysis has a second kind of field access
  to know ([A field named by a run-time key](#a-field-named-by-a-run-time-key)).
- **A fixed-layout object answers own-key questions from its descriptor.**
  An observed JSON object whose text differs from that layout carries an
  ordered record in an extended layout. The record owns undeclared values
  and the ordinary slots hold declared values.
  [Run-time keys](#whether-an-object-has-a-run-time-key)
  [JSON readers](json.md#reading-jsonparse).
- **Nothing is fixed:** a representation that loses a benchmark row is replaced
  outright ([log](../records/notebooks/decisions-log.md#the-bar)).
- **The bounds rule:** every index is proved in range or checked, and a read
  out of range gives `undefined`, as JavaScript answers (X-5, with L4; 10-28,
  [log](../records/notebooks/decisions-log.md#debugging-security-and-versioning-10-28)).
  Tested reads take their absence arm. Untested reads still stop by name.
- **Bounds checks are placed by one relational analysis** in `compiler/core`,
  whose rule for what a call ends is a whole-program summary of the effects
  that can change a length, and loops it cannot clear are versioned
  ([Reads and writes](#arrays); 10-29,
  [log](../records/notebooks/decisions-log.md#compiler-10-29),
  [ideas and census](../records/notebooks/bounds-check-placement.md)).
- **Holes in an array of references are a sentinel, and holey by proof:** one
  immortal `NTS_ARRAY_HOLE` per slot kind, and an element type pays for holes
  only where a growth by `length` reaches it or an element type an array of
  it is seen as, as V8's packed and holey elements kinds ([Holes](#holes);
  [log](../records/notebooks/decisions-log.md#holes-in-an-array-of-references-12-21)).
- **An array of numbers or booleans that is also an array of any value holds
  tagged values, by class:** the storage is chosen after every alias is seen,
  so arrays with one element type pay nothing
  ([Arrays under two element types](#arrays-under-two-element-types)).
- **An array read out of an `any` is never believed to have the slots the read
  names:** the arrays that arrive are followed over the whole program, an
  `any[]` is built as its reader's kind where it can be, and what is left is
  checked and stops by name. The typed reader is never the one that widens where
  a typed array reaches it
  ([Arrays under two element types](#arrays-under-two-element-types);
  12-31,
  [log](../records/notebooks/decisions-log.md#arrays-read-out-of-an-any-12-31)).
- **A typed-array subclass is its own class** with the view's
  representation: its own descriptor, a view test that reads the descriptor's
  kind, the view made with its class, and species through the receiver's
  class, direct wherever the class is proved ([Typed arrays](#typed-arrays);
  11-01,
  [log](../records/notebooks/decisions-log.md#typed-array-subclasses-11-01)).

## Rows

### maps

- `jetstream-hash-map`
- `map-and-set`
- `map-entries-top-k`
- `map-literal-keys`
- `map-word-counts`
- `str-map-keys`
- `symbol-keyed-map`
- `symbol-keys`

### arrays

- `array-copying-methods`
- `array-from`
- `array-methods`
- `array-mutations`
- `array-of`
- `array-own-keys`
- `array-predicates`
- `arrays`
- `bytes`
- `elementwise`
- `growth-fixed`
- `growth-grown`
- `pipeline`
- `sort-objects`
- `sort-objects-runs`
- `sort-objects-shuffled`
- `string-sort-control`

### objects

- `dispatch`
- `face-fields`
- `generic-classes`
- `instanceof`
- `keyed-lookup`
- `open-keyed-lookup`
- `open-keyed-lookup-built`
- `objects`

### functions

- `closure-merge`
- `closures`
- `module-closures`
- `uniform-callback`
- `uniform-callback-arguments`
- `uniform-callback-default`

### dynamic-values

- `absences`
- `erasure-stored-typed`
- `erasure-stored-unknown`
- `erasure-typed`
- `erasure-unknown`
- `in-narrowing`
- `object-keys`
- `optional-chain`
- `printer-erased`
- `upcast`
- `user-iterable`
