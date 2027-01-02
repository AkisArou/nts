/* The Native TypeScript C runtime.
 *
 * Real C, compiled as its own translation unit, rather than text pasted into
 * every generated file. Three things follow from that, and each was a problem
 * before:
 *
 *   - A generated file includes this header and <math.h>, and nothing else. It
 *     no longer picks up <stdlib.h>, which declares `div` -- so a TypeScript
 *     `function div()` no longer collides with the C library.
 *   - An external function nobody calls is not a warning, so the compiler no
 *     longer has to work out which helpers a program reaches in order to emit
 *     only those.
 *   - It can be read, edited and reviewed as C.
 *
 * What stays here rather than in the .c file is the small, hot half: a bounds
 * test that costs one comparison must not cost a call. `static inline` in C is
 * exempt from -Wunused-function, so an unused one is free.
 */
#ifndef NTS_RUNTIME_H
#define NTS_RUNTIME_H

#include <assert.h>
#include <math.h>
#include <setjmp.h>
#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>
#include <string.h>

/* The Map hash column and the borrowed-key ABI use the same word. The HIR
 * runtime signature table reads this definition for its scalar type. */
#define NTS_MAP_HASH_TYPE uint32_t

/* Every managed object references an immutable descriptor, which
 * describes the shape rather than the contents -- so there is one per element
 * type, not one per object. */
/* Which shape the descriptor describes. A variable-length object reads `size`
 * as bytes per element and takes its count from the header; a fixed one reads
 * it as the whole object. Without the tag the same field would mean two things
 * and nothing would say which. */
/* The attribute macros, **defined before anything can use them.**
 *
 * They lived beside the prose that argues for them, four hundred lines down,
 * and a declaration written above that point does not fail at the definition --
 * it fails as `unknown type name 'NTS_ALLOCATES'` at the *use*, which reads
 * like a broken declaration rather than a macro out of order. That happened
 * twice in one day, once for each macro, and the second time it broke the
 * benchmark harness for another session mid-measurement.
 *
 * The arguments for each are still where they were; only the definitions moved.
 */
#if defined(__GNUC__) || defined(__clang__)
#define NTS_ALLOCATES __attribute__((malloc, returns_nonnull))
/* Allocates, and may fail. `returns_nonnull` is deliberately absent: it is a
 * promise to the optimiser, and a caller's null check is dead code the moment
 * the promise is made. A buffer whose bytes could not be had answers null and
 * the lowering turns that into the `RangeError` node raises, so the check must
 * survive being compiled. */
#define NTS_ALLOCATES_OR_NULL __attribute__((malloc))
/* `pure`: the call reads memory and writes none a caller can see, so an
 * optimizer may answer a second call from the first and move one across loads
 * of what it reads. A reader that memoizes into a runtime object's header --
 * a string's content facts and proved prefix (`nts_str_scan_facts`), its hash,
 * its terminator -- returns the same value either way and is still not pure: a
 * header read after its call could be folded with one before it. Such a
 * helper stays off this macro and declares its memory effect in
 * `hir/runtime.rs` (`MemoryEffect::StringFacts`). No `NTS_READS_ONLY` helper
 * may reach a store into an `Nts` object through a pointer, or a cast that
 * drops one's `const`: `compiler/codegen/c/tests/runtime_effects.rs` checks
 * that over the runtime's call graph.
 *
 * Some readers allocate scratch whose census effects are observable. */
#ifdef NTS_MEMORY_CENSUS
#define NTS_READS_ONLY
#else
#define NTS_READS_ONLY __attribute__((pure))
#endif
/* On every object struct the compiler emits, and unlike the three above it is
 * not an optimisation: it is what makes the program's own accesses defined.
 * An object is read through other structs' pointers -- a class through its
 * base's, through an interface's it implements, through a type whose fields
 * are its first -- and C's aliasing rule (C11 6.5p7) does not relate two struct
 * types that merely start alike. Under it clang and gcc assume a write through
 * `NtsObj_Base *` cannot change a field read through `NtsObj_Derived *`, and
 * forwarded the constructor's store past it
 * (`outcomes/a-subclass-on-the-stack-written-through-its-base`). `may_alias`
 * takes an object's fields out of type-based alias analysis; a compiler without
 * the attribute does no such analysis to take them out of. */
#define NTS_OBJECT_STRUCT __attribute__((may_alias))
/* On each release specialized by type the compiler emits: one per eligible
 * layout, whether or not a site of this program reaches it. Not an
 * optimisation either; it keeps `-Wunused-function` quiet about a definition
 * that is complete and correct but unused, which C reports even for `static
 * inline` in the file that defines it. */
#define NTS_MAYBE_UNUSED __attribute__((unused))
#else
#define NTS_ALLOCATES
#define NTS_ALLOCATES_OR_NULL
#define NTS_READS_ONLY
#define NTS_OBJECT_STRUCT
#define NTS_MAYBE_UNUSED
#endif

/* # The runtime's symbols are its product's own
 *
 * Every product carries its own copy of this runtime, so nothing it declares or
 * defines may be found, or be replaced, by name from outside that product.
 * `NTS_RUNTIME_SYMBOLS_BEGIN` and `_END` bracket this header's declarations and
 * everything each runtime source defines after its system includes; inside,
 * every declaration and definition is hidden. On ELF and Mach-O that is
 * `#pragma GCC visibility push(hidden)`; elsewhere they expand to nothing,
 * since a COFF DLL exports only what its definition file names, and a symbol
 * there is imported by module rather than by name.
 *
 * At default visibility an `nts build` addon published the whole runtime,
 * about 500 symbols, in its dynamic table. With two addons loaded `RTLD_GLOBAL`
 * in one node, 57 of the second one's references bound to the first one's
 * runtime: `nts_alloc`, `nts_release`, `nts_promise_subscribe` and
 * `nts_desc_string1` among them. So one addon allocated, released and queued
 * reactions through another's runtime, while its own inlined paths used its
 * own (#977). A static archive's runtime entered the dynamic table of any
 * shared object that linked it in the same way.
 *
 * **Declared once, and no flag does it.** `-fvisibility=hidden` would have to
 * be remembered by every builder. A hidden declaration is enough: the linker
 * gives a symbol the strictest visibility among the declarations it merges, so
 * the LLVM backend's default-visibility `declare`s and a binding's own
 * prototypes resolve inside the product as well. Hidden symbols still resolve
 * in a static link, so a host linking a static archive keeps calling the
 * embedding API (`nts_checkpoint`, `nts_release`, ...).
 *
 * **Nothing in the runtime is exported.** A host reaches a product through its
 * published names (`program.c`, outside the region) or, for an addon, the
 * Node-API entry points `node_api.h` declares with explicit default
 * visibility. A shared library's embedding API would collide in exactly the way
 * described above if it were exported by these names (#978).
 *
 * **No header declaring an external symbol may be included inside a region.**
 * Its declarations would be hidden too, and a hidden reference to a libc
 * function is a link error on ELF (`undefined hidden symbol`), never a silent
 * misbinding. That is why each runtime source takes its system headers before
 * it opens the region. An include guard does not make a header safe here:
 * <assert.h> has none and declares again each time (nts_runtime.c's zmij). */
#if (defined(__ELF__) || defined(__APPLE__)) &&                                \
    (defined(__GNUC__) || defined(__clang__))
#define NTS_RUNTIME_SYMBOLS_BEGIN _Pragma("GCC visibility push(hidden)")
#define NTS_RUNTIME_SYMBOLS_END _Pragma("GCC visibility pop")
#else
#define NTS_RUNTIME_SYMBOLS_BEGIN
#define NTS_RUNTIME_SYMBOLS_END
#endif

NTS_RUNTIME_SYMBOLS_BEGIN

/* Inside the region: `nts_string_view` is the runtime's too. The header stays
 * standalone for C that never includes this one, and takes only <stdint.h>,
 * which is already here. */
#include "nts_string_view.h"

/* # A new helper below owes a row to four tables, in four crates
 *
 * Declaring a function here is not the whole of adding one. Four places encode
 * a fact about this header, each checked by a test that lives beside *it*
 * rather than beside this file -- so a helper that forgets one reds a lane that
 * never calls it, in a crate its author was not editing. Three of the four did
 * exactly that on 2026-09-23, one per commit, to two different sessions.
 *
 *   1. `compiler/codegen/llvm/src/signatures.rs` -- a row, in **sorted**
 *      position. The table is binary-searched and a test in that crate asserts
 *      the order.
 *
 *   2. `compiler/codegen/c/src/emit/calls.rs`, `ERASES_CLASS` -- a row
 *      `(name, n)` for **each parameter that takes an `NtsHeader *`**, sorted.
 *      A test reads this header's text and compares, so it will tell you which
 *      parameters qualify rather than leaving you to judge.
 *
 *   3. `runtime::READS_ONLY` -- must agree with `NTS_READS_ONLY` here, checked
 *      by `compiler/core/tests/runtime_signatures.rs`. Marking a helper `pure`
 *      is a promise to the optimiser and not a description: a function taking
 *      no arguments and reading a slot another call writes must **not** carry
 *      it, or a second call may be answered from the first. `nts_raising` is
 *      the worked example, and the `returns_nonnull` note on
 *      `NTS_ALLOCATES_OR_NULL` above is the same hazard one attribute over.
 *      Nor may a helper that writes any object's header, a memo included:
 *      `compiler/codegen/c/tests/runtime_effects.rs` holds every
 *      `READS_ONLY` helper to writing no runtime object.
 *
 *   Raising effects are a separate contract in the shared
 *   `compiler/core/src/hir/runtime.rs` helper catalog: every helper declares
 *   `NoRaise`, `MayRaise`, or `Diverges`. Core checks coverage and the C call
 *   graph: a no-raise helper cannot reach the `nts_raise` producer. Host
 *   refusals and assertions diverge; they are not catchable language throws.
 *   Scalar ABI normalization and raising are independent columns.
 *
 *   4. `compiler/codegen/jvm/src/ops.rs`, `external` -- a mapping, **or** a
 *      raised `REFUSED_FLOOR` in
 *      `compiler/codegen/jvm/tests/runtime_agrees_with_hir.rs` when the JVM
 *      lane deliberately renders no such call. That floor ratchets on purpose;
 *      its own comment argues that it is the instrument that should speak in
 *      its crate rather than in somebody's gate step.
 *
 * Written here because this is where the writer is. The tests are the readers
 * and each of them already says what it wants; what none of them could say is
 * how many others there are. */

/* The array and string storage bound: 2^31 - 2.
 *
 * `2^31` rather than `2^32` so that a length is an `int32` and the loop counter
 * comparing against it is one too -- an `i64` induction variable is a shape
 * neither optimiser treats as a counted loop, measured at 13.1x on
 * `benches/cases/elementwise`. Minus *two* because a counter under
 * `i <= xs.length` reaches the length and then increments, so `length + 1` has
 * to be representable.
 *
 * `nts_array_allocate` and `nts_str_raw` both refuse past it with a message and
 * an abort, which is what makes `hir::facts::MAX_LENGTH` a consequence rather
 * than a claim. The two constants are one fact and a test compares them. */
#define NTS_MAX_LENGTH 2147483646.0

#define NTS_KIND_ARRAY 0u
#define NTS_KIND_STRING 1u
#define NTS_KIND_OBJECT 2u
#define NTS_KIND_MAP 3u
#define NTS_KIND_SYMBOL 4u
/* An `ArrayBuffer`. Its own kind rather than an object's, because it owns a
 * block that is not part of its struct and `nts_free_storage` recognises what
 * to give back by kind -- the same reason an array and a map have one. */
#define NTS_KIND_BUFFER 5u
/* A tuple: `[number, string]`, which is laid out as a struct because its
 * elements have different types, and which the LANGUAGE calls an Array.
 *
 * It exists so that `Array.isArray` can answer for a tuple that reached an
 * `unknown`. Every other kind here marks storage the runtime has to manage;
 * this one marks nothing, and behaves exactly as `NTS_KIND_OBJECT` does at all
 * three sites that switch on a kind -- each tests for MAP, BUFFER or ARRAY and
 * falls through to the object path otherwise.
 *
 * A homogeneous tuple is not this: `[number, number]` is laid out as an array
 * and carries `NTS_KIND_ARRAY`, which already answers `true`. */
#define NTS_KIND_TUPLE 6u
/* A boxed record: a C struct the program holds by reference -- GLib's
 * `GtkTextIter`, `GdkRGBA` -- in an `NtsBoxed`, whose own function gives the
 * struct back when the box dies. Its own kind because `nts_free_storage`
 * recognises by kind what hangs off an object, as it does a buffer's bytes;
 * every other site that reads a kind tests for MAP, BUFFER, ARRAY or TUPLE and
 * treats this as the object it is. */
#define NTS_KIND_BOXED 7u
/* Immutable primitive storage. It is managed, but compared by integer value,
 * never by the allocation's identity. */
#define NTS_KIND_BIGINT 8u
/* A typed array's view, `NtsView`, whose descriptor is an `NtsViewDescriptor`:
 * the runtime's own for a builtin typed array, or the program's for a class
 * extending one (`class Bytes extends Uint8Array`), which is the same view
 * with a class of its own. "Is this a view" reads this kind, so a subclass is
 * a view wherever one is asked for. Like a tuple it marks no storage of its
 * own -- the view's struct is its whole block, and the buffer is a reference
 * field -- and every site that frees by kind treats it as an object. */
#define NTS_KIND_VIEW 9u

/* How a foreign object system counts its objects: its retain and its release,
 * each safe on NULL. One per family the program uses, emitted by the compiler
 * beside the declarations of the pair (`objc_retain`/`objc_release`, the
 * guarded `g_object_ref_sink`/`g_object_unref`), and pointed at by every slot
 * that holds one of its objects -- a field, or an array's elements. Nothing is
 * registered: a program with no generated `main` (a library, a test's own
 * caller) carries its families in its descriptors like everything else.
 * Counting hooks do not raise language values or run language methods. Foreign
 * finalizers may release lent callbacks; their bridges cannot propagate a
 * language exception through this C counting ABI. */
typedef struct NtsFamilyOps {
  void *(*retain)(void *object);
  void (*release)(void *object);
} NtsFamilyOps;

/* A field holding an object of a foreign object system the program counts --
 * an Objective-C object -- and how that system counts it (`ops`), which
 * `nts_free` releases through when the object dies.
 *
 * `family` says which system, where the runtime asks more of the object than
 * giving it up: `NTS_FAMILY_GOBJECT`, whose objects hold the closures lent to
 * their signals (see `NtsHolders`). `NTS_FAMILY_NONE` for every other. Before
 * `release`, so a slot is sixteen bytes rather than twenty-four; every table
 * is emitted by the compiler, and none is written by hand. */
#define NTS_FAMILY_NONE 0u
#define NTS_FAMILY_GOBJECT 1u
#define NTS_FAMILIES 2u

typedef struct NtsForeignSlot {
  uint32_t offset;
  uint32_t family;
  const NtsFamilyOps *ops;
} NtsForeignSlot;

/* Fixed indirect entry roles. Generated definitions and runtime readers use
 * these exact types: pointee constness is part of C function compatibility.
 * Printers may invoke JavaScript hooks that mutate their receiver. */
struct NtsHeader;
typedef struct NtsHeader *(*NtsPrinterEntry)(struct NtsHeader *object);
typedef void (*NtsManagedCallbackEntry)(struct NtsHeader *object);
typedef void (*NtsTaskEntry)(void *state);

struct NtsValue;
typedef void (*NtsPrimitiveEntry)(struct NtsHeader *, struct NtsValue *);
typedef struct NtsPrimitiveMethods {
  NtsPrimitiveEntry value_of;
  NtsPrimitiveEntry to_string;
  NtsPrinterEntry printer;
  bool default_string;
} NtsPrimitiveMethods;

#define NTS_DESC_PRIMITIVE 1u

typedef struct NtsDescriptor {
  uint32_t kind;
  uint32_t size;
  /* The reference map. For an object, how many fields hold
   * references and where they are: `offsets` has `references` byte offsets
   * into the object, generated with `offsetof` so that the compiler that laid
   * the struct out is the one that says where its fields are.
   *
   * Byte offsets rather than a bitmap over field indices, because the runtime
   * cannot turn an index into an address: it does not know the field types.
   * A table also has no width limit, so an object with more than thirty-two
   * fields needs nothing special.
   *
   * For an array, `references` is 1 when the elements are references and 0
   * otherwise, and `offsets` is null -- element addresses are `i * size` and
   * there is no table worth writing down. A string has neither. */
  uint32_t references;
  /* Whether an object of this type could be part of a reference cycle -- that
   * is, whether the type can lead back to itself through reference fields.
   *
   * The compiler decides it, once per type, and it is what keeps the cycle
   * collector away from programs that have no cycles to collect. Without it a
   * candidate would be buffered on every release that does not reach zero,
   * which is most of them, and every allocating program would pay for a
   * hazard it does not have.
   *
   * Conservative in the safe direction: an array of references is cyclic
   * because one descriptor serves them all and says nothing about what the
   * elements point at, and a field whose type the compiler cannot see is
   * cyclic because unknown has to mean yes. */
  uint32_t cyclic;
  const uint32_t *offsets;
  /* A descriptor describes the shape rather than the contents,
   * and a class's method table is part of its shape.
   *
   * Null for every class in a hierarchy where nothing is overridden, which is
   * most of them: a method no subclass replaces is a static call and needs no
   * table. Where there is one, a call is a load of this pointer and an
   * indirect call through it -- which is what dispatch costs when the compiler
   * has the whole hierarchy and can say which calls need it. */
  void *const *methods;
  const char *name;
  /* Slots holding an `NtsValue`, which is a reference only when its tag says
   * so. `erased` is how many and `erased_offsets` is where, in the same byte
   * offsets and for the same reason as `offsets` above.
   *
   * A separate table rather than a flag on the entries in `offsets`, because
   * the two are read differently: a reference slot is dereferenced, an erased
   * slot is inspected first. Merging them would put a branch in the loop that
   * walks the common case.
   *
   * For an array, `erased` is 1 when the elements are `NtsValue`s and 0
   * otherwise, matching how `references` works for one.
   *
   * Generated descriptors state every field. Handwritten C descriptors use
   * designated initializers: omitted fields are zero even under
   * `-Wmissing-field-initializers -Werror`, so adding a descriptor field does
   * not change an existing literal's meaning. */
  uint32_t erased;
  const uint32_t *erased_offsets;
  /* What an array's elements *are*, which `size` and `references` between them
   * cannot say.
   *
   * `size` is the width and `references` says whether the slots hold pointers,
   * which is enough to find an element and not enough to read one: **eight
   * bytes is a `double` or an `int64_t`**, and 64 bits is exactly what element
   * narrowing picks for an array that leaves the `i32` range and stays inside
   * the safe integers. Reading one as the other is a different number, not a
   * rounding error -- and the ambiguous width is the *default* one, so the
   * failure would first appear on an array past 2^31 and never on an example.
   *
   * `NTS_ARRAY_UNKNOWN` is zero and means **refuse**, never guess. A descriptor
   * that has not been taught its element kind -- a hand-written one in
   * `runtime/node`, built without `-Wextra`, whose literal simply ends early --
   * must produce the honest refusal rather than a plausible value. Meaningful
   * only where `kind` is `NTS_KIND_ARRAY`; every other descriptor says
   * `NTS_ARRAY_UNKNOWN` because the question does not apply to it. */
  uint32_t element;
  /* Fields holding a counted foreign object: `foreign` of them, at
   * `foreign_slots`. Given up when the object is freed, whether its count
   * reached zero or the cycle collector found it garbage (`nts_free` is where
   * both end).
   *
   * Not traced as a reference: a foreign object is not a managed one, and the
   * collector cannot see through it. Except to a holder: a family that
   * registers `NtsHolders` makes the object a node of the collector's trace
   * while it holds a closure the program lent it, which is how a cycle through
   * a GObject's signal handler is found. Handwritten descriptors name the
   * fields they set and zero-fill the rest. */
  uint32_t foreign;
  const NtsForeignSlot *foreign_slots;
  /* How an object of this type prints: `String(o)`, `${o}`, and `o` joined
   * into an array's text. JavaScript asks the prototype chain for `toString`,
   * and the answer is a fact about the type, so it lives here: a class's own
   * `toString`, the error rule for an `Error`, `"[object Object]"` for an
   * object whose chain adds nothing, the joined elements for an array,
   * `"[object Map]"` and its kin for the runtime's own objects.
   *
   * **Null means refuse, never guess** -- the rule `element` keeps. A type no
   * one taught to print (a tuple, a `Date`, a hand-written descriptor in
   * `runtime/node`, which zero-fills what follows `element`) stops by name
   * rather than answering a plausible `"[object Object]"`. Read only for a
   * value tagged `OBJECT` or `FUNCTION`; a string, a symbol and a bigint print
   * from their tags. */
  /* An owned `NtsString *`, which is an `NtsHeader *` declared below, on
   * success. A raising printer records its original erased throw and returns
   * NULL. Forwarders preserve that pending state and never consume NULL;
   * the compiled language conversion boundary takes and throws it. */
  union {
    NtsPrinterEntry to_string;
  };
  /* What a function of this type is called: `f.name` where the type does not
   * settle it, and the name in a function's text. A string the compiler
   * writes beside the descriptor for every closure class and every class used
   * as a value (`Program::function_names`), since JavaScript names a function
   * where it is written and a closure class is one per declaration.
   *
   * `&nts_bound_function_name` marks a bound function whose target is known
   * only at run time: its name is `"bound "` and its target's, and the target
   * is its first reference (`lower_bind` stores it in field 0).
   *
   * **Null refuses by name, as `to_string` does**: every function the compiler
   * makes has one -- `""` for an anonymous one -- so a null is a method whose
   * key is computed at run time, or a type that is not a function at all. */
  const struct NtsHeader *function_name;
  /* Give up only the managed edges of this fixed layout, once its count has
   * reached zero. Emitted by C and LLVM from the same field plan; the
   * runtime's own arrays of references (`nts_desc_ref`,
   * `nts_desc_ref_acyclic`) share one pointer-slot callback. Erased
   * fields release managed tags only; foreign slots stay on the runtime's
   * clear-before-release protocol. NULL selects the generic contents walk.
   *
   * This never frees the receiver or recurses through destruction: child
   * releases join the runtime's iterative dying list. The cycle collector
   * must not call it, because trial deletion already accounted for its edges.
   * Appended after the legacy fields for handwritten source compatibility.
   * Release and trace hooks do not raise or invoke language methods. */
  void (*release_fields)(struct NtsHeader *object);
  /* Enumerate the same owned managed fields during cycle collection, without
   * clearing slots or releasing children. The runtime supplies the action for
   * each edge; duplicate edges are visited separately. Erased fields select
   * managed tags only. Holder edges remain the runtime's to enumerate first.
   * NULL keeps the generic walk. Ordinary destruction never calls this. */
  void (*trace_fields)(struct NtsHeader *object,
                       void (*visit)(struct NtsHeader *child));
  /* The byte offset of the fixed `message: string` field, or zero when no
   * such field exists. An object header precedes every field, so zero cannot
   * name a field. Published from the same Layout authority on every native
   * backend; uncaught throws and unhandled rejections read this one projection.
   * It never invokes a getter or converts a non-string property. */
  uint32_t message_offset;
  /* NTS_DESC_PRIMITIVE marks a descriptor followed by an ordinary hook
   * table. The direct string printer keeps its usual slot. */
  uint32_t flags;
  /* How this layout's foreign contents are given up -- the handles in its
   * erased slots, its foreign fields, a foreign array's elements -- each slot
   * cleared before its release runs, so a release that reaches back into this
   * runtime finds nothing to give up twice. Called when the object is freed,
   * whether its count reached zero or the cycle collector found it garbage,
   * and when a buffered candidate is emptied to a shell.
   *
   * **NULL means the layout holds nothing foreign**, and it is the whole of
   * the question: every block freed asks this one field, and a layout that
   * can hold no handle pays one load and one branch for it. A layout with
   * erased slots, foreign slots or foreign elements names
   * `nts_release_foreign`, the walk over those tables; one that knows its
   * only such slot names a function for it (a promise's value). Every
   * generated descriptor says which. A build with `NTS_POISON` stops by name
   * at a descriptor that holds foreign contents and names nothing. */
  void (*release_foreign)(struct NtsHeader *object);
} NtsDescriptor;

typedef struct NtsPrimitiveDescriptor {
  NtsDescriptor base;
  NtsPrimitiveMethods methods;
} NtsPrimitiveDescriptor;

/* A generated, callback-free test for a closed self edge or pair. On a
 * match it clears the one or two owned edges and returns the other object
 * (the receiver itself for a self edge). On failure it changes nothing. */
typedef struct NtsHeader *(*NtsClosedPairProbe)(struct NtsHeader *);
#define NTS_CYCLIC_CLOSED_PAIR 2u
typedef struct {
  NtsDescriptor base;
  NtsClosedPairProbe probe;
} NtsClosedPairDescriptor;
typedef struct {
  NtsPrimitiveDescriptor primitive;
  NtsClosedPairProbe probe;
} NtsPrimitiveClosedPairDescriptor;

/* What an array's slots hold.
 *
 * The numeric kinds take their *width* from the descriptor's `size` rather than
 * from the kind, so this list stays as short as the questions it answers: a
 * kind says how to interpret the bits, `size` says how many. `NTS_ARRAY_FLOAT`
 * is IEEE binary32 at four bytes and binary64 at eight; `NTS_ARRAY_INT` and
 * `NTS_ARRAY_UINT` are two's complement at whatever width `size` gives.
 *
 * The list is deliberately complete over what `c_type` can spell for an
 * element, including the spellings element narrowing does not currently choose.
 * A kind that exists and is never emitted costs one line; a kind that is
 * missing turns into `NTS_ARRAY_UNKNOWN` at the emitter and reads as "this
 * runtime has not been taught", which is a different claim and a false one. */
#define NTS_ARRAY_UNKNOWN 0u
#define NTS_ARRAY_REFERENCE 1u
#define NTS_ARRAY_VALUE 2u
#define NTS_ARRAY_FLOAT 3u
#define NTS_ARRAY_INT 4u
#define NTS_ARRAY_UINT 5u
#define NTS_ARRAY_BOOL 6u
/* A counted foreign object per slot -- an Objective-C object, a GObject --
 * which the array owns one count of. The family is the descriptor's one foreign
 * slot
 * (`foreign_slots[0]`, offset unused): its `ops` retain what a copy duplicates
 * and release what the array drops, and its `family` says whether the trace
 * follows the element to a holder's node. An element may be NULL (a grown
 * slot, a nullable handle), which every op takes. There is no tagged form: an
 * erased read of one is refused. */
#define NTS_ARRAY_FOREIGN 7u
/* Unboxed signed 128-bit BigInt slots. A dynamic read creates an owned box;
 * this is distinct from a numeric slot whose conversion rounds to double. */
#define NTS_ARRAY_BIGINT 8u
/* No kind yet: an array nothing has been put in, read back out of an erased
 * value by names that disagree on what it holds (`nts_array_unset`). It is
 * empty for as long as it is this, so no slot is ever read as one. What is
 * written gives it a kind, until it is empty again (`NTS_ARRAY_KINDLESS`). */
#define NTS_ARRAY_UNSET 9u

/* One header for every variable-length managed object: an array and a
 * string differ by descriptor, not by shape, so `length` is the same field at
 * the same offset for both.
 *
 * `reserved` is the provider-reserved word -- unused under NoGC, a reference
 * count under RC, a forwarding pointer under a moving collector. Not public
 * ABI. */
typedef struct NtsHeader {
  const NtsDescriptor *descriptor;
  uintptr_t reserved;
  uint32_t flags;
  /* ARRAY, STRING and holder metadata; unset on ordinary frame objects. */
  uint32_t length;
} NtsHeader;

/* A scalar and definedness are one logical value. Payload bits are meaningful
 * only when defined. Occupancy (a hole or absent entry) is a separate fact.
 * These field orders are the C ABI for compiler-owned optional call results. */
#define NTS_OPTIONAL_TYPE(Name, Type)                                          \
  typedef struct {                                                             \
    Type payload;                                                              \
    bool defined;                                                              \
  } Name
NTS_OPTIONAL_TYPE(NtsOptionalBool, bool);
NTS_OPTIONAL_TYPE(NtsOptionalI8, int8_t);
NTS_OPTIONAL_TYPE(NtsOptionalU8, uint8_t);
NTS_OPTIONAL_TYPE(NtsOptionalI16, int16_t);
NTS_OPTIONAL_TYPE(NtsOptionalU16, uint16_t);
NTS_OPTIONAL_TYPE(NtsOptionalI32, int32_t);
NTS_OPTIONAL_TYPE(NtsOptionalU32, uint32_t);
NTS_OPTIONAL_TYPE(NtsOptionalI64, int64_t);
NTS_OPTIONAL_TYPE(NtsOptionalU64, uint64_t);
NTS_OPTIONAL_TYPE(NtsOptionalF32, float);
NTS_OPTIONAL_TYPE(NtsOptionalF64, double);
NTS_OPTIONAL_TYPE(NtsOptionalBigInt, __int128);
NTS_OPTIONAL_TYPE(NtsOptionalPointer, void *);
#undef NTS_OPTIONAL_TYPE

/* The entry an interface field's dispatch calls: the receiver's own row where
 * its class has one, and the family's default otherwise.
 *
 * Rows are owed to the classes that keep the field somewhere else than the
 * interface does. Any other object reaches an interface-typed value laid out
 * as a prefix of it, so the default -- the interface's own positional read or
 * write -- answers for it, and such a class needs no table at all. One null
 * test on the table and one on the entry, and no branch the compiler cannot
 * turn into a select. */
static inline void *nts_family_row(const NtsDescriptor *descriptor,
                                   uint32_t column, void *fallback) {
  void *const *methods = descriptor->methods;
  void *row = methods ? methods[column] : NULL;
  return row ? row : fallback;
}

/* A foreign family whose objects hold closures the program lent them -- a
 * GObject holds each of its signal handlers' -- registered by the host that
 * knows the family (`nts_glib_host.c` for GObject), so this runtime knows no
 * foreign system.
 *
 * A cycle through one is invisible otherwise: `button.connect("clicked", () =>
 * button.set_label(…))` is a closure holding the button (a foreign slot) and a
 * button holding the closure (a lend, which is a count from outside). While a
 * foreign object holds a closure, the family gives it a *node*: a header
 * describing `nts_holder_descriptor`, whose count the family sets to the
 * object's own live references before a trace, and whose references are the
 * closures it holds. Trial deletion then treats it as it treats an object:
 * what is left of its count once the candidates' references are subtracted is
 * held from elsewhere -- a parent widget, GTK itself -- and a node left with
 * none is garbage with everything only it held.
 *
 * - `node`: the node standing for `object` in a trace, or NULL where it holds
 *   nothing -- then it is no node, and a slot pointing at it is no edge. Its
 *   count is its object's references, read the first time a collection
 *   reaches it (`nts_collection_epoch`), so a trace pays for the nodes it
 *   touches and not for every one there is.
 * - `each_held`: each closure a node holds, once per lend.
 * - `fallen`: at a checkpoint, `root` for nodes whose object's count fell
 *   since a collection last read it, with the count read for the collection
 *   that follows. A reference given up on the foreign side -- a window
 *   destroyed, dropping its child -- releases nothing of ours, so nothing
 *   else would ever look at the cycle it leaves behind. A bounded share of
 *   the nodes each time: a checkpoint runs after every task, and one that
 *   read all ten thousand of a large program's took 146 us.
 * - `sever`: a node found garbage. The object lets go of the closures it holds
 *   (a disconnect), and the release each lend's notify then makes reaches an
 *   object the collector has already marked dying, which ignores it. The
 *   family frees the node here or later; the collector reads it no more.
 * These collection hooks, including their visitor callbacks, do not raise
 * language values or invoke language methods. */
typedef struct NtsHolders {
  NtsHeader *(*node)(void *object);
  void (*each_held)(NtsHeader *node, void (*visit)(NtsHeader *));
  void (*fallen)(void (*root)(NtsHeader *));
  void (*sever)(NtsHeader *node);
} NtsHolders;

/* What a node's header describes: a node is recognised by this address. Its
 * `length` is the family. */
extern const NtsDescriptor nts_holder_descriptor;

/* Owner thread, once per family, before the program runs. */
void nts_register_holders(uint32_t family, const NtsHolders *holders);

typedef NtsHeader NtsString;

/* Only erased storage needs this box. Ordinary bigint arithmetic stays native
 * and allocation-free; late boxing makes an allocation visible to ownership. */
typedef struct NtsBigIntBox {
  NtsHeader header;
  __int128 value;
} NtsBigIntBox;

/* A date: a millisecond offset from the epoch, and nothing else.
 *
 * That is what a JavaScript `Date` *is* -- the specification calls it a
 * "time value" and every accessor is arithmetic on it -- so the object is a
 * header and a double. It holds no references, which is why its descriptor
 * says none and why it cannot take part in a cycle.
 *
 * The value is kept normalised the way the constructor normalises it: an
 * integral number of milliseconds, or NaN for a date outside the representable
 * range. `new Date(1.5).getTime()` is 1 and `new Date(1e16).getTime()` is NaN,
 * and both are observable, so the normalisation happens once at construction
 * rather than at every read. */
typedef struct NtsDate {
  NtsHeader header;
  double ms;
} NtsDate;

/* An `ArrayBuffer`: a byte length and the bytes.
 *
 * The bytes are a separate allocation rather than a tail, for the reason
 * `NtsArray::elements` is a pointer: a view over this buffer must not be
 * invalidated by the object moving, and a resizable buffer would move if its
 * bytes were inline.
 *
 * A RESIZABLE BUFFER RESERVES ITS MAXIMUM AT CONSTRUCTION. `maxByteLength` is
 * declared and bounded, so reserving it makes the block's address stable for
 * the buffer's whole life -- `resize` then moves `length` and nothing else,
 * and a view never has to re-read where the bytes are. The alternative is
 * reallocating on resize, which is less memory and costs every view an
 * indirection per element access to find a block that may have moved. The
 * views are the hot path and the buffers are not.
 *
 * `bytes` is null exactly when the buffer is detached, which is the one state
 * every accessor has to check and the reason detachment needs no flag.
 *
 * The block is 16-byte aligned. `NtsArray`'s static assertion covers elements
 * that sit inline after a header and says nothing about these, and a view is
 * spec-required to work at a `byteOffset` that is not a multiple of its
 * element width -- so the alignment that can be guaranteed is guaranteed here,
 * where the block is allocated. */
typedef struct NtsBuffer {
  NtsHeader header;
  unsigned char *bytes;
  size_t length;
  /* What was reserved: `maxByteLength` for a resizable buffer, and equal to
   * `length` for a fixed one. `resizable` is not a separate flag because
   * `ArrayBuffer.prototype.resizable` is exactly this question. */
  size_t reserved_bytes;
  bool resizable;
  /* Node's private detach key belongs to this backing identity, shared by
   * every view. It neither keeps the buffer alive nor prevents resize. */
  bool marked_as_untransferable;
  /* C may keep a pointer once a view has lent its bytes. This permanent
   * detach key is independent of Node's explicit untransferable mark. */
  bool lent_to_c;
} NtsBuffer;

/* A typed-array view: a window onto an `NtsBuffer`.
 *
 * The distinction this exists to make is the one `ManagedType::Array` cannot:
 * an ordinary `number[]` owns its elements inline, and a `Uint8Array` is a
 * *view* onto storage something else may also see. Two views over one buffer
 * alias exactly, at different offsets and different element widths, and that
 * is the whole feature.
 *
 * THE LENGTH IS COMPUTED, NOT STORED, when the view was built without one.
 * `new Uint8Array(buffer)` tracks its buffer through `resize`, and a stored
 * length would be right until the first resize and silently wrong afterwards.
 * `tracking` says which kind of view this is; `length_` is meaningless when it
 * is set.
 *
 * The buffer reserves its maximum at construction, so `bytes` never moves and
 * a view holds the buffer rather than a raw pointer for exactly one reason:
 * detachment. `transfer` frees the block and a view must observe that, which
 * it does by reading through `buffer->bytes` and finding null. */
typedef struct NtsView {
  NtsHeader header;
  NtsBuffer *buffer;
  size_t byte_offset;
  /* Elements, when `tracking` is false. */
  size_t length_;
  /* Bytes per element: 1, 2, 4 or 8. */
  uint8_t width;
  /* Which of the nine, because the width does not say. `Int16Array` and
   * `Uint16Array` are two bytes each and differ on read; `Int32Array` and
   * `Float32Array` are four each and differ on both.
   *
   * `set` between two views is why this is stored rather than inferred at the
   * call. It converts *values*, not bytes: `u16.set(u8Of([9, 10]))` writes the
   * numbers 9 and 10 as sixteen-bit elements, and `f32.set(i32Of([3, 4]))`
   * writes 3.0 and 4.0 rather than reinterpreting the bit patterns. A byte
   * copy is right only when the two kinds are identical. */
  uint8_t kind;
  bool tracking;
} NtsView;

/* What a typed array's species makes: the class JavaScript constructs for the
 * result of `subarray` (`new C(buffer, byteOffset, length)`, `window`) and of
 * `slice` (`new C(count)`, `count`). The compiler writes one for a view class
 * whose species runs code of the program's -- a constructor its chain
 * declares, or a `static [Symbol.species]` naming a known class. A view class
 * whose species is the same view with its class has none, and the runtime
 * makes the result with the receiver's descriptor. Each entry answers a fresh
 * view or NULL, the allocation failure `nts_view_new` answers. */
typedef struct NtsViewSpecies {
  NtsView *(*window)(NtsBuffer *buffer, double byte_offset, double length);
  NtsView *(*count)(double count);
} NtsViewSpecies;

/* A view's descriptor: the descriptor every object has, then the species its
 * class constructs. `NTS_KIND_VIEW` in the descriptor's `kind` is what says a
 * descriptor is one of these, so the runtime reads `species` only past that
 * test. An extension rather than a field of every descriptor, because only a
 * view has a species, and every descriptor states every field it has. */
typedef struct NtsViewDescriptor {
  NtsDescriptor descriptor;
  const NtsViewSpecies *species;
} NtsViewDescriptor;

/* Only bigint view kinds have this extension. Erased reads use it after
 * inspecting the view's kind, including for a view with a subclass descriptor.
 */
typedef struct NtsBigIntViewDescriptor {
  NtsViewDescriptor view;
  struct NtsValue (*element)(const NtsView *view, double index);
} NtsBigIntViewDescriptor;

/* The eleven element kinds. `Float16Array` is absent, as it is from the
 * lowering -- see `hir::builtin`, where the reason is that binary16 conversion
 * is a real conversion and not a name. */
#define NTS_ELEMENT_I8 0u
#define NTS_ELEMENT_U8 1u
#define NTS_ELEMENT_U8_CLAMPED 2u
#define NTS_ELEMENT_I16 3u
#define NTS_ELEMENT_U16 4u
#define NTS_ELEMENT_I32 5u
#define NTS_ELEMENT_U32 6u
#define NTS_ELEMENT_F32 7u
#define NTS_ELEMENT_F64 8u
#define NTS_ELEMENT_I64 9u
#define NTS_ELEMENT_U64 10u
/* A `DataView`: a window on an `NtsBuffer` with explicit endianness.
 *
 * The buffer rather than its bytes, because `transfer` replaces the block and a
 * view holding the pointer would keep reading the old one -- silently, and only
 * for programs that transfer.
 *
 * `tracks` is the two-argument constructor: no length was given, so the view is
 * whatever remains and shortens when the buffer does. One runtime distinction
 * rather than two types, which is why `DataView` carries no payload in HIR. */
typedef struct NtsDataView {
  NtsHeader header;
  NtsBuffer *buffer;
  size_t offset;
  size_t length;
  bool tracks;
} NtsDataView;

/* A symbol compares by cell identity. Symbol() allocates a fresh cell and
 * Symbol.for() reuses the cell held by its registry. Tables use the hash
 * assigned at creation, which depends on the symbol creation sequence. */
typedef struct NtsSymbol {
  NtsHeader header;
  /* `Symbol()` with no argument has none, which is a different value from
   * `Symbol("")` -- `String(Symbol())` is "Symbol()" and `String(Symbol(""))`
   * is "Symbol()" too, but `.description` is `undefined` against `""`. */
  NtsString *description;
  uint32_t hash;
} NtsSymbol;

/* An array is a header, a capacity, and a pointer to its elements.
 *
 * The first design said an array and a string differ by descriptor, not shape,
 * with the elements inline after the header. That is right for a string and
 * wrong for an array, and the difference is `push`: an array grows, and growing
 * something whose elements are inline means moving it, which invalidates every
 * reference anyone holds. A string never grows, so it keeps the inline shape
 * and pays nothing for a field it would never use.
 *
 * `elements` points just past the struct until something grows the array, so a
 * fixed array still has its contents next to its header and reads them with the
 * same locality. What it costs is one load, and that load is loop-invariant --
 * clang hoists it out of any loop that does not call something which could
 * grow the array, which is most loops. */
typedef struct NtsArray {
  NtsHeader header;
  /* Elements the block can hold. `header.length` is how many it does hold. */
  uint32_t capacity;
  void *elements;
  /* Padding, and it is not slack.
   *
   * `elements` points just past this struct for an array nothing has grown, so
   * `sizeof(NtsArray) % 16` *is* the alignment of every inline element block.
   * At 40 it was 8: a `double[]` read two at a time crossed a 16-byte boundary
   * on every single access, and `elementwise` -- a multiply over 4096 doubles,
   * 512 times -- paid 33% for it. The loop was already vectorized and its body
   * was instruction-for-instruction what clang emits for `std::vector`; the
   * only difference left was where the data began.
   *
   * Eight bytes per array, once, against every SSE load and store its elements
   * will ever take. */
  uint32_t alignment_[2];
} NtsArray;
/* Both providers hand back 16-byte aligned blocks -- `malloc` does, and the
 * bump allocator advances by sizes already rounded to 16 -- so this assertion
 * is the whole of what the alignment above depends on. */
_Static_assert(sizeof(NtsArray) % 16u == 0u,
               "inline array elements start at sizeof(NtsArray)");

/* Where every array's elements start, inline or grown: a 32-byte boundary, one
 * AVX2 register (`nts_array_inline_elements` in nts_runtime.c says why). */
#define NTS_ELEMENT_ALIGN 32u

/* A value carrying its own type: what a slot the checker typed `unknown` holds.
 *
 * A tag beside a payload, sixteen bytes. The alternative is NaN-boxing into
 * eight, which is faster and smaller and much harder to be right about -- and
 * the compiler's `HirType::Erased` deliberately names no layout, so swapping
 * one for the other is a change to this header and the emitter rather than to
 * every pass. Correct and debuggable first; the differential is what will make
 * the second version safe to attempt.
 *
 * The tags are `typeof`'s answers, in `typeof`'s spelling, because reading the
 * tag is what `typeof` on an erased value *is* -- with one exception the
 * language itself made: `typeof null` is `"object"`, not `"null"`. So the last
 * two tags share a spelling.
 *
 * The order is not arbitrary. `NTS_TAG_OBJECT` and `NTS_TAG_NULL` are adjacent
 * and followed by the handle block, which makes `typeof x === "object"` the one
 * band `NTS_TAG_OBJECT <= tag < 16` rather than a set, and is what the
 * peephole in `hir::tags` emits. `NTS_TAG_FUNCTION` and `NTS_TAG_SYMBOL` sit
 * *below* them for the same reason inverted: a closure answers `"function"` and
 * a symbol answers `"symbol"`, so both have to fall outside that range. Both
 * are still references, which is why the macro below is a range over the middle
 * four rather than a set of equalities.
 *
 * `NTS_TAG_SYMBOL` is a reference because a symbol *is* one: its identity is
 * the address of an interned cell, which is what makes `Symbol("a") !==
 * Symbol("a")` and `Symbol.for("a") === Symbol.for("a")` both come out right
 * without comparing anything but pointers.
 *
 * `null` needs a tag of its own at all because `null` and `undefined` are
 * *different values* -- `null === undefined` is false -- and an erased slot is
 * the only representation here with room to say which. A pointer has one
 * absent value, so a union carrying both cannot be a pointer. */
typedef enum NtsTag {
  NTS_TAG_UNDEFINED = 0,
  NTS_TAG_BOOLEAN = 1,
  NTS_TAG_NUMBER = 2,
  NTS_TAG_STRING = 3,
  NTS_TAG_FUNCTION = 4,
  NTS_TAG_SYMBOL = 5,
  NTS_TAG_OBJECT = 6,
  NTS_TAG_NULL = 7,
  /* A C library's object -- a `GObject *`, an Objective-C `id`, a COM
   * interface -- whose tag *is* its object system: 8 to 15 are reserved for
   * them, each family one tag, so a tag and a family cannot disagree and no
   * `switch` on a tag needs a mask. A pointer (`NTS_TAG_IS_POINTER`) and never
   * managed: it has no `NtsHeader`, so the tracer skips it, and
   * `nts_value_retain`/`release` count it through what its family registered
   * (`nts_handle_family_register`). `typeof` answers "object", as GJS does:
   * the block sits above `OBJECT`. */
  NTS_TAG_HANDLE_GOBJECT = 8,
  NTS_TAG_HANDLE_OBJC = 9,
  NTS_TAG_HANDLE_COM = 10,
  /* An object a host's collector owns (`HostClass`: Blink's wrappables). One
   * family, so one retain/release pair for every host class a program erases:
   * the host registers it (`nts_handle_family_register`) as GLib's and the
   * Objective-C runtime's support files register theirs, and the compiler
   * refuses a program that erases host classes declaring two different pairs.
   * A promise a host settles with one (`nts_promise_fulfill_value` over
   * `nts_value_of_handle(object, NTS_TAG_HANDLE_HOST)`) keeps it alive through
   * that pair until the promise dies. */
  NTS_TAG_HANDLE_HOST = 11,
  /* A `bigint`, in an owned immutable box. Above the handle block, so outside
   * the "object" band: `typeof` answers "bigint". */
  NTS_TAG_BIGINT = 16,
  /* Internal pending failures, materialized as TypeError by the printer
   * boundary before a program handler can observe them. */
  NTS_TAG_OBJECT_PRIMITIVE_ERROR = 17,
  NTS_TAG_SYMBOL_TEXT_ERROR = 18
} NtsTag;

/* Whether a tag is one of the handle block's, 8 to 15, and which family of
 * the block it is: the one place either fact is spelled. */
#define NTS_TAG_IS_HANDLE(tag) (((tag) & ~7u) == 8u)
#define NTS_HANDLE_FAMILY(tag) ((tag) - 8u)
#define NTS_HANDLE_FAMILIES 8u

/* The representation is *behind accessors*, and every reader in the runtime,
 * the emitter and the tests goes through them.
 *
 * Not ceremony. Sixteen bytes of tag-beside-payload is one choice and
 * NaN-boxing into eight is another, and the measurement says the difference is
 * worth having: an erased array costs 11% against a typed one, of which 8.6
 * points is the memory traffic of the extra eight bytes and only 2.4 is the tag
 * test. Swapping the representation should therefore be a change to this file,
 * and it only is if nothing outside reaches past these functions. */
/* A value that carries its own type: a tag beside a payload, sixteen bytes.
 *
 * Not named for either thing that produces one. `unknown` lowers to this, and
 * so does a heterogeneous union like `number | string` or `number | undefined`
 * -- the difference between them is what the *checker* knows, not what the
 * machine holds, and a name saying "unknown" or "union" would be wrong for the
 * other half. What it is, is the representation a value takes when its static
 * type does not decide one.
 *
 * A `number | undefined` is the case that makes the tag unavoidable. A nullable
 * reference can be a null pointer, which is what this compiler has always done;
 * a nullable number cannot, because a double has no spare bit pattern to be
 * absent in.
 *
 *
 * NaN-boxing this into eight was tried and reverted, and the measurement is the
 * reason. It halved the value -- an erased array back to a typed array's
 * footprint, `NtsPromise` back to 56 bytes -- and bought **nothing**: the
 * memory-bound benchmark did not move at all, and the tag-heavy one got 6%
 * slower, because reading a tag went from a field load to a mask, a compare and
 * a shift.
 *
 * That also corrected an earlier conclusion. An erased array costs about 11%
 * against a typed one, and an experiment with a smaller array had suggested
 * most of that was cache pressure from the extra eight bytes. It is not:
 * halving the footprint changed the number by 0.1%. The 11% is the per-element
 * tag test, which is why the thing that removes it -- specializing a site whose
 * reaching values are all one kind -- is the work that pays rather than
 * shrinking the value.
 *
 * The payload has one storage type. The tag tells each accessor how to
 * interpret its bits. Keeping the payload out of a union lets Clang keep a
 * precise alias tag on loads across reference-count updates. */
typedef struct NtsValue {
  uint32_t tag;
  uint64_t payload;
} NtsValue;
_Static_assert(sizeof(NtsValue) == 16 && _Alignof(NtsValue) == 8 &&
                   offsetof(NtsValue, payload) == 8,
               "NtsValue must match the native erased-value ABI");
_Static_assert(sizeof(double) == sizeof(uint64_t) &&
                   sizeof(uintptr_t) <= sizeof(uint64_t),
               "An erased payload must hold a double or a pointer");

/* Field loads keep their NtsValue alias path. Scalarizing an aggregate copy
 * can give its payload the same alias type as NtsHeader.reserved. */
static inline NtsValue nts_value_load(const NtsValue *slot) {
  return (NtsValue){.tag = slot->tag, .payload = slot->payload};
}

/* Read a value's tag. */
static inline uint32_t nts_value_tag(NtsValue value) { return value.tag; }

/* Read a payload, at the kind the tag has already been checked to be. */
static inline double nts_value_number(NtsValue value) {
  double number;
  memcpy(&number, &value.payload, sizeof number);
  return number;
}
static inline bool nts_value_boolean(NtsValue value) {
  return (bool)(uint8_t)value.payload;
}
static inline NtsHeader *nts_value_reference(NtsValue value) {
  return (NtsHeader *)(uintptr_t)value.payload;
}
static inline void *nts_value_native(NtsValue value) {
  return (void *)(uintptr_t)value.payload;
}

/* Build one. */
static inline NtsValue nts_value_of_number(double number) {
  NtsValue value;
  value.tag = NTS_TAG_NUMBER;
  memcpy(&value.payload, &number, sizeof number);
  return value;
}

static inline NtsValue nts_value_of_boolean(bool boolean) {
  NtsValue value;
  value.tag = NTS_TAG_BOOLEAN;
  value.payload = boolean;
  return value;
}

/* The undefined value as an *initializer*, for a static.
 *
 * C requires a static's initializer to be a constant expression and a call is
 * not one, so `nts_value_of_undefined()` cannot be written in that position --
 * a module-scope `unknown` emitted a translation unit that did not compile.
 * The same value, spelled the way C requires where it is needed. */
#define NTS_VALUE_UNDEFINED {NTS_TAG_UNDEFINED, 0}

/* Whether an erased value is truthy, by JavaScript's rule.
 *
 * `undefined` and `null` are falsy, a boolean is itself, a number is falsy at
 * zero and at NaN, a string is falsy when empty however present it is, and an
 * object or an array is truthy whatever it holds -- `if ([])` runs.
 *
 * Here rather than in the emitter because it is one rule over a tag, and the
 * emitter would have to spell the whole switch inline at every site that tests
 * one. */
static inline bool nts_value_truthy(NtsValue value) {
  switch (value.tag) {
  case NTS_TAG_UNDEFINED:
  case NTS_TAG_NULL:
    return false;
  /* A function is an object as far as truth goes: present is enough. */
  case NTS_TAG_FUNCTION:
    return nts_value_reference(value) != NULL;
  case NTS_TAG_BOOLEAN:
    return nts_value_boolean(value);
  case NTS_TAG_NUMBER: {
    double number = nts_value_number(value);
    return number != 0.0 && !(number != number);
  }
  case NTS_TAG_BIGINT:
    return ((const NtsBigIntBox *)nts_value_reference(value))->value != 0;
  case NTS_TAG_STRING: {
    const NtsString *string = (const NtsString *)nts_value_reference(value);
    return string && string->length != 0;
  }
  /* A C library's object is an object: present is enough. */
  case NTS_TAG_HANDLE_GOBJECT:
  case NTS_TAG_HANDLE_OBJC:
  case NTS_TAG_HANDLE_COM:
    return nts_value_native(value) != NULL;
  default:
    /* An object, an array: present is enough. A reference tag with a null
     * payload is not a value this compiler produces, and testing for it
     * costs nothing. */
    return nts_value_reference(value) != NULL;
  }
}

static inline NtsValue nts_value_of_undefined(void) {
  NtsValue value;
  value.tag = NTS_TAG_UNDEFINED;
  value.payload = 0;
  return value;
}

/* `null`, which is not `undefined`: the two are separate values in JavaScript
 * and comparing them with `===` is false. The payload is zeroed rather than
 * left alone so that two nulls compare equal through the reference case in
 * `nts_value_strict_eq` even if it is reached. */
static inline NtsValue nts_value_of_null(void) {
  NtsValue value;
  value.tag = NTS_TAG_NULL;
  value.payload = 0;
  return value;
}

static inline NtsValue nts_value_of_reference(NtsHeader *object, uint32_t tag) {
  NtsValue value;
  value.tag = tag;
  value.payload = (uintptr_t)object;
  return value;
}

/* A C library's pointer. A handle tag names the family whose retain and release
 * apply to it. A native promise stores its pointer under NTS_TAG_UNDEFINED and
 * tracks it with its own native flag. */
static inline NtsValue nts_value_of_handle(void *object, uint32_t tag) {
  NtsValue value;
  value.tag = tag;
  value.payload = (uintptr_t)object;
  return value;
}

/* `value === handle`: the same family's tag and the same address. */
static inline bool nts_value_eq_handle(NtsValue value, const void *handle,
                                       uint32_t tag) {
  return value.tag == tag && nts_value_native(value) == handle;
}

/* Whether a value with tag `found` may be read back as a handle of `wanted`'s
 * family: its own tag, or an absence, which reads back as NULL. Returns if so
 * and aborts otherwise, naming a box (`NTS_TAG_OBJECT`) as its own case, since
 * the promise path still boxes a handle where every other path tags it. One
 * function both backends call, so the check is the same wherever it runs. */
void nts_handle_check(uint32_t found, uint32_t wanted);

/* The handle a value holds, which must be of `tag`'s family, or NULL where it
 * holds an absence -- `map.get(k)` of a key that is not there is `undefined`,
 * and a handle's one absent value is the null pointer. Anything else is
 * checked, unconditionally: a value of another family here is a compiler bug
 * that would hand one object system's pointer to another's release. */
static inline void *nts_value_handle(NtsValue value, uint32_t tag) {
  nts_handle_check(value.tag, tag);
  return value.tag == tag ? nts_value_native(value) : NULL;
}

/* `typeof` for a tag, as the interned string the language spells it with.
 *
 * A comparison against a literal -- `typeof v === "number"`, which is what
 * almost every use is -- does not need this: it is an integer compare once
 * something folds it, and that folding is a peephole this does not yet have.
 * Correct first. */
NtsString *nts_tag_name(uint32_t tag);

/* Two facts about a tag's payload, which one predicate used to answer for both.
 *
 * `NTS_TAG_IS_POINTER`: the payload is an address. A boxed bigint owns such
 * storage but its equality and truthiness read the integer, not its address.
 *
 * `NTS_TAG_IS_MANAGED`: the payload is an object of this runtime's, with an
 * `NtsHeader`. The tracer walks it, `nts_retain` and `nts_release` count it,
 * and the kind tests (`nts_is_array`, `nts_is_promise`, ...) read its
 * descriptor.
 *
 * They differ by the handle block (`NTS_TAG_IS_HANDLE`): a C library's
 * object is an address *without* one of these headers, so it belongs to the
 * first and never to the second, and every site that reads a header asks the
 * second. Widening one range for such a payload would have sent it to every
 * reader of a header. */
#define NTS_TAG_IS_POINTER(tag)                                                \
  (((tag) >= NTS_TAG_STRING && (tag) <= NTS_TAG_OBJECT) ||                     \
   NTS_TAG_IS_HANDLE(tag) || (tag) == NTS_TAG_BIGINT)
#define NTS_TAG_IS_MANAGED(tag)                                                \
  (((tag) >= NTS_TAG_STRING && (tag) <= NTS_TAG_OBJECT) ||                     \
   (tag) == NTS_TAG_BIGINT)

/* A `Map`, and a `Set`, which is one that stores no values.
 *
 * Insertion-ordered, because JavaScript's are and it is observable: a dense
 * array of entries in the order they arrived, plus a sparse index of slots
 * pointing into it. Iteration walks the entries and skips holes; lookup hashes
 * into the index and follows a linear probe.
 *
 * Each table's columns are chosen for its whole lifetime (`NtsMapLayout`). A
 * Map's keys are tagged, and its values are tagged or raw doubles. A Set has
 * no value column, and its keys are tagged or raw doubles. What a uniform key
 * table would otherwise cost is a tag test on every probe, and `kind` is what
 * removes it: the static key type picks the hash and the comparison once, at
 * construction, so a `Map<string, V>` compares strings and never looks at a
 * tag. */
typedef enum {
  /* A Set: tagged keys, no value column. */
  NTS_SET_TAGGED,
  /* A Map, or a table: tagged keys and values. */
  NTS_MAP_TAGGED,
  /* A Map of tagged keys and raw double values. */
  NTS_MAP_F64_VALUES,
  /* A Set of raw doubles: a key column of doubles, compared by SameValueZero
   * and stored with -0 as +0, and no value column. Its kind is
   * `NTS_KEY_NUMBER` and never widens: the compiler selects it only where
   * every writer and every probe of the table passes a number
   * (`hir::tables::layout`). */
  NTS_SET_F64,
} NtsMapLayout;

typedef struct NtsMap {
  /* `length` is the live entry count, which is `map.size` -- the same field
   * an array's `length` uses, so `size` lowers to the same operation. */
  NtsHeader header;
  /* Entries written, holes included. `header.length` is how many are live. */
  uint32_t used;
  uint32_t capacity;
  /* Zero before the first insert, then a power of two no larger than 2^31. */
  uint32_t slots;
  /* Which hash and comparison: one of `NTS_KEY_*`. */
  uint32_t kind;
  /* One of NtsMapLayout. */
  uint8_t layout;
  /* Whether any key, and any value, this table was ever given is a pointer
   * -- a managed reference, a handle, a bigint's box: `NTS_MAP_HOLDS_KEYS`
   * and `NTS_MAP_HOLDS_VALUES`, set as entries are stored and never cleared.
   * A table of numbers has neither, and its death walks no column: the walk
   * for references and the walk for handles each skip a column that held
   * none. A raw value column never sets NTS_MAP_HOLDS_VALUES. */
  uint8_t holds;
  /* Moved by every structural write -- a key inserted, a delete, a clear,
   * growth -- and by nothing else: what an entry (`nts_map_entry`) is checked
   * against before the slot it names is trusted. */
  uint32_t generation;
  /* Entry positions plus one. Narrow IDs have eight slots per reserved
   * entry, and wide IDs have four. Zero is empty and all ones is deleted
   * in either width. The full hash is in the entry's hash column. */
  void *index;
  /* The key column, and the base of the table's block. Typed for the tagged
   * layouts, like `values` below; a raw Set's doubles are reached only through
   * `nts_set_number_keys` in nts_runtime.c. */
  NtsValue *keys;
  /* The value column, in the layout `layout` names, inside the table's
   * block; NULL for a Set. Typed for the tagged layout, whose hot paths need
   * this load's precise alias tag: as a union member (or a second pointer
   * field beside it) clang tags it as aliasing anything, and every refcount
   * store on a tagged `get` or `set` forced `values` to be loaded again. A
   * raw layout's doubles are reached only through `nts_map_number_values` in
   * nts_runtime.c. */
  NtsValue *values;
  /* Each entry's hash, never 0 for a live one: growth rebuilds the index from
   * these without hashing a key again, and a hole is a 0 here as well as,
   * in a tagged key column, a hole tag in `keys`. A raw key column has no tag,
   * so its holes are only these zeros. */
  NTS_MAP_HASH_TYPE *hashes;
} NtsMap;

/* How to hash and compare this map's keys, decided from the static key type.
 * `ERASED` is the only one that reads a tag, and only a genuinely
 * heterogeneous key type gets it. */
#define NTS_MAP_HOLDS_KEYS 1u
#define NTS_MAP_HOLDS_VALUES 2u

#define NTS_KEY_ERASED 0u
#define NTS_KEY_STRING 1u
#define NTS_KEY_NUMBER 2u
#define NTS_KEY_REFERENCE 3u
/* An Objective-C object, held in its family's box, compared as `NSSet` and
 * Swift's `Set` compare one: `-hash` and `-isEqual:`, not identity. The CF
 * host installs the two, and nothing else makes a table of this kind. */
#define NTS_KEY_OBJC 4u
#define NTS_KEY_SYMBOL 5u
extern uint64_t (*nts_objc_key_hash)(const void *object);
extern bool (*nts_objc_key_equal)(const void *a, const void *b);

/* `BigInt.asIntN(bits, v)` and `BigInt.asUintN(bits, v)`: the value wrapped to
 * `bits` of two's complement, signed or not.
 *
 * `bits` is a `double` because that is how this ABI passes a number the
 * compiler knew all along, and it is a `number` in the source too. Lowering
 * validates it with ToIndex before the call. Zero bits give zero; widths at or
 * above 128 preserve a signed value. An unsigned result from a negative value
 * at those widths cannot fit in signed 128 bits and refuses by name. The
 * full-width cases live here because shifting by the full width is undefined
 * in C. */
__int128 nts_bigint_as_intn(double bits, __int128 value);
__int128 nts_bigint_as_uintn(double bits, __int128 value);
NtsBigIntBox *nts_bigint_box(__int128 value);
/* A checked tag proof must precede this storage read. */
NTS_READS_ONLY __int128 nts_bigint_unbox(const NtsBigIntBox *box);

/* Ends the program: a name read through a closure before its declaration ran,
 * which is a `ReferenceError` in JavaScript and has nothing to throw here. */
void nts_cell_unready(const char *name);

/* `String(x)` for the two kinds a double's formatter cannot take. */
NtsString *nts_bool_to_string(bool value);
/* `BigInt(x)` on a number. Refuses a non-integer rather than truncating it:
 * the specification throws a `RangeError` there, so a cast would be a wrong
 * answer rather than a lossy one. */
__int128 nts_bigint_from_number(double value);

/* Exact integer ordering against StringToBigInt's grammar: -1, 0, 1, or NaN
 * when the string is incomparable. The result alone is a double; neither
 * operand is rounded. Strings beyond the 128-bit value domain are ordered by
 * their magnitude without materializing an out-of-domain BigInt. */
NTS_READS_ONLY double nts_bigint_compare_string(__int128 value,
                                                const NtsString *text);

NtsString *nts_bigint_to_string(__int128 value);

/* A negative count reverses direction. Downward shifts saturate; upward
 * shifts refuse when the exact result leaves signed 128 bits. `>>>` is a
 * TypeError on a bigint, so it has no counterpart here. */
__int128 nts_bigint_shl(__int128 value, __int128 count);
__int128 nts_bigint_shr(__int128 value, __int128 count);

/* The signed domain; spell its minimum without a signed shift into the sign
 * bit. Arithmetic checks stay inline, calling the refusal only on overflow. */
#define NTS_BIGINT_MIN (-((__int128)1 << 126) * 2)
_Noreturn void nts_bigint_overflow(void);
/* Lowering raises RangeError before passing a negative exponent. */
__int128 nts_bigint_pow(__int128 base, __int128 exponent);

/* `replace` and `replaceAll` with a string pattern. The replacement's `$$`,
 * `$&`, `$\`` and `$'` are expanded; anything else after a `$` stays literal.
 */
NtsString *nts_str_replace(const NtsString *s, const NtsString *pattern,
                           const NtsString *replacement);
NtsString *nts_str_replace_all(const NtsString *s, const NtsString *pattern,
                               const NtsString *replacement);

/* `===` where one side is erased.
 *
 * Strict equality, which is *not* the SameValueZero a table compares keys
 * with: `NaN === NaN` is false and `NaN` is one Map key, so the two cannot
 * share an implementation however similar they read.
 *
 * A tag that does not match the question answers false without reading the
 * payload, which is what makes the string and reference forms safe: an
 * `undefined` compared against a string never dereferences anything. */
static inline bool nts_value_eq_number(NtsValue value, double number) {
  return value.tag == NTS_TAG_NUMBER && nts_value_number(value) == number;
}

static inline bool nts_value_eq_boolean(NtsValue value, bool boolean) {
  return value.tag == NTS_TAG_BOOLEAN && nts_value_boolean(value) == boolean;
}

bool nts_value_eq_string(NtsValue value, const NtsString *text);
bool nts_value_eq_reference(NtsValue value, const NtsHeader *reference);
bool nts_value_strict_eq(NtsValue a, NtsValue b);
double nts_primitive_order(NtsValue a, NtsValue b);
bool nts_primitive_equal(NtsValue a, NtsValue b);

/* Claim and give up what an erased value holds.
 *
 * A no-op for a scalar tag, which is why the compiler can emit these wherever
 * it would emit `nts_retain`/`nts_release` for a reference and let the tag
 * decide at run time. That branch is what a site pays for being erased, and it
 * is what specializing a site by its reaching representations removes. */
void nts_value_retain(NtsValue value);
void nts_value_release(NtsValue value);

/* How the handles one tag of the handle block names are counted, registered by
 * the family's own support file from a load-time constructor -- before any
 * program code runs, so a handle stored into a value always finds its family.
 * `name` is what an abort says. Registering a tag twice, a tag outside the
 * block, or after values have been counted, aborts, each in its own words. */
void nts_handle_family_register(uint32_t tag, void (*retain)(void *),
                                void (*release)(void *), const char *name);

/* The common native string layout. Views and slices fill the same prefix
 * and point at their backing units. Only inline strings have units here. */
typedef struct NtsInlineString {
  NtsHeader header;
  const void *data;
  uint32_t hash;
  unsigned char units[];
} NtsInlineString;

#define NTS_STRING_UNITS offsetof(NtsInlineString, units)
_Static_assert(NTS_STRING_UNITS % _Alignof(uint16_t) == 0,
               "inline string storage must align UTF-16 code units");

/* A string's hash word: its cached hash, or before it is hashed its proved
 * prefix (`NTS_STRING_PREFIX`).
 *
 * The hash is kept on the string because the same strings are looked up again
 * and again: a word-count loop hashes the same vocabulary on every `get` and
 * `set`, and a hash recomputed each time was the largest share of
 * `map-entries-top-k`. Remembered (string design 2026-10-22 §4),
 * `str-map-keys` measured 13.2 -> 5.9 us and the word-count rows a third
 * faster. A dynamic string's word holds its hash while `NTS_HASHED` is set.
 * A static string (`NTS_STRING_STATIC`: a compiled literal or one of the
 * runtime's own) is constant data, so that the C compiler and LLVM fold work
 * over its text; its word holds instead its index into the static-string
 * hash table (`nts_program_start`), whose word holds its hash once
 * nonzero (`NTS_STRING_HASH_KEPT`). Every reader asks the flags first, never
 * the word alone. The hash and the index are this runtime's: a string another
 * runtime made never reaches them, since an export adopts it
 * (`nts_string_adopt`).
 *
 * Every read and write of a word a hash is kept in goes through this pair,
 * as a relaxed atomic access. A static string's hash is written lazily by
 * whichever thread first hashes it, and may be read by any other; every
 * writer stores the same bits, because the process key is fixed before any
 * program code runs, so a relaxed access is all the race needs. On every
 * target it is a plain load or store. */
static inline uint32_t nts_hash_word_load(const uint32_t *word) {
  return __atomic_load_n(word, __ATOMIC_RELAXED);
}

static inline void nts_hash_word_store(uint32_t *word, uint32_t value) {
  __atomic_store_n(word, value, __ATOMIC_RELAXED);
}

/* A string's own hash word: a dynamic string's hash or proved prefix, a
 * static string's index into the static-string hash table. */
static inline uint32_t nts_str_word(const NtsString *s) {
  return nts_hash_word_load(
      (const uint32_t *)((const unsigned char *)s +
                         offsetof(NtsInlineString, hash)));
}

static inline void nts_str_set_word(NtsString *s, uint32_t word) {
  nts_hash_word_store(
      (uint32_t *)((unsigned char *)s + offsetof(NtsInlineString, hash)), word);
}

/* The static-string hash table: a word per static string, zero until the
 * string is first hashed, at the index its own hash word holds. The runtime's
 * own static strings take the first `NTS_RUNTIME_STATIC_STRINGS` words (its
 * one-unit strings by unit, then the empty string and the refused one), and
 * a program's literals the words after them, in the order it emits them. The
 * runtime starts with a table of its own words alone.
 *
 * `nts_program_start` is how a product establishes its hash state before any
 * of its code runs: it draws the process key unless the runtime's own
 * constructor (102) already has, then installs the product's table of
 * `count` words, its literals included, or keeps the runtime's own when
 * `table` is null, and sets `nts_product_state` to `NTS_PRODUCT_READY` last.
 * It does so once per process however many threads call it at once: the
 * first runs it, and the others wait for it (the platform's once) and never
 * install a second time; a start that ran twice would stop by name.
 * Each product calls it from its one start (`__nts_product_start`, which the
 * compiler emits): a program, when it has literals, from its first
 * constructor (priority 103); a library, when it has literals or calls the
 * runtime at all, from that constructor and from every export that does not
 * find the product ready, with an acquire load, since a consumer's own
 * constructor can call an export before the library's constructors or the
 * runtime's have run, on as many threads as it likes. Drawing the key here
 * rather than trusting the priority is what keeps the order where a priority
 * cannot: Mach-O orders constructors by priority only within one object, and a
 * consumer's link can place the runtime's object after the product's. A runtime
 * serves one product, so a start offering a different table from the one
 * installed aborts, as does a table too short for the runtime's own words. */
#define NTS_RUNTIME_STATIC_STRINGS 258u
void nts_program_start(uint32_t *table, uint32_t count);
/* The state of the product this runtime serves (`nts_program_start`):
 * unstarted, starting while its one start runs, then ready. */
#define NTS_PRODUCT_UNSTARTED 0u
#define NTS_PRODUCT_STARTING 1u
#define NTS_PRODUCT_READY 2u
extern uint8_t nts_product_state;

/* Every string hash has its top bit set, so a static string's zero word means
 * not yet hashed. The tables' entry tags set the same bit (`NTS_MAP_TAG`),
 * so it costs them no hash bit. */
#define NTS_STRING_HASH_KEPT 0x80000000u
#define NTS_STRING_DATA(s)                                                     \
  (*(const void **)((unsigned char *)(s) + offsetof(NtsInlineString, data)))
#define NTS_ELEMENTS(s, T) ((T *)NTS_STRING_DATA(s))
/* The elements of an array, wherever they are. */
#define NTS_ITEMS(a, T) ((T *)((a)->elements))

/* A string is a sequence of UTF-16 code units, which is what JavaScript means
 * by one: `length` counts them and `charCodeAt` indexes them. Storing UTF-8
 * would make both O(n) or wrong.
 *
 * Two representations rather than one, as V8 does: one byte per code unit when
 * every one is below 256, two bytes otherwise. `length` and indexing stay O(1)
 * for all of JavaScript, ordinary text costs one byte per character instead of
 * two, and terminated ASCII without a zero unit can cross to C in place.
 * A view keeps its backing storage's width. */
#define NTS_TWO_BYTE 1u

/* Allocated with room to grow: `next_pow2(length)` code units rather than
 * exactly `length`.
 *
 * A string is a header and its units inline, sized to fit, and the comment
 * beside `NtsArray` gives the reason: "a string never grows, so it keeps the
 * inline shape and pays nothing for a field it would never use". Building one
 * in a loop is where that stops being true -- `out += c` per code point is what
 * a decoder writes, and rebuilding the whole string each time is quadratic.
 *
 * So capacity is *derived* rather than stored. Grow only to a power of two and
 * `capacity == next_pow2(length)` is an invariant, which costs one bit here and
 * not one byte anywhere: a literal, a slice, a substring sets nothing and is
 * exact-sized as before. Only a string something appended to pays, and what it
 * pays is the slack every growable buffer pays. */
#define NTS_GROWN 2u

/* The hash word (`nts_str_word`) holds this string's hash, and the string is
 * settled.
 *
 * A string is being built or settled, never both. Built: `NTS_GROWN`, with
 * room that `nts_str_append` writes into in place. Settled: hashed, and never
 * written again. The hash makes the move, the first time a string is hashed:
 * it keeps the hash and clears `NTS_GROWN`, so the string's capacity is its
 * length from then on and an append to it makes a new string, as it does for
 * any exact-sized one. The append path never asks about a hash at all -- a
 * test of this flag there cost the append rows 2-5% -- and a word built with
 * `+=` and then used as a key keeps its hash, which is `str-map-keys` (13.2 ->
 * 5.9 us). What it costs is a grown string's slack once it is hashed.
 *
 * Static strings (`NTS_STRING_STATIC`: compiled literals and the runtime's
 * own) never carry it: their flags are never written, and their hash is
 * filled lazily instead, into their word of the static-string hash table
 * (`nts_program_start`). Another immortal -- a frame
 * string, a region's -- hashes on demand without writing. Every dynamic
 * constructor sets `flags` whole, so a new string starts without it.
 *
 * A string's own bit, in the range objects use for presence
 * (`NTS_PRESENCE_SHIFT`): a string has no optional properties, as an array has
 * none for `NTS_ARRAY_IMMUTABLE`. */
#define NTS_HASHED 0x80u

/* What a string is known to hold, kept in its flags.
 *
 * The content facts: ASCII, JSON-clean (no control unit, quote or
 * backslash), NUL-free and well-formed UTF-16. Outside `NTS_STRING_PREFIX`
 * each is a positive proof about the whole string: set means proved, clear
 * means unknown. They are set where the data is already read -- a literal, a
 * copy or a slice of a string that has them -- and never by a maker that would
 * have to test each unit for them: the first consumer proves what it needs.
 * A one-byte string is well-formed by its width (`NTS_STRING_WIDTH_FACTS`).
 *
 * `NTS_STRING_PREFIX`: the four bits are exact, true and false alike, for
 * the string's first `NTS_STRING_PROVED(s)` units, which a consumer that
 * asked has already scanned. That count lives in the hash word, which a
 * string uses for its hash only once hashed (`NTS_HASHED`), and the two are
 * never set together. An append writes only past the length, so the proved
 * prefix stays proved and an append neither keeps nor clears a fact: the next
 * consumer scans only what was appended since (`nts_str_proved`). Every fact
 * here is per unit and survives extension, except that a lone lead surrogate
 * at the end can still be paired: a wide prefix never ends just after one.
 *
 * `NTS_STRING_EXACT`: the four bits are exact for the whole string, true and
 * false alike, as a static string's are. A hashed string's hash word holds
 * its hash, so it keeps no prefix; it is settled, never written again, so
 * one scan of the whole of it is final, and this bit records that the scan
 * ran. Without it a hashed string's clear bit would mean unknown, and every
 * consumer that needs a fact it lacks -- `firstEscapeIndex` on a string with
 * a quote -- would scan the whole string again. Set only on a hashed string,
 * by that scan or by hashing a string whose prefix covered it whole.
 *
 * `NTS_STRING_TERMINATED`: a zero unit follows the text. No maker writes
 * one: every inline allocation reserves the unit, and a borrow that needs the
 * zero writes it there (`nts_str_terminate`), so a string never lent to C
 * pays nothing. Set by that borrow on a string no append writes into, and
 * emitted on literals. */
#define NTS_STRING_ASCII (1u << 8)
#define NTS_STRING_JSON_CLEAN (1u << 9)
#define NTS_STRING_WELL_FORMED (1u << 10)
#define NTS_STRING_TERMINATED (1u << 11)
#define NTS_STRING_SLICE (1u << 12)
#define NTS_STRING_STATIC (1u << 13)
#define NTS_STRING_NUL_FREE (1u << 14)
#define NTS_STRING_PREFIX (1u << 15)
#define NTS_STRING_EXACT (1u << 16)
#define NTS_STRING_CONTENT_FACTS                                               \
  (NTS_STRING_ASCII | NTS_STRING_JSON_CLEAN | NTS_STRING_NUL_FREE |            \
   NTS_STRING_WELL_FORMED)

/* The proved prefix's length, under `NTS_STRING_PREFIX` only. */
#define NTS_STRING_PROVED(s) nts_str_word(s)

/* What a string's width proves on its own: a one-byte unit is never a
 * surrogate, so a one-byte string is well-formed whether or not the bit is
 * stored. Readers add it, so a maker's flag word is a constant per width. */
#define NTS_STRING_WIDTH_FACTS(flags)                                          \
  ((~(uint32_t)(flags) & NTS_TWO_BYTE) * NTS_STRING_WELL_FORMED)

static inline uint32_t nts_str_inline_flags(int wide) {
  return wide ? NTS_TWO_BYTE : 0u;
}

/* The content facts proved for the whole of `s`, without reading its units:
 * clear means unknown. `nts_str_proved` answers the rest. */
static inline uint32_t nts_str_facts(const NtsString *s) {
  const uint32_t flags = s->flags;
  const uint32_t width = NTS_STRING_WIDTH_FACTS(flags);
  if ((flags & NTS_STRING_PREFIX) != 0 && NTS_STRING_PROVED(s) != s->length) {
    return width;
  }
  return (flags & NTS_STRING_CONTENT_FACTS) | width;
}

uint32_t nts_str_scan_facts(const NtsString *s);

/* The content facts of `s`, for a consumer that needs `wanted`: what its
 * flags prove, or else a scan of whatever is not proved yet, kept for the
 * next consumer. Exact where the answer is known in full: a proved prefix
 * covering the whole string, a static string, whose facts are emitted exact,
 * or a hashed one already scanned (`NTS_STRING_EXACT`). */
static inline uint32_t nts_str_proved(const NtsString *s, uint32_t wanted) {
  const uint32_t flags = s->flags | NTS_STRING_WIDTH_FACTS(s->flags);
  if ((flags & NTS_STRING_PREFIX) != 0
          ? NTS_STRING_PROVED(s) == s->length
          : (flags & (NTS_STRING_STATIC | NTS_STRING_EXACT)) != 0 ||
                (flags & wanted) == wanted) {
    return flags & NTS_STRING_CONTENT_FACTS;
  }
  return nts_str_scan_facts(s);
}

/* Whether `s`'s units start in its own inline storage, which every inline
 * allocator sizes one unit past the units it can hold. A slice or an adopted
 * span points elsewhere. */
static inline bool nts_str_is_inline(const NtsString *s) {
  return NTS_STRING_DATA(s) ==
         (const void *)((const unsigned char *)s + NTS_STRING_UNITS);
}

/* Make `s`'s units readable as a zero-terminated span in place, if its
 * storage allows: true when it is. Inline storage always has the unit after
 * the text, unwritten until here. A string that is not growing keeps the
 * fact; a growing one
 * (`NTS_GROWN`) is terminated again at each borrow, since its next append
 * writes over the zero. A slice or an adopted span answers false and the
 * borrower copies. Static strings are emitted terminated. */
static inline bool nts_str_terminate(const NtsString *s) {
  const uint32_t flags = s->flags;
  if ((flags & NTS_STRING_TERMINATED) != 0) {
    return true;
  }
  if ((flags & NTS_STRING_STATIC) != 0 || !nts_str_is_inline(s)) {
    return false;
  }
  if ((flags & NTS_TWO_BYTE) != 0) {
    NTS_ELEMENTS(s, uint16_t)[s->length] = 0;
  } else {
    NTS_ELEMENTS(s, unsigned char)[s->length] = 0;
  }
  if ((flags & NTS_GROWN) == 0) {
    ((NtsString *)s)->flags = flags | NTS_STRING_TERMINATED;
  }
  return true;
}

/* An array whose source-site storage is immutable. The object and its elements
 * are static; checked when erasure is narrowed to writable array storage. */
#define NTS_ARRAY_IMMUTABLE 64u

NtsArray *nts_array_writable(NtsArray *array);
/* And one read back as an array whose slots are `element` (`NTS_ARRAY_*`),
 * `size` bytes each, and hold references of `holds`: `NTS_TAG_STRING`,
 * `NTS_TAG_SYMBOL`, or `NTS_TAG_OBJECT` for any other, with
 * `NTS_HOLDS_NULLS` where a null slot is `null`. They must, or the program
 * stops by name; NULL stays NULL.
 *
 * An array of no kind yet is empty, which an array of any kind may be, so it
 * passes and keeps none, and so does one made of none that was emptied
 * (`NTS_ARRAY_KINDLESS`). Before a write, `NTS_SLOTS_FILL` makes it of this
 * kind. Before a copy, which is made like what it copies, `NTS_SLOTS_COPY`
 * answers an empty array of this kind in its place. */
#define NTS_HOLDS_FAMILY 0xffu
#define NTS_HOLDS_NULLS 0x100u
#define NTS_SLOTS_FILL 0x400u
#define NTS_SLOTS_COPY 0x800u
NtsArray *nts_array_with_slots(NtsArray *array, uint32_t element, uint32_t size,
                               uint32_t holds);
/* Record the kind known at a reference array's construction, when a checked
 * reader may name another. Untouched arrays keep these header bits clear. */
void nts_array_mark_family(NtsArray *array, uint32_t family);
NtsArray *nts_array_with_family_slots(NtsArray *array, uint32_t element,
                                      uint32_t size, uint32_t holds);
void nts_template_reflection(NtsValue value);

/* The smallest capacity a grown string takes, in code units. See
 * `nts_round_up_pow2`: doubling from one costs a fresh allocation for each of
 * the first few units, and those are the units every short string has. */
#define NTS_STRING_FLOOR 16u

/* Where doubling stops being the right shape and fixed chunks take over, in
 * code units. Below this the slack is a few bytes and buys back an allocation;
 * above it, doubling a string of a million units asks for two million. `sds`
 * draws the line in the same place. */
#define NTS_STRING_DOUBLE_TO (1u << 20)
#define NTS_STRING_CHUNK (1u << 20)

/* The longest string the language lets a program build, in code units:
 * node's limit on 64-bit hosts. An operation that would build a longer one
 * throws `RangeError: Invalid string length` there, before it allocates.
 *
 * Here the helpers that build a string the program asked for refuse it
 * instead, answering the refused string (`nts_string_refused`, below) and
 * allocating nothing: `nts_concat`, the `nts_str_append_*` and
 * `nts_str_concat_*` families, the JSON-quoted append and the bounded joins.
 * A consuming helper still takes over `a` when it refuses, so the caller owns
 * nothing it handed in either way. The compiler tests the answer only where
 * the lengths could pass this (`hir::lower`'s `string_lengths`), and once
 * for a run of string-building operations nothing else observes
 * (`hir::refusal_spans`), and throws there. The test costs an append nothing
 * on the path where the string has room: a grown string's capacity never
 * passes this limit (`nts_round_up_pow2`), so only growth can refuse, and once
 * the append is inlined the compiler sees the answer is `a` on every other
 * path.
 *
 * A program is built for one limit (the compiler's `StringLimit`), and its
 * runtime is compiled for the same one: the language's, unless a backend's
 * tests build both for a smaller limit with `-DNTS_STRING_LIMIT=<units>`, to
 * reach it in kilobytes. The compiler's tests check this fallback against its
 * own (`MAX_STRING_LENGTH`), and a program cannot link against a runtime
 * compiled for another limit (`NTS_STRING_LIMIT_IS`). Unsuffixed, so that it
 * can name a symbol. */
#ifndef NTS_STRING_LIMIT
#define NTS_STRING_LIMIT 536870888
#endif
#define NTS_PASTE_(a, b) a##b
#define NTS_PASTE(a, b) NTS_PASTE_(a, b)

/* The refused string: what a string-building helper answers where the string
 * would pass `NTS_STRING_LIMIT`, in place of building it.
 *
 * One immortal string for every refusal, so that a refusal carries through
 * the operations after it at no cost to them: its length is one past the
 * limit, so every helper that sums it into a total refuses again on the path
 * it already takes past the limit, and it is immortal and never `NTS_GROWN`,
 * so no append takes it in place (`nts_str_fits`), a count never moves and
 * giving it back is nothing. It has no units: nothing may read it. The
 * compiler tests for it before anything observes the string
 * (`hir::refusal_spans`), and the checked builds assert that every reader of a
 * string's units or length is never handed it (`NTS_NOT_REFUSED`). */
#define nts_string_refused NTS_PASTE(nts_string_refused_, NTS_STRING_LIMIT)
extern const NtsInlineString nts_string_refused;
#define NTS_REFUSED_STRING ((NtsString *)&nts_string_refused)

/* What a generated program that builds strings says first: the limit it was
 * built for. A different header limit in its own unit fails to compile, and a
 * runtime compiled for a different one fails to link, since only the runtime
 * built for `units` defines the refused string under that name
 * (`nts_string_refused_<units>`). The reference is kept from every
 * dead-stripping pass (`used`, `retain`), so it holds wherever the program's
 * own references to the refused string were folded away, and it costs no
 * instruction. A program that builds no string cannot tell one limit from
 * another and says nothing, so it may link without the runtime. */
#if defined(__has_attribute)
#if __has_attribute(retain)
#define NTS_RETAIN __attribute__((used, retain))
#endif
#endif
#ifndef NTS_RETAIN
#define NTS_RETAIN __attribute__((used))
#endif
#define NTS_STRING_LIMIT_IS(units)                                             \
  _Static_assert(NTS_STRING_LIMIT == units,                                    \
                 "the runtime header is built for another string limit");      \
  extern const NtsInlineString NTS_PASTE(nts_string_refused_, units);          \
  NTS_RETAIN static const void *const nts_string_limit_witness =               \
      &NTS_PASTE(nts_string_refused_, units)

/* Stops the program, naming `where`: a reader was handed the refused string,
 * which the compiler's test should have thrown on first. */
__attribute__((noreturn, cold)) void nts_refused_observed(const char *where);

/* In the checked builds (`NTS_CHECK_REFUSED`, and every address-sanitized
 * build), each runtime entry that reads a string's units or length asserts
 * that it was not handed the refused string. Elsewhere it is nothing. */
#if defined(__has_feature)
#if __has_feature(address_sanitizer) && !defined(NTS_CHECK_REFUSED)
#define NTS_CHECK_REFUSED 1
#endif
#endif
#if defined(__SANITIZE_ADDRESS__) && !defined(NTS_CHECK_REFUSED)
#define NTS_CHECK_REFUSED 1
#endif
#ifdef NTS_CHECK_REFUSED
#define NTS_NOT_REFUSED(s)                                                     \
  ((const void *)(s) == (const void *)&nts_string_refused                      \
       ? nts_refused_observed(__func__)                                        \
       : (void)0)
#else
#define NTS_NOT_REFUSED(s) ((void)0)
#endif

/* Elements of an array of references. Every reference is a pointer, so one
 * descriptor serves them all -- it describes the element's shape, not what the
 * element points at. `traced` is set, which is what a collector will read. */
extern const NtsDescriptor nts_desc_ref;
extern const NtsDescriptor nts_desc_ref_acyclic;
extern const NtsDescriptor nts_desc_string1;
extern const NtsDescriptor nts_desc_string2;

/* Colors for the cycle collector, in `flags`. A release that does not
 * reach zero *might* have removed the last reference from outside a cycle, so
 * the object becomes a candidate; the collector later works out which
 * candidates really are garbage by removing internal references and seeing what
 * is left. */
/* Bits 4 and 5, and the bits are the whole of the point.
 *
 * These were bits 0 and 1, which are `NTS_TWO_BYTE` and `NTS_GROWN` -- and
 * `NtsString` is a typedef of `NtsHeader`, so a string's representation and a
 * collector colour were the same two bits of the same word. `nts_retain`
 * blackens by clearing `NTS_COLOR_MASK`, so **retaining a heap two-byte string
 * made it a one-byte string**: the next read took the narrow path and produced
 * the low byte of each unit. A retained `"\u03a9"` reads back as `"\u00a9"`.
 *
 * Found by an external audit and reproduced against this runtime before the
 * change: `flags` in the audit kit's `full-runtime.c` asserts the flag survives
 * a retain, and it did not. Nothing here caught it because a literal is
 * immortal -- `nts_retain` returns on its first line -- and the strings that
 * are both heap-allocated and wide are the ones this compiler's examples build
 * least often.
 *
 * Moving the colours rather than the representation, because the generated code
 * and the emitted descriptors already know where `NTS_TWO_BYTE` is. */
#define NTS_COLOR_MASK 0x30u
#define NTS_BLACK 0u     /* In use. */
#define NTS_GRAY 0x10u   /* Internal references are being removed. */
#define NTS_WHITE 0x20u  /* Reachable only from within a cycle: garbage. */
#define NTS_PURPLE 0x30u /* A candidate root. */
#define NTS_BUFFERED 4u
/* Already on the dying list, where the count word holds the list's *next
 * pointer* rather than a count -- see `nts_destroy`. A retain or a release
 * arriving after that would read and write a pointer as though it were a
 * number, which is how the list came to run into freed memory. */
#define NTS_DYING 8u

/* Stated rather than remembered. The bug above was two constants agreeing by
 * accident for as long as nobody wrote down that they must not; a compile-time
 * assertion is what makes the next bit added to this word a build error rather
 * than a corrupted string. */
_Static_assert((NTS_COLOR_MASK &
                (NTS_TWO_BYTE | NTS_GROWN | NTS_BUFFERED | NTS_DYING)) == 0u,
               "a collector colour must not overwrite a representation flag");
_Static_assert(((NTS_COLOR_MASK | NTS_BUFFERED | NTS_DYING | NTS_TWO_BYTE |
                 NTS_GROWN | NTS_HASHED) &
                (NTS_STRING_CONTENT_FACTS | NTS_STRING_TERMINATED |
                 NTS_STRING_SLICE | NTS_STRING_STATIC | NTS_STRING_PREFIX |
                 NTS_STRING_EXACT)) == 0u,
               "string facts and storage bits must be independent");

/* Whether an optional property was written, one bit each, above everything
 * else this word holds.
 *
 * JavaScript distinguishes `{}` from `{ x: undefined }` and a struct cannot:
 * an optional property's slot exists whether or not anybody stored to it, so
 * `"x" in o`, `Object.keys`, `Object.hasOwn` and `for...in` all refused rather
 * than answer from a slot that is always there. This is the missing fact, and
 * it costs no memory at all -- bits 0 through 5 of `flags` are spoken for and
 * the other twenty-six were free, in a word every object already carries.
 *
 * The *shift* is known here and nowhere else. The compiler passes a zero-based
 * index and these three do the arithmetic, so there is no second copy of the
 * 6 to drift; what the compiler does know is the capacity, because it has to
 * refuse a layout with more optional properties than there are bits, and that
 * one number is stated on both sides with an assertion here to catch a change.
 */
#define NTS_PRESENCE_SHIFT 6u
#define NTS_PRESENCE_BITS (32u - NTS_PRESENCE_SHIFT)
_Static_assert(((1u << NTS_PRESENCE_SHIFT) - 1u) ==
                   (NTS_TWO_BYTE | NTS_GROWN | NTS_BUFFERED | NTS_DYING |
                    NTS_COLOR_MASK),
               "the presence bits must start above every flag below them, with "
               "no gap that would silently shrink the capacity the compiler "
               "refuses against");
_Static_assert(NTS_PRESENCE_BITS == 26u,
               "`hir::presence::BITS` says 26 as well; a change here without a "
               "change there is a layout the compiler admits and this cannot "
               "record");

/* An array whose null slots are `null`, not `undefined`.
 *
 * A reference slot holds a null pointer for `null` or for `undefined`, never
 * both, and while the array's type is known the compiler knows which. Once the
 * array is erased that type is gone: `Array.isArray(a) ? a[1] : 0` read a
 * stored `null` of a `(string | null)[]` as `undefined`. The lowering says
 * which where it erases one (`OpKind::Erase`'s `slots`), this marks the array
 * object, and `nts_array_element` reads the mark ahead of the read site's own
 * answer. An array has no optional properties, so the presence bits are free
 * on one, and array flags live there: `NTS_ARRAY_IMMUTABLE` takes the first,
 * this the second. Set, never cleared. NULL is left alone -- an absent array
 * has no slots, and taking one keeps the call out of a branch, which LLVM's
 * straight-line erase has no room for -- and so is an immutable array, which
 * may be read-only memory and whose template strings are never null. */
#define NTS_NULL_SLOTS (1u << (NTS_PRESENCE_SHIFT + 1u))
_Static_assert(NTS_ARRAY_IMMUTABLE == (1u << NTS_PRESENCE_SHIFT) &&
                   (NTS_NULL_SLOTS & (NTS_ARRAY_IMMUTABLE |
                                      ((1u << NTS_PRESENCE_SHIFT) - 1u))) == 0u,
               "an array's flags are the presence bits, one each, above every "
               "flag an object shares");
void nts_array_mark_null_slots(NtsArray *array);

/* An array that holds or held a hole (`NTS_ARRAY_HOLE`, below): the third of
 * an array's presence bits. Set by the one writer that makes a hole, growth
 * by `length`, carried by the copies that keep holes (`slice`, `concat`), and
 * never cleared. Only arrays of a type the compiler calls holey are ever
 * asked: an operation that does not know holes is preceded there by
 * `nts_array_dense`, which stops by name on an array carrying this. */
#define NTS_ARRAY_HOLEY (1u << (NTS_PRESENCE_SHIFT + 2u))
_Static_assert((NTS_ARRAY_HOLEY & (NTS_ARRAY_IMMUTABLE | NTS_NULL_SLOTS |
                                   ((1u << NTS_PRESENCE_SHIFT) - 1u))) == 0u,
               "an array's flags are the presence bits, one each");

/* An array that was made of no kind (`nts_array_unset`), whatever kind it has
 * been given since: the fourth of an array's presence bits, set with the first
 * kind and never cleared. What it holds is all that says its kind, so once it
 * is empty the next write may give it another (`nts_array_with_slots`). */
#define NTS_ARRAY_KINDLESS (1u << (NTS_PRESENCE_SHIFT + 3u))
#define NTS_ARRAY_FAMILY_SHIFT (NTS_PRESENCE_SHIFT + 4u)
#define NTS_ARRAY_FAMILY_MASK (7u << NTS_ARRAY_FAMILY_SHIFT)
_Static_assert((NTS_ARRAY_KINDLESS &
                (NTS_ARRAY_IMMUTABLE | NTS_NULL_SLOTS | NTS_ARRAY_HOLEY |
                 ((1u << NTS_PRESENCE_SHIFT) - 1u))) == 0u,
               "an array's flags are the presence bits, one each");

/* Record every optional property the construction itself wrote, in one store.
 *
 * A class field declaration defines its property even with no initialiser, so
 * `class Box { maybe?: string }` has `maybe` from the moment it is allocated.
 * That is a whole *set* of bits known at compile time, so it is one `or` of a
 * constant rather than a call per property -- and zero for the object literals,
 * frames, cells and closure environments that have no such field, where the
 * compiler emits nothing at all.
 *
 * The mask is already shifted by the compiler's index space, not by bit
 * position: it is passed as the bits it wants set among the presence bits, and
 * the shift is applied here like everywhere else in this file. */
static inline void nts_presence_init(NtsHeader *object, uint32_t mask) {
  object->flags |= mask << NTS_PRESENCE_SHIFT;
}

/* Record that an optional property was written. */
static inline void nts_presence_set(NtsHeader *object, uint32_t index) {
  object->flags |= 1u << (NTS_PRESENCE_SHIFT + index);
}

/* `delete o.x`, which JavaScript permits only on an optional property. */
static inline void nts_presence_clear(NtsHeader *object, uint32_t index) {
  object->flags &= ~(1u << (NTS_PRESENCE_SHIFT + index));
}

/* Whether it was. */
static inline bool nts_presence_has(const NtsHeader *object, uint32_t index) {
  return (object->flags & (1u << (NTS_PRESENCE_SHIFT + index))) != 0u;
}

/* The same question about an **erased** value, which is what `"k" in v` asks
 * when `v` is typed `object`: the receiver may be any object at all, or not
 * one.
 *
 * Answers false for anything that is not a reference rather than refusing to
 * look, because the caller has already narrowed with `instanceof` and this is
 * the second half of a conjunction -- a value that failed the first half must
 * not fault in the second, and a tag test is cheaper than a branch the compiler
 * would have to emit around it.
 *
 * Not `static inline`: it is behind a tag test, so a call is the honest shape
 * and both backends want the same one. */
bool nts_presence_has_value(NtsValue value, uint32_t index);

/* The own Error message can shadow a prototype accessor. Error objects
 * share the flag word with strings, whose width bit is free on objects. */
bool nts_presence_has_error_message(const NtsHeader *object);
void nts_presence_set_error_message(NtsHeader *object);

/* Linkable companions, the arrangement `nts_to_int32_fn` documents: the four
 * above are `static inline` because C should pay nothing for a bit test, and a
 * backend that cannot read a C header has no symbol to call. Reproducing the
 * shift there would be a second definition of where the presence bits start. */
void nts_presence_init_fn(NtsHeader *object, uint32_t mask);
void nts_presence_set_fn(NtsHeader *object, uint32_t index);
void nts_presence_clear_fn(NtsHeader *object, uint32_t index);
bool nts_presence_has_fn(const NtsHeader *object, uint32_t index);

/* Consider the candidates and reclaim whatever turns out to be garbage.
 *
 * Called automatically when candidates accumulate, and directly by a program
 * that would rather choose the moment. Reference counting reclaims everything
 * else the instant it becomes garbage; this is only for what it cannot. */
void nts_collect_cycles(void);

/* How many candidates have ever been buffered. For tests: an acyclic program
 * must never buffer one, and the only way to state that is to count. */
size_t nts_cycle_candidates(void);

/* The collection a node's count is for (see `NtsHolders`): the next one, or
 * the one running. A node whose count was read for another reads it again. */
uint64_t nts_collection_epoch(void);

/* An object the program did not allocate -- a string literal in static data --
 * carries this count and is never freed. A sentinel rather than a flag bit so
 * that retain and release need no branch beyond the one they already have. */
#define NTS_IMMORTAL UINT32_MAX

/* The managed-reference niche for undefined. NULL continues to mean JS null.
 * This is a real, disjoint, immortal object address, never an invented integer
 * pointer. It has no user fields and must be tested before a typed payload is
 * used. Retaining, releasing and tracing it use the ordinary immortal paths.
 * The cast matches immutable string literals: those paths never write it. */
extern const NtsHeader nts_undefined_reference;
#define NTS_UNDEFINED_REFERENCE ((NtsHeader *)&nts_undefined_reference)

/* The memory provider is chosen at build time, and the runtime and the
 * generated program must agree about it -- so it is a define rather than
 * something either side decides for itself.
 *
 *   (default)          NoGC: a bump allocator, and nothing is freed.
 *   NTS_PROVIDER_RC    counting: each object is its own allocation, and the
 * last release gives it back.
 *
 * NoGC is not slower for being simpler: a bump allocator is a pointer add, and
 * that is the point of it for allocation testing and microbenchmarks. RC pays
 * for a free list because it has something to give back. */

/* The result is a *fresh* object: never null, and reachable through no pointer
 * the caller already holds.
 *
 * Both halves earn their keep. `returns_nonnull` deletes the null test a
 * compiler would otherwise have to keep around every allocation -- these abort
 * on exhaustion rather than returning zero, so the test is dead and only the
 * declaration can say so. `malloc` -- clang's `noalias` on the return -- is the
 * larger one: it is what lets a store into a new object be reasoned about at
 * all. Without it, `o->x = 1` may write through to anything else the caller can
 * see, so nothing before it can be forwarded and nothing after it dropped;
 * with it, a freshly allocated object is private until the program publishes it
 * and its stores behave like stores to a local.
 *
 * The exclusion that matters is the `_into` family. `nts_str_slice_into` and
 * `nts_concat_into` return the storage their *caller* supplied, which is a
 * pointer the caller already holds by definition -- exactly what `malloc`
 * promises cannot happen. Their wrappers pass `NULL` and do allocate every
 * time, so they could carry this; they do not, because it measured as worth
 * nothing and every promise added is surface for getting one wrong.
 *
 * `nts_symbol_for` is the second family and the sharper case: it *interns*, so
 * every call after the first hands back the registry's own pointer. A function
 * that exists to return the same object twice is the one place this attribute
 * can never go.
 *
 * That distinction was checked rather than assumed, and the first version of
 * this comment had it wrong twice: it claimed `nts_str_slice` may hand back its
 * argument, which it never does, and that `nts_tag_name` returns one of seven
 * static strings, when it builds a fresh one on every call. A promise that is
 * nearly true is worse than no promise -- the same reason `NTS_READS_ONLY` had
 * to come off the bounds checks -- and so is a reason for one that was never
 * read. */
/* Defined at the top of this header; see there for what it promises. */

NTS_ALLOCATES void *nts_alloc(size_t bytes);
/* Instrumented emission only. The runtime supplies the definitions only
 * under NTS_MEMORY_CENSUS and requires the emission's site-count symbol. */
uint64_t nts_census_site(uint64_t sites);
void nts_census_frame(const void *slot, uint32_t site, size_t bytes,
                      uint32_t entering);
void *nts_census_native_alloc(size_t bytes);
void nts_census_native_free(void *block);
NTS_ALLOCATES NtsHeader *
nts_literal_tree(const unsigned char *bytes, const NtsString *const *strings,
                 const NtsDescriptor *const *descriptors, const uint32_t *keys);
size_t nts_live_bytes(void);
void nts_retain(NtsHeader *object);
/* How many allocated objects still hold a reference.
 *
 * Not a diagnostic afterthought: it is how reference counting is *tested*. A
 * program that allocates in a loop keeps this flat under RC and grows it
 * without bound under NoGC, and the difference is visible from inside the
 * program rather than inferred from its memory use. */
size_t nts_live_count(void);
/* Of those, how many the runtime holds for the life of the process by design.
 *
 * The `Symbol.for` registry, and nothing else so far. A leak check subtracts
 * this; a "what is still held" question does not. */
size_t nts_permanent_count(void);
/* Calls to `nts_retain` and `nts_release`, counted on arrival rather than by
 * effect -- a retain of a null returns immediately and is still a call the
 * compiler emitted. This is what an elision pass is trying to make smaller, so
 * it is what `tooling/memory` measures. `nts_counting_reset` zeroes both.
 *
 * Counted only in a runtime built with `NTS_COUNT_OPERATIONS`, as that harness
 * builds it; elsewhere both answer zero, and a shipped program pays nothing for
 * them. */
size_t nts_counted_retains(void);
size_t nts_counted_releases(void);
/* Heap allocations of every kind -- objects, arrays, strings, maps -- since the
   last `nts_counting_reset`. What escape analysis is trying to remove, and the
   thing reference counting cannot: `awfy-bounce` has five counting operations
   in the whole program and allocates a hundred objects an iteration. */
size_t nts_counted_allocations(void);
/* The most objects live at once since the last `nts_counting_reset`, which is
 * what a program that lets go of things late has high while every other count
 * balances. Counted as the others are, only under `NTS_COUNT_OPERATIONS`. */
size_t nts_counted_peak_live(void);
/* Units the content-facts scan read (`nts_str_scan_facts`): the work a
 * consumer asking for a fact it lacks pays, which a string's kept facts
 * (`NTS_STRING_PREFIX`, `NTS_STRING_EXACT`) bound to one scan of each unit.
 * Counted as the others are, only under `NTS_COUNT_OPERATIONS`. */
size_t nts_counted_fact_units(void);
void nts_counting_reset(void);

/* # Call regions
 *
 * Memory for everything one call makes, given back at once. For a call
 * `r = f(args)` whose result the caller reads and then drops, the compiler can
 * allocate all of `f`'s objects in a region, compile `f`'s clone without
 * counting, and reset the region where `r` dies: no walk of the result and no
 * free per object. Which calls qualify is decided in core, from three facts:
 * nothing made inside escapes except through `r`; everything a region object
 * points at outside outlives the reset; and nothing reached from `r` survives
 * the reset point. The runtime trusts that answer and checks what it can
 * under `NTS_POISON`.
 *
 *   nts_region_open      a new region, now the one allocations come from
 *   nts_region_suspend   right after the call: allocation goes back to where
 *                        it was before the open (the heap, or an outer region)
 *   nts_region_reset     where the result dies: every block given back
 *
 * Activations nest like calls -- a region opened inside another's call is
 * suspended before the outer one is -- but lifetimes need not: two results may
 * be reset in either order, so each region owns its own blocks. An object
 * allocated in one is immortal (`NTS_IMMORTAL`): retains and releases of it
 * return on their first line, it is never a cycle candidate, and the reset is
 * the only thing that frees it.
 *
 * Reference counting only. Under NoGC the three do nothing, and a host-GC
 * backend never calls them. */
typedef struct NtsRegion NtsRegion;
NtsRegion *nts_region_open(void);
void nts_region_suspend(NtsRegion *region);
void nts_region_reset(NtsRegion *region);
/* Whether `pointer` is memory `region` handed out. A walk of its blocks: for
 * tests and for `NTS_POISON`'s checks, never on a path that is not one. */
bool nts_region_owns(const NtsRegion *region, const void *pointer);
/* What compiled code calls: a region behind a counted handle, so reference
 * counting places its reset.
 *
 *   nts_region_begin      a box on the heap holding a new, active region
 *   nts_region_end_call   right after the call: `nts_region_suspend`
 *   nts_region_keep       an argument a region object may point at, held
 *                         until the reset
 *   nts_region_hold       a use of the box after each use of something read
 *                         out of the result; rendered as nothing
 *
 * The box's death -- its last release, after its last hold on each path --
 * resets the region and releases what it keeps. */
NtsHeader *nts_region_begin(void);
void nts_region_end_call(NtsHeader *box);
void nts_region_keep(NtsHeader *box, NtsHeader *value);
void nts_region_hold(const NtsHeader *box);
/* A cohort's region (`hir::memory`'s cohort plan): one box per proved
 * activation, never active; only the allocation sites handed the box
 * allocate in it.
 *
 *   nts_region_cohort               a box on the heap holding a new region
 *   nts_object_new_in               `nts_object_new` in the box's region
 *   nts_array_new_in                `nts_array_new` in the box's region
 *   nts_array_new_uninitialized_in  `nts_array_new_uninitialized` there
 *   nts_array_push_in               an append to an array made there: it
 *   nts_array_push_ref_in           grows there, never freeing a block, and
 *   nts_array_push_value_in         the `_ref` form consumes as its heap form
 *
 * The box's death, after its last hold on each path, resets the region. */
NtsHeader *nts_region_cohort(void);
NTS_ALLOCATES NtsHeader *nts_object_new_in(NtsHeader *box,
                                           const NtsDescriptor *descriptor);
NTS_ALLOCATES NtsArray *nts_array_new_in(NtsHeader *box,
                                         const NtsDescriptor *descriptor,
                                         double length);
NTS_ALLOCATES NtsArray *
nts_array_new_uninitialized_in(NtsHeader *box, const NtsDescriptor *descriptor,
                               double length);
double nts_array_push_in(NtsHeader *box, NtsArray *a, double value);
double nts_array_push_ref_in(NtsHeader *box, NtsArray *a, void *value);
double nts_array_push_value_in(NtsHeader *box, NtsArray *a, NtsValue value);
/* The stack-overflow error a call region bumped, moved to the heap the throw
 * reaches (`nts_region_detach`, beside `nts_stack_exhausted`). */
NtsHeader *nts_region_detach(NtsHeader *object);
void nts_release(NtsHeader *object);
/* Give back a reference whose string units are proved to be inline. */
void nts_release_inline_string(NtsHeader *string);
/* # A release specialized by type
 *
 * Where a release's static type is a fixed layout the cycle graph proves
 * acyclic, with no erased and no foreign slot, C and LLVM emit
 * `__nts_typed_release_<layout>` from one plan (`nts_codegen_common::release`).
 * The static type is a lower bound on the layout, so it first compares the
 * object's descriptor with that layout's own; any other answer, null
 * included, is `nts_release`'s. For its own layout it is the death
 * `nts_release` would run, minus every question the layout already answers:
 *
 *   immortal or dying    return, as `nts_release` does
 *   a count above one    one less, and nothing else: an acyclic layout is
 *                        never a cycle candidate (`nts_possible_root`)
 *   a count of one       zero and `NTS_DYING`, as `nts_destroy` marks one;
 *                        each managed field released, through its own typed
 *                        release where it has one; then `nts_object_reclaim`
 *
 * It frees on the C stack rather than through the dying list, and is bounded:
 * a typed release calls another only along the acyclic layout graph, and the
 * plan stops inlining past a fixed depth, handing the field to
 * `nts_release`. A field of any other type takes `nts_release` as before, and
 * so does every cyclic layout: the collector's candidate rules are unchanged.
 * The cycle collector never calls these; trial deletion's frees are its own.
 *
 * `nts_object_reclaim` is the block's return: the reclaimed count and the
 * block, which is all `nts_free` does for such a layout. It is never called on
 * anything else, and `NTS_POISON` stops by name if it is. `nts_count_release`
 * counts the typed release's arrival in an `NTS_COUNT_OPERATIONS` build, once,
 * exactly where `nts_release` would have counted it, and does nothing in any
 * other. C's typed releases call it under that macro; an LLVM module, which
 * has no preprocessor, calls it only when emitted for a counting build
 * (`nts_codegen_common::release::Counting`, from `nts emit-llvm
 * --count-operations`), so an ordinary build of either carries no hook. A
 * program emitted for counting also defines `nts_program_counts_operations`,
 * which `tooling/memory/harness.c` requires.
 * `nts_counted_typed_deaths` says how many deaths took this path, on either
 * backend, since `nts_object_reclaim` counts them. */
void nts_object_reclaim(NtsHeader *object);
void nts_count_release(void);
size_t nts_counted_typed_deaths(void);
#ifdef NTS_COUNT_OPERATIONS
#define NTS_HAVE_PAIR_DEATHS 1
size_t nts_counted_pair_deaths(void);
#endif
NTS_ALLOCATES NtsArray *nts_array_new(const NtsDescriptor *descriptor,
                                      double length);

/* A `number[]`, allocated by something that is not the compiled program.
 *
 * The generated `program.c` carries a `static const` descriptor per element
 * type, which is right for compiled code and unreachable from anywhere else --
 * and the Node-API wrapper is a separate translation unit. So the one array
 * shape that crosses the boundary needs a descriptor the runtime owns.
 *
 * Interchangeable with the generated one rather than merely similar: every
 * array helper reads `descriptor->size` and `->erased` and never compares a
 * descriptor by identity, and both say eight bytes and no erased elements. A
 * `number[]` built here can be handed to compiled code, and one built there can
 * be read here.
 *
 * `elements` is `NTS_ITEMS(array, double)` and `header.length` is how many
 * there are, exactly as for a generated one. */
NTS_ALLOCATES NtsArray *nts_array_of_numbers(double length);
/* An empty array of no kind yet, which the first write gives one
 * (`nts_array_with_slots`): `const e: any = []` filled as a `string[]` in one
 * place, beside another filled as a `number[]`. */
NTS_ALLOCATES NtsArray *nts_array_unset(void);
/* The same, without zeroing the elements. Only for an allocation the compiler
 * fills completely before anything can read it; see the definition. */
NTS_ALLOCATES NtsArray *
nts_array_new_uninitialized(const NtsDescriptor *descriptor, double length);
NTS_ALLOCATES NtsHeader *nts_object_new(const NtsDescriptor *descriptor);
/* Refuses an index outside an array's elements, and never returns. */
_Noreturn void nts_bounds(double index, uint32_t length);
/* A fresh symbol. Every call makes a new identity, however equal the
 * descriptions: `Symbol("a") === Symbol("a")` is false in JavaScript. */
NTS_ALLOCATES NtsSymbol *nts_symbol_new(NtsString *description);
/* `Symbol.for(key)`: the one symbol for this key in this runtime, made on the
 * first call and handed back on every one after. The registry is a strong
 * reference by design -- the specification says a registered symbol is never
 * collected, which is the difference between it and `Symbol()`.
 *
 * **Deliberately not `NTS_ALLOCATES`**, and for the reason the comment above
 * that macro gives about the `_into` family: on every call after the first this
 * returns a pointer the *registry* already holds, which is exactly what
 * `malloc` promises cannot happen. Interning and that attribute are opposites.
 * It carried it for about an hour. */
NtsSymbol *nts_symbol_for(NtsString *key);
/* `Symbol.keyFor(sym)`: the key a registered symbol was made under, or null
 * for one that was not. */
NtsString *nts_symbol_key_for(const NtsSymbol *symbol);
/* `sym.description`, which is null where the symbol was made without one. */
NtsString *nts_symbol_description(const NtsSymbol *symbol);
/* `String(sym)` and `sym.toString()`: "Symbol(" + description + ")". */
NTS_ALLOCATES NtsString *nts_symbol_to_string(const NtsSymbol *symbol);

/* `new Date(ms)`. The argument is normalised here: truncated toward zero, and
 * NaN for anything outside +/-8.64e15, which is the range the specification
 * gives -- 100,000,000 days either side of the epoch. */
NTS_ALLOCATES NtsDate *nts_date_new(double ms);
/* `getTime()` and `valueOf()`, which are the same operation under two names. */
NTS_READS_ONLY double nts_date_value(const NtsDate *date);

typedef struct NtsRegExp NtsRegExp;
typedef struct NtsRegExpScratch NtsRegExpScratch;

/* The generated function searches from a UTF-16 offset. Success returns
 * the end as a UTF-16 offset; UINT64_MAX is failure. The subject and scratch
 * are borrowed for this call. The generated
 * function only runs matcher control flow and storage primitives, and cannot
 * raise a JavaScript exception. */
typedef uint64_t (*NtsRegExpSearch)(const void *data, uint32_t length,
                                    uint32_t wide, uint32_t from,
                                    NtsRegExpScratch *scratch);
/* `flags` holds the literal's flags; `g` and `y` make `test` read and
 * write `lastIndex`. */
#define NTS_REGEXP_GLOBAL 1u
#define NTS_REGEXP_STICKY 2u
typedef struct NtsRegExpMatcher {
  NtsRegExpSearch search;
  uint32_t state_slots;
  uint32_t flags;
  NtsString *text;
} NtsRegExpMatcher;

NTS_ALLOCATES NtsRegExp *nts_regexp_new(const NtsRegExpMatcher *matcher);
bool nts_regexp_test(NtsRegExp *regexp, const NtsString *input);
NTS_READS_ONLY double nts_regexp_last_index(const NtsRegExp *regexp);
void nts_regexp_set_last_index(NtsRegExp *regexp, double index);

/* Storage primitives for generated matchers. A choice remembers the input
 * position and undo length. UINT64_MAX means there is no remaining choice. */
void nts_regexp_choice(NtsRegExpScratch *scratch, uint32_t next, uint32_t at);
uint64_t nts_regexp_backtrack(NtsRegExpScratch *scratch);
void nts_regexp_begin_repeat(NtsRegExpScratch *scratch, uint32_t slot);
uint32_t nts_regexp_repeat(NtsRegExpScratch *scratch, uint32_t slot,
                           uint32_t at, uint32_t min, uint64_t max,
                           uint32_t body, uint32_t next, uint32_t greedy);
uint32_t nts_regexp_advance_repeat(NtsRegExpScratch *scratch, uint32_t slot,
                                   uint32_t at, uint32_t min);

/* Captures share the repeat slots' journal. Absent and empty captures have
 * equal endpoints. A successful backreference returns the new UTF-16 offset,
 * and UINT64_MAX means failure. */
void nts_regexp_capture(NtsRegExpScratch *scratch, uint32_t slot, uint32_t at,
                        uint32_t opening);
void nts_regexp_clear_captures(NtsRegExpScratch *scratch, uint32_t first,
                               uint32_t past);
NTS_READS_ONLY uint64_t nts_regexp_backreference(
    const NtsRegExpScratch *scratch, uint32_t slot, const void *data,
    uint32_t length, uint32_t wide, uint32_t at, uint32_t unicode);

/* A generated run of points with the same canonicalization delta.
 * Ranges are sorted and disjoint, with inclusive endpoints and a step
 * of either 1 or 2. ASCII is handled arithmetically. */
typedef struct NtsRegExpFoldRange {
  uint32_t first;
  uint32_t last;
  int32_t delta;
  uint32_t step;
} NtsRegExpFoldRange;

NTS_READS_ONLY uint64_t nts_regexp_backreference_folded(
    const NtsRegExpScratch *scratch, uint32_t slot, const void *data,
    uint32_t length, uint32_t wide, uint32_t at, uint32_t unicode,
    const NtsRegExpFoldRange *ranges, uint32_t count);

/* A prefilter set of code units, emitted once a program. A member is bit
 * `u & 63` of `blocks[pages[u >> 8] * 4 + (u >> 6 & 3)]`, so equal 256-unit
 * pages share one block. When the set has at most four Latin-1 members,
 * `needle_count` is their number and `needles` holds them; otherwise
 * `needle_count` is 5. Generated matchers test membership inline from the
 * same arrays, and a code point at 0x10000 or above by bisecting the
 * program's own supplementary ranges. */
typedef struct NtsRegExpSet {
  const uint8_t *pages;
  const uint64_t *blocks;
  uint8_t needle_count;
  uint8_t needles[4];
} NtsRegExpSet;

/* The first code unit at or after `at` that is a member of `set`, or
 * `length`. A prefilter set is of code units. */
NTS_READS_ONLY uint32_t nts_regexp_find(const void *data, uint32_t length,
                                        uint32_t wide, uint32_t at,
                                        const NtsRegExpSet *set);

/* `ArrayBuffer`.
 *
 * The lengths are `double` because that is what the language hands over, and
 * because every other length in this header is. What the runtime does NOT do
 * is decide whether a length is acceptable: `new ArrayBuffer(-1)` is a
 * `RangeError`, a detached buffer's `slice` is a `TypeError`, and both are
 * emitted by the lowering as branches -- the same division `"x".repeat(-1)`
 * settled. A runtime that threw would need an exception mechanism it does not
 * have, and the checks would then be somewhere the differential cannot see
 * them being skipped.
 *
 * So these take arguments the caller has already made legal, and the two that
 * clamp -- `slice`'s endpoints -- clamp the way `nts_array_slice` does, because
 * relative indices are not an error in the language. */
/* `ToIndex` as a number: truncate toward zero, and call NaN zero.
 *
 * Exposed because the *comparison* needs it too, not only the allocation.
 * `new ArrayBuffer(1, { maxByteLength: NaN })` is a `RangeError` -- the
 * maximum is zero and the length is one -- and comparing the raw values gets
 * it wrong in the quiet direction, because every comparison with NaN is false
 * and the throw simply does not happen. */
NTS_READS_ONLY double nts_to_index(double value);
/* NOTE: this CLAMPS where `ToIndex` THROWS. `-1` and `-1.5` come back as zero
 * rather than as a `RangeError`, because raising one is not something a
 * runtime here can do. Every caller is guarded at the lowering *before* the
 * call -- `n <= -1` refuses first -- so nothing reaches this that the language
 * would have rejected. A new caller that skips that guard turns
 * `new ArrayBuffer(-1)` into an empty buffer, silently. */

NTS_ALLOCATES_OR_NULL NtsBuffer *nts_buffer_new(double byte_length);
NTS_ALLOCATES_OR_NULL NtsBuffer *
nts_buffer_new_resizable(double byte_length, double max_byte_length);

/* Zero once detached, which is what the specification reports rather than an
 * error -- `detached` is the question with the answer. */
NTS_READS_ONLY double nts_buffer_byte_length(const NtsBuffer *buffer);
NTS_READS_ONLY double nts_buffer_max_byte_length(const NtsBuffer *buffer);
NTS_READS_ONLY bool nts_buffer_resizable(const NtsBuffer *buffer);
NTS_READS_ONLY bool nts_buffer_detached(const NtsBuffer *buffer);

/* Node's Buffer pool marks its backing ArrayBuffer. The mark survives
 * resize and belongs to the object, including after detachment; a copy is a
 * new identity and starts unmarked. Neither operation changes ownership. */
void nts_buffer_mark_as_untransferable(NtsBuffer *buffer);
NTS_READS_ONLY bool
nts_buffer_is_marked_as_untransferable(const NtsBuffer *buffer);
/* All reasons the backing identity cannot detach. The public transfer guard
 * and the native precondition consume this same answer. */
NTS_READS_ONLY bool nts_buffer_has_detach_key(const NtsBuffer *buffer);
NTS_READS_ONLY bool nts_buffer_is_lent_to_c(const NtsBuffer *buffer);

/* A new fixed buffer holding the bytes between the clamped endpoints. Never
 * shares storage: `slice` is specified to copy, which is the whole difference
 * between it and a view's `subarray`. */
NTS_ALLOCATES_OR_NULL NtsBuffer *nts_buffer_slice(const NtsBuffer *buffer,
                                                  double from, double to);

/* In place, and the address of the bytes does not change -- the maximum was
 * reserved at construction. Growth zeroes what it exposes. A C loan permits
 * growth and equal length, but forbids every later shrink. The language
 * guard raises RangeError; a native violation stops before mutation. */
void nts_buffer_resize(NtsBuffer *buffer, double byte_length);

/* Move the bytes into a new buffer and detach this one. `fixed` chooses
 * between `transfer` and `transferToFixedLength`; both detach the source,
 * which is the point of them. The caller must first raise a TypeError for a
 * source with a detach key. The native entry rejects that invalid precondition
 * before allocating or detaching; it never disguises it as allocation failure.
 */
NTS_ALLOCATES_OR_NULL NtsBuffer *
nts_buffer_transfer(NtsBuffer *buffer, double byte_length, bool fixed);

/* Typed-array views.
 *
 * The constructors take a number kind or a bigint kind, respectively.
 * `tracking` says the length follows the buffer. The lowering has already
 * made the arguments legal, on the division
 * `ArrayBuffer` settled: a runtime here cannot throw, so every check the
 * *language* specifies is a branch the lowering emits, and what is left for
 * these is to be defined on what it lets through. */
NTS_ALLOCATES_OR_NULL NtsView *nts_view_new(NtsBuffer *buffer,
                                            double byte_offset, double length,
                                            double kind, bool tracking);
NTS_ALLOCATES_OR_NULL NtsView *nts_bigint_view_new(NtsBuffer *buffer,
                                                   double byte_offset,
                                                   double length, double kind,
                                                   bool tracking);
NtsString *nts_bigint_view_to_string(NtsHeader *object);

/* One element, as a number, and one number written as an element.
 *
 * These exist for `set` across two kinds and for `DataView`; ordinary indexed
 * access is emitted inline by the backends, because a call per element is not
 * a price a typed array can pay. */
NTS_READS_ONLY double nts_view_get(const NtsView *view, double index);
void nts_view_put(NtsView *view, double index, double value);

NtsValue nts_bigint_view_element(const NtsView *view, double index);
void nts_bigint_view_fill(NtsView *view, uint64_t bits, double from, double to);
void nts_bigint_view_copy(NtsView *view, const NtsView *source, double offset);
void nts_bigint_view_sort_signed(NtsView *view);
void nts_bigint_view_sort_unsigned(NtsView *view);
NtsString *nts_bigint_view_join_bounded(const NtsView *view,
                                        const NtsString *sep, uint32_t limit);

/* Elements. Computed for a tracking view, so it follows `resize`; zero when
 * the buffer has been detached, which makes a detached view empty rather than
 * a crash. */
NTS_READS_ONLY double nts_view_length(const NtsView *view);
NTS_READS_ONLY double nts_view_byte_length(const NtsView *view);
NTS_READS_ONLY double nts_view_byte_offset(const NtsView *view);
/* Method entry distinguishes a valid empty view from an invalid receiver. */
NTS_READS_ONLY bool nts_view_out_of_bounds(const NtsView *view);
/* The buffer, RETAINED. Every runtime helper that hands back a managed
 * reference hands back an owned one -- `nts_array_at_ref` is the pattern --
 * because the caller releases what it is given. A borrowed return frees the
 * buffer under the view that is still pointing at it.
 *
 * NOT `NTS_READS_ONLY`. A retain is a side effect, and `pure` lets the
 * compiler fold two calls with the same argument into one: one retain against
 * two releases, which is the same premature free by a longer route. */
NtsBuffer *nts_view_buffer(const NtsView *view);

/* The bytes this view begins at, or null when the buffer is detached. Every
 * element access goes through it, so it is the one place detachment is seen. */
NTS_READS_ONLY unsigned char *nts_view_bytes(const NtsView *view);

/* An element of a view, addressed. The mirror of `NTS_ITEMS` for storage that
 * is not inline.
 *
 * A call per access rather than a field read, and it costs nothing: the helper
 * is genuinely pure -- it reads the view and its buffer and writes nothing --
 * so repeated accesses in one expression fold to one load. That is what `pure`
 * is *for*, and it is safe here for the reason it was not safe on
 * `nts_view_buffer`: this one does not retain. */
#define NTS_VIEW_ITEMS(view, type) ((type *)nts_view_bytes(view))

/* A bigint slot may share bytes with a view of any other element kind. */
typedef int64_t NtsViewSignedWord __attribute__((__may_alias__));
typedef uint64_t NtsViewUnsignedWord __attribute__((__may_alias__));

/* Make `view`, just made by `nts_view_new`, an instance of a class extending a
 * typed array, whose descriptor is `descriptor` (`hir::OpKind::ViewOfClass`).
 * A null view -- an allocation that failed, which the caller tests next -- is
 * left alone. The LLVM backend calls this; C writes the descriptor inline. */
void nts_view_make_instance(NtsView *view, const NtsDescriptor *descriptor);

/* A view over the same bytes: no copy, and mutations are visible through both.
 * The difference between this and `slice` is the whole point of a view. */
NTS_ALLOCATES_OR_NULL NtsView *nts_view_subarray(const NtsView *view,
                                                 double from, double to);

/* A new buffer holding a copy, and a view onto it. Isolated by specification,
 * which is why it cannot share the backing. */
NTS_ALLOCATES_OR_NULL NtsView *nts_view_slice(const NtsView *view, double from,
                                              double to);

/* `count` elements of zero in a new buffer, as a view of `view`'s kind and
 * class: what `map` and `filter` fill, JavaScript's species. */
NTS_ALLOCATES_OR_NULL NtsView *nts_view_like(const NtsView *view, double count);

/* `sort()` with no comparator, in place: by the elements' values, `-0` before
 * `+0` and every NaN last. It runs no code of the program's. */
void nts_view_sort(NtsView *view);

/* `bytesFrom(bytes, length)` in `c:memory`: `length` BYTES at `bytes` -- a
 * count of bytes, not of elements, since the view is a `Uint8Array` and the
 * two are one number only there -- copied into a new buffer and a
 * `Uint8Array` onto it, both the program's. The pointer is neither kept nor
 * freed. NULL with a length of 0 is an empty array, which is what a C API
 * handing back "no bytes" usually means; NULL with any other length ends the
 * process, since a length with nothing behind it is a broken promise and not
 * an absence. */
NTS_ALLOCATES_OR_NULL NtsView *nts_view_from_bytes(const void *bytes,
                                                   double length);
/* The same for elements of any kind: `count` elements of `kind`
 * (`NTS_ELEMENT_*`) at `elements`, copied into a new buffer and a typed array
 * of that kind onto it. The pointer is neither kept nor freed, and NULL with a
 * count of 0 is an empty array. */
NTS_ALLOCATES_OR_NULL NtsView *
nts_view_from_elements(const void *elements, double count, double kind);

/* `set` and `copyWithin`, the two operations whose entire difficulty is that
 * source and destination can be the same storage.
 *
 * `copyWithin(2, 0, 5)` on eight bytes reads what it has already written, so
 * the copy is `memmove` -- a forward loop is right on every non-overlapping
 * range and wrong on every overlapping one.
 *
 * `set` is worse by a level: two views over one buffer can overlap at
 * *different element widths*, so a `Uint16Array` written from a `Uint16Array`
 * over the same bytes reads elements it has just written. The source is
 * snapshotted when the two share a buffer. */
void nts_view_copy_within(NtsView *view, double target, double from, double to);
/* `fill(value, start, end)` on a typed array.
 *
 * The element write is `nts_view_put`'s, once per slot rather than a `memset`:
 * the value is narrowed to the view's element type by the same conversion an
 * ordinary store uses, and a `memset` would only be right for the one-byte
 * kinds. Correctness first here -- the callers in this tree fill a decoder's
 * four-byte scratch buffer, and none of them is a hot loop.
 *
 * `Buffer.alloc` is what wanted it: `alloc` calls `Buffer#fill`, which calls
 * this, and `StringDecoder#constructor` calls `alloc`. One missing method held
 * a whole module's class. */
void nts_view_fill(NtsView *view, double value, double from, double to);

/* An erased value as a number, with a fallback for `undefined` and `null`.
 *
 * `subarray(start?: number, end?: number)` forwarding its optionals to
 * `super.subarray(start, end)` is the shape: an optional parameter is erased
 * here, and unerasing it to a double reads the payload -- which for `undefined`
 * is zero, indistinguishable from an explicit `0`. `end` defaults to the
 * length, so the two are not the same answer.
 *
 * A branch in the lowering would need a merge whose type is not the call
 * node's, so the decision is made here where the tag already is. NaN for
 * anything else, which every clamp in this file treats as absent. */
NTS_READS_ONLY double nts_value_number_or(NtsValue value, double fallback);
void nts_view_set(NtsView *view, const NtsView *source, double offset);
/* A view over the whole of what remains, which shortens when the buffer does.
 */
NTS_ALLOCATES_OR_NULL NtsDataView *nts_dataview_over(NtsBuffer *buffer,
                                                     double byte_offset);
/* A view of a fixed length, which does not. */
NTS_ALLOCATES_OR_NULL NtsDataView *
nts_dataview_part(NtsBuffer *buffer, double byte_offset, double byte_length);

/* The buffer, RETAINED, and not `NTS_READS_ONLY` -- see `nts_view_buffer`
 * for both halves of why. `examples/data-view`'s `sameBuffer` is the case:
 * `new DataView(view.buffer)` released a buffer it had never been given
 * ownership of, and the second view read freed memory. Only the
 * reference-counting lane could see it. */
NtsBuffer *nts_dataview_buffer(const NtsDataView *view);
/* The specification's `IsViewOutOfBounds`: the buffer is detached, a
 * fixed-length view's extent runs past the buffer as it is now, or a tracking
 * view starts past its end. Every `DataView` property and accessor throws a
 * `TypeError` where this holds, and the lowering raises it before it asks any
 * helper below, so those are total and stop for nothing.
 *
 * A test, not a latch: the buffer can grow back. `pure` is sound because the
 * only writers of the answer, `nts_buffer_resize` and `nts_buffer_transfer`,
 * are not, so no optimiser carries a result across either. */
NTS_READS_ONLY bool nts_dataview_out_of_bounds(const NtsDataView *view);
NTS_READS_ONLY double nts_dataview_byte_offset(const NtsDataView *view);
/* Computed, not stored: a tracking view over a buffer that has shrunk reports
 * what is left. Zero for a view `nts_dataview_out_of_bounds` answers true for,
 * which the lowering never asks. */
NTS_READS_ONLY double nts_dataview_byte_length(const NtsDataView *view);

/* Every accessor. The width and the signedness are in the *name* rather than in
 * the type, which is the whole of what makes a `DataView` different from a
 * typed array: one type, sixteen operations.
 *
 * `little_endian` has no default here -- the lowering supplies `false` when the
 * argument is absent, because that is where the language's default lives. */
/* No `little_endian` on the one-byte accessors: a single byte has no byte
 * order and the language's own signatures do not take one. */
NTS_READS_ONLY double nts_dataview_get_int8(const NtsDataView *view, double at);
NTS_READS_ONLY double nts_dataview_get_uint8(const NtsDataView *view,
                                             double at);
NTS_READS_ONLY double nts_dataview_get_int16(const NtsDataView *view, double at,
                                             bool little_endian);
NTS_READS_ONLY double nts_dataview_get_uint16(const NtsDataView *view,
                                              double at, bool little_endian);
NTS_READS_ONLY double nts_dataview_get_int32(const NtsDataView *view, double at,
                                             bool little_endian);
NTS_READS_ONLY double nts_dataview_get_uint32(const NtsDataView *view,
                                              double at, bool little_endian);
NTS_READS_ONLY double nts_dataview_get_float32(const NtsDataView *view,
                                               double at, bool little_endian);
NTS_READS_ONLY double nts_dataview_get_float64(const NtsDataView *view,
                                               double at, bool little_endian);

void nts_dataview_set_int8(NtsDataView *view, double at, double value);
void nts_dataview_set_uint8(NtsDataView *view, double at, double value);
void nts_dataview_set_int16(NtsDataView *view, double at, double value,
                            bool little_endian);
void nts_dataview_set_uint16(NtsDataView *view, double at, double value,
                             bool little_endian);
void nts_dataview_set_int32(NtsDataView *view, double at, double value,
                            bool little_endian);
void nts_dataview_set_uint32(NtsDataView *view, double at, double value,
                             bool little_endian);
void nts_dataview_set_float32(NtsDataView *view, double at, double value,
                              bool little_endian);
void nts_dataview_set_float64(NtsDataView *view, double at, double value,
                              bool little_endian);

/* The bigint pair, whose element is 64 bits where a bigint is 128.
 *
 * A read sign-extends into the high half or zero-fills it -- that is the whole
 * difference between the two -- and a write keeps the low half either way, so
 * the two stores are identical and only the reads differ. */
NTS_READS_ONLY __int128 nts_dataview_get_bigint64(const NtsDataView *view,
                                                  double at,
                                                  bool little_endian);
NTS_READS_ONLY __int128 nts_dataview_get_biguint64(const NtsDataView *view,
                                                   double at,
                                                   bool little_endian);
void nts_dataview_set_bigint64(NtsDataView *view, double at, __int128 value,
                               bool little_endian);
void nts_dataview_set_biguint64(NtsDataView *view, double at, __int128 value,
                                bool little_endian);

/* `a + b`, or the refused string past the language's limit
 * (`NTS_STRING_LIMIT`): not an allocator's answer, which no other pointer
 * could equal, since the refused string is one every caller can name. */
NtsString *nts_concat(const NtsString *a, const NtsString *b);
bool nts_string_eq(const NtsString *a, const NtsString *b);
/* Storage bits 0 and 1 prove inline units for a and b respectively. */
bool nts_string_eq_storage(const NtsString *a, const NtsString *b,
                           uint32_t inline_operands);
int nts_string_cmp_storage(const NtsString *a, const NtsString *b,
                           uint32_t inline_operands);

/* A closed list of property names, laid out so that a key's bytes are read once
 * (`nts_codegen_common::key_names`). `slots` is an open-addressed table of the
 * names stored one byte a unit: `head` and `tail` are the first and the last
 * bytes `nts_key_bytes` reads, which with the length are the whole of a name of
 * up to 16 units. A slot no name is in has a length no string has and the
 * position -1. `names` is every name in order. */
typedef struct NtsKeySlot {
  const NtsString *name;
  uint64_t head, tail;
  uint32_t length;
  int32_t position;
} NtsKeySlot;

typedef struct NtsKeyNames {
  const NtsString *const *names;
  const NtsKeySlot *slots;
  uint64_t multiplier;
  uint32_t count, shift;
} NtsKeyNames;

#define NTS_KEY_SLOT_EMPTY 0xffffffffu
/* The longest list compared by address before anything of the key is read. */
#define NTS_KEY_NAMES_FEW 4u

/* Which of the names `key` is, or -1. */
int32_t nts_key_index(const NtsString *key, const NtsKeyNames *names);

/* Relational comparison, as `memcmp` reports it: negative, zero or positive.
 *
 * The four operators `<` `<=` `>` `>=` are this answer against zero, which is
 * one rule written once rather than four. `!(a > b)` is `a <= b` here because
 * neither side can be absent -- the reasoning that does *not* survive on
 * doubles, where NaN makes both false at once.
 *
 * Not `strcmp` and not `memcmp` on the storage, for two independent reasons.
 * A narrow string holds one byte per code unit and a wide one holds two, so a
 * mixed pair compares a byte against a `uint16_t` and the bytes are not
 * comparable at all. And the language orders by UTF-16 **code unit**, so above
 * the BMP the answer differs from code-point order: `"\u{1F600}"` leads with
 * the surrogate 0xD83D, which is below 0xFFFD, so it sorts *before* it even
 * though its code point is far above.
 */
int nts_string_cmp(const NtsString *a, const NtsString *b);

/* String methods.
 *
 * Every one of these is defined over UTF-16 code units, which is what a
 * `NtsString` holds and what JavaScript means by a string's contents, so each
 * is the operation the specification describes rather than an approximation of
 * it.
 *
 * `toUpperCase`, `toLowerCase` and `trim` are deliberately absent. All three
 * are defined over Unicode rather than over ASCII, and an ASCII version would
 * be right for most inputs and quietly wrong for the rest.
 *
 * Indices arrive as doubles because that is what a JavaScript number is, and
 * each function does its own clamping -- `ToIntegerOrInfinity` then a clamp to
 * the length, which is what the specification says and what makes `s.slice(-2)`
 * mean the last two. A caller that passes `INFINITY` means "to the end", which
 * is how an omitted trailing argument reaches here. */
/* A function that reads memory and does nothing else.
 *
 * Not decoration. `text.indexOf("brown")` inside a loop is loop-invariant, and
 * a C compiler may only hoist it if it knows the call has no side effects --
 * which it cannot know from a declaration alone. Without this every search runs
 * once per iteration; the hand-written C++ reference gets the same hoist for
 * free because `std::string_view::find` is defined where the compiler can see
 * it.
 *
 * `pure` rather than `const`: these read through their pointers, so two calls
 * are only equal while the memory between them is unchanged, which is exactly
 * what `pure` promises. */
/* Defined at the top of this header; see there for why it is `pure`. */

/* Kept out of its caller. For a cold path inside a hot one -- growing an array
 * inside an append -- where inlining puts the rare half's code in the common
 * half's way. */
#if defined(__GNUC__) || defined(__clang__)
#define NTS_NOINLINE __attribute__((noinline))
#else
#define NTS_NOINLINE
#endif

/* `new Map()` and `new Set()`. `kind` is one of `NTS_KEY_*`, a double because
 * that is how this ABI passes a number the compiler knew all along. */
NTS_ALLOCATES NtsMap *nts_map_new(double kind);
/* The f64 constructor and value accessors share a physical column. The
 * ordinary value accessors and record-copy writers use tagged columns.
 * Membership, cursor stepping and key reads work with either layout. */
NTS_ALLOCATES NtsMap *nts_map_new_f64(double kind);
NTS_ALLOCATES NtsMap *nts_set_new(double kind);
/* A Set of raw doubles (`NTS_SET_F64`), with the accessors below. It takes
 * the kind the tagged Set it replaces was given, and keeps `NTS_KEY_NUMBER`
 * whatever that was: a `Set<unknown>` whose every writer adds a number is a
 * Set of numbers. */
NTS_ALLOCATES NtsMap *nts_set_new_f64(double kind);
/* A table, which is a map's storage under a type of its own: see
 * `nts_desc_table`. */
NTS_ALLOCATES NtsMap *nts_table_new(double kind);
/* An open receiver's record-key membership: -1 when it is not a record,
 * otherwise 0 or 1 from the same lookup as `nts_map_has`. The caller has
 * already applied ToPropertyKey; key is a string or a symbol. No values are
 * read, so a table's value storage does not affect the answer. A string key
 * can acquire its hash and exact content facts during the lookup. */
int32_t nts_table_membership(NtsValue receiver, NtsValue key);
/* # The kind a keyed call names
 *
 * Every helper here that takes a key ends with `kind`, one of `NTS_KEY_*`: the
 * kind of key the call was written against, which the compiler fixed from the
 * call's own static type (`hir::tables`). It is a promise about the key -- a
 * `NTS_KEY_STRING` call's key is a string -- so where it equals the table's
 * own kind the call hashes and compares with it as a constant, which after
 * inlining leaves no dispatch on the kind and no tag read. Where it does not,
 * a view widened the key type (`Map<string, number>` as `Map<unknown,
 * unknown>`), and the call asks the key whether it fits the table
 * (`nts_map_fits`), widening the table on a write. A caller that cannot
 * promise anything passes `NTS_KEY_ERASED`.
 *
 * The tagged `get` and the cursor's tagged key and value reads call
 * `nts_value_retain` on what they return, so a reference comes back *owned*.
 * `pure` promises the call can be elided when its result is already available
 * -- and eliding an ownership acquisition loses a count. Clang at `-O2` does
 * exactly that across translation units: two identical owned reads become one
 * retain, and releasing both credits ends one below where it started. That the
 * table does not change is not the question; the count is a memory effect.
 *
 * A keyed read can settle the lookup string, recording its hash and exact
 * content facts in the key header. An Objective-C table can also call its
 * host's hash and equality methods. Iterating with `next` is read-only. */
NtsValue nts_map_get(const NtsMap *map, NtsValue key, uint32_t kind);
NtsOptionalF64 nts_map_get_f64(const NtsMap *map, NtsValue key, uint32_t kind);
bool nts_map_has(const NtsMap *map, NtsValue key, uint32_t kind);
/* Returns the collection, which is what `set` and `add` evaluate to. */
NtsMap *nts_map_set(NtsMap *map, NtsValue key, NtsValue value, uint32_t kind);
NtsMap *nts_map_set_f64(NtsMap *map, NtsValue key, double value, uint32_t kind);
NtsMap *nts_set_add(NtsMap *map, NtsValue key, uint32_t kind);
/* A key read and then written, looked up once (`hir::entries`).
 *
 * `nts_map_entry` hashes the key and probes, and answers an entry: the table's
 * generation in the high half and, in the low, the entry position of a hit
 * or the complemented insertion slot of a miss. `entry_get` and `entry_set`
 * also take the key. If the generation has moved, the helper does exactly
 * what `nts_map_get` or
 * `nts_map_set` would. So an entry is a hint and never a promise, and a backend
 * without these reads them as the two plain calls.
 *
 * What no generation can check is that the entry came from this table, for
 * this key: the compiler pairs the three only on one table value and one key
 * value, with nothing between them that writes. Not read-only: the entry is a
 * reading of the table's shape, which the next insertion changes. */
uint64_t nts_map_entry(const NtsMap *map, NtsValue key, uint32_t kind);
NtsValue nts_map_entry_get(const NtsMap *map, uint64_t entry, NtsValue key,
                           uint32_t kind);
NtsMap *nts_map_entry_set(NtsMap *map, uint64_t entry, NtsValue key,
                          NtsValue value, uint32_t kind);
NtsOptionalF64 nts_map_entry_get_f64(const NtsMap *map, uint64_t entry,
                                     NtsValue key, uint32_t kind);
NtsMap *nts_map_entry_set_f64(NtsMap *map, uint64_t entry, NtsValue key,
                              double value, uint32_t kind);
/* Pack the normalized start and length of source.substring(from, to). The
 * paired entry keeps its hash alongside the token. The source must have
 * immutable units and stay alive through the last call using the range.
 * A paired set materializes a key only on insertion, using a copy or a
 * retained slice under the string retention policy. The caller may release
 * its source reference after the call. Shared backing stays immutable for
 * the lifetime of the key. */
uint64_t nts_str_substring_range(const NtsString *source, double from,
                                 double to);
NTS_MAP_HASH_TYPE nts_str_substring_hash(const NtsString *source,
                                         uint64_t range);
NtsValue nts_map_get_substring(const NtsMap *map, const NtsString *source,
                               uint64_t range);
NtsOptionalF64 nts_map_get_substring_f64(const NtsMap *map,
                                         const NtsString *source,
                                         uint64_t range);
bool nts_map_has_substring(const NtsMap *map, const NtsString *source,
                           uint64_t range);
uint64_t nts_map_entry_substring(const NtsMap *map, const NtsString *source,
                                 uint64_t range, NTS_MAP_HASH_TYPE hash);
NtsValue nts_map_entry_get_substring(const NtsMap *map, uint64_t entry,
                                     const NtsString *source, uint64_t range,
                                     NTS_MAP_HASH_TYPE hash);
NtsOptionalF64 nts_map_entry_get_substring_f64(const NtsMap *map,
                                               uint64_t entry,
                                               const NtsString *source,
                                               uint64_t range,
                                               NTS_MAP_HASH_TYPE hash);
/* Keep the hash last so a SysV tagged value still fits in registers. */
NtsMap *nts_map_entry_set_substring(NtsMap *map, uint64_t entry,
                                    const NtsString *source, uint64_t range,
                                    NtsValue value, NTS_MAP_HASH_TYPE hash);
NtsMap *nts_map_entry_set_substring_f64(NtsMap *map, uint64_t entry,
                                        const NtsString *source, uint64_t range,
                                        double value, NTS_MAP_HASH_TYPE hash);
bool nts_map_delete(NtsMap *map, NtsValue key, uint32_t kind);
void nts_map_clear(NtsMap *map);

/* Walking a table: a cursor, not an iterator object.
 *
 * `nts_map_next` returns the next live entry at or after `from`, or -1 --
 * also for a negative `from`. It re-reads the table every call, which is what
 * makes an entry appended during a walk visible to it and one deleted ahead of
 * the cursor invisible -- both of which node does and neither of which a
 * snapshot would. The whole of the iteration state is therefore one number, so
 * the loop that carries it allocates nothing and specializes like any other
 * counter.
 *
 * **The number is an `int32_t`, below `NTS_MAX_LENGTH`.** An entry keeps its
 * index for the table's life -- holes stay, `clear` does not reset `used` --
 * so the cursor is absolute. The index's slot limit bounds entry capacity
 * below `NTS_MAX_LENGTH`, and `at + 1` is an `int32` as well, which is what
 * `hir::flow`'s fact for `nts_map_next` states and every backend's loop over a
 * table relies on. It was a `double` that every walk converted three times a
 * step on the JVM and Wasm. */
NTS_READS_ONLY int32_t nts_map_next(const NtsMap *map, int32_t from);
NtsValue nts_map_key_at(const NtsMap *map, int32_t at);
NtsValue nts_map_value_at(const NtsMap *map, int32_t at);
NTS_READS_ONLY double nts_map_value_at_f64(const NtsMap *map, int32_t at);
/* A raw Set's own operations, in place of `nts_set_add`, `nts_map_has`,
 * `nts_map_delete` and the cursor's `nts_map_key_at`.
 *
 * Every key is a double: the compiler selects `NTS_SET_F64` only where every
 * writer and every probe of the table passes a number (`hir::tables::layout`),
 * so none takes a kind, reads a tag or counts anything. `add` stores -0 as +0
 * (`Set.prototype.add` step 4), and membership is SameValueZero, so every NaN
 * is one element. `nts_map_next`, `nts_map_clear`, the size and
 * `nts_map_keys_into` serve either key layout; the tagged key helpers do not,
 * and stop by name on a raw Set under `NTS_POISON`. */
NtsMap *nts_set_add_f64(NtsMap *set, double key);
NTS_READS_ONLY bool nts_set_has_f64(const NtsMap *set, double key);
bool nts_set_delete_f64(NtsMap *set, double key);
NTS_READS_ONLY double nts_set_key_at_f64(const NtsMap *set, int32_t at);
/* A copy of a string-keyed table, in insertion order and with the source's
 * hash. `{ ...table }` and the object-literal spread. */
NTS_ALLOCATES NtsMap *nts_map_copy(const NtsMap *map);
/* `Object.assign(target, source)` between two tables: every entry of `source`
 * written into `target`, in insertion order, and `target` answered back because
 * that is what the expression evaluates to.
 *
 * The same loop `nts_map_copy` runs, against a table that already exists rather
 * than a new one -- which is the whole difference between a spread and an
 * assign. `nts_map_set` retains what it stores and the source keeps its own
 * count, exactly as in the copy beside it.
 *
 * **The answer is the argument, unretained**, which is why this name is in
 * `own::RUNTIME_HANDS_BACK`: the counting pass releases every reference a call
 * hands it, and without that row the target was released twice -- once for the
 * call's result and once for the binding that already held it -- and the second
 * read of the table was a use-after-free. Retaining here instead would balance
 * it and leak one count per assign, which is the same fact recorded in two
 * places disagreeing.
 *
 * Later entries win, because that is the order `Object.assign` specifies and
 * the order this loop writes in. */
NtsMap *nts_map_extend(NtsMap *target, const NtsMap *source);
/* `Object.keys` of one, as an array of the keys it holds. */
NTS_ALLOCATES NtsArray *nts_map_keys_str(const NtsMap *map);
/* A table's keys, or its values, copied into `out` in one call:
 * `Array.from(set)`, `[...map.keys()]`, `Array.from(map.values())` and the rest
 * patterns over them, which walked the table entry by entry through
 * `nts_map_next` and `nts_map_key_at` -- a call pair per element that was half
 * of `Array.from`'s time on C.
 *
 * The contract every backend keeps for these two:
 *   - `out` is fresh, allocated by the caller at the table's live count (its
 *     `header.length`) immediately before the call;
 *   - its slots `[0, live)` take the live entries in entry order, holes
 *     skipped, each converted to `out`'s element kind and retained where it
 *     holds a reference; nothing else is written;
 *   - a Set's values are its keys, as `set.values()` says, so `values_into`
 *     of a Set copies its keys.
 * The compiler emits them only where `out`'s element type is the table's own
 * key or value type, or erased, so the conversion never narrows. */
void nts_map_keys_into(const NtsMap *map, NtsArray *out);
void nts_map_values_into(const NtsMap *map, NtsArray *out);

/* How many code units the code point at `at` occupies: 2 for a surrogate pair
 * and 1 otherwise. A string iterates by code point, so this is the step. */
NTS_READS_ONLY double nts_str_point_width(const NtsString *s, double at);

NTS_READS_ONLY double nts_str_code_point_at(const NtsString *s, double at);
/* The same search, from somewhere other than the start. */
NTS_READS_ONLY double
nts_str_index_of_from(const NtsString *s, const NtsString *needle, double from);
NTS_READS_ONLY double nts_str_index_of(const NtsString *s,
                                       const NtsString *needle);
NTS_READS_ONLY double nts_str_last_index_of(const NtsString *s,
                                            const NtsString *needle);
NTS_READS_ONLY double nts_str_last_index_of_from(const NtsString *s,
                                                 const NtsString *needle,
                                                 double from);
NTS_READS_ONLY bool nts_str_includes(const NtsString *s,
                                     const NtsString *needle);
NTS_READS_ONLY bool nts_str_includes_from(const NtsString *s,
                                          const NtsString *needle, double from);
NTS_READS_ONLY bool nts_str_starts_with(const NtsString *s,
                                        const NtsString *needle);
NTS_READS_ONLY bool nts_str_starts_with_at(const NtsString *s,
                                           const NtsString *needle, double at);
NTS_READS_ONLY bool nts_str_ends_with(const NtsString *s,
                                      const NtsString *needle);
NTS_READS_ONLY bool nts_str_ends_with_at(const NtsString *s,
                                         const NtsString *needle, double at);
NtsString *nts_str_char_at(const NtsString *s, double at);
NtsString *nts_str_repeat(const NtsString *s, double times);
/* `Number(s)`: ECMAScript StringToNumber, which is not `strtod`.
 *
 * C accepts `inf`, `nan` and hexadecimal floats that JavaScript does not, and
 * JavaScript accepts `0b`, `0o` and a leading `.` that C does not. An empty or
 * all-whitespace string is +0, and anything that is not a complete literal is
 * NaN -- there is no prefix parse here, which is what separates this from
 * `parseFloat`. */
double nts_str_to_number(const NtsString *s);

/* `parseInt(string, radix)`.
 *
 * Not `nts_str_to_number` with a radix bolted on: the two disagree about almost
 * everything at the edges. `Number("")` is 0 and `parseInt("")` is NaN;
 * `Number("12abc")` is NaN and `parseInt("12abc")` is 12; `Number` accepts
 * `0b`/`0o` prefixes, exponents and a trailing `.5`, and `parseInt` accepts
 * none of them. It stops at the first character the radix does not admit, which
 * is the whole of what makes it different.
 *
 * A radix of 0 means "decide from the text": `0x`/`0X` gives 16 and everything
 * else 10. A radix of 16 skips the prefix if it is there. Outside 2..36 the
 * answer is NaN, and so is a string with no digits at all after the sign.
 *
 * The value is accumulated as a double rather than an integer, which is what
 * the specification's "mathematical value" comes to for anything past 2^53 --
 * `parseInt("9007199254740993")` is 9007199254740992 in node too.
 *
 * One measured divergence, and it is the last bit. Node computes the exact
 * integer and rounds once; this rounds at every multiply-add, so a very long
 * string in a radix that is not a power of two can differ by a ULP:
 *
 *     parseInt("9007199254740993", 36)
 *     nts   1.989698611603181e+24
 *     node  1.9896986116031807e+24
 *
 * 278 of 279 cases agree, over thirty-one strings and nine radixes including
 * every edge this file has a comment about. Closing the last one needs an exact
 * accumulator -- the value is past 2^80, so neither `uint64_t` nor a long
 * double reaches it -- and no call site in this tree parses a sixteen-digit
 * base-36 number. Named rather than hidden. */
/* The caller applies ToNumber and ToInt32 before this integer ABI. */
double nts_parse_int(const NtsString *s, int32_t base);
double nts_parse_float(const NtsString *s);
/* `NULL` is a `URIError`; a runtime function here cannot throw, so the
 * lowering raises it. `component` picks between the pair. */
NtsString *nts_decode_uri(const NtsString *s, double component);
NtsString *nts_encode_uri(const NtsString *s, double component);

/* Implicit ToNumber over the primitive tags a value carries.
 *
 * A reference answers NaN, which is right for a plain object and not the whole
 * rule -- ToNumber of an object is ToPrimitive, and `Number([5])` is 5. The
 * lowering admits primitives by source type, or by a builtin argument's tag
 * guard. That guard throws for Symbol/BigInt and stops object conversions by
 * name before this helper.
 *
 * A bigint ends the program by name: implicit ToNumber of one is a TypeError,
 * which nothing here can throw. It remains a second net behind the guard. So
 * this is **not** `NTS_READS_ONLY`: `pure` lets a compiler delete a call
 * whose result is unused and treats it as one that returns (clang spells it
 * `willreturn`), and either would drop or misplace the abort. */
double nts_value_to_number(NtsValue value);
/* The explicit Number() conversion additionally permits bigint, so it never
 * reaches the abort above and keeps `NTS_READS_ONLY`. */
NTS_READS_ONLY double nts_value_to_number_explicit(NtsValue value);

/* The languages whose letters change case by rules of their own, for
 * `toLocaleLowerCase` and `toLocaleUpperCase` (nts_unicode.h): Azerbaijani and
 * Turkish, Lithuanian, and Greek. NTS_CASING_ROOT is every other language, and
 * the mappings `toLowerCase` and `toUpperCase` apply. */
enum {
  NTS_CASING_ROOT = 0,
  NTS_CASING_TURKIC = 1,
  NTS_CASING_LITHUANIAN = 2,
  NTS_CASING_GREEK = 3
};

/* The casing of a locale's language: one of the above, or -1 for a tag that is
 * not a well-formed one, which the lowering makes a RangeError. */
NTS_READS_ONLY double nts_casing_of_locale(const NtsString *tag);
/* The casing of the host's own locale, which an omitted one means. */
double nts_casing_of_host(void);

NtsString *nts_str_trim(const NtsString *s);
/* `padStart` and `padEnd`. The pad is never empty here: an omitted one is the
 * single space the specification gives it, supplied by the lowering so that
 * this has one signature rather than two. */
NtsString *nts_str_pad_start(const NtsString *s, double target,
                             const NtsString *pad);
NtsString *nts_str_pad_end(const NtsString *s, double target,
                           const NtsString *pad);
/* ES2024's pair, and the only two string members about surrogates rather than
 * about characters. Reachable because the fixtures target ESNext: they were
 * written once against an ES2022 target, could not be named by any program the
 * compiler accepted, and were taken out again. */
bool nts_str_is_well_formed(const NtsString *s);
NtsString *nts_str_to_well_formed(const NtsString *s);

NtsString *nts_str_trim_start(const NtsString *s);
NtsString *nts_str_trim_end(const NtsString *s);
/* An array of the pieces, which owns each of them. */
NtsArray *nts_str_split(const NtsString *s, const NtsString *sep);
NtsString *nts_str_slice(const NtsString *s, double from, double to);
NtsString *nts_str_substring(const NtsString *s, double from, double to);

/* The same four, building into storage the caller supplies.
 *
 * A tokenizer's substrings are the shape this is for: made, read, and dropped
 * without ever being stored or returned. The compiler proves that -- the same
 * escape analysis that keeps an object in the frame -- and proves a bound on
 * the length, so the frame can hold one and the allocator is never called.
 *
 * `into` is `NTS_FRAME_STRING(n)`'s header, and the result is `NTS_IMMORTAL`,
 * so the release the counting pass emits for it is a no-op. Passing `NULL` is
 * the heap, which is what the four functions above do.
 *
 * The result *may be shorter* than the storage. That is the point of a bound:
 * `text.substring(start, i)` has no length until it runs, and what the compiler
 * knows is that it cannot exceed the string it came from. */
NtsString *nts_str_char_at_into(NtsHeader *into, const NtsString *s, double at);
/* `s[i]`: one unit, and a checked index. See the note beside the definition for
 * why this is not `charAt`. */
NtsString *nts_str_at(const NtsString *s, double at);
/* `s.at(i)`: the one-unit string there, or NULL for `undefined`. A negative
 * index counts from the end, which is what separates this from `charAt`.
 *
 * `NTS_ALLOCATES_OR_NULL` and not `NTS_ALLOCATES`, for the reason that macro
 * gives two screens up: `returns_nonnull` is a promise to the optimiser, and a
 * caller's null check is dead code the moment it is made. This returns null on
 * purpose, and the `?? ` around it is the check that must survive. `-Werror`
 * catches the mistake at the `return NULL` -- which is the loud half; the quiet
 * half is a null test compiled away and an `undefined` that never arrives. */
NTS_ALLOCATES_OR_NULL NtsString *nts_str_relative_at(const NtsString *s,
                                                     double at);
NtsString *nts_str_at_into(NtsHeader *into, const NtsString *s, double at);
NtsString *nts_str_slice_into(NtsHeader *into, const NtsString *s, double from,
                              double to);
NtsString *nts_str_substring_general(NtsHeader *into, const NtsString *s,
                                     double from, double to);
NtsString *nts_concat_into(NtsHeader *into, const NtsString *a,
                           const NtsString *b);

/* `a + b` where the caller is handing over its reference to `a`.
 *
 * **Consuming**, like `nts_array_push_ref`: the caller owes a reference and the
 * one it was holding moves in, so it emits no release. `own::consumes` records
 * that, and `rc` only rewrites a `nts_concat` into this where the ownership
 * answer says the left side is owned and dies at the call.
 *
 * Whether it writes in place is decided *here*, at run time, by the count. A
 * static proof of uniqueness is not enough on its own -- the string may have
 * been stored somewhere earlier -- and the check is one load and one compare
 * against a word already in cache. Not unique, immortal, too narrow for what is
 * arriving, or out of room: allocate, copy both, release the old one. */
NtsString *nts_str_append(NtsString *a, const NtsString *b);

/* `a + b` as a fresh string with room: `nts_str_append`'s non-consuming twin,
 * as `nts_str_concat_number` is `nts_str_append_number`'s. `rc` calls it for
 * the first link of a chain whose answer only an append that takes it over
 * reads -- `name + ":"` in `${name}:${id}` -- so the appends after it write
 * in place. `nts_concat`'s exact-size string made the first of them grow it:
 * a second allocation, and a second copy of everything before it. Never for
 * a string kept, returned or read twice, which would keep the room too. */
NtsString *nts_str_concat_grown(const NtsString *a, const NtsString *b);

/* `a + String(n)`, `a + s[at]`, `a + s.charAt(at)`,
 * `a + String.fromCharCode(code)` and `a + s.slice(from, to)`, appended
 * without making the string on the right. `nts_str_append_*` is
 * **consuming** `a` and grows it as `nts_str_append` does: in place where the
 * count says nobody else holds it and it has room, else a grown copy.
 * `nts_str_concat_*` leaves `a` alone and answers a fresh string, as
 * `nts_concat` does; `rc` picks it where `a` survives the append.
 * `_at` stops out of range, as `nts_str_at` does; the others keep their
 * method's rules. */
NtsString *nts_str_append_number(NtsString *a, double n);
NtsString *nts_str_concat_number(const NtsString *a, double n);
NtsString *nts_str_append_at(NtsString *a, const NtsString *s, double at);
NtsString *nts_str_concat_at(const NtsString *a, const NtsString *s, double at);
NtsString *nts_str_append_char_at(NtsString *a, const NtsString *s, double at);
NtsString *nts_str_concat_char_at(const NtsString *a, const NtsString *s,
                                  double at);
NtsString *nts_str_append_char_code(NtsString *a, double code);
NtsString *nts_str_concat_char_code(const NtsString *a, double code);
NtsString *nts_str_append_slice(NtsString *a, const NtsString *s, double from,
                                double to);
NtsString *nts_str_concat_slice(const NtsString *a, const NtsString *s,
                                double from, double to);

/* 25.5.4.3 `QuoteJSONString`: `s` in double quotes, with Table 78's seven
 * escapes, `\u00XX` for every other control character and `\uXXXX` for a
 * surrogate with no partner. `nts_json_first_escape` answers the first unit at
 * or after `from` that needs an escape, or -1 when none does; `from` is an
 * index, a whole number from 0 to the length. Both are what
 * `runtime/web-platform/src/json/text.ts` calls where the target provides them
 * (`quoteJSONString`, `firstEscapeIndex`), and that file is their
 * specification. `nts_str_append_json_quoted` appends the quoted form without
 * making it, by `nts_str_append_*`'s rules, and `nts_str_concat_json_quoted`
 * is its non-consuming twin.
 *
 * `nts_json_first_escape` is not `NTS_READS_ONLY`: the scan records what it
 * proved in `s`'s flags and proved prefix (`nts_str_proved`), so a fact read
 * after the call must not be folded with one before it. It stores nothing
 * else, which `hir::runtime::records_string_facts` says for the compiler. */
NTS_ALLOCATES NtsString *nts_json_quote(const NtsString *s);
double nts_json_first_escape(const NtsString *s, double from);
NtsString *nts_str_append_json_quoted(NtsString *a, const NtsString *s);
NtsString *nts_str_concat_json_quoted(const NtsString *a, const NtsString *s);

/* `text`, compact JSON, with `gap` at every level: a line per element, and a
 * space after a colon. The refused string past `limit`. */
NtsString *nts_json_indent(const NtsString *text, const NtsString *gap,
                           uint32_t limit);

/* `JSON.parse(text) as T`: the scan and the reads a reader the compiler
 * generates for `T` makes (`hir/lower/json_parse.rs`). Defined in
 * `nts_json.c`, a translation unit only a program that parses links, except
 * `nts_json_number`, which is ffc's and so `nts_runtime.c`'s.
 *
 * - `nts_json_tape`: the whole text checked and indexed, as `nts_json.c`'s
 *   comment lays the tape out; a text that is not JSON answers a tape whose
 *   first element is 0, and `nts_json_syntax_message` is then V8's message
 *   for its first error, word for word.
 * - `nts_json_key_index`: which of `keys` the key entry `at` is, or -1.
 *   `keys` is each key as one unit of its length and then its units; `hint`
 *   is the one to try first.
 * - `nts_json_string`, `nts_json_number`: the value at entry `at`.
 * - `nts_json_mismatch`, `nts_json_missing`, `nts_json_refused_key`: a
 *   `TypeError`'s message, the entry's JSON path and what was expected there,
 *   the property its object lacks, or its key at the entry `key` and `why`
 *   that is refused. Only a failing parse asks. */
NTS_ALLOCATES NtsArray *nts_json_tape(const NtsString *text);
NTS_ALLOCATES NtsString *nts_json_syntax_message(const NtsString *text,
                                                 const NtsArray *tape);
NTS_READS_ONLY double nts_json_key_index(const NtsString *text,
                                         const NtsArray *tape, double at,
                                         const NtsString *keys, double hint);
NTS_ALLOCATES NtsString *nts_json_string(const NtsString *text,
                                         const NtsArray *tape, double at);
NTS_READS_ONLY double nts_json_number(const NtsString *text,
                                      const NtsArray *tape, double at);
NTS_ALLOCATES NtsString *nts_json_mismatch(const NtsString *text,
                                           const NtsArray *tape, double at,
                                           const NtsString *expected);
NTS_ALLOCATES NtsString *nts_json_missing(const NtsString *text,
                                          const NtsArray *tape, double at,
                                          const NtsString *key);
NTS_ALLOCATES NtsString *nts_json_refused_key(const NtsString *text,
                                              const NtsArray *tape, double at,
                                              double key, const NtsString *why);

/* Frame storage for a string of at most `units` code units.
 *
 * The slot holds the widest possible result. Its extra unit is the
 * inline string's terminating zero.
 *
 * One of these is declared per allocation *site* rather than per execution of
 * it, which is correct for exactly the reason the whole optimisation is:
 * nothing built here outlives the iteration that built it. */
#define NTS_FRAME_STRING(units)                                                \
  struct {                                                                     \
    NtsHeader header;                                                          \
    const void *data;                                                          \
    uint32_t hash;                                                             \
    uint16_t inline_units[(units) + 1];                                        \
  }

/* Named, because C++ does not define a type inside `offsetof`, and this
 * header is included by the C++ providers too. */
typedef NTS_FRAME_STRING(0) NtsFrameStringLayout;
_Static_assert(offsetof(NtsFrameStringLayout, inline_units) == NTS_STRING_UNITS,
               "frame strings share the inline string layout");

/* Build a string from UTF-8, which is how a C caller has one.
 *
 * The conversion is to UTF-16 code units, because that is what a JavaScript
 * string is and what every operation above counts. A byte sequence that is not
 * valid UTF-8 yields U+FFFD for each bad byte, which is what every decoder that
 * has to keep going does. */
/* An uninitialised string of `length` units, one-byte or two-byte as asked,
 * with room for one unit past them. The caller fills it.
 *
 * This is the allocation an in-place conversion wants: `toLowerCase` of an
 * ASCII string knows the output length and the storage width before it starts,
 * so going through `nts_str_alloc` would scan a temporary buffer to rediscover
 * both. One pass, one allocation.
 *
 * Public for the same reason `nts_str_alloc` is -- see below. */
NtsString *nts_str_raw(uint32_t length, int wide);
/* Build a string from UTF-16 code units, choosing one-byte or two-byte storage
 * by what the units actually need.
 *
 * Public because `nts_unicode.c` is a separate translation unit -- it is
 * emitted only for a program that asks for case conversion, since linking the
 * Unicode tables into every binary takes `examples/hello` from 81 KB to 162 KB.
 * Everything else it needs to read a string is already in this header. */
NtsString *nts_str_alloc(const uint16_t *units, uint32_t length);

NtsString *nts_string_from_utf8(const char *bytes, size_t length);

/* A string a host hands an export, made this runtime's: NULL when `s` is
 * NULL or already this runtime's own (its descriptor is one of this
 * runtime's two), and otherwise a copy of its code units that this runtime
 * owns, which the export releases on every way out.
 *
 * Each native library carries a runtime of its own, and a string crosses the
 * C ABI as `NtsString *`, so a host can pass one library's string to
 * another's export. A managed reference never crosses between two runtimes,
 * any more than between two environments: what a string keeps is its
 * runtime's -- its hash under that runtime's key, a literal's index into that
 * runtime's static-string table -- and its count and its allocation are that
 * runtime's to keep. Every export that takes a string asks here first.
 *
 * The test is inline, in the export: for its own runtime's string, which is
 * the string an export is almost always handed, it is a null test, a load and
 * two compares, and no call. Only another runtime's string calls out, to the
 * cold copy (`nts_string_adopt_foreign`), as the LLVM backend's export does
 * too. */
NTS_NOINLINE __attribute__((cold)) NtsString *
nts_string_adopt_foreign(const NtsString *s);
static inline NtsString *nts_string_adopt(const NtsString *s) {
  if (__builtin_expect(s == NULL || s->descriptor == &nts_desc_string1 ||
                           s->descriptor == &nts_desc_string2,
                       1)) {
    return NULL;
  }
  return nts_string_adopt_foreign(s);
}

/* Swift's bridging at an Objective-C message: a string or an array copied to
 * the Foundation object a message takes, and back. Defined by the CF host
 * (`nts_cf_host.c`), which only an Apple program links, so declared here for
 * the one table every backend reads and called only by a program that sends a
 * message.
 *
 * - `nts_nsstring_of`: an `NSString` of `string`'s contents, the caller's (+1),
 *   made from its one-byte or two-byte storage as it is. NULL for NULL.
 * - `nts_string_of_nsstring`: a string of an `NSString`'s contents, read from
 *   its eight-bit storage where it has one, and NULL for nil.
 * - `nts_nsarray_of_objects` / `_of_strings`: an `NSArray` of an array's
 *   objects, or of an `NSString` made of each string, the caller's (+1).
 * - `nts_array_fill_from_nsarray` / `_strings_`: `into`, made `CFArrayGetCount`
 *   long by the caller, filled with the `NSArray`'s objects, each retained by
 *   `into`, or with a string of each.
 * - `nts_nsdictionary_of_objects` / `_of_strings`: an `NSDictionary` of a
 *   string-keyed map's entries, each key an `NSString` and each value the
 *   object its box holds, or an `NSString` made of each string; the caller's
 *   (+1). NULL for NULL.
 * - `nts_dictionary_fill_from_nsdictionary` / `_strings_`: `keys` and
 *   `values`, each made `CFDictionaryGetCount` long by the caller, filled with
 *   a string of each key and each value -- an object `values` counts, or a
 *   string -- in the dictionary's order. */
/* A class the program writes over an Objective-C class (`class Controller
 * extends NSObject`), registered when the program loads, as Swift registers
 * one: each method's selector, its entry point -- which the compiler builds
 * over the compiled method, taking `self` and `_cmd` as the runtime passes
 * them -- and its type encoding. Defined by the CF host, like the bridging
 * below; the compiler emits one call per class, base first. */
typedef struct NtsObjcMethod {
  const char *selector;
  void (*implementation)(void);
  const char *types;
} NtsObjcMethod;
/* `make_state` is non-NULL for a class that declares fields: the program's
 * function making the object that holds them, its initializers run. The class
 * then has one ivar holding that object, made by `init` and given back by
 * `dealloc`, which the host adds; `nts_objc_state` reads it. */
void nts_objc_register_class(const char *name, const char *superclass,
                             const NtsObjcMethod *methods, uint32_t count,
                             void *(*make_state)(void));
/* The object holding the fields of `self`, an instance of a registered class
 * with fields, lent for as long as `self` lives. Made here on first use for
 * an instance that did not come through `init` -- one the platform decoded,
 * or initialised another way. */
void *nts_objc_state(void *self);
/* The object holding the fields of `instance`, an instance of a class the
 * program wrote over a GObject class and gave fields, lent for as long as
 * `instance` lives. Defined by the GObject support file (`nts_gobject.c`),
 * which only a program registering such a class links, and declared here for
 * the one table every backend reads, as `nts_objc_state` is. */
void *nts_gobject_state(void *instance);

/* A GObject a foreign call has just handed a never-free program (the HIR pass
 * `floating` inserts it only then). Without reference counting the program
 * never retains a handle, so a widget born
 * floating would belong to the first container it is put in, and be
 * finalized when that container lets go while a TypeScript name still holds
 * it: the program takes the floating reference here instead, and never gives
 * it back, as it gives back nothing else. Under counting it does nothing: the
 * program's first retain is `g_object_ref_sink` already. Defined by
 * `nts_gobject.c`, declared here beside `nts_gobject_state`. */
void nts_gobject_made(void *object);
/* That a registered class adopts `protocol` (`implements NSWindowDelegate`),
 * so `conformsToProtocol:` answers for it. A protocol no loaded image
 * mentions has no runtime object, and adopting it is skipped: nothing could
 * ask for it either. */
void nts_objc_adopt(const char *name, const char *protocol);
/* A block the platform calls, or lets go of, on a thread that does not own
 * its closure -- a completion handler on a background queue -- carried to the
 * one that does, where the closure's count and heap are. Defined by the CF
 * host.
 *
 * `nts_block_carry` copies `size` bytes of `arguments`, retains the object at
 * each of the `count` byte offsets in `objects`, keeps the block
 * (`_Block_copy`), and posts a task that calls `run(block, copy)` on the
 * owning thread and then gives all of it back -- as does dropping the task
 * unrun. `nts_block_unlend` posts a closure's give-back the same way, for a
 * block's dispose off that thread. */
void nts_block_carry(const void *block, const void *arguments, size_t size,
                     const uint32_t *objects, uint32_t count,
                     void (*run)(const void *block, void *arguments));
void nts_block_unlend(void *context);
void *nts_nsstring_of(const NtsString *string);
NtsString *nts_string_of_nsstring(const void *string);
void *nts_nsarray_of_objects(const NtsArray *array);
void *nts_nsarray_of_strings(const NtsArray *array);
void nts_array_fill_from_nsarray(NtsArray *into, const void *array);
void nts_array_fill_strings_from_nsarray(NtsArray *into, const void *array);
void *nts_nsdictionary_of_objects(const NtsMap *map);
void *nts_nsdictionary_of_strings(const NtsMap *map);
/* An `NSSet` of a `Set<T>`'s elements, as Swift's `Set<T>` crosses: each the
 * object its box holds, or an `NSString` made of a string. +1, and a set
 * does not keep what it was made of. */
void *nts_nsset_of_objects(const NtsMap *set);
void *nts_nsset_of_strings(const NtsMap *set);
void nts_dictionary_fill_from_nsdictionary(NtsArray *keys, NtsArray *values,
                                           const void *dictionary);
void nts_dictionary_fill_strings_from_nsdictionary(NtsArray *keys,
                                                   NtsArray *values,
                                                   const void *dictionary);
/* The other direction: a string as a C string, for a foreign parameter the
 * binding declares as `string`, which means `const char *`.
 *
 * NUL-terminated UTF-8, borrowed by the callee for the call and no longer --
 * the contract that spelling carries -- and handed back to
 * `nts_cstring_release` with the string it came from once the call returns. A
 * lone surrogate becomes U+FFFD, as `TextEncoder` and V8's own conversion do.
 * NULL is NULL, for `string | null`, which is why this is `OR_NULL`.
 *
 * **The pair, and not `malloc` and `free`, is the contract.** A terminated
 * one-byte string that is all ASCII can be lent in place. Anything else,
 * including a slice, is a fresh allocation. The release
 * is given the source so that it can tell the two apart -- and so the answer
 * may alias the string, which is why this is not `NTS_ALLOCATES_OR_NULL`.
 *
 * **U+0000 inside the string ends the process**, naming the boundary. A C
 * string cannot hold one, and passing the prefix before it would be a callee
 * silently receiving different text from what the program wrote.
 *
 * **Its UTF-16 sibling below does not replace a lone surrogate.** UTF-8 cannot
 * encode one, so here it becomes U+FFFD; UTF-16 can, and Windows' own strings
 * are WTF-16 (a file name may hold one), so there it passes unchanged. The
 * same string therefore reaches C differently through the two, on purpose:
 * neither should be "fixed" to match the other. */
const char *nts_string_to_cstring(const NtsString *s);
void nts_cstring_release(const NtsString *s, const char *c);
/* A string as a C string the caller owns: a `malloc`ed copy, which it frees
 * with `free` -- GLib's `g_free` is `free` since 2.46. For a callback's
 * `string` result, which C takes over (GLib's generic marshaller hands it to
 * `g_value_take_string`), where a lent one would be freed by the caller or
 * outlive its source. The conversion is `nts_string_to_cstring`'s, U+0000
 * included; NULL is NULL. */
NTS_ALLOCATES_OR_NULL char *nts_string_to_owned_cstring(const NtsString *s);
/* A string as NUL-terminated UTF-16, for a foreign parameter the binding
 * declares as `Utf16String` -- Windows' `LPCWSTR`, `const uint16_t *` here,
 * which is `const wchar_t *` on Windows and never on Linux, where `wchar_t` is
 * four bytes. Borrowed by the callee for the call and handed back to
 * `nts_utf16_release` with the string it came from. NULL is NULL.
 *
 * **A terminated two-byte string is lent in place**, with no allocation.
 * The callee receives `const`, so a write through the
 * lent pointer is not something a binding can express -- the question the
 * GTK lane settled for one-byte ASCII in `b8e0b3c7`, which must be asked again
 * before this is extended to a writable `LPWSTR`. A one-byte string or an
 * unterminated span gets a fresh buffer.
 *
 * A lone surrogate passes through unchanged (see `nts_string_to_cstring` for
 * why the UTF-8 path differs). U+0000 inside the string ends the process
 * naming the index, as it does there. */
const uint16_t *nts_string_to_utf16(const NtsString *s);
void nts_utf16_release(const NtsString *s, const uint16_t *units);
/* An HRESULT failure gives no ownership of its output values, even if the
 * callee wrote them. Restore the caller's empty storage before any take/copy.
 * This writes `size` bytes through `slot` on failure, retains nothing, and
 * leaves every byte intact for a nonnegative status (including S_FALSE). */
void nts_hresult_clear(int32_t status, void *slot, size_t size);
#if defined(_WIN32)
/* The Windows Runtime at the boundary (`nts_winrt.c`, compiled into a Windows
 * program only). A `string` as an HSTRING for one call and back; a COM
 * object's reference count, which is two slots of its table and not a symbol;
 * a runtime class's cached activation factory; and a failed HRESULT's message
 * for the `Error` it throws. `void *` for HSTRING and every interface, so that
 * nothing here needs <windows.h>. */
void *nts_string_to_hstring(const NtsString *s);
void nts_hstring_release(const NtsString *s, void *h);
/* A `string[]` as a block of `HSTRING`s for one call, each lent as
 * `nts_string_to_hstring` lends one, and all given back after the call by
 * `nts_hstrings_release`. NULL for an empty array. */
void *nts_strings_to_hstrings(const NtsArray *array);
void nts_hstrings_release(const NtsArray *array, void *block);
NtsString *nts_string_from_hstring(void *h);
/* The text of an HSTRING the caller keeps, where `nts_string_from_hstring`
 * takes one it is given: an argument the Windows Runtime lends a method the
 * program overrides. */
NtsString *nts_string_copy_hstring(void *h);
void *nts_com_take(void *slot);
void *nts_com_query(void *object, uint64_t iid_low, uint64_t iid_high);
/* An array of objects where a call takes an array of the interface `iid`,
 * whose elements are other interfaces of theirs: each asked for it (+1) into
 * a block of the call's, `NULL` staying `NULL`, and all given back after the
 * call by `nts_com_release_array`, which is also the array's last use. */
void *nts_com_query_array(const NtsArray *array, uint64_t iid_low,
                          uint64_t iid_high);
void nts_com_release_array(const NtsArray *array, void *block);
void *nts_com_addref(void *object);
void nts_com_release(void *object);
/* The end of a COM object's loan to something that depends on it without a
 * reference the program can see, called where that dependency ends. It does
 * nothing, and that is the point, as for `nts_view_unlend`: it is the object's
 * last use, so reference counting releases it here and not earlier. A
 * `for...of` over a Windows Runtime iterable calls it after the loop: the
 * iterator `First` made is walked, and nothing reads the iterable again --
 * but `JsonObject`'s iterator does not keep its object whole, and releasing
 * it at `First` answered E_CHANGED_STATE at the first `MoveNext`. C++'s
 * range-for and C#'s `foreach` both hold the range for the loop. */
void nts_com_unlend(const void *object);
uint32_t nts_com_releases(void);
void *nts_winrt_factory(const NtsString *class_name, uint64_t iid_low,
                        uint64_t iid_high);
void *nts_winrt_activate(const NtsString *class_name, uint64_t iid_low,
                         uint64_t iid_high);
uint32_t nts_winrt_activations(void);
/* `addEventListener` on a Windows Runtime object: `delegate` registered with
 * the event whose interface is `iid` and whose `add_` is slot `add`, unless
 * the same function already is, and the token kept by object, event and
 * function. `nts_winrt_unlisten` gives the token of `listener`, the
 * function -- a key, never read -- back to the event's `remove_`; one never
 * added is not there to remove. Each answers the HRESULT of the call it made,
 * or S_OK. */
/* A TypeScript value where the Windows Runtime takes an `IInspectable`, as a
 * reference of its own the caller releases: a string, number or boolean
 * boxed as an `IPropertyValue`, an object as itself, and `null` or
 * `undefined` as NULL. */
void *nts_winrt_box(NtsValue value);
/* The other way: an `IInspectable` a call answered, taken over, as the value
 * the program reads -- the string, number or boolean an `IPropertyValue`
 * holds, and any other object as itself; NULL as `null`. */
NtsValue nts_winrt_unbox(void *object);
/* An array a Windows Runtime call handed back -- a `ReceiveArray`: the
 * callee's `CoTaskMemAlloc`'d block and its element count, written through
 * two out-parameters -- as a typed array of `kind` the program owns. The
 * elements are copied and the block freed, which the ABI makes the caller's
 * to do; the block is NULL where the count is 0. */
NTS_ALLOCATES_OR_NULL NtsView *nts_winrt_received(void *elements,
                                                  uint32_t count, double kind);
/* The same for an array of objects: the callee's block of `count` interface
 * pointers moved into `into`, an array of the program's made for them, which
 * now owns each -- they came +1 -- and the block freed. A null element stays
 * null, as the Windows Runtime allows. */
void nts_winrt_received_handles(NtsArray *into, void *block, uint32_t count);
/* An array of strings a Windows Runtime call handed back: each `HSTRING` of
 * the callee's block copied into a `string` of an array of the program's and
 * deleted, and the block freed. */
NtsArray *nts_winrt_received_strings(void *block, uint32_t count);
/* An array's own elements, lent in place to a Windows Runtime call: a block
 * of handles it fills (`GetMany`), each element it writes a reference the
 * array then holds -- emptied by the caller first, so every element is NULL,
 * which `nts_array_handles`, for an array C reads, refuses -- or a
 * `boolean[]`'s one-byte booleans, which are the Windows Runtime's, read or
 * filled. */
void *nts_winrt_array_items(const NtsArray *array);

/* An `IReference<T>` -- C#'s `T?` -- of the instantiation `iid`, holding the
 * `size` bytes of `T` at `value`, made for a call that takes one: through
 * `PropertyValue` where it boxes `type` (a `PropertyType`), a box that
 * answers `IPropertyValue` too, as the Windows Runtime's own do, and
 * otherwise (`OtherType`, 20: an enum, `Color`, a vector) an object of the
 * runtime's answering `IReference<T>`. A reference the caller owns. */
void *nts_winrt_reference(const void *value, double size, int32_t type,
                          uint64_t iid_low, uint64_t iid_high);

/* A zeroed block of `bytes` from COM's task allocator, for an array of
 * structs a Windows Runtime call is passed or one it fills; ends the process
 * when there is none. And
 * a block from it freed: that one, or one a call allocated and the program
 * has copied out of, which the ABI makes the caller's to free. */
void *nts_winrt_alloc(double bytes);
void nts_winrt_free(void *block);
/* `value instanceof C` for a Windows Runtime class: whether the value is a
 * COM object that answers the interface `iid` names, C's default. */
bool nts_winrt_is(NtsValue value, uint64_t iid_low, uint64_t iid_high);
int32_t nts_winrt_listen(void *object, uint64_t iid_low, uint64_t iid_high,
                         uint32_t add, void *delegate);
int32_t nts_winrt_unlisten(void *object, uint64_t iid_low, uint64_t iid_high,
                           uint32_t add, uint32_t remove, void *listener);
char *nts_hresult_message(int32_t hr);
/* A TypeScript function as a Windows Runtime delegate: a COM object whose
 * table is `IUnknown` and then `invoke`, the compiler's adapter for the
 * delegate's signature, which reads `bridge` and `context` here -- these
 * three words are the layout it relies on -- and calls the one with the
 * other last. The closure `context` was lent for is given back when the
 * object's count reaches zero, which must happen on the thread that owns
 * it. `nts_com_delegates` is how many are alive, for a test to see the
 * last one go. */
typedef struct NtsComDelegate {
  const void *table;
  void *bridge;
  void *context;
} NtsComDelegate;
void *nts_com_delegate(void *invoke, void *bridge, void *context,
                       uint64_t iid_low, uint64_t iid_high);
/* A delegate's `Invoke` called on a thread that does not own its closure --
 * an async operation's `Completed` on the thread pool -- carried to the one
 * that does: `size` bytes of `arguments` copied, the object at each of the
 * `count` byte offsets in `objects` and the delegate itself held, and a task
 * posted that calls `run(delegate, copy)` on the owning thread and then gives
 * all of it back, as dropping the task unrun does.
 *
 * `arguments` is copied and need not outlive the call; `objects` is kept as
 * it is, so it must outlive the carried call -- the emitter passes a
 * `static const` table. */
/* A class the program writes over a composable Windows Runtime class
 * (`class App extends Application`), as the compiler describes it: one
 * table per interface whose methods the class overrides -- slots 0 to 5 the
 * `nts_com_outer_*` functions below, the rest the compiled overrides'
 * adapters -- and the base class's composable factory. */
typedef struct NtsComInterface {
  uint64_t iid_low;
  uint64_t iid_high;
  const void *const *table;
} NtsComInterface;
typedef struct NtsComClass {
  /* The program's name for it, which `GetRuntimeClassName` answers. */
  const char *name;
  /* The base class, activated for its composable factory. */
  const char *base;
  uint64_t factory_low;
  uint64_t factory_high;
  /* The factory's parameterless `CreateInstance(outer, &inner, &instance)`. */
  uint32_t create_slot;
  const NtsComInterface *interfaces;
  uint32_t count;
  /* Answer `IXamlMetadataProvider` with WinUI's own: a `Microsoft.UI.Xaml`
   * application, whose controls ask it for their styles. */
  bool xaml_metadata;
  /* The factory, found on the first composition and kept. */
  void *factory;
  /* For a class with fields, what makes the object holding them (+1), kept
   * by each instance's outer object; null for one without. */
  void *(*make_state)(void);
} NtsComClass;
/* A new instance of `cls`: an outer object of the runtime's aggregating the
 * base class, answered as the base's default interface on the aggregate
 * (+1), which is what `this` is in the class's methods. */
void *nts_com_compose(NtsComClass *cls);
/* Record `cls` under its name, which the program does when it loads, as the
 * Objective-C runtime is told of a program's classes. */
void nts_com_register(NtsComClass *cls);
/* `new App()`: the class registered under `name`, composed. */
void *nts_com_compose_named(const NtsString *name);
/* The instance an override's adapter calls the compiled method with, from
 * the interface pointer the adapter was called through. Borrowed. */
void *nts_com_outer_instance(void *face);
/* The base class's own implementation of the interface `face` answers, which
 * a slot the class does not override calls. Borrowed. */
void *nts_com_outer_base(void *face);
/* The object holding the fields of the composed instance `instance` is an
 * interface of, lent for as long as the instance lives. */
void *nts_com_state(void *instance);
/* The object an override answers, as its slot writes it: a reference the
 * caller owns, whichever provider the program was built with. */
void *nts_com_answer(void *object);
/* The string an override answers, as its slot writes it: an `HSTRING` of
 * its own, which the caller owns. */
void *nts_com_answer_string(NtsString *s);
/* `super.OnGotFocus(e)`: the base class's own implementation of the
 * interface the IID names, on the object `instance` is. The caller's (+1). */
void *nts_com_base(void *instance, uint64_t iid_low, uint64_t iid_high);
/* Slots 0 to 5 of every table an `NtsComClass` names: `IUnknown`'s and
 * `IInspectable`'s, answered by the outer object. */
int32_t nts_com_outer_query(void *face, const void *iid, void **out);
uint32_t nts_com_outer_addref(void *face);
uint32_t nts_com_outer_release(void *face);
int32_t nts_com_outer_iids(void *face, uint32_t *count, void **iids);
int32_t nts_com_outer_name(void *face, void **name);
int32_t nts_com_outer_trust(void *face, int32_t *level);
void nts_com_carry(void *delegate, const void *arguments, size_t size,
                   const uint32_t *objects, uint32_t count,
                   void (*run)(void *delegate, void *arguments));
uint32_t nts_com_delegates(void);
#endif
/* A `string[]` as C's NULL-terminated array of strings, for a parameter
 * declared `CStrings`: each element converted as `nts_string_to_cstring`
 * converts one, in one allocation with the table, and handed back to
 * `nts_cstrings_release` once the call returns. NULL is NULL, for
 * `CStrings | null`.
 *
 * **An empty array is a table holding only the terminator, never NULL.** The
 * two are different C contracts -- `argv` is never NULL, and a callee may walk
 * to the terminator without checking -- and NULL already means `null`. A hole
 * ends the process, since C would read it as the end of the array. */
NTS_ALLOCATES_OR_NULL char **nts_strings_to_cstrings(const NtsArray *array);
void nts_cstrings_release(char **c);
/* The other direction: a NULL-terminated `char **` a C function returned, as
 * a `string[]` whose every element is copied (`nts_string_from_cstring`), so
 * nothing in it is C's once this returns -- C's array may be freed at once,
 * which is what `@ntsFree g_strfreev` does. NULL is `null`, unless `required`
 * says the declaration promised an array, and then the process ends naming
 * the broken promise, as `nts_string_from_required_cstring` does. */
NtsArray *nts_strings_from_cstrings(const char *const *c, bool required);
/* The end of a `Uint8Array`'s loan to a C function (`CBytes`), called after
 * the call returns. It does nothing, and that is the point: it is the view's
 * last use, so reference counting releases the view *after* the call reads
 * its bytes. Without it the release followed `nts_view_byte_length`, and a
 * temporary `subarray` could free the buffer C was about to read. A real call
 * to an empty function, on both backends: `const` would let it be deleted,
 * and C does not allow that of a `void` function, which the LLVM table
 * mirrors. */
void nts_view_unlend(const NtsView *view);
/* The actual foreign argument projection, unlike an ordinary bytes read.
 * It installs the backing identity's permanent C-loan detach key and returns
 * this view's byte address. A copy has a new identity without the key. */
unsigned char *nts_view_lend_bytes(const NtsView *view);
/* The end of a string's loan through a C struct: a `StringView` field of a
 * record passed by value (`Fields<T>`) points at the string itself, so the
 * string must outlive the call -- and the call reads only the struct, so this
 * is the string's last use, as `nts_view_unlend` is a view's. Nothing at run
 * time. */
void nts_string_unlend(const NtsString *string);
/* An array of handles as C's array of pointers to them, for a parameter
 * declared `CHandles`: the array's own element block, which already holds the
 * pointers -- lent in place, with no copy. NULL is NULL, for `CHandles |
 * null`. An element that is not there -- a `null` the type system was talked
 * out of, since the runtime makes no holes in an array of handles -- ends the
 * process naming its index, since C reads a NULL as an object. `void *`
 * because the runtime cannot name the element: C converts it to the
 * parameter's own `GFile **` or `gpointer *` without a cast. Not
 * `NTS_READS_ONLY`: it can end the process, which a call `pure` lets the
 * compiler drop may not do. */
void *nts_array_handles(const NtsArray *array);
/* The end of that loan, called after the call returns: nothing, as
 * `nts_view_unlend` is for a view, and for the same reason -- it is the
 * array's last use, so reference counting releases a temporary array after C
 * has read its block, not before.
 *
 * **Defensive today, and measured so.** With it removed, AddressSanitizer
 * stays clean over gtk-list's `--rc` build, because a temporary array is
 * released at the end of its statement, after the call. It becomes necessary
 * the moment a release moves earlier -- an `--rc` last-use release placed at
 * the array's last read, the borrow before the call -- which is what made
 * `nts_view_unlend` necessary for views. That condition, not today's
 * placement, is why it stays. */
void nts_array_unlend(const NtsArray *array);
/* The other direction: C's array of objects and its length -- `GFile **files,
 * gint n_files` passed to a signal handler -- as an array of the program's,
 * whose `descriptor` is the element family's (`NTS_ARRAY_FOREIGN`), each
 * element counted through the family as `slice` counts one. C may free its
 * array once the handler returns; the program's holds references of its own.
 *
 * A NULL element ends the process naming the platform as its source and the
 * index, and so does a NULL array said to have elements: the program's type
 * says every element is an object, and the platform broke that, not the
 * program. A NULL array of length 0 is an empty one. */
NtsArray *nts_array_from_handles(void *const *items, uint32_t count,
                                 const NtsDescriptor *descriptor);

/* A boxed record the program holds (`NTS_KIND_BOXED`): `boxed` is the C
 * struct, and `free(boxed, data)` gives it back when the box dies.
 *
 * `data` is `size_t` rather than a `GType` because the runtime core cannot
 * name GLib's types: the owner's word is opaque here, and the owner -- the
 * GObject support file, `nts_gobject.c`, which makes every box through
 * `nts_boxed_new` -- is the only thing that knows what it means (a `GType`,
 * which `g_boxed_free` takes).
 *
 * 48 bytes on a 64-bit target and one allocation per record the program
 * holds: the header's 24, then these three. The compiler lays out the same
 * struct as a class of its own and reads `boxed` as its first field, so the
 * two are compared where both are visible -- the asserts below pin this
 * side, and the C backend asserts its layout against this one. */
typedef struct NtsBoxed {
  NtsHeader header;
  void *boxed;
  void (*free)(void *boxed, size_t data);
  size_t data;
} NtsBoxed;
_Static_assert(offsetof(NtsBoxed, boxed) == sizeof(NtsHeader),
               "a boxed record's pointer is its box's first field");
_Static_assert(sizeof(NtsBoxed) == sizeof(NtsHeader) + 3 * sizeof(void *),
               "a box is its header and three words");
/* A box holding `boxed`, whose `free(boxed, data)` gives it back: one
 * reference, the caller's. NULL for a NULL `boxed` -- a borrowed getter
 * answering NULL is ordinary, and it is `null` to the program. A NULL `free`
 * ends the process: a box that could never give its record back is a leak
 * that looks like a box. */
NtsHeader *nts_boxed_new(void *boxed, void (*free)(void *boxed, size_t data),
                         size_t data);
/* The end of a box's loan to a C function, called after the call returns:
 * nothing, and that is the point -- it is the box's last use, so reference
 * counting cannot give the record back while C holds its pointer. A real call,
 * as `nts_view_unlend` is and for the same reason. */
void nts_boxed_unlend(const void *box);
/* The GObject support file's (`nts_gobject.c`), declared here for the one
 * table every backend reads, as `nts_gobject_state` is: a box for a record a
 * C function handed over (`transfer full`), for a copy of one it lent
 * (`transfer none`, copied by `g_boxed_copy`), and for a zeroed one of `size`
 * bytes for C to fill (a caller-allocated out parameter). NULL is `null` for
 * the first two. `type` is the record's `GType`. */
void *nts_gobject_boxed(void *boxed, size_t type);
void *nts_gobject_boxed_copy(const void *boxed, size_t type);
void *nts_gobject_boxed_new(size_t type, size_t size);
/* Whether `value` is a box of the program's holding a record of the boxed
 * `GType` `type`: `value instanceof GdkRGBA`, of an erased value. One fact in
 * three parts, and the middle one is load-bearing: the object is a box
 * (`NTS_KIND_BOXED`); its `free` is `nts_gobject_boxed_free`, which is what
 * says its `data` is a `GType` at all -- a box of another family keeps
 * something else there; and that `GType` is `type`. Without the `free` test,
 * any box whose word collided with a `GType` would answer yes. */
NTS_READS_ONLY bool nts_gobject_is_boxed(NtsValue value, size_t type);
/* A C string a foreign function returned, as a string: the copy is the
 * program's, and C's pointer is not kept. NULL is `null` -- for a binding
 * declared `string | null`. */
NTS_ALLOCATES_OR_NULL NtsString *nts_string_from_cstring(const char *c);
/* The same for a binding declared plain `string`, which promised one: a NULL
 * ends the process rather than becoming a null the program's types say
 * cannot exist. */
NTS_ALLOCATES NtsString *nts_string_from_required_cstring(const char *c);
/* A string a foreign function returned as a view of its own storage -- a
 * `StringView` result, `const NtsStringView *`: the view is the callee's and
 * normally holds only until it is called again. That span is copied exactly
 * at the narrowest width that holds it. A nonempty immortal view supplies
 * process-lifetime storage, so a new string header adopts its span at the
 * supplied width. NUL and lone surrogates are units like any other. NULL is
 * `null`, for a binding declared `StringView | null`. */
NTS_ALLOCATES_OR_NULL NtsString *
nts_string_from_view(const NtsStringView *view);
/* The same for a binding declared plain `StringView`, which promised one: a
 * NULL ends the process. */
NTS_ALLOCATES NtsString *
nts_string_from_required_view(const NtsStringView *view);
/* A closure lent to C as the `void *` a callback API carries beside its
 * function pointer -- GLib's `user_data`, and what an Objective-C block's
 * copy helper holds.
 *
 * `nts_closure_lend` takes a reference and hands back the closure as the
 * context; `nts_closure_unlend` gives that reference back. The compiled
 * trampoline C calls receives the context as its receiver, so the closure's
 * captures stay reachable for exactly as long as C holds the pair open.
 *
 * `nts_closure_notify` is `nts_closure_unlend` as a value: the
 * `GDestroyNotify` passed beside a retained callback, so the release happens
 * when the library lets go -- `g_signal_handler_disconnect`, a source removed,
 * an object finalised -- and not when the call that registered it returns. */
void *nts_closure_lend(NtsHeader *closure);
void nts_closure_unlend(void *context);
/* The same pair for a closure C calls once, later -- a GIO
 * `GAsyncReadyCallback` -- counted while it is out: a callback C still owes.
 * A loop with no other record of the operation behind it (GLib's, once
 * module evaluation has returned) turns while any is owed, as a pending read
 * keeps node's turning. The bridge gives it back after the one call.
 *
 * So a library that drops such a callback without calling it keeps the
 * program running rather than letting it exit: node's rule for a handle
 * never closed, and the thing to suspect when a GLib program will not end. */
void *nts_closure_lend_once(NtsHeader *closure);
void nts_closure_unlend_once(void *context);
/* How many are out. */
size_t nts_closures_owed(void);
void (*nts_closure_notify(void))(void *);
/* ECMAScript `Number::toString`, base 10. The shortest decimal that reads back
 * as the same double, laid out the way the specification lays it out -- which
 * is not what any `printf` conversion produces. */
/* The coercions as linkable symbols, for a backend that cannot read a C
 * header's `static inline`. See the definitions for why both exist. */
int32_t nts_to_int32_fn(double x);
/* `Math.round`, likewise. `floor`, `ceil` and `trunc` are LLVM intrinsics and
 * need nothing here; rounding is not, because JavaScript rounds a half toward
 * positive infinity and C rounds it away from zero, so `Math.round(-1.5)` is
 * -1 where `round(-1.5)` is -2. Reproducing the difference in a backend would
 * be a second implementation of it. */
double nts_round_fn(double x);
/* `Math.min` and `Math.max`, likewise. Neither is `llvm.minnum`: that intrinsic
 * returns the operand that is not NaN, where JavaScript propagates the NaN, and
 * it is free to ignore the sign of a zero, where `Math.min(0, -0)` is -0 and
 * `1 / -0` can still tell. */
double nts_min_fn(double a, double b);
double nts_max_fn(double a, double b);
/* *Not* `NTS_READS_ONLY`, and the distinction matters more here than it looks.
 * A bounds check that fails does not return -- it prints and aborts -- and
 * `pure` promises a function has no effect but its result. clang turns that
 * promise into `willreturn`, which would licence hoisting the check out of the
 * branch that guards it, and a program that aborts on an input it never
 * reaches is a wrong answer of the worst kind. The two below read memory and
 * are still not pure. */
uint32_t nts_check_fn(const NtsArray *array, uint32_t index);
uint32_t nts_index_fn(const NtsArray *array, double index);
/* The same pair over a view, for the backend that cannot call a `static
 * inline`. A view's bound is computed rather than read, so these are not the
 * array helpers with a cast. */
uint32_t nts_view_check_fn(const NtsView *view, uint32_t index);
uint32_t nts_view_index_fn(const NtsView *view, double index);
/* `nts_str_substring_into` as a linkable symbol, for the same reason.
 *
 * The inline is a fast path -- a narrow string with whole, in-range bounds is a
 * `memcpy` into storage the caller already has, with no call at all -- and a
 * backend that cannot read the header got neither the fast path nor the frame:
 * it called the allocating `nts_str_substring` once per word. That is a heap
 * allocation for every token a parser produces, and it made
 * `benches/substrings` 2.25x slower through LLVM than through C. */
NtsString *nts_str_substring_into_fn(NtsHeader *into, const NtsString *s,
                                     double from, double to);
/* The narrow coercions, likewise. `x | 0` on a `Uint8Array` element lowers to
 * `nts_to_uint8`, which is `static inline` for C's benefit and invisible to any
 * backend that cannot read a header -- so `benches/cases/bytes` was refused
 * outright by the second backend for want of a symbol. Four of them, because
 * the lowering emits all four. */
int8_t nts_to_int8_fn(double x);
uint8_t nts_to_uint8_fn(double x);
uint8_t nts_to_uint8_clamped(double value);
int16_t nts_to_int16_fn(double x);
uint16_t nts_to_uint16_fn(double x);
NTS_READS_ONLY uint16_t nts_unit_fn(const NtsString *s, uint32_t at);
NTS_READS_ONLY double nts_str_char_code_at_fn(const NtsString *s, double at);
NTS_READS_ONLY double nts_str_char_code_at_int_fn(const NtsString *s,
                                                  int64_t at);
NTS_READS_ONLY uint16_t nts_inline_unit_fn(const NtsString *s, uint32_t at);
/* The view forms with names to call, a view passed as its three loads: the
 * LLVM backend loads a string's header once and keeps them in registers.
 * The header's flags word, not a width bit: each helper tests
 * `NTS_TWO_BYTE` itself, which LLVM lays out as well as a read through the
 * string, where an `i1` width did not. */
NTS_READS_ONLY uint16_t nts_units_at_fn(const void *data, uint32_t flags,
                                        uint32_t at);
NTS_READS_ONLY double nts_units_char_code_at_fn(const void *data,
                                                uint32_t length, uint32_t flags,
                                                double at);
NTS_READS_ONLY double nts_units_char_code_at_int_fn(const void *data,
                                                    uint32_t length,
                                                    uint32_t flags, int64_t at);
NTS_READS_ONLY double nts_inline_char_code_at_fn(const NtsString *s, double at);
NTS_READS_ONLY double nts_inline_char_code_at_int_fn(const NtsString *s,
                                                     int64_t at);
/* A string is falsy when it is absent *or* empty -- a null test and a length
 * test with a short circuit between them, which is why this is a function
 * rather than something a backend inlines. */
NTS_READS_ONLY bool nts_string_truthy(const NtsString *s);
/* `nts_value_truthy` with a name to call. See the definition.
 *
 * `NTS_READS_ONLY` like `nts_string_truthy`, and for the same reason: an empty
 * string is falsy however present it is, so this reads the length -- and reads
 * nothing else, and writes nothing. */
NTS_READS_ONLY bool nts_value_truthy_fn(NtsValue value);
/* `nts_value_eq_number` and `nts_value_eq_boolean` with names to call. Down
 * here rather than beside them because `NTS_READS_ONLY` is defined below their
 * declarations and above this one. */
NTS_READS_ONLY bool nts_value_eq_number_fn(NtsValue value, double number);
NTS_READS_ONLY bool nts_value_eq_boolean_fn(NtsValue value, bool boolean);
uint32_t nts_to_uint32_fn(double x);

NtsString *nts_number_to_string(double x);

/* `n.toString(radix)`, for a radix of 2 through 36.
 *
 * Radix 10 is `nts_number_to_string`, which is faster and is what the fast path
 * above is for; every other radix comes here.
 *
 * The fractional half is why this is not a digit loop. `(0.1).toString(3)` is
 * an infinite expansion, and the question of where to stop is the whole of the
 * algorithm: V8 stops when the remaining fraction is smaller than half the gap
 * to the next representable double, so the digits written are exactly the ones
 * that distinguish this double from its neighbours. A loop that stopped after
 * twenty digits would print a number that reads back as a different one.
 *
 * The callers in this tree are all `code.toString(16)` on an integer character
 * code, and none of them would notice. It is written for the general case
 * anyway because the alternative is a silent wrong answer for a value nobody
 * can see at compile time -- a refusal would have to happen at run time, and
 * there is nowhere for it to go. */
NtsString *nts_number_to_string_radix(double x, double radix);

/* Decimal Number methods take an integer count already checked by lowering.
 * toFixed takes 0..100 fraction digits. toPrecision takes 1..100 significant
 * digits. toExponential takes 0..100 fraction digits, or -1 for the shortest
 * round-trip significand. Explicit widths round the exact positive magnitude,
 * with ties rounding up. All three return an owned string. */
NtsString *nts_number_to_exponential(double x, double digits);
NtsString *nts_number_to_fixed(double x, double digits);
NtsString *nts_number_to_precision(double x, double digits);
/* `String.fromCharCode` and `String.fromCodePoint`, which are two functions:
 * the first takes a UTF-16 code *unit* through `ToUint16` and always returns
 * one of them, the second takes a code *point* and returns a surrogate pair
 * above 0xFFFF. */
/* The longest string `String(x)` can produce, in code units.
 *
 * A double's shortest round-tripping decimal needs at most 17 significant
 * digits, and the widest shape around them is
 * `-1.2345678901234567e-308`: a sign, a digit, a point, sixteen more digits,
 * `e`, a sign and three exponent digits. Twenty-four. Forty is that with room
 * to be wrong in, and `nts_number_to_string_into` checks rather than trusts it.
 *
 * This is the frame capacity `hir::frame_capacity` gives the call, so the two
 * have to agree; `runtime_signatures` is what notices if they stop. */
#define NTS_NUMBER_STRING_MAX 40

NtsString *nts_number_to_string_into(NtsHeader *into, double x);

NtsString *nts_string_from_char_code(double code);
/* The same, into storage the caller supplies. One code unit, always -- which is
 * the easiest bound in the language and the reason this has an `_into` form at
 * all: `out += String.fromCharCode(c)` allocates one of these per code point,
 * and every one of them dies on the next line. */
NtsString *nts_string_from_char_code_into(NtsHeader *into, double code);
NtsString *nts_string_from_code_point(double point);
/* The same, into storage the caller supplies. Two code units at most, because a
 * code point above the basic plane is a surrogate pair and one at or below it
 * is a single unit -- a bound on what the helper *is* rather than on any
 * argument, which is what lets `hir::frame_capacity` state it before the call.
 *
 * `punycode`'s `ucs2.encode` is `result += String.fromCodePoint(cp)` once per
 * code point, and every one of those strings dies on the next line. */
NtsString *nts_string_from_code_point_into(NtsHeader *into, double point);
/* `String(v)` on a value carrying its own tag. Primitives spell themselves;
 * objects and functions use their descriptor's printer. A successful string
 * is owned; a throwing printer's NULL/pending-raise result, and the refused
 * string (`nts_string_refused`) of a printer whose text would pass the limit,
 * are forwarded for the compiled language conversion boundary to throw. */
NtsString *nts_value_to_string(NtsValue value);
NtsString *nts_value_to_implicit_string(NtsValue value);
NtsString *nts_coercing_object_to_string(NtsHeader *object);

/* Ordinary conversion with the default (0), number (1), or string (2) hint.
 * The caller takes a pending throw before inspecting the owned result. An
 * object result is the failure signal for the caller's TypeError. Bit 2
 * requests only the first method, after a typed caller tried the other one. */
NtsValue nts_to_primitive(NtsValue value, int32_t hint);
/* A property key in a null/undefined access's TypeError. Primitives describe
 * themselves without running program code; long symbol descriptions use V8's
 * diagnostic abbreviation. Objects, functions and foreign values answer null
 * (omit the key), never call toString/valueOf. The returned string is owned.
 * Not READS_ONLY or ALLOCATES: a string argument is retained, not copied. */
NtsString *nts_access_key_description(NtsValue key);
/* What a descriptor's `to_string` points at, for the kinds the compiler emits:
 * an object whose prototype chain adds nothing, a closure or a class token, a
 * bound function, and an array. An array holding an element whose text is the
 * refused string prints as the refused string. */
NtsString *nts_object_to_string(NtsHeader *object);
NtsString *nts_function_to_string(NtsHeader *object);
NtsString *nts_bound_function_to_string(NtsHeader *object);
NtsString *nts_array_to_string(NtsHeader *object);
/* `join` on an array of anything but numbers and strings, which have faster
 * ones: `nts_array_to_string` with the separator given. Each element runs its
 * own printer, so the answer is NULL with a throw pending, or the refused
 * string past the limit. */
NtsString *nts_array_join_any(NtsHeader *object, const NtsString *separator);
/* A typed array: its elements joined by commas. The runtime's own view
 * descriptor names it, and so does the descriptor the compiler writes for a
 * class extending a typed array, which prints as its base does. */
NtsString *nts_view_to_string(NtsHeader *object);
/* What a descriptor's `release_foreign` points at for a layout with erased
 * slots, foreign slots or foreign elements: each handle and foreign object
 * they hold given back, its slot cleared first. Called only by the runtime,
 * through the descriptor. */
void nts_release_foreign(NtsHeader *object);
/* `f.name` where the type does not settle it: the function's descriptor's
 * `function_name`. */
NtsString *nts_function_name(NtsValue function);
/* The `function_name` of a bound function whose target is known only at run
 * time. A marker, compared by address and never read as a string. */
extern const NtsHeader nts_bound_function_name;
/* An argument of `console.log`, as node's `util.inspect` spells one at the top
 * level: `String(v)`, except that negative zero is `-0` and not `0`. A typed
 * number is told apart in the lowering; this is the same rule for a value
 * carrying its tag, `number | undefined`. */
NtsString *nts_value_inspect(NtsValue value);
/* `console.log` and `console.error`: `line`, as UTF-8, and a newline, to
 * stdout or to stderr. The lowering has already spelled and joined the
 * arguments, so this is only the write.
 *
 * **Written through at once**, as node's is: node writes a file, a pipe and a
 * terminal synchronously, so a line survives a crash or a kill that follows
 * it, and a line to stdout comes before a later one to stderr in a combined
 * log. Holding lines in stdio's buffer would be faster and would lose both.
 *
 * U+0000 is written, as node writes it; a lone surrogate becomes U+FFFD, as
 * node's UTF-8 stream makes it. */
void nts_console_write(const NtsString *line, bool to_stderr);
/* Raw standard-stream writes share console_write's UTF-8 encoder, FILE and
 * immediate flush, with no appended newline. Zero means success; a negative
 * libuv error number reports a write/flush failure to the node facade. */
double nts_write_stdout(const NtsString *text);
double nts_write_stderr(const NtsString *text);
/* Per descriptor, never a claim about whether stdin has a console. */
bool nts_stdout_is_tty(void);
bool nts_stderr_is_tty(void);

/* The `Number` predicates. Exactly specified, unlike most of `Math` below.
 * `Number.isNaN` is absent because it is `x != x`, which the lowering emits
 * directly rather than paying for a call. */
bool nts_is_finite(double x);
bool nts_is_integer(double x);
bool nts_is_safe_integer(double x);

/* `Math`, forwarded. Two of these are not their libm namesakes: `pow` differs
 * from C's for a base of +/-1 and an infinite exponent, and `sign` has no libm
 * equivalent at all. See the definitions for what the specification says. */
double nts_math_pow(double base, double exponent);
double nts_math_sign(double x);
double nts_math_fround(double x);
double nts_math_f16round(double x);
double nts_math_log(double x);
double nts_math_log2(double x);
double nts_math_log10(double x);
double nts_math_log1p(double x);
double nts_math_exp(double x);
double nts_math_expm1(double x);
double nts_math_sin(double x);
double nts_math_cos(double x);
double nts_math_tan(double x);
double nts_math_asin(double x);
double nts_math_acos(double x);
double nts_math_atan(double x);
double nts_math_sinh(double x);
double nts_math_cosh(double x);
double nts_math_tanh(double x);
double nts_math_cbrt(double x);
double nts_math_atan2(double y, double x);
double nts_math_hypot(double a, double b);
double nts_math_imul(double a, double b);

/* Array methods, over arrays of numbers.
 *
 * What is here is what can be done *without growing* the array: the elements
 * live inline after the header, so growing would move the object and every
 * reference to it. `push`, `pop` and `splice` need a representation that keeps
 * the elements somewhere else, which is a decision with a cost -- an
 * indirection on every access -- and worth making deliberately rather than by
 * accident.
 *
 * `map`, `filter` and `forEach` are absent for the other reason: they take a
 * function, and this compiler has no closures yet.
 *
 * `indexOf` and friends compare by value, which for numbers is what `===` does
 * -- except that `NaN === NaN` is false, so a `NaN` is never found. `includes`
 * uses SameValueZero and *does* find one, which is the one place the two differ
 * and the one thing an implementation is likely to get wrong. */
/* Growth. `push` returns the new length, which is what the expression is worth
 * in JavaScript, and reallocates the element block when the capacity runs out
 * -- doubling, so a loop of pushes is linear rather than quadratic.
 *
 * The array object itself never moves, which is the whole reason the elements
 * are not inline: every reference anyone holds stays valid. */
double nts_array_push(NtsArray *a, double value);
double nts_array_pop(NtsArray *a);
/* `shift` and `unshift`: `pop` and `push` at the front, and a `memmove` for the
 * rest. See the note beside the definitions. */
double nts_array_shift(NtsArray *a);
/* `splice(start, count)`, two arguments: the removed run, handed back as a new
 * array. See the note beside the definition. */
/* The insert half of `splice(start, count, ...items)`: `count` empty slots at
 * `at`, a relative index, answered as the index they start at. The caller
 * stores every one before anything else runs. */
double nts_array_open(NtsArray *a, double at, double count);
double nts_array_open_bool(NtsArray *a, double at, double count);
double nts_array_open_ref(NtsArray *a, double at, double count);
double nts_array_open_value(NtsArray *a, double at, double count);
/* `a.length = n`. Shrinking truncates in place. Growing leaves holes, which
 * an array of references or of tagged values marks (below) and every other
 * element kind still refuses, having no hole in its representation yet. A
 * non-integral or negative length is a `RangeError`, which refuses the way
 * `nts_bigint_from_number` does.
 *
 * `_ref` and `_value` release what they drop. `splice` beside them does not
 * have to, because it *moves* the dropped run into the array it returns.
 *
 * `_any` is for a name that does not know what the array holds, as one which
 * empties it need not: the array's descriptor says what is released. */
void nts_array_set_length(NtsArray *a, double n);
void nts_array_set_length_ref(NtsArray *a, double n);
void nts_array_set_length_value(NtsArray *a, double n);
void nts_array_set_length_any(NtsArray *a, double n);

/* # A hole in an array of references
 *
 * `a.length = n` past the end leaves holes: slots the array does not have,
 * which read as `undefined` and which `forEach` and its family skip. An array
 * of references marks each one with this sentinel, a real, disjoint, immortal
 * object address like `NTS_UNDEFINED_REFERENCE`, so a hole is told apart from
 * a stored `undefined` (the null pointer) and from every element. Retaining,
 * releasing and tracing it take the ordinary immortal paths, so copying one
 * (`slice`, `concat`) keeps the hole where it was.
 *
 * Only an array whose element type the compiler's proof calls holey can hold
 * one (`hir::holes`): every other array's reads compile as before. In a
 * holey type, a read whose type admits `undefined` answers it through
 * `nts_array_hole_read`, a read whose type does not stops by name through
 * `nts_array_hole_checked`, and a walk that skips holes asks
 * `nts_array_hole_is`. docs/foundations/objects.md#holes has the design. */
extern const NtsHeader nts_array_hole;
#define NTS_ARRAY_HOLE ((NtsHeader *)&nts_array_hole)
NTS_READS_ONLY bool nts_array_hole_is(const void *element);
NTS_READS_ONLY void *nts_array_hole_read(void *element);
void *nts_array_hole_checked(void *element);
/* `nts_array_with_slots`, inlined where the array is read. What is asked is
 * constant there, so two loads settle numbers and booleans and a look at the
 * first element settles references; the call is for the rest. LLVM's is
 * `array_slots.rs`. */
static inline NtsArray *nts_array_read_as(NtsArray *array, uint32_t element,
                                          uint32_t size, uint32_t holds) {
  if (!array) {
    return NULL;
  }
  const NtsDescriptor *descriptor = array->header.descriptor;
  if (descriptor->element == element && descriptor->size == size) {
    const uint32_t family = holds & NTS_HOLDS_FAMILY;
    if (!family || !array->header.length) {
      return array;
    }
    const NtsHeader *first = *(NtsHeader *const *)array->elements;
    if (first && first != &nts_array_hole) {
      const uint32_t kind = first->descriptor->kind;
      if (family == NTS_TAG_STRING ? kind == NTS_KIND_STRING
          : family == NTS_TAG_SYMBOL
              ? kind == NTS_KIND_SYMBOL
              : kind != NTS_KIND_STRING && kind != NTS_KIND_SYMBOL) {
        return array;
      }
    }
  }
  return nts_array_with_slots(array, element, size, holds);
}
/* Before an operation that does not know holes, on an array of a holey type:
 * stops by name where the array carries `NTS_ARRAY_HOLEY`. */
void nts_array_dense(const NtsArray *array);
/* After a copy that keeps holes: `to` carries `from`'s `NTS_ARRAY_HOLEY`. */
void nts_array_holes_carried(NtsArray *to, const NtsArray *from);
/* After a copy made by iterating, whose element type admits `undefined`: each
 * hole the copy kept becomes `undefined`, and the copy is packed. */
void nts_array_holes_filled(NtsArray *array);

/* # A hole in an array of tagged values
 *
 * An `undefined` whose payload is `NTS_ARRAY_HOLE`. It answers every question
 * asked of a value as `undefined` does, because each asks the tag, so nothing
 * stops for one and an operation that never heard of holes reads it correctly.
 * Moving a slot (`slice`, `reverse`, `splice`) keeps it a hole. Only a read
 * that hands the element out drops the mark, through `_read_value`, so that
 * storing what was read stores an `undefined`; compiled reads do that only in a
 * program that makes such holes (`hir::holes`).
 *
 * `_made_value` marks every slot of a new array (an elision, `new Array(n)`),
 * before anything is stored in it. `_put_value` marks one slot of a result
 * whose source had a hole there (`map`), over storage that owns nothing.
 * `_at_value` asks whether an index at or after 0 has no element: a hole, or
 * past the end. `nts_array_present_from_value` answers the first index from one
 * on, by a step of 1 or -1, that has an element, or the length where none does
 * (a `reduce` with no seed). `_checked_value` and `_dense_value` stop by name
 * where a missing element has no answer in the compiled operation. */
NTS_READS_ONLY bool nts_array_hole_at_value(const NtsArray *array,
                                            double index);
NTS_READS_ONLY double nts_array_present_from_value(const NtsArray *array,
                                                   double index, double step);
NTS_READS_ONLY NtsValue nts_array_hole_read_value(NtsValue element);
void nts_array_hole_checked_value(const NtsArray *array, double index);
void nts_array_hole_put_value(NtsArray *array, double index);
void nts_array_dense_value(const NtsArray *array);
void nts_array_holes_made_value(NtsArray *array);
void nts_array_holes_filled_value(NtsArray *array);
/* `index in array`: in range, and not a hole. */
NTS_READS_ONLY bool nts_array_has_index_value(const NtsArray *array,
                                              double index);

/* `push` on an array whose **elements** are erased.
 *
 * `unknown[]`, an array of a union, an array of an unpinned type parameter: the
 * element is a sixteen-byte `NtsValue` and the slot may or may not hold a
 * reference, which the tag says. Reading one needs no helper -- the emitter
 * indexes `NTS_ITEMS(a, NtsValue)` directly -- so the ones that have to know a
 * width are the mutating and copying methods.
 *
 * **Consuming**, like `nts_array_push_ref`: the caller owes a reference and the
 * array takes it.
 *
 * The rest of the family follows the element, as the boolean one does: `_value`
 * and `_bool` name what a slot holds, and `hir::array_helpers` is the
 * compiler's table of the operations and kinds. `pop` and `shift` hand over the
 * array's own count, `at` retains what it answers, and nothing there is
 * `undefined`. */
double nts_array_push_value(NtsArray *a, NtsValue value);
double nts_array_push_bool(NtsArray *a, bool value);
NtsValue nts_array_pop_value(NtsArray *a);
NtsValue nts_array_pop_bool(NtsArray *a);
NtsValue nts_array_shift_value(NtsArray *a);
NtsValue nts_array_shift_bool(NtsArray *a);
double nts_array_unshift_value(NtsArray *a, NtsValue value);
double nts_array_unshift_bool(NtsArray *a, bool value);
NtsValue nts_array_at_value(const NtsArray *a, double at);
NTS_READS_ONLY NtsValue nts_array_at_bool(const NtsArray *a, double at);
NTS_READS_ONLY double nts_array_index_of_value(const NtsArray *a,
                                               NtsValue needle);
NTS_READS_ONLY double nts_array_index_of_bool(const NtsArray *a, bool needle);
NTS_READS_ONLY double nts_array_last_index_of_value(const NtsArray *a,
                                                    NtsValue needle);
NTS_READS_ONLY double nts_array_last_index_of_bool(const NtsArray *a,
                                                   bool needle);
NTS_READS_ONLY bool nts_array_includes_value(const NtsArray *a,
                                             NtsValue needle);
NTS_READS_ONLY bool nts_array_includes_bool(const NtsArray *a, bool needle);
NtsArray *nts_array_slice_bool(const NtsArray *a, double from, double to);
NtsArray *nts_array_concat_bool(const NtsArray *a, const NtsArray *b);
void nts_array_extend_value(NtsArray *dst, const NtsArray *src);
void nts_array_extend_bool(NtsArray *dst, const NtsArray *src);
NtsArray *nts_array_splice_value(NtsArray *a, double start, double count);
NtsArray *nts_array_splice_bool(NtsArray *a, double start, double count);
NtsArray *nts_array_reverse_value(NtsArray *a);
NtsArray *nts_array_reverse_bool(NtsArray *a);
NtsArray *nts_array_fill_value(NtsArray *a, NtsValue value);
NtsArray *nts_array_fill_value_fresh(NtsArray *a, NtsValue value);
NtsArray *nts_array_splice(NtsArray *a, double start, double count);
/* `concat(ys)`, one array argument. See the note beside the definition for what
 * the other shapes are and why they are refused instead. */
NtsArray *nts_array_concat(const NtsArray *a, const NtsArray *b);
/* A spread inside a larger array literal: append every element of `src`. See
 * the note beside the definition for why `dst` never has to grow. */
void nts_array_extend(NtsArray *dst, const NtsArray *src);
void nts_array_extend_ref(NtsArray *dst, const NtsArray *src);
NtsArray *nts_array_concat_ref(const NtsArray *a, const NtsArray *b);
/* The `_ref` helpers that count, for an array of counted foreign objects
 * (`NTS_ARRAY_FOREIGN`): the same operations, counting through the family's
 * `NtsFamilyOps`. The helpers that only move elements -- push, pop, shift,
 * unshift, splice, reverse, sort -- are the `_ref` ones unchanged, since a move
 * changes no count. */
void nts_array_set_length_foreign(NtsArray *a, double n);
void nts_array_extend_foreign(NtsArray *dst, const NtsArray *src);
NtsArray *nts_array_concat_foreign(const NtsArray *a, const NtsArray *b);
void *nts_array_at_foreign(const NtsArray *a, double at);
NtsArray *nts_array_slice_foreign(const NtsArray *a, double from, double to);
NtsArray *nts_array_fill_foreign(NtsArray *a, void *value);
/* The same for an array of tagged values, which neither of the other two can
 * copy: sixteen bytes each, and a reference only when the tag says so. */
NtsArray *nts_array_concat_value(const NtsArray *a, const NtsArray *b);
/* A slice of an array of erased values, each retained as its tag says: the
 * `_value` width beside `nts_array_slice` (doubles) and `nts_array_slice_ref`
 * (references), which read eight bytes an element where an `NtsValue` is
 * sixteen. */
NtsArray *nts_array_slice_value(const NtsArray *a, double from, double to);
NtsArray *nts_array_splice_ref(NtsArray *a, double start, double count);
double nts_array_unshift(NtsArray *a, double value);
/* `pop` and `at` with the `undefined` the checker already gave them. A number
 * has no bit pattern for absence, so `T | undefined` is an erased value and
 * these are what produce one. The doubles above answer NaN and are reached
 * only where the result was narrowed back to a number.
 *
 * Every other suffix in this family names what a slot holds; `_optional` names
 * the result, over an array of doubles. */
NtsValue nts_array_pop_optional(NtsArray *a);
NtsValue nts_array_shift_optional(NtsArray *a);
NTS_READS_ONLY NtsValue nts_array_at_optional(const NtsArray *a, double at);
/* The same methods on an array of *references*, where the element is a pointer
 * rather than a double. `T | undefined` for a reference is the null pointer, so
 * `pop` and `at` need no erased value to answer with. `indexOf` and `includes`
 * come in two: a string compares by value and everything else by identity. */
double nts_array_push_ref(NtsArray *a, void *value);
void *nts_array_pop_ref(NtsArray *a);
void *nts_array_shift_ref(NtsArray *a);
double nts_array_unshift_ref(NtsArray *a, void *value);
/* The element, RETAINED -- the caller owns what it is handed -- and so not
 * `NTS_READS_ONLY`, for both reasons `nts_view_buffer` gives. Marked so
 * until 2026-10-14, the ownership pass took a function whose only call was
 * this one for one with nothing to count: the element it returned was never
 * released and was retained again to be returned, one object leaked per call
 * of `return xs.find(...)` (the Chromium lane's board app). */
void *nts_array_at_ref(const NtsArray *a, double at);
/* `xs.at(i)` on an array of references whose element admits `null` and not
 * `undefined` -- `(string | null)[]` -- as an erased value, RETAINED like
 * `nts_array_at_ref`'s. One null pointer cannot be both answers `at` has
 * there: a stored `null`, and `undefined` past the end. `null_slot` is the tag
 * a null slot reads as, as for `nts_array_element`. */
NtsValue nts_array_at_element(const NtsArray *a, double at, uint32_t null_slot);
NTS_READS_ONLY double nts_array_index_of_ref(const NtsArray *a,
                                             const void *needle);
NTS_READS_ONLY bool nts_array_includes_ref(const NtsArray *a,
                                           const void *needle);
NTS_READS_ONLY double nts_array_index_of_str(const NtsArray *a,
                                             const NtsString *needle);
NTS_READS_ONLY double nts_array_last_index_of_ref(const NtsArray *a,
                                                  const void *needle);
NTS_READS_ONLY double nts_array_last_index_of_str(const NtsArray *a,
                                                  const NtsString *needle);
NTS_READS_ONLY bool nts_array_includes_str(const NtsArray *a,
                                           const NtsString *needle);
/* `includes` and `indexOf` on an array of strings, with the needle *erased*.
 *
 * `validateOneOf(value: unknown, name: string, oneOf: string[])` is the shape,
 * and it is one of node's most-called validators. The lowering picks the
 * variant from the array's element type, so `oneOf.includes(value)` chose the
 * string one and handed it an `NtsValue` -- which four modules' `program.c`
 * refused to compile the hour `validateOneOf` first became reachable.
 *
 * Unerasing the needle would be the wrong repair: an `unknown` that is not a
 * string is not an error here, it is a value SameValueZero says is absent from
 * an array of strings. So the tag decides, and a non-string answers "not
 * found" rather than aborting. */
NTS_READS_ONLY bool nts_array_includes_str_value(const NtsArray *a,
                                                 NtsValue needle);
NTS_READS_ONLY double nts_array_index_of_str_value(const NtsArray *a,
                                                   NtsValue needle);
NtsArray *nts_array_slice_ref(const NtsArray *a, double from, double to);
/* `join` on an array of strings. Only strings: every other element type needs a
 * conversion per element, which is a different question from this one. */
NtsString *nts_array_join_str(const NtsArray *a, const NtsString *sep);
/* `join` on an array of numbers. Each element is
 * formatted the way `String(x)` formats it, which is what
 * `Array.prototype.join` says; the separator is the only thing that can make
 * the result wide. */
NtsString *nts_array_join_num(const NtsArray *a, const NtsString *sep);
/* The refused string (`nts_string_refused`) where the total exceeds
 * `limit`, the language operation's limit. */
NtsString *nts_array_join_str_bounded(const NtsArray *a, const NtsString *sep,
                                      uint32_t limit);
NtsString *nts_array_join_num_bounded(const NtsArray *a, const NtsString *sep,
                                      uint32_t limit);
NtsString *nts_view_join_bounded(const NtsView *view, const NtsString *sep,
                                 uint32_t limit);
NtsArray *nts_array_reverse_ref(NtsArray *a);

/* `xs.sort()` on an array of strings, with **no comparator**.
 *
 * The default comparison is the specification's and not a natural one: every
 * element is converted to a string and the strings are compared by UTF-16 code
 * unit. For an array that already holds strings the conversion is the identity,
 * which is why this is the only element type answered here -- the numeric case
 * would sort `[3, 1, 10]` to `[1, 10, 3]`, and building that means a string per
 * element rather than a different comparison.
 *
 * **Stable**, which the specification has required since ES2019. A merge sort
 * rather than `qsort`, whose order among equal elements is unspecified and
 * differs between libcs -- so the same program would answer differently on two
 * machines, and the differential would find it on one of them. Sorts in place
 * and hands back the array it was given, as `reverse` does. */
NtsArray *nts_array_sort_str(NtsArray *a, uint32_t null_slot);
/* Commit a completed comparator sort. `order` is a private uint32 permutation
 * of [0, snapshot.length); all three arguments are borrowed. Comparisons have
 * finished, and `snapshot` has kept their elements alive throughout.
 *
 * An unchanged target prefix owns exactly this multiset: rewriting it moves
 * references, with no counts. A comparator's changed slots instead require
 * ordinary counted replacement/append. A grown tail is preserved either way.
 * For toSorted, the private copy is both target and snapshot: apply cycles in
 * place, marking visited entries of the private permutation with identity.
 * The helper may change `order`; no caller reads it afterwards. */
void nts_array_sort_writeback_ref(NtsArray *target, const NtsArray *snapshot,
                                  NtsArray *order);
void nts_array_sort_writeback_value(NtsArray *target, const NtsArray *snapshot,
                                    NtsArray *order);
NTS_READS_ONLY double nts_array_index_of(const NtsArray *a, double needle);
NTS_READS_ONLY double nts_array_last_index_of(const NtsArray *a, double needle);
NTS_READS_ONLY bool nts_array_includes(const NtsArray *a, double needle);
NTS_READS_ONLY double nts_array_at(const NtsArray *a, double at);
/* Report an uncaught throw and stop.
 *
 * The **last resort**, not the only one: a compiled program's own `try` is
 * fully lowered -- a handler is a block and a `throw` is a jump -- so this is
 * reached only where nothing caught it. This comment used to say "there is no
 * `try`/`catch` yet, so every throw is uncaught by construction", which the
 * comment forty lines below already contradicted, and which
 * `try { throw new Error("x") } catch { return 7 }` disproves: it compiles to a
 * body that returns 7 with no call to this function at all, checked by running
 * it rather than by reading the emitted C. */
/* An uncaught `throw`, rendered as far as anything here can see it.
 *
 * The value rather than a message, because `catch (e)` is `unknown` and a
 * `throw` therefore carries one representation for every thrown thing.
 *
 * `detail` is the thrown object's `message` where the compiler could see one.
 * A descriptor records where an object's *references* are and not what they are
 * called, so the runtime cannot find a field by name and the compiler can --
 * this is that fact handed over rather than guessed at. Null for everything
 * else, a thrown string included: `value` already carries its text. */
/* Where a `throw` that nothing in compiled code caught lands, when an embedder
 * has somewhere to put it.
 *
 * A compiled program's own `try` is fully lowered -- a handler is a block and a
 * `throw` is a jump -- so this is only reached at the OUTER edge, where control
 * leaves compiled code entirely. For a standalone program that edge is the end
 * of the process and `nts_uncaught` prints and exits. For a Node-API addon it
 * is the boundary back into JavaScript, where the right answer is a catchable
 * exception rather than a dead process: `punycode.decode("-")` must throw a
 * `RangeError` that `assert.throws` can see, and until this existed it printed
 * `nts: uncaught RangeError` and took the process with it.
 *
 * A stack, because addons nest: JavaScript may call in, and compiled code may
 * call back out through a callback that itself enters compiled code again.
 * Each entry pushes, and the value that arrives is read off the frame that
 * caught it.
 *
 * `setjmp` is the mechanism and its cost is stated rather than hidden: a
 * non-local jump out of compiled code does not run the releases that the
 * reference-counting provider inserted between the throw and this frame, so a
 * thrown-through call leaks whatever those frames held. That is the same
 * trade a C program makes with `longjmp`, it is bounded by the throw being
 * exceptional, and it is why this is at the boundary rather than inside the
 * lowering -- an ordinary `try` never comes near it. */
typedef struct NtsLanding {
  jmp_buf frame;
  struct NtsLanding *previous;
  NtsValue thrown;
  /* The borrowed message supplied to `nts_uncaught`, or its fixed string
     projection from the thrown value's descriptor when no detail was supplied.
   */
  const NtsString *detail;
} NtsLanding;

/* Make `landing` the innermost one. Call after `setjmp` returns zero. */
/* Raised by a callback bridge around the compiled function it calls.
   While it is non-zero a `throw` is not delivered to a landing: there are C
   frames in between, belonging to a library that called us and knows nothing
   about a non-local jump, and `longjmp` past them skips whatever they hold.
   The throw ends the process instead, naming the boundary. */
void nts_callback_enter(void);
void nts_callback_leave(void);
/* Whether a bridge is on the stack: a TypeScript callback, called by native
   code, that has not returned. A foreign-loop host asks before it runs a
   task, because a native call made from inside a callback can turn the loop
   itself -- AppKit's `performClick:` does, as do menu tracking and modal
   panels -- and a task run there would start with the callback's frames
   still below it, where JavaScript runs one to completion first. */
bool nts_in_callback(void);
/* Make a callback that returns to a foreign loop a checkpoint.
 *
 * For a program whose loop is someone else's -- GTK's `g_application_run`,
 * AppKit's `[NSApp run]` -- called from inside module evaluation. Every event
 * handler then runs from that loop's dispatch, and the program's microtasks
 * and ticks would wait for the next libuv task, which may never come. With
 * this on, `nts_callback_leave` checkpoints when the outermost callback
 * returns and no compiled task is running.
 *
 * **`depth` is what decides it, and it is not the TypeScript stack.** It counts
 * compiled tasks and synchronous re-entries -- `nts_enter`/`nts_leave` -- and
 * module evaluation runs at 0. So a handler dispatched by the loop that
 * `g_application_run` turns checkpoints on return, with module evaluation's
 * frames still below it; that is deliberate, and it is what GJS does with
 * `app.run()`. A handler entered synchronously from a task -- a
 * `g_signal_emit` inside a timer -- runs at `depth` 1 and does not, so the
 * task still runs to completion. `in_callback`, beside it, counts bridges on
 * the stack and is a different question.
 *
 * **Set once, before `module__init`, and never again.** The ordering of every
 * microtask in the program depends on it; a flag that changed mid-run would
 * make that ordering depend on when. A program with no foreign loop leaves it
 * off, and its callbacks behave exactly as they did. */
void nts_checkpoint_after_callbacks(bool on);
/* Whether the outermost callback now returning returns to the foreign loop,
 * for a host that can say: `GLib`'s answers `g_main_depth() > 0`, inside a
 * dispatch of its loop. One that returns to compiled code instead -- a signal
 * emitted from module evaluation, before or after `g_application_run`, or
 * `activate`, which `g_application_run` emits itself -- is no checkpoint:
 * that code runs on first, as JavaScript runs a script to completion. Its
 * jobs are not left waiting for an event that may not come: one empty task is
 * posted, whose run is the checkpoint, at the loop's next turn or after module
 * evaluation, whichever is first -- GJS's idle-scheduled job queue. A host
 * that does not say has every outermost callback return to its loop. Set
 * once, beside `nts_checkpoint_after_callbacks`. */
void nts_callbacks_return_to_loop_when(bool (*at_loop)(void));

void nts_landing_push(NtsLanding *landing);
/* Remove `landing` if it is the innermost. Idempotent, and it names the frame
 * rather than popping blindly: the throw path pops on the way out, and the
 * ordinary path must not then pop somebody else's. */
void nts_landing_pop(NtsLanding *landing);
/* What the throw carried, on the non-zero return from `setjmp`. */
NTS_READS_ONLY NtsValue nts_landing_thrown(const NtsLanding *landing);
/* The message that came with it, or null. */
NTS_READS_ONLY const NtsString *nts_landing_detail(const NtsLanding *landing);
/* The class name a thrown object carries, for an embedder building its own
 * error object. Null for anything that is not a reference. */
NTS_READS_ONLY const char *nts_thrown_class(NtsValue value);

/* The other way a throw leaves a function, and the one an ordinary `try`
 * around a call uses.
 *
 * `nts_raise` records the value and **returns**. The compiled function returns
 * immediately afterwards, and every caller between it and the handler tests
 * `nts_raising` and returns too, so the whole path out is ordinary returns and
 * the releases reference counting put on those edges all run. That is the leak
 * the `NtsLanding` note above describes, not taken -- and the reason this
 * exists beside a `jmp_buf` that would have been shorter.
 *
 * `nts_raise_take` clears the flag and hands the value over; a handler calls it
 * on entry. A raise cannot nest: see the note on the implementation.
 *
 * **Consuming**: the slot takes the caller's reference without a count, and
 * `nts_raise_take` hands that same reference to the handler, which owns it.
 * The caller must not release what it raised (`own::consumes`). */
void nts_raise(NtsValue value);
/* Deliberately **not** `NTS_READS_ONLY`. `pure` is a promise that the result
 * depends only on arguments and memory, and this takes none -- so a compiler
 * that cannot see a write between two calls may answer the second from the
 * first. Every write here comes from `nts_raise` inside an opaque call, which
 * is enough today and is a promise about code motion rather than a fact about
 * this function. The check exists to catch a raise; one the optimiser folded
 * away would be invisible in exactly the way that matters, and it costs a load
 * next to a call that has already happened. Same reasoning as
 * `NTS_ALLOCATES_OR_NULL`'s missing `returns_nonnull`, one hazard over. */
int nts_raising(void);
NtsValue nts_raise_take(void);

/* Takes ownership of `value`, like `nts_raise`. A landing moves that reference
 * into `thrown`, and its host releases it after conversion. The process-exit
 * path need not give it back. `detail` is borrowed until delivery finishes. */
_Noreturn void nts_uncaught(NtsValue value, const NtsString *detail);

/* Only a terminal process diagnostic may evaluate Error accessors. */
bool nts_uncaught_reports_to_process(void);

/* No arm of an open field access matched the value that arrived.
 *
 * The compiler emits a test per layout that can inhabit the slot, and the set
 * it emits them from **over-approximates** the inhabitants -- so this path is
 * unreachable in a program the checker accepted, and reaching it means the set
 * was wrong. That is exactly why it is a named abort and not
 * `__builtin_unreachable()`: the whole value of a test chain over a pointer
 * cast is that a wrong inhabitant set announces itself here instead of loading
 * at whatever offset the next arm would have used.
 *
 * `member` is the name being read, which is what a reader needs to find the
 * slot; the descriptor's own name is not available to a caller that failed to
 * recognise it. */
_Noreturn void nts_no_arm(const char *member);

/* An incompatible input reached an unhandled native representation assertion.
 * This is an input refusal, unlike nts_refused's missing compiled operation.
 * Checks with a reachable handler instead raise the ordinary provided error. */
_Noreturn void nts_assertion_failed(const NtsString *what);
/* A construct this compiler refuses, reached at run time.
 *
 * Most refusals are made while compiling. A few can only be decided when a
 * value arrives: a promise resolved with an erased value that turns out to be
 * an instance of a thenable class whose `then` no job can call. Refusing every
 * site that merely *could* receive one would refuse a program for a value it
 * may never produce, so such a site tests, and this is where the test ends --
 * named, and never an answer node would not give. `what` is the reason, as the
 * compile-time refusal would have said it. */
_Noreturn void nts_refused(const NtsString *what);
/* The same, for a chain a **lowering** built rather than an emitter: a call on
 * an erased receiver whose arms are the classes the receiver's union names.
 *
 * Two differences, and each is why this exists rather than a cast to the one
 * above. The member arrives as an `NtsString *`, because a lowering has no way
 * to spell a C string literal -- every string it can name is a managed one. And
 * the *subject* arrives too, which the emitter's version laments not having:
 * "the descriptor's own name is not available to a caller that failed to
 * recognise it". Here it is, so the message can say what the value actually was
 * instead of only which member was wanted -- which is the difference between
 * "the arm set is wrong" and "the arm set is wrong *and here is the layout it
 * did not list*". */
_Noreturn void nts_no_arm_of(NtsValue subject, const NtsString *member);

/* `x instanceof C`, for one candidate class.
 *
 * The compiler asks this once per class that satisfies the test, because that
 * set is closed when the program is built: `C` and everything extending it, and
 * usually just `C`. There is no chain to walk -- a compiled program gains no
 * subclasses -- so the whole question is whether this object's descriptor is
 * that one.
 *
 * Takes a value rather than a pointer so the tag can rule out the things that
 * have no class at all. A string passes the tag test and then compares its own
 * descriptor, which is never a class's, so `"x" instanceof C` is false by the
 * same comparison rather than by a case of its own. */
NTS_READS_ONLY bool nts_is_class(NtsValue value, const NtsDescriptor *klass);

/* `Array.isArray` for a value whose static type is open.
 *
 * By descriptor KIND rather than by descriptor identity, which is the whole
 * difference from `nts_is_class` above: every ordinary array shares
 * `NTS_KIND_ARRAY` whatever its elements are, and there is no single descriptor
 * to compare against.
 *
 * `NTS_KIND_TUPLE` is accepted alongside `NTS_KIND_ARRAY` because the language
 * calls a tuple an Array and this compiler lays a heterogeneous one out as a
 * struct. That case was measured rather than reasoned about: a first version
 * tested `NTS_KIND_ARRAY` alone, and the comment above it asserted a tuple
 * "does not come here" because the checker knows one statically. It does come
 * here, through an `unknown`, and node said `true` twenty-nine times where the
 * assertion said `false`.
 *
 * The refusal this replaces said the test was unavailable because `number[]`
 * and `Float64Array` were one representation and node answers differently for
 * them. They stopped being one representation when a typed array became a
 * `ManagedType::View`: a view is an `NTS_KIND_OBJECT` named "TypedArray", and
 * an ordinary array is an `NTS_KIND_ARRAY`. So the kind separates exactly the
 * two cases node separates, and this is a comparison rather than a guess.
 *
 */
NTS_READS_ONLY bool nts_is_array(NtsValue value);

/* `value instanceof Uint8Array`, and the other typed arrays.
 *
 * By descriptor *and* kind, which is what makes it two tests rather than one:
 * the number kinds share `nts_desc_view` and the bigint kinds share
 * `nts_desc_bigint_view`. Subclasses have their own descriptors with the same
 * descriptor kind. The view's `kind` field identifies its element kind.
 *
 * The kind arrives as a `double` for the same reason every other numeric
 * argument in this header does: the lowering has one numeric representation to
 * hand and converting at the boundary is one place rather than every call. */
/* `ArrayBuffer.isView(x)`: any typed array or a `DataView`.
 *
 * The one question those two answer together -- `instanceof` separates them and
 * this does not -- so it compares two descriptors rather than testing a kind.
 */
NTS_READS_ONLY bool nts_value_is_view(NtsValue value);

NTS_READS_ONLY bool nts_is_view_kind(NtsValue value, double kind);
NTS_READS_ONLY bool nts_is_bigint_view_kind(NtsValue value, double kind);

/* `value instanceof ArrayBuffer`.
 *
 * By descriptor KIND rather than by descriptor identity, because a resizable
 * buffer and a fixed one are the same kind and there is one descriptor for
 * both -- and unlike a typed array there is nothing below the kind to
 * distinguish, since `ArrayBuffer` is one class rather than nine. */
NTS_READS_ONLY bool nts_is_buffer(NtsValue value);
NTS_READS_ONLY bool nts_is_data_view(NtsValue value);
NTS_READS_ONLY bool nts_is_date(NtsValue value);
NTS_READS_ONLY bool nts_is_regexp(NtsValue value);
NTS_READS_ONLY bool nts_is_map(NtsValue value);
NTS_READS_ONLY bool nts_is_set(NtsValue value);
/* A dictionary: an object the program uses as a table, not one of a layout. */
NTS_READS_ONLY bool nts_is_table(NtsValue value);

/* Whether `value` is an array whose elements are held with their tags, as a
 * `JSON.parse` holds what its type left open. Reading one as a `string[]`, a
 * `P[]` or a tuple would take a tag for the element.
 *
 * The first element answers, not only the descriptor. A program's `any[]` that
 * was empty and then filled as a `string[]` has the descriptor too and holds
 * pointers, so it reads back right; and no pointer's low word is a tag. An
 * empty array has no element to misread. */
NTS_READS_ONLY bool nts_is_tagged_array(NtsValue value);

/* `value instanceof Promise`.
 *
 * By descriptor identity rather than by kind: a promise is an ordinary object
 * as far as the collector is concerned -- `NTS_KIND_OBJECT`, like a date and a
 * view -- and what makes it a promise is which descriptor it carries. */
NTS_READS_ONLY bool nts_is_promise(NtsValue value);

NtsArray *nts_array_fill(NtsArray *a, double value);
/* The same for an array of booleans, which is a byte per element rather than
 * eight. A separate entry point rather than a generic one taking a width: the
 * compiler knows the element type, and a runtime that had to be told it would
 * be told it wrongly one day. */
NtsArray *nts_array_fill_bool(NtsArray *a, bool value);
/* And for an array of references, which additionally has to count them: one
 * retain per slot, and one release for whatever the slot held. The caller's own
 * reference is untouched, so this is a store rather than a hand-over. */
NtsArray *nts_array_fill_ref(NtsArray *a, void *value);
/* The caller proves that every slot is zeroed and still owns nothing. */
NtsArray *nts_array_fill_ref_fresh(NtsArray *a, void *value);
NtsArray *nts_array_reverse(NtsArray *a);
/* `filter`'s *first* step: keep the first `count`, which is none of them, so
 * the room is there and the length is nothing. See the definition. */
void nts_array_keep_first(NtsArray *a, double count);
NtsArray *nts_array_slice(const NtsArray *a, double from, double to);

/* One code unit of a string, whichever width it is stored in.
 *
 * Inline, and so is `charCodeAt` below it. A scan by code unit is the inner
 * loop of every string-heavy program, and as an opaque call it was fifty times
 * slower than the same loop in C++ -- the work is a load and a compare, and the
 * call around it was the whole cost. */
static inline uint16_t nts_unit(const NtsString *s, uint32_t at) {
  if ((s->flags & NTS_TWO_BYTE) != 0) {
    return NTS_ELEMENTS(s, uint16_t)[at];
  }
  return NTS_ELEMENTS(s, unsigned char)[at];
}

static inline const void *nts_inline_string_data(const NtsString *s) {
  return (const unsigned char *)s + NTS_STRING_UNITS;
}

static inline uint16_t nts_inline_unit(const NtsString *s, uint32_t at) {
  const void *data = nts_inline_string_data(s);
  if ((s->flags & NTS_TWO_BYTE) != 0) {
    return ((const uint16_t *)data)[at];
  }
  return ((const unsigned char *)data)[at];
}

/* A string's units as one operation reads them: its data pointer, length and
 * width, each loaded once.
 *
 * The three are fixed for as long as the string lives, but the compiler
 * cannot know that: a byte stored anywhere may alias the header, so a loop
 * that asks `nts_unit(s, i)` reloads the data pointer and the flags after
 * every store it makes, and a loop that only reads still carries the pointer
 * through every call it makes. A runtime loop over a string's units, in any
 * of the runtime's translation units, takes this view first and indexes it. */
typedef struct NtsUnits {
  const void *data;
  uint32_t length;
  bool wide;
} NtsUnits;

/* A borrowed span or a decimal integer whose digits go straight into the
 * final copy. The width bit uses the string header's spelling. */
enum {
  NTS_CONCAT_WIDE = NTS_TWO_BYTE,
  NTS_CONCAT_INTEGER = 2u,
  NTS_CONCAT_NEGATIVE = 4u,
};
_Static_assert((NTS_CONCAT_WIDE | NTS_CONCAT_INTEGER | NTS_CONCAT_NEGATIVE) <=
                   UINT8_MAX,
               "concat part tag fits in one byte");
_Static_assert((NTS_CONCAT_WIDE & (NTS_CONCAT_INTEGER | NTS_CONCAT_NEGATIVE)) ==
                   0u,
               "concat part width bit is separate from integer tags");

typedef struct NtsConcatPart {
  const void *data;
  uint32_t length;
  uint8_t kind;
} NtsConcatPart;

/* Scratch for a primitive conversion with one final copy as its consumer.
 * An integer keeps only its magnitude. Other numbers keep their formatted
 * bytes here, and booleans can point at static bytes. */
typedef struct NtsStringFragment {
  NtsConcatPart part;
  union {
    uint32_t magnitude;
    char text[NTS_NUMBER_STRING_MAX];
  } storage;
} NtsStringFragment;

void nts_str_number_fragment(NtsStringFragment *part, double value);
void nts_str_bool_fragment(NtsStringFragment *part, bool value);
void nts_str_bigint_fragment(NtsStringFragment *part, uint64_t low,
                             uint64_t high);
/* The language checks each concatenation's length before this allocation.
 * The emitters sum at width u64 and fill disjoint spans of the allocation.
 * The descriptors borrow through the copy. */
NTS_ALLOCATES NtsString *nts_str_concat_alloc(uint64_t length, int wide);
void nts_str_concat_write_part(NtsString *string, uint32_t offset,
                               const void *data, uint32_t length, uint32_t kind,
                               int wide);
/* An int32's decimal text at a copy, with no descriptor: the digit count of
 * its magnitude, which the compiler proved to lie in `min..=max`, and the
 * write of its sign and digits at `offset`. Constant bounds and width fold
 * the dispatch away. */
uint32_t nts_str_u32_length(uint32_t magnitude, uint32_t min, uint32_t max);
void nts_str_concat_write_u32(NtsString *string, uint32_t offset,
                              uint32_t magnitude, uint32_t length,
                              uint32_t negative, int wide);

static inline NtsConcatPart nts_concat_part(const NtsString *s) {
  NtsConcatPart part;
  part.data = NTS_STRING_DATA(s);
  part.length = s->length;
  part.kind = (uint8_t)(s->flags & NTS_CONCAT_WIDE);
  return part;
}

static inline NtsUnits nts_units(const NtsString *s) {
  NtsUnits units;
  units.data = NTS_STRING_DATA(s);
  units.length = s->length;
  units.wide = (s->flags & NTS_TWO_BYTE) != 0;
  return units;
}

static inline uint16_t nts_units_at(NtsUnits units, uint32_t at) {
  return units.wide ? ((const uint16_t *)units.data)[at]
                    : ((const unsigned char *)units.data)[at];
}

/* The view of a string stored inline: its units follow its header, so the
 * data pointer is an address rather than a load. */
static inline NtsUnits nts_inline_units(const NtsString *s) {
  NtsUnits units;
  units.data = nts_inline_string_data(s);
  units.length = s->length;
  units.wide = (s->flags & NTS_TWO_BYTE) != 0;
  return units;
}

/* `ToIntegerOrInfinity`: truncate toward zero, and NaN becomes zero.
 *
 * An index is not required to be a whole number. `s.charCodeAt(0.5)` is the
 * character at 0, not an error and not NaN -- rejecting the fraction was the
 * first thing differential testing found here. */
static inline double nts_to_integer(double value) {
  /* The case every index in every real program actually is: a value whose
   * truncation fits in an `int64`. That is one instruction, and the round
   * trip back to a double is exact -- a number in this range that was
   * already whole is unchanged, and one that was not is truncated toward
   * zero, which is what ToIntegerOrInfinity says.
   *
   * `floor` is a call into libm, and a call inside a scan loop costs more
   * than the loop does. It clobbers every caller-saved register, so the
   * constants the surrounding code was holding across the loop are spilled
   * and reloaded around it -- five reloads per call in the string
   * benchmark, for a truncation.
   *
   * NaN fails both comparisons and falls through to the check below; the
   * infinities fail them too and reach `floor`, which returns them
   * unchanged, as ToIntegerOrInfinity requires. */
  if (value > -9223372036854775808.0 && value < 9223372036854775808.0) {
    return (double)(int64_t)value;
  }
  if (value != value) {
    return 0.0;
  }
  return value < 0 ? -floor(-value) : floor(value);
}

/* The same read with an index that is already an integer.
 *
 * `charCodeAt` takes a `double` because `s.charCodeAt(0.5)` is legal and means
 * index 0, so the general form has to truncate and compare in floating point.
 * A scan does not produce halves -- its index is the loop counter -- and
 * running that through the general form costs a conversion out and a
 * conversion back per character, which is the thing the lowering keeps
 * `charCodeAt` an operation rather than a call to avoid. The checked path
 * reintroduced it.
 *
 * One unsigned comparison catches a negative index too: it wraps to something
 * enormous, which is not less than the length. Out of range is NaN, not an
 * error and not zero, exactly as above. */
static inline double nts_str_char_code_at_int(const NtsString *s, int64_t at) {
  if ((uint64_t)at >= (uint64_t)s->length) {
    return (double)NAN;
  }
  return (double)nts_unit(s, (uint32_t)at);
}

static inline double nts_str_char_code_at(const NtsString *s, double at) {
  at = nts_to_integer(at);
  if (at < 0 || at >= (double)s->length) {
    /* Out of range is NaN, not an error and not zero. */
    return (double)NAN;
  }
  return (double)nts_unit(s, (uint32_t)at);
}

static inline double nts_inline_char_code_at_int(const NtsString *s,
                                                 int64_t at) {
  if ((uint64_t)at >= (uint64_t)s->length) {
    return (double)NAN;
  }
  return (double)nts_inline_unit(s, (uint32_t)at);
}

static inline double nts_inline_char_code_at(const NtsString *s, double at) {
  at = nts_to_integer(at);
  if (at < 0 || at >= (double)s->length) {
    return (double)NAN;
  }
  return (double)nts_inline_unit(s, (uint32_t)at);
}

/* `charCodeAt` through a view (`hir::string_units`): the compiled program
 * loads a string's header once for every read that shares it, and these read
 * through what it loaded. Out of range is NaN, as for the string forms. */
static inline double nts_units_char_code_at_int(NtsUnits units, int64_t at) {
  if ((uint64_t)at >= (uint64_t)units.length) {
    return (double)NAN;
  }
  return (double)nts_units_at(units, (uint32_t)at);
}

static inline double nts_units_char_code_at(NtsUnits units, double at) {
  at = nts_to_integer(at);
  if (at < 0 || at >= (double)units.length) {
    return (double)NAN;
  }
  return (double)nts_units_at(units, (uint32_t)at);
}

/* One unsigned comparison catches a negative index too: it wraps to something
 * enormous, which is not less than the length. */
static inline uint32_t nts_check(const NtsArray *array, uint32_t index) {
  if (index >= array->header.length) {
    nts_bounds((double)index, array->header.length);
  }
  return index;
}

/* A double index must also be a whole number to name an element at all --
 * `xs[1.5]` is a property in JavaScript, not a slot. NaN fails the first
 * comparison. */
static inline uint32_t nts_index(const NtsArray *array, double index) {
  if (!(index >= 0.0 && index < (double)array->header.length &&
        index == (double)(uint32_t)index)) {
    nts_bounds(index, array->header.length);
  }
  return (uint32_t)index;
}

/* The slot a *write* wants, growing the array by one where the write is an
 * append.
 *
 * `xs[xs.length] = v` extends an array in JavaScript, and this compiler aborted
 * on it -- `nts: refused: index 1 is outside [0, 1)`, with no diagnostic and no
 * artifact, which is a worse failure than a refusal. Filling an array by index
 * is how `var xs = []; xs[0] = a; xs[1] = b;` is written, and it is 26 files of
 * the slice-1 `test/language` population on its own.
 *
 * **Split the way `nts_array_push` is split, and for the reason its comment
 * gives.** The check is what runs every time and belongs at the call site; the
 * growth is a `malloc`, a copy and a free, happens log n times, and belongs
 * behind a call. `nts_append_slot` is that call, and the common path -- an
 * index already in range -- is the same two comparisons `nts_index` makes.
 *
 * A store at the length appends. A store further out fills the intervening
 * slots when the element representation has a hole: a marked `undefined`
 * in a tagged slot.
 *
 * Under reference counting, the append initializes a new counted slot before
 * the store's ownership sequence loads its previous contents. */
uint32_t nts_append_slot(NtsArray *array, double index);

static inline uint32_t nts_slot_or_grow(NtsArray *array, double index) {
  if (index >= 0.0 && index < (double)array->header.length &&
      index == (double)(uint32_t)index) {
    return (uint32_t)index;
  }
  return nts_append_slot(array, index);
}

/* The same, for an index the compiler already narrowed to an integer. One
 * unsigned comparison catches a negative, exactly as in `nts_check`. */
static inline uint32_t nts_check_or_grow(NtsArray *array, uint32_t index) {
  if (index < array->header.length) {
    return index;
  }
  return nts_append_slot(array, (double)index);
}

/* The two above as symbols, for a backend that cannot call a `static inline`:
 * the LLVM one. */
uint32_t nts_slot_or_grow_fn(NtsArray *array, double index);
uint32_t nts_check_or_grow_fn(NtsArray *array, uint32_t index);

/* The same two checks over a view, whose length is computed rather than read
 * out of a header -- a view built without one follows its buffer through
 * `resize`, so there is no stored count to compare against. A detached view
 * reports zero and every index is out of range, which is what the language
 * says: reading one is `undefined` rather than a fault. */
static inline uint32_t nts_view_check(const NtsView *view, uint32_t index) {
  double length = nts_view_length(view);
  if ((double)index >= length) {
    nts_bounds((double)index, (uint32_t)length);
  }
  return index;
}

static inline uint32_t nts_view_index(const NtsView *view, double index) {
  double length = nts_view_length(view);
  if (!(index >= 0.0 && index < length && index == (double)(uint32_t)index)) {
    nts_bounds(index, (uint32_t)length);
  }
  return (uint32_t)index;
}

/* JavaScript ToInt32: total, and wraps rather than trapping.
 *
 * The first branch is the case that actually happens. A double whose truncation
 * fits in int32 needs only truncating, which is one instruction; the general
 * path costs calls to trunc and fmod and is 2.6x slower. NaN fails both
 * comparisons and falls through to the isfinite check. */
static inline int32_t nts_to_int32(double x) {
  /* The common case: already in range, so the hardware conversion is the
   * answer and it truncates toward zero exactly as ToInt32 says. */
  if (x > -2147483649.0 && x < 2147483648.0) {
    return (int32_t)x;
  }

  /* Out of range, which `x | 0` after any real arithmetic usually is: a
   * product of two int32s is not one. This used to reduce modulo 2^32 with
   * `fmod`, which is a library call of roughly a hundred cycles -- and in a
   * loop that is the whole cost of the loop. Reading the exponent and shifting
   * the mantissa does the same reduction in about ten instructions, none of
   * them a call.
   *
   * NaN and the infinities fall out of the same test: their exponent is 1024,
   * which is past the point where every one of the low thirty-two bits is
   * zero, so they return 0 -- which is what ToInt32 says they are. */
  uint64_t bits;
  memcpy(&bits, &x, sizeof bits);
  const int exponent = (int)((bits >> 52) & 0x7FFu) - 1023;
  if (exponent < 0) {
    /* |x| < 1, so truncation is zero -- including for -0. */
    return 0;
  }
  if (exponent > 83) {
    /* A multiple of 2^32 (or NaN, or an infinity): nothing in the low
     * thirty-two bits. */
    return 0;
  }
  const uint64_t mantissa = (bits & 0xFFFFFFFFFFFFFull) | 0x10000000000000ull;
  uint32_t magnitude;
  if (exponent < 52) {
    magnitude = (uint32_t)(mantissa >> (52 - exponent));
  } else {
    /* Only the low thirty-two bits survive, so the shift is done in
     * thirty-two and cannot overflow out of the range that matters. */
    magnitude = (uint32_t)mantissa << (exponent - 52);
  }
  /* Negation in unsigned arithmetic: `-(int32_t)0x80000000` is undefined, and
   * that value is reachable. */
  return (bits >> 63) != 0 ? (int32_t)(0u - magnitude) : (int32_t)magnitude;
}

/* JavaScript ToUint32. As above; the fast path is the non-negative half of the
 * uint32 range. */
static inline uint32_t nts_to_uint32(double x) {
  if (x >= 0.0 && x < 4294967296.0) {
    return (uint32_t)x;
  }
  if (!isfinite(x)) {
    return 0;
  }
  double m = fmod(trunc(x), 4294967296.0);
  if (m < 0.0) {
    m += 4294967296.0;
  }
  return (uint32_t)m;
}

/* What a typed array stores. `u8[i] = v` is not a cast: ECMAScript truncates
 * toward zero and takes the result modulo the width, sending every non-finite
 * value to zero, so `u8[i] = 300` stores 44, `u8[i] = 1.7` stores 1, and
 * `u8[i] = NaN` stores 0. C's `(uint8_t)someDouble` is *undefined behaviour*
 * for all three, which is why the compiler emits a named conversion rather
 * than letting the backend cast.
 *
 * Each is ToUint32 and then a truncation, which is the same value: 2^32 is a
 * multiple of 2^8 and of 2^16, so reducing modulo the larger first changes
 * nothing. That reuses the fast path above -- one comparison and a hardware
 * conversion for a value already in range -- instead of a second `fmod`.
 *
 * The signed forms subtract rather than casting a too-large unsigned value,
 * whose result is implementation-defined before C23. The subtraction lands in
 * range, so the cast that follows it is not. */
static inline uint8_t nts_to_uint8(double x) {
  return (uint8_t)nts_to_uint32(x);
}

static inline int8_t nts_to_int8(double x) {
  const uint8_t u = (uint8_t)nts_to_uint32(x);
  return u < 128u ? (int8_t)u : (int8_t)((int)u - 256);
}

static inline uint16_t nts_to_uint16(double x) {
  return (uint16_t)nts_to_uint32(x);
}

static inline int16_t nts_to_int16(double x) {
  const uint16_t u = (uint16_t)nts_to_uint32(x);
  return u < 32768u ? (int16_t)u : (int16_t)((int)u - 65536);
}

/* JavaScript `%` over two int32 operands, answered as a number: the C form of
 * `specialize::integral_remainder`, which says why it is exact. A zero divisor
 * is NaN. A divisor of -1 divides by 1 instead, because INT32_MIN % -1
 * overflows the division (undefined here, a trap on x86) and both answer a
 * zero. A zero remainder of a negative dividend is -0. The LLVM backend's
 * selects are the same rule. */
static inline double nts_rem_i32(int32_t a, int32_t b) {
  const int32_t r = a % (b == 0 || b == -1 ? 1 : b);
  if (b == 0) {
    return NAN;
  }
  return r == 0 && a < 0 ? -0.0 : (double)r;
}

/* JavaScript `<<`: the count masks to five bits, and shifting a negative value
 * left is defined rather than undefined. */
static inline int32_t nts_shl(int32_t a, int32_t b) {
  return (int32_t)((uint32_t)a << ((uint32_t)b & 31u));
}

/* JavaScript `>>`: arithmetic, spelled so it does not depend on the
 * implementation's choice for a negative operand. */
static inline int32_t nts_shr(int32_t a, int32_t b) {
  uint32_t n = (uint32_t)b & 31u;
  if (a < 0) {
    return (int32_t)~(~(uint32_t)a >> n);
  }
  return (int32_t)((uint32_t)a >> n);
}

/* JavaScript `>>>`: logical, and the one bitwise result that is uint32 rather
 * than int32. */
static inline uint32_t nts_ushr(int32_t a, int32_t b) {
  return (uint32_t)a >> ((uint32_t)b & 31u);
}

/* JavaScript Math.round (ES 21.3.2.28), which is not C's round and is not
 * `floor(x + 0.5)` either.
 *
 * Three things it has to get right:
 *
 *   - A half goes toward *positive infinity*, not away from zero. C's
 *     round(-1.5) is -2; this is -1.
 *   - A value that is already an integer comes back unchanged. `floor(x + 0.5)`
 *     does not manage that near 2^53, where 0.5 is below the spacing between
 *     representable doubles: 9007199254740991 + 0.5 rounds to an even neighbour
 *     and the answer comes out one too small. Differential testing against node
 *     found it there.
 *   - Something in [-0.5, 0) rounds to *negative* zero, and `1 / -0` is not
 *     `1 / 0`, so the sign is observable and cannot be dropped. */
static inline double nts_round(double x) {
  if (!isfinite(x)) {
    return x;
  }
  const double lower = floor(x);
  if (lower == x) {
    /* Already an integer. Returning it rather than recomputing also keeps
     * the sign of a negative zero. */
    return x;
  }
  const double rounded = (x - lower >= 0.5) ? lower + 1.0 : lower;
  if (rounded == 0.0 && x < 0.0) {
    return -0.0;
  }
  return rounded;
}

/* `substring` into the frame, with the case a tokenizer is spelled out here.
 *
 * Two indices the caller already computed as positions in this string, in
 * order, and a narrow source: then clamping is a comparison, the width question
 * is already answered, and the whole operation is a header and a `memcpy`.
 * Anything else -- a negative index, a fraction, a reversed pair, a wide source
 * -- goes to the general form.
 *
 * Worth spelling out because the out-of-line call re-derives what the caller
 * knew: the compiler held two `int32`s and widened them to doubles to pass
 * them, and the callee's first act was to work out that they were whole and in
 * range. The same trade as `nts_unit`, made for the same reason -- the work is
 * a copy, and the call around it was most of the cost.
 *
 * The order of the tests is load-bearing. `from` and `to` are proved to be in
 * `[0, length]` *before* either is converted, because converting a double
 * outside `uint32` is undefined rather than merely wrong. A NaN fails every
 * comparison and leaves by the same door. */
static inline NtsString *nts_str_substring_into(NtsHeader *into,
                                                const NtsString *s, double from,
                                                double to) {
  if (into != 0 && from >= 0.0 && to >= from && to <= (double)s->length &&
      (s->flags & NTS_TWO_BYTE) == 0) {
    const uint32_t start = (uint32_t)from;
    const uint32_t end = (uint32_t)to;
    if (from == (double)start && to == (double)end) {
      const uint32_t length = end - start;
      into->descriptor = &nts_desc_string1;
      into->reserved = NTS_IMMORTAL;
      into->flags = nts_str_inline_flags(0) | nts_str_facts(s);
      into->length = length;
      NTS_STRING_DATA(into) = (unsigned char *)into + NTS_STRING_UNITS;
      unsigned char *bytes = NTS_ELEMENTS(into, unsigned char);
      memcpy(bytes, NTS_ELEMENTS(s, const unsigned char) + start, length);
      return into;
    }
  }
  return nts_str_substring_general(into, s, from, to);
}

/* JavaScript Math.min: NaN wins, and -0 is below 0. C's fmin does neither. */
static inline double nts_min(double a, double b) {
  if (isnan(a) || isnan(b)) {
    return (double)NAN;
  }
  if (a == 0.0 && b == 0.0) {
    return signbit(a) ? a : b;
  }
  return a < b ? a : b;
}

/* JavaScript Math.max. See nts_min. */
static inline double nts_max(double a, double b) {
  if (isnan(a) || isnan(b)) {
    return (double)NAN;
  }
  if (a == 0.0 && b == 0.0) {
    return signbit(a) ? b : a;
  }
  return a > b ? a : b;
}

/* Two kinds of abort, and the difference is not cosmetic.
 *
 * A *refusal* is the program correctly declining something the language does
 * not permit for the input it was given: an index outside an array, a string
 * longer than a string can be, an array length that is not one. JavaScript
 * throws there, and a compiled program that has no exceptions yet stops
 * instead. Neither side produces a value, so a differential has nothing to
 * compare and the case is skipped.
 *
 * Everything else is a *defect*: an invariant this runtime maintains that has
 * been broken. Reading a number from a promise holding a reference, an
 * unbalanced checkpoint, a task posted before a host exists.
 *
 * The prefix is how a harness tells them apart. It used to match on the text of
 * one message, which meant two other perfectly good refusals read as defects
 * the first time anything checked. Saying which kind it is belongs here, where
 * the answer is known. */
#define NTS_REFUSED "nts: refused: "

/* --- Tasks, the host seam, and the checkpoint (docs/language/async.md)
 * ---------------
 *
 * The runtime owns language behavior; the host owns execution environment
 * behavior. Promise ordering is specified and observable, so it stays here. The
 * loop is the host's, and the host reaches it through the vtable below and
 * nothing else.
 */

/* A unit of deferred work.
 *
 * `run` is a *compiler-emitted trampoline*, not a runtime closure wrapper: it
 * knows the exact signature of the thing it calls, because the call site did.
 * That is also what keeps the drain the caller of a tick callback rather than
 * something between them, which a stack trace can see.
 *
 * `state` is usually a managed object, and a queued task owns a reference to
 * it. Whoever holds the task must eventually either run it or drop it -- both
 * give the reference back. A host that discards a task on teardown without
 * saying so leaks the frame and everything it holds. */
typedef struct NtsTask {
  NtsTaskEntry run;
  /* Release `state` without running. Null when there is nothing owned. */
  NtsTaskEntry drop;
  void *state;
} NtsTask;

typedef uint64_t NtsTimerId;

typedef enum NtsHostPumpResult {
  NTS_HOST_PUMP_IDLE,
  NTS_HOST_PUMP_TURN,
  NTS_HOST_PUMP_BUSY
} NtsHostPumpResult;

/* Scheduling and optional synchronous progress for an embedding host.
 * Scheduling, cancellation, accounting and thread queries do not run language
 * callbacks inline or raise language values. Only pump_one may run them. */
struct uv_loop_s;

typedef struct NtsHost {
  /* Run after the current task *and* after a complete checkpoint. That
   * ordering is what `setImmediate` is built on, so it is specified here
   * rather than left for each host to reproduce. */
  void (*post_task)(void *state, NtsTask task);

  /* Run after at least `delay_ms`. The id is what `clearTimeout` cancels. */
  NtsTimerId (*post_delayed)(void *state, NtsTask task, double delay_ms,
                             bool repeating);
  void (*cancel_delayed)(void *state, NtsTimerId id);
  double (*timer_now)(void *state);
  void (*timer_refer)(void *state, NtsTimerId id, bool referenced);

  /* The only operation callable from a thread the runtime does not own.
   * Every foreign completion goes through it before touching the heap:
   * resolving a promise is a heap mutation. */
  void (*post_from_any_thread)(void *state, NtsTask task);

  /* For assertions, and cheap enough to leave on. */
  bool (*is_owner_thread)(void *state);

  /* Optional, and null for every host but a Blink renderer. Supplying it
   * means the host owns checkpointing: our queues and our drain are both
   * disabled, so there is one queue and one ordering. */
  void (*enqueue_microtask)(void *state, NtsTask task);

  /* Optional: run one event-loop turn, blocking for registered work if
   * necessary. TURN means a turn ran, not that a particular promise advanced;
   * IDLE means no registered work remains. Either can settle a promise, so
   * callers must inspect its state again. BUSY refuses recursive loop entry.
   * NULL means synchronous driving is unavailable. A host with its own
   * microtasks must checkpoint them before returning from a turn. */
  NtsHostPumpResult (*pump_one)(void *state);

  /* `delta` operations the program awaits began (+1) or ended (-1): a host
   * whose loop ends when it runs out of registered work keeps running while
   * any is outstanding, since the completion that settles it is still to
   * come -- from another thread, through `post_from_any_thread`, which is
   * not registered work. Called on the owner thread. NULL only for a host
   * whose loop outlives the program anyway, and a host says so where it
   * fills this in: a host that leaves it out has a console program exit
   * with an answer still on its way, and nothing says why. */
  void (*pending)(void *state, int delta);

  void *state;

  /* Optional owner-thread access to the host's native I/O loop. Acquiring it
   * may activate a lazy host. Immutable after installation; NULL for hosts
   * that do not expose libuv. */
  struct uv_loop_s *(*loop)(void *state);
} NtsHost;

/* An environment: one runtime's heap, queues, host and diagnostics.
 *
 * Opaque here on purpose. Everything that reads a field of it is inside
 * `nts_runtime.c`, and keeping the layout private is what lets the hot fields
 * be reordered on a measurement without recompiling anything that includes
 * this header.
 *
 * A managed reference never crosses between two of these, which is why
 * `nts_retain` can be a plain increment. */
typedef struct NtsEnvironment NtsEnvironment;

/* What `enter` saves so `leave` can put it back. */
typedef struct NtsEnvironmentScope {
  NtsEnvironment *previous;
} NtsEnvironmentScope;

/* Make `environment` the one this lane is running in, returning the previous
 * one for `nts_environment_leave` to restore. Entries nest. */
NtsEnvironmentScope nts_environment_enter(NtsEnvironment *environment);
void nts_environment_leave(NtsEnvironmentScope *scope);

/* The environment this lane is running in. Never null: a program that never
 * asks for one still has exactly one. */
NtsEnvironment *nts_environment_current(void);

/* The Web-platform runtime this environment owns.
 *
 * One managed reference, because the contract gives an environment its
 * "host capabilities, task/microtask queues, recursion depth, external-work
 * liveness, close state, **and Web-platform runtime**" -- and that last one is
 * a TypeScript object, so the environment needs a slot for it and compiled
 * code needs typed access to that slot. This is what replaces a module-level
 * `let` in shared TypeScript, which would be shared by every environment in
 * the process -- the bug the seam exists to prevent, and one that works
 * perfectly until the second environment exists.
 *
 * Installing retains; installing over releases the previous; closing the
 * environment releases what it holds. Reading before installation aborts
 * rather than answering null -- the choice `nts_require_host` makes, and it
 * keeps the declared TypeScript return non-nullable so bootstrap does not
 * depend on the absence representation.
 *
 * `NtsHeader *` here, and the class the program declared at the call site:
 * these are in `erases_class` and `erases_result` for the reason
 * `nts_promise_fulfill_reference` is. The runtime stores one reference slot
 * and cannot name a class the program invented. */
void nts_environment_install_platform(NtsHeader *runtime);
NtsHeader *nts_environment_platform(void);
/* Whether there is one to read, without reading it.
 *
 * The pair, rather than a nullable accessor, and for the reason the paragraph
 * above gives for aborting: a `_or_null` form would put the absence into the
 * declared TypeScript return, and bootstrap would then depend on how absence is
 * represented. This composes with the non-nullable accessor instead -- ask,
 * then read -- and adds no representation.
 *
 * The asking is what the Web-platform lane needed. `File`'s constructor calls
 * the runtime unguarded and a program with none installed throws, which is
 * accepted; `Event` cannot, because `AbortController`, `AbortSignal` and
 * `EventTarget` are usable with no runtime installed and 41 host tests rely on
 * it. `Event.timeStamp` is zero where there is no clock rather than a throw.
 *
 * Deliberately not `NTS_READS_ONLY`. It reads a slot `install` writes, and
 * `pure` would let a compiler answer a second call from the first across an
 * installation.
 *
 * **Asking is still a call.** This is safe to call and cannot throw, and that
 * says nothing about the binding a host puts in front of it: a profile that
 * declares it in TypeScript and forgets to supply the intrinsic gets a
 * `ReferenceError` where a `false` was wanted, from inside whatever was trying
 * to be careful. That happened -- `Event`'s constructor guarded correctly, the
 * guard threw, and it surfaced three tests away as a listener called zero
 * times, which names nothing. A precondition this function cannot state and
 * its callers cannot see is worth stating here. */
bool nts_environment_has_platform(void);

/* A second environment, and its close.
 *
 * `destroy` refuses one that is current, one that is the default, and one that
 * still holds live objects -- the last because unlinking it would subtract its
 * allocations from every process-wide total, so a leak inside a closed
 * environment would read as *less* memory rather than more. */
NtsEnvironment *nts_environment_create(void);
void nts_environment_destroy(NtsEnvironment *environment);

void nts_host_install(const NtsHost *host);

/* Replace only the owner-thread operations of an installed host. This is a
 * host API, never a call emitted for a language operation. It asserts the
 * installed host's owner identity. post_task, post_delayed, cancel_delayed,
 * pump_one and pending are read only by that owner; activation may replace
 * them once work requires a real loop. The foreign-post entry, owner query,
 * checkpoint policy, loop accessor and state remain immutable after
 * installation, so a foreign post may race this transition without reading a
 * changing field. */
void nts_host_activate(const NtsHost *host);

/* Native runtime I/O asks its installed host before falling back to a loop.
 * Host API only: NULL when no host exposes a loop. */
struct uv_loop_s *nts_host_loop(void);

/* Run a task with the checkpoint around it. Hosts call *this*, never
 * `task.run`, so a host cannot omit a checkpoint by forgetting. */
void nts_task_run(NtsTask task);

/* Post to the host. Thin, but they are where the ownership contract is
 * documented, and where the owner-thread assertion lives. */
void nts_post_task(NtsTask task);
/* The delay a host is given: whole milliseconds, not negative, bounded. The
 * contract rather than a host's business -- leaving it to each host gave two
 * hosts that ordered the same program differently. Exposed because a host's
 * own tests want to say what it will be handed. */
double nts_delay(double delay_ms);
NtsTimerId nts_post_delayed(NtsTask task, double delay_ms, bool repeating);
void nts_cancel_delayed(NtsTimerId id);
void nts_post_from_any_thread(NtsTask task);
bool nts_is_owner_thread(void);
/* An operation the program is waiting on is outstanding: begun with
 * `nts_pending_begin` once it has started, ended with `nts_pending_end` once
 * its result has been delivered -- or once it failed to start, which is the
 * path a caller forgets. While any is outstanding the host keeps the program
 * alive (`NtsHost.pending`), as node keeps it alive for an fs request or a
 * fetch: anything whose result the program can observe. Precondition: the
 * owner thread, for both -- the count is the environment's, and a
 * completion on another thread ends it after it is carried home. An end with
 * nothing outstanding ends the process by name. */
void nts_pending_begin(void);
void nts_pending_end(void);
uint32_t nts_pending_count(void);

/* The two queues. */
void nts_enqueue_microtask(NtsTask task);
void nts_enqueue_tick(NtsTask task);

/* Nesting, by depth: a capability may re-enter compiled code synchronously and
 * only the outermost return is a checkpoint. */
void nts_enter(void);
void nts_leave(void);

/* Settings that belong to whoever owns the process: the allocator's policy.
 *
 * A standalone program's `main` calls this before anything else, and the bench
 * driver does the same so a row measures what `nts build` produces. A library
 * build never does: an addon or an embedded runtime lives in node's or
 * Chromium's process, and retuning that process's allocator from inside it
 * would be one library changing the behaviour of every other. */
void nts_process_start(void);

/* Whether the current thread's stack pointer is past its limit: one compare
 * and one branch, inlined by LTO; the first check on a thread sets the limit
 * from that thread's stack. The compiled caller owns the language throw. */
bool nts_stack_exhausted(void);
/* The check of a body whose stack overflow nothing in the program catches, in
 * a product whose uncaught throw ends the process: returns while the stack has
 * room, and past the limit prints what `nts_uncaught` prints for the
 * RangeError, without one being made, and exits 1. One call that returns,
 * not a check and a stop: a block that ends the process leaves LLVM's
 * shrink-wrapping no restore point every exit of the frame passes, so the
 * recursion's prologue moved onto its frameless base case. */
void nts_stack_check_or_exit(void);

/* The process's command line, as node gives one to a single executable
 * application (docs/targets/native.md, Products).
 *
 * A standalone program's `main` hands its `argc` and `argv` over once, before
 * module evaluation; only the pointers are kept, which the C standard says
 * live as long as the process. A library never captures: its process is its
 * host's, and a host embedding one may call this itself. On Windows `main`
 * is `wmain`, node's own entry, and `argv` is the C runtime's wide one: the
 * narrow `argv` would be in the ANSI code page.
 *
 * The readers follow node's SEA rule (`FixupArgsForSEA`, then
 * `patchProcessObject` with `expandArgv1` off): `argv` is the executable's
 * resolved path, then `argv[0]` as it was invoked, then every argument
 * verbatim; `argv0` is `argv[0]` as invoked; `execArgv` is empty, since nothing
 * on the line is the engine's.
 *
 * Each value is made on its first read, once per environment, and every read
 * after answers the same object, retained for its caller -- node's
 * `process.argv` is one array, so a write to it is seen by the next read. The
 * environment holds it for its life, counted in `nts_permanent_count`.
 *
 * A read with nothing captured is refused: an empty line would be a wrong
 * answer that looks right. `nts_command_line_captured` says which. */
#if defined(_WIN32)
typedef wchar_t NtsCommandLineChar;
#else
typedef char NtsCommandLineChar;
#endif
void nts_command_line_capture(int argc, NtsCommandLineChar **argv);
bool nts_command_line_captured(void);
NtsArray *nts_command_line_argv(void);
NtsString *nts_command_line_argv0(void);
NtsArray *nts_command_line_exec_argv(void);

/* Run a complete checkpoint now -- ticks, then microtasks, to a fixpoint --
 * from *inside* a task.
 *
 * For a capability that runs several callbacks in one task and whose profile
 * puts a checkpoint between them. Node's timers are exactly that: a batch is
 * decided at wakeup and runs to completion, and `runNextTicks` goes between
 * each callback, so a `nextTick` queued by the first runs before the second.
 * Transcribed from node v24:
 *
 *   setTimeout(() => { push("A"); nextTick(() => push("tick-A"));
 *                                 queueMicrotask(() => push("micro-A")); }, 5);
 *   setTimeout(() => push("B"), 5);
 *   setTimeout(() => push("C"), 6);
 *   -> A -> tick-A -> micro-A -> B -> C
 *
 * It is the *whole* checkpoint and not a tick drain: `micro-A` lands before
 * `B`. And the batch is one wakeup -- blocking A for 50ms does not let an
 * immediate run between A and B -- so this cannot be had by ending the task
 * and letting `nts_leave` do it.
 *
 * `nts_enter`/`nts_leave` cannot serve: nested, only the outermost leave
 * checkpoints, which is deliberate and is what keeps a capability that
 * re-enters compiled code from checkpointing halfway through its own work.
 * This is the explicit form, for a caller that means it. */
void nts_checkpoint(void);

/* The end of a checkpoint a host owns.
 *
 * A host that supplied `enqueue_microtask` runs our microtasks in its own
 * checkpoint, and `nts_leave` and `nts_checkpoint` stand aside for it -- so
 * the half of a checkpoint that comes *after* the drain never ran: a rejection
 * nobody handled was neither reported nor released (the promise, its reason,
 * and whatever the reason held, for every rejection a Blink renderer saw), and
 * cycles were collected only when the root buffer filled. The runtime cannot
 * do it on its own, because only the host knows when its checkpoint ends: a
 * later microtask of the same checkpoint may still attach the handler a
 * rejection is waiting for, and reporting earlier would call it unhandled.
 *
 * So the host calls this once its checkpoint is complete -- Blink at the end
 * of `PerformCheckpoint`, where the Chromium lane's
 * `nts_blink_dom_end_checkpoint` already is. It does what our own checkpoint
 * does after its drain: collects cycles, then reports every rejection still
 * unhandled (`nts_uncaught`) and releases the rest. Outermost only, as there.
 * Aborts for a host without `enqueue_microtask`, whose checkpoint is
 * `nts_checkpoint` and which would otherwise be told nothing was wrong.
 *
 * Ticks are not drained: `nts_enqueue_tick` is node's `process.nextTick`,
 * which a Blink renderer does not have. */
void nts_host_checkpoint_end(void);

/* Whether either queue has anything left. For an embedder driving its own
 * loop, and for a test asserting quiescence. */
bool nts_has_pending_work(void);

/* --- Promises (docs/records/notebooks/async.md 5a)
 * -------------------------------------------
 *
 * The runtime never learns what a promise's value *is*, for the same reason it
 * never learns a closure's signature: whoever reads it was compiled knowing.
 * It still has to store it, so the payload is a closed two-slot union with a
 * tag -- the same closed set of machine representations as the typed-array
 * element table, written down rather than discovered.
 */

enum {
  NTS_PROMISE_PENDING = 0,
  NTS_PROMISE_FULFILLED = 1,
  NTS_PROMISE_REJECTED = 2
};

/* One reaction, as a managed object.
 *
 * A managed object rather than a bare `NtsTask` in a list because the
 * collector walks two shapes -- an array of references, and an object with
 * reference fields at fixed offsets -- and a dynamic list of triples is
 * neither. This is the second shape, and the list is the first, so nothing in
 * the collector needs a special case. */
typedef struct NtsReaction {
  NtsHeader header;
  void (*run)(void *state);
  void (*drop)(void *state);
  NtsHeader *state;
  /* The list is threaded through the reactions themselves rather than held
   * in an array: an array of references would need its own growth and its
   * elements are written through a `double`-typed helper. A chain of
   * fixed-offset objects needs neither, and one allocation per reaction is
   * what an array would have cost anyway. */
  struct NtsReaction *next;
} NtsReaction;

typedef struct NtsPromise {
  NtsHeader header;
  /* NTS_PROMISE_*. A byte, so `resolutions` fits in the padding below. */
  uint8_t state;
  /* Settled with a C handle -- `await file.query_info_async(...)`'s
   * `GFileInfo *` -- held in the payload under the `UNDEFINED` tag. Not
   * a value tag of its own: the tag space is full by construction, and a tag
   * above `NULL` would answer `typeof === "object"`. In the padding after
   * `state`, so a promise is no larger for it. */
  bool native;
  /* Whether anything ever subscribed to it, which is how an **unhandled
   * rejection** is told from a handled one.
   *
   * Set by `nts_promise_subscribe` whether the promise is pending or already
   * settled, because node's rule is per *turn*: a handler attached before the
   * microtask queue drains handles the rejection, and one attached after it
   * does not. So the flag records "somebody listened at some point" and the
   * drain decides.
   *
   * In the padding beside `native`, so a promise is no larger for it. */
  bool handled;
  /* How many times a pair of its resolving functions has been used: the
   * specification's `alreadyResolved`, counted per promise rather than stored
   * per pair. See `nts_promise_claim`.
   *
   * 32 bits is four billion resolving pairs for one promise, each a microtask
   * of thenable resolving thenable, which no program that finishes reaches.
   * `nts_promise_claim` aborts at the limit rather than wrapping, so that
   * "cannot happen" is not what correctness rests on, and so this is not a
   * reason to widen it.
   *
   * In the padding after `handled`, so a promise is no larger for it. */
  uint32_t resolutions;
  /* What it settled with, for either fulfilment or rejection.
   *
   * One representation for every fulfilment path: a number, a reference and
   * an erased value are the same sixteen bytes with different tags, so there
   * is no payload-kind enum beside this and no way for the two to disagree.
   * The descriptor lists this slot in its *erased* table, which is what lets
   * the collector follow it only when the tag says there is something to
   * follow.
   *
   * State selects the fulfilment or rejection reader. Exactly one home: a
   * settled reference lives here and nowhere else --
   * if it also lived in a plain reference slot, `nts_each_reference` would
   * visit it through both tables, every retain and release would be doubled,
   * and the second release would free something still in use. */
  NtsValue value;
  /* Newest first; reversed into subscription order when it settles, so the
   * chain holds exactly one strong reference to each reaction and there is
   * no aliasing tail pointer for the collector to double-count. */
  NtsReaction *reactions;
} NtsPromise;

NtsPromise *nts_promise_new(void);

/* Settle it. A promise settles once: a second call is ignored rather than
 * refused, because that is what the specification says and programs rely on
 * it. Each asserts the owner thread. */
void nts_promise_fulfill_void(NtsPromise *promise);
void nts_promise_fulfill_number(NtsPromise *promise, double value);
void nts_promise_fulfill_boolean(NtsPromise *promise, bool value);
void nts_promise_fulfill_reference(NtsPromise *promise, NtsHeader *value);
/* The same, with the tag supplied rather than derived.
 *
 * What the compiler calls, because the compiler already knows: it emitted the
 * type. `nts_promise_fulfill_reference` derives the tag by reading the
 * header's descriptor, which is two comparisons that only exist because its
 * caller did not say. A caller that knows should not pay to be asked.
 *
 * `absent` is the tag a null `value` has: `undefined`'s or `null`'s, or `tag`
 * again where the caller cannot say, and then a reader of an unknown value
 * stops by name (`nts_promise_value`). */
void nts_promise_fulfill_tagged(NtsPromise *promise, NtsHeader *value,
                                uint32_t tag, uint32_t absent);
/* Settle with a value whose kind is not known until run time.
 *
 * The plain case of storing what it is given: every other fulfilment helper is
 * this one with the tag known at compile time, so a promise's payload is not a
 * special shape and the readers below differ only in what they assert. */
void nts_promise_fulfill_value(NtsPromise *promise, NtsValue value);
/* Settle with a C handle, into the promise's own slot for one. */
void nts_promise_fulfill_pointer(NtsPromise *promise, void *pointer);
void nts_promise_reject(NtsPromise *promise, NtsHeader *reason);
/* Reject `promise` with an Error named `name` whose message is `message`, both
 * copied: what a host that answered a promise rejects it with -- a
 * DOMException's name and message, as an @ntsThrows call surfaces one.
 * Defined by the program, which alone has its Error's layout, in every
 * program that declares a foreign function answering a promise. */
void nts_promise_reject_error(NtsPromise *promise, const char *name,
                              const char *message);

/* Run `reaction` when it settles, or on the microtask queue if it already has.
 * Already-settled does *not* run inline: that would change the tick count,
 * which is observable through interleaving. */
void nts_promise_subscribe(NtsPromise *promise, NtsTask reaction);

/* The same, for a state that is suspended on `promise` and gives the reaction
 * its own count: an `async` function's frame at an `await`. The state holds the
 * promise, so the two can be garbage from here on with no count having fallen.
 * This offers the state to the cycle collector and can start a collection. */
void nts_promise_suspend(NtsPromise *promise, NtsTask suspended);

/* What a settled promise holds, for the resumed frame that has to read it.
 *
 * The compiler knows which one to call, because the payload's representation is
 * in the type. A number read out of a promise that settled with a reference
 * would be a pointer reinterpreted as a double, so these assert rather than
 * guess. */
double nts_promise_number(const NtsPromise *promise);
bool nts_promise_boolean(const NtsPromise *promise);
NtsHeader *nts_promise_reference(const NtsPromise *promise);
/* The C handle a promise fulfilled with through `nts_promise_fulfill_pointer`.
 */
void *nts_promise_pointer(const NtsPromise *promise);
/* The erased reader, for the case the sentence above does not cover: when the
 * awaited type is `unknown` the compiler cannot know which of the two readers
 * to call, which is exactly why neither of them will do. Asserts only that the
 * promise is fulfilled: whatever it holds, the tag says what it is, and that
 * is true whichever helper settled it. */
NtsValue nts_promise_value(const NtsPromise *promise);

/* The tag a reference should carry, read from what it actually is.
 *
 * Derived rather than passed, so a typed fulfilment cannot record the wrong
 * one: `nts_promise_fulfill_reference` knows it has a reference and not
 * whether it is a string, and a promise raced into an erased `await` would
 * then answer `typeof` with "object" for a string. The header knows. */
uint32_t nts_tag_of_reference(const NtsHeader *object);

/* `xs[i]` where a guard proved `xs` is an array and said nothing about what it
 * holds. Reads the slot through the descriptor's `element` kind and `size`,
 * answers `undefined` out of range as JavaScript does, and refuses rather than
 * guesses when the descriptor does not say. The result is owned. */
NtsValue nts_array_element(NtsValue array, double index, uint32_t null_slot);

/* The live count of actual array storage. Array identity alone includes tuples,
 * whose fields have no indexed storage count; those refuse by name. Borrows. */
uint32_t nts_array_length(NtsValue array);

/* Whether the resumed state machine has to propagate a rejection rather than
 * read a value. A rejected promise has no payload and both readers above
 * assert, so an `await` asks this first. */
NTS_READS_ONLY bool nts_promise_is_rejected(const NtsPromise *promise);
/* Reject `result` with whatever `source` was rejected with. One call, so the
 * reason never has to become a typed value on the compiler's side. */
void nts_promise_reject_with(NtsPromise *result, const NtsPromise *source);
/* Why it rejected, as a value a `catch` binding can hold.
 *
 * The sentence above is the reason this did not exist: while a rejection could
 * only be *forwarded*, the reason never had to be named. `try { await p }
 * catch (e)` is exactly the case that names it, and `e` is `unknown` -- so the
 * answer is the stored tagged value, exactly as `nts_promise_value` reads a
 * fulfilment. Primitive values, explicit null and undefined, and reference
 * identity all survive. The promise must be rejected before this read.
 *
 * **Returns a borrow, and so do `nts_promise_value` and
 * `nts_promise_reference`.** The promise owns the count; the caller must
 * **not** release what it reads.
 *
 * This had to be written down because it was not, and the two sides disagreed.
 * `nts_promise_fulfill` and `nts_promise_reject` each retain, so a promise owns
 * exactly one count on its payload -- and lowering released what it read here,
 * destroying that count. The slot then dangled and the cycle collector walked
 * it. Found under `--rc` with ASan by the GTK lane, from
 * `g_file_make_directory_finish` failing an assertion on a heap corrupted long
 * before; reduced to `await` on a promise fulfilled with an object, with no
 * rejection involved at all.
 *
 * **The contract here was already right and asserted** --
 * `runtime/c/tests/erased.c` checks "reading does not retain again" and
 * "releasing the promise releases the string" -- so the repair belongs at the
 * caller, and these three are named in `own::RUNTIME_LENDS_A_SLOT`. Retaining
 * here instead would have been the same bug pointing the other way, which is
 * what `nts_array_same` says about its own history. */
/* Not `NTS_READS_ONLY`: it ends the program by name on a promise that is not
 * rejected, and a `pure` call may be deleted or assumed to return. */
NtsValue nts_promise_reason(const NtsPromise *promise);
/* Which of `NTS_PROMISE_PENDING`, `_FULFILLED` and `_REJECTED` a promise is in.
 *
 * A promise's state is not reachable from JavaScript: node reads it through
 * V8's `Promise::State`, and `util.inspect` is what wants it, so that it can
 * print `Promise { <pending> }` rather than `{}`. There is no V8 here and the
 * state is a field of a struct this runtime allocates, so the seam is a reader
 * rather than a binding.
 *
 * A `double` because that is the one numeric representation the lowering has to
 * hand, and converting at the boundary is one place rather than every call. */
NTS_READS_ONLY double nts_promise_state(const NtsPromise *promise);

typedef enum NtsPromiseJoinResult {
  NTS_JOIN_PENDING,
  NTS_JOIN_FULFILLED,
  NTS_JOIN_REJECTED,
  NTS_JOIN_UNSUPPORTED,
  NTS_JOIN_WRONG_THREAD,
  NTS_JOIN_REENTRANT
} NtsPromiseJoinResult;

/* Borrow a promise in the current environment and wait for settlement.
 * Call between tasks on its owner's thread; calling from a task, checkpoint
 * or another join returns REENTRANT. WRONG_THREAD is checked before reading
 * the promise. The caller keeps its owning reference throughout this call.
 *
 * Drain a checkpoint, then drive individual host turns until settlement.
 * PENDING means the host has no registered work; UNSUPPORTED means a pending
 * promise needs a host which cannot be driven synchronously. Neither is a
 * settlement. Future unregistered work on another thread is not loop liveness:
 * register that work with the host, or use checkpoints after its completion.
 * Read a fulfilled value with nts_promise_value, a rejection with
 * nts_promise_reason. The current turn's full checkpoint finishes before
 * returning; unrelated repeating timers do not have to stop. */
NtsPromiseJoinResult nts_promise_join(NtsPromise *promise);
/* Reject with any supported tagged value. Retains once into the same owned
 * settlement slot as fulfilment; the descriptor visits a managed reason once.
 * The reference-only helper above derives its tag, and a null reference there
 * continues to mean undefined. This helper preserves an explicit null tag.
 * A second settlement is ignored before inspecting the supplied value. */
void nts_promise_reject_value(NtsPromise *promise, NtsValue reason);
/* Settle `outer` with whatever `inner` settles to, two microtasks later.
 * `async function f() { return g(); }` -- see the definition for why two. */
void nts_promise_adopt(NtsPromise *outer, NtsPromise *inner);
/* Whether the resolving functions numbered `pair` may still resolve `promise`,
 * spending them if so. A `resolve` or `reject` asks this before it settles.
 *
 * The specification gives each pair of resolving functions a shared
 * `alreadyResolved` flag, and it is a different thing from being settled:
 * `resolve(p)` with a promise or thenable leaves the promise pending until
 * `p` settles, and a second `resolve(v)` in that window must be ignored. The
 * fulfilment helpers above only refuse a promise that has already settled, so
 * without this `new Promise(r => { r(later); r(1); })` answered 1 where node
 * waits for `later`.
 *
 * Counted per promise rather than stored per pair, because at most one pair of
 * a promise is live at a time. The executor's pair is 0 and is live until
 * used. A thenable job makes the next pair, numbered by the count after that
 * use. So a pair is live exactly when its number equals `resolutions`, which
 * is one field in the padding where a flag per pair would be an allocation per
 * pair. */
bool nts_promise_claim(NtsPromise *promise, uint32_t pair);
/* The number of the resolving functions that may resolve `promise` now: the
 * pair a thenable job makes, after its `resolve(thenable)` spent the one
 * before. See `nts_promise_claim`. */
NTS_READS_ONLY uint32_t nts_promise_pair(const NtsPromise *promise);
/* Run a closure as a microtask: HostEnqueuePromiseJob, for a job the compiler
 * builds rather than one the runtime does. `NewPromiseResolveThenableJob`'s
 * body is a call of the thenable's own `then`, which only the program can
 * make, so the program makes the job and this queues it. `slot` is the
 * closure's call slot, as `nts_set_timeout` takes it. */
void nts_enqueue_job(NtsHeader *callback, double slot);
/* Resolve with a value whose kind is known only at run time: the
 * specification's promise resolve function, for the one case the compiler
 * cannot decide from a type. A promise is adopted, exactly as
 * `nts_promise_adopt` adopts one whose type says so; anything else fulfils.
 *
 * `nts_promise_fulfill_value` is the store and stays one. This is what
 * `await x` with `x: unknown` means, and it used to be the store: the outer
 * promise was fulfilled *with* the inner one, and the reader that expected a
 * number found a promise and aborted. Node awaits the inner. */
void nts_promise_resolve_value(NtsPromise *promise, NtsValue value);

/* --- Combinators (docs/records/notebooks/async.md 5b)
 * ----------------------------------------
 *
 * `Promise.all` fulfils with the values in *input* order once every element
 * has fulfilled, and rejects with the first rejection. `Promise.race` settles
 * with the first settlement of either kind. Both subscribe to every element
 * before returning, so an element that settles during the call is not missed.
 *
 * `values` is the result array, allocated by the compiler because only it
 * knows whether a payload is a double or a pointer -- and an array carries its
 * own descriptor, so the runtime reads that fact back rather than being told
 * it twice. It must have the length of `promises`. `race` keeps no values, so
 * it takes none. */
NtsPromise *nts_promise_all(NtsArray *promises, NtsArray *values);
NtsPromise *nts_promise_race(NtsArray *promises);

/* --- Timers (docs/records/notebooks/async.md 8)
 * ----------------------------------------------
 *
 * A capability over the host's `post_delayed`, so both hosts have it and
 * neither implements it. `callback` is a closure and `slot` is its method
 * index, because a closure is an object with a method table and calling one
 * needs both.
 *
 * The id is a `double` because that is what `setTimeout` returns to a program.
 * A host's `NtsTimerId` is wider, so a host must not hand out an id that
 * cannot survive the round trip -- 2^53, not 2^64. */
/* A task from a callback object and the slot its call occupies.
 *
 * Exported because a profile that wants its own scheduling surface -- node's
 * `setImmediate` is `nts_post_task` with one of these -- would otherwise have
 * to duplicate the descriptor, the retain and the drop. That is
 * ownership-critical code, and a second copy of it that has to stay in step is
 * worse than a function.
 *
 * `repeating` selects the reference discipline, and is the part not to get
 * wrong. A task run *once* gives its reference back by running. One the host
 * runs again and again from the same task cannot: it gives it back at `drop`,
 * when it is finally cancelled. Releasing on every round frees the callback
 * under the timer that is about to call it, which is a use-after-free that
 * leaves the trace right, the totals balanced, and AddressSanitizer silent. So
 * anything posted with `nts_post_task` wants `false`. */
NtsTask nts_callback_task(NtsHeader *callback, double slot, bool repeating);

/* Where a closure's `call` sits in its descriptor's method table.
 *
 * Defined by the *program* -- `codegen/c::emit_closure_call_slot` -- because
 * the compiler is the only thing that knows it, and it is not a constant: a
 * closure's method goes after every named method in the program, so the number
 * is 0 only where nothing declares a method. `async_hooks` is 8,
 * `diagnostics_channel` and `buffer` are 5, `punycode` is 0.
 *
 * Declared here so a binding that posts a compiled closure as a task can pass
 * it to `nts_callback_task` rather than guessing. Guessing 0 does not fail to
 * link and does not fail to load; it calls through a null entry the first time
 * the task runs. */
extern const uint32_t nts_closure_call_slot;

double nts_set_timeout(NtsHeader *callback, double slot, double delay_ms,
                       bool repeating);
void nts_clear_timeout(double id);
void nts_node_timer_arm(NtsHeader *drain, double slot, double delay,
                        bool referenced);
void nts_node_timer_disarm(void);
void nts_node_timer_refer(bool referenced);
double nts_node_timer_now(void);
/* `setImmediate` is `nts_post_task` with the same callback object, and is not
 * here because nothing can reach it: it is a Node global, absent from the
 * default library, so no program this compiler accepts today can call it. It
 * belongs with the profile that declares it. */

NTS_RUNTIME_SYMBOLS_END

#endif /* NTS_RUNTIME_H */
