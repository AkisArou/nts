//! HIR: the compiler's first representation of a program.
//!
//! # What changes here
//!
//! A [`nts_semantic_schema::SemanticSnapshot`] states **facts about the source**.
//! HIR states **decisions about representation**. That distinction is the whole
//! point of the layer, and it is easy to lose: a one-to-one mapping from
//! [`nts_semantic_schema::TypeKind`] to [`HirType`] would look reasonable and
//! quietly forfeit every optimization the project exists for.
//!
//! The clearest case is `number`. TypeScript's `number` *is* an IEEE double —
//! that is a fact, and the frontend can say nothing else about it. [`HirType`]
//! has to choose how the value lives in a machine, and "double" is only the
//! conservative answer. When analysis shows a value is integral and in range, the
//! same source type becomes an `i32`: `iadd` rather than `dadd` on the JVM, no
//! boxing, and a machine register instead of a slot.
//!
//! # Three things happen in lowering
//!
//! - **Nodes become operations.** The tree flattens into typed instructions in
//!   one order, and an `Origin` rides on every one.
//! - **Types become representations.** See above.
//! - **Symbols become values.** Two identifiers carrying the same symbol become
//!   one [`ValueId`]. Binding identity is what makes that possible, which is why
//!   symbol resolution had to land before this.

pub mod accumulators;
mod appended_results;
mod array_helpers;
pub mod array_storage;
pub mod backend;
pub mod bounds;
mod boxing;
pub mod builtin;
pub mod cfg;
pub mod claims;
mod class_layouts;
pub use class_layouts::{ClassLayouts, LayoutClasses};
mod class_sets;
mod class_tests;
pub mod cold_regions;
mod view_classes;
pub use view_classes::ViewClasses;
mod concat;
pub mod contents;
pub mod dce;
mod destinations;
pub mod elements;
pub mod entries;
mod erased_uses;
pub mod escape;
mod exposure;
pub mod facts;
pub mod features;
pub mod fields;
pub mod flow;
pub mod fold;
pub mod generics;
pub mod global_stores;
pub mod globals;
mod separate_copies;
mod widened_arrays;
use global_stores::{StoreDuty, drop_unread_global_stores};
use held_functions::Held;
use unset_bindings::{Bindings, Stale, Unset};
pub mod guards;
mod held_functions;
pub mod holes;
pub mod instantiate;
pub mod interface_access;
pub mod interface_fields;
mod interface_identities;
pub mod interprocedural;
mod json_trees;
pub mod key_names;
mod keyed_arms;
pub mod layout;
pub mod linearize;
mod linked_sources;
pub mod literal_data;
pub mod liveness;
pub mod loops;
mod member_key;
pub mod memory;
pub mod obligations;
pub mod outcomes;
pub mod possibly_undefined;
pub mod presence;
mod present_entries;
pub mod reference_presence;
mod settled;
mod single_holders;
mod slot_effects;
mod small_dispatch;
mod stale_lengths;
pub mod string_limit;
mod string_storage;
pub mod string_units;
pub mod string_width;
pub mod suspend;
mod table_results;
pub mod tables;
pub mod tags;
pub mod templates;
pub mod unerase;
mod unmade_classes;
pub mod unset_bindings;
pub mod validation;
pub mod written_roots;
pub mod written_scalar;
pub mod written_storage;

mod bridges;
pub mod cse;
mod cycles;
pub use cycles::{ForeignReleases, InertReleases};
pub mod closed_pairs;
#[cfg(test)]
mod cycles_oracle;
mod dispatch;
pub mod exact;
pub mod floating;
mod initialized;
pub mod inline;
pub mod lower;
pub mod monomorphize;
pub mod narrow;
pub mod native;
mod native_callback;
pub mod native_dispatch;
mod native_storage;
/// Who owns what, and for how long: one answer per value, which the counting
/// pass reads and does no reasoning of its own about.
pub mod own;
pub mod project_policy;
pub mod rc;
pub mod reachable;
mod refusal_spans;
mod refused;
pub mod regexp;
pub mod regions;
mod replay;
pub mod runtime;
pub mod scalarize;
pub mod signatures;
pub mod simplify;
pub mod specialize;
pub mod split;
mod stack_checks;
/// Backend-neutral eligibility for linear, unpublished string storage.
pub mod string_accumulators;
pub mod substring;
mod typed_signatures;
pub mod verify;
pub mod views;
pub mod zero_sign;

use nts_semantic_schema::{Origin, PropertyKey, SemanticSnapshot, TypeId};

pub use nts_semantic_schema::JsText;
/// Re-exported because it is already part of this module's surface -- a
/// [`Layout`]'s `types` and an [`OpKind::InstanceOf`]'s `classes` are both made
/// of these -- and a backend that has to read one needs to be able to name it.
pub use nts_semantic_schema::TypeId as ClassId;

/// How the uses of an erased answer take it: the walk each backend reads
/// before it decides a box need not be built.
pub use appended_results::{
    ReturnedString, appended_calls, appended_runtime_calls, returned_strings,
};
pub use erased_uses::{ErasedUses, erased_uses};

/// How a value is represented in a machine.
///
/// Deliberately not a mirror of [`nts_semantic_schema::TypeKind`]. That type
/// describes what the source said; this one describes what will be emitted, and
/// the two are related by a decision rather than a translation.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum HirType {
    /// No value. A function that falls off its end returns this.
    Void,
    /// No value, and control does not reach here. Distinct from [`HirType::Void`]:
    /// a `never` return means the call does not come back, which lets a backend
    /// drop everything after it.
    Never,
    /// A native address with a declared pointee layout. Never represented as
    /// a number, traced, retained, released, or implicitly boxed.
    NativePointer(native::Pointee),
    Bool,
    /// An exact integer of a chosen width.
    ///
    /// Nothing in TypeScript is declared this way — reaching it is always a
    /// decision, either from an exact annotation or from specialization.
    Int {
        bits: u8,
        signed: bool,
    },
    /// An IEEE float. `f64` is what an unspecialized `number` becomes.
    Float {
        bits: u8,
    },
    /// An exact integer with no upper bound in the language, and 128 bits here.
    ///
    /// # Why it is not `Int { bits: 128 }`
    ///
    /// It was, for an afternoon, and the differential took it apart. A `bigint`
    /// is not a number that happens to be integral: `1n << 40n` is 2^40 where
    /// `1 << 40` is 256, because a *number*'s shift masks its count to five bits
    /// and truncates its operands to int32. Constant folding, `**`, and the
    /// specializer all know the number rules, and every one of them applied
    /// itself to a `bigint` the moment it wore an integer's type -- silently,
    /// and correctly by their own lights.
    ///
    /// A type of its own turns each of those into a compile error at the match
    /// that has to decide, which is the only way a second numeric semantics
    /// arrives without a search for every pass that assumed the first.
    ///
    /// TypeScript refuses to mix the two at all, so nothing here has to guard
    /// against a `double` reaching a `bigint` operator: the checker did it.
    BigInt,
    /// A value carrying its own type, where the static type does not decide one.
    ///
    /// Two source constructs reach here. `unknown` is the open case -- the tag
    /// may be any of them. A heterogeneous union is the *closed* case:
    /// `number | string` is the same value with the tag restricted to two, and
    /// `number | undefined` is why a union needs a tag at all, since a double
    /// has no spare bit pattern to be absent in the way a pointer has null.
    ///
    /// Still called `Erased` for both, and accurately: in either case the
    /// *specific* type is erased at compile time and recovered from the tag.
    ///
    /// One machine value that can hold anything reachable, together with a tag
    /// saying what it currently holds.
    ///
    /// **`TypeKind::Any` maps here too, and this paragraph said the opposite.** It
    /// read: *"`docs/records/notebooks/any-unknown.md` forbids an `any` from reaching HIR at all,
    /// because it is the checker announcing it has stopped providing safety, and
    /// giving it a representation would accept the escape hatch that rule exists to
    /// close."* The fear is real and the inference was backwards, and that document
    /// says so in one sentence: *"`unknown` and `NeedsRepresentation` share the same
    /// whole-program representation planner, but they do not have the same
    /// source-language semantics. `unknown` is safe and requires narrowing before
    /// concrete operations. Checker-accepted `any` allows those operations
    /// syntactically, so Native TypeScript must legalize each one from independent
    /// representation evidence before lowering it."*
    ///
    /// **An erased value already requires narrowing for every concrete operation.**
    /// An unnarrowed read, call, index or arithmetic on one is refused here by the
    /// same code, in the same place, with the same sentence it gives `unknown`. So
    /// the legalization that document requires happens **by construction** rather
    /// than by a second analysis, and the escape hatch would be open only if `any`
    /// got a representation *and* were readable without one. It is not.
    ///
    /// What is *not* the same is the `any` the checker has not settled -- `var x;`,
    /// `const xs = []`, which TypeScript also calls `any`. That one has an answer
    /// coming from its own assignments and erasing it throws the answer away; it is
    /// [`nts_semantic_schema::TypeKind::Evolving`], it does not reach here, and
    /// giving all of them one representation cost 243 recorded test262 passes.
    ///
    /// And `Erased` is the **floor**, not the answer: it is what a value gets when
    /// nothing better is proven. `erasure.rs` already measures which sites only
    /// carry or test their value and which examine one, and specialising an examined
    /// parameter from its call sites is what the later slices are.
    ///
    /// The *layout* is the backend's, not this type's. A tagged struct and a
    /// NaN-boxed word are the same three operations at different sizes, and
    /// naming a layout here would make changing it a refactor of every pass
    /// rather than of one emitter.
    Erased,
    /// One value with coupled definedness and a typed payload. The payload is
    /// observable only after a proved defined test; annotations never prove it.
    /// Dynamic values already carry undefined and do not use this wrapper.
    PossiblyUndefined(Box<HirType>),
    /// A garbage-collected reference.
    ///
    /// The distinction that decides whether a value is counted: under
    /// reference counting a store retains it and its last use releases it. An
    /// exact scalar needs neither and can live in a register.
    Managed(ManagedType),
}

/// What a managed reference points at.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum ManagedType {
    String,
    /// Owned storage for an erased bigint. Source bigint arithmetic still uses
    /// [`HirType::BigInt`]; this immutable box is introduced after erasure
    /// simplification and before ownership, so surviving boxes are allocations.
    BoxedBigInt,
    /// An object whose layout comes from the snapshot's type record.
    ///
    /// Carries the schema's id rather than a resolved layout: `Program::layout`
    /// answers which layout the id has, and duplicating it here would mean two
    /// answers to one question.
    Object(TypeId),
    Array(Box<HirType>),
    /// The immutable cooked strings of one tagged-template source site.
    /// Kept distinct from a writable array so casts cannot expose static storage
    /// to array stores or mutating helpers. TypeScript's `readonly` alone does
    /// not establish this runtime property.
    Template,
    /// A promise, carrying the representation of what it settles with.
    ///
    /// The payload type is here for the *compiler*: it is what says which
    /// `nts_promise_fulfill_*` to emit and how to read the value back out. The
    /// runtime layout does not vary with it -- there is one `NtsPromise` with a
    /// tagged union, so this is not a monomorphization.
    ///
    /// A distinct managed type rather than a provided class in the manner of
    /// `hir::builtin`'s `Error`, which was the alternative. A provided class
    /// would have reused the object machinery, and would have been a shape that
    /// lies about itself: its C type is a fixed runtime struct rather than a
    /// generated one, and it would have had a "layout" with no field anyone may
    /// read.
    Promise(Box<HirType>),
    /// A `Map`, carrying what its keys and values represent as.
    ///
    /// Here for the compiler, not for the runtime, in the same way
    /// [`ManagedType::Promise`]'s payload is: there is one `NtsMap` and it
    /// stores `NtsValue`s, so the layout does not vary with either. What they
    /// decide is which hash and comparison the table is built with -- a
    /// `Map<string, V>` compares strings and never reads a tag -- and what a
    /// `get` hands back. So this is not a monomorphization.
    ///
    /// A distinct managed type rather than an object with a provided layout,
    /// for the reason written above `Promise`: its C type is a fixed runtime
    /// struct rather than a generated one, and giving it a layout would mean a
    /// shape with fields that nothing may read.
    Map(Box<HirType>, Box<HirType>),
    /// A string-keyed table: `Record<string, V>`, `{ [k: string]: V }`, or a
    /// named interface carrying only an index signature.
    ///
    /// **The storage is identical to [`ManagedType::Map`]'s.** It is the same
    /// `NtsMap`, built with the same hash, read and written by the same
    /// helpers, and every pass that cares only about representation should
    /// spell its arm `Map(..) | Table(..)` -- that pairing is the *expected*
    /// shape, not an oversight. Reading these as two runtime classes and
    /// building a second one would be the opposite mistake and the more
    /// expensive one.
    ///
    /// They are separate because they are different **types**, and the
    /// difference is only observable at a boundary: `Object.prototype.toString`
    /// says `[object Object]` for one and `[object Map]` for the other, only
    /// one has `.get`, and `JSON.stringify` walks one and produces `{}` for the
    /// other. A crossing that built a plain JavaScript object from a table
    /// would silently do the same to a real `Map`.
    ///
    /// A variant rather than a flag on `Map`, argued by the JVM lane and taken:
    /// every match on `ManagedType` in that backend is exhaustive, so a variant
    /// is a *compile error* at each site where a boolean is ignorable -- and
    /// ignoring it is silent. That lane had two wrong answers of exactly that
    /// shape in one week: `newMap` and `newSet` both returning a bare `NtsMap`
    /// and dropping the `kind` they were handed, and an `arrayElement` chain
    /// missing its `long[]` arm.
    Table(Box<HirType>, Box<HirType>),
    /// A `Set`: the same table, with no values stored at all.
    Set(Box<HirType>),
    /// A date: a millisecond offset from the epoch, and nothing else.
    ///
    /// Carrying nothing, for the reason [`ManagedType::Symbol`] carries
    /// nothing: a `Date` has no element type and no layout that varies. The
    /// specification calls its contents a *time value* and defines every
    /// accessor as arithmetic on it, so the object is a header and a double.
    ///
    /// A distinct managed type rather than a provided class, on the standard
    /// this enum already applies: its C type is a fixed runtime struct rather
    /// than a generated one, so a layout for it would have a field nothing may
    /// read.
    Date,
    /// A `RegExp` instance with its own `lastIndex` and a shared matcher.
    RegExp,
    /// A call region's handle (`regions`): a box on the heap whose death
    /// resets the region. Only reference counting makes one, from the calls
    /// `regions::rewrite` emits, and the program never reads it. A managed type
    /// rather than a class for the reason `Date` is one: its C type is the
    /// runtime's (`NtsHeader *`), with no field for a layout to describe.
    Region,
    /// An `ArrayBuffer`: a byte length and the bytes.
    ///
    /// Carrying nothing, on the same standard as [`ManagedType::Date`]. A
    /// buffer has no element type -- that is the whole distinction between it
    /// and the views over it, which *do* carry one and which read the same
    /// bytes at different widths.
    ///
    /// The bytes are the backing a typed-array view points at, so the
    /// alignment guarantee lives here rather than in the view. `NtsArray`'s
    /// static assertion protects *inline* elements only, and a view's elements
    /// are not inline; a `Float64Array` reading a buffer that began at an
    /// 8-byte boundary is the case that cost `elementwise` 33%.
    Buffer,
    /// A typed-array view: a window onto a [`ManagedType::Buffer`].
    ///
    /// Carries its element, the way [`ManagedType::Array`] does, and for the
    /// same reason: the width is what an access is emitted at. What it does
    /// *not* share with an array is ownership -- an array owns its elements
    /// inline, and a view names bytes something else may also see.
    ///
    /// That distinction is why this is a variant rather than a flag on
    /// `Array`. `number[]` and `Float64Array` were one type here, which §16
    /// records as a precision loss: `Array.isArray` cannot answer on an open
    /// value, and neither can `instanceof Uint8Array`, because there was
    /// nothing in the representation to tell them apart. There is now.
    ///
    /// An `ArrayGet` or `ArraySet` whose receiver is one of these is the same
    /// *operation* over different storage, which is what lets the bounds
    /// checks, their elimination and the verifier go on working unchanged.
    View(Box<HirType>),
    /// An `ArrayBufferView` -- a view whose element type the declaration does
    /// not say.
    ///
    /// `ArrayBufferView` is what every node API that takes "some typed array"
    /// is declared as, and it is not a typed array: it is the interface a
    /// `Uint8Array`, a `Float64Array` and a `DataView` all satisfy. So there is
    /// no element to carry, and carrying one would be inventing a fact the
    /// source did not state.
    ///
    /// A variant rather than `View(Erased)`, because those are different
    /// claims. `View(Erased)` says the elements are tagged values, which is a
    /// representation and a wrong one -- the bytes are `uint8_t` or `double`
    /// and nothing in them is a tag. This says the width is not known here,
    /// which is a fact about the declaration.
    ///
    /// What can be asked of one is what does not need the width: `byteLength`,
    /// `byteOffset`, the backing buffer, and being handed to a native binding
    /// that takes an `NtsView *` and reads the element kind out of the
    /// descriptor at run time. An indexed read is not on that list and is
    /// refused, because `v[0]` at an unknown width is not a narrower answer, it
    /// is a different one.
    ///
    /// 621 sites across 17 of the node profile's 22 modules were refused for
    /// wanting this, which is what makes it worth a representation rather than
    /// a refusal.
    AnyView,
    /// A `DataView`: a window on a [`ManagedType::Buffer`] with explicit
    /// endianness and no element type.
    ///
    /// Carrying nothing, on the same standard as [`ManagedType::Buffer`] --
    /// and for a sharper reason than the others. A typed array *is* its
    /// element type: `Uint8Array` and `Float64Array` read the same bytes at
    /// different widths and a view of one is not a view of the other. A
    /// `DataView` has no element type at all. Its width is chosen **per
    /// access** by the method called, so `getUint8` and `getFloat64` are two
    /// calls on one type rather than two types, and there is nothing for a
    /// payload to hold.
    ///
    /// That is why it is here before the typed arrays rather than with them:
    /// it is the half of typed memory that does not carry anything, and
    /// splitting on *that* rather than on "typed memory" is what let it land
    /// separately.
    DataView,
    /// A symbol: an interned cell whose **address is its identity**.
    ///
    /// Carrying nothing, because there is nothing to carry. A symbol has no
    /// element type, no payload representation and no layout that varies —
    /// every symbol is one `NtsSymbol`, and the description it holds is for
    /// printing and takes no part in what a symbol *is*.
    ///
    /// A distinct managed type for the reason [`ManagedType::Promise`] gives:
    /// its C type is a fixed runtime struct rather than a generated one, so an
    /// object with a provided layout would be a shape with fields nothing may
    /// read. Unlike `Promise` and `Map` it is not even parameterised, which
    /// makes it the simplest member of this enum and the one whose whole
    /// content is its tag.
    Symbol,
}

impl HirType {
    /// The conservative representation for TypeScript's `number`.
    ///
    /// Named rather than written inline so the places that have *not* yet been
    /// specialized are greppable.
    ///
    /// # What replaces this
    ///
    /// Narrowing a `number` to an integer is a *proof*, not a heuristic, and the
    /// proof already exists: `third_party/scriptc/packages/compiler/src/ir/number-facts.ts`
    /// in the proof-of-concept is a flow-sensitive forward abstract
    /// interpretation over the IR — an interval over the extended reals joined
    /// with wholeness, may-be-NaN and may-be-negative-zero flags, plus the
    /// literal's source spelling.
    ///
    /// It discharges three obligations before a value may cross into an integer
    /// slot: representability (the written literal round-trips through `f64`),
    /// wholeness (integral on every path), and range (within ±(2^53 − 1), beyond
    /// which integrality is unprovable because adjacent integers stop being
    /// distinguishable). Its transfer functions implement JavaScript semantics
    /// rather than idealized arithmetic — `x | 0` is a proof by way of `ToInt32`,
    /// and remainder takes the dividend's sign.
    ///
    /// Its JVM consumer asks exactly the question this constant defers: whether a
    /// local can use a Java `int` without changing number semantics. Investigate
    /// it before writing a specialization pass here; do not re-derive it.
    pub const NUMBER: Self = Self::Float { bits: 64 };

    /// Whether values of this type are traced by the collector.
    ///
    /// What a write barrier and a root slot are decided from.
    #[must_use]
    pub const fn is_managed(&self) -> bool {
        match self {
            Self::Managed(_) => true,
            Self::PossiblyUndefined(payload) => matches!(**payload, Self::Managed(_)),
            _ => false,
        }
    }

    /// Whether a value of this type can hold a reference the collector must see.
    ///
    /// A separate question from [`Self::is_managed`], which is asked in at
    /// least three different senses across this compiler -- "is this a pointer
    /// to cast", "does this need reference counting", "is this field a
    /// reference". An erased value answers *yes* to the last two and *no* to
    /// the first: it is sixteen bytes that may or may not contain a pointer,
    /// depending on a tag only the runtime reads. Widening `is_managed` would
    /// have made the emitter try to cast one.
    #[must_use]
    pub const fn may_hold_a_reference(&self) -> bool {
        self.is_managed() || matches!(self, Self::Erased)
    }

    /// The functions a value of this type is retained and released with, when
    /// it is a handle into an object system the program counts: an
    /// Objective-C object's `objc_retain`/`objc_release`.
    ///
    /// Not part of [`Self::may_hold_a_reference`], whose question is the
    /// collector's. A foreign object is never traced, never in a descriptor's
    /// offsets, and never in a global. Only the reference-counting pass asks
    /// this, through [`Self::is_counted`], and only the backends ask it for
    /// the names.
    #[must_use]
    pub fn counting(&self) -> Option<native::Counting> {
        match self {
            Self::NativePointer(pointee) => pointee.counting(),
            _ => None,
        }
    }

    /// The family of a counted foreign handle, where this is one.
    #[must_use]
    pub fn counted_family(&self) -> Option<native::Family> {
        match self {
            Self::NativePointer(pointee) if pointee.counting().is_some() => pointee.family(),
            _ => None,
        }
    }

    /// Whether the reference-counting pass tracks a value of this type: one
    /// the collector sees, or a counted foreign handle.
    #[must_use]
    pub fn is_counted(&self) -> bool {
        self.may_hold_a_reference() || self.counting().is_some()
    }

    /// Whether a slot of this type holds a *pointer* a collector can follow.
    ///
    /// [`Self::may_hold_a_reference`] is the wider question, and the two are
    /// not interchangeable where a descriptor is built. A descriptor carries
    /// two tables: `offsets`, whose slots are read as `NtsHeader *`, and
    /// `erased_offsets`, whose slots are read as `NtsValue`. An erased slot
    /// answers *yes* to the wider question and belongs only in the second --
    /// put in both, it is read both ways, and reading a tagged value as a
    /// pointer is a segfault inside the collector's own walk.
    ///
    /// That is not hypothetical: `{ name?: string }` released under counting
    /// crashed in `nts_release`, reached through `nts_each_reference` from
    /// `nts_destroy`, on both backends and for this reason.
    #[must_use]
    pub fn holds_a_pointer(&self) -> bool {
        self.is_managed()
    }

    /// Whether this type fits in a machine register.
    #[must_use]
    pub const fn is_scalar(&self) -> bool {
        matches!(self, Self::Bool | Self::Int { .. } | Self::Float { .. })
    }

    /// Whether a module-scope variable may hold this.
    ///
    /// Scalars, and an erased value. `docs/records/notebooks/any-unknown.md` lists module state
    /// among the places `unknown` may appear and says the compiler "must not
    /// reject `unknown` merely because it requires an erased representation" --
    /// and a global of erased type is representable: it starts as `undefined`
    /// and `module#init` assigns the rest, which is already where every
    /// non-constant module-scope initializer runs.
    ///
    /// Separate from [`Self::is_scalar`] rather than widening it, because the
    /// two questions differ. An erased value is not a scalar: it is sixteen
    /// bytes that may hold a reference, and the places that ask whether
    /// something fits in a register still need the narrower answer.
    ///
    /// **A `bigint` is here for the same reason and was not.** It is an
    /// `__int128` -- sixteen bytes of value, no allocation and nothing to root
    /// -- so it is exactly as storable as a `double`, and `is_scalar` excludes
    /// it only because it does not fit in a register. A `bigint` *local*
    /// compiled and `let total: bigint = 1n` at module scope did not, refused
    /// as "a module-scope variable holding a reference", which a bigint is not.
    #[must_use]
    pub const fn can_be_global(&self) -> bool {
        self.is_scalar()
            || self.may_hold_a_reference()
            || matches!(self, Self::BigInt | Self::NativePointer(_))
            || matches!(self, Self::PossiblyUndefined(_))
    }
}

/// A value produced by an operation.
///
/// Indexes the enclosing function's operation list: values are numbered in the
/// order they are defined, so a definition always precedes its uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ValueId(pub u32);

/// A basic block.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct BlockId(pub u32);

/// The integer arithmetic of one function proved to fit its type, by the
/// operation and the type the proof was made at ([`Func::exact`]).
pub type ExactArithmetic = rustc_hash::FxHashMap<ValueId, HirType>;

/// Source identities needed after semantic collection has finished.
#[derive(Debug, Clone, Default)]
pub struct MemberOrigins {
    /// The fixed resumption protocol, assigned by Hierarchy alongside closure slots.
    pub generator_resume: Option<u32>,
    pub values: std::collections::BTreeMap<TypeId, StaticValueSource>,
    pub symbols: std::collections::BTreeMap<TypeId, SymbolSource>,
    pub dispatch: std::collections::BTreeMap<u32, DispatchMember>,
    /// Authored declarations for interface slots whose concrete face carries
    /// a contextual literal body under a separate implementation name.
    pub contextual_dispatch_declarations: std::collections::BTreeMap<u32, String>,
    pub templates: std::collections::BTreeMap<u32, Option<SourcePosition>>,
}

/// The source owner of a closure/constructor singleton, before JVM spelling.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StaticValueSource {
    pub declaration: StaticDeclaration,
    pub kind: StaticValueKind,
    pub variant: StaticValueVariant,
}
/// Instantiation facts retained before copy suffixes become emitted spellings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StaticValueVariant {
    Original,
    Instantiation {
        owner: StaticDeclaration,
        instance: Option<TypeIdentity>,
        arguments: Vec<(StaticDeclaration, TypeIdentity)>,
    },
    /// Structural closure variants retain retyped captures and are instantiated
    /// per evaluation. They cannot be published as a static singleton.
    Captured,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StaticDeclaration {
    Named(NamedClassSource),
    Site(SourcePosition),
    Provided(String),
    Unavailable,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StaticValueKind {
    Authored,
    Function,
    Intrinsic,
    Method,
    ThenMethod,
    ThenFunction,
    Resolve,
    Reject,
    Reaction,
    Gathering,
    ModuleJob,
    /// The singleton namespace owned by a module job's imported module.
    ModuleNamespace,
    Bound,
    ClassToken,
    ProvidedConstructor,
}

/// A named binding is distinct from its display description. Anonymous
/// symbols carry their actual source site where available, never a description.
#[derive(Debug, Clone)]
pub enum SymbolSource {
    Named(NamedClassSource),
    WellKnown(nts_semantic_schema::WellKnownSymbol),
    Anonymous(Option<SourcePosition>),
    Unavailable,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourcePosition {
    pub module: String,
    pub line: usize,
    pub column: usize,
}

/// The semantic instantiation a dispatch root actually carries. Source-owned
/// declarations and structural type facts survive arena renumbering; no layout
/// or backend-rendered spelling participates in this identity.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TypeIdentity {
    Intrinsic(&'static str),
    Named(NamedClassSource, Vec<Self>),
    Recursive(NamedClassSource),
    Site(SourcePosition),
    Array(Box<Self>),
    Tuple(Vec<(nts_semantic_schema::TupleElementKind, Self)>),
    Union(Vec<Self>),
    Intersection(Vec<Self>),
    Literal(nts_semantic_schema::LiteralValue),
    Unavailable(TypeId),
}

/// The actual Hierarchy key, independent of implementation bodies and pruning.
#[derive(Debug, Clone)]
pub struct DispatchMember {
    pub root: DispatchRoot,
    pub key: PropertyKey,
    pub accessor: MemberAccessor,
    pub raising: bool,
    pub ordinary_slot: Option<u32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MemberAccessor {
    Method,
    Get,
    Set,
}

#[derive(Debug, Clone)]
pub enum DispatchRoot {
    /// Runtime-provided language classes have a fixed, producer-owned name.
    Provided(String),
    Named {
        source: NamedClassSource,
        arguments: Vec<TypeIdentity>,
    },
    /// No named declaration exists (for example an anonymous structural face).
    Anonymous {
        id: TypeId,
        source: Option<SourcePosition>,
    },
    /// A named declaration exists, but its source locator is unavailable.
    Unavailable(TypeId),
}

/// A raising semantic member's declaration, published before choosing bodies.
/// Missing or pruned physical table rows do not erase this declaration fact.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RaisingMember {
    /// The encoded semantic member key, without a raising suffix. This comes
    /// from `MemberKey`, never from an implementation body's name.
    pub member: String,
    /// The exact ordinary key's slot in the same owned Hierarchy. `None`
    /// preserves an unavailable relation rather than inventing a counterpart.
    pub ordinary_slot: Option<u32>,
}

/// One function.
#[derive(Debug, Clone)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "publication, exception mode, declaration and receiver initialization are independent contracts"
)]
pub struct Func {
    pub name: String,
    pub params: Vec<Param>,
    pub return_type: HirType,
    /// The scalar kind the return type was **written** as, or `None`; see
    /// [`Param::written`]. Every `return` must prove its value fits, and so a
    /// call's result is the kind's range. An `async` function's is its
    /// promise's payload (`Promise<c_long>`), which an `await` of a call
    /// reads; [`Self::call_kind`] is what the call itself answers.
    pub written_return: Option<native::Scalar>,
    /// Where the return type is a tuple written with scalar kinds
    /// (`[c_int, c_int]`), each position's kind; empty
    /// otherwise. Every `return` must prove each element fits, and so a
    /// read of that position of a call's result is the kind's range.
    pub written_return_elements: Vec<Option<native::Scalar>>,
    /// Independent validation coverage, owned by this exact function. The
    /// ordinary build allocates no ledger; clones copy it with the body.
    pub validation: Option<Box<validation::Ledger>>,
    /// What the result's null pointer stands for, where the result is a
    /// reference whose type admits an absence: `Null` for a `string | null`
    /// return, `Undefined` for `string | undefined`, `Impossible` otherwise.
    ///
    /// **Read at a publication boundary**, which has no other way to know. A
    /// reference and its one absence share a representation, and inside the
    /// program every erase says which it is; at the edge -- the N-API glue,
    /// `nts check`'s driver, a Wasm export -- the null pointer arrived bare and
    /// was answered `undefined` for both, so an exported `string | null` lost
    /// node's `null` (`tests/outcomes/an-exported-null-crosses-as-undefined`).
    pub result_absent: Absent,
    /// Every value the function defines. [`ValueId`] indexes this.
    ///
    /// Separate from the blocks so that a value's identity survives blocks being
    /// reordered, split, or merged — which every optimization does.
    pub values: Vec<Op>,
    /// Blocks. `blocks[0]` is the entry.
    pub blocks: Vec<Block>,
    pub origin: Origin,
    /// Exported from its module, and therefore a root: reachability starts here
    /// and the symbol survives into the artifact.
    pub exported: bool,
    /// Parameter zero arrives freshly allocated, with every field still zero.
    ///
    /// True for a constructor and nothing else. It holds by construction rather
    /// than by analysis: `new C(...)` is the only thing that emits a call to
    /// `C#constructor`, and it allocates the object immediately before. There is
    /// no way in TypeScript to run a constructor over an object that already
    /// exists.
    ///
    /// What it buys is that a constructor's first store to a field is an
    /// initializing store — it does not have to load and release whatever the
    /// slot held, because the slot held nothing. Without this a class costs a
    /// load, a null test and a call per reference field per construction.
    pub initializes_receiver: bool,
    /// Unhandled throws return through the pending-raise convention. Produced
    /// by the lowering builder's mode and preserved by clones and adapters.
    pub raises: bool,
    /// An `abstract` method: a signature the program declares and no body.
    ///
    /// It is in `funcs` because a call through the slot takes its
    /// function-pointer type from here — refusing the declaration left the
    /// *caller* undeliverable with "no declaration for `Shape#area` to take a
    /// signature from". Nothing calls it and no vtable names it: an abstract
    /// class is never instantiated, so every reachable receiver is a subclass
    /// whose override filled the slot.
    ///
    /// So a backend must **not** emit a body for one. The C backend emitted the
    /// `__builtin_unreachable()` stub and clang refused the translation unit
    /// under `-Werror`: `unused function 'Shape__area'`, found by
    /// `benchmarks/cases/upcast`, whose build is the only one that turns warnings
    /// into errors. The JVM's answer is `ACC_ABSTRACT` with no `Code`
    /// attribute, which is the same statement in that file format.
    pub abstract_declaration: bool,
    /// The promise an `async` function settles, where this is one.
    ///
    /// Recorded by the lowering rather than rediscovered: [`super::suspend`]
    /// has to know which value is the result so it can put it in the frame, and
    /// looking for "the `nts_promise_new` in the entry block" would be a
    /// pattern match on the shape of code the lowering happens to emit.
    pub async_result: Option<ValueId>,
    /// The frame type reserved for this function, where it is a **generator**.
    ///
    /// An `async` function's frame is named by [`super::suspend`] from the
    /// function's index in `funcs`, and nothing outside that pass ever says the
    /// name. A generator's has to be said twice: once by the pass that builds
    /// it, and once by the `for...of` that walks one, which is lowered long
    /// before the pass runs and cannot predict an index that refusals will
    /// shift. So the lowering reserves it and both sides read it from here.
    pub frame: Option<GeneratorFrame>,
    /// Where a value must fit a slot of a written scalar kind, recorded by the
    /// lowering (see [`obligations`]). Meaningful only on the program the
    /// lowering produced: the strict check takes it before any pass renumbers
    /// values, and every later function has it empty.
    pub obligations: Vec<obligations::Obligation>,
    /// The integer `+`, `-` and `*` whose result provably fits its type, each
    /// with the type the proof was made at ([`exact`]): the one place a
    /// backend may promise that an operation cannot overflow, as C does by
    /// writing plain signed arithmetic for these; everything else wraps, as
    /// `| 0` defines. Written once, after the last pass that changes an
    /// operation's type or operands, and checked by [`verify`].
    pub exact: ExactArithmetic,
}

/// Which of the two generator protocols a `function*` speaks.
///
/// `AsyncGenerator<T, …>` is a separate abstract class from `Generator<T, …>`
/// and not a flag on one, because its resumption has a different signature:
/// a synchronous resumption answers `done` to a caller standing in front of it,
/// and an asynchronous one answers nobody and settles a promise instead. One
/// class declaring both would be one slot with two signatures.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GeneratorKind {
    /// `function*`.
    Sync,
    /// `async function*`.
    Async,
}

/// What a generator's frame is, said once so that two passes agree about it.
///
/// Reserved by the lowering. [`suspend`] builds the layout from it and the
/// `for...of` that walks the generator reads its element from it, and if those
/// two disagreed the load would be typed one way and the store the other --
/// which is a wrong answer rather than an error, because both are field
/// accesses on the same object at the same offset.
#[derive(Debug, Clone, PartialEq)]
pub struct GeneratorFrame {
    /// The original callable when eager parameter binding has split its body.
    /// Its resumption and public `next` association keep that identity; the
    /// private bound body's name is an implementation detail.
    pub parameter_entry: Option<String>,
    /// The synthetic type id, from [`generator_frame`].
    pub ty: TypeId,
    /// Whether this is a `function*` or an `async function*`.
    ///
    /// Carried on the frame rather than re-derived in [`suspend`] because the
    /// two would then be two answers to one question: the lowering reads the
    /// declaration's modifiers and the pass would read the ops, and a body that
    /// yields without awaiting looks synchronous from the ops alone.
    pub kind: GeneratorKind,
    /// Whether an async generator serves requests made by hand -- `next()`,
    /// `return()` and `throw()`, each answered with a promise of its own and
    /// queued behind the ones before it ([`suspend::queued_generator_prefix`])
    /// -- rather than being stepped by one `for await` at a time. Decided for
    /// the class `declared` names, so every frame extending it agrees
    /// (`lower::queued_generators`).
    pub queued: bool,
    /// What `yield` produces, at the representation the field holds.
    pub yields: HirType,
    /// The checker's own id for the declared `Generator<T, TReturn, TNext>`.
    ///
    /// The **abstract generator**: the class every frame that yields this
    /// element extends, and what a signature names when it takes or returns one.
    /// Its layout is the prefix every frame already has — `state` and `yielded`,
    /// at 24 and 28 in the emitted C — so a frame reaches a parameter declared
    /// as one without a cast to relate.
    ///
    /// The checker's id rather than a synthetic band of its own, because the
    /// checker has already decided that `Generator<number>` written in two files
    /// is one type. Inventing a second identity for it would be a second
    /// derivation of a fact that already has one, and the two would have to be
    /// kept agreeing.
    pub declared: TypeId,
}

/// A generator's two entry points after suspension lowering. Kept on the
/// program because library publication must retain the resumption even when
/// no TypeScript caller walks the returned frame.
#[derive(Debug, Clone)]
pub struct GeneratorResumption {
    pub constructor: String,
    pub resume: String,
    pub frame: GeneratorFrame,
}

impl Func {
    /// The scalar kind a call to this function answers: its written return,
    /// except an `async` function's, whose call answers its promise.
    #[must_use]
    pub fn call_kind(&self) -> Option<native::Scalar> {
        self.written_return.filter(|_| self.async_result.is_none())
    }

    /// Actual parameter definitions in ABI order, including dead definitions.
    /// Binding patterns can insert operations between arguments, so a formal
    /// position is not a value-arena index. Missing or repeated definitions
    /// cannot supply a parameter mapping.
    #[must_use]
    pub fn parameter_values(&self) -> Option<Vec<Option<ValueId>>> {
        let mut values = vec![None; self.params.len()];
        for (index, op) in self.values.iter().enumerate() {
            if let OpKind::Param(at) = op.kind {
                let slot = values.get_mut(at as usize)?;
                let value = ValueId(u32::try_from(index).ok()?);
                if slot.replace(value).is_some() {
                    return None;
                }
            }
        }
        Some(values)
    }

    /// [`Self::parameter_values`] where every parameter has its definition, for
    /// a pass that must forward each one.
    ///
    /// A parameter with no `Param` op is one nothing reads -- a generator's step
    /// declares its frame and may not touch it -- and is `None` above, so that
    /// asking about the other parameters still works; demanding every
    /// definition there refused both generator header tests in codegen-c.
    #[must_use]
    pub fn complete_parameter_values(&self) -> Option<Vec<ValueId>> {
        self.parameter_values()?.into_iter().collect()
    }

    /// The op defining a value.
    #[must_use]
    pub fn value(&self, id: ValueId) -> &Op {
        &self.values[id.0 as usize]
    }

    /// The operations its blocks hold: what its body can run, and what a
    /// backend emits.
    ///
    /// The value arena also keeps each operation a pass took out of every
    /// block, since a `ValueId` is an index and nothing renumbers. Such an
    /// operation calls, makes and posts nothing: a scan of the arena kept
    /// `Queens#placeQueen#whole` after the one block that called it was gone,
    /// and refused a closure for an entry only a removed arm would have used.
    pub fn placed(&self) -> impl Iterator<Item = &Op> {
        self.blocks
            .iter()
            .flat_map(|block| &block.ops)
            .map(|&id| self.value(id))
    }

    /// The entry block.
    #[must_use]
    pub fn entry(&self) -> &Block {
        &self.blocks[0]
    }
}

/// A straight-line run of operations ending in exactly one terminator.
///
/// # Why blocks, and why parameters instead of phi nodes
///
/// A flat operation list cannot express a branch, and without a control-flow
/// graph there is no dominance — so no constant propagation, no dead-code
/// elimination, and nowhere for `number` specialization to run. The structure is
/// the optimization work, not a preliminary to it.
///
/// Values that differ by which edge was taken arrive as **block parameters**,
/// passed as arguments on the jump. A phi node states the same thing but keeps it
/// inside the successor, where it has to be held in order with a predecessor list
/// that every edit can invalidate. On the edge, splitting a critical edge is
/// local and cannot desynchronize anything. Cranelift, MLIR and Swift SIL all
/// made this choice.
#[derive(Debug, Clone)]
pub struct Block {
    /// Values this block receives from its predecessors.
    pub params: Vec<ValueId>,
    /// Operations in order, as indices into the function's value arena.
    pub ops: Vec<ValueId>,
    pub terminator: Terminator,
}

/// How a block ends. Exactly one per block, and never in the middle.
#[derive(Debug, Clone, PartialEq, Hash)]
pub enum Terminator {
    Return(Option<ValueId>),
    Jump {
        target: BlockId,
        args: Vec<ValueId>,
    },
    Branch {
        cond: ValueId,
        then_target: BlockId,
        then_args: Vec<ValueId>,
        else_target: BlockId,
        else_args: Vec<ValueId>,
    },
    /// Control cannot reach here.
    ///
    /// Distinct from a missing terminator, which is a malformed function. This is
    /// a claim the compiler is making, and a backend may rely on it.
    ///
    /// A claim it can *back*: after a `throw`, and on the default arm of a
    /// resumed generator's state dispatch, control genuinely does not arrive.
    /// Where the lowering merely has nothing to say, see [`Self::FellThrough`].
    Unreachable,
    /// Control fell out of the end of a function that owes a value.
    ///
    /// Not a claim — an absence. The lowering reached the end of a body with
    /// nothing to return, and unlike [`Self::Unreachable`] it has no reason of
    /// its own to believe the block is dead.
    ///
    /// It is sound exactly when the block *is* unreachable, which TypeScript
    /// guarantees for a body it accepted: `while (true) { }` is the shape that
    /// reaches here legally, and folding the constant condition makes the block
    /// dead. So the two are separated here rather than checked by a heuristic
    /// on shape: a reachable `Unreachable` is legitimate and a reachable
    /// `FellThrough` is not, and nothing about the block itself tells them
    /// apart.
    ///
    /// If one survives to the verifier still reachable, the function's *return
    /// type* is wrong. That mattered once already: `set ["size"](n: number)`
    /// read its own name as a return annotation, came out returning `f64` from
    /// a body that returns nothing, and the emitter rendered the fall-through
    /// as `__builtin_unreachable()` — a store followed by a licence for the C
    /// compiler to compute anything at all in the caller. It compiled, every
    /// test passed, and the answer was wrong by a constant.
    FellThrough,
}

impl Terminator {
    /// Blocks this one can transfer control to.
    #[must_use]
    pub fn successors(&self) -> Vec<BlockId> {
        match self {
            Self::Return(_) | Self::Unreachable | Self::FellThrough => Vec::new(),
            Self::Jump { target, .. } => vec![*target],
            Self::Branch {
                then_target,
                else_target,
                ..
            } => vec![*then_target, *else_target],
        }
    }
}

/// One parameter.
#[derive(Debug, Clone)]
pub struct Param {
    pub name: String,
    pub ty: HirType,
    pub origin: Origin,
    /// What the declaration said, beyond the type.
    ///
    /// The type does not carry it: `...args: number[]` and `args: number[]` are
    /// the same `Managed(Array(f64))`, and `x?: number` and `x: number = 1` are
    /// both an `f64` slot the callee always has. TypeScript distinguishes all
    /// three and this used to drop the distinction -- which is a precision loss
    /// of the kind `docs/records/notebooks/typescript-ledger.md` §16 exists to record, and
    /// `lower_param` was computing both halves of it and throwing them away.
    ///
    /// Nothing is emitted for it: a parameter is a parameter in every backend
    /// whatever its shape, and the work a rest or a default implies happens at
    /// the call -- `lower_arguments` gathers the array and usually evaluates
    /// the default. A default that captures a parameter binding instead runs
    /// in the callable's parameter entry, which owns that binding. This is a note on the
    /// declaration and costs one discriminant on a struct that already carries
    /// a `String`, an `Origin` and a `Facts`.
    pub shape: ParamShape,
    /// The declaration's numeric contract, used to build uniform-entry checks.
    /// It is not a value proof for an unchecked arrival. Flow analysis obtains
    /// parameter facts from actual callers or checked scalar contracts.
    ///
    /// Signature specialization also records its proved caller facts here when
    /// choosing a narrower ABI. A later analysis recomputes those proofs from
    /// the calls rather than trusting this declaration/bookkeeping field.
    pub known: facts::Facts,
    /// The scalar kind the parameter's type was **written** as -- `n: c_int`
    /// -- or `None`.
    ///
    /// An obligation and a fact at once (docs/records/notebooks/scalar-numbers.md, step 1):
    /// every call must prove its argument fits, and so inside the function the
    /// parameter is the kind's range, whole. Kept apart from `known` because
    /// it's the written type, which the strict check may rely on, and `known`
    /// is also where the optimizer narrows a parameter by what its callers
    /// pass (`signatures`), which it may not (decision Q2).
    pub written: Option<native::Scalar>,
}

/// What a parameter's declaration said, beyond its type.
///
/// [`Self::Optional`] and [`Self::Defaulted`] are *not* the same case, and the
/// difference is observable. An omitted optional parameter is `undefined`
/// inside the callee, which a caller can pass; an omitted defaulted one is
/// replaced by its initializer. Usually `lower_arguments` evaluates that at
/// the compiled call site; a capturing default instead belongs to the
/// callable's parameter entry. The fixed public ABI still requires defaulted
/// arguments: an external boundary cannot evaluate an initializer itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ParamShape {
    /// A declared parameter, present at every call.
    #[default]
    Ordinary,
    /// `...args: T[]`. An ordinary parameter of array type as far as the callee
    /// is concerned; the array is gathered by the call.
    Rest,
    /// `x?: T`, with no initializer. Absent means `undefined`, which is a *tag*
    /// rather than a zero -- so a caller supplying `0` is wrong rather than
    /// imprecise.
    Optional,
    /// `x: T = expr`. A compiled call supplies the initializer, or undefined
    /// where the callable owns its parameter environment and evaluates it.
    Defaulted,
    /// The unpublished text argument of a compiler-generated JSON writer.
    TextDestination,
}

/// One operation.
#[derive(Debug, Clone)]
pub struct Op {
    pub kind: OpKind,
    /// The type of the value this defines. [`HirType::Void`] when it defines none.
    pub ty: HirType,
    /// Where this came from. Not optional: it is the one property that cannot be
    /// recovered once a lowering has run without it.
    pub origin: Origin,
}

impl OpKind {
    /// A payload projection with no backend-specific failure contract.
    #[must_use]
    pub const fn unerase(value: ValueId) -> Self {
        Self::Unerase {
            value,
            failure: None,
            licence: Licence::Proved,
        }
    }

    /// A payload at a type the source asserts. Preparation licenses it from
    /// the contents proof or checks the tag at uses that need a native value.
    #[must_use]
    pub const fn claimed_unerase(value: ValueId) -> Self {
        Self::claimed_unerase_or_absent(value, Absent::Impossible)
    }

    /// A payload claim whose pointer can also represent one absence.
    #[must_use]
    pub const fn claimed_unerase_or_absent(value: ValueId, absent: Absent) -> Self {
        Self::Unerase {
            value,
            failure: None,
            licence: Licence::RepresentationClaim { absent },
        }
    }
}

/// What lets an [`OpKind::Unerase`] read its payload without a test.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Licence {
    /// Narrowing licensed it: a tag test on the path that reaches it, or a
    /// proof of every value that can arrive.
    Proved,
    /// A source type claims a representation the value might not have. A
    /// collection may have wider aliases, and a numeric step may yield a
    /// `BigInt` through an erased operand. Raw HIR only. Preparation resolves
    /// every claim before a backend sees the program.
    RepresentationClaim { absent: Absent },
    /// A claim stored into a field scalarization made a value. The slot's
    /// own representation is checked at the store, before its typed reads.
    StoredClaim { absent: Absent },
}

/// A parameter a bridge receives as a boxed record's pointer: its index among
/// the bridge's C parameters, and the function answering the record's `GType`
/// (`schema::boxed`, the one derivation the result path reads too).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct BoxedParameter {
    pub at: u32,
    pub get_type: String,
}

/// A parameter a bridge receives as C's array of objects and its length --
/// `GFile **files, gint n_files` -- each at its index among the bridge's C
/// parameters, which the compiled function takes as one `readonly GFile[]`
/// (`CHandles`, `nts_array_from_handles`). The two travel together so that
/// nothing can separate the array from the length that says how long it is.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct HandleArrayParameter {
    pub at: u32,
    pub length_at: u32,
}

/// What a bridge converts between C's arguments and the compiled function's
/// parameters. Derived once, with the bridge's C signature
/// (`native::callback_slots`), and read by both backends through
/// [`Bridging::parameter`]: a C argument and a compiled parameter differ in
/// number only where an array's length rides beside it, and that is decided
/// here and nowhere else.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Default)]
pub struct Bridging {
    pub boxed: Vec<BoxedParameter>,
    pub arrays: Vec<HandleArrayParameter>,
    /// Arguments a function of this program's converts to what the
    /// compiled function takes. Added by lowering, which alone knows what the
    /// closure takes.
    pub converted: Vec<ConvertedParameter>,
}

/// An argument C passes that `function`, a function of this program's that
/// lowering made, converts to the compiled function's parameter, called by
/// the bridge inside the callback, so what it throws stops there:
///
/// - a sequence -- nts:dom's `MutationRecordSequence`, `length` and `item` --
///   where the closure takes an array (lib.dom's `MutationObserver` callback
///   takes `MutationRecord[]`): a new array each call, as `WebIDL` makes one of
///   a `sequence<T>` for page script, given back after the call as a boxed
///   copy is;
/// - a 64-bit integer where the closure takes a number (`AsNumber<C>`):
///   exactly, and a `RangeError` past 2^53, as a call's result is.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ConvertedParameter {
    pub at: u32,
    pub function: String,
}

impl Bridging {
    /// The compiled function's parameter (after its receiver) that C's
    /// argument `at` becomes, or `None` for an array's length, which becomes
    /// part of its array instead.
    #[must_use]
    pub fn parameter(&self, at: usize) -> Option<usize> {
        let length = |array: &HandleArrayParameter| array.length_at as usize;
        if self.arrays.iter().any(|array| length(array) == at) {
            return None;
        }
        Some(
            at - self
                .arrays
                .iter()
                .filter(|array| length(array) < at)
                .count(),
        )
    }

    /// The boxed record C's argument `at` is, if it is one.
    #[must_use]
    pub fn boxed(&self, at: usize) -> Option<&BoxedParameter> {
        self.boxed
            .iter()
            .find(|parameter| parameter.at as usize == at)
    }

    /// The array of objects C's argument `at` is, if it is one.
    #[must_use]
    pub fn array(&self, at: usize) -> Option<&HandleArrayParameter> {
        self.arrays.iter().find(|array| array.at as usize == at)
    }

    /// The function that converts C's argument `at`, if one does.
    #[must_use]
    pub fn converted(&self, at: usize) -> Option<&ConvertedParameter> {
        self.converted
            .iter()
            .find(|converted| converted.at as usize == at)
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.boxed.is_empty() && self.arrays.is_empty() && self.converted.is_empty()
    }
}

/// What an array's slots hold before the program writes them, and who may
/// see one unwritten.
///
/// Two questions, which the three answers keep apart. **Memory**: may the
/// slots be left as they came from the allocator? Only where nothing --
/// not even a release of a half-built array after a throw -- can read one
/// before it is written. **Observation**: can code the source wrote read a
/// slot before it is written, and so see a hole? A backend whose typed
/// storage has no `undefined` (Wasm's) must prove every slot written before
/// such a read, unless the answer is no.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ArrayFill {
    /// Zeroed, and the source may read a slot it has not written:
    /// `new Array(n)`. A read there is a hole, `undefined`, and a zero is how
    /// a slot with no `undefined` in its representation says so.
    Holes,
    /// Zeroed, but every slot is written before any code the source wrote can
    /// read the array: a literal, a tuple, `Array.from`'s counted walk, the
    /// `Promise.all` result. Zeroed still, because a throw while it fills -- an
    /// element expression, a rejection -- may release it half built, and a
    /// release walks every slot.
    Filled,
    /// Not zeroed: this lowering writes every slot before anything at all can
    /// read one, with no throw between. Today `map` and the typed-array `of`
    /// alone: worth 7% on `pipeline`, and worth being narrow about, because
    /// the failure is reading uninitialized memory rather than a zero.
    Uninitialized,
    /// Headerless records in the array's own storage. The layout names the
    /// payload fields. Only memory placement may select this representation.
    Record(usize),
}

impl ArrayFill {
    /// Whether the allocator must zero the slots.
    #[must_use]
    pub fn zeroed(self) -> bool {
        !matches!(self, Self::Uninitialized | Self::Record(_))
    }

    /// Whether every slot is written before code the source wrote can read
    /// one: no hole is ever observed.
    #[must_use]
    pub fn dense(self) -> bool {
        !matches!(self, Self::Holes)
    }
}

/// The pure source conversion a frame-backed string fragment performs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum StringFormat {
    Number,
    /// A signed int32, formatted in decimal with no descriptor in memory:
    /// its magnitude, sign and length are scalars, bounded by [`Digits`].
    Int32(Digits),
    Bool,
    BigInt,
}

impl StringFormat {
    /// Runtime formatter for the fragment, shared by the native emitters.
    /// An int32's is the length of its magnitude; its digits are written by
    /// `nts_str_concat_write_u32` at the copy.
    #[must_use]
    pub const fn helper(self) -> &'static str {
        match self {
            Self::Number => "nts_str_number_fragment",
            Self::Int32(_) => "nts_str_u32_length",
            Self::Bool => "nts_str_bool_fragment",
            Self::BigInt => "nts_str_bigint_fragment",
        }
    }
}

/// What is proved about an int32 fragment's input wherever the fragment
/// runs: its sign, and how many decimal digits its magnitude has.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Digits {
    pub sign: DigitSign,
    /// The fewest and most digits of the magnitude, `1..=10`.
    pub min: u8,
    pub max: u8,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DigitSign {
    NonNegative,
    Negative,
    Either,
}

impl Digits {
    /// Nothing proved: any int32.
    pub const ANY: Self = Self {
        sign: DigitSign::Either,
        min: 1,
        max: 10,
    };

    /// What a value inside `facts` formats to. Only a whole interval inside
    /// int32 bounds anything; otherwise [`Self::ANY`].
    #[must_use]
    pub fn of(facts: facts::Facts) -> Self {
        const INT32_MIN: f64 = -2_147_483_648.0;
        const INT32_MAX: f64 = 2_147_483_647.0;
        if facts.maybe_nan || !(facts.lo >= INT32_MIN && facts.hi <= INT32_MAX) {
            return Self::ANY;
        }
        // Inside int32 by the test above; the casts are exact.
        #[allow(clippy::cast_possible_truncation)]
        let (lo, hi) = (facts.lo.ceil() as i64, facts.hi.floor() as i64);
        if lo > hi {
            return Self::ANY;
        }
        let digits = |n: u64| -> u8 {
            let mut count = 1;
            let mut bound = 10;
            while n >= bound {
                count += 1;
                bound *= 10;
            }
            count
        };
        let (sign, least, most) = if lo >= 0 {
            (DigitSign::NonNegative, lo.unsigned_abs(), hi.unsigned_abs())
        } else if hi < 0 {
            (DigitSign::Negative, hi.unsigned_abs(), lo.unsigned_abs())
        } else {
            // Zero is inside, so the shortest magnitude is one digit.
            (
                DigitSign::Either,
                0,
                lo.unsigned_abs().max(hi.unsigned_abs()),
            )
        };
        Self {
            sign,
            min: digits(least),
            max: digits(most),
        }
    }

    /// The most code units the text can take: digits and a sign.
    #[must_use]
    pub const fn longest(self) -> u8 {
        match self.sign {
            DigitSign::NonNegative => self.max,
            DigitSign::Negative | DigitSign::Either => self.max + 1,
        }
    }
}

/// What the types of an [`OpKind::InstanceOf`] name.
///
/// Which types share a layout is settled only once every function is lowered,
/// so the last two are a question for `lower::type_tests`, which leaves the
/// list a backend compares descriptors against.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum ClassTest {
    /// Classes: `x instanceof C`.
    Class,
    /// Written constructors or species that can reach a typed-array method.
    /// Preparation drops classes that no reachable expression can make.
    ViewSpecies,
    /// **Layouts**, not classes: the test a body makes before reading an
    /// object at a type's storage -- a `function`'s `this:` -- which every
    /// object laid out there passes, whatever its identity. Two classes of one
    /// shape, or a literal typed as a class, each have a descriptor of their
    /// own (`LayoutClasses::distinct`), so a test naming one shape's
    /// descriptor stopped the others.
    Layout,
    /// Types whose every value has a key that a value of one of `lacking` may
    /// not have. A type whose objects answer with the same descriptor as one
    /// of those is no answer: the object's presence bit is.
    Key { lacking: Vec<TypeId> },
}

/// What an operation does.
#[derive(Debug, Clone, PartialEq)]
pub enum OpKind {
    /// Pure primitive formatting into private frame storage, without a string header.
    /// The fragment has exactly one consumer, the final concatenation copy.
    StringFragment {
        input: ValueId,
        format: StringFormat,
    },
    /// Copy the strings and formatted fragments, in order, into one exact
    /// inline string. The operation borrows all its inputs throughout the copy.
    ConcatParts(Vec<ValueId>),
    /// A compiler-proof check, outside optimizer fact authority. It answers
    /// whether the original recipe agrees, and remains effectful until the
    /// validation materializer inserts its failure edge before ownership.
    /// Ordinary builds contain none. The boxed description keeps ordinary
    /// operation storage independent of the number of validation operands.
    Validation(Box<validation::Witness>),
    /// Construct one possibly-undefined value. A false component discards the
    /// payload value, without consuming its ownership. Both operands remain
    /// live until this operation; no view/move equivalence is implied.
    Optional {
        defined: ValueId,
        payload: ValueId,
    },
    /// Observe definedness without interpreting the payload.
    OptionalDefined(ValueId),
    /// Read a payload on a path proved defined for this exact logical value.
    /// The verifier checks the proof at the use, not a type annotation.
    OptionalPayload(ValueId),
    /// An integer-valued native data-pointer constant, in its declared pointer
    /// type. These bits carry neither allocation nor ownership, and never pass
    /// through a JavaScript number. All supported native ABIs have 64-bit pointers.
    ConstHandle(u64),
    /// Access native storage. The pointer's pointee is the memory type;
    /// conversions to/from source values are separate HIR operations.
    /// Indices count elements and must be signed native-width integers.
    NativeLoad {
        pointer: ValueId,
        index: ValueId,
    },
    NativeStore {
        pointer: ValueId,
        index: ValueId,
        value: ValueId,
    },
    /// Fixed function-local zeroed storage. Count is positive and layout checked.
    NativeLocal {
        count: u32,
    },
    /// An Objective-C class object, by name: what a constant typed
    /// `ObjcMeta<Tag>` in an `objc:` module is. Each backend reads it through
    /// the same cached, required lookup a class send uses. `frameworks` are
    /// the declaring module's, so a program that only names a class still
    /// links what defines it.
    ObjcClass {
        name: String,
        frameworks: Vec<String>,
    },
    /// An Objective-C selector, by name: `selector(Notes, "add")`, Swift's
    /// `#selector(Notes.add(_:))`. Each backend reads it through the same
    /// cached lookup a send to it uses.
    ObjcSelector {
        name: String,
    },
    /// `sizeof<T>()`: the byte size of native storage, as a `number`.
    ///
    /// **An op and not a constant, because the size is the target's.** A
    /// `long` is 8 bytes under LP64 and 4 under Windows' LLP64, so a layout
    /// holding one has two sizes, and HIR is shared by every target a program
    /// is built for. Folded to a constant during lowering, one target's answer
    /// was written into every target's program. Each backend resolves this from
    /// its own target and emits a literal, exactly as it already places fields.
    NativeSizeOf(native::Pointee),
    /// Byte count is a TS number, checked before conversion/allocation. Failure is null.
    NativeMalloc {
        bytes: ValueId,
    },
    NativeFree {
        pointer: ValueId,
    },
    /// `pointerBits(p)`: a data pointer's bits, C's `(uintptr_t)p`, as an
    /// unsigned 64-bit integer ([`native::Scalar::UIntPtr`]'s representation).
    ///
    /// **The one exception to [`HirType::NativePointer`]'s "never represented
    /// as a number", and named so it is the only one.** Inspection and nothing
    /// else: no storage is read, so an address that is not one -- a resource
    /// atom, a tagged word -- is answered rather than dereferenced, and no
    /// ownership moves, so a counted handle is borrowed for it as for `==`.
    ///
    /// **One way.** No operation makes a pointer from an integer, so the bits
    /// of a pointer are not an escape of it: they cannot be read through, kept
    /// alive or freed. A [`Self::ConstHandle`] is the nearest thing, and its
    /// bits come from a declaration, not from a value.
    NativePointerBits {
        pointer: ValueId,
    },
    /// A `StringView`: the string itself, lent to C for one call as the opaque
    /// `const NtsBorrowedString *` C reads with `nts_string_view`.
    ///
    /// **A loan, not a conversion**, and an op of its own for that reason: it
    /// was a `Convert` from the string to the pointer, which made "a managed
    /// value becomes a native pointer" something any `Convert` could say. It
    /// allocates nothing and holds no count: the pointer leans on the string
    /// (`rc`'s `Leaning`, through its operand), so the string's release follows
    /// the last read of the view -- the call it was lent for.
    NativeStringView {
        string: ValueId,
    },
    /// Form an address, without reading storage or changing its lifetime.
    NativeIndexAddress {
        pointer: ValueId,
        index: ValueId,
    },
    NativeFieldAddress {
        pointer: ValueId,
        field: u32,
    },
    /// Read a bit-field member as a value.
    ///
    /// Separate from `NativeFieldAddress` + `NativeLoad` because a bit-field
    /// **has no address**: `&p->ihl` is not an expression C has, so an HIR that
    /// produced one could only be emitted by a backend that fused the pair back
    /// together and hoped nothing had come between them. The model says the
    /// true thing instead -- there is no address here, so no op produces one.
    ///
    /// `field` indexes the record's declared members, as
    /// [`Self::NativeFieldAddress`] does, and the width and position come from
    /// the layout rather than from the op: two ops carrying the same fact is
    /// how they come to disagree.
    NativeBitLoad {
        pointer: ValueId,
        field: u32,
    },
    /// Write a bit-field member. The counterpart of [`Self::NativeBitLoad`],
    /// and separate for the same reason: there is no address to store through.
    NativeBitStore {
        pointer: ValueId,
        field: u32,
        value: ValueId,
    },
    /// `*destination = *source` -- one whole element, copied.
    ///
    /// A distinct operation and not a load followed by a store, because there
    /// is no value in between: an aggregate has no representation this IR can
    /// hold in a `ValueId`, which is exactly why reading a record member gives
    /// its address. Both operands point at the same pointee, checked.
    ///
    /// Overlap is undefined, as it is for `memcpy`, and nothing checks it.
    NativeCopy {
        destination: ValueId,
        source: ValueId,
    },
    /// The address of a **bridge**: a generated C function with `signature`
    /// that calls the compiled function `function`.
    ///
    /// A TypeScript function value is a managed closure object. Handing its
    /// address to C as something to call is not a conversion, it is a wrong
    /// answer that compiles -- and one a check against the real header cannot
    /// see, because the header and the emitted prototype agree about the
    /// parameter while the value passed for it is a heap object. So the bridge
    /// is a *thing in the program* rather than a cast: the backend emits a
    /// function with the foreign signature, and this is its address.
    ///
    /// The operand is a **static** closure -- one with no captured environment.
    /// A capturing closure has state that a bare C function pointer has nowhere
    /// to put; passing it would need a context parameter the callee agrees to
    /// carry, which is a different contract and not this one. Lowering refuses
    /// anything else, so by the time this exists the environment is known empty.
    ///
    /// Which compiled function it is comes from the closure's own type: its
    /// layout's first method, the same route a virtual call takes. Naming the
    /// function here as well would be a second derivation of that.
    ///
    /// **Unless `context` is set.** Then the closure may capture, and the
    /// signature's last parameter is its context: the bridge takes its receiver
    /// from there instead of from the static closure, and whoever passed the
    /// closure to C lent it (`nts_closure_lend`) for as long as C may call.
    ///
    /// **And `once`**, only with a context: C calls the bridge exactly once
    /// and passes nothing that would release the closure -- GIO's
    /// `GAsyncReadyCallback`, GIR's `scope="async"` -- so the bridge gives
    /// the closure back itself (`nts_closure_unlend`) after that one call.
    ///
    /// **And `bridging`**: the parameters C passes as a boxed record's
    /// pointer (`cairo_t *` to a draw function, a `GdkRGBA *` to a signal
    /// handler), which the compiled function takes in a box of the program's
    /// -- the bridge boxes each, a copy by the record's `GType`, as a result
    /// is boxed -- and those it passes as an array of objects and its length
    /// (`GFile **files, gint n_files`), which it takes as one array.
    NativeBridge {
        closure: ValueId,
        signature: std::sync::Arc<native::FnPointer>,
        context: bool,
        once: bool,
        bridging: Bridging,
    },
    /// An Objective-C block in this function's frame, which is what clang
    /// passes for `^{ ... }`: the address is the value, and it is valid until
    /// the function returns. A callee that keeps it copies it (`_Block_copy`),
    /// and the copy lends `context` again; disposing the copy gives it back.
    ///
    /// `invoke` is a `NativeBridge` with a context (the trampoline into the
    /// closure's compiled body), `context` the closure lent for the call, and
    /// `signature` the block's own, which names its invoke adapter and its
    /// type encoding. The block carries both words, so the adapter is one per
    /// signature, not one per closure.
    NativeBlock {
        invoke: ValueId,
        context: ValueId,
        signature: std::sync::Arc<native::FnPointer>,
    },
    /// The address of the Windows Runtime `Invoke` adapter for `signature`:
    /// `HRESULT (*)(void *self, A...)`, one per signature, which calls the
    /// bridge a delegate object holds with the context it holds and answers
    /// `S_OK`. What `nts_com_delegate` puts in the object's table; the object
    /// is a runtime call's result, so this is a constant and nothing more.
    DelegateInvoke {
        signature: std::sync::Arc<native::FnPointer>,
    },
    /// The nth parameter of the function, materialized as a value.
    Param(u32),
    /// The nth parameter of the block that defines it.
    BlockParam(u32),
    /// An exact integer of any width this compiler has.
    ///
    /// `i128` rather than `i64` because `bigint` is one of them, and the
    /// largest value the node profile writes is `0xffffffffffffffffn` -- 2^64-1,
    /// which is not an `i64`. Every narrower width still fits, so nothing that
    /// used this before had to change.
    ConstInt(i128),
    ConstFloat(f64),
    /// A logical dispatch selector passed through the native runtime's numeric
    /// ABI. Its value is the native column only at code generation; numeric
    /// analysis must not fold or specialize it using the logical index.
    DispatchSlot(u32),
    ConstBool(bool),
    ConstString(nts_semantic_schema::JsText),
    /// The immutable descriptor of a compiled literal matcher.
    RegExpMatcher(std::sync::Arc<regexp::Matcher>),
    /// `typeof` of an `@ntsAbi intrinsic` declaration, a string: `"function"`
    /// where the backend the program is prepared for provides the helper,
    /// `"undefined"` where it does not. Lowering is shared by every backend and
    /// cannot answer, so it leaves this; the first step of preparation answers
    /// it (`features::fold_provided`), so no later pass and no backend sees it.
    /// The declaration is never evaluated: a declaration has no effects.
    Provided(String),
    /// One immortal object per original source site, shared by every copy of
    /// the containing body. Backends cache by `site`, never by emitted name or
    /// equal contents: different sites must have different identities.
    ConstTemplate {
        site: u32,
        cooked: Vec<nts_semantic_schema::JsText>,
    },
    /// A concrete value becomes an erased one, tagged with what it was.
    ///
    /// The tag is not stored here: it is a function of the operand's type,
    /// which every pass already has. Storing it would create a second answer
    /// to one question and a way for the two to disagree.
    ///
    /// # Except for one thing the operand's type cannot say
    ///
    /// A reference that may be **absent** is a null pointer, and `null` and
    /// `undefined` are the same null pointer: `Managed(Object(id))` is the
    /// representation of `T`, of `T | null` and of `T | undefined` alike. So for
    /// a null operand the tag is not a function of the operand's type, and
    /// tagging it `OBJECT` unconditionally made `t?.mid?.leaf === null` answer
    /// `false` where node answers `true` -- a *wrong answer*, not a refusal,
    /// found by the Apple lane's chain sweep against node.
    ///
    /// [`Absent`] is that one fact, and it is genuinely not a second answer to
    /// the question above: it says what a **null** operand means, where the
    /// paragraph above says what a **reference** operand means. Nothing else in
    /// the IR holds it -- by the time a pass sees `managed<obj#1>` the union it
    /// came from is gone, which is why it is recorded where the erase is
    /// inserted and the TypeScript type is still in hand.
    ///
    /// # And what an array's null slots mean
    ///
    /// `slots` is the same fact one level down: what a **null element slot**
    /// of an erased array means. A `(string | null)[]` holds `null` as a null
    /// pointer, and once the array is erased the element type that said so is
    /// gone -- an erased read (`Array.isArray(a) ? a[1] : 0`) answered
    /// `undefined` for it. `Null` only where the operand is an array of
    /// references whose element admits `null` and not `undefined`; `Impossible`
    /// for everything else, which costs nothing. Each backend keeps it where its
    /// erased form has room: C and LLVM mark the array object
    /// (`nts_array_mark_null_slots`), the JVM the erased value itself. The two
    /// differ only for one array erased both as `(T | null)[]` and as `T[]`,
    /// which needs a `null` inside a `T[]` that the types forbid.
    Erase {
        value: ValueId,
        absent: Absent,
        slots: Absent,
    },
    /// The tag an erased value currently carries.
    ///
    /// `typeof` on an erased value is exactly this, which is why
    /// [`crate::hir::HirType::Erased`]'s tags are spelled as `typeof`'s
    /// answers.
    TagOf {
        value: ValueId,
    },
    /// An erased value becomes a concrete one, at the type the checker
    /// narrowed it to.
    ///
    /// Unchecked by construction: it is emitted only where narrowing licensed
    /// it, and the tag was tested on the path that reaches it. That is the one
    /// place in this feature where being wrong is silent rather than loud, so
    /// it is emitted from one function and nowhere else.
    Unerase {
        value: ValueId,
        /// Core's named stop when a backend cannot represent this payload
        /// view. A backend must use it instead of exposing a host cast error.
        /// Ordinary projections whose representation is proved carry none.
        failure: Option<String>,
        /// Why reading the payload unchecked is sound, or that it is still a
        /// claim to resolve.
        licence: Licence,
    },
    Binary {
        op: BinOp,
        lhs: ValueId,
        rhs: ValueId,
    },
    Unary {
        op: UnOp,
        operand: ValueId,
    },
    /// Reinterpret a value in a different representation.
    ///
    /// The one operation whose whole content is its result type. It appears only
    /// where specialization decided two adjacent values should live in different
    /// machine types — and each one is a cost, so a pass that inserts many is
    /// telling you it chose badly.
    ///
    /// **From a double to an integer it is exact**: the double was proved whole
    /// and in the integer's range, and not a `-0` whose sign anything reads. So
    /// a backend may hold either side as the other. What drops a fraction is
    /// [`UnOp::Trunc`].
    ///
    /// Nothing proves that of an argument converted to the integer a C
    /// signature declares (`specialize`'s `native_arguments` and
    /// `runtime_arguments`): there it is C's own conversion, and its one use is
    /// the call, which reads an integer.
    Convert(ValueId),
    /// Preserve object identity through a non-prefix interface field view.
    /// Source lowering licenses this through complete accessor families; it
    /// is never a structural record copy or an unchecked representation cast.
    FieldView {
        value: ValueId,
        source: TypeId,
        face: TypeId,
    },
    /// A call whose callee the checker resolved.
    Call {
        callee: Callee,
        args: Vec<ValueId>,
        /// Storage for the result, in the frame, measured in code units.
        ///
        /// Only for an external helper that returns a *fresh* string. The
        /// shared [`memory`] proof bounds its capacity, confines its uses to
        /// this frame, and proves that two results never need the slot at once.
        /// The helper fills storage supplied by the caller and marks the result
        /// `NTS_IMMORTAL`, so the release the counting pass emits is a no-op.
        ///
        /// This is [`OpKind::ObjectNew`]'s `frame` for a value whose size is not
        /// its type's. An object's layout says how big it is; a string's does
        /// not, which is why this carries a number and that carries a flag.
        frame: Option<u32>,
    },
    /// Return, with a value unless the function is `void`.
    Return(Option<ValueId>),

    /// Allocate an array. The element type is carried by the operation's own
    /// type, which is a [`ManagedType::Array`].
    ArrayNew {
        length: ValueId,
        /// What the slots hold before the program writes them: see [`ArrayFill`].
        fill: ArrayFill,
        /// The cohort region this array is made in: its handle
        /// (`nts_region_cohort`), as [`OpKind::ObjectNew`]'s `region`. Every
        /// append to it names the handle too (`nts_array_push_in`), so it
        /// grows there.
        region: Option<ValueId>,
    },
    /// The element count of a variable-length managed object.
    ///
    /// One operation for arrays and strings, because they share a header and
    /// it is the same field. For a string it counts UTF-16 code units, which is
    /// what `String.prototype.length` means.
    Length(ValueId),
    /// Does this numeric key name a current slot? The true edge may load it
    /// without another check. Kept intact until the bounds analysis has seen it.
    IndexPresent {
        array: ValueId,
        index: ValueId,
    },
    /// Which of `names` the string `key` is, or -1 where it is none of them:
    /// how a property key known only at run time selects one of the names a
    /// fixed layout has. The branches made from the answer are ordinary
    /// accesses, so nothing else in the compiler reads a layout by a key.
    KeyIndex {
        key: ValueId,
        names: std::sync::Arc<key_names::KeyNames>,
    },
    /// `array[index]`.
    ArrayGet {
        array: ValueId,
        index: ValueId,
        /// Whether the index still has to be tested at run time.
        ///
        /// A *decision*, recorded here rather than left to the backend, so that
        /// eliminating a check is visible in the HIR and can be tested for. See
        /// [`super::bounds`].
        checked: bool,
    },
    /// Address a record slot after performing the original array access's
    /// bounds check or growth. Only record field operations may use it.
    RecordSlot {
        array: ValueId,
        index: ValueId,
        layout: usize,
        checked: bool,
        grow: bool,
    },
    /// Access one field of a headerless record. The array operand anchors the
    /// slot's storage through this access when ownership is made explicit.
    RecordField {
        array: ValueId,
        slot: ValueId,
        field: u32,
        stored: Option<ValueId>,
    },
    /// Claim a reference. Produces nothing.
    ///
    /// Explicit rather than implied by a managed type, because whether anything
    /// counts is the provider's decision: `hir::rc` inserts these only under
    /// reference counting, and `HostGc` preparation removes every one that
    /// counts a managed reference. A few are emitted whatever the provider, such
    /// as the pair that keeps a suspended `async` frame alive (`hir::suspend`).
    Retain(ValueId),
    /// Give up a reference. Produces nothing.
    Release(ValueId),
    /// Allocate an object. The type is carried by the operation's own type,
    /// which is a [`ManagedType::Object`].
    /// One UTF-16 code unit of a string: `s.charCodeAt(i)`.
    ///
    /// An operation and not a call, for the same reason [`OpKind::ArrayGet`] is
    /// one. As a call its index has to match a C signature, which pins the index
    /// — and therefore the loop counter that produces it — to a `double`, and
    /// then every arithmetic step downstream is floating point. As an operation
    /// the analysis sees a `uint32` index and a result in `[0, 65535]`.
    ///
    /// `checked` is the reverse of an array's: out of range is `NaN` rather than
    /// a trap, so the flag says whether the result may be one. Where the index
    /// is proven inside the string, it cannot be, and the whole expression stays
    /// integral.
    StringUnitAt {
        string: ValueId,
        index: ValueId,
        checked: bool,
    },
    /// Read a module-scope variable.
    GlobalGet(u32),
    /// Write one. Produces nothing.
    GlobalSet {
        global: u32,
        value: ValueId,
    },
    /// Allocate an object.
    ///
    /// `frame: true` puts it in the caller's stack frame instead of the heap,
    /// which [`escape`] decides: a reference that never leaves the function
    /// that made it does not need to be anywhere a collector can see. A frame
    /// object is not reference counted, because there is nothing to count -- it
    /// goes away when the frame does.
    /// `null`.
    ///
    /// A reference has a value that is not an object, so `T | null` needs no
    /// tag beside it -- the null pointer *is* the tag. The op's type is the
    /// managed type the absence stands in for, because a null `NtsString *` and
    /// a null `NtsObj_Point *` are different types to C even though they are
    /// the same address.
    ///
    /// Separate from [`OpKind::ConstUndefined`] because `null === undefined` is
    /// **false**, and a program can observe the difference. They were one op
    /// once, and the compiler answered that comparison with `true`.
    ///
    /// A pointer has room for only one of the two, which is why a union
    /// carrying both is represented as [`HirType::Erased`] instead -- see the
    /// union arm of the representation decision. So when this op's type *is* a
    /// pointer, it and `ConstUndefined` emit the same thing and cannot be
    /// confused; when it is erased, they carry different tags.
    ConstNull,
    /// `undefined`, and `void`'s value.
    ///
    /// See [`OpKind::ConstNull`] for why the two are separate.
    ConstUndefined,
    /// The refused string: what a string-building operation answers where the
    /// string would pass the language's limit ([`string_limit`]), in place of
    /// building it. A program never sees it: the operation's refusal test
    /// compares the answer with this and throws `RangeError` first
    /// ([`refusal_spans`]). Typed as the string it stands in for.
    ///
    /// Not [`OpKind::ConstNull`]: the native runtimes answer one immortal
    /// string (`nts_string_refused`), whose length past the limit makes every
    /// operation it reaches refuse again at no cost to the path with room,
    /// while the JVM answers `null`. Each backend spells it as its runtime
    /// does.
    RefusedString,
    ObjectNew {
        frame: bool,
        /// The cohort region this object is made in: the handle the cohort's
        /// placement made (`nts_region_cohort`, `regions::place_cohorts`).
        /// Like `frame`, the site names its own home; nothing switches where
        /// other allocations go. Never with `frame`.
        region: Option<ValueId>,
    },
    /// Stop if a cell is read before its declaration filled it.
    ///
    /// Only on a cell for a name declared *below* the closure that reads it,
    /// and only on reads inside a closure body -- TypeScript rejects a direct
    /// use before declaration in the same scope, so a closure is the only way
    /// into that window.
    ///
    /// JavaScript throws a `ReferenceError` there. This compiler has a `throw`
    /// now, but not one the *runtime* can raise: a handler is a block and a
    /// `throw` is a jump the lowering emits, so nothing below the lowering can
    /// reach one. So this stops the program with the name rather than answering
    /// with the zero the cell still holds. One predictable branch, on the cells
    /// that have the window and no others.
    CellReady {
        cell: ValueId,
        /// The variable's name, for the message. Compile-time text: the check
        /// costs a load and a branch, and the string is only touched on the
        /// path that ends the program.
        name: String,
    },
    /// The one instance of a closure that stands for a named function.
    ///
    /// `nextTick(finish, stream)` needs `finish` as a value, and JavaScript's
    /// answer is a function object. This compiler's is a closure with no
    /// captures whose `call` forwards to `finish` -- and because it captures
    /// nothing there is nothing to distinguish two of them, so there is one,
    /// static and immortal. That is not only an optimization: `finish ===
    /// finish` has to be true, and an event emitter removing a listener finds
    /// it by exactly that comparison.
    ///
    /// Deliberately *not* used for a non-capturing arrow. `(() => 1) === (() =>
    /// 1)` is false in JavaScript -- two evaluations make two objects -- so
    /// folding those to one instance would answer a comparison wrongly.
    ///
    /// The type says which closure class, the way [`OpKind::ObjectNew`]'s does.
    ClosureStatic,
    /// `x instanceof C`, answered by the object's own class.
    ///
    /// The set of classes that satisfy it is **closed at compile time**: `C`
    /// and everything that extends it, which the hierarchy already knows. A
    /// compiled program cannot gain a subclass after it is built, so there is
    /// no chain to walk and no prototype to consult -- the test is a comparison
    /// against a handful of descriptor pointers, and usually against one.
    ///
    /// **The operand's type says what is known of it.** An erased one may be
    /// anything, and a value with no class -- a number, `null` -- is an
    /// instance of nothing. An object is one that is there: the native test
    /// reads its descriptor unasked, so only `class_tests`, which proves that,
    /// names an object here (`verify` refuses every other type).
    InstanceOf {
        value: ValueId,
        /// `C` and its subclasses, in a stable order so two runs of one
        /// compiler on one input emit the same program.
        classes: Vec<TypeId>,
        /// What `classes` name.
        test: ClassTest,
    },
    /// Make `view`, which the operation just before this one made, an
    /// instance of `class`: a class extending a typed array ([`ViewClass`]),
    /// whose instances are the same view with a class of their own
    /// (`docs/foundations/objects.md`, typed arrays). It answers nothing; the
    /// view itself is the instance from here on.
    ///
    /// **Directly after the view is made**, and the verifier holds it there:
    /// the view is seen by nothing before it has its class. That is what lets
    /// each backend give the class its own way. C and LLVM write the class's
    /// descriptor into the view; the JVM, where an object's class is fixed when
    /// it is made, makes the class's own object at the operation before
    /// instead. The made view can be null -- an allocation that failed, which
    /// the code after this tests -- and then nothing is written.
    ViewOfClass {
        view: ValueId,
        class: TypeId,
    },
    /// `object.field`, by index into the type's [`Layout`].
    ///
    /// An index rather than a name: the layout already decided the order, and
    /// a backend that had to look a name up would be free to disagree with the
    /// one that emitted the type.
    FieldGet {
        object: ValueId,
        field: u32,
    },
    /// `value.field`, where `value` is an **erased** union and every arm puts
    /// that field in the same place.
    ///
    /// # Why this is not `Unerase` followed by `FieldGet`
    ///
    /// That is what it was, for one evening. It says *reinterpret the pointer
    /// as this arm*, which is an instruction rather than a fact: on C and LLVM
    /// it is free -- a cast between two structs with a common initial sequence
    /// is what base-first layout already relies on -- and on the JVM it is a
    /// `CHECKCAST` against one named class, which throws
    /// `ClassCastException: Right cannot be cast to Left` on every other arm.
    ///
    /// Worse than throwing, it is **inexpressible** there: the unerase names
    /// one arm, so a backend cannot learn the others from it, and the failing
    /// cast is the only instruction the IR licenses. So the op states the fact
    /// and each backend picks its own instruction:
    ///
    /// ```text
    /// C, LLVM   the pointer read, unchanged
    /// JVM       one `instanceof`, `checkcast` and `getfield` per arm
    /// ```
    ///
    /// The JVM lane measured the alternative -- a synthesised interface with an
    /// accessor -- at 6213 ns/pass against 1759 for the chain, because an
    /// interface makes every read a megamorphic `invokeinterface` whose itable
    /// lookup defeats inline caching. Record 0289.
    ///
    /// # The precondition, which is the whole contract
    ///
    /// **Every arm agrees about that field's name, index and representation.**
    /// Lowering establishes it with `same_slot` -- names *and* representations,
    /// because a rule matching names alone emits a load that reads a `double`
    /// out of a slot holding a pointer and nothing refuses.
    ///
    /// The agreement is a **prefix and not a set**: a field behind a
    /// disagreement has no known offset even where it agrees itself, so `field`
    /// is always less than the length of the arms' common prefix. That is what
    /// makes the pointer read sound *and* what makes the per-arm `getfield`
    /// sound.
    ///
    /// A value matching no arm is a program the checker should have rejected.
    /// The last arm still takes its test rather than being a fallthrough, so
    /// what happens there is a named refusal and not a cast nobody chose.
    SharedFieldGet {
        value: ValueId,
        /// Every arm, in the union's own order -- stable across runs, and the
        /// order a backend's test chain should follow.
        ///
        /// `arms` rather than `classes`, which is what [`OpKind::InstanceOf`]
        /// calls the same shape: these are union members and only incidentally
        /// classes, and a reader arriving from that variant should notice.
        arms: Vec<TypeId>,
        /// The index, equal in every arm by the precondition above.
        field: u32,
    },
    /// `object.member`, where several distinct layouts can reach this slot and
    /// they do **not** agree about where the member is.
    ///
    /// The counterpart of [`OpKind::SharedFieldGet`], and the reason both exist:
    /// that one states *the arms agree about this index*, which is what licenses
    /// C and LLVM to skip every test and read. This one states *the arms differ*,
    /// which licenses nothing and obliges each backend to say which arm it is
    /// looking at.
    ///
    /// # Why the operand is erased, and why nothing here names an interface
    ///
    /// The slot this reads through is an interface -- or a type alias to an
    /// object type, which is the same hazard under a different spelling -- that
    /// more than one layout can inhabit. **Such a slot erases**, and it has to:
    /// on the JVM an interface that declares a property is not emitted as a JVM
    /// interface at all (one has no instance fields), so it becomes a class, and
    /// `assignable_types` refuses every store of another class into it. A slot
    /// typed at the interface therefore cannot hold an inhabitant there.
    ///
    /// An erased slot can, and the chain tests the **inhabitants**. It never
    /// casts to the interface -- `hierarchy::declared`'s doc says what that
    /// costs: *"a value erased from `A` and unerased to `C` is a `checkcast
    /// nts/gen/C` that throws"*, which is record 0289's history, seventeen
    /// throws in one example, fixed by replacing the unerase with the chain.
    ///
    /// So no backend has to ask whether a `TypeId` is an interface. The op
    /// carries the *consequence* -- these layouts, these indices -- exactly as
    /// `SharedFieldGet` carries arms instead of "this is a union".
    ///
    /// # The contract
    ///
    /// - `arms` **over-approximates** the inhabitants: every value that can
    ///   reach here matches some arm. That is what makes the no-match path
    ///   unreachable, and it is not statically checkable -- the abort is what
    ///   makes a violation loud instead of a load from the wrong offset.
    /// - Each arm carries **its own** index. This is the whole difference from
    ///   `SharedFieldGet`, whose one index is shared by construction.
    /// - Every arm declares the member at the op's result type. Checked in
    ///   [`super::verify`]: the arms may disagree about *where*, never about
    ///   *what*, or a load reads a `double` out of a slot holding a pointer.
    /// - Arms are distinct **layouts**, deduplicated as such: several `TypeId`s
    ///   share one [`Layout`], so a chain built from type ids without that step
    ///   emits the same test twice.
    /// - The last arm still takes its test rather than being a fallthrough, so
    ///   what happens on no match is a named abort and not a cast nobody chose.
    ///
    /// ```text
    /// C, LLVM   a descriptor-pointer test per arm, then that arm's member
    /// JVM       one `instanceof`, `checkcast` and `getfield` per arm
    /// ```
    OpenFieldGet {
        object: ValueId,
        /// Every layout that can arrive, in a stable order -- the order a
        /// backend's test chain should follow, and the order that makes two runs
        /// of one compiler on one input emit the same program.
        arms: Vec<FieldArm>,
    },
    /// `object.member = value`, through the same open slot. Produces nothing.
    ///
    /// Everything [`OpKind::OpenFieldGet`] documents applies, with one addition:
    /// the arms must agree about the member's type for the *stored* value's
    /// sake as well, which is the same check from the other side.
    OpenFieldSet {
        object: ValueId,
        arms: Vec<FieldArm>,
        value: ValueId,
    },
    /// `object.field = value`. Produces nothing.
    FieldSet {
        object: ValueId,
        field: u32,
        value: ValueId,
    },
    /// `await p`: suspend until `p` settles, and produce what it settled with.
    ///
    /// An operation rather than a call, because it is neither. A call returns to
    /// its caller; this one *returns to the event loop* and comes back later, in
    /// a different C function, with the locals it needs restored from a heap
    /// frame. No runtime helper can do that on a function's behalf -- the
    /// transformation is of the function itself.
    ///
    /// It survives only as far as [`super::suspend`], which splits the block
    /// here and rewrites the function into a state machine. Nothing downstream
    /// sees one.
    Await {
        promise: ValueId,
        /// Where a *rejection* goes, when this `await` is inside a `try` with a
        /// `catch`.
        ///
        /// `None` is the ordinary case: nothing here catches, so a rejected
        /// promise rejects this function's own, which is what
        /// [`super::suspend`]'s shared exit does.
        ///
        /// It has to be recorded at the lowering because that is the only place
        /// that knows. Exceptions here are *fully lowered* -- a handler is a
        /// block and a `throw` is a jump the lowering emits -- so by the time
        /// `suspend` runs there is no `try` left to find, only blocks. A
        /// rejection is the one edge into a handler that no `throw` wrote, and
        /// this is how it is written.
        rejects_to: Option<Rejection>,
    },
    /// `yield v`: hand `v` to whoever is walking this generator, and stop here.
    ///
    /// The mirror of [`OpKind::Await`] and the same transformation: the
    /// function returns and comes back later with its locals restored from a
    /// heap frame. What differs is *who* resumes it. An `await` hands control
    /// to the event loop and is resumed by a subscription; a `yield` hands
    /// control to the **caller**, and is resumed by the caller asking for
    /// another element. So there is no subscription and no promise, and the
    /// suspension is an ordinary `return`.
    ///
    /// Typed `Bool` where the body reads how it was resumed: whether a close
    /// resumed it to return. Otherwise it produces nothing.
    ///
    /// Without a value it only stops: an `async function*` has delivered its
    /// element to whoever asked before it gets here
    /// ([`super::lower::async_generators`]).
    ///
    /// It survives only as far as [`super::suspend`].
    Yield {
        value: Option<ValueId>,
    },
    /// The frame the enclosing `async function*` runs in, typed as the
    /// abstract generator it extends.
    ///
    /// An async generator answers its caller through its frame -- the promise
    /// of the request it is serving is a field there -- so its body names the
    /// frame, which does not exist until [`super::suspend`] makes it. That pass
    /// replaces this with the resumption's one parameter; it survives no
    /// further, and it is never spilled, being what everything else is spilled
    /// into.
    OwnFrame,
    /// Suspend: subscribe `frame` to `promise`, to be resumed by `resume`.
    ///
    /// One operation rather than a function-pointer *value* plus a call. A
    /// function address has no type in this IR -- it is not managed, and
    /// spelling it as a pointer-sized integer would be a lie the backend has to
    /// undo. Naming the callee here also keeps the edge visible: a function
    /// reached only through a pointer inside a runtime structure is one
    /// `hir::reachable` would prune, and the failure would be a link error
    /// rather than a diagnostic.
    ///
    /// Produces nothing. The suspension itself is the `Return` that follows.
    ///
    /// **With no promise, the resumption is queued as a microtask at once**:
    /// an `await` of a value already in hand (`super::settled`), which takes
    /// exactly the one job a subscription to a fulfilled promise queues.
    Suspend {
        promise: Option<ValueId>,
        frame: ValueId,
        resume: String,
    },
    /// Subscribe a **reaction closure** to a promise: `p.then(f)` and its
    /// siblings. Produces nothing.
    ///
    /// One operation for the same reason [`Self::Suspend`] is one, plus a second:
    /// the runtime takes an `NtsTask` **by value**, and this IR models no struct
    /// values -- so `nts_promise_subscribe(p, nts_callback_task(r, slot, false))`
    /// cannot be two ops with a temporary between them. Each backend writes the
    /// nested pair, which is the shape `Suspend` already emits (a compound
    /// literal in the argument position).
    ///
    /// **The reaction takes nothing and returns nothing**, which is not a
    /// simplification but the runtime's actual contract:
    /// `nts_callback_call` spells the callee
    /// `((void (*)(NtsHeader *))methods[slot])(callback)` -- the receiver alone.
    /// So a reaction that needs the settled value **captures the promise** and
    /// reads it, exactly as a suspended frame does, rather than being handed it.
    ///
    /// `slot` is the reaction's own `call` index, carried because the runtime
    /// dispatches through it and guessing is silent: `nts_closure_call_slot`'s
    /// own documentation warns that guessing 0 "does not fail to link and does
    /// not fail to load; it calls through a null entry the first time the task
    /// runs".
    PromiseSubscribe {
        promise: ValueId,
        reaction: ValueId,
        slot: u32,
    },
    /// `array[index] = value`. Produces nothing.
    ///
    /// A `checked` store may also **grow the array by one**, where the index is
    /// exactly the current length — `xs[xs.length] = v` extends an array in
    /// JavaScript. Views keep their fixed length.
    ArraySet {
        array: ValueId,
        index: ValueId,
        value: ValueId,
        checked: bool,
    },
}

/// The zero of a representation: a value of `ty` that occupies its slot and
/// says nothing.
///
/// Two callers, one fact. `split.rs` needs one for an edge that carries no
/// payload, and `lower.rs` needs one for the `value` slot of an iterator
/// result whose `done` is `true` -- a slot no read may reach. Written twice
/// they would be two derivations of one thing, and the first disagreement
/// would be a constant of the wrong representation in a live slot.
///
/// **The reference arms are the reason this moved.** `split.rs`'s copy fell
/// through to `ConstFloat(0.0)` for everything it did not name, and a union's
/// payload is `Managed` whenever one of its members is a reference -- so an
/// absence edge in `string | undefined` would hand a float to a pointer
/// parameter. Whether that was reachable is a separate question; it is not
/// reachable from here.
/// Whether a value of this type has a length an [`OpKind::Length`] can read.
///
/// Every one of these keeps it in the header a reference carries: an array
/// because it can grow, a view through its buffer, a map, a table and a set
/// because each owns arrays besides, a string because a string *is* a header,
/// and an erased value through its tag. Nothing else has one.
///
/// **Written because the C backend's fallback answered `x->length` for anything
/// it did not name**, which is correct for the six above and, for an ordinary
/// object type, a member no struct has. `([...x]) => f(x)` with no annotation
/// gives the parameter the `Iterable` its pattern implies, `rest_tail` pushed a
/// `Length` and a slice against it, `verify` had no rule about the operand, and
/// `emit-c` wrote `v1->length` on a struct -- **C that does not compile, from a
/// program nothing refused.** 23 of test262's built-ins `compareArray` files and
/// 14 of `test/language` reach it, the second through a generator rather than an
/// `Iterable`, which is what says the rule belongs on the *type* rather than on
/// either shape.
///
/// Read by `verify::check_lengths`, which makes a violation loud, and by
/// `rest_tail`, which refuses by name so the common case gets a sentence instead.
#[must_use]
pub fn carries_a_length(ty: &HirType) -> bool {
    matches!(
        ty,
        HirType::Erased
            | HirType::Managed(
                ManagedType::Array(_)
                    | ManagedType::Template
                    | ManagedType::View(_)
                    | ManagedType::Map(_, _)
                    | ManagedType::Table(_, _)
                    | ManagedType::Set(_)
                    | ManagedType::String
            )
    )
}

#[must_use]
pub fn zero_of(ty: &HirType) -> OpKind {
    match ty {
        HirType::Bool => OpKind::ConstBool(false),
        HirType::Int { .. } | HirType::BigInt => OpKind::ConstInt(0),
        HirType::Managed(_) | HirType::NativePointer(_) => OpKind::ConstNull,
        HirType::Erased | HirType::Void | HirType::PossiblyUndefined(_) => OpKind::ConstUndefined,
        _ => OpKind::ConstFloat(0.0),
    }
}

/// Whether a checked write can append at the array's current length.
/// Views are windows onto buffers with a fixed extent. Native reference
/// counting resolves the writable slot before reading the old contents.
#[must_use]
pub fn array_write_may_grow(func: &Func, array: ValueId) -> bool {
    matches!(
        func.values[array.0 as usize].ty,
        HirType::Managed(ManagedType::Array(_))
    )
}

/// A growing write may use the integer bounds check only when the index
/// cannot wrap to the current length on conversion to the runtime's word.
#[must_use]
pub fn array_index_fits_word(ty: &HirType) -> bool {
    matches!(ty, HirType::Int { bits, .. } if *bits <= 32)
}

/// What a call reaches.
///
/// Not a value: a resolved call names its target statically, which is the whole
/// reason to have resolved it. A callee that had to be computed would be a
/// different operation, and one this lowering does not yet accept.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Callee {
    /// A function declared in the compiled program. Emits a static call.
    Direct(String),
    /// Declared outside the compiled set — an import from a package, or an
    /// ambient declaration. The signature is known, so the call is still typed
    /// exactly; what is missing is a definition to call, which the linker or the
    /// platform supplies.
    External(String),
    /// A C function whose ABI is authored in its resolved declaration. Distinct
    /// from runtime calls: a TypeScript `number` is not an ABI declaration.
    Native(std::sync::Arc<native::Function>),
    /// A method something overrides, so which implementation runs depends on
    /// what the receiver *is* rather than on what its type says.
    ///
    /// The slot is an index into the receiver's class table, numbered against
    /// the class that first declared the method so that every class in a
    /// hierarchy agrees about it. `declared` names the implementation the
    /// receiver's static type would reach, which is what gives the call its
    /// signature — the table stores untyped pointers, and something has to say
    /// how to call one.
    ///
    /// A method nothing overrides is [`Callee::Direct`]. That is not an
    /// optimization applied afterwards: a call site knows which it is, because
    /// the hierarchy is closed and the compiler has all of it.
    Virtual { slot: u32, declared: String },
    /// A function *value* being called: `f(x)` where `f` is a parameter, a
    /// local, or anything else that holds a closure.
    ///
    /// A closure is an object with one method, so this is a dispatch like any
    /// other -- but there is no declaration to take a signature from, because
    /// every closure of the type has its own. The signature is built from the
    /// call itself, which knows the argument types and the result type exactly.
    Closure { slot: u32 },
}

/// The jump a rejected `await` takes into an enclosing `catch`.
///
/// The handler's parameters are the thrown value followed by one per name the
/// edges into it disagreed about — see `lower::open_handler`. A rejection is an
/// edge like any other for the purpose of computing that list, and unlike any
/// other in that the block it leaves does not exist yet: [`super::suspend`]
/// creates it when it splits the function at this `await`.
///
/// So the arguments are settled at the lowering, with the reason's slot left to
/// be filled by the only pass that has one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rejection {
    /// The handler block, numbered in the *unsplit* function.
    ///
    /// `suspend` remaps it: `segment_layout` already records where each
    /// original block's first segment lands, which is exactly what a jump to a
    /// handler wants.
    pub handler: BlockId,
    /// What to pass, in the handler's parameter order, with the reason's place
    /// held by [`Rejection::reason_at`].
    pub args: Vec<ValueId>,
    /// Which argument is the reason. Zero today, because the thrown value is
    /// pushed first so that its position does not depend on how many names the
    /// edges disagreed about — and carried rather than assumed, because that is
    /// a decision of `open_handler`'s and this is a different file.
    pub reason_at: usize,
}

/// A binary operator, after the source operator has been resolved against its
/// operand types.
///
/// `+` is not one operator: on two numbers it is arithmetic, on two strings it is
/// concatenation, and the two lower to nothing alike. Resolving that here means
/// no backend has to ask again.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BinOp {
    Add,
    Sub,
    Mul,
    Div,
    Rem,
    /// String concatenation. Distinct from [`BinOp::Add`] on purpose.
    Concat,
    Lt,
    Le,
    Gt,
    Ge,
    Eq,
    Ne,

    /// Bitwise operators, on operands already coerced by [`UnOp::ToInt32`] or
    /// [`UnOp::ToUint32`].
    ///
    /// JavaScript defines these as `ToInt32`, then the machine operation, then
    /// back — which makes the *result* whole and inside int32 whatever the
    /// inputs were. That is not a hint about likely values, it is a guarantee
    /// from the language, and it is why `x | 0` is the idiom for "this is an
    /// integer". The coercion is a separate operation so that the guarantee
    /// lands on a value the analysis can see.
    BitAnd,
    BitOr,
    BitXor,
    Shl,
    /// Arithmetic (sign-propagating) right shift, JavaScript's `>>`.
    Shr,
    /// Logical right shift, JavaScript's `>>>`. The one bitwise operator whose
    /// result is *uint32*, and so the one that can exceed int32.
    UShr,

    /// `Math.min` and `Math.max`.
    ///
    /// Not C's `fmin`/`fmax`, which return the non-NaN operand where JavaScript
    /// returns NaN, and which have their own opinion about the two zeroes.
    Min,
    Max,
}

/// A unary operator.
///
/// Negation is its own operation rather than `0 - x`, which is a different
/// function: IEEE says `0.0 - 0.0` is `+0.0`, while `-(0.0)` is `-0.0`. The two
/// zeroes are distinguishable — `1/x` tells them apart — so lowering negation to
/// a subtraction silently changes results.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum UnOp {
    Neg,
    Not,
    /// JavaScript's `ToInt32`: truncate toward zero, reduce modulo 2^32, then
    /// reinterpret as signed. Maps NaN and both infinities to `0`.
    ///
    /// Not a C cast. `(int32_t)x` on an out-of-range double is undefined
    /// behaviour, while `ToInt32` is total and wraps.
    ToInt32,
    /// JavaScript's `ToUint32`. As above, reinterpreted unsigned.
    ToUint32,
    /// Leading zero bits in a 32-bit unsigned integer. Zero has 32.
    CountLeadingZeros,

    /// `Math.floor`, `Math.ceil`, `Math.trunc`, `Math.round`, `Math.abs`.
    ///
    /// The rounding four are *proofs of wholeness*, in the way `x | 0` is a
    /// proof of int32-ness — and a stronger one, because they keep the
    /// magnitude instead of wrapping it. They are how an author says "this is
    /// an integer" about a value too large for int32.
    ///
    /// `Round` is not C's `round`: JavaScript rounds a half toward positive
    /// infinity, so `Math.round(-1.5)` is `-1` where C says `-2`.
    ///
    /// Typed as an integer, the result was proved to fit that type, and a `-0`
    /// is its zero: `x | 0` of a double in range is a `Trunc` typed `i32`.
    Floor,
    Ceil,
    Trunc,
    Round,
    Abs,

    /// `Math.sqrt`.
    ///
    /// The one transcendental-looking function that is not one: IEEE-754
    /// requires a correctly rounded square root, so C's `sqrt` and JavaScript's
    /// `Math.sqrt` are the same value on every input, including the negatives
    /// where both are NaN. `Math.sin` is not, which is why it is not here.
    Sqrt,

    /// JavaScript truthiness.
    ///
    /// Not a comparison against zero: `NaN` is falsy and is not equal to
    /// anything, and both zeroes are falsy while only one of them compares
    /// equal to `0` in an interval. What `&&` and `||` branch on.
    Truthy,
}

/// One field of an object, in layout order.
#[derive(Debug, Clone)]
pub struct Field {
    pub name: PropertyKey,
    pub ty: HirType,
    /// The scalar kind the property's type was **written** as, or `None`;
    /// see [`Param::written`]. Every store must prove its value fits, and so
    /// a read is the kind's range.
    pub written: Option<native::Scalar>,
    /// The class that declares this field, where it is a class's at all.
    ///
    /// **A stated fact rather than a derived one.** A `#` name is per class, so
    /// `class Base { #count }` and `class Derived extends Base { #count }` are
    /// two fields with one name, and both are in the derived layout. Nothing
    /// else in a `Layout` can separate them: the checker's member list marks
    /// both `own`, and the JVM emitter was inferring an owner by *arithmetic* --
    /// "fields are base-first, so the declaring class is the highest ancestor
    /// still long enough to contain this index" -- which is the same kind of
    /// assumption C makes about offsets, one level up.
    ///
    /// Each backend spells the distinction its own way. C derives a distinct
    /// member identifier, because a struct has one namespace; the JVM needs no
    /// spelling at all, because a `Fieldref` names its declaring class and Java
    /// has field hiding. Putting a mangled *name* in the layout was a C-shaped
    /// answer in a structure both read, and it produced `NoSuchFieldError` on
    /// the other lane.
    ///
    /// `None` for a field no class declares -- a tuple's `_0`, a closure's
    /// capture, an anonymous object type's member.
    pub declared_by: Option<TypeId>,
    /// Never written after construction — semantic, not syntactic, so
    /// `Readonly<T>` counts. Load-bearing: `const` in C, `ACC_FINAL` on the
    /// JVM, hoistable loads, and no write barrier on a reference field that is
    /// never stored to.
    pub readonly: bool,
}

/// One declared class, and the schema types that are instances of it.
///
/// See [`Program::classes`] for why identity is recorded beside the layout
/// rather than in it.
#[derive(Debug, Clone)]
pub struct ClassIdentity {
    /// The declaring symbol. Two classes differ here and nowhere else that a
    /// layout can see.
    pub symbol: u32,
    /// The declared name, for a descriptor's symbol and for what it reports
    /// itself as.
    pub name: String,
    /// A named declaration's machine-independent source identity. This stays
    /// distinct from its display name and its physical instantiation.
    pub source: Option<NamedClassSource>,
    /// Every schema type that is an instance of this class.
    pub types: Vec<TypeId>,
}

/// The source identity of a named class, before layouts or backend spelling.
/// Anonymous expressions and compiler-provided classes have no named source.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct NamedClassSource {
    /// Semantic owner, for publication equality only; never rendered in names.
    pub symbol: u32,
    pub module: String,
    pub scopes: Vec<String>,
}

/// One published constructor's semantic identity and actual emitted owner.
/// Display names are not linkage names: two modules may declare one name.
#[derive(Debug, Clone, Copy)]
pub struct PublishedClass<'a> {
    pub emitted: &'a str,
    pub identity: &'a ClassIdentity,
    pub receiver: ClassId,
}

/// One interface declaration, independent of its physical layouts.
///
/// Instantiations belong to one declaration even when their fields have
/// different storage. Conversely, unrelated empty interfaces can share a
/// layout without becoming the same interface.
#[derive(Debug, Clone)]
pub struct InterfaceIdentity {
    pub symbol: u32,
    pub name: String,
    /// Used schema types of this declaration, sorted and distinct.
    /// Each keeps its own semantic identity: equal pointer storage does not
    /// equate nullable and optional field contracts.
    pub types: Vec<TypeId>,
    /// Semantic instantiation names, independent of a shared layout's name.
    /// Diagnostic metadata only; it cannot decide storage or assignability.
    pub names: std::collections::BTreeMap<TypeId, String>,
    /// Each used instantiation's declared parents, in declaration order.
    ///
    /// These are semantic edges from the snapshot, independent of shared
    /// storage. Several parents form a DAG; a parent may share this type's
    /// layout or have no layout in the emitted program. Consumers must resolve
    /// and prove the edges they use rather than infer them from field prefixes.
    /// A present empty list proves a root. A missing entry is unknown.
    /// This metadata does not participate in layout collection or merging.
    pub parents: std::collections::BTreeMap<TypeId, Vec<TypeId>>,
}

/// A layout's entries, in logical selector order. An absent key has no body
/// in this layout, regardless of how many selectors the program declares.
pub type DispatchMethods = std::collections::BTreeMap<u32, String>;

/// How one object type is laid out.
///
/// The compiler's answer to "where is this field", decided once and consumed by
/// every backend — so a C struct and a JVM `field_info` table cannot disagree
/// about the order. The C backend's object descriptor is built from this; the
/// descriptor is what the runtime reads, and this is what the compiler decided.
#[derive(Debug, Clone)]
pub struct Layout {
    /// Every schema type that has this layout.
    ///
    /// More than one, because TypeScript is *structurally* typed: `Point` and
    /// the anonymous `{ x: number; y: number }` of a literal are the same type,
    /// and giving them separate layouts would emit two C structs that are the
    /// same struct and could not be passed to each other.
    pub types: Vec<TypeId>,
    /// The source name, for diagnostics and for the emitted type's name.
    pub name: String,
    pub fields: Vec<Field>,
    /// This class's implementation for each dispatch slot, where it has one.
    ///
    /// Empty for a class in a hierarchy where nothing is overridden, which is
    /// most of them — and an empty table is no table at all in the emitted code.
    pub methods: DispatchMethods,
    /// The interfaces this class implements, transitively closed and sorted.
    ///
    /// Separate from [`Self::base`] for a structural reason rather than a
    /// stylistic one: a class extends **one** thing and implements **many**,
    /// and folding an interface into `base` leaves `class C extends B
    /// implements Sink` nowhere to put the second edge. The JVM has the same
    /// split in the class file -- `super_class` is one and `interfaces[]` is a
    /// list -- and needs it downstream too, because `invokevirtual` and
    /// `invokeinterface` are different instructions chosen by which kind of
    /// edge the declared type came from.
    ///
    /// **Transitively closed**, so `interface A extends B` makes an implementer
    /// of `A` declare `B` as well: the JVM does not walk that at the call site.
    /// **Sorted**, so one compiler on one input emits one byte sequence -- a
    /// set iterated in hash order would make the emitted class files differ
    /// between builds and the jar-drift test would report it as a failure.
    ///
    /// Recorded here rather than derived in a backend. The derivation available
    /// there is "a class fills every slot this root numbered", and slots are
    /// numbered per method across the program, so two unrelated roots sharing a
    /// method name would share a slot and the derived edge would be a guess
    /// that is usually right. That is the same shape as recovering `base` by
    /// matching field prefixes, and it is rejected here for the reason it is
    /// rejected there.
    pub interfaces: Vec<TypeId>,
    /// What this class extends, where the program declares it.
    ///
    /// `None` for an anonymous type, a closure, a tuple, and for a class with
    /// no `extends` — and also for the four provided error classes, which this
    /// program does not declare and whose relation to `Error` is spelled where
    /// `instanceof` needs it rather than carried here.
    ///
    /// Load-bearing for *merging*. Layouts are structural, so `class B extends
    /// A {}` that adds nothing has A's fields and A's dispatch table and used to
    /// merge into A — one layout, one descriptor, and `b instanceof A` true of
    /// an `A`. Two types that differ only in what they extend are two classes,
    /// and this is what [`Layout::same_shape`] compares to say so.
    ///
    /// A `TypeId` rather than a layout index, because indices move as layouts
    /// merge and a `TypeId` does not. [`Program::base_layout`] resolves it.
    pub base: Option<TypeId>,
}

/// A class extending a typed array (`class Bytes extends Uint8Array {}`).
///
/// Its instances are views, `ManagedType::View`, as its builtin base's are --
/// the same struct, read and written at the same width -- with a class of
/// their own: a descriptor that is the view's in everything but its name, so
/// `instanceof` compares it as it compares any class's
/// (`docs/foundations/objects.md`, typed arrays). Not a [`Layout`], because it
/// lays nothing out: it has no fields, and its storage is the runtime's.
#[derive(Debug, Clone)]
pub struct ViewClass {
    /// The class's instance type, which [`OpKind::InstanceOf`] and
    /// [`OpKind::ViewOfClass`] name.
    pub class: TypeId,
    /// The source name, for the descriptor's and the emitted class's name.
    pub name: String,
    pub source: Option<NamedClassSource>,
    /// The view's element type, which says which of the nine it is.
    pub element: HirType,
    /// The view class it extends, or `None` where it extends the builtin.
    pub base: Option<TypeId>,
    /// What its species makes, where that runs code of the program's -- a
    /// constructor its chain declares, or a `static [Symbol.species]` naming a
    /// known class. `None` where its species is the same view with its class,
    /// which the runtime makes from the receiver's descriptor.
    pub species: Option<ViewSpecies>,
}

/// A view class's species, as the functions that make each of its two forms:
/// `subarray`'s `new C(buffer, byteOffset, length)` and `slice`'s `new
/// C(count)`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ViewSpecies {
    pub window: String,
    pub count: String,
}

/// What a **null** operand of an [`OpKind::Erase`] means.
///
/// A reference and its absence share one representation, so this is the only
/// place the difference survives. `Impossible` is the ordinary case and costs
/// nothing: the operand cannot be null, so the tag is `OBJECT` with no test.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Absent {
    /// The operand is never null here. No test, and the tag is `OBJECT`.
    Impossible,
    /// `T | null`: a null operand erases to `null`.
    Null,
    /// `T | undefined`: a null operand erases to `undefined`.
    Undefined,
}

/// One layout a value at an open slot can have, and *that layout's* index for
/// the member being read.
///
/// A pair rather than two parallel vectors, so an arm and its index cannot be
/// separated by a later edit -- which is the failure this project has paid for
/// under the name "two places that must agree".
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct FieldArm {
    pub ty: TypeId,
    pub field: u32,
}

impl Layout {
    /// Realm singletons have no writable storage, including their immortal header.
    #[must_use]
    pub fn is_intrinsic(&self, program: &Program) -> bool {
        self.types.iter().any(|ty| {
            program
                .member_origins
                .values
                .get(ty)
                .is_some_and(|source| source.kind == StaticValueKind::Intrinsic)
        })
    }

    /// Width of an identity-indexed native row before native preparation.
    #[must_use]
    pub fn raw_method_span(&self) -> usize {
        self.methods
            .last_key_value()
            .map_or(0, |(&slot, _)| slot as usize + 1)
    }

    /// The fixed string field used to describe an uncaught object, if present.
    /// Every backend publishes this projection with the object's actual layout.
    #[must_use]
    pub fn message_field(&self) -> Option<u32> {
        // Only source objects and provided error instances have properties.
        // The other synthetic layouts store captures, cells, frames or boxes:
        // their field names describe storage, not properties on the value.
        if self.types.is_empty()
            || !self
                .types
                .iter()
                .all(|ty| ty.0 < SYNTHETIC_TYPE_FLOOR || is_provided_error_type(*ty))
        {
            return None;
        }
        self.fields
            .iter()
            .position(|field| {
                field.name.is_name("message")
                    && matches!(field.ty, HirType::Managed(ManagedType::String))
            })
            .and_then(|at| u32::try_from(at).ok())
    }

    /// The function a closure's layout calls: its one method, in the closure
    /// slot. That slot is numbered after every slot an override claims, so it
    /// is the first only in a program with no overriding -- reading the first
    /// refused every callback bridge in a program with one `override`.
    #[must_use]
    pub fn closure_call(&self) -> Option<&str> {
        self.methods.values().next().map(String::as_str)
    }

    /// Whether two layouts are the same shape.
    ///
    /// Field names and representations, in order. Not `readonly`: a value is
    /// laid out the same whether or not anyone may write to it, and refusing to
    /// share a layout over that would split `Point` from `Readonly<Point>`.
    /// But the scalar kind each field was written as, yes: a read through a
    /// field written `Uint8` is a fact only its own stores proved
    /// (docs/records/notebooks/scalar-numbers.md, Q1), so `{ x: number }` is another shape.
    ///
    /// The dispatch table counts too. Two classes that extend the same base and
    /// add no fields have identical field lists and different `area` methods —
    /// merging them on fields alone would give one of them the other's
    /// behaviour. The same is true, and much more often, of closures: their
    /// fields are what they captured, and two closures capturing one number
    /// each are the same shape and different code.
    #[must_use]
    pub fn same_shape(
        &self,
        fields: &[Field],
        methods: &DispatchMethods,
        base: Option<TypeId>,
    ) -> bool {
        // The base is a parameter rather than a comparison the callers make,
        // so that neither of them can forget it. There are two, they must
        // agree, and "two places that must agree" has cost this project a week.
        self.base == base
            && self.fields.len() == fields.len()
            && self.fields.iter().zip(fields).all(|(mine, theirs)| {
                mine.name == theirs.name && mine.ty == theirs.ty && mine.written == theirs.written
            })
            && &self.methods == methods
    }

    /// Which fields hold references, by name, in layout order.
    ///
    /// The descriptor's reference map, which the runtime walks to release an
    /// object's fields and to trace a cycle. The backend turns each name into a
    /// byte offset with `offsetof`, because the runtime cannot: it does not know
    /// the field types, so a field *index* tells it nothing about where the
    /// field is.
    ///
    /// A list rather than the bitmap this used to be. A bitmap over indices
    /// needed the backend to reconstruct the same order to interpret it, and it
    /// stopped working at thirty-two fields -- a limit that had to be refused,
    /// for a program that is perfectly ordinary.
    ///
    /// It is recorded even under `NoGC`, where nothing reads it, because it is a
    /// fact about the *layout* and the layout is decided here rather than by
    /// whatever collects later.
    #[must_use]
    pub fn reference_fields(&self) -> Vec<&PropertyKey> {
        self.fields
            .iter()
            .filter(|field| field.ty.may_hold_a_reference())
            .map(|field| &field.name)
            .collect()
    }

    /// The fields an object of this layout owes something when it dies:
    /// the references above, and the counted foreign handles beside them
    /// ([`HirType::is_counted`]).
    ///
    /// The question the release walk, the inliner and a frame object's
    /// zeroing all ask. It is not the collector's question, which is
    /// [`Self::reference_fields`]: a foreign object is released, never traced.
    #[must_use]
    pub fn counted_fields(&self) -> Vec<&PropertyKey> {
        self.fields
            .iter()
            .filter(|field| field.ty.is_counted())
            .map(|field| &field.name)
            .collect()
    }

    /// The fields holding a *pointer*, which is the narrower question.
    ///
    /// A descriptor's two tables are built from the two: `offsets` from this
    /// one, whose slots it reads as `NtsHeader *`, and `erased_offsets` from
    /// the erased fields, whose slots it reads as `NtsValue`. See
    /// [`HirType::holds_a_pointer`] for what a slot in both did.
    #[must_use]
    pub fn pointer_fields(&self) -> Vec<usize> {
        // Indices rather than names, because a name does not identify a slot:
        // a layout can hold two fields called `#count`, one the base's and one
        // the derived's. See `Field::declared_by`.
        self.fields
            .iter()
            .enumerate()
            .filter(|(_, field)| field.ty.holds_a_pointer())
            .map(|(at, _)| at)
            .collect()
    }

    /// The index of a field by name.
    #[must_use]
    pub fn index_of(&self, name: &str) -> Option<u32> {
        self.index_of_key(&PropertyKey::Name(name.to_owned()))
    }

    #[must_use]
    pub fn index_of_key(&self, key: &PropertyKey) -> Option<u32> {
        // **The last match for a `#` name, the first for anything else.**
        //
        // A shadowed private name is two fields with one name -- `class Base
        // { #count }` and `class Derived extends Base { #count }` are two fields
        // in JavaScript -- and both are in the derived layout, base-first. An
        // access by name is always written *inside* a class body, and a `#`
        // member is only reachable there, so the one meant is the one the
        // innermost class declares: the last, because base-first puts ancestors
        // ahead of it.
        //
        // A layout with no shadowing has one match either way, which is every
        // class in `runtime/node` except `http.Server`.
        //
        // Where the *base's* field is the one wanted -- a base's initializer
        // running at a derived allocation -- the caller has the declaring class
        // and asks with [`Self::index_of_declared`] instead. Nothing else needs
        // to, because nothing else can see a `#` member of a class it is not in.
        let found = if matches!(key, PropertyKey::Private(_)) {
            self.fields.iter().rposition(|field| &field.name == key)
        } else {
            self.fields.iter().position(|field| &field.name == key)
        };
        found.and_then(|at| u32::try_from(at).ok())
    }

    /// The field of this name that a named class declares.
    ///
    /// The precise form of [`Self::index_of`], for the one caller that knows
    /// which class it means: a field initializer runs where the object is
    /// *allocated*, so a base's `#count = 0` executes against a derived layout
    /// and has to reach the base's slot rather than whatever `#count` names
    /// there. Without it both initializers wrote one offset and the other stayed
    /// zero.
    #[must_use]
    pub fn index_of_declared(&self, key: &PropertyKey, class: TypeId) -> Option<u32> {
        self.fields
            .iter()
            .position(|field| &field.name == key && field.declared_by == Some(class))
            .and_then(|at| u32::try_from(at).ok())
    }
}

/// The first type id this compiler gives to a class the checker never saw.
///
/// A closure's class is one: the checker has a type for the arrow's
/// *signature*, but the thing that carries what it captured is this compiler's
/// own construction. Those are numbered down from the top of the id space, so a
/// program would have to declare a million types before one collided -- and a
/// dump can tell the two apart, which matters because `obj#4294967295` reads
/// like a bug where `closure#0` reads like what it is.
pub const SYNTHETIC_TYPE_FLOOR: u32 = u32::MAX - (1 << 20);

/// The synthetic space, in named parts.
///
/// Three kinds of type have no id from the checker and need one of their own: a
/// cell's class, a suspended frame's, and a closure's. They used to be told
/// apart by "closures count down from the top, frames count up from halfway",
/// which holds only while there are fewer than 2^19 of each — and, worse, gives
/// no way to *ask* what kind an id is.
///
/// `typeof` has to ask. A closure answers `"function"` where every other object
/// answers `"object"`, and the three places that decide a tag see a `TypeId`
/// and no program to look it up in. So the space is partitioned rather than
/// merely arranged.
pub const SYNTHETIC_CELLS: u32 = SYNTHETIC_TYPE_FLOOR;

/// Managed environments for members whose receiver carries their captures.
pub const SYNTHETIC_MEMBER_ENVIRONMENTS: u32 = SYNTHETIC_CELLS + (1 << 16);

/// Whether this layout carries a member body's lexical captures.
#[must_use]
pub fn is_member_environment(ty: TypeId) -> bool {
    (SYNTHETIC_MEMBER_ENVIRONMENTS..SYNTHETIC_OBJC_STATES).contains(&ty.0)
}

/// The box a promise holds a counted `GObject` in, from the *top* of the
/// cells' band: a cell in every respect the partition exists for -- one field,
/// the compiler's own, never named by a program, `typeof` `"object"` -- whose
/// field is a handle the box releases when it dies. Its own id rather than a
/// cell index because nothing numbers it: the settle that makes one and the
/// `await` that reads one are in different passes and share no counter.
/// The indexed ranges for cells, member environments and Objective-C state
/// end below the fixed ids.
///
/// Why a box at all: a promise's own slot for a C handle holds no reference,
/// and a counted one released after the settle would leave every reader a
/// freed object. Boxed, the payload is an ordinary reference, and the handle
/// is dropped by the box's descriptor like any counted field.
pub const HANDLE_BOX_GOBJECT: u32 = SYNTHETIC_TYPE_FLOOR + (1 << 18) - 1;

/// The same box for an Objective-C object, the family's next: a promise holds
/// an `NSObject` handle in one, released with `objc_release` when it dies.
pub const HANDLE_BOX_OBJC: u32 = HANDLE_BOX_GOBJECT - 1;

/// The same box for a COM object: a promise holds a Windows Runtime object
/// as its `IInspectable` in one -- every interface pointer is one, its table
/// beginning with `IUnknown`'s -- released through its table when it dies.
pub const HANDLE_BOX_COM: u32 = HANDLE_BOX_OBJC - 1;

/// The box a **`GLib` boxed record** the program holds lives in -- a
/// `GtkTextIter`, a `GdkRGBA`: the runtime's `NtsBoxed`, `{ boxed, free,
/// data }` after the header, laid out as a class here so that `boxed`, the C
/// struct, is read as its first field. One for every boxed type, since what
/// differs between them -- how the record is given back -- is the box's own
/// `free` and `data`, not its shape; the runtime makes every one
/// (`nts_boxed_new`) with its own descriptor, and the C backend asserts this
/// layout against `NtsBoxed`.
///
/// Not a particular number: the next id free below the COM box, as each box
/// above is the next below its sibling. A new fixed id goes below this one and
/// becomes [`FIXED_FROM_THE_TOP`].
pub const BOXED_RECORD: u32 = HANDLE_BOX_COM - 1;

/// The lowest of the ids fixed from the top of the cells' band, counting
/// down: the Objective-C states' band, growing up, must stay below it.
pub const FIXED_FROM_THE_TOP: u32 = ERASED_HOOK_SIGNATURE;

/// The layouts of runtime boxes, independent of the checker’s wrapper types.
pub const NUMBER_WRAPPER: u32 = BOXED_RECORD - 1;
pub const STRING_WRAPPER: u32 = NUMBER_WRAPPER - 1;
pub const BOOLEAN_WRAPPER: u32 = STRING_WRAPPER - 1;
/// The uniform callable face used by an erased primitive-hook field.
pub const ERASED_HOOK_SIGNATURE: u32 = BOOLEAN_WRAPPER - 1;

// The fixed ids are distinct, count down one at a time from the top of the
// band, and end at `FIXED_FROM_THE_TOP` -- a checked fact, so one inserted
// between two of them without moving the rest fails to compile.
const _: () = {
    let fixed = [
        HANDLE_BOX_GOBJECT,
        HANDLE_BOX_OBJC,
        HANDLE_BOX_COM,
        BOXED_RECORD,
        NUMBER_WRAPPER,
        STRING_WRAPPER,
        BOOLEAN_WRAPPER,
        ERASED_HOOK_SIGNATURE,
    ];
    let mut at = 1;
    while at < fixed.len() {
        assert!(fixed[at] + 1 == fixed[at - 1]);
        at += 1;
    }
    assert!(fixed[fixed.len() - 1] == FIXED_FROM_THE_TOP);
    assert!(SYNTHETIC_OBJC_STATES < FIXED_FROM_THE_TOP);
};

/// The upper half of the cells' band, below [`HANDLE_BOX_GOBJECT`], for the
/// object holding the **fields of a class the program writes over an
/// Objective-C class** (`class Controller extends NSObject { presses = 0 }`).
///
/// Such an instance is the runtime's object, a handle, and has no room for a
/// TypeScript field; the fields live in an object of this type, held in one
/// ivar (`nts_objc_state`). An id of its own rather than the class's, because
/// the class's id already answers "a handle", and one id with two
/// representations is two answers every pass would have to keep apart. Below
/// the closures' band: `typeof` a state object, were anything to ask, is
/// `"object"`.
pub const SYNTHETIC_OBJC_STATES: u32 = SYNTHETIC_CELLS + (1 << 17);

/// The state type of the `n`th Objective-C class with fields.
#[must_use]
pub fn objc_state_type(index: usize) -> TypeId {
    let id = SYNTHETIC_OBJC_STATES + u32::try_from(index).unwrap_or(0);
    debug_assert!(
        id < FIXED_FROM_THE_TOP,
        "more Objective-C classes with fields than the band holds"
    );
    TypeId(id)
}
pub const SYNTHETIC_FRAMES: u32 = SYNTHETIC_TYPE_FLOOR + (1 << 18);
pub const SYNTHETIC_CLOSURES: u32 = SYNTHETIC_TYPE_FLOOR + (1 << 19);

/// The upper half of the closures' space, for a **class used as a value**.
///
/// `opts.IncomingMessage ?? IncomingMessage` stores a class in a field so it
/// can be `new`ed later, which is node's documented way of letting a caller
/// substitute the message class -- and the same shape as `err.constructor ===
/// TypeError`, which `runtime/node` writes 88 times. What such a value has to
/// be is what [`CONSTRUCTOR_TOKENS`] says: one immortal object per class, the
/// same one wherever the name is written, `typeof` `"function"`, comparable.
///
/// So it is a closure token with a different source, and it belongs in the
/// closures' band for the reason that band exists: `is_closure_type` decides
/// the *tag*, and a class value answers `"function"` there correctly.
///
/// A sub-band rather than the same counter, because
/// [`has_a_closure_body`] must answer **no**. Nothing dispatches a `call` to a
/// class token -- it exists to have an address -- and a token in the lower half
/// would have every pass that emits a `call` looking for a body that was never
/// written. The provided error classes are told apart the same way, one band up.
///
/// Half of 2^19 is 262,144 classes, against a corpus whose largest module
/// declares under two hundred.
pub const SYNTHETIC_CLASS_TOKENS: u32 = SYNTHETIC_CLOSURES + (1 << 18);

/// The token for the `n`th class this program uses as a value.
#[must_use]
pub fn class_token(index: usize) -> TypeId {
    let id = SYNTHETIC_CLASS_TOKENS + u32::try_from(index).unwrap_or(0);
    debug_assert!(
        id < PROVIDED_ERRORS,
        "more classes used as values than the token band holds"
    );
    TypeId(id)
}

/// The upper half of the frames' space, for a **generator**'s frame.
///
/// Split from the lower half because the two are numbered by different things
/// and neither can see the other's counter: an `async` frame is the function's
/// index in `funcs`, chosen by [`suspend`] after refusals have removed
/// functions, and a generator's is the lowering's own count, chosen before.
/// Sharing one counter would have them collide for any program with both.
pub const SYNTHETIC_GENERATOR_FRAMES: u32 = SYNTHETIC_FRAMES + (1 << 17);

/// The frame type reserved for the `n`th generator the lowering meets.
#[must_use]
pub fn generator_frame(index: usize) -> TypeId {
    let id = SYNTHETIC_GENERATOR_FRAMES + u32::try_from(index).unwrap_or(0);
    debug_assert!(
        id < SYNTHETIC_GENERATOR_REQUESTS,
        "more generators than the synthetic id space holds"
    );
    TypeId(id)
}

/// The upper half of the generators' space, for a **request** waiting on an
/// async generator that is busy ([`suspend::queued_request_fields`]): one type
/// per abstract generator, since the promise in it is of that class's result.
pub const SYNTHETIC_GENERATOR_REQUESTS: u32 = SYNTHETIC_GENERATOR_FRAMES + (1 << 16);

/// The request type of the `n`th abstract generator.
#[must_use]
pub fn generator_request(index: usize) -> TypeId {
    let id = SYNTHETIC_GENERATOR_REQUESTS + u32::try_from(index).unwrap_or(0);
    debug_assert!(
        id < SYNTHETIC_GENERATOR_REQUESTS + (1 << 15),
        "more abstract generators than the synthetic id space holds"
    );
    TypeId(id)
}

/// The `IteratorResult` of the `n`th abstract generator, where the program
/// makes requests of it answer and never reads one: the upper half of the
/// requests' space.
#[must_use]
pub fn generator_result(index: usize) -> TypeId {
    TypeId(generator_request(index).0 + (1 << 15))
}

/// Whether a type id is a generator's frame, one [`generator_frame`] reserved.
#[must_use]
pub fn is_generator_frame(ty: TypeId) -> bool {
    (SYNTHETIC_GENERATOR_FRAMES..SYNTHETIC_GENERATOR_REQUESTS).contains(&ty.0)
}

/// Whether a type id names a closure's class.
///
/// The one question about a synthetic id that is asked outside the module that
/// invented it, which is why the partition above exists.
///
/// A **constructor token** answers yes, and means to. `typeof TypeError` is
/// `"function"` in JavaScript, and the tag a value carries is decided by this
/// question -- so a class used as a value is a closure's class here for the
/// same reason a named function used as a value is one.
///
/// **A provided error's *instance* answers no**, and answered yes until
/// 2026-10-02 only because its band ([`PROVIDED_ERRORS`]) sits above
/// `SYNTHETIC_CLOSURES`. An instance of `RangeError` is an object: `typeof` it
/// is `"object"`. Every backend picks an erased value's tag by asking this --
/// `tags::of_reference`, the C and LLVM erase -- so a provided error erased
/// before it was handed on carried `FUNCTION`; C answered `typeof` from the
/// runtime descriptor and hid it, and the JVM, which trusts the tag, answered
/// "function" for a dynamic `import()`'s rejection reason. `fields` and
/// `monomorphize` asked it too, and would have taken an error object for a
/// closure. The JVM lane found the band; one predicate, so every reader is fixed
/// by one line.
#[must_use]
pub const fn is_closure_type(ty: TypeId) -> bool {
    ty.0 >= SYNTHETIC_CLOSURES && !is_provided_error_type(ty)
}

/// Whether a type id names an *instance* of a class this compiler provides --
/// [`provided_error_type`], the object `"x".repeat(-1)` throws -- rather than
/// the class used as a value, which is a [`constructor_token`].
#[must_use]
pub const fn is_provided_error_type(ty: TypeId) -> bool {
    ty.0 >= PROVIDED_ERRORS && ty.0 < CONSTRUCTOR_TOKENS
}

/// Whether a type id names a closure that has a body of its own.
///
/// The narrow half of [`is_closure_type`], and the two are deliberately
/// different questions. That one asks what a value's *tag* should be, and a
/// class used as a value answers `"function"` there, correctly. This one asks
/// whether the class has a `call` to dispatch to -- which a real closure does
/// and a constructor token or a provided error class does not, because nothing
/// calls a class value: it exists to have an address.
///
/// By the band rather than by the name, because the name is a convention and
/// the band is the definition. `Ctor_` catches the constructor tokens and
/// `RangeError` is spelled exactly as a user class would be, so a name test
/// refused twelve examples for holding an error constructor.
#[must_use]
pub const fn has_a_closure_body(ty: TypeId) -> bool {
    ty.0 >= SYNTHETIC_CLOSURES && ty.0 < SYNTHETIC_CLASS_TOKENS
}

/// The band the constructor tokens live in.
///
/// A class used as a *value* -- `value === TypeError`, or a `constructor`
/// getter returning one -- needs an identity: one immortal object per class,
/// the same one everywhere the name is written, and `typeof` `"function"`.
/// That is exactly what a named function used as a value already is, so it is
/// the same machinery with a different source.
///
/// At the top of the id space rather than beside `SYNTHETIC_CLOSURES`, because
/// closures are numbered upward from there by a counter this cannot see: a
/// program with enough of them would reach any fixed offset. The band holds
/// sixteen and [`super::builtin::ERRORS`] is well inside it.
///
/// That sentence was false for as long as it stood. `closure_type` numbered
/// *downward* from `u32::MAX`, straight into these sixteen ids, so a program's
/// fifteenth closure was `Ctor_Error`. Both comments were internally consistent
/// and described different programs.
pub const CONSTRUCTOR_TOKENS: u32 = u32::MAX - 15;

/// The band the *provided error classes* live in, when the program never named
/// one.
///
/// This compiler provides the classes in [`super::builtin::ERRORS`], and it has
/// to be able to **construct** one for a check the language
/// specifies — `"x".repeat(-1)` throws a `RangeError` whether or not the
/// program has ever written the word. The checker only interns a type the
/// source mentions, so `provided_type_named("RangeError")` answers `None` for most
/// programs, and a class this compiler provides cannot depend on that.
///
/// Below [`CONSTRUCTOR_TOKENS`] and above everything a snapshot uses, for the
/// reason that band gives: the counters below cannot see this one.
///
/// The snapshot's own id is preferred where there is one, so a program that
/// *does* name `RangeError` gets one type and one layout — and where both
/// arrive, `collect_layouts` merges them, because two error layouts of the same
/// name are the same class and only two of *different* names are refused.
pub const PROVIDED_ERRORS: u32 = CONSTRUCTOR_TOKENS - 16;

/// The names of the classes in [`builtin::ERRORS`], for the backends.
///
/// **Re-exported rather than repeated.** The napi wrapper carried its own
/// `ROOTS: [&str; 5]` of the same five names, eight thousand lines away and
/// with its own arity in the type, so appending to the list here changed what
/// the compiler provided and not what the boundary recognised -- and the
/// mismatch would have shown up as an error class the wrapper treated as a
/// user-declared one, which is a different `name` and no `code`.
///
/// One fact, one derivation. The array's fixed size was half of why the copy
/// existed, so this is a slice.
pub const PROVIDED_ERROR_NAMES: &[&str] = builtin::ERRORS;

/// The symbol the `n`th provided class's identity carries.
///
/// A provided error class has no declaring symbol -- `TypeError` is an interface
/// and a variable in the library, not a class -- so its [`ClassIdentity`] is
/// keyed from a band above any index a snapshot's symbol table reaches. Only
/// compared and spelled, never used to index the snapshot.
#[must_use]
pub fn provided_error_symbol(index: usize) -> u32 {
    u32::MAX - 16 + u32::try_from(index).unwrap_or(0)
}

/// The synthetic type of the `n`th class this compiler provides.
#[must_use]
pub fn provided_error_type(index: usize) -> TypeId {
    let id = PROVIDED_ERRORS + u32::try_from(index).unwrap_or(0);
    debug_assert!(
        u32::try_from(index).unwrap_or(u32::MAX) < 16,
        "more provided classes than the band holds"
    );
    TypeId(id)
}

/// The token for the `n`th class this compiler provides.
#[must_use]
pub fn constructor_token(index: usize) -> TypeId {
    let id = CONSTRUCTOR_TOKENS + u32::try_from(index).unwrap_or(0);
    debug_assert!(
        u32::try_from(index).unwrap_or(u32::MAX) < 16,
        "more provided classes than the token band holds"
    );
    TypeId(id)
}

/// Whether a layout is a tuple's, from its generated name.
///
/// By prefix rather than by a field on [`Layout`], which is the convention
/// `is_signature_name` states and for its reason: `Layout` is what three
/// backends read, and a field that exists to tell two of its own names apart is
/// a field they would all have to ignore. The name is generated here -- see the
/// tuple arm of `layout_of` -- so it is a compiler-owned identity rather than
/// anything a program can spell.
///
/// The backends need it because a heterogeneous tuple is laid out as a struct
/// and the language calls it an Array, so its descriptor carries
/// `NTS_KIND_TUPLE` and `Array.isArray` answers `true` for it at run time.
#[must_use]
pub fn is_tuple_layout_name(name: &str) -> bool {
    name.strip_prefix("Tuple")
        .is_some_and(|rest| !rest.is_empty() && rest.chars().all(|c| c.is_ascii_digit()))
}

/// Whether a type id names a constructor token rather than a closure.
#[must_use]
pub const fn is_constructor_token(ty: TypeId) -> bool {
    ty.0 >= CONSTRUCTOR_TOKENS
}

/// A class the program writes over a foreign one -- `class Controller extends
/// NSObject` -- which the foreign runtime registers or composes (see
/// [`Program::foreign_classes`]). `family` says whose: each backend's emitter
/// for a family walks only that family's classes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ForeignClass {
    pub family: native::Family,
    /// The runtime's name for it: the TypeScript class name.
    pub name: String,
    /// The name a `GObject` class registers its `GType` under: its
    /// `static readonly GTypeName`, as GJS's `GTypeName`, or `Nts_{name}`, as
    /// GJS's default is `Gjs_{name}`. A template's `class` names it. `None`
    /// for every other family, whose runtime knows the class by `name`.
    pub type_name: Option<String>,
    /// The runtime's name for the class it extends.
    pub superclass: native::ForeignParent,
    pub methods: Vec<ForeignMethod>,
    /// The protocols it adopts (`implements NSWindowDelegate`), by the name
    /// the runtime knows each by, so `conformsToProtocol:` answers for them.
    /// For a `GObject` class, the interfaces it implements, each as its
    /// interface struct and `GType` function (`GListModelInterface
    /// g_list_model_get_type`): a method whose slot names that struct fills
    /// the interface's table, not the class's.
    pub protocols: Vec<String>,
    /// For a class that declares fields, the function making the object that
    /// holds them (`Controller#state`), which registration hands the runtime.
    pub state: Option<String>,
    /// For a class written over a composable Windows Runtime class, the
    /// factory composing one (`@ntsComposable`). `None` for Objective-C.
    pub composition: Option<native::Composable>,
    /// The signals a `GObject` class declares (`extends GtkButton<{ ... }>`,
    /// `WithSignals` in `c:types`), registered on its `GType` after it.
    /// Empty for every other family.
    pub signals: Vec<ForeignSignal>,
    /// The fields a `GObject` class declares as properties (`Property<T>`),
    /// installed on its `GType` in order, as ids 1..n. Empty for every other
    /// family.
    pub properties: Vec<ForeignProperty>,
    /// A `GtkWidget` class built from a template (`static readonly template`):
    /// its text, and the id of each child the class names with a `declare`d
    /// field, in order -- what `nts_gobject_child_{Class}_{i}` reads.
    pub template: Option<Template>,
}

/// A class's template and the children it names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Template {
    pub text: TemplateText,
    pub children: Vec<String>,
    /// The class's methods GTK may call as a template's signal handlers
    /// (`<signal handler="onClicked">`): each an entry point shaped as a
    /// virtual function's, the instance first, which GTK reaches with it last
    /// (its user data). The dispatch is `callback {handler}`. For XML the
    /// compiler reads, the methods it names; for text it cannot read, every
    /// method a handler could be, and GTK resolves the names, as in GJS.
    pub callbacks: Vec<ForeignMethod>,
}

/// A template's text, as GJS's `Template` takes it: the XML, or a
/// `resource:///` or `file://` URI the support file loads it from
/// (`nts_gtk.c`), which tells the three apart.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TemplateText {
    /// Written as a literal, the static field's type or its initialiser.
    Literal(String),
    /// Held by the class's `static template` and known only once the module
    /// has run its initialiser (`Template: workbench.template`): the compiled
    /// function answering it (`{Class}#template`), which `class_init` calls
    /// when GTK first sets the class up.
    Read(String),
}

impl Template {
    /// The C function reading the child at `index` a template names.
    #[must_use]
    pub fn child_thunk(class: &str, index: usize) -> String {
        format!("nts_gobject_child_{class}_{index}")
    }
}

/// One property a `GObject` class the program writes declares: its name, its
/// kind as a signal parameter's is spelled, and the compiled functions
/// `get_property` and `set_property` reach its field through --
/// `{Class}#get_{name}` answering the field, `{Class}#set_{name}` writing it,
/// which notifies as every write of the field does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ForeignProperty {
    pub name: String,
    pub kind: char,
    pub getter: String,
    pub setter: String,
}

impl ForeignProperty {
    /// The C function a write of the field calls after storing it:
    /// `g_object_notify_by_pspec` with the property's spec, which the backend
    /// defines beside the registration.
    #[must_use]
    pub fn notify_thunk(class: &str, index: usize) -> String {
        format!("nts_gobject_notify_{class}_{index}")
    }
}

/// One signal a `GObject` class the program writes declares: its name, and
/// each parameter's kind as the registration and the emit thunks spell it --
/// `d` a `double`, `b` a `gboolean`, `s` a UTF-8 string, `o` a `GObject`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ForeignSignal {
    pub name: String,
    pub kinds: String,
}

impl ForeignSignal {
    /// The C function `emit` calls for a signal with these parameter kinds:
    /// `nts_gobject_emit_{kinds}__{name}`, `-` read as `_` as `GLib` reads it.
    /// Keyed by name and kinds, not class, because the thunk finds the
    /// signal's id on the instance's own type.
    #[must_use]
    pub fn emit_thunk(name: &str, kinds: &str) -> String {
        format!("nts_gobject_emit_{kinds}__{}", name.replace('-', "_"))
    }
}

impl ForeignClass {
    /// The compiled functions this class's runtime calls, each with borrowed
    /// arguments, through an entry the backend emits: its methods, the maker
    /// of its fields' object, and a `GObject` property's accessors. None takes over what it is passed,
    /// whatever it stores (`own::Summaries`), since no caller of ours hands
    /// it a reference.
    pub fn entered(&self) -> impl Iterator<Item = &str> {
        self.methods
            .iter()
            .map(|method| method.function.as_str())
            .chain(self.state.as_deref())
            // A property's accessors, which `get_property` and `set_property`
            // call with borrowed arguments.
            .chain(
                self.properties
                    .iter()
                    .flat_map(|property| [property.getter.as_str(), property.setter.as_str()]),
            )
            // A template's handlers, which its signals call.
            .chain(self.template.iter().flat_map(|template| {
                template
                    .callbacks
                    .iter()
                    .map(|callback| callback.function.as_str())
            }))
            // The reader of a template known only at run time, which
            // `class_init` calls.
            .chain(
                self.template
                    .iter()
                    .filter_map(|template| match &template.text {
                        TemplateText::Read(reader) => Some(reader.as_str()),
                        TemplateText::Literal(_) => None,
                    }),
            )
    }
}

/// One method of a [`ForeignClass`]: how the runtime dispatches to it, the
/// compiled function that is its body, and the C signature the runtime calls
/// it with -- for Objective-C `self`, `_cmd`, then the arguments; for COM the
/// interface pointer, then the arguments.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ForeignMethod {
    pub dispatch: Dispatch,
    pub function: String,
    pub signature: std::sync::Arc<native::FnPointer>,
    /// For a `GObject` override, the binding module declaring the virtual
    /// function it fills: one the program holds a declaration from, whose
    /// headers the witness asks about the slot. `None` for an Objective-C or
    /// COM method, and a template's callback.
    pub declared_at: Option<nts_semantic_schema::NodeId>,
}

/// How a foreign runtime reaches a method of a class the program writes: an
/// Objective-C selector, or a slot of a COM interface's table.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Dispatch {
    Selector(String),
    Slot { iid: String, slot: u32 },
}

impl ForeignMethod {
    /// The Objective-C selector. A COM method has none and answers the empty
    /// string, which no Objective-C emitter sees: they walk
    /// `classes_in_order`, which is that family's classes alone.
    #[must_use]
    pub fn selector(&self) -> &str {
        match &self.dispatch {
            Dispatch::Selector(selector) => selector,
            Dispatch::Slot { .. } => "",
        }
    }
}

/// One type laid out two ways: the same field *names* in a different *order*.
///
/// Recorded by `collect_layouts` because that merge is the only place both
/// orders are visible at once -- it keeps the layout that arrived first and
/// takes only the other's type ids, so by the time anything else looks there is
/// one layout and no sign there were two.
///
/// **Always a defect, and a silent one.** Every field access was computed from
/// one of the two, so half of them index the wrong slot -- and the field *sets*
/// are identical, so the struct is the same size, the `_Static_assert`s on the
/// offsets all hold, and clang says nothing. It is caught only when a
/// neighbouring field happens to have a different type. Twice now it has
/// shipped: `fetch`'s `Request`, where `get method` returned `requestHeaders`,
/// and `runtime/node/url`, whose `inspectDefaultOptions` had `colors` true and
/// `maxArrayLength` false on every backend.
#[derive(Debug, Clone)]
pub struct DisputedLayout {
    pub name: String,
    /// The order the program kept, which is whichever arrived first.
    pub kept: Vec<String>,
    /// The order discarded by the merge, which some function indexed by.
    pub discarded: Vec<String>,
}

/// One written signature's typed face, for a backend that publishes it to a
/// foreign language. See [`Program::signature_faces`].
///
/// Each position is the type that position **represents as**, or `None` where it
/// has no representation and so cannot be given a typed face. The consumer
/// publishes the erased face for that position and names the reason, rather than
/// dropping the typed face entirely -- which is the failure this exists to stop.
///
/// `optional` and `rest` ride along because the signature record already carries
/// them and a consumer that had to re-derive "is this parameter a rest" would be a
/// second answer to a question the checker already answered.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SignatureFace {
    /// One per declared parameter, in declaration order, and **not** the uniform
    /// entry's width: this is the written list, which is the whole point.
    pub params: Vec<SignatureFacePart>,
    /// What the signature returns, or `None` where that has no representation.
    pub returns: Option<HirType>,
}

/// One parameter of a [`SignatureFace`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SignatureFacePart {
    /// What this parameter represents as, or `None` where it cannot be typed.
    pub ty: Option<HirType>,
    pub optional: bool,
    pub rest: bool,
}

/// How an object of a layout prints: JavaScript's `ToString` of an object,
/// which asks its prototype chain for `toString`. See [`Program::printed`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Printed {
    /// A function of this program, taking the object: the class's own
    /// `toString(): string`, or the compiler's for the `Error` family.
    By(String),
    /// `"[object Object]"`: an object whose prototype chain adds nothing.
    Object,
    /// A closure or a class token: a function's text, `function NAME() {
    /// [native code] }`, with the name [`Program::function_names`] gives it.
    Function,
    /// A bound function: `function () { [native code] }`, with no name. Node
    /// prints a bound function as a built-in it has no name for, although its
    /// `name` is `"bound f"`.
    BoundFunction,
    /// Nothing says how, so the runtime stops by name: a tuple, a frame, an
    /// object literal whose own `toString` this compiler cannot call through
    /// its type.
    Refused,
}

/// A descriptor's ordinary conversion methods. Each generated adapter takes
/// the receiver and returns the actual JavaScript result in an erased slot.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PrimitiveMethods {
    pub value_of: Option<String>,
    pub to_string: Option<String>,
}

impl PrimitiveMethods {
    pub fn entries(&self) -> impl Iterator<Item = &str> {
        self.value_of
            .as_deref()
            .into_iter()
            .chain(self.to_string.as_deref())
    }
}

/// Descriptor entries keyed by layout and, for shared layouts, semantic class.
pub type PrimitiveDescriptors = std::collections::BTreeMap<(String, Option<u32>), PrimitiveMethods>;

/// What a function of a layout is called. See [`Program::function_names`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FunctionName {
    /// A name the source fixes, `""` included.
    Is(String),
    /// A bound function whose target is known only at run time: `"bound "` and
    /// the name of the function it holds in field 0, where `lower_bind` stores
    /// it -- its first reference, which is how the runtime finds it.
    Bound,
}

/// A pkg-config package a binding module names (`@ntsPackage`), and that
/// module, as the program imports it (`c:HarfBuzz-0.0`).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct NativePackage {
    pub name: String,
    pub module: String,
}

/// The provenance of a named virtual-entry stop made by refusal guarding.
/// This is NOT identity/alias authority. Backends may represent its distinct
/// logical slots separately while preserving its original reason and contract.
#[derive(Debug, Clone)]
pub struct GuardedDispatch {
    pub original: String,
    pub contract: String,
    pub receiver: TypeId,
    pub slots: std::collections::BTreeSet<u32>,
}

#[derive(Debug, Clone)]
pub struct SuppliedCall {
    /// The positional slot with the same exception contract.
    pub original_slot: u32,
    /// Whether the arguments include a spread or a packed positional array.
    pub spread: bool,
    /// The inline positions preceding an array and its erased position reader.
    pub array_reader: Option<(usize, String)>,
}

/// A lowered program.
#[derive(Debug, Clone, Default)]
pub struct Program {
    /// The longest string the program may build ([`string_limit::StringLimit`]),
    /// read by every pass and backend that tests for or builds within it.
    pub string_limit: string_limit::StringLimit,
    /// Source identities published by the semantic member/site producers.
    pub member_origins: MemberOrigins,
    /// The reference fields the program can read before it writes them, by the
    /// class that declares each: null until then, and tested where read.
    pub unset_references: rustc_hash::FxHashSet<(TypeId, PropertyKey)>,
    pub funcs: Vec<Func>,
    /// Methods kept for a virtual call's ABI whose implementations cannot run.
    /// Reachability retains their signatures in `funcs` and removes their CFGs.
    pub signature_only: rustc_hash::FxHashSet<String>,
    pub interface_access: interface_access::Plan,
    /// Native table columns for the logical selectors that native code reads.
    /// Planned after preparation; logical tables and the JVM keep their IDs.
    /// Absent on raw lowering and hand-built HIR, which use identity columns.
    pub native_dispatch: Option<native_dispatch::NativeDispatch>,
    /// Inline unit storage proved on the last native HIR revision.
    pub inline_strings: string_storage::Proofs,
    /// Which unit and length reads of a string share one load of its header,
    /// and where; planned last, for the native backends.
    pub string_views: string_units::Views,
    /// Which element accesses in a loop index one load of their array's
    /// storage, and where; planned last, for the native backends.
    pub array_views: array_storage::Views,
    /// Where a closure's written `call` sits in every dispatch table, and where
    /// its uniform entry sits.
    ///
    /// **On `Program` because two passes need them and neither is lowering.**
    /// `fields::devirtualize` turns an erased dispatch into a direct call, and to
    /// do that it has to know which of the two entries the call used and which
    /// one it should name instead. Deriving that from the *names* --
    /// `Closure3#call` beside `Closure3#erased_call` -- would be a second
    /// derivation of a fact the hierarchy already decided, and this file has
    /// three comments about what that costs.
    pub closure_slot: Option<u32>,
    /// See [`Program::closure_slot`]. The entry whose parameters and result are
    /// all erased, which a call site takes when it knows the *signature* and not
    /// the class. Its parameters are laid out by [`UNIFORM_THIS`] and
    /// [`UNIFORM_ARGUMENTS`].
    pub erased_call_slot: Option<u32>,
    /// Uniform dispatch alternatives that carry the supplied argument count
    /// in their positional arity, with separate typed operands for spreads.
    pub supplied_call_slots: std::collections::BTreeMap<u32, SuppliedCall>,
    /// The closure classes whose uniform entry observes how many arguments
    /// were supplied: an array-rest body, or a bound wrapper that can forward
    /// to one. A call through [`Program::supplied_call_slots`] to one of these
    /// keeps its supplied entry even once its receiver is known.
    pub supplied_count_observers: std::collections::BTreeSet<TypeId>,
    /// A closure's written `#call` that wraps a body taking the call's `this`,
    /// to that body. A `function` expression that reads its own `this` is
    /// lowered as a body taking it after the closure, as [`UNIFORM_THIS`] lays
    /// out, and its `#call` passes `undefined` for the callers that have none.
    /// So a pass that makes a uniform call direct ([`call_directly`]) names the
    /// body, with the call's `this`, and not the wrapper, which would drop it.
    pub receiving: std::collections::BTreeMap<String, String>,
    /// ABI projections that call the named target with their input prefix and
    /// return its answer unchanged. Widening an object pointer and dropping
    /// trailing arguments are identities; erasing, unerasing, discarding a
    /// result, and manufacturing `undefined` are not.
    ///
    /// Recorded by the shared adapter builder, because allocation merging can
    /// inline the target into the adapter before a backend sees it. The JVM
    /// uses this fact to prove that a slot forwarder can also serve as a
    /// covariant bridge. Table entries are pinned through specialization.
    pub identity_projections: std::collections::BTreeMap<String, String>,
    /// Named stops produced by `refused::guard_slots`, keyed by generated body.
    /// Optional provenance only: stale or mismatched rows cannot license a JVM
    /// slot member, and their absence keeps its existing conflict refusal.
    pub guarded_dispatch: std::collections::BTreeMap<String, GuardedDispatch>,
    /// Each member slot whose semantic `Hierarchy` key has its raising bit set,
    /// with its producer-owned member identity and ordinary-slot relation.
    ///
    /// A quiet base fills both ordinary and raising slots with the same body;
    /// its body name therefore cannot identify the slot. Backends that name
    /// virtual members use this owned declaration fact for both publication
    /// and invocation. Values are produced from `MemberKey` before it is lost,
    /// never decoded from an implementation name. Slot indices remain stable
    /// through preparation; removing an entry does not renumber its slot.
    pub raising_members: std::collections::BTreeMap<u32, RaisingMember>,
    /// How an object of each layout prints, by layout name: what `String(o)`,
    /// `${o}` and an array's text read off its descriptor
    /// (`NtsDescriptor.to_string`). Decided once, after lowering, for every
    /// layout, so the backends write one answer rather than each deriving it.
    /// Read through [`Self::printing`], which asks [`Self::printed_classes`]
    /// first.
    pub printed: std::collections::BTreeMap<String, Printed>,
    /// How an instance of each class prints, by layout name and then class
    /// symbol, for the classes [`LayoutClasses::distinct`] separates.
    ///
    /// **Two classes of one field shape share a layout and do not share how
    /// they print.** `class Celsius { degrees }` and `class Fahrenheit {
    /// degrees }` with their own `toString` are one layout, and a layout's
    /// entry is the agreement of all its types -- so the pair disagreed, the
    /// layout was refused, and `String(new Celsius(1))` stopped at run time on
    /// every backend. Every backend already gives each such class an identity
    /// of its own (a descriptor, a subclass); this is what that identity prints
    /// by. Keyed by layout as well, because a generic class is one symbol over
    /// several layouts, each with its own `toString`.
    pub printed_classes:
        std::collections::BTreeMap<String, std::collections::BTreeMap<u32, Printed>>,
    /// Concrete Error types whose constructor can install an own message
    /// that hides a prototype getter. The JVM gives only these types storage
    /// for the presence bit when their superclass supplies no presence word.
    pub error_message_owners: std::collections::BTreeSet<TypeId>,
    pub primitive_descriptors: PrimitiveDescriptors,
    /// The signature layouts, by name, whose calls take the typed entry
    /// (`closure_slot`): every layout extending one is a closure class whose
    /// `#call` takes exactly the signature's parameter representations and
    /// returns its result or a subclass of it, and nothing reaches one without
    /// a record. A backend stores a value of one at the signature's own type,
    /// with that entry; every other signature's values keep the uniform
    /// entries alone. Decided once after lowering (`lower::typed_signatures`),
    /// so the four backends cannot disagree about which calls are typed.
    pub typed_signatures: std::collections::BTreeSet<String>,
    /// What a function value of each layout is called, by layout name. The
    /// runtime reads it off the descriptor (`NtsDescriptor.function_name`; on
    /// the JVM, `NtsNamed.nts$name`) for a `.name` the type does not settle and
    /// for a function's text.
    ///
    /// **A layout and not a value**, because a closure class is one per
    /// declaration and JavaScript names a function by where it is written:
    /// the declaration's own name, or the binding, property, field or
    /// parameter an anonymous one is the initializer of. So it is data, a
    /// string beside the descriptor, and not a function. A layout with no
    /// entry -- a method whose key is computed at run time -- stops by name
    /// when asked.
    pub function_names: std::collections::BTreeMap<String, FunctionName>,
    /// Functions [`cold_regions`] made from another's throw-only blocks: each
    /// one's name, then the name of the function its blocks came from.
    ///
    /// A backend renders these `cold` and never inlined, which is what keeps
    /// them out of the hot code's machine function. Nothing a program can
    /// observe names one: see [`cold_regions`] for why.
    pub outlined: std::collections::BTreeMap<String, String>,
    /// See [`Program::erased_call_slot`]. The entry that **records an uncaught
    /// `throw` and returns** rather than ending the program, which a call inside a
    /// `try` takes when it knows the signature and not the class.
    ///
    /// Two indices rather than one raising entry, because the ordinary path must
    /// stay free: a single raising entry would put a `nts_raising` load and a branch
    /// after every closure call in the program, and the arity work behind
    /// `erased_call_slot` exists to keep that path at one `double`.
    ///
    /// **A backend must read this rather than derive it**, and it is the index that
    /// makes that concrete: it is assigned *after* `erased_call_slot` and so moves
    /// whatever follows — today the generator's resumption slot. A JVM root that
    /// declared only the first uniform entry would fail to link a call naming this
    /// one, and a callable class that did not fill it would be an
    /// `AbstractMethodError`.
    pub raising_call_slot: Option<u32>,
    /// Each record type's single declared parent, where it has exactly one.
    ///
    /// **A declared relation the representation does not carry, kept as a fact of
    /// its own.** `interface DetailJSON extends EntryJSON` is assignability: a
    /// bridge returning a `DetailJSON` where an `EntryJSON` is declared is correct,
    /// and the JVM's `narrows_return` has to walk an ancestry to agree. A record
    /// layout has no `Layout.base` to walk, and giving it one is the wrong fix --
    /// `same_shape` requires equal bases, so a `{...}` literal typed at
    /// `DetailJSON` would stop sharing `DetailJSON`'s layout and every such return
    /// would become a struct conversion. That is **representation identity being
    /// made to carry assignability**, and this tree has shipped a wrong answer from
    /// the mirror image of it: `canonicalize_objects` records rewriting an object
    /// type to its *layout's* representative erasing what told two same-shaped
    /// classes apart, so `new B() instanceof A` answered `true`.
    ///
    /// So it is a separate map, and the separation is the whole design: **nothing
    /// that decides a representation may read it.** Not `same_shape`, not
    /// `collect_layouts`' merge, not `canonicalize_objects`. A field that is by
    /// construction invisible to representation questions cannot regress one.
    ///
    /// Keyed by **type id, not layout**, because one layout holds several ids and
    /// this is a fact about a declaration. Empty where a type declares two or more
    /// parents: which of them a consumer would pick is exactly the guess
    /// `relate_closures_to_signatures` refuses to make for closures, and for the
    /// same reason. Classes are absent too -- they keep `Layout.base`, which is
    /// their representation and says this already.
    ///
    /// Read from `snapshot.base_types`, which `collect_interfaces` already
    /// consults for the same edge, so this is one source read twice rather than
    /// two derivations.
    pub record_parents: std::collections::BTreeMap<TypeId, TypeId>,
    /// The **typed** face of each written signature, for a backend that publishes
    /// one to a foreign language.
    ///
    /// # Why it has to be published rather than derived
    ///
    /// The JVM gives a signature class a Java-callable face: `implements
    /// NtsNumberCallback`, a concrete `call(double)`, a `Fn…$Lambda` so a Java
    /// lambda can be passed, and friendly overloads beside the erased entry. That
    /// surface was keyed on the signature layout's *typed* `call` slot, which
    /// `declare_unfilled_signatures` and `signature_shell` used to declare --
    /// and A6 (`519195e49`) deleted both, correctly, because after the uniform
    /// entry no call spells a written signature any more.
    ///
    /// **So a fact one lane depended on was removed by another, and nothing went
    /// red**: `Fn3__41` silently stopped implementing its interface, lost
    /// `call(double)` and its `$Lambda`, and the friendly overload disappeared,
    /// leaving a published Java API that Java cannot call. Six weeks passed before
    /// a full gate ran `interop`. A backend receives only a `Program` and never
    /// the snapshot, so it could not ask the checker itself.
    ///
    /// # What `None` means, and why it is not an absent key
    ///
    /// The two say different things and collapsing them is how the surface
    /// vanished the first time:
    ///
    ///   no entry          not a written signature. An inferred function type --
    ///                     an arrow's own -- is a closure's layout, whose slot
    ///                     `closure_layout` filled; there is no Java face to give.
    ///   entry, `None` at  a written signature whose face cannot be *typed* at
    ///     a position      that position. The consumer publishes the erased face
    ///                     and says so by name, exactly as `refuses_to_cross`
    ///                     makes the entry exist and abort rather than be absent.
    ///
    /// # The separation, which is `record_parents`' and for its reason
    ///
    /// **Nothing that decides a representation may read this.** Not `same_shape`,
    /// not `collect_layouts`' merge, not `canonicalize_objects`. It is keyed by
    /// the layout's own type id (`layout.types.first()`), because a written
    /// signature and the type inferred for an arrow are two ids over one
    /// signature and only the layout's is one a backend can resolve a class from
    /// -- the reasoning `relate_closures_to_signatures` gives for its `base`.
    ///
    /// Filled by `declare_erased_entries` under the same predicate that declares
    /// the entry, so the declaration and the face cannot disagree about what a
    /// signature is.
    pub signature_faces: std::collections::BTreeMap<TypeId, SignatureFace>,
    /// Types this lowering laid out two different ways. See [`DisputedLayout`]:
    /// a compiler-internal inconsistency rather than anything the source did,
    /// reported by [`verify`] because that is where this codebase says so.
    pub disputed_layouts: Vec<DisputedLayout>,
    /// The C headers this program's native bindings claim to describe, and the
    /// feature-test macros to read them under. Sorted and deduplicated.
    ///
    /// **On `Program` because the witness is generated from `&Program`.** The
    /// asserts are derived from the native types and prototypes reached by
    /// lowering; the headers say what to compare them *against*, and without
    /// them the generated file is a fragment whose meaning depends on whoever
    /// writes the enclosing translation unit. That reader chose the answer.
    pub native_headers: Vec<String>,
    /// See [`Program::native_headers`]. Emitted before every include, which is
    /// the only order in which a feature-test macro does anything.
    pub native_defines: Vec<String>,
    /// Whether the program sends an Objective-C message, so it links the
    /// Objective-C runtime (`-lobjc`). Sorted frameworks in
    /// `native_frameworks`, collected from every native function the program
    /// calls, as headers are.
    pub objc: bool,
    pub native_frameworks: Vec<String>,
    /// The C libraries the called functions' `@ntsLibrary` names, one `-l`
    /// each at the link.
    ///
    /// **Alphabetical, for reproducibility, and that order is not a
    /// dependency order.** It is safe for what this tag serves: a Windows
    /// import library (`gdi32`, `comctl32`) resolves no archive chain, and a
    /// shared library does not care. A GNU ld link of static archives where
    /// one needs another resolves left to right and would care; a library
    /// that needs that belongs in a pkg-config claim, which emits its own
    /// order. A Linux "undefined reference" between two `@ntsLibrary` names
    /// starts here.
    pub native_libraries: Vec<String>,
    /// The pkg-config packages (`@ntsPackage`) of the modules the program
    /// holds a declaration from, each with the module naming it -- which a
    /// build that cannot find one names. Sorted, and once per module.
    pub native_packages: Vec<NativePackage>,
    /// Bound foreign members, keyed by the **foreign key** -- `owner.member:descriptor`.
    ///
    /// **On `Program` for the same reason `classes` is.** A backend turning
    /// `Callee::External` into an instruction needs the invoke kind, and
    /// `emit(&Program)` is its whole input -- threading the rows only as far as
    /// `lower` would reach the half that builds the key and not the half that
    /// spends it, and would force `emit`'s signature to change in two crates
    /// that have no stake in this.
    ///
    /// **Keyed differently from `Options::foreign`, and deliberately.** The two
    /// consumers look things up by different things: `lower` has a resolved
    /// declaration and needs its key, so it wants `(source, span end)`; a
    /// backend has `Callee::External(key)` and nothing else, so it wants the
    /// key. One loaded set, each side indexed the way it actually asks.
    ///
    /// The first version kept one map and made the backend scan it. That is
    /// O(rows) per call site, and the rows are not few: 78,948 for a bound
    /// Android SDK, which is ~10^8 string comparisons across a few thousand
    /// foreign calls -- invisible on a nine-class fixture and unusable on a
    /// real jar.
    pub foreign: rustc_hash::FxHashMap<String, runtime::ForeignCall>,
    /// Layouts for every object type the program uses.
    pub layouts: Vec<Layout>,
    /// The classes extending a typed array that the program makes or tests,
    /// each a descriptor of its own over the view's storage ([`ViewClass`]).
    pub view_classes: ViewClasses,
    /// The class each constructor copy keyed on a target constructs: a
    /// constructor whose base makes the instance is copied per class that
    /// inherits it, since the instance it makes is that class's
    /// (`lower::target_constructor_copies`). The constant `new.target` reads
    /// in that copy.
    pub constructed_as: std::collections::BTreeMap<String, TypeId>,
    /// The Objective-C classes the program writes over a binding's -- `class
    /// Controller extends NSObject` -- which it registers when it loads, as
    /// Swift registers its own. Each method's implementation is an entry point
    /// the backend builds over the compiled function, taking `self` and
    /// `_cmd` as the runtime passes them.
    pub foreign_classes: Vec<ForeignClass>,
    /// The distinct classes the program declares, and the types of each.
    ///
    /// **A layout is a shape and a class is an identity, and one field cannot
    /// be both.** Two classes with identical fields share a layout, which is
    /// required -- TypeScript is structurally typed, so `readA(new B())` has to
    /// pass and `readonly.rs` asserts the sharing on purpose. But they then
    /// shared a *descriptor*, `instance_of` compares descriptors, and
    /// `new B() instanceof A` answered `true` with nothing refused.
    ///
    /// So the shape stays in [`Layout`] and the identity lives here. A backend
    /// that needs "is this value an `A`" asks this; one that needs "how is it
    /// laid out" asks the layout; and the two can disagree about how many there
    /// are without either being wrong.
    ///
    /// Keyed by the declaring **symbol**, because that is the only thing that
    /// separates two classes whose every other property is their shape. Two
    /// type ids for one class share a symbol and are one entry -- that case is
    /// what [`Layout::types`] being a list is for, and it is not this.
    ///
    /// Empty for a program with no classes. An entry whose layout holds only
    /// it and has its declared name needs no separate descriptor.
    pub classes: Vec<ClassIdentity>,
    /// Object types allocated in a class's layout without being the class: an
    /// object literal typed by a field-only class, or by an interface whose
    /// shape a class shares. Not instances of it, so where one is allocated the
    /// class needs an identity of its own (see [`LayoutClasses::distinct`]).
    pub plain_records: std::collections::BTreeSet<TypeId>,
    /// Semantic interface declarations over the layouts' shared storage.
    /// Neither layout merging nor backend field naming decides this identity.
    /// One declaration covers all of its used instantiations; their schema
    /// IDs survive canonicalization so later access plans retain each contract.
    pub interface_identities: Vec<InterfaceIdentity>,
    /// Anonymous object contracts asserted over erased values. They are faces
    /// even without a declared interface identity, and keep that identity when
    /// their physical storage merges. Backends consume [`Self::structural_faces`].
    pub cast_faces: std::collections::BTreeSet<TypeId>,
    /// Variables declared at module scope, indexed by [`OpKind::GlobalGet`].
    pub globals: Vec<Global>,
    /// The memory discipline this program was lowered under.
    ///
    /// A backend receives a `Program` and not the [`Options`] that produced it,
    /// so a decision made here was previously invisible downstream -- and one
    /// backend has to act on it. The JVM lane refuses a function containing
    /// [`OpKind::Retain`] or [`OpKind::Release`], because a build that silently
    /// dropped them would have its lifetimes come from somewhere unexplained.
    /// That is the right guard against a *misconfiguration*, and it was firing
    /// on every `async` function: [`suspend`] emits one retain regardless of
    /// provider, since a suspension frame outliving its function is a lifetime
    /// question the provider does not answer. Without this field the backend
    /// could not tell the two cases apart.
    pub provider: Memory,
    /// Fixed-layout closed cycles licensed by the completed RC insertion.
    pub closed_pairs: closed_pairs::Plan,
    /// The backend being prepared for; absent on raw lowering.
    pub backend: Option<backend::Backend>,
    /// The element types whose arrays may hold a hole, as preparation decided
    /// them ([`holes`]); empty on raw lowering and on the JVM.
    pub holey_elements: rustc_hash::FxHashSet<HirType>,
    /// The product's uncaught-exit contract; absent on raw lowering.
    /// A backend and open roots do not imply a surviving host landing.
    pub entry_unwind: Option<EntryUnwind>,
    /// Whether lowering found that this program's calls can close a cycle,
    /// and so laid out the `RangeError` a native stack check throws
    /// (`stack_checks::can_overflow`). Preparation holds every cycle it finds
    /// to it. Absent on hand-built HIR, which no lowering decided.
    pub can_overflow: Option<bool>,
    /// The C ABIs the program is built for ([`Options::targets`]): a store
    /// into a written scalar kind must fit on every one, and a read of one is
    /// what C may hand in on any. Every row until `prepare` names the build's.
    pub targets: native::Targets,
    /// Where preparation started its walk over the call graph
    /// ([`PreparationOptions::roots`]), kept so a later analysis can ask
    /// [`reachable::outside_callers`] rather than read `Func::exported` as if
    /// it meant the same. `None` until `prepare` sets it.
    pub roots: Option<reachable::OwnedRoots>,
    /// [`Options::callbacks_checkpoint`], for the passes that read it.
    pub callbacks_checkpoint: bool,
    /// The program's public surface: `(emitted name, name it is published as)`.
    ///
    /// The exports of the *entry* modules -- those nothing in this program
    /// imports -- resolved through re-export aliases to the declaration that
    /// actually lowered, and paired with the name the entry publishes it under.
    ///
    /// Recorded rather than derived because a backend is handed the program
    /// alone, and `evaluation_order` already computes the entry rule and throws
    /// it away. Its comment says why keeping it is the point: "the frontend
    /// does not know the product -- a library's surface is its exports and an
    /// executable's is its entry, and that choice is made after lowering."
    ///
    /// [`Func::exported`] cannot answer this. It means "the declaration carries
    /// `export`", set from a modifier that does not know which file it is in,
    /// so an addon built from it publishes every `export` in the whole linked
    /// program -- `os.node` exported `normalizeEncodingName`, `byteLengthIn`
    /// and `revokeObjectURL`, three private helpers inside `node:buffer`, and a
    /// `string_decoder` addon exported a Blob URL revoker. The flag is not
    /// wrong and is not changed: a helper reached by an import is genuinely a
    /// reachability root. It is just answering a different question.
    ///
    /// Both halves of the pair are needed and neither can be derived from the
    /// other. Two modules may declare one name -- `path`'s `posix.ts` and
    /// `win32.ts` both have `basename` -- so the emitted name is qualified as
    /// `basename@posix`, and publishing under a name stripped back at the `@`
    /// would publish both under `basename` and let the second silently win.
    /// And a re-export may rename, so the published name is the entry's, not
    /// the declaration's.
    pub public_api: Vec<(String, String)>,
    pub generators: Vec<GeneratorResumption>,
    /// Which protocol each abstract generator speaks, by every id its layout
    /// answers for ([`GeneratorFrame::declared`]).
    ///
    /// A frame carries its own kind ([`GeneratorFrame::kind`]). This is for the
    /// abstract generator every frame of one element extends, which may have no
    /// frame at all: [`suspend`] asks it which layouts are abstract generators,
    /// and how to spell the kind of one no frame extends, where it once read
    /// the layout's name.
    pub abstract_generators: std::collections::BTreeMap<TypeId, GeneratorKind>,
    /// Exported object literals whose properties are functions, as
    /// `(exported name, [(property, emitted function)])`.
    ///
    /// `export const ucs2 = { decode: codec.ucs2decode, encode: codec.ucs2encode }`
    /// is a namespace, and node's own `punycode` publishes one. It is not a
    /// value this compiler can hand across the Node-API boundary as an object,
    /// because there is no general object marshalling -- but it does not need
    /// to be: the properties are functions, and a function is exactly what the
    /// addon already knows how to publish. So the shape is built on the
    /// JavaScript side out of wrappers, which is what node's own addons do.
    ///
    /// The property name and the function name differ by design here --
    /// `decode: codec.ucs2decode` -- so both are carried, for the reason
    /// `public_api` carries both: taking one from the other published a
    /// function under whichever name happened to coincide.
    pub public_namespaces: Vec<(String, Vec<(String, String)>)>,
    /// Modules whose exports were never considered, as
    /// `(module, the importer that excluded it, how many it declares)`.
    ///
    /// Empty whenever the project named its root files, because then there is
    /// nothing to infer and nothing to get wrong. It fills only under the
    /// fallback rule in [`lower::public_api`] -- "a module nothing imports is
    /// an entry" -- which drops a module's whole surface the moment one of its
    /// own dependencies imports it back.
    ///
    /// It exists because that drop was *silent*. `fs` emitted an addon with no
    /// publication section at all: not an empty one, not a loop over zero
    /// entries, and not one decline naming any of the 303 exports it declares.
    /// Every other module accounts for its missing surface by name -- `zlib`
    /// declines 53, `stream` 28 -- so a reader asking why `fs.readFile` is
    /// absent got an answer everywhere except the two places the answer was not
    /// "it was refused".
    ///
    /// A count that is wrong is a bug. A count that is *absent* reads as
    /// nothing having happened, which is why this is carried rather than left
    /// to be re-derived: the backend cannot see a module that the surface walk
    /// skipped.
    pub unpublished_modules: Vec<(String, String, usize)>,
    /// Exported functions with an erased slot that is not `unknown`.
    ///
    /// `HirType::Erased` is two things at a boundary. `unknown` means the caller
    /// may pass anything and the body will decide; `Uint8Array | ArrayBuffer`
    /// erases too and means two specific types the boundary cannot build. The
    /// wrapper cannot tell them apart from the type alone, and the difference
    /// decides whether a name should be published at all.
    ///
    /// Recorded here because [`lower::public_api`] is the only place holding
    /// both the lowered representation and the checker's type for the same
    /// slot.
    pub opaque_signatures: Vec<String>,
    /// Each published function's optional parameters that are one scalar and
    /// `undefined`, with that scalar.
    ///
    /// An optional parameter whose body observes the absence represents as
    /// `Erased`, so the boundary reads it with a conversion that accepts every
    /// JavaScript value. `os.getPriority(pid?: number)` therefore accepted
    /// `null` and returned where node throws, and `setPriority(1, "y")` handed
    /// the compiled function a string that `unerase` read as a double.
    ///
    /// `Param` carries the type -- which is `Erased` -- and the shape -- which
    /// says optional -- and neither says what the optional half *was*. A side
    /// table rather than a field on `Param` for the reason `opaque_signatures`
    /// is one: nothing but the wrapper reads it, and twenty construction sites
    /// do not have to learn a field they will not use.
    pub optional_scalars: Vec<(String, u32, HirType)>,
    /// Exported names whose symbol declares a *function*, as opposed to a value.
    ///
    /// The backend cannot tell the two apart from `public_api` alone, and the
    /// difference decides where a reader is sent: an export that declares a
    /// function and has no compiled body was refused upstream, and one that
    /// declares a value was never going to be a function. Reporting `export
    /// const version = "2.1.0"` as "no function of that name was compiled" sent
    /// the Node session looking for a refusal that does not exist -- the same
    /// conflation as the message it replaced, pointing the other way.
    pub public_functions: Vec<String>,
    /// Named absent functions and their causes, including explanation-only
    /// interface declarations. Use [`Self::refused_bodies`] when counting lost
    /// implementations; diagnostic cause lookup needs both kinds.
    ///
    /// **The wrapper knew the effect and not the cause.** `is exported and no
    /// function of that name was compiled` is true, says nothing about why, and
    /// was 228 of the profile's declined exports — a reader is told a name is
    /// absent and sent nowhere. The refusal exists; it is in `Lowered`, which a
    /// backend does not receive.
    ///
    /// Carried here rather than looked up, because the two are decided in the
    /// same place: `lower_with` refuses a declaration and records its name in
    /// the same breath, so they cannot disagree about which refusal took which
    /// function.
    ///
    /// The message is the refusal's own text. Where that is a cascade — `calls
    /// X, which was refused above` — it names the callee rather than the root,
    /// which is still a place to go and is what the cascade was built to say.
    pub uncompiled: Vec<Uncompiled>,
    /// Where lowering changed what module evaluation runs: a module-scope
    /// statement it skipped or cut, an initializer it did not compile,
    /// evaluation it dropped whole, a module-scope construct it refused, or a
    /// read of a binding before its module ran. Each is also a diagnostic;
    /// this says which of them reach evaluation, which the codes do not
    /// (`NTS1003` is a function's cascade as often as a statement's).
    ///
    /// Empty when evaluation runs every statement its source does. A program
    /// run whole (`tooling/differential`'s whole-program mode) is compared only
    /// then: a refusal no evaluation reaches cannot change what it prints, and
    /// one reached through a call stops the run with its own `nts: refused`.
    pub module_evaluation_cuts: Vec<nts_diagnostics::Location>,
}

/// Whether an absent function lost a body or only explains a missing declaration.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum UncompiledKind {
    RefusedBody,
    ExplanationOnly,
}

/// A named absence, with its classification attached at the recording site.
/// Explanation-only interface declarations still explain real callers' refusals;
/// their presence alone does not mean executable behavior was dropped.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Uncompiled {
    pub name: String,
    pub reason: String,
    pub kind: UncompiledKind,
    /// Where the diagnostic that refused the body points, where one did.
    pub refused_at: Option<nts_diagnostics::Location>,
}

impl Uncompiled {
    #[must_use]
    pub fn refused(name: String, reason: String) -> Self {
        Self {
            name,
            reason,
            kind: UncompiledKind::RefusedBody,
            refused_at: None,
        }
    }

    /// The body `name`, which `diagnostic` refused.
    #[must_use]
    pub fn by(name: String, diagnostic: &nts_diagnostics::Diagnostic) -> Self {
        Self {
            refused_at: Some(diagnostic.primary),
            ..Self::refused(name, diagnostic.message.clone())
        }
    }

    #[must_use]
    pub fn explanation(name: String, reason: String) -> Self {
        Self {
            name,
            reason,
            kind: UncompiledKind::ExplanationOnly,
            refused_at: None,
        }
    }
}

/// A variable that outlives every call.
///
/// Only `let` and `var` reach here. A module-scope `const` with a constant
/// initializer is resolved to its value at each use instead — a better answer
/// than storage that is read and never written, and what makes `const TAU = 6.28`
/// cost nothing at all.
///
/// It may hold a managed value. Nothing registers it as a root, because no
/// native provider traces: under reference counting the global owns a count on
/// what it holds, and a store into it releases the value it replaces
/// (`rc::load_slot`).
#[derive(Debug, Clone, PartialEq)]
pub struct Global {
    pub name: String,
    pub ty: HirType,
    /// The scalar kind the variable's type was **written** as, or `None`;
    /// see [`Param::written`].
    pub written: Option<native::Scalar>,
    /// Declared `const`: never assigned after its initializer, which the
    /// language guarantees. Where that needs no code (`deferred` false), the
    /// variable is `initial` forever -- a fact any reader may rely on.
    pub constant: bool,
    /// What it holds before anything runs. A `bool` stores its truth value here;
    /// `ty` says which of the two a zero means.
    pub initial: f64,
    /// Visible outside the compiled set, so it keeps its name in the artifact.
    pub exported: bool,
    /// Whether its value is written by `module#init` rather than by `initial`.
    ///
    /// The two are indistinguishable from `initial` alone -- a deferred global
    /// and one declared without an initializer both sit at zero until something
    /// runs -- and the difference is the whole of whether reading it before
    /// `module#init` is a bug. `let x: number;` starting at zero is what the
    /// source asked for. `const delimiter = "-"` starting at zero is a null
    /// pointer.
    pub deferred: bool,
    pub origin: Origin,
}

impl Program {
    /// Whether only the ABI of this method survives reachability.
    #[must_use]
    pub fn is_signature_only(&self, name: &str) -> bool {
        self.signature_only.contains(name)
    }

    /// The globals something outside the compiled program can read: an
    /// export, and a name the public API or a public namespace publishes.
    /// Linkage is a reader no operation shows.
    #[must_use]
    pub fn external_globals(&self) -> rustc_hash::FxHashSet<u32> {
        let published: rustc_hash::FxHashSet<&str> = self
            .public_api
            .iter()
            .map(|(internal, _)| internal.as_str())
            .chain(
                self.public_namespaces
                    .iter()
                    .flat_map(|(_, members)| members.iter().map(|(_, internal)| internal.as_str())),
            )
            .collect();
        self.globals
            .iter()
            .enumerate()
            .filter(|(_, global)| global.exported || published.contains(global.name.as_str()))
            .filter_map(|(at, _)| u32::try_from(at).ok())
            .collect()
    }

    /// The globals a placed operation of `funcs` reads, with every
    /// [`Program::external_globals`] one. An operation a fold took out of
    /// its block stays in the value arena and reads nothing.
    #[must_use]
    pub fn read_globals<'f>(
        &self,
        funcs: impl IntoIterator<Item = &'f Func>,
    ) -> rustc_hash::FxHashSet<u32> {
        let mut read = self.external_globals();
        global_stores::collect_reads(funcs, &mut read);
        read
    }

    /// The function `name` and each function [`cold_regions`] moved its
    /// throw-only blocks into: every operation the source function runs,
    /// wherever preparation placed it.
    pub fn parts_of<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a Func> + 'a {
        self.funcs.iter().filter(move |func| {
            func.name == name
                || self
                    .outlined
                    .get(&func.name)
                    .is_some_and(|from| from == name)
        })
    }

    /// Member name shared by the declarations and implementations of a
    /// uniform entry taking the supplied argument sequence.
    #[must_use]
    pub fn supplied_call_member(&self, slot: u32) -> Option<String> {
        self.supplied_call_slots
            .contains_key(&slot)
            .then(|| format!("erased_call_supplied_{slot}"))
    }

    /// The uniform dispatch entries, including the supplied-argument ABIs.
    pub fn uniform_call_slots(&self) -> impl Iterator<Item = u32> + '_ {
        [self.erased_call_slot, self.raising_call_slot]
            .into_iter()
            .flatten()
            .chain(self.supplied_call_slots.keys().copied())
    }

    /// Bodies actually dropped by lowering or preparation. Diagnostic explanation
    /// entries remain in `uncompiled` for cascade and dispatch reason lookup.
    pub fn refused_bodies(&self) -> impl Iterator<Item = &Uncompiled> {
        self.uncompiled
            .iter()
            .filter(|entry| entry.kind == UncompiledKind::RefusedBody)
    }

    /// Classes the entry publishes, independent of canonical layout names.
    /// A class can share an interface's storage without sharing its identity.
    pub fn published_classes(&self) -> impl Iterator<Item = PublishedClass<'_>> {
        let mut seen = rustc_hash::FxHashSet::default();
        self.public_api.iter().filter_map(move |(emitted, _)| {
            if !seen.insert(emitted.as_str()) || self.funcs.iter().any(|func| &func.name == emitted)
            {
                return None;
            }
            let constructor = format!("{emitted}#constructor");
            let prefix = format!("{emitted}#");
            // An implicit constructor need not have a lowered body. Any
            // ordinary instance member still names the class through `this`.
            // A plain function's specialization is neither such a member nor
            // a class, even if its name contains the same separator.
            let owner = self
                .funcs
                .iter()
                .find(|func| func.name == constructor)
                .or_else(|| {
                    self.funcs.iter().find(|func| {
                        func.name
                            .strip_prefix(&prefix)
                            .is_some_and(|member| !member.contains('#'))
                            && func
                                .params
                                .first()
                                .is_some_and(|param| param.name == "this")
                    })
                })?;
            let receiver = &owner.params.first()?.ty;
            let HirType::Managed(ManagedType::Object(receiver)) = receiver else {
                return None;
            };
            let identity = self
                .classes
                .iter()
                .find(|class| class.types.contains(receiver))?;
            Some(PublishedClass {
                emitted,
                identity,
                receiver: *receiver,
            })
        })
    }

    /// Allocated records use the layout descriptor even where a class shares
    /// their storage. Class-specific descriptors carry their own hooks, so
    /// those classes cannot determine the plain records' conversion.
    fn base_descriptor_types<'a>(&self, layout: &'a Layout) -> std::borrow::Cow<'a, [TypeId]> {
        let mut records = layout
            .types
            .iter()
            .copied()
            .filter(|ty| self.plain_records.contains(ty))
            .peekable();
        if records.peek().is_some() {
            std::borrow::Cow::Owned(records.collect())
        } else {
            std::borrow::Cow::Borrowed(&layout.types)
        }
    }

    /// How an object of `layout` prints: as an instance of `class`, one of
    /// [`LayoutClasses::distinct`], or by the layout's own entry -- what a
    /// plain record or an interface-typed object of the shape prints by. The
    /// one question a backend asks about printing, so the per-class and
    /// per-layout tables cannot be read two ways.
    #[must_use]
    pub fn printing(&self, layout: &Layout, class: Option<&ClassIdentity>) -> Option<&Printed> {
        class
            .and_then(|class| {
                self.printed_classes
                    .get(&layout.name)
                    .and_then(|classes| classes.get(&class.symbol))
            })
            .or_else(|| self.printed.get(&layout.name))
    }

    /// The ordinary conversion hooks of a descriptor, after callback pruning.
    #[must_use]
    pub fn primitive_methods(
        &self,
        layout: &Layout,
        class: Option<&ClassIdentity>,
    ) -> Option<&PrimitiveMethods> {
        self.primitive_descriptors
            .get(&(layout.name.clone(), class.map(|class| class.symbol)))
    }

    pub fn primitive_functions(&self) -> impl Iterator<Item = &str> {
        self.primitive_descriptors
            .values()
            .flat_map(PrimitiveMethods::entries)
    }

    /// Every function some descriptor prints by, in either table: what
    /// reachability keeps and what a printer check may name.
    pub fn printing_functions(&self) -> impl Iterator<Item = &str> {
        self.printed
            .values()
            .chain(
                self.printed_classes
                    .values()
                    .flat_map(|classes| classes.values()),
            )
            .filter_map(|printed| match printed {
                Printed::By(name) => Some(name.as_str()),
                _ => None,
            })
    }

    /// The functions `layout` and its classes print by.
    pub fn printing_functions_of<'a>(&'a self, layout: &Layout) -> impl Iterator<Item = &'a str> {
        self.printed
            .get(&layout.name)
            .into_iter()
            .chain(
                self.printed_classes
                    .get(&layout.name)
                    .into_iter()
                    .flat_map(|classes| classes.values()),
            )
            .filter_map(|printed| match printed {
                Printed::By(name) => Some(name.as_str()),
                _ => None,
            })
    }

    /// Whether anything uses the layout's own identity rather than a class's.
    /// Allocations and descriptor tests choose through the same class types as
    /// [`LayoutClasses::distinct`]; an interface cast can still name the shape even
    /// when no plain record is allocated. Inspect live ops, since dead arena
    /// entries cannot keep a descriptor in the emitted program -- a plain
    /// record ([`Program::plain_records`]) included: lowering recorded where
    /// one was allocated, and a fold may since have taken the allocation out
    /// of every block, as `an-inherited-name-in-an-in-test` showed.
    #[must_use]
    pub fn uses_layout_identity(&self, layout: &Layout) -> bool {
        let used: rustc_hash::FxHashSet<TypeId> = self
            .native_funcs()
            .flat_map(|func| {
                func.blocks
                    .iter()
                    .flat_map(|block| &block.ops)
                    .map(|value| &func.values[value.0 as usize])
            })
            .flat_map(identity_uses)
            .collect();
        ClassLayouts::new(self)
            .at(layout)
            .uses_layout_identity(layout, &used)
    }

    /// Whether a global's value is settled once and never moves again.
    ///
    /// The question a *value* export has to ask. `export const version =
    /// "2.1.0"` is one number the addon can copy at load; `export let visible =
    /// 0` is a **live binding**, and node's semantics are that a reader sees
    /// what the exporting module last assigned. A copy taken when the addon
    /// loads would be a snapshot of the first value and would answer stale
    /// forever after -- a wrong answer rather than a missing feature, and one
    /// no test in either profile would have caught, because both read the
    /// export before anything writes it.
    ///
    /// So: written by the module initializer and by nothing else. That is what
    /// `const` means here operationally, and it is stronger than asking the
    /// syntax -- a `const` holding an object whose field is mutated is still
    /// settled *as a binding*, and that is the binding the addon publishes.
    #[must_use]
    pub fn global_is_settled(&self, global: u32) -> bool {
        !self.funcs.iter().any(|func| {
            func.name != lower::MODULE_INIT
                && func.values.iter().any(
                    |op| matches!(op.kind, OpKind::GlobalSet { global: at, .. } if at == global),
                )
        })
    }

    /// Whether anything in the program ever writes this global.
    ///
    /// A global whose initializer was excised has no store left. That is not a
    /// hypothetical shape: `excise_from_initializer` deliberately removes the
    /// statements depending on a refused call so the rest of a module's
    /// evaluation still runs, and it reports each one -- but the *binding*
    /// survives, zeroed, and an addon published it.
    ///
    /// `http` published `METHODS` and `methods` that way. Node has 35 entries
    /// in `METHODS` and `node.methods !== node.METHODS`; ours compared equal
    /// because both were nothing. **A name bound to `undefined` is worse than
    /// an absent one**: it satisfies "the module publishes something", it makes
    /// any export check that asks only for presence agree, and it is exactly as
    /// incapable of being a test's subject. Found by the Node lane surveying
    /// all 23 built addons, where it is the only occurrence.
    ///
    /// The sibling of [`Self::global_is_settled`], which asks whether anything
    /// writes it *after* the module initializer. This asks whether anything
    /// writes it at all.
    #[must_use]
    pub fn global_is_initialized(&self, global: u32) -> bool {
        self.funcs.iter().any(|func| {
            func.blocks
                .iter()
                .flat_map(|block| block.ops.iter())
                .any(|value| {
                    matches!(
                        func.values[value.0 as usize].kind,
                        OpKind::GlobalSet { global: at, .. } if at == global
                    )
                })
        })
    }

    /// Where a layout's base lives in the program's layout list.
    ///
    /// Resolved here rather than in each backend, because a base's `TypeId` may
    /// be one of several sharing a layout and the map that knows is this one.
    #[must_use]
    pub fn base_layout(&self, layout: &Layout) -> Option<usize> {
        let base = layout.base?;
        self.layouts
            .iter()
            .position(|candidate| candidate.types.contains(&base))
    }

    /// Which layouts can be part of a reference cycle.
    ///
    /// A cycle is what reference counting cannot reclaim on its own, so a
    /// collector has to consider every object that might be in one. Most cannot
    /// be, and that is decidable from the types alone: an object of type `T` can
    /// be in a cycle only if `T` is reachable from `T` by following reference
    /// fields. `class Wrapper { inner: Leaf }` never can be, however many
    /// `Wrapper`s exist; `class Node { next: Node }` always can be, and takes
    /// one line to write.
    ///
    /// Answering it here is what keeps the collector off every program that has
    /// no cycles to collect. The alternative is a runtime that buffers a
    /// candidate on every release that does not reach zero, which is most of
    /// them.
    ///
    /// An array of references is conservatively cyclic: every one of them shares
    /// a single descriptor, which describes the element's shape and not what the
    /// element points at, so there is nothing per-element-type to be precise
    /// with. A field whose type has no layout here is cyclic for the same
    /// reason — the answer is unknown, and unknown has to mean yes.
    /// Which functions a dispatch slot can land on, by index into `funcs`.
    ///
    /// Every pass that reasons across a call needs this, because a dispatch is not
    /// opaque: the tables *are* the complete list of what a call through a slot can
    /// reach. Treating it as unknowable instead costs precision everywhere --
    /// reference-counting placement, escape analysis, and the facts a parameter is
    /// analyzed with, which is the one that turns into wrong code rather than slow
    /// code.
    #[must_use]
    pub fn slot_targets(&self) -> rustc_hash::FxHashMap<u32, Vec<usize>> {
        let by_name: rustc_hash::FxHashMap<&str, usize> = self
            .funcs
            .iter()
            .enumerate()
            .map(|(index, func)| (func.name.as_str(), index))
            .collect();

        let mut targets: rustc_hash::FxHashMap<u32, Vec<usize>> = rustc_hash::FxHashMap::default();
        for layout in &self.layouts {
            for (&slot, method) in &layout.methods {
                let Some(target) = by_name.get(method.as_str()) else {
                    continue;
                };
                let entry = targets.entry(slot).or_default();
                if !entry.contains(target) {
                    entry.push(*target);
                }
            }
        }
        targets
    }

    /// Which objects can be in a cycle, and which arrays of references.
    ///
    /// Computed once and asked many times: a backend asks it of every layout
    /// it describes and every array it allocates, and escape analysis asks it
    /// of every container a store goes into -- and all of them have to get the
    /// same answer, because the descriptor the backend emits *is* the answer
    /// the collector acts on.
    #[must_use]
    pub fn cycles(&self) -> Cycles {
        cycles::analyze(self)
    }

    /// Which releases can free a foreign handle, from the same graph as
    /// [`Self::cycles`]. Ownership asks it of every released value and old
    /// slot value: such a release can run program code that writes a slot.
    #[must_use]
    pub fn foreign_releases(&self) -> ForeignReleases {
        cycles::foreign_releases(self)
    }

    /// Which releases are proved to run nothing but the program's own
    /// frees, from the same graph as [`Self::cycles`]. A store to a global
    /// nothing reads is removed before ownership only when what it holds and
    /// what it replaces are (`drop_unread_global_stores`).
    #[must_use]
    pub fn inert_releases(&self) -> InertReleases {
        cycles::inert_releases(self)
    }

    /// [`Self::cycles`]'s answer for layouts alone, by layout index.
    #[must_use]
    pub fn cyclic_layouts(&self) -> Vec<bool> {
        self.cycles().cyclic
    }

    /// The layouts a type's references can lead to, including the program's
    /// reaction states and what the program can store under an erased tag.
    ///
    /// An unknown target is recorded as an edge to every layout, so the
    /// conservative answer falls out of the same search rather than needing a
    /// rule of its own: whoever holds it can reach itself, and is cyclic.
    #[cfg(test)]
    fn reaches(&self, ty: &HirType, reactions: &[usize], erased: &[usize], into: &mut Vec<usize>) {
        match ty {
            HirType::PossiblyUndefined(payload) => self.reaches(payload, reactions, erased, into),
            HirType::Managed(ManagedType::Object(id)) => {
                match self.layouts.iter().position(|l| l.types.contains(id)) {
                    Some(at) => into.push(at),
                    // A type with no layout here could be anything, including
                    // something that leads back. Every layout is a possible
                    // target, which makes whoever holds it cyclic.
                    None => into.extend(0..self.layouts.len()),
                }
            }
            // Through a container, which is a reference like any other and
            // holds what its element types say. `Map`, `Set` and `Promise`
            // were the `_` arm below, so `class Node { children: Map<string,
            // Node> }` was acyclic and found only while the map was a
            // candidate on its own account.
            HirType::Managed(
                ManagedType::Array(element)
                | ManagedType::View(element)
                | ManagedType::Set(element),
            ) => self.reaches(element, reactions, erased, into),
            // A pending promise holds its reactions, and each its state.
            HirType::Managed(ManagedType::Promise(payload)) => {
                self.reaches(payload, reactions, erased, into);
                into.extend_from_slice(reactions);
            }
            HirType::Managed(ManagedType::Map(key, value) | ManagedType::Table(key, value)) => {
                self.reaches(key, reactions, erased, into);
                self.reaches(value, reactions, erased, into);
            }
            HirType::Erased => into.extend_from_slice(erased),
            // Through a foreign object that holds the closures lent to it: a
            // `GObject` can hold any closure the program connects to its
            // signals, and a closure can hold anything -- so, as for a type
            // with no layout here, every layout. The runtime follows the edge
            // only while the object holds one (`NtsHolders`), so what this
            // costs is candidacy: measured on gtk-gir, 10 candidates became 19,
            // and a loop storing 1000 label-holding rows 20M times buffered
            // 1000 more -- once per object, as buffering is.
            HirType::NativePointer(_)
                if ty
                    .counted_family()
                    .is_some_and(native::Family::holds_closures) =>
            {
                into.extend(0..self.layouts.len());
            }
            // Nothing that can lead to an object. Spelled out rather than `_`,
            // so a new type has to be decided here instead of defaulting to "no
            // edge" -- which is the wrong default, and how three of the arms
            // above were missed.
            // Typed memory and boxed BigInts hold bytes, and a symbol's
            // description is a string.
            HirType::Managed(
                ManagedType::String
                | ManagedType::BoxedBigInt
                | ManagedType::Template
                | ManagedType::Date
                | ManagedType::RegExp
                | ManagedType::Region
                | ManagedType::Buffer
                | ManagedType::AnyView
                | ManagedType::DataView
                | ManagedType::Symbol,
            )
            | HirType::NativePointer(_)
            | HirType::Void
            | HirType::Never
            | HirType::Bool
            | HirType::Int { .. }
            | HirType::Float { .. }
            | HirType::BigInt => {}
        }
    }

    /// Which layouts can be stored in a slot of another one, beyond its
    /// subclasses, as the program's own casts say: `(target, source)` for every
    /// explicit cast it performs, and the object types it erases and unerases.
    /// Implicit structural-prefix casts are shared by the cycle graph trie.
    ///
    /// A `Convert` between object types is a structural prefix cast, and
    /// stores its source wherever its target is wanted. An `Unerase` is
    /// unchecked by construction -- narrowing licensed it, nothing tested the
    /// layout -- so what it can produce is not a pair the operation names: it
    /// is any object an erased value can hold that can be read as the type it
    /// is narrowed to. `cycles` decides that from these two lists and its own
    /// slot graph. Pairing every erased type with every unerased one instead
    /// made one erased cyclic `Link` and one `instanceof Leaf` mark every
    /// `Leaf[]` in the program cyclic, though no `Link` can be read as a `Leaf`.
    /// All of it is read from the operations themselves rather than predicted
    /// from which layouts *could* be cast, because a cast nobody performs
    /// stores nothing.
    ///
    /// The same walk reads which layouts a promise can hold as reactions
    /// (`SlotSources::reactions`): a promise's reaction list holds the state of
    /// every reaction subscribed to it, and only a `Suspend` and a
    /// `PromiseSubscribe` subscribe compiled state.
    fn slot_sources(&self) -> SlotSources<'_> {
        let mut casts = SlotSources::default();
        let mut erasures = cycles::ErasedSources::default();
        let mut unerased: Vec<&HirType> = Vec::new();
        let mut reactions: rustc_hash::FxHashSet<&HirType> = rustc_hash::FxHashSet::default();
        for func in &self.funcs {
            erasures.record_function(func);
            for op in &func.values {
                match &op.kind {
                    OpKind::Suspend {
                        promise: Some(_),
                        frame: state,
                        ..
                    }
                    | OpKind::PromiseSubscribe {
                        reaction: state, ..
                    } => {
                        reactions.insert(&func.values[state.0 as usize].ty);
                    }
                    OpKind::Convert(from) | OpKind::FieldView { value: from, .. } => {
                        self.cast_pairs(&func.values[from.0 as usize].ty, &op.ty, &mut casts.pairs);
                    }
                    OpKind::Unerase { .. } if !unerased.contains(&&op.ty) => unerased.push(&op.ty),
                    _ => {}
                }
            }
        }
        let erasures = erasures.finish(self);
        casts.opaque_erasure = erasures.opaque;
        casts.boundary = erasures.boundary;
        for ty in erasures.types {
            self.cast_objects(ty, &mut casts.erased);
            casts.erased_types.push(ty);
        }
        for ty in unerased {
            self.cast_objects(ty, &mut casts.unerased);
        }
        casts.erased.sort_unstable();
        casts.erased.dedup();
        casts.unerased.sort_unstable();
        casts.unerased.dedup();
        casts.reactions = reactions
            .into_iter()
            .map(|ty| self.reaction_layout(ty))
            .collect();
        casts.reactions.sort_unstable();
        casts.reactions.dedup();
        casts
    }

    /// The layout of a reaction's state: the frame a `Suspend` subscribes, or
    /// the closure a `PromiseSubscribe` does. `None` for state with no layout
    /// here, which could be anything; verification already requires a
    /// subscribed closure to have one, and a frame always has its own.
    fn reaction_layout(&self, ty: &HirType) -> Option<usize> {
        match ty {
            HirType::Managed(ManagedType::Object(id)) => {
                self.layouts.iter().position(|l| l.types.contains(id))
            }
            _ => None,
        }
    }

    /// The object types an erased or unerased value of `ty` carries, by layout,
    /// with `None` for an object type that has no layout here. Through every
    /// container, as [`Self::cast_pairs`] follows them, and through a possible
    /// absence, which carries its payload.
    fn cast_objects(&self, ty: &HirType, into: &mut Vec<Option<usize>>) {
        match ty {
            HirType::PossiblyUndefined(payload) => self.cast_objects(payload, into),
            HirType::Managed(ManagedType::Object(id)) => {
                into.push(self.layouts.iter().position(|l| l.types.contains(id)));
            }
            HirType::Managed(
                ManagedType::Array(element)
                | ManagedType::View(element)
                | ManagedType::Set(element)
                | ManagedType::Promise(element),
            ) => self.cast_objects(element, into),
            HirType::Managed(ManagedType::Map(key, value) | ManagedType::Table(key, value)) => {
                self.cast_objects(key, into);
                self.cast_objects(value, into);
            }
            _ => {}
        }
    }

    /// The `(target, source)` layout pairs a cast from `from` to `to` implies,
    /// following element types through containers on both sides.
    fn cast_pairs(&self, from: &HirType, to: &HirType, into: &mut Vec<(usize, usize)>) {
        let position = |id: &TypeId| self.layouts.iter().position(|l| l.types.contains(id));
        match (from, to) {
            (
                HirType::Managed(ManagedType::Object(source)),
                HirType::Managed(ManagedType::Object(target)),
            ) => {
                // A target with no layout already reaches everything.
                let Some(target) = position(target) else {
                    return;
                };
                match position(source) {
                    Some(source) if source != target => into.push((target, source)),
                    Some(_) => {}
                    None => into.extend((0..self.layouts.len()).map(|source| (target, source))),
                }
            }
            (
                HirType::Managed(
                    ManagedType::Array(source)
                    | ManagedType::View(source)
                    | ManagedType::Set(source)
                    | ManagedType::Promise(source),
                ),
                HirType::Managed(
                    ManagedType::Array(target)
                    | ManagedType::View(target)
                    | ManagedType::Set(target)
                    | ManagedType::Promise(target),
                ),
            ) => self.cast_pairs(source, target, into),
            (
                HirType::Managed(
                    ManagedType::Map(source_key, source) | ManagedType::Table(source_key, source),
                ),
                HirType::Managed(
                    ManagedType::Map(target_key, target) | ManagedType::Table(target_key, target),
                ),
            ) => {
                self.cast_pairs(source_key, target_key, into);
                self.cast_pairs(source, target, into);
            }
            _ => {}
        }
    }

    /// A used interface's semantic name, including its instantiation suffix.
    #[must_use]
    pub fn interface_type_name(&self, ty: TypeId) -> Option<&str> {
        self.interface_identities
            .iter()
            .find_map(|identity| identity.names.get(&ty).map(String::as_str))
    }

    /// Every declared or anonymous structural face, independent of storage.
    /// An erased cast adds a face in lowering, never a nominal declaration.
    pub fn structural_faces(&self) -> impl Iterator<Item = TypeId> + '_ {
        self.interface_identities
            .iter()
            .flat_map(|identity| identity.types.iter().copied())
            .chain(self.cast_faces.iter().copied())
    }

    /// The layout of an object type.
    #[must_use]
    pub fn layout(&self, ty: TypeId) -> Option<&Layout> {
        self.layouts
            .iter()
            .find(|layout| layout.types.contains(&ty))
    }
}

/// The values an operation reads.
///
/// Exposed because a backend needs the same answer the verifier does, and two
/// implementations of "what does this operation read" would eventually disagree
/// about a newly added operation — in whichever direction was not tested.
#[must_use]
pub fn operands_of(kind: &OpKind) -> Vec<ValueId> {
    verify::operands(kind)
}

/// Whether a checked store names a slot the allocation already made.
///
/// **A literal's own initialising stores cannot grow it**: `ArrayNew` made the
/// slots and each store names one of them by a constant. That sentence was a
/// comment inside [`allocated_length_is_exact`] and nowhere else, so
/// [`arrays_can_grow`] -- asking the neighbouring question, "can anything in
/// this program change a length" -- did not know it, and counted a literal's own
/// initialisation as growth.
///
/// What that costs is whole-program: `arrays_can_grow` is asked once and its
/// answer disables length folding everywhere. `tests/memory/cyclic-array`
/// contains no index write at all -- `const listA: Leaf[] = [first]` and two
/// field stores -- and went from 8 operations and 0 collector candidates to 9
/// and 1 the moment a counted element became growable, because one of its two
/// literals lowers its initialising store `checked` and the other does not.
/// That case's `expected` had predicted the shape of it: "the naive column is
/// where the cost reappears if it ever stops".
///
/// Returns `false` for everything it cannot see -- a non-constant index, an
/// array that is not a local allocation, a length that is not a constant -- so
/// it can only ever say a store is *safe*, never that one is dangerous.
#[must_use]
fn store_names_a_slot_that_exists(func: &Func, array: ValueId, index: ValueId) -> bool {
    let OpKind::ArrayNew { length, .. } = func.values[array.0 as usize].kind else {
        return false;
    };
    holes::constant_length(func, length)
        .zip(holes::constant_length(func, index))
        .is_some_and(|(allocated, at)| at < allocated)
}

/// Whether an array's allocated length is still its length.
///
/// `[1, 2, 3].length` is 3, and that is what lets an index into a literal be
/// proven in bounds by the interval domain alone. It stops being true the moment
/// something can `push`: the array object does not move, so every reference to
/// it stays valid and every one of them sees a longer array.
///
/// The rule is deliberately blunt -- an array that is handed to *anything* loses
/// the claim, because what a callee does with it is not visible here. An array
/// literal that is only indexed keeps it, which is the case the claim exists for.
///
/// **That sentence said "anything" and the code tested one thing: a call
/// argument.** A closure captures by storing into its frame, so
///
/// ```text
/// %2 = array.new
/// %3 = object.new frame : closure#0
/// field.set %3.0 = %2            <- the array leaves here
/// %5 = call Closure0#call(%3)    <- and the argument is the frame, not the array
/// ```
///
/// passed the test, kept the claim, and folded `.length` to the allocated size
/// through a `push` the closure made. `const seen: number[] = []; const push =
/// (): void => { seen.push(1) }; push(); return seen.length` answered **0** where
/// node answers 1, over 28 cases, and had done since before anything this week.
/// The prose was the invariant and the code was a subset of it.
///
/// So the test is now a **whitelist over every use**, and the polarity is the
/// point rather than a style choice: an operation added later is outside the list
/// and therefore *loses* the claim, which costs an optimisation. Under a blacklist
/// it would keep the claim, which is a wrong answer -- the same asymmetry
/// [`changes_array_length`] states for its own list one function down, arrived at
/// from the other side.
///
/// **A block argument hands it on too.** This said terminators were
/// deliberately not examined: `return xs` hands the array out with nothing left
/// here to fold, and a `Jump` carrying it gives the receiving block a different
/// `ValueId`, whose definition is a block parameter and not an `ArrayNew`. True
/// of the *read* through the parameter, and not of a write: in
///
/// ```text
/// const zs = pick > 0 ? xs : ys;   // a block parameter, sometimes xs
/// zs.pop();                        // a use of the parameter, not of xs
/// return xs.length;
/// ```
///
/// every use of `xs` itself kept the length, so it folded to 3 where node
/// answers 2 (`tests/programs/a-length-is-not-folded-through-a-merge`, all four
/// backends, since this function was written). So an array a block argument
/// carries is handed on like any other ([`carried_by_an_edge`]); a `return`
/// still is not, having nothing after it to be wrong about.
///
/// **Asked of the array's own readers** ([`ArrayReaders`]): a value that does
/// not read the array keeps its length by the whitelist's first clause, so only
/// the values that name it can take the claim away.
#[must_use]
pub fn allocated_length_is_exact(
    func: &Func,
    readers: &ArrayReaders,
    array: ValueId,
    growable: bool,
) -> bool {
    if !matches!(func.values[array.0 as usize].kind, OpKind::ArrayNew { .. }) {
        return false;
    }
    if !growable {
        // Nothing in the program can change an array's length, so handing this
        // one to a call cannot either. Worth asking, because *every* array a
        // program does anything with is passed somewhere -- `fill` it, hand it
        // to the method that reads it -- and the test below then refuses them
        // all.
        return true;
    }
    !readers.carried(func, array)
        && readers.readers(func, array).iter().all(|reader| {
            use_keeps_the_allocated_length(func, array, &func.values[reader.0 as usize].kind)
        })
}

/// The arrays one function allocates, each with the values whose operations
/// read it, and the arrays a jump or branch passes on: what
/// [`allocated_length_is_exact`] needs, read from the function at its first
/// question and kept for the rest of a pass over that function.
///
/// The question used to walk every value of the function for each array it
/// was asked about, and its callers ask it per access: a function's arrays
/// times its values, which kept jetstream-ai-astar compiling past ten CPU
/// minutes. Which values *name* an array is all this records, and no pass that
/// asks changes it while it asks -- the bounds pass clears `checked` flags
/// between questions, and each question reads its readers' kinds as they are
/// then -- so the answers stay the ones the walk gave. One per function: it
/// answers for the function it was first asked about.
#[derive(Debug, Default)]
pub struct ArrayReaders(std::cell::OnceCell<ReaderIndex>);

#[derive(Debug)]
struct ReaderIndex {
    /// Each allocated array's readers, among every value of the function (as
    /// the whitelist is asked of every value, placed or not).
    readers: rustc_hash::FxHashMap<ValueId, Vec<ValueId>>,
    /// The allocated arrays an edge passes to a block parameter
    /// ([`carried_by_an_edge`]).
    carried: rustc_hash::FxHashSet<ValueId>,
    /// The allocated arrays any terminator reads: an edge's argument, a
    /// branch's condition or a `return`.
    by_terminator: rustc_hash::FxHashSet<ValueId>,
}

impl ArrayReaders {
    /// For one function, read from it when first asked.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    fn of(&self, func: &Func) -> &ReaderIndex {
        self.0.get_or_init(|| {
            let allocated = |value: ValueId| {
                matches!(func.values[value.0 as usize].kind, OpKind::ArrayNew { .. })
            };
            let mut readers: rustc_hash::FxHashMap<ValueId, Vec<ValueId>> =
                rustc_hash::FxHashMap::default();
            for (at, op) in func.values.iter().enumerate() {
                let reader = ValueId(u32::try_from(at).unwrap_or(u32::MAX));
                verify::reads(&op.kind).each(|value| {
                    if allocated(value) {
                        let read = readers.entry(value).or_default();
                        if read.last() != Some(&reader) {
                            read.push(reader);
                        }
                    }
                });
            }
            let carried = func
                .blocks
                .iter()
                .flat_map(|block| {
                    edge_arguments(&block.terminator)
                        .into_iter()
                        .flatten()
                        .copied()
                })
                .filter(|value| allocated(*value))
                .collect();
            let by_terminator = func
                .blocks
                .iter()
                .flat_map(|block| verify::terminator_operands(&block.terminator))
                .filter(|value| allocated(*value))
                .collect();
            ReaderIndex {
                readers,
                carried,
                by_terminator,
            }
        })
    }

    /// The values of `func` whose operations read the allocated `array`.
    pub(super) fn readers(&self, func: &Func, array: ValueId) -> &[ValueId] {
        self.of(func).readers.get(&array).map_or(&[], Vec::as_slice)
    }

    /// Whether an edge passes the allocated `array` to a block parameter.
    pub(super) fn carried(&self, func: &Func, array: ValueId) -> bool {
        self.of(func).carried.contains(&array)
    }

    /// Whether any terminator of `func` reads the allocated `array`.
    pub(super) fn read_by_a_terminator(&self, func: &Func, array: ValueId) -> bool {
        self.of(func).by_terminator.contains(&array)
    }
}

/// Whether a jump or branch passes `value` to a block parameter: an alias whose
/// uses are not uses of `value`, and so can change what `value` refers to --
/// shorten an array, say -- out of sight of a test that reads only `value`'s
/// own uses. See [`allocated_length_is_exact`].
pub(super) fn carried_by_an_edge(func: &Func, value: ValueId) -> bool {
    func.blocks.iter().any(|block| {
        edge_arguments(&block.terminator)
            .iter()
            .any(|args| args.contains(&value))
    })
}

/// What a jump or branch passes to block parameters, edge by edge: a jump's
/// arguments, or a branch's then-arguments and else-arguments.
///
/// What [`carried_by_an_edge`] asks of one value, for a pass that asks it of
/// every value at once: `scalarize::candidates` reads each terminator once
/// rather than every terminator for each object.
pub(super) fn edge_arguments(terminator: &Terminator) -> [&[ValueId]; 2] {
    match terminator {
        Terminator::Jump { args, .. } => [args, &[]],
        Terminator::Branch {
            then_args,
            else_args,
            ..
        } => [then_args, else_args],
        _ => [&[], &[]],
    }
}

/// Whether one operation's use of an array leaves its allocated length exact.
///
/// The whitelist [`allocated_length_is_exact`] is written around: an operation
/// that does not mention the array answers yes trivially, one that reads its
/// length or an element answers yes, an initialising store answers yes, and
/// **everything else answers no** -- a call argument, a field store into an
/// object, an `Erase` into a table, a store of it into another array.
///
/// The array must also appear only in the *receiver* position of a read or a
/// store. `xs[0] = xs` and `xs[xs.length - 1]` are uses in which the array is the
/// value or part of the index, and the first of those puts it somewhere a later
/// read can reach with no call anywhere in the function.
fn use_keeps_the_allocated_length(func: &Func, array: ValueId, kind: &OpKind) -> bool {
    if !use_keeps_the_array_here(array, kind) {
        return false;
    }
    // Of the uses that keep the reference here, only a store can change the
    // length: `xs[20] = v` on an array of eight appends. An *unchecked* store is
    // one the bounds pass proved in range, so it names an existing slot by
    // construction; a checked one has to say so.
    match kind {
        OpKind::ArraySet {
            array: receiver,
            index,
            checked: true,
            ..
        } if *receiver == array => store_names_a_slot_that_exists(func, array, *index),
        OpKind::RecordSlot {
            array: receiver,
            grow: true,
            ..
        } if *receiver == array => false,
        _ => true,
    }
}

/// Whether an operation leaves an array's **reference** where this function can
/// still see it.
///
/// The escape half, shared with [`fields::lengths`] -- and the two predicates
/// that read it differ by exactly one clause, for a reason worth stating because
/// transplanting the whole thing is the obvious mistake.
///
/// [`allocated_length_is_exact`] feeds the `.length` **fold**, which a growing
/// store invalidates: answer 8 for an array a store made 9 long and the program
/// reads a stale number. `fields::lengths` feeds `bounds.rs`, which reads a length
/// as a **lower** bound -- `facts.hi < length.lo`, whose own comment says "a
/// larger one only helps" -- so growth cannot make a check wrongly removable and
/// only *shrinking* can. A store cannot shrink an array, so the field side must
/// not lose its fact to one: `this.items[i] = v` is the commonest shape in Are We
/// Fast Yet and every remaining bounds check there is of that kind.
///
/// So: this answers "did the reference leave", both callers require it, and the
/// growing-store question is asked only by the caller it is a hazard for.
fn use_keeps_the_array_here(array: ValueId, kind: &OpKind) -> bool {
    if !verify::reads(kind).contains(array) {
        return true;
    }
    match kind {
        // Reading the length, and counting a reference: neither hands the array
        // anywhere. One arm because the answer is the same expression, not
        // because the operations are alike.
        OpKind::Length(of) | OpKind::Retain(of) | OpKind::Release(of) => *of == array,
        // An element, by an index that is not the array itself.
        OpKind::ArrayGet {
            array: receiver,
            index,
            ..
        }
        | OpKind::RecordSlot {
            array: receiver,
            index,
            ..
        }
        | OpKind::IndexPresent {
            array: receiver,
            index,
        } => *receiver == array && *index != array,
        OpKind::RecordField {
            array: receiver, ..
        } => *receiver == array,
        // A store *into* it. The array must be the receiver and neither the
        // index nor the value: `xs[0] = xs` puts it somewhere a later read can
        // reach with no call anywhere in the function.
        OpKind::ArraySet {
            array: receiver,
            index,
            value,
            ..
        } => *receiver == array && *index != array && *value != array,
        // Comparing the reference. `this.rows!` tests it against null before
        // every read, and an identity test hands the array to nobody. Counted
        // as a handover, every field read behind a `!` cost its field its
        // recorded length, so `awfy-queens` kept all seven bounds checks.
        OpKind::Binary {
            op: BinOp::Eq | BinOp::Ne,
            ..
        } => true,
        // Everything else hands it over: a call argument, a field store into an
        // object (which is how a closure captures), an `Erase` into a table.
        _ => false,
    }
}

/// Whether a runtime helper can change an array's length.
///
/// By *family* rather than by exact name, and deliberately. Missing one is a
/// wrong answer: every `array.len` on an allocation then folds to the size it
/// was made with, so `xs.pop(); xs.length` reads the old length. Naming one too
/// many costs an optimisation and nothing else.
///
/// It was an exact list of two, and it went wrong the first time the family
/// grew -- `nts_array_pop_optional`, the `pop` that answers `undefined` rather
/// than NaN, is a `pop` that the list did not recognise. The `_ref` family
/// would have been the second time. `shift`, `unshift` and `splice` are named
/// here before they exist, so that building one cannot repeat it.
fn changes_array_length(name: &str, args: &[ValueId]) -> bool {
    if array_helpers::operation(name)
        .is_some_and(|(op, _)| op == array_helpers::ArrayOp::SortWriteback)
    {
        // Distinct operands can restore the receiver after a comparator
        // shrinks it. The same SSA operand only permutes its existing slots.
        return !matches!(args, [target, snapshot, ..] if target == snapshot);
    }
    [
        "nts_array_push",
        "nts_array_pop",
        "nts_array_shift",
        "nts_array_unshift",
        "nts_array_splice",
        "nts_array_open",
        // Truncation. The classification test below is what makes this line
        // non-optional: leaving it out gives a working helper and an
        // `arrays_can_grow` of `false`, so every array in the program takes a
        // representation that cannot change length.
        "nts_array_set_length",
        "nts_check_or_grow_fn",
        "nts_slot_or_grow_fn",
    ]
    .iter()
    .any(|family| name.starts_with(family))
}

/// Whether a runtime helper may leave the array it is handed with fewer
/// elements than it had: every one that changes a length but those that only
/// add.
fn shortens_array(name: &str, args: &[ValueId]) -> bool {
    const ADDS: [&str; 5] = [
        "nts_array_push",
        "nts_array_unshift",
        "nts_array_open",
        "nts_check_or_grow_fn",
        "nts_slot_or_grow_fn",
    ];
    changes_array_length(name, args) && !ADDS.iter().any(|family| name.starts_with(family))
        || sets_length(name)
}

/// The array a length-changing operation mutates. The result of a helper can
/// be a scalar, a removed element, or an alias of this receiver.
fn resized_array(func: &Func, kind: &OpKind) -> Option<ValueId> {
    match kind {
        OpKind::ArraySet { array, .. } | OpKind::RecordSlot { array, .. }
            if store_may_grow(func, kind) =>
        {
            Some(*array)
        }
        OpKind::Call {
            callee: Callee::External(name),
            args,
            ..
        } if changes_array_length(name, args)
            || sets_length(name)
            || name.starts_with("nts_array_extend") =>
        {
            args.first().copied()
        }
        _ => None,
    }
}

/// Whether a runtime helper writes every slot of the array it is handed: a
/// whole `fill`, which [`holes`] counts as completing the array. An exact
/// list, kept equal to the Wasm backend's own by its test.
#[must_use]
pub fn fills_every_slot(name: &str) -> bool {
    matches!(
        name,
        "nts_array_fill" | "nts_array_fill_bool" | "nts_array_fill_ref" | "nts_array_fill_value"
    )
}

/// Whether a runtime helper sets the array it is handed to the length its
/// second argument names: to a constant 0 no slot is left to observe
/// ([`holes`]). An exact list, as [`fills_every_slot`].
#[must_use]
pub fn sets_length(name: &str) -> bool {
    matches!(
        name,
        "nts_array_set_length"
            | "nts_array_set_length_ref"
            | "nts_array_set_length_value"
            | "nts_array_keep_first"
    )
}

/// Whether a runtime helper leaves a borrowed field of a parameter intact.
///
/// `own::borrows_safely` lets a load go without a retain across a stretch in
/// which nothing can overwrite the slot it came from or give up its container,
/// and a call it cannot see into ends that stretch. These are calls it can see
/// into. Each reads, or writes, the element storage of an array it is handed --
/// a write may release the elements it replaces or removes -- and none runs
/// program code. An object's field is not element storage, so none of them can
/// overwrite one; and a parameter is held by the caller for the whole call, so
/// nothing a helper releases can be the last reference to it.
///
/// Found by a UI that keeps its rows in a field and changes them one event at a
/// time. Retaining `app.rows` around `splice` and releasing it after left the
/// array a cycle candidate, and the next checkpoint's trial deletion walked
/// every row: removing one row of a thousand cost 16.7us, against 0.16us
/// without the walk (`runtime/chromium/experiments/rows-standalone`).
///
/// By exact name, not by family, unlike [`changes_array_length`]: a name there
/// by mistake costs an optimisation, and a name here by mistake is a
/// use-after-free. The `_foreign` variants are absent because retaining or
/// releasing a foreign element can run foreign code -- a `dispose` handler --
/// that reaches back into the program, and so is `set_length_value`, whose
/// truncated elements may be foreign handles; the loans to C are absent because
/// C runs while the block is lent. What remains releases only managed objects.
/// One of those can hold a foreign field in turn, and its release reach foreign
/// code that way: `borrows_safely` already does not follow that path for a
/// store into the borrowed container or a call that stores nothing, and this
/// list makes the same assumption, no wider.
fn keeps_field_borrows(name: &str) -> bool {
    // And what `regions` puts around a served call: none runs program code or
    // writes a field, and the hold after a walk of the result must not end the
    // walk's borrows -- it is the walk's own handle.
    KEEPS_FIELD_BORROWS.contains(&name)
        || reads_elements(name)
        || runtime::REGION_CALLS.contains(&name)
}

/// Whether a helper reads arrays, or makes a new one or a string out of one,
/// and writes and releases nothing else.
fn reads_elements(name: &str) -> bool {
    READS_ELEMENTS.contains(&name)
}

/// The strongly connected component of each node, by Tarjan's algorithm with
/// an explicit stack: a component id per node, equal ids meaning a path each
/// way. Iterative because a program's layouts can chain deeper than the native
/// stack allows a recursion to.
fn strongly_connected(edges: &[Vec<usize>]) -> Vec<usize> {
    const UNSEEN: usize = usize::MAX;
    let count = edges.len();
    let mut index = vec![UNSEEN; count];
    let mut low = vec![0usize; count];
    let mut on_stack = vec![false; count];
    let mut component = vec![UNSEEN; count];
    let mut stack: Vec<usize> = Vec::new();
    let mut next_index = 0usize;
    let mut next_component = 0usize;
    // (node, how many of its edges have been followed)
    let mut calls: Vec<(usize, usize)> = Vec::new();
    for root in 0..count {
        if index[root] != UNSEEN {
            continue;
        }
        calls.push((root, 0));
        while let Some(top) = calls.len().checked_sub(1) {
            let (node, followed) = calls[top];
            if followed == 0 && index[node] == UNSEEN {
                index[node] = next_index;
                low[node] = next_index;
                next_index += 1;
                stack.push(node);
                on_stack[node] = true;
            }
            if let Some(&next) = edges[node].get(followed) {
                calls[top].1 += 1;
                if index[next] == UNSEEN {
                    calls.push((next, 0));
                } else if on_stack[next] {
                    low[node] = low[node].min(index[next]);
                }
                continue;
            }
            calls.pop();
            if let Some(&(parent, _)) = calls.last() {
                low[parent] = low[parent].min(low[node]);
            }
            if low[node] == index[node] {
                while let Some(member) = stack.pop() {
                    on_stack[member] = false;
                    component[member] = next_component;
                    if member == node {
                        break;
                    }
                }
                next_component += 1;
            }
        }
    }
    component
}

/// What the program's operations say about which layouts a slot can hold, as
/// [`Program::slot_sources`] reads them for [`Program::cycles`]: casts store
/// their sources where their targets are wanted, and subscriptions hang their
/// reactions' state behind a promise.
#[derive(Debug, Default)]
struct SlotSources<'a> {
    /// `(target, source)` layout pairs for every explicit `Convert` and
    /// `FieldView`.
    pairs: Vec<(usize, usize)>,
    /// The layouts of the object types erased anywhere, sorted; `None` for an
    /// object type with no layout, which could be anything.
    erased: Vec<Option<usize>>,
    /// The types that can supply an erased reference, including containers
    /// whose payload and runtime edges have to be visited by the cycle graph.
    erased_types: Vec<&'a HirType>,
    opaque_erasure: bool,
    /// Open inputs and outputs whose reachable erased slots can hold any tag.
    boundary: rustc_hash::FxHashSet<&'a HirType>,
    /// The layouts of the object types unerased anywhere, sorted; `None` as
    /// above, for a target that already reaches everything.
    unerased: Vec<Option<usize>>,
    /// The layouts of every reaction's state the program subscribes to a
    /// promise, sorted: each frame that suspends on one and each closure
    /// passed to `then`, `catch` or `finally`. `None` for state with no layout,
    /// which could be anything.
    reactions: Vec<Option<usize>>,
}

/// What [`Program::cycles`] decided: which layouts can be in a reference cycle,
/// and the graph it decided it on -- kept, so that an array is answered from
/// the same edges rather than from a second derivation that could disagree.
#[derive(Debug, Clone)]
pub struct Cycles {
    /// By layout index: whether an object of that layout can be in a cycle.
    pub cyclic: Vec<bool>,
    /// The first layout naming each object type.
    layout_of: rustc_hash::FxHashMap<TypeId, usize>,
    /// By layout index: whether a cyclic layout can be reached from it, through
    /// what a slot of it holds and where its fields lead -- itself included.
    reaches_a_cycle: Vec<bool>,
}

impl Cycles {
    /// Whether an array of references with this element type can be in a cycle.
    ///
    /// Every array of references used to share one descriptor, conservatively
    /// cyclic, so releasing one above zero always buffered it and trial
    /// deletion walked every element. A UI's `Row[]` -- rows holding strings --
    /// cannot be in a cycle at all, and was walked at every checkpoint after an
    /// event touched it.
    ///
    /// **A cycle through an array of objects passes through a layout and comes
    /// back to it**, so that layout is cyclic in the graph `cycles` built: a
    /// field leads to the array's type, which leads to its elements, which lead
    /// on. So the array is acyclic when no layout its elements can reach is
    /// cyclic. The only cycles with no layout in them are among containers
    /// themselves -- an array of arrays, of erased values -- and an element that
    /// is not a string or an object with a layout keeps the conservative answer.
    ///
    /// That argument is only as good as the graph, which is why this waited for
    /// the graph to follow structural casts and erased fields. Trial deletion
    /// still walks through an acyclic array when a cycle reaches it from a
    /// candidate; this decides only whether the array is buffered on its own.
    #[must_use]
    pub fn array(&self, element: &HirType) -> bool {
        match element {
            HirType::Managed(ManagedType::String | ManagedType::Template) => false,
            HirType::Managed(ManagedType::Object(id)) => self
                .layout_of
                .get(id)
                .is_none_or(|&at| self.reaches_a_cycle[at]),
            _ => true,
        }
    }

    /// Whether a heap object of this type carries a cyclic descriptor, so the
    /// collector may buffer it as a candidate and walk what it holds.
    ///
    /// The answer is the descriptor's: an object's is its layout's
    /// [`Self::cyclic`] entry and an array's is [`Self::array`], which are the
    /// two the backends read when they emit a descriptor. The runtime's own
    /// containers (`Map`, `Set`, a table, a promise) are always cyclic. A
    /// string, a template, a boxed bigint and a date hold no reference. Any
    /// other type keeps the conservative answer: buffered.
    ///
    /// This is the type-derived descriptor for generated objects and arrays.
    /// Runtime-produced headers also need [`Self::buffers_allocation`].
    /// The escape analysis's `buffers` asks the array half.
    #[must_use]
    pub fn buffers(&self, ty: &HirType) -> bool {
        match ty {
            HirType::PossiblyUndefined(payload) => self.buffers(payload),
            HirType::Managed(ManagedType::Object(id)) => self
                .layout_of
                .get(id)
                .is_none_or(|&at| self.cyclic.get(at).copied().unwrap_or(true)),
            HirType::Managed(ManagedType::Array(element)) => {
                element.may_hold_a_reference() && self.array(element)
            }
            HirType::Managed(
                ManagedType::String
                | ManagedType::Template
                | ManagedType::BoxedBigInt
                | ManagedType::Date
                | ManagedType::RegExp,
            ) => false,
            _ => ty.may_hold_a_reference(),
        }
    }

    /// Whether the producer can put a buffered header in this value. Array
    /// types describe elements, but runtime helpers choose their descriptor.
    /// A copied array carries the source header's descriptor. If that header
    /// cannot be followed to a producer, it may carry a cyclic descriptor.
    ///
    /// # Panics
    ///
    /// A registered runtime helper producing an array must describe its
    /// descriptor. Missing metadata is an internal compiler error.
    #[must_use]
    pub fn buffers_allocation(&self, func: &Func, value: ValueId) -> bool {
        use runtime::AllocationDescriptor::{
            Acyclic, Cyclic, FirstArgument, FromPayload, PassedIn, Unmanaged,
        };

        fn is_array(ty: &HirType) -> bool {
            match ty {
                HirType::PossiblyUndefined(payload) => is_array(payload),
                HirType::Managed(ManagedType::Array(_)) => true,
                _ => false,
            }
        }

        let mut current = value;
        // The chain follows only identity projections and descriptor copies.
        // An unknown producer or an exhausted walk may be buffered.
        for _ in 0..=8 {
            let Some(op) = func.values.get(current.0 as usize) else {
                return true;
            };
            match &op.kind {
                OpKind::Call {
                    callee: Callee::External(name),
                    args,
                    ..
                } => match runtime::allocation_descriptor(name) {
                    Some(Acyclic | Unmanaged) => return false,
                    Some(Cyclic | FromPayload | PassedIn) => return true,
                    Some(FirstArgument) => {
                        let Some(&source) = args.first() else {
                            return true;
                        };
                        current = source;
                    }
                    None if is_array(&op.ty) => {
                        assert!(
                            runtime::raising(name).is_none(),
                            "runtime array producer {name} has no allocation descriptor contract"
                        );
                        return true;
                    }
                    None => return self.buffers(&op.ty),
                },
                OpKind::Convert(source) => current = *source,
                OpKind::ArrayNew {
                    fill: ArrayFill::Record(_),
                    ..
                } => return false,
                OpKind::ArrayNew { .. } | OpKind::ObjectNew { .. } => return self.buffers(&op.ty),
                _ if is_array(&op.ty) => {
                    return true;
                }
                _ => return self.buffers(&op.ty),
            }
        }
        true
    }
}

/// The part of [`keeps_field_borrows`] that writes nothing a program already
/// holds: reads of an array, and arrays and strings made new out of one.
const READS_ELEMENTS: &[&str] = &[
    "nts_array_at",
    "nts_array_at_bool",
    "nts_array_at_element",
    "nts_array_at_ref",
    "nts_array_at_optional",
    "nts_array_element",
    "nts_array_length",
    "nts_array_includes",
    "nts_array_includes_ref",
    "nts_array_includes_str",
    "nts_array_includes_str_value",
    "nts_array_index_of",
    "nts_array_index_of_ref",
    "nts_array_index_of_str",
    "nts_array_index_of_str_value",
    "nts_array_last_index_of",
    "nts_array_includes_bool",
    "nts_array_includes_value",
    "nts_array_index_of_bool",
    "nts_array_index_of_value",
    "nts_array_last_index_of_bool",
    "nts_array_last_index_of_ref",
    "nts_array_last_index_of_str",
    "nts_array_last_index_of_value",
    "nts_array_slice",
    "nts_array_slice_bool",
    "nts_array_slice_ref",
    "nts_array_slice_value",
    "nts_array_concat",
    "nts_array_concat_bool",
    "nts_array_concat_ref",
    "nts_array_concat_value",
    "nts_array_new",
    "nts_array_new_uninitialized",
    "nts_array_new_in",
    "nts_array_new_uninitialized_in",
    // Join string or number elements into a new string, or answer null past
    // the string limit. No element is converted by program code or released.
    "nts_array_join_num_bounded",
    "nts_array_join_str_bounded",
];

/// The rest of [`keeps_field_borrows`].
const KEEPS_FIELD_BORROWS: &[&str] = &[
    // A hole's questions about one element, and the stops, the flag copy and
    // the fill around them: they compare or null a pointer or read and set a
    // header flag, and a stop ends the process rather than running program
    // code.
    "nts_array_hole_is",
    "nts_array_hole_at_value",
    "nts_array_present_from_value",
    "nts_array_hole_read",
    "nts_array_hole_read_value",
    "nts_array_hole_checked",
    "nts_array_hole_checked_value",
    "nts_array_dense",
    "nts_array_dense_value",
    "nts_array_holes_carried",
    "nts_array_holes_filled",
    "nts_array_holes_filled_value",
    "nts_array_has_index_value",
    // Mark slots of the array they are given, which own nothing yet.
    "nts_array_hole_put_value",
    "nts_array_holes_made_value",
    // Writes into the element storage of the array they are given, releasing
    // what they replace or remove.
    "nts_array_push",
    "nts_array_push_ref",
    "nts_array_push_value",
    // Appends write only new elements and grow the array in its own region.
    "nts_array_push_in",
    "nts_array_push_ref_in",
    "nts_array_push_value_in",
    "nts_array_push_bool",
    // Each of these moves elements and counts none, whatever a slot holds.
    "nts_array_pop",
    "nts_array_pop_bool",
    "nts_array_pop_value",
    "nts_array_shift",
    "nts_array_shift_bool",
    "nts_array_shift_ref",
    "nts_array_shift_optional",
    "nts_array_shift_value",
    "nts_array_unshift",
    "nts_array_unshift_bool",
    "nts_array_unshift_ref",
    "nts_array_unshift_value",
    "nts_array_open",
    "nts_array_open_bool",
    "nts_array_open_ref",
    "nts_array_open_value",
    "nts_array_splice",
    "nts_array_splice_bool",
    "nts_array_splice_ref",
    "nts_array_splice_value",
    "nts_array_reverse_bool",
    "nts_array_reverse_value",
    "nts_array_set_length",
    "nts_array_set_length_ref",
    // Drops slots nothing was stored in, from an array `filter` just made.
    "nts_array_keep_first",
    "nts_array_fill",
    "nts_array_fill_bool",
    "nts_array_extend",
    "nts_array_extend_bool",
    "nts_array_extend_ref",
    "nts_array_extend_value",
    "nts_array_sort_writeback_ref",
    // Reorders the element storage of the array it is given, comparing strings
    // and nothing else: no element is released and no other code runs.
    "nts_array_sort_str",
    // Describes a key for a TypeError's message without running program code
    // -- V8's NoSideEffectsToMaybeString -- and releases only the strings it
    // made. Every `x!.f` and `x?.f` on a null `x` calls it on the way to the
    // throw, and a borrow out of `this.freeRows!` ended there:
    // `awfy-queens` retained and released each of its three arrays on every
    // `getRowColumn` and `setRowColumn` under reference counting.
    "nts_access_key_description",
];

/// Whether any array in this program can change length.
///
/// A program that changes none has arrays whose length is decided where they
/// are allocated and true forever after. That is a coarse question to ask about
/// a whole program, and it is asked that way on purpose: the precise version is
/// a may-grow fixpoint over parameters and fields, and this answers "no" for
/// every program that never pushes -- which is most of them, and all of Are We
/// Fast Yet.
#[must_use]
pub fn arrays_can_grow(program: &Program) -> bool {
    program.funcs.iter().any(|func| {
        func.values
            .iter()
            .any(|op| store_may_grow(func, &op.kind) || call_may_grow(&op.kind))
    })
}

/// Whether an op is an index write that can append to its array.
///
/// **A growing index write changes a length without being a call.**
/// `xs[xs.length] = v` appends, and the rule [`call_may_grow`] keeps reads
/// helper *names* -- so this was invisible to it, and every `.length` on an
/// allocation kept folding to the size the literal was made with. `[1].length`
/// answered 1 after a store that made it 2, which is precisely the wrong answer
/// [`changes_array_length`]'s own comment warns about.
///
/// A store the bounds pass proved in range is unchecked, and names a slot that
/// exists by construction; [`bounds::prove_stores_cannot_grow`] is where a
/// loop's stores become that.
#[must_use]
pub fn store_may_grow(func: &Func, kind: &OpKind) -> bool {
    match kind {
        OpKind::ArraySet {
            array,
            index,
            checked: true,
            ..
        } => {
            array_write_may_grow(func, *array)
                && !store_names_a_slot_that_exists(func, *array, *index)
        }
        OpKind::RecordSlot { grow, .. } => *grow,
        _ => false,
    }
}

/// Whether an op is a call that can change some array's length: a runtime
/// helper that does, or a native call handed something that can reach an array.
#[must_use]
pub fn call_may_grow(kind: &OpKind) -> bool {
    match kind {
        OpKind::Call {
            callee: Callee::External(name),
            args,
            ..
        } => changes_array_length(name, args),
        // The host may keep an array or invoke a closure which mutates
        // one. There is no proof of no mutation on an authored ABI.
        OpKind::Call {
            callee: Callee::Native(target),
            ..
        } => target.parameters.iter().any(|ty| {
            matches!(
                ty,
                native::Type::Erased
                    | native::Type::Managed(
                        ManagedType::Array(_)
                            | ManagedType::Object(_)
                            | ManagedType::Promise(_)
                            | ManagedType::Map(..)
                            | ManagedType::Table(..)
                            | ManagedType::Set(_)
                    )
            )
        }),
        _ => false,
    }
}

/// Where a uniform closure entry ([`Program::erased_call_slot`] and its raising
/// twin) takes the call's `this`: after the closure, before the arguments, which
/// is JavaScript's own order for a call.
///
/// **Only the uniform entries take one.** A closure's written `#call` is what
/// the C runtime, the native callback bridges and the JVM's callback interfaces
/// call, and none of them has a `this` to give, so its shape stays as it is
/// (`docs/records/notebooks/function-receivers.md`). A uniform entry is reached only from a call
/// through a function value, which always knows its `this`: `undefined` for
/// `f()`, `o` for `o.f()`, `r` for `f.call(r)`.
pub const UNIFORM_THIS: usize = 1;

/// Where a uniform closure entry's arguments begin; see [`UNIFORM_THIS`].
pub const UNIFORM_ARGUMENTS: usize = UNIFORM_THIS + 1;

/// Slot published to C hosts that invoke managed closures. The synthesized
/// layouts are its authority: preparation can remove the written entries and
/// leave only their uniform companions.
#[must_use]
pub fn closure_call_slot(program: &Program) -> u32 {
    program
        .layouts
        .iter()
        .filter(|layout| layout.types.iter().copied().any(is_closure_type))
        .filter_map(|layout| layout.methods.keys().next().copied())
        .min()
        .unwrap_or(0)
}

/// The slot a callback bridge reads its closure's body from, when the body is
/// not known where the bridge is made.
///
/// An arrow or function expression passed to C has a layout of its own, whose
/// `call` the bridge names. A value of a bare function type -- a parameter
/// passed on -- has the type's layout, whose `call` is a stub: which body runs
/// is the lent closure's, read from its table as any call through a function
/// value reads it. One answer for both backends' bridges.
#[must_use]
pub fn bridged_through_table(program: &Program, layout: &Layout) -> Option<u32> {
    (!layout.types.iter().copied().any(has_a_closure_body)).then(|| closure_call_slot(program))
}

/// Make one closure dispatch a direct call to `name`, undoing the erasure the
/// uniform entry forced on it.
///
/// **Three places decide "the receiver's class is known here, so call the body
/// that class names"**, and asking how many there are is what produced this
/// function. [`fields::devirtualize`] decides it for a receiver whose static
/// type is the closure class or a field that can hold exactly one class, and
/// [`monomorphize::retype_parameter`] for a clone's parameter that was given
/// one. All meet a call already made in the uniform ABI, and all use the same
/// argument proof before undoing that erasure.
///
/// **Undoing it is most of what the redirect is worth, which was measured the
/// wrong way round first.** `retype_parameter` originally redirected such a call
/// to the concrete class's *erased* entry -- direct, same ABI, no surgery -- on
/// the argument that what a clone buys is the dispatch. `benchmarks/cases/closures`
/// refuted it: the hot loop paid one `nts_value_of_number`, **seven**
/// `nts_value_of_undefined`, and a read-back per iteration, for a call the control
/// made with a raw `double`. `devirtualize_closures` prices the same thing from
/// the other side (`optional-chain` 87.98 us to 35.17 us). So the surgery is one
/// operation here rather than a copy in each caller.
///
/// `args` drops the `this` and the padding, and takes each `Erase`'s operand.
/// The result is the
/// fiddly half: the site pushed `Unerase { value: call }` as an op of its own,
/// and with the written entry the call already answers concretely -- so that op
/// is what the direct call *becomes*, and the original is dropped from the block
/// and neutralised rather than left to look like a call nothing evaluates. An
/// `Unerase` of an already-concrete value is not a no-op to a backend: C reads
/// `nts_value_reference(v)` off it.
///
/// `receiver` is an op to stand in front of the call, for a caller that has to
/// re-type the receiver (`devirtualize` reads the erased field back at the
/// class); it is pushed and sequenced here so no caller has to guess an id.
/// `false` when the op is not a call or its block cannot be found, which cannot
/// happen for a site a caller resolved and is not worth a panic.
/// The written entry a uniform-slot call is pointed at by [`call_directly`]:
/// its name and arity, what it returns, what a null result means
/// ([`erased_entry_absent`]), and whether it takes the call's `this` after the
/// closure, as the body of a closure that reads its own does
/// ([`Program::receiving`]).
pub(super) struct Written<'a> {
    pub name: String,
    /// The written entry's parameter types, the closure first: what each
    /// argument a uniform site passed erased has to be read back as.
    pub params: &'a [Param],
    pub uniform_name: Option<String>,
    pub returns: &'a HirType,
    pub result_absent: Absent,
    pub takes_this: bool,
}

/// Bypass a uniform entry only with arguments already in the body's exact
/// representation. A known closure identity proves the receiver, not its
/// arguments. In particular an unchecked Unerase cannot discharge admission.
fn written_arguments(
    values: &[Op],
    args: &[ValueId],
    params: &[Param],
    takes_this: bool,
) -> Option<Vec<ValueId>> {
    let leading = if takes_this { UNIFORM_ARGUMENTS } else { 1 };
    let written = args.get(UNIFORM_ARGUMENTS..)?;
    if written.len() < params.len().saturating_sub(leading) {
        return None;
    }
    let mut direct: Vec<ValueId> = args.iter().take(leading).copied().collect();
    for (raw, parameter) in written.iter().zip(&params[leading..]) {
        if parameter.shape == ParamShape::Rest {
            return None;
        }
        let source = &values[raw.0 as usize];
        let (value, absent, erased) = match source.kind {
            OpKind::Erase { value, absent, .. } => (value, absent, true),
            _ => (*raw, Absent::Impossible, false),
        };
        let actual = &values[value.0 as usize];
        let absence = matches!(actual.kind, OpKind::ConstUndefined | OpKind::ConstNull);
        // A defaulted erased input still needs the implementation prefix when
        // its value might be undefined. Concrete values with no absence prove
        // the default arm will not run.
        if parameter.shape == ParamShape::Defaulted
            && (actual.ty == HirType::Erased
                || absent == Absent::Undefined
                || matches!(actual.kind, OpKind::ConstUndefined))
        {
            return None;
        }
        if parameter.ty == HirType::Erased {
            direct.push(*raw);
        } else if actual.ty == parameter.ty
            && absent == Absent::Impossible
            && !absence
            && parameter.known == facts::Facts::TOP
            && (erased
                || matches!(
                    actual.ty,
                    HirType::Bool | HirType::Int { .. } | HirType::Float { .. } | HirType::BigInt
                ))
        {
            direct.push(value);
        } else {
            return None;
        }
    }
    Some(direct)
}

struct ReferenceArguments {
    values: Vec<ValueId>,
    read_backs: Vec<(usize, Op)>,
}

/// Recover the previous typed argument path when a known call has a
/// reference input outside scalar admission. In particular, a concrete payload
/// stays concrete so the backend still sees its assignability obligation.
/// Mixed scalar/default positions retain their previous, unestablished contract
/// at these sites; reference admission is a separately reviewed change.
fn reference_arguments(
    func: &Func,
    index: usize,
    args: &[ValueId],
    params: &[Param],
    takes_this: bool,
) -> Option<ReferenceArguments> {
    let leading = if takes_this { UNIFORM_ARGUMENTS } else { 1 };
    let written = args.get(UNIFORM_ARGUMENTS..)?;
    if params[leading..]
        .iter()
        .any(|parameter| parameter.shape == ParamShape::Rest)
    {
        return None;
    }
    let input = |raw: ValueId| match func.values[raw.0 as usize].kind {
        OpKind::Erase { value, .. } => value,
        _ => raw,
    };
    let unproved = written.iter().zip(&params[leading..]).any(|(raw, parameter)| {
        matches!(parameter.ty, HirType::Managed(_))
            && !matches!(parameter.ty, HirType::Managed(ManagedType::String | ManagedType::Symbol | ManagedType::BoxedBigInt))
            && (func.values[input(*raw).0 as usize].ty != parameter.ty
                || matches!(func.values[raw.0 as usize].kind, OpKind::Erase { absent, .. } if absent != Absent::Impossible))
    });
    if !unproved {
        return None;
    }
    let mut direct: Vec<_> = args.iter().take(leading).copied().collect();
    let mut read_backs = Vec::new();
    for (raw, parameter) in written.iter().zip(&params[leading..]) {
        let value = input(*raw);
        if verify::compatible(&func.values[value.0 as usize].ty, &parameter.ty) {
            direct.push(value);
        } else if parameter.ty == HirType::Erased {
            direct.push(*raw);
        } else {
            read_backs.push((
                direct.len(),
                Op {
                    // Restore the old typed null at a reference call. A
                    // literal null needs no object read-back, and making one
                    // would invent a layout obligation for an absent object.
                    // Undefined and non-constant erased values keep their
                    // existing read-back and assignability obligations.
                    kind: if matches!(func.values[raw.0 as usize].kind, OpKind::ConstNull)
                        && parameter.ty.is_managed()
                    {
                        OpKind::ConstNull
                    } else {
                        OpKind::unerase(*raw)
                    },
                    ty: parameter.ty.clone(),
                    origin: func.values[index].origin.clone(),
                },
            ));
            direct.push(*raw);
        }
    }
    Some(ReferenceArguments {
        values: direct,
        read_backs,
    })
}

/// Resolve only the receiver when admission or defaults still need the
/// uniform entry. Its ABI and the caller's result read-back stay intact.
fn direct_uniform_call(func: &mut Func, index: usize, name: String, receiver: Option<Op>) -> bool {
    let id = |at| ValueId(u32::try_from(at).unwrap_or(u32::MAX));
    let OpKind::Call { args, .. } = &func.values[index].kind else {
        return false;
    };
    let mut args = args.clone();
    let Some(block) = func
        .blocks
        .iter()
        .position(|block| block.ops.contains(&id(index)))
    else {
        return false;
    };
    if let Some(receiver) = receiver {
        let value = id(func.values.len());
        func.values.push(receiver);
        let Some(at) = func.blocks[block]
            .ops
            .iter()
            .position(|op| *op == id(index))
        else {
            return false;
        };
        func.blocks[block].ops.insert(at, value);
        args[0] = value;
    }
    func.values[index].kind = OpKind::Call {
        callee: Callee::Direct(name),
        args,
        frame: None,
    };
    true
}

/// Whether any live op or terminator other than `except` reads `value`.
pub(super) fn read_elsewhere(func: &Func, value: ValueId, except: ValueId) -> bool {
    func.blocks.iter().any(|block| {
        block
            .ops
            .iter()
            .filter(|op| **op != except)
            .any(|op| operands_of(&func.values[op.0 as usize].kind).contains(&value))
            || operands_of_terminator(&block.terminator).contains(&value)
    })
}

/// One live read of a uniform result, kept as the typed call's SSA identity.
fn sole_typed_result_read(func: &Func, answer: ValueId, returns: &HirType) -> Option<ValueId> {
    func.blocks
        .iter()
        .flat_map(|block| &block.ops)
        .copied()
        .find(|op| {
            let value = &func.values[op.0 as usize];
            // A known reference producer must remain visible to the backend's
            // typed store check even when the declared view has another class.
            (value.ty == *returns || (value.ty.is_managed() && returns.is_managed()))
                && matches!(value.kind, OpKind::Unerase { value , .. } if value == answer)
                && !read_elsewhere(func, answer, *op)
        })
}

pub(super) fn call_directly(
    func: &mut Func,
    index: usize,
    written: Written<'_>,
    uniform: bool,
    receiver: Option<Op>,
) -> bool {
    let Written {
        name,
        params,
        returns,
        result_absent,
        takes_this,
        uniform_name,
    } = written;
    let id = |at: usize| ValueId(u32::try_from(at).unwrap_or(u32::MAX));
    let OpKind::Call { args, .. } = &func.values[index].kind else {
        return false;
    };
    let (mut args, read_backs) = if uniform {
        if let Some(direct) = written_arguments(&func.values, args, params, takes_this) {
            (direct, Vec::new())
        } else if let Some(references) = reference_arguments(func, index, args, params, takes_this)
        {
            (references.values, references.read_backs)
        } else {
            return uniform_name
                .is_some_and(|name| direct_uniform_call(func, index, name, receiver));
        }
    } else {
        (args.clone(), Vec::new())
    };

    // A sole matching read can retain the typed SSA result immediately, so
    // numeric specialization sees the body's return facts before erasure is
    // simplified. Prove its exclusivity with the typed-signature rewrite's
    // same live-use query. The call still executes at its original position.
    let typed_read = uniform
        .then(|| sole_typed_result_read(func, id(index), returns))
        .flatten();

    // Keep evaluation at the original call, before every consumer of its
    // erased answer. A result may be tested here and read back in several
    // successor blocks; moving the call to one Unerase drops its other uses
    // and can turn a void return into an operand with no value.
    let Some(block) = func
        .blocks
        .iter()
        .position(|block| block.ops.contains(&id(index)))
    else {
        return false;
    };
    let Some(mut at) = func.blocks[block]
        .ops
        .iter()
        .position(|op| *op == id(index))
    else {
        return false;
    };
    if let Some(op) = receiver {
        let value = id(func.values.len());
        func.values.push(op);
        func.blocks[block].ops.insert(at, value);
        at += 1;
        args[0] = value;
    }
    for (position, read) in read_backs {
        let value = id(func.values.len());
        func.values.push(read);
        func.blocks[block].ops.insert(at, value);
        at += 1;
        args[position] = value;
    }
    let call = OpKind::Call {
        callee: Callee::Direct(name),
        args,
        frame: None,
    };
    if !uniform || *returns == HirType::Erased {
        func.values[index].kind = call;
        return true;
    }
    if let Some(read) = typed_read {
        // Keep the existing typed result identity as well as its type. An
        // identity Convert is simplified only after numeric specialization
        // and would hide the call's bound from block-parameter classes.
        for block in &mut func.blocks {
            block.ops.retain(|op| *op != read);
        }
        for op in &mut func.blocks[block].ops {
            if *op == id(index) {
                *op = read;
            }
        }
        func.values[read.0 as usize].kind = call;
        func.values[read.0 as usize].ty = returns.clone();
        func.values[index].kind = OpKind::ConstUndefined;
        func.values[index].ty = HirType::Erased;
        return true;
    }
    // Reproduce the selected uniform entry's result contract at this site.
    // Simplification removes an erase/read-back pair when the representations
    // agree; all other readers keep the same tagged result and evaluation order.
    let value = id(func.values.len());
    let mut op = func.values[index].clone();
    op.kind = call;
    op.ty = returns.clone();
    func.values.push(op);
    func.blocks[block].ops.insert(at, value);
    func.values[index].kind =
        if matches!(returns, HirType::Void | HirType::Never) || !lower::result_crosses(returns) {
            OpKind::ConstUndefined
        } else {
            OpKind::Erase {
                value,
                absent: result_absent,
                slots: Absent::Impossible,
            }
        };
    true
}

/// What a null result means for a closure class's calls through the uniform
/// slot: the absence its erased entry erases its body's answer with (see
/// `lower::closure_result_absent`), read from that entry so a direct call
/// made in its place ([`call_directly`]) erases the same way.
pub(super) fn erased_entry_absent(program: &Program, class: TypeId) -> Absent {
    let Some(slot) = program.erased_call_slot else {
        return Absent::Impossible;
    };
    let entry = program
        .layouts
        .iter()
        .find(|layout| layout.types.contains(&class))
        .and_then(|layout| layout.methods.get(&slot).cloned())
        .and_then(|name| program.funcs.iter().find(|func| func.name == name));
    let Some(entry) = entry else {
        return Absent::Impossible;
    };
    entry
        .blocks
        .iter()
        .find_map(|block| match block.terminator {
            Terminator::Return(Some(value)) => match entry.values[value.0 as usize].kind {
                OpKind::Erase { absent, .. } => Some(absent),
                _ => None,
            },
            _ => None,
        })
        .unwrap_or(Absent::Impossible)
}

/// A single identity-preserving view edge. Joins use their incoming edges;
/// runtime return aliases use `own::runtime_hands_back`.
pub(super) fn carried_source(kind: &OpKind) -> Option<ValueId> {
    match *kind {
        OpKind::Erase { value, .. }
        | OpKind::Unerase { value, .. }
        | OpKind::Convert(value)
        | OpKind::NativeStringView { string: value }
        | OpKind::FieldView { value, .. } => Some(value),
        _ => None,
    }
}

/// Values carried through boxing and control-flow joins. These operations
/// preserve reference identity; escape, callback reachability and exposure
/// follow the same graph. Visited values make loop-carried joins terminate.
///
/// **Both directions of a box.** `Unerase` is the same pointer read back out of
/// its slot, and `Convert` is the same value in another representation, so what
/// either produces carries its operand exactly as `Erase` carries its own. Only
/// `Erase` was followed, and the gap is what every function value's
/// `erased_call` entry is made of: it unerases its parameter and hands the
/// result on. A callee keeping that result escaped the `Unerase` and never the
/// parameter, so every caller reaching the function through the erased entry
/// put the object it passed in its own frame. The GTK corpus's `Workbench`,
/// built in an `activate` handler and captured by a closure the demo connected
/// to a signal, was a pointer into a dead frame for the cycle collector to walk.
pub(super) fn carried_values(func: &Func, value: ValueId) -> impl Iterator<Item = ValueId> {
    let values = if matches!(
        func.values.get(value.0 as usize).map(|op| &op.kind),
        Some(
            OpKind::Erase { .. }
                | OpKind::Unerase { .. }
                | OpKind::Convert(_)
                | OpKind::NativeStringView { .. }
                | OpKind::FieldView { .. }
                | OpKind::BlockParam(_)
        )
    ) {
        carried_values_from(func, vec![value])
    } else {
        Vec::new()
    };
    std::iter::once(value).chain(values.into_iter().skip(1))
}

/// Trace a set of results together so shared joins and view chains are read once.
pub(super) fn carried_values_from(func: &Func, mut pending: Vec<ValueId>) -> Vec<ValueId> {
    let mut seen = rustc_hash::FxHashSet::default();
    let mut values = Vec::new();
    let mut joins = None;
    while let Some(at) = pending.pop() {
        if !seen.insert(at) {
            continue;
        }
        let Some(op) = func.values.get(at.0 as usize) else {
            continue;
        };
        values.push(at);
        if let Some(value) = carried_source(&op.kind) {
            pending.push(value);
            continue;
        }
        if let OpKind::BlockParam(_) = op.kind {
            let (params, incoming) = joins.get_or_insert_with(|| {
                let mut params = rustc_hash::FxHashMap::default();
                for (block, body) in func.blocks.iter().enumerate() {
                    for (slot, &param) in body.params.iter().enumerate() {
                        params.insert(param, (block, slot));
                    }
                }
                (params, loops::predecessors(func))
            });
            let Some(&(block, slot)) = params.get(&at) else {
                continue;
            };
            for (_, args) in &incoming[block] {
                if let Some(arg) = args.get(slot) {
                    pending.push(*arg);
                }
            }
        }
    }
    values
}

/// The values a terminator reads.
#[must_use]
pub fn operands_of_terminator(terminator: &Terminator) -> Vec<ValueId> {
    verify::terminator_operands(terminator)
}

/// Everything a backend needs, in the one order that is correct.
///
/// Lower, specialize, verify. Kept here rather than in each caller because a
/// backend that skipped specialization would emit slower code than the tests
/// measured, and one that skipped verification would emit code from HIR nothing
/// checked. Both have happened; neither is visible in the output.
#[derive(Debug)]
pub struct Prepared {
    collector_descriptor_failure: Option<verify::Invalid>,
    /// Bounded copies that preserve incoming null-slot facts before counting.
    pub slot_versions: contents::Versioning,
    /// Decisions consumed by the borrowed-entry rewrite, for opt-in inspection.
    /// Kept out of Program and its snapshots and executable identity.
    pub entry_decisions: Vec<own::EntryDecision>,
    /// Requested pre-placement memory diagnostics.
    pub memory: Option<memory::Report>,
    /// The memory solver invocations this preparation actually made.
    pub memory_solves: Vec<memory::Solve>,
    /// Physical producers for an explicitly instrumented native emission.
    pub memory_sites: Option<Result<memory::EmissionSites, String>>,
    /// Fixed-i32 truncating arithmetic, licensed by coupled runtime facts.
    pub accumulators: accumulators::Report,
    /// Identity-based payload proofs and inert cleanup elisions, independent
    /// of written container element types.
    pub contents: contents::Report,
    pub program: Program,
    /// What could not be lowered. Reported, not fatal: a program may have one
    /// unsupported function and many supported ones.
    pub diagnostics: Vec<nts_diagnostics::Diagnostic>,
    /// Where the program breaks a rule nts adds to TypeScript's own: a value
    /// that may not fit the scalar kind it is stored into, or a function let
    /// in where a kind it relies on was never obliged ([`obligations::check`],
    /// `docs/records/notebooks/scalar-numbers.md`). **Fatal**: the program's to fix, and
    /// [`prepare_with`] refuses it.
    pub rejected: Vec<nts_diagnostics::Diagnostic>,
    /// Strings lowering built that may be refused past the string limit and
    /// reach a reader untested ([`string_limit::untested`]), checked on what
    /// lowering produced: later passes keep their tests by their own rules,
    /// and one can hide a bound lowering knew (an async frame's field).
    pub untested: Vec<verify::Invalid>,
    pub specialized: usize,
    pub conversions: usize,
    /// Bounds checks the range analysis proved unnecessary.
    pub checks_removed: usize,
    /// Bounds checks that remain.
    pub checks_kept: usize,
    /// Checked reads of an erased slot given `undefined` out of range rather
    /// than a trap ([`bounds::answer_erased_reads`]).
    pub erased_reads_answered: usize,
    /// Functions dropped because nothing reachable from an export calls them.
    pub pruned: usize,
    /// Retains and releases inserted, if the provider counts references.
    pub counting: rc::Report,
    /// Which calls a region serves, and why each other candidate is not one;
    /// empty unless the provider counts.
    pub regions: regions::Report,
    /// Allocations that stayed in the frame instead of reaching the allocator.
    pub framed: usize,
    /// Allocation sites a loop iteration's region serves
    /// (`regions::place_cohorts`).
    pub cohorts: usize,
    /// Operations that turned out to return one of their own operands.
    pub simplified: usize,
    /// Sites that stopped being erased.
    ///
    /// An array whose every store agreed, a parameter whose every caller
    /// agreed, a return whose every `return` agreed, and a block parameter
    /// whose every edge carried a known tag (see [`split`]). Each one is a tag
    /// that is no longer written and no longer tested, which is the whole of
    /// what the erased representation costs -- `docs/records/0019` measured it
    /// at 11% on an array and proved it was the tag rather than the size.
    pub narrowed: usize,
    /// Functions cloned for the closure they are called with.
    pub cloned: usize,
    /// Calls merged with the body they called, to place an allocation.
    pub copied: usize,
    /// Closure calls made direct, because the field the closure came from can
    /// hold only one. See [`fields::devirtualize`] for what that is worth.
    pub devirtualized: usize,
}

/// Lower a snapshot and make it ready to emit.
///
/// # Errors
///
/// If the result is not valid SSA. A backend is entitled to trust its input
/// only because something checked it, and specialization rewrites types and
/// inserts operations — so it has to earn that trust again rather than inherit
/// it from the lowering.
/// Function declarations the lowering neither emitted nor refused.
///
/// A conservation law, suggested by the Node session: **every function the
/// checker knows about is either lowered or refused, and never neither.** It
/// asks nothing about whether the answer is right, only whether anything
/// vanished — which is exactly what every defect in the known-defects table
/// did. An object-literal method was neither lowered nor refused. A namespace
/// member was lowered under a name that collided with another's, so one of the
/// two vanished at link time. `isNaN` was lowered into a call to a definition
/// that does not exist.
///
/// Each of those was found by someone tripping over it. This is checkable from
/// data the compiler already produces, over every file in the corpus, without
/// anyone thinking to look at object literals.
///
/// Attribution is by span containment rather than by name, because a name is
/// exactly what a generic instantiation and a namespace member change.
///
/// # What it does not cover
///
/// Arrow functions and function expressions. Those become closures, or are
/// desugared away entirely — `xs.forEach(v => …)` is compiled as the loop it
/// is, and a rule that expected a function for it would report the optimization
/// as a loss.
#[must_use]
/// Whether a declaration has a body to emit.
///
/// An overload signature and an ambient declaration have none: there is
/// nothing to emit and nothing to refuse.
fn has_a_body(snapshot: &SemanticSnapshot, node: &nts_semantic_schema::NodeRecord) -> bool {
    use nts_semantic_schema::{NodeKind, syntax};
    node.children.iter().any(|child| {
        matches!(
            snapshot.nodes.get(child.0 as usize).map(|child| child.kind),
            Some(NodeKind::Syntax(syntax::BLOCK))
        )
    })
}

#[must_use]
pub fn unaccounted(
    snapshot: &SemanticSnapshot,
    program: &Program,
    diagnostics: &[nts_diagnostics::Diagnostic],
    generic: &generics::GenericFunctions,
    refused: &std::collections::HashSet<nts_semantic_schema::NodeId, impl std::hash::BuildHasher>,
) -> Vec<(nts_diagnostics::Location, Option<String>)> {
    use nts_semantic_schema::{NodeKind, syntax};

    let within = |outer: &nts_diagnostics::Location, inner: &nts_diagnostics::Location| {
        outer.file == inner.file
            && inner.span.start >= outer.span.start
            && inner.span.end <= outer.span.end
    };

    // Every function-ish declaration with a body, and whether it was refused.
    //
    // Collected first because the question below is asked of *enclosing*
    // declarations too: a method declared inside a function that was itself
    // refused did not vanish silently, because nothing was emitted for the
    // function it is in. Fifty of the node profile's fifty-one reports were
    // that -- an object literal method inside a function refused for something
    // else entirely, where the refusal's span covers the offending expression
    // and not the method three lines below it.
    let declarations: Vec<(nts_diagnostics::Location, bool)> = snapshot
        .nodes
        .iter()
        .filter(|node| {
            matches!(
                node.kind,
                NodeKind::Syntax(
                    syntax::FUNCTION_DECLARATION
                        | syntax::METHOD_DECLARATION
                        | syntax::CONSTRUCTOR
                        | syntax::GET_ACCESSOR
                        | syntax::SET_ACCESSOR
                )
            ) && has_a_body(snapshot, node)
        })
        .map(|node| {
            let here = node.origin.location;
            let refused = diagnostics
                .iter()
                .any(|diagnostic| within(&here, &diagnostic.primary));
            (here, refused)
        })
        .collect();

    let mut missing = Vec::new();
    for (index, node) in snapshot.nodes.iter().enumerate() {
        let NodeKind::Syntax(kind) = node.kind else {
            continue;
        };
        if !matches!(
            kind,
            syntax::FUNCTION_DECLARATION
                | syntax::METHOD_DECLARATION
                | syntax::CONSTRUCTOR
                | syntax::GET_ACCESSOR
                | syntax::SET_ACCESSOR
        ) {
            continue;
        }
        // No body: an overload signature, or an ambient declaration whose
        // definition is somewhere else. There is nothing to emit and nothing to
        // refuse.
        if !has_a_body(snapshot, node) {
            continue;
        }
        // **The walk refused this one and said why.** Asked by node rather than
        // by span, because a refusal's location is the offending construct and
        // routinely sits outside the declaration that was being lowered --
        // `http`'s `createServer` fails seven hundred lines above itself, inside
        // the class it constructs. The span test below cannot see that, and
        // reported the function as having vanished when a diagnostic naming its
        // cause was already in the list.
        if refused.contains(&nts_semantic_schema::NodeId(
            u32::try_from(index).unwrap_or(u32::MAX),
        )) {
            continue;
        }
        // A generic function is lowered once per instantiation and not at all
        // as itself: a parameter of type `T` has no width. One that nothing
        // calls is dead, and `lower::function_copies` says so in those words --
        // so reporting it here contradicted a decision the lowering makes
        // deliberately, and did it for a third of everything this reported.
        let id = nts_semantic_schema::NodeId(u32::try_from(index).unwrap_or(u32::MAX));
        if generics::declared_type_parameters(snapshot, id) > 0 && !generic.copies.contains_key(&id)
        {
            continue;
        }
        let here = node.origin.location;
        let emitted = program
            .funcs
            .iter()
            .any(|func| within(&here, &func.origin.location));
        // Refused itself, or declared inside something that was. The second is
        // what keeps this a question about *vanishing*: a function whose
        // enclosing declaration was refused had nothing emitted for it and no
        // caller that could reach it, which is not the failure this exists to
        // catch.
        //
        // It still catches that failure. A method of a class expression is the
        // case it was built for -- nothing walks a class expression at all --
        // and there the enclosing function lowers *successfully* while the
        // method disappears, so no refusal covers either.
        let refused = declarations
            .iter()
            .any(|(outer, refused)| *refused && within(outer, &here))
            // Or inside a refusal's own span. A module-scope statement is not a
            // declaration, so nothing above covers `const env = new Proxy({},
            // { get() {...} })` -- and the refusal for that statement does span
            // it, which is what makes this the same question and not a weaker
            // one.
            || diagnostics
                .iter()
                .any(|diagnostic| within(&diagnostic.primary, &here));
        if !emitted && !refused {
            // Named where it has one. A report that says only "a function
            // declaration" leaves the reader to find which of a file's
            // hundred it means -- and a *private* method is the case where
            // that matters most, because nothing else in the output mentions
            // it either: `EventTarget##dispatch` vanished and its two callers
            // cascaded off a primary that named nothing.
            let name = node
                .children
                .iter()
                .find_map(|child| {
                    let child = snapshot.nodes.get(child.0 as usize)?;
                    matches!(
                        child.kind,
                        NodeKind::Syntax(syntax::IDENTIFIER | syntax::PRIVATE_IDENTIFIER)
                    )
                    .then(|| {
                        child
                            .text
                            .as_ref()
                            .and_then(|text| text.as_utf8())
                            .map(str::to_owned)
                    })
                    .flatten()
                })
                .or_else(|| {
                    node.text
                        .as_ref()
                        .and_then(|text| text.as_utf8())
                        .map(str::to_owned)
                });
            missing.push((here, name));
        }
    }
    missing
}

/// Put every store and every edge back in agreement with the slot it fills.
///
/// Specialization narrows a slot and the value that fills it independently, and
/// until now nothing reconciled them: a field narrowed to `i32` was assigned a
/// `double`, an array of `double` was assigned an `i32`. The IR permitted it
/// because `verify::compatible` called any scalar compatible with any other --
/// and *that* was true only because C converts at an assignment without being
/// asked. The rule was a description of one backend, written into the
/// definition of a valid program.
///
/// Unconditional, not under `specialize_numbers`: a store that disagrees with
/// its slot is malformed however it came to be.
fn reconcile(program: &mut Program) -> usize {
    let returns: rustc_hash::FxHashMap<String, HirType> = program
        .funcs
        .iter()
        .map(|func| (func.name.clone(), func.return_type.clone()))
        .collect();
    let expected = signatures::expected(program);
    let Program {
        funcs,
        layouts,
        globals,
        ..
    } = program;
    funcs
        .iter_mut()
        .map(|func| specialize::reconcile_stores(func, layouts, globals, &returns, &expected))
        .sum()
}

/// Whether evaluating `op` may stop the program, so that it must be evaluated
/// where it stands even when nothing reads its value.
///
/// A checked element read is the one such operation that otherwise looks like
/// a computation: out of range it refuses at run time (C's `nts_check` and
/// `nts_view_check`, Wasm's named decline) rather than answering `undefined`,
/// and when it returns, its value is an element. So its value facts are the
/// element's, and the read itself is what stands for the out-of-range path: a
/// fold may drop its consumer (`xs[i] * 0`) but not the read, and dead-code
/// removal keeps it. A bounds proof clears `checked`, and with it this bounds
/// stop. An in-bounds slot may still be a hole: `holes::read_observations`
/// separately keeps those initialization observations through folding and DCE.
///
/// Marking the read's *value* as maybe-`NaN` instead kept the fold sound and
/// cost every integer read its integer arithmetic: `total + xs[k]` added in
/// doubles, 6.3x slower in Wasm's typed-array bench (2026-10-14).
///
/// **Not a read of a `void` element.** The stop exists because `undefined`,
/// the answer out of range, is not an element where the element type cannot
/// hold it -- and a `void` element *is* `undefined`, in range or out. So such a
/// read never needs to stop, and kept anyway it left `FormData`'s
/// `args[0] !== undefined` (`args: [] | [form: undefined]`) as a load of type
/// `void`, which LLVM does not assemble (17 runtime modules, 2026-10-15).
#[must_use]
pub fn may_stop(op: &Op) -> bool {
    matches!(
        op.kind,
        OpKind::ArrayGet { checked: true, .. } | OpKind::RecordSlot { checked: true, .. }
    ) && op.ty != HirType::Void
}

/// The class an operation makes an instance of: the one it allocates, a static
/// closure instance's, or a view's made as a class extending a typed array.
///
/// With the classes a host constructs (`Program::published_classes`) these
/// are the only instances of program layouts that exist at run time (see
/// [`described_classes`]), so reachability keeps a dispatch row only for a
/// layout one of these makes in a reached function (`reachable::dispatch`).
#[must_use]
pub fn made_class(op: &Op) -> Option<TypeId> {
    match (&op.kind, &op.ty) {
        (
            OpKind::ObjectNew { .. } | OpKind::ClosureStatic,
            HirType::Managed(ManagedType::Object(ty)),
        ) => Some(*ty),
        (OpKind::ViewOfClass { class, .. }, _) => Some(*class),
        _ => None,
    }
}

/// The types an operation uses by their descriptor: the one it allocates, a
/// static closure instance's, and every class an `instanceof` or an open
/// field's arms test against. A view of a class names no descriptor.
pub fn identity_uses(op: &Op) -> impl Iterator<Item = TypeId> + '_ {
    let made = match (&op.kind, &op.ty) {
        (
            OpKind::ObjectNew { .. } | OpKind::ClosureStatic,
            HirType::Managed(ManagedType::Object(ty)),
        ) => Some(*ty),
        _ => None,
    };
    let tested: &[TypeId] = match &op.kind {
        OpKind::InstanceOf { classes, .. } => classes,
        _ => &[],
    };
    let arms: &[FieldArm] = match &op.kind {
        OpKind::OpenFieldGet { arms, .. } | OpKind::OpenFieldSet { arms, .. } => arms,
        _ => &[],
    };
    made.into_iter()
        .chain(tested.iter().copied())
        .chain(arms.iter().map(|arm| arm.ty))
}

/// The classes whose descriptor an operation names: [`identity_uses`], and
/// the class a view of one makes.
///
/// With the classes a host constructs (`Program::published_classes`) these
/// are every layout a backend emits a descriptor for, and so every class an
/// object can be an instance of at run time: the runtime allocates only
/// descriptors of its own, and an error it raises is a sentinel the compiled
/// check turns into a `new RangeError(...)` here. The C backend emits exactly
/// these descriptors, and reachability keeps a class's printer only while one
/// can exist, since only a descriptor names it (`reachable::prune`).
pub fn described_classes(op: &Op) -> impl Iterator<Item = TypeId> + '_ {
    let viewed = match &op.kind {
        OpKind::ViewOfClass { class, .. } => Some(*class),
        _ => None,
    };
    identity_uses(op).chain(viewed)
}

pub fn prepare(
    snapshot: &SemanticSnapshot,
    backend: backend::Backend,
    entry_unwind: EntryUnwind,
) -> Result<Prepared, Unprepared> {
    prepare_with(snapshot, &Options::new(backend, entry_unwind))
}

/// Why [`prepare_with`] produced no program.
#[derive(Debug)]
pub enum Unprepared {
    /// The program breaks a rule nts adds to TypeScript's own
    /// ([`Prepared::rejected`]): compile errors, the program's to fix.
    Rejected(Vec<nts_diagnostics::Diagnostic>),
    /// The compiler produced HIR that doesn't verify: the compiler's to fix.
    Invalid(Vec<verify::Invalid>),
}

impl Unprepared {
    /// The reason, as a command prints it: each error a source line, or each
    /// verifier complaint.
    #[must_use]
    pub fn render(&self, sources: &[nts_diagnostics::SourceFile]) -> String {
        match self {
            Self::Rejected(errors) => {
                let mut locations = nts_diagnostics::SourceLocations::new(sources);
                let mut lines = Vec::new();
                for error in errors {
                    lines.push(locations.diagnostic_line(error));
                    for label in &error.labels {
                        lines.push(format!(
                            "  {}: {}",
                            locations.where_it_is(&label.location),
                            label.message
                        ));
                    }
                }
                lines.join("\n")
            }
            Self::Invalid(problems) => problems
                .iter()
                .map(|problem| format!("invalid HIR: {problem:?}"))
                .collect::<Vec<_>>()
                .join("\n"),
        }
    }
}

/// Which memory discipline the emitted code follows.
///
/// It decides what the compiler emits, not only what the runtime does with it:
/// reference counting's retains and releases are HIR operations, inserted
/// during preparation (`provide`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Memory {
    /// Allocate and never free: `hir::rc` inserts no retains or releases, and
    /// nothing collects. What `nts` builds unless `--rc` is passed; meant for
    /// bring-up, allocation testing and bounded-lifetime tools.
    #[default]
    NoGc,
    /// A managed host owns the heap (JVM or `WasmGC`). Logical layouts and
    /// semantic analyses remain; native frame placement, counting and
    /// `GObject` floating-reference sinks do not run.
    HostGc,
    /// Reference counting, with the cycle collector behind it: an
    /// object that could be in a cycle goes to a candidate buffer at a count of
    /// zero rather than being freed there, and collection runs once ten
    /// thousand roots have accumulated.
    ///
    /// That deferral reads as a leak in a program too short to reach the
    /// threshold — it is what made an async call look like it leaked a promise
    /// per `await`. Across twenty thousand calls the live count is flat.
    ReferenceCounting,
}

/// What happens after an uncaught throw leaves this product's compiled entries.
///
/// This is a product fact, independent of backend and reachability roots.
/// A standalone executable is Terminal. A library or Node addon is Resuming
/// because its host can hold a landing across a published call.
/// There is no default: every preparation must name its product's contract.
///
/// ```compile_fail
/// let entry_unwind = nts_core::hir::EntryUnwind::default();
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EntryUnwind {
    Terminal,
    Resuming,
}

/// What to compile, and how.
#[derive(Debug, Clone, Copy)]
pub struct Options<'a> {
    /// The backend this preparation serves.
    pub backend: backend::Backend,
    /// Whether an uncaught throw can leave a surviving host with the value.
    pub entry_unwind: EntryUnwind,
    /// The memory discipline. See [`Memory`].
    pub provider: Memory,
    /// Whether a callback returning to the program's foreign loop is a
    /// checkpoint: `nts_checkpoint_after_callbacks`, which the entry point of
    /// a program whose loop is `GLib`'s turns on. Decided once, by the loop
    /// host the build chose (`LoopHost::checkpoints_after_callbacks`), and
    /// read by [`native_callback::check`]: where it holds, a bridged `async`
    /// body may suspend, since its continuation runs at that checkpoint.
    pub callbacks_checkpoint: bool,
    /// Whether to prove numbers into integers. Off is not a supported way to
    /// build anything — it is how the benchmarks measure what the analysis is
    /// worth, by compiling one program both ways.
    pub specialize_numbers: bool,
    /// Where reachability starts. See [`reachable::Roots`]: an executable and a
    /// library have different public surfaces, so they keep different things.
    pub roots: reachable::Roots<'a>,
    /// The source files the project named as its roots, as `SourceFile::uri`.
    ///
    /// A different question from `roots`, and they are easy to confuse.
    /// `roots` is what reachability keeps; this is what the *addon publishes*,
    /// and a project can name one file whose exports are the surface while
    /// reachability keeps everything any export can call.
    ///
    /// Empty means the project named none -- a tsconfig with only `include` --
    /// and [`lower::public_api`] falls back to inferring it from the import
    /// graph, which cannot be done correctly and says so.
    pub entry_files: &'a [String],
    /// Bound foreign members, keyed by `(source, span end)`. Loaded by the
    /// driver from declaration-local `@ntsJvm` attributes in the snapshot.
    pub foreign: &'a runtime::ForeignTable,
    /// The C ABIs the native code is built for. A value stored into a written
    /// scalar kind must fit it on every one ([`native::Scalar::range_on`]):
    /// C's `long` is 32 bits on Windows and 64 elsewhere.
    pub targets: native::Targets,
    /// Which runtime helpers the backend provides, for a `typeof` of an
    /// intrinsic ([`features::Provided`]). Nothing, unless the driver says.
    pub provided: features::Provided,
    /// The longest string the program may build. Always the language's
    /// ([`string_limit::MAX_STRING_LENGTH`]) except in a backend's tests, which
    /// lower it to reach it in kilobytes; no build input sets it.
    pub string_limit: string_limit::StringLimit,
}

impl Options<'_> {
    /// Start a preparation for the named backend and product exit contract.
    /// Neither input has a default: a caller must not prepare JVM code as
    /// native code or a terminal product as a resuming one.
    ///
    /// ```compile_fail
    /// let options = nts_core::hir::Options::default();
    /// ```
    ///
    /// ```compile_fail
    /// use nts_core::hir::{Options, backend::Backend};
    /// let options = Options::new(Backend::C);
    /// ```
    #[must_use]
    pub fn new(backend: backend::Backend, entry_unwind: EntryUnwind) -> Self {
        Self {
            backend,
            entry_unwind,
            provider: Memory::NoGc,
            // No loop is known to checkpoint after a callback until a build
            // says whose loop the program runs.
            callbacks_checkpoint: false,
            specialize_numbers: true,
            // The safe choice when the product is unknown: a library may have
            // any export called from outside. An executable keeps more than it
            // needs until it says what it is.
            roots: reachable::Roots::EveryExport,
            // Nothing named, so the import graph is all there is. Every caller
            // that knows the tsconfig should say, and the ones that do not are
            // no worse off than before this existed.
            entry_files: &[],
            foreign: {
                static EMPTY: std::sync::OnceLock<runtime::ForeignTable> =
                    std::sync::OnceLock::new();
                EMPTY.get_or_init(rustc_hash::FxHashMap::default)
            },
            // The host, until a build names its targets.
            targets: native::Targets::only(HOST),
            provided: features::Provided::Nothing,
            string_limit: string_limit::StringLimit::default(),
        }
    }
}

/// The C ABI of the machine the compiler runs on: what a build targets unless
/// it names its targets.
pub const HOST: native::NativeAbi = if cfg!(windows) {
    native::NativeAbi::LLP64
} else if cfg!(all(
    target_arch = "aarch64",
    any(target_os = "linux", target_os = "android")
)) {
    native::NativeAbi::LP64_UNSIGNED_CHAR
} else {
    native::NativeAbi::LP64
};

/// The choices made after raw lowering, separately for each emitted program.
///
/// Entry source files and foreign bindings belong to [`RawProgram::lower`].
/// They cannot be replaced while preparing a branch of that raw program.
#[derive(Debug, Clone, Copy)]
pub struct PreparationOptions<'a> {
    /// [`Options::backend`].
    pub backend: backend::Backend,
    /// [`Options::entry_unwind`].
    pub entry_unwind: EntryUnwind,
    pub provider: Memory,
    pub callbacks_checkpoint: bool,
    pub specialize_numbers: bool,
    pub roots: reachable::Roots<'a>,
    pub targets: native::Targets,
    /// [`Options::provided`].
    pub provided: features::Provided,
}

impl PreparationOptions<'_> {
    /// Start a branch for the named backend and product exit contract. Like
    /// [`Options::new`], neither input is implicit.
    ///
    /// ```compile_fail
    /// let options = nts_core::hir::PreparationOptions::default();
    /// ```
    ///
    /// ```compile_fail
    /// use nts_core::hir::{PreparationOptions, backend::Backend};
    /// let options = PreparationOptions::new(Backend::C);
    /// ```
    #[must_use]
    pub fn new(backend: backend::Backend, entry_unwind: EntryUnwind) -> Self {
        Self::from(&Options::new(backend, entry_unwind))
    }

    /// Whether the backend's tables answer a key's entry: as the backend said,
    /// or else as the provider answers -- the C runtime's tables do, a host's
    /// heap's do not.
    #[must_use]
    pub fn table_entries(&self) -> bool {
        self.backend
            .table_entries()
            .unwrap_or(self.provider != Memory::HostGc)
    }
}

impl<'a> From<&Options<'a>> for PreparationOptions<'a> {
    fn from(options: &Options<'a>) -> Self {
        Self {
            backend: options.backend,
            entry_unwind: options.entry_unwind,
            provider: options.provider,
            callbacks_checkpoint: options.callbacks_checkpoint,
            specialize_numbers: options.specialize_numbers,
            roots: options.roots,
            targets: options.targets,
            provided: options.provided,
        }
    }
}

/// One program lowered once, before any provider or target-dependent pass.
///
/// A branch always starts here, never from another backend's prepared program.
/// The private state also keeps the foreign table paired with the lowering
/// that consumed it. Single-backend callers consume this without cloning.
#[derive(Debug, Clone)]
pub struct RawProgram<'snapshot> {
    lowered: lower::Lowered,
    source: LoweringSource<'snapshot>,
}

/// Frontend-owned inputs that can capture a fresh snapshot after a refusal.
pub trait ReplayCapture: std::fmt::Debug + Sync {
    /// Capture the project again using the original frontend configuration.
    fn recapture(&self) -> Option<SemanticSnapshot>;
}

/// Why a collector failure could not be replayed for attribution.
const REPLAY_WITHOUT_INPUTS: &str = "replay refused: hand-lowered HIR has no lowering inputs";
const REPLAY_NOT_RECAPTURED: &str = "replay refused: the frontend did not recapture the project";
const REPLAY_UNCOUNTED: &str = "replay refused: lowering inputs are kept only under counting";

#[derive(Debug, Clone)]
enum ReplayInput<'snapshot> {
    Borrowed(&'snapshot SemanticSnapshot),
    Capture(&'snapshot dyn ReplayCapture),
    /// HIR lowered by hand ([`RawProgram::from_lowered`]): nothing to replay.
    Unavailable,
}

#[derive(Debug, Clone)]
struct LoweringSource<'snapshot> {
    snapshot: ReplayInput<'snapshot>,
    entry_files: Vec<String>,
    foreign: runtime::ForeignTable,
    limit: string_limit::StringLimit,
}

impl LoweringSource<'_> {
    fn lower(&self, snapshot: &SemanticSnapshot) -> lower::Lowered {
        lower::lower_within(snapshot, &self.entry_files, &self.foreign, self.limit)
    }

    fn relower(&self) -> Result<lower::Lowered, &'static str> {
        match self.snapshot {
            ReplayInput::Borrowed(snapshot) => Ok(self.lower(snapshot)),
            ReplayInput::Capture(frontend) => frontend
                .recapture()
                .map(|snapshot| self.lower(&snapshot))
                .ok_or(REPLAY_NOT_RECAPTURED),
            ReplayInput::Unavailable => Err(REPLAY_WITHOUT_INPUTS),
        }
    }
}

impl<'snapshot> RawProgram<'snapshot> {
    #[must_use]
    pub fn lower(
        snapshot: &'snapshot SemanticSnapshot,
        entry_files: &[String],
        foreign: &runtime::ForeignTable,
    ) -> Self {
        Self::lower_within(
            snapshot,
            entry_files,
            foreign,
            string_limit::StringLimit::default(),
        )
    }

    /// As [`Self::lower`], for a program built for `limit`
    /// ([`Options::string_limit`]).
    #[must_use]
    pub fn lower_within(
        snapshot: &'snapshot SemanticSnapshot,
        entry_files: &[String],
        foreign: &runtime::ForeignTable,
        limit: string_limit::StringLimit,
    ) -> Self {
        Self::from_source(
            snapshot,
            LoweringSource {
                snapshot: ReplayInput::Borrowed(snapshot),
                entry_files: entry_files.to_vec(),
                foreign: foreign.clone(),
                limit,
            },
        )
    }

    /// Keep a frontend capture capability for attribution after a descriptor
    /// refusal. The initial snapshot can be released as soon as lowering ends.
    #[must_use]
    pub fn lower_with_capture(
        snapshot: &SemanticSnapshot,
        entry_files: Vec<String>,
        foreign: runtime::ForeignTable,
        frontend: &'snapshot dyn ReplayCapture,
    ) -> Self {
        Self::from_source(
            snapshot,
            LoweringSource {
                snapshot: ReplayInput::Capture(frontend),
                entry_files,
                foreign,
                limit: string_limit::StringLimit::default(),
            },
        )
    }

    /// Pair already lowered HIR with the foreign declarations it used. Such
    /// a program has no lowering inputs, so a collector failure in it cannot
    /// be replayed for attribution.
    #[must_use]
    pub fn from_lowered(lowered: lower::Lowered, foreign: &runtime::ForeignTable) -> Self {
        Self {
            lowered,
            source: LoweringSource {
                snapshot: ReplayInput::Unavailable,
                entry_files: Vec::new(),
                foreign: foreign.clone(),
                limit: string_limit::StringLimit::default(),
            },
        }
    }

    fn from_source(snapshot: &SemanticSnapshot, source: LoweringSource<'snapshot>) -> Self {
        let lowered = source.lower(snapshot);
        Self { lowered, source }
    }

    fn prepare_observing(
        self,
        options: &PreparationOptions<'_>,
        observation: MemoryObservation,
    ) -> Prepared {
        prepare_lowered(self.lowered, self.source, options, observation)
    }

    /// The pkg-config packages of the binding modules the program holds a
    /// declaration from, known before it is prepared: a build resolves them
    /// first, since what they link -- `GLib`'s loop -- is a preparation
    /// option.
    #[must_use]
    pub fn native_packages(&self) -> &[NativePackage] {
        &self.lowered.program.native_packages
    }

    /// Keep of each source provider what `roots` reach, which preparation does
    /// first ([`linked_sources`]): the raw program is then the application's
    /// and what it uses, with no refusal in a library body it never enters.
    pub fn settle_linked_sources(&mut self, roots: reachable::Roots<'_>) {
        linked_sources::settle(&mut self.lowered, roots);
    }

    /// Inspect raw lowering before transferring it to preparation.
    #[must_use]
    pub fn lowered(&self) -> &lower::Lowered {
        &self.lowered
    }

    /// Prepare an independent copy, leaving the raw program pristine.
    ///
    /// # Errors
    /// As [`prepare_with`].
    pub fn prepare(&self, options: &PreparationOptions<'_>) -> Result<Prepared, Unprepared> {
        self.clone().into_prepared(options)
    }

    /// Prepare the final branch, transferring ownership instead of cloning.
    ///
    /// # Errors
    /// As [`prepare_with`].
    pub fn into_prepared(self, options: &PreparationOptions<'_>) -> Result<Prepared, Unprepared> {
        finish_preparation(self.into_unverified(options))
    }

    #[must_use]
    pub fn into_unverified(self, options: &PreparationOptions<'_>) -> Prepared {
        self.prepare_observing(options, MemoryObservation::Off)
    }

    /// Prepare with observational memory diagnostics for a reader or test.
    /// The report is detached before native placement mutates the program;
    /// requesting it changes no allocation, counting or emission decision.
    /// Host-managed preparation has no native placement report.
    #[must_use]
    pub fn into_unverified_with_memory(self, options: &PreparationOptions<'_>) -> Prepared {
        self.prepare_observing(options, MemoryObservation::Report)
    }

    /// Observe every collection allocation on the usual pre-counting revision.
    #[must_use]
    pub fn into_unverified_with_contents(self, options: &PreparationOptions<'_>) -> Prepared {
        self.prepare_observing(options, MemoryObservation::Contents)
    }

    /// Prepare a native census emission with the usual verification.
    ///
    /// # Errors
    /// As [`Self::into_prepared`].
    pub fn into_prepared_for_census(
        self,
        options: &PreparationOptions<'_>,
    ) -> Result<Prepared, Unprepared> {
        finish_preparation(self.prepare_observing(options, MemoryObservation::Emission))
    }
}

/// As [`prepare`], with specialization optional.
///
/// Turning it off is not a supported way to build anything — it is how the
/// benchmarks measure what specialization is worth, by compiling one program
/// both ways and running both.
///
/// # Errors
///
/// As [`prepare`].
pub fn prepare_with(
    snapshot: &SemanticSnapshot,
    options: &Options<'_>,
) -> Result<Prepared, Unprepared> {
    RawProgram::lower_within(
        snapshot,
        options.entry_files,
        options.foreign,
        options.string_limit,
    )
    .into_prepared(&PreparationOptions::from(options))
}

impl Prepared {
    /// Check the finished program without consuming the program a listing shows.
    ///
    /// # Errors
    /// Returns the same governed rejection or verifier complaints as
    /// [`prepare_with`], with rejections taking precedence over invalid HIR.
    pub fn check(&self) -> Result<(), Unprepared> {
        if !self.rejected.is_empty() {
            return Err(Unprepared::Rejected(self.rejected.clone()));
        }
        // A malformed program is named for its shape first: an untested
        // refusal in it may be a consequence.
        verify::verify(&self.program).map_err(Unprepared::Invalid)?;
        if let Some(failure) = &self.collector_descriptor_failure {
            return Err(Unprepared::Invalid(vec![failure.clone()]));
        }
        let unresolved = claims::unresolved(&self.program);
        if !unresolved.is_empty() {
            return Err(Unprepared::Invalid(unresolved));
        }
        if self.untested.is_empty() {
            Ok(())
        } else {
            Err(Unprepared::Invalid(self.untested.clone()))
        }
    }
}

fn finish_preparation(prepared: Prepared) -> Result<Prepared, Unprepared> {
    prepared.check()?;
    Ok(prepared)
}

/// Everything `prepare_with` does, without the final check that it worked.
///
/// Exists so that an invalid program can be *read*. A verifier that returns only
/// a list of complaints is a poor debugging tool, because the thing worth
/// looking at is the program the complaints are about. Nothing that emits code
/// Refuse every function that calls a function which was refused.
///
/// A refusal removes one function and leaves its callers behind, each holding a
/// `Callee::Direct` naming something that is not there. That reaches the backend
/// as a call to an undeclared function, which is C that does not compile — a
/// *worse* outcome than the refusal that caused it, because the diagnostic
/// explains a construct nobody can find in the program that failed to build.
///
/// Are We Fast Yet's `storage` found it: the benchmark's method is refused for
/// a recursive array type, and the entry point that calls it was emitted
/// anyway.
///
/// A fixpoint, because dropping a caller orphans *its* callers. Only
/// `Callee::Direct` matters: an external callee is a runtime helper and is
/// declared in the header, and a dispatch already tolerates a hole — the tables
/// emit a null where an implementation is missing, which is the same thing this
/// does for the other kind of call.
/// Remove class ids from an [`OpKind::InstanceOf`] that no layout claims.
///
/// A comparison is against a *descriptor*, and a type with no layout has none —
/// so it names no object that can exist and contributes no test.
///
/// The lowering cannot filter these itself: `"k" in value` over an `object`
/// asks every object type in the snapshot whether it declares `k`, and most of
/// a snapshot's types are never built. Layouts are collected as functions are
/// lowered, so the complete set exists only here.
///
/// It matters because the two backends disagreed about an id with no layout.
/// The C emitter resolves each to a layout and silently drops the misses; the
/// JVM emitter refuses — `NTS4001 an instanceof against an unknown class` —
/// which is the better behaviour and which turned a working program on one lane
/// into a declined one on the other. Filtering here means neither has to have
/// an opinion, and the silent drop becomes unreachable rather than load-bearing.
fn drop_classes_without_layouts(program: &mut Program) {
    // A view class has a descriptor and no layout: its storage is the view's.
    let known: rustc_hash::FxHashSet<ClassId> = program
        .layouts
        .iter()
        .flat_map(|layout| layout.types.iter().copied())
        .chain(program.view_classes.iter().map(|view| view.class))
        .collect();
    for func in &mut program.funcs {
        for op in &mut func.values {
            if let OpKind::InstanceOf { classes, .. } = &mut op.kind {
                classes.retain(|class| known.contains(class));
            }
        }
    }
}

/// Turn the precisely typed reads of literal-null globals into constants
/// once module evaluation has survived preparation. Host refusal checks and
/// the cascades from unwritten globals can themselves cut an initializer.
fn materialize_null_globals(lowered: &mut lower::Lowered) {
    if lowered.null_globals.is_empty() {
        return;
    }
    loop {
        let unset = Unset::of(lowered, &Bindings::default());
        let has_unwritten_read = lowered.program.funcs.iter().any(|func| {
            func.blocks
                .iter()
                .flat_map(|block| &block.ops)
                .map(|&value| func.value(value))
                .any(|op| {
                    matches!(op.kind, OpKind::GlobalGet(global)
                    if lowered.null_globals.contains_key(&global)
                        && unset.reads(&func.name, global, &op.origin))
                })
        });
        if !has_unwritten_read {
            break;
        }
        drop_readers_of_unwritten_globals(lowered);
    }
    for func in &mut lowered.program.funcs {
        for op in &mut func.values {
            if matches!(op.kind, OpKind::GlobalGet(global) if lowered.null_globals.contains_key(&global))
            {
                op.kind = OpKind::ConstNull;
            }
        }
        for block in &mut func.blocks {
            block.ops.retain(|value| {
                !matches!(func.values[value.0 as usize].kind, OpKind::GlobalSet { global, .. }
                    if lowered.null_globals.get(&global) == Some(&false))
            });
        }
    }
}

/// A module initializer that was refused leaves every deferred global unwritten,
/// and every function that reads one is reading something no code assigned.
///
/// The lowering already says this happens, and says it as though it were
/// survivable:
///
/// > module evaluation, which the refusal above loses in full and so will not
/// > run; the program still builds, and every module-scope value it would have
/// > computed stays at its static initializer
///
/// "The program still builds" is true and is the problem. `const delimiter =
/// "-"` at its static initializer is a **null pointer**, and node's `punycode`
/// compiled, linked, loaded, published its whole public surface, and then
/// segfaulted inside `nts_concat` on the first call that touched a string --
/// `encode('')` and `toUnicode('example.com')` worked, because those are the
/// two paths that return before reading one.
///
/// This is record 0194 one layer up, and the same sentence applies: a refusal
/// that leaves its readers behind is not a refusal. `drop_callers_of_refused`
/// covers a call to a function that is not there; nothing covered a read of a
/// value that was never written.
///
/// Only *deferred* globals. `let x: number;` sits at zero because that is what
/// the source asked for, and reading it is correct.
/// The module-scope bindings evaluation does not assign: a deferred global no
/// evaluation function stores, and every global a skipped or cut statement
/// would have assigned ([`lower::Lowered::stale_globals`]).
fn unwritten_globals(lowered: &lower::Lowered) -> rustc_hash::FxHashSet<u32> {
    let written: rustc_hash::FxHashSet<u32> = lowered
        .program
        .funcs
        .iter()
        .filter(|func| lower::evaluates_module_scope(&func.name))
        .flat_map(|func| {
            func.blocks
                .iter()
                .flat_map(|block| block.ops.iter())
                .filter_map(|value| match func.values[value.0 as usize].kind {
                    OpKind::GlobalSet { global, .. } => Some(global),
                    _ => None,
                })
        })
        .collect();
    lowered
        .program
        .globals
        .iter()
        .enumerate()
        .filter(|(_, global)| global.deferred)
        .map(|(at, _)| u32::try_from(at).unwrap_or(u32::MAX))
        .filter(|at| !written.contains(at))
        // And every global a skipped statement would have assigned, written
        // elsewhere or not: see `Lowered::stale_globals`.
        .chain(lowered.stale_globals.keys().copied())
        .collect()
}

fn drop_readers_of_unwritten_globals(lowered: &mut lower::Lowered) {
    // What the surviving initializer actually assigns, rather than whether
    // there is one at all.
    //
    // This used to return early the moment `module#init` was present, because
    // the initializer was all-or-nothing: either every deferred global was
    // written or none was. `excise_from_initializer` makes it neither, and the
    // early return would then let a function read a global whose statement was
    // cut -- which is a *wrong answer* rather than a missing one, since the
    // slot holds its zero and the program runs.
    //
    // The two old behaviours are still the two ends of this: no initializer
    // means nothing is written and every deferred global is unwritten, and a
    // complete one writes them all and leaves this empty.
    //
    // **Every function that is module evaluation**, not `module#init` alone: a
    // module only `import()` reaches is evaluated by its own `#evaluate`, which
    // writes its globals as `module#init` writes the eager ones. Asked of
    // `module#init` only, every read of a lazy module's `const` was refused as a
    // read of a global nothing writes.
    //
    // **Until no read of an unset binding is left.** Refusing a reader can lose
    // evaluation another assignment, so `all_unset` follows that first, and the
    // passes below normally run once on its answer.
    let mut unset = Bindings::default();
    loop {
        unset.extend(unset_bindings::all_unset(lowered));
        cut_reads_in_evaluation(lowered, &unset);
        unset.assigned_nowhere.extend(unwritten_globals(lowered));
        refuse_readers(lowered, &unset);
        // A function dropped here may have been the only caller of another,
        // which `drop_callers_of_refused` settles -- and it runs whether or not
        // anything was dropped.
        drop_callers_of_refused(lowered);
        if unwritten_globals(lowered).is_subset(&unset.assigned_nowhere)
            && !Unset::of(lowered, &unset).read_in_a_function(lowered)
        {
            return;
        }
    }
}

/// Module evaluation's own reads, cut with their statements: a statement
/// reading a binding evaluation does not assign runs on its zero, and `const
/// label = made.label` after a cut `const made = make()` was a SIGSEGV while the
/// module loaded. Each round cuts what reads the last round's losses; it ends
/// when the initializer holds no such read, or when one decides control flow
/// and `excise_from_initializer` declines -- and then [`refuse_readers`] refuses
/// module evaluation whole, loudly.
fn cut_reads_in_evaluation(lowered: &mut lower::Lowered, more: &Bindings) {
    loop {
        let unset = Unset::of(lowered, more);
        let reads = !unset.is_empty()
            && lowered
                .program
                .funcs
                .iter()
                .find(|func| func.name == lower::MODULE_INIT)
                .is_some_and(|init| unset.read_in(init).is_some());
        if !reads {
            return;
        }
        let present = present_names(lowered);
        let uncallable = uncallable_closures(lowered, &present);
        if !excise_from_initializer(lowered, &present, &uncallable, &unset) {
            return;
        }
    }
}

/// Refuse every function that reads a binding evaluation does not assign.
fn refuse_readers(lowered: &mut lower::Lowered, more: &Bindings) {
    let unset = Unset::of(lowered, more);
    if unset.is_empty() {
        return;
    }
    let mut refused = Vec::new();
    for func in &lowered.program.funcs {
        // Module evaluation included: its own reads were cut with their
        // statements above, so one still here is a read excision declined to
        // cut, or one in a lazily evaluated module's `#evaluate`, and either
        // would run on a zero. That was an exemption once, and the SIGSEGV
        // above is what it bought.
        //
        // Over the ops the blocks still hold, as `drop_callers_of_refused`
        // scans: an excised read stays in `func.values` and is in no block, so
        // it cannot run.
        if let Some((at, origin)) = unset.read_in(func) {
            refused.push((func.name.clone(), at, origin));
        }
    }
    let mut gone = rustc_hash::FxHashSet::default();
    for (name, at, origin) in refused {
        let global = &lowered.program.globals[at as usize];
        // **"See the refusal above that says which" was a claim about the output,
        // and it was false in every case that reaches here.** The React lane's
        // module-scope capture reports ``Closure0#call ... reads `label`, whose
        // initializer was not compiled -- see the refusal above that says which``
        // with no refusal above it, and sends the reader hunting for a line that
        // does not exist. Same family as `51b5d5414`, where "which this backend
        // refused above" was said of a member nothing had refused.
        //
        // **The clause is removed rather than made conditional, because the case it
        // described cannot arrive here.** A global whose initializer was *refused*
        // never reaches this pass: it is reported at the declaration instead ("a
        // module-scope variable whose initializer was refused above"), and its
        // readers are dropped by that. What reaches here is the other thing -- a
        // store that lowering silently never emitted -- and for that, by
        // construction, there is no refusal to point at. A conditional pointer
        // would have been a branch with no witness, which reads as protection.
        //
        // Zero occurrences across `runtime/node` and `runtime/web-platform`, so the
        // population is the shape React found and whatever shares it.
        let why = if unset.holds_a_refused_function(at) {
            format!(
                "it reads `{}`, which holds a function that was refused",
                global.name
            )
        } else if lowered.stale_globals.contains_key(&at) {
            format!(
                "it reads `{}`, which a module statement evaluation skips would have assigned",
                global.name
            )
        } else {
            format!(
                "it reads `{}`, whose initializer was not compiled",
                global.name
            )
        };
        let diagnostic = nts_diagnostics::Diagnostic::error(
            "NTS1003",
            format!("`{name}` cannot be compiled because {why}"),
            origin.location,
        );
        if lower::evaluates_module_scope(&name) {
            lowered.cut_module_evaluation(diagnostic);
        } else {
            lowered.diagnostics.push(diagnostic);
        }
        lowered
            .program
            .uncompiled
            .push(crate::hir::Uncompiled::refused(name.clone(), why));
        gone.insert(name);
    }
    held_functions::drop_bodies(lowered, &gone);
}

/// Everything that has to happen to a freshly lowered program before any
/// analysis reads it, in the one order that works.
///
/// Each step's reason is local and they compound, which is why they are here
/// together rather than scattered up the pipeline.
/// Put every layout's base fields first, and move every field access with them.
///
/// The list arrives in the checker's flattened order, and that order was
/// believed to be base-first. It is not guaranteed to be. In the one program
/// where `net` and `fs` meet, `Readable` came back with its own
/// `_readableState` **ahead of** the `EventEmitter` fields it inherits, while
/// `Duplex` and `ReadStream`, which extend it, came back with the inherited
/// ones first. Both are consistent flattenings of one hierarchy and only one is
/// a layout; `verify` said `BrokenBase` and the module could not be emitted.
///
/// # Why the reorder is not the hard part
///
/// `OpKind::FieldGet { field: u32 }` is an **index**. Reordering fields without
/// remapping it leaves every access in the program pointing at whatever now
/// occupies that position — silently, because an index still in range still
/// loads something. Record 0199 measured four attempts at this and all four
/// cost about a thousand refusals; the first three shared a call to
/// `layout_of` during construction, which *creates* layouts and changes the
/// order `collect_layouts` merges in, and the fourth was this, unmapped.
///
/// So the two halves are one pass: compute the permutation, apply it, and
/// rewrite every access through the layout its object's type names. An access
/// typed against a base keeps using the base's index, which stays valid on a
/// subclass exactly because both were reordered against the same prefix.
///
/// To a fixed point, because a chain settles from the top: reordering `Duplex`
/// against a `Readable` that has not moved yet arranges it against the wrong
/// prefix.
fn put_bases_first(program: &mut Program) {
    let moved = reorder_to_base_first(program);
    if moved.iter().all(|map| {
        map.iter()
            .enumerate()
            .all(|(at, to)| u32::try_from(at).unwrap_or(u32::MAX) == *to)
    }) {
        return;
    }
    remap_field_accesses(program, &moved);
}

/// Move each layout's fields into base-first order, returning old-to-new index
/// maps.
///
/// To a fixed point, because a chain settles from the top: reordering `Duplex`
/// against a `Readable` that has not moved yet arranges it against the wrong
/// prefix.
fn reorder_to_base_first(program: &mut Program) -> Vec<Vec<u32>> {
    let mut moved: Vec<Vec<u32>> = program
        .layouts
        .iter()
        .map(|layout| (0..u32::try_from(layout.fields.len()).unwrap_or(0)).collect())
        .collect();
    for _ in 0..program.layouts.len().min(64) {
        let mut changed = false;
        // By index rather than by iterator: the body reads one layout, writes
        // another, and indexes `moved` alongside, so nothing here can hold a
        // borrow across the write.
        #[allow(clippy::needless_range_loop)]
        for index in 0..moved.len() {
            let Some(at) = program.base_layout(&program.layouts[index]) else {
                continue;
            };
            if at == index {
                continue;
            }
            let order: Vec<(PropertyKey, Option<TypeId>)> = program.layouts[at]
                .fields
                .iter()
                .map(|field| (field.name.clone(), field.declared_by))
                .collect();
            let positions = base_first_positions(&program.layouts[index].fields, &order);
            if positions.iter().enumerate().all(|(to, from)| to == *from) {
                continue;
            }
            changed = true;
            let fields = &mut program.layouts[index].fields;
            let mut held: Vec<Option<Field>> = fields.drain(..).map(Some).collect();
            for from in &positions {
                if let Some(field) = held[*from].take() {
                    fields.push(field);
                }
            }
            // Composed with what this layout has already moved through, so a
            // second round does not lose the first.
            let mut round = vec![0u32; positions.len()];
            for (to, from) in positions.iter().enumerate() {
                round[*from] = u32::try_from(to).unwrap_or(0);
            }
            moved[index] = moved[index]
                .iter()
                .map(|old| round.get(*old as usize).copied().unwrap_or(*old))
                .collect();
        }
        if !changed {
            break;
        }
    }
    moved
}

impl Field {
    /// Whether two records name the same member.
    ///
    /// **The name, and the declaring class only where the name is a `#` one.**
    /// A public `a` is the same property wherever it is declared -- that is what
    /// makes `class Derived extends Base { override readonly a = "4" }` one slot
    /// -- and a `#a` is a different field in every class that writes it.
    ///
    /// Consulting `declared_by` for a public field looks more precise and is
    /// wrong, because **structurally identical classes share one layout**.
    /// `class NoModifier { a = "1" }` and `class TwoBase { a: string = "x" }`
    /// are one `Layout` under the first one's name, so the record a derived
    /// class inherits names a class the shared layout does not, and every such
    /// class failed `check_layouts` with `BrokenBase`. Caught by
    /// `tests/programs/modifiers-on-a-field`, which is a fixture about something else
    /// entirely and the only one in the tree with that shape.
    #[must_use]
    pub fn names_the_same_member(&self, other: &Self) -> bool {
        self.name == other.name
            && (!matches!(self.name, PropertyKey::Private(_))
                || self.declared_by == other.declared_by)
    }
}

/// Where each field should come from, so that `order`'s fields lead.
///
/// A field the base has and this layout does not is skipped rather than
/// invented: a base with a field its subclass lacks is a different defect and
/// not one to paper over here. Everything the base does not name keeps its
/// relative order behind those that it does.
///
/// **Keyed on name *and* declaring class**, because a name alone does not
/// identify a field. `class Derived extends Base` where both declare `#count`
/// puts two `#count` fields in the derived layout, and matching the base's by
/// name finds whichever comes first -- hoisting the *derived's* field to the
/// base's slot, so a method of the base writes the derived's counter and the
/// two classes share one again. That is the defect [`Field::declared_by`]
/// exists to settle, and this is the pass that would otherwise undo it.
fn base_first_positions(fields: &[Field], order: &[(PropertyKey, Option<TypeId>)]) -> Vec<usize> {
    let mut taken = vec![false; fields.len()];
    let mut positions: Vec<usize> = Vec::with_capacity(fields.len());
    for (wanted, from) in order {
        // See `Field::names_the_same_member`, which this is the by-parts form
        // of: the base's fields arrive as a name and a declaring class rather
        // than as records, because the two layouts cannot be borrowed at once.
        let is_the_inherited_copy = |field: &Field| {
            field.name == *wanted
                && (!matches!(wanted, PropertyKey::Private(_)) || field.declared_by == *from)
        };
        if let Some(found) = fields
            .iter()
            .enumerate()
            .position(|(at, field)| !taken[at] && is_the_inherited_copy(field))
        {
            taken[found] = true;
            positions.push(found);
        }
    }
    for (at, used) in taken.iter().enumerate() {
        if !used {
            positions.push(at);
        }
    }
    positions
}

/// Where a reorder moved the index (or indices) one op reads at.
enum Moved {
    One(u32),
    Each(Vec<u32>),
}

/// Rewrite every field access through the layout its object's type names.
///
/// `OpKind::FieldGet { field: u32 }` is an index, so a reorder without this
/// leaves every access pointing at whatever now occupies that position --
/// silently, because an index still in range still loads something.
///
/// An access typed against a *base* keeps using the base's index, which stays
/// valid on a subclass exactly because both were reordered against the same
/// prefix.
///
/// # **Nothing in this project reaches it, measured 2026-09-25**
///
/// Counted by instrumenting the permutation and asking how many layouts it
/// actually moves: **zero** across `runtime/node`, zero across
/// `runtime/web-platform`, and zero across every `tests/programs/` project. The
/// checker already lists a class's inherited members before its own, so
/// [`put_bases_first`] computes the identity permutation and this rewrites
/// nothing.
///
/// That is a fact about the *checker's* order and not about the pass, which is
/// why the pass stays: `docs/records/notebooks/node-ledger.md` records the pre-switch tsgo listing a
/// type's own members before its inherited ones for an **interface**, so
/// `interface Wide extends Narrow` is not laid out with `Narrow` as a prefix --
/// and classes escape that only because their instance type arrives the other
/// way round. Record 0199 is what a base-first layout cost to get right, "four
/// attempts, about a thousand refusals", so nothing here is an argument for
/// removing it.
///
/// What it does mean: **the arms below are guards on a guard**, and the unit test
/// `a_reorder_moves_every_arm_of_an_open_read` is the only thing that exercises
/// any of this. It hand-builds a non-identity permutation for exactly that
/// reason, and it is where a future change that makes reorders real will be
/// caught -- rather than in a program, silently, by an index still in range.
fn remap_field_accesses(program: &mut Program, moved: &[Vec<u32>]) {
    // **An op keyed on its operand's type, and an op keyed on its arms.** A
    // `FieldGet` names the type it reads through; a shared or open read's operand
    // is *erased* and names nothing, so its layouts come from the arms instead.
    // Missing that is how a reorder can leave an erased read pointing at whatever
    // now occupies the slot -- silently, because an index still in range still
    // loads something.
    let where_of = |ty: TypeId| {
        program
            .layouts
            .iter()
            .position(|candidate| candidate.types.contains(&ty))
    };
    let mut edits: Vec<(usize, usize, Moved)> = Vec::new();
    for (at, func) in program.funcs.iter().enumerate() {
        for (index, op) in func.values.iter().enumerate() {
            match &op.kind {
                OpKind::FieldGet { object, field } | OpKind::FieldSet { object, field, .. } => {
                    let HirType::Managed(ManagedType::Object(ty)) =
                        func.values[object.0 as usize].ty
                    else {
                        continue;
                    };
                    let Some(to) =
                        where_of(ty).and_then(|at| moved[at].get(*field as usize).copied())
                    else {
                        continue;
                    };
                    if to != *field {
                        edits.push((at, index, Moved::One(to)));
                    }
                }
                // Every arm agrees about this index by the op's precondition, so
                // they must still agree *after* the reorder -- and a reorder is
                // per layout, so it can move one arm and not another and quietly
                // falsify that. When they disagree the op is left alone and the
                // backend's own check is what says so, exactly as `fields::narrow`
                // does for the same reason.
                //
                // **I could not produce a program that reaches this.** Every
                // union fixture here reads a field the reorder leaves where it
                // was. It stays because what it guards is a *precondition*, and
                // because `OpenFieldGet` below -- whose arms disagree by
                // construction -- reaches the same machinery and cannot rely on
                // the coincidence.
                OpKind::SharedFieldGet { arms, field, .. } => {
                    let mut agreed = None;
                    let mut all = true;
                    for arm in arms {
                        match where_of(*arm).and_then(|at| moved[at].get(*field as usize).copied())
                        {
                            Some(to) if agreed.is_none_or(|seen| seen == to) => agreed = Some(to),
                            _ => all = false,
                        }
                    }
                    match agreed {
                        Some(to) if all && to != *field => {
                            edits.push((at, index, Moved::One(to)));
                        }
                        _ => {}
                    }
                }
                // Per arm, because the arms are *allowed* to disagree here --
                // that is the op. Every arm must still resolve, or the rewrite
                // would leave some arms moved and some not, which is worse than
                // leaving all of them.
                OpKind::OpenFieldGet { arms, .. } | OpKind::OpenFieldSet { arms, .. } => {
                    let mut each = Vec::with_capacity(arms.len());
                    for arm in arms {
                        let Some(to) = where_of(arm.ty)
                            .and_then(|at| moved[at].get(arm.field as usize).copied())
                        else {
                            each.clear();
                            break;
                        };
                        each.push(to);
                    }
                    if !each.is_empty() && each.iter().zip(arms).any(|(to, arm)| *to != arm.field) {
                        edits.push((at, index, Moved::Each(each)));
                    }
                }
                _ => {}
            }
        }
    }
    for (func, index, to) in edits {
        match (&mut program.funcs[func].values[index].kind, to) {
            (
                OpKind::FieldGet { field, .. }
                | OpKind::FieldSet { field, .. }
                | OpKind::SharedFieldGet { field, .. },
                Moved::One(to),
            ) => *field = to,
            (
                OpKind::OpenFieldGet { arms, .. } | OpKind::OpenFieldSet { arms, .. },
                Moved::Each(each),
            ) => {
                for (arm, to) in arms.iter_mut().zip(each) {
                    arm.field = to;
                }
            }
            _ => {}
        }
    }
}

/// Give a class token the signature layout it is stored into, where there is
/// exactly one.
///
/// `Ctor_Other` is an empty layout with no base, and storing it where a
/// `Fn3__1` is declared is a decline on the JVM -- `storing a Ctor_Other where
/// a Fn3__1 is declared, and the first does not extend the second here`. It is
/// the last example that backend disagrees on.
///
/// # This is not the edge that was built and reverted
///
/// `lower::token_base` gives a token the base of its **own** `typeof`, which is
/// the right relation when the program declares that type: `typeof Message` is
/// `Fn3__1`, so `Ctor_Message` extends it and a store into `Server.#Message`
/// verifies. A second attempt extended that to the other token and was reverted
/// on 2026-09-10, because `typeof Other` names a *different* signature -- it
/// would have produced `Ctor_Other extends Fn3__6` against a slot wanting
/// `Fn3__1`, and the declines did not move.
///
/// The two rules **coincide** on `Ctor_Message` and differ on `Ctor_Other`,
/// which is why that revert reads as evidence against this and is not. Here the
/// base comes from the slot the token is *stored into*, and in that program
/// `typeof Other` is never a declared type at all -- `nts layouts` emits one
/// `Fn` layout, and there is no `Fn3__6` for the reverted rule to have used.
///
/// # Why it is a pass and not a lookup at the token
///
/// Because the question is whole-program. Lowering reaches stores one at a
/// time, so "how many signatures does this token reach" is always "the ones so
/// far": the first store would give a base and a later store to a second
/// signature would find one already there. Whichever way that resolved, one of
/// the two callers would be wrong with **nothing emitted to say so** -- record
/// 0096's merge hazard one level up, where `M === Message` answers true for a
/// program that says false.
///
/// Reaching two is left alone and stays declined. That is the union case
/// (`cond ? TypeError : RangeError`) and it needs a representation a single
/// base cannot express.
///
/// The slot's declared type is not tested for being a function type: the
/// checker already refused any program that stores a token somewhere else, so
/// asking again here would be a second derivation of a fact the frontend owns.
fn relate_tokens_to_the_slot_they_reach(program: &mut Program) {
    let is_token: Vec<bool> = program
        .layouts
        .iter()
        .map(|layout| layout.base.is_none() && builtin::is_constructor_name(&layout.name))
        .collect();
    if !is_token.iter().any(|token| *token) {
        return;
    }
    // Which layout a type names, for the types tokens carry.
    let layout_of = |ty: &HirType| -> Option<usize> {
        let HirType::Managed(ManagedType::Object(id)) = ty else {
            return None;
        };
        program.layouts.iter().position(|l| l.types.contains(id))
    };
    let params: rustc_hash::FxHashMap<&str, &[Param]> = program
        .funcs
        .iter()
        .map(|func| (func.name.as_str(), func.params.as_slice()))
        .collect();

    // Every declared slot a token value reaches, by the token's layout.
    let mut reaches: rustc_hash::FxHashMap<usize, Vec<TypeId>> = rustc_hash::FxHashMap::default();
    let note =
        |token: usize, declared: &HirType, into: &mut rustc_hash::FxHashMap<usize, Vec<TypeId>>| {
            let HirType::Managed(ManagedType::Object(id)) = declared else {
                return;
            };
            let seen = into.entry(token).or_default();
            if !seen.contains(id) {
                seen.push(*id);
            }
        };
    for func in &program.funcs {
        for op in &func.values {
            match &op.kind {
                OpKind::FieldSet {
                    object,
                    field,
                    value,
                } => {
                    let Some(token) =
                        layout_of(&func.values[value.0 as usize].ty).filter(|at| is_token[*at])
                    else {
                        continue;
                    };
                    let Some(holder) = layout_of(&func.values[object.0 as usize].ty) else {
                        continue;
                    };
                    let Some(slot) = program.layouts[holder].fields.get(*field as usize) else {
                        continue;
                    };
                    note(token, &slot.ty.clone(), &mut reaches);
                }
                // `let probe; class C {} probe = C;`: a module global is a
                // declared slot like a field, and a token stored into one
                // reaches its type the same way. Missing, `Ctor_C` kept no base
                // for `typeof C`, and the JVM declined the store by name.
                OpKind::GlobalSet { global, value } => {
                    let Some(token) =
                        layout_of(&func.values[value.0 as usize].ty).filter(|at| is_token[*at])
                    else {
                        continue;
                    };
                    let Some(slot) = program.globals.get(*global as usize) else {
                        continue;
                    };
                    note(token, &slot.ty.clone(), &mut reaches);
                }
                OpKind::Call {
                    callee: Callee::Direct(name),
                    args,
                    ..
                } => {
                    let Some(declared) = params.get(name.as_str()) else {
                        continue;
                    };
                    for (at, arg) in args.iter().enumerate() {
                        let Some(token) =
                            layout_of(&func.values[arg.0 as usize].ty).filter(|at| is_token[*at])
                        else {
                            continue;
                        };
                        let Some(param) = declared.get(at) else {
                            continue;
                        };
                        note(token, &param.ty.clone(), &mut reaches);
                    }
                }
                _ => {}
            }
        }
    }

    // Decided before anything is written, so the closure reading `layouts` is
    // done borrowing by the time one is changed.
    let decided: Vec<(usize, TypeId)> = reaches
        .into_iter()
        .filter_map(|(token, slots)| {
            // Exactly one, and not the token's own layout -- a token stored
            // into a slot declared as itself needs no relation, and giving it
            // one would be a layout that is its own base.
            let [only] = slots.as_slice() else {
                return None;
            };
            let names_itself =
                layout_of(&HirType::Managed(ManagedType::Object(*only))) == Some(token);
            (!names_itself).then_some((token, *only))
        })
        .collect();
    for (token, base) in decided {
        program.layouts[token].base = Some(base);
    }
}

/// What a never-free program cannot hold: a handle a host's collector keeps
/// alive only on the stack (`native::Family::stack_rooted`). Such a handle is
/// counted where it leaves the stack, and without counting nothing roots it
/// there -- a node in a field is collected by its host under the field. So
/// every function holding one is refused, reported and recorded as `settle`
/// does, rather than compiled into a use after free.
fn refuse_host_handles(lowered: &mut lower::Lowered) {
    const WHY: &str = "a handle its host keeps alive on the stack (`HostClass`) needs the reference-counting provider (`--rc`): a never-free program roots nothing it keeps";
    let mut refused = rustc_hash::FxHashSet::default();
    for func in &lowered.program.funcs {
        let Some(op) = func.values.iter().find(|op| {
            op.ty
                .counted_family()
                .is_some_and(native::Family::stack_rooted)
        }) else {
            continue;
        };
        lowered.diagnostics.push(nts_diagnostics::Diagnostic::error(
            "NTS2006",
            WHY,
            op.origin.location,
        ));
        lowered
            .program
            .uncompiled
            .push(crate::hir::Uncompiled::refused(
                func.name.clone(),
                WHY.to_owned(),
            ));
        refused.insert(func.name.clone());
    }
    lowered.program.funcs.retain(|f| !refused.contains(&f.name));
    // **And what calls them**, as `settle` does after its own refusals. This runs
    // after `suspend::transform`, so an `async` function awaiting a host's promise
    // is two functions by now, and only the resumption holds the handle: refusing
    // it left `go` calling a `go__resume` nothing defined -- invalid HIR, and
    // `emit-c` writing nothing (`blockers/an-await-of-a-dom-promise-has-no-resume-
    // in-the-hir`, the Chromium lane's).
    if !refused.is_empty() {
        drop_callers_of_refused(lowered);
    }
}

/// What a host's handles need from the provider: counting, or a refusal.
fn settle_host_handles(lowered: &mut lower::Lowered, provider: Memory) {
    if provider == Memory::ReferenceCounting {
        check_host_pairs(lowered);
    } else {
        refuse_host_handles(lowered);
    }
}

/// One retain/release pair for every host class a program erases.
///
/// A host's objects share one tag (`NTS_TAG_HANDLE_HOST`), and a tag is one
/// family to the runtime: `nts_value_retain` counts a tagged handle through the
/// one pair the host registered. A host class declaring another pair, erased,
/// would be counted through the wrong functions -- nts:dom's sequence adapters
/// name `nts_dom_sequence_retain` where its wrappables name `nts_dom_retain`.
/// The first pair the program erases (in function order) is the family's; a
/// function erasing a host handle of any other is refused, naming both.
fn check_host_pairs(lowered: &mut lower::Lowered) {
    let pair_of = |ty: &HirType| match ty {
        HirType::NativePointer(pointee) => match pointee.family()? {
            native::Family::Host(host) => Some((host.retain(), host.release())),
            _ => None,
        },
        _ => None,
    };
    // **Erasures only.** An erase puts a handle into a value the runtime then
    // counts through the family's registered pair; an unerase reads one back
    // and the typed handle it makes is counted through its own class's pair.
    // Counting unerases refused every program with an observer callback beside
    // a promise of a DOM object: the callback's erased-call shim unerases its
    // `MutationRecordSequence` parameter, a sequence adapter's pair, though
    // nothing in the program erases one (the Chromium lane, 2026-10-08).
    let crossing = |func: &Func, op: &Op| match op.kind {
        OpKind::Erase { value, .. } => pair_of(&func.values[value.0 as usize].ty),
        _ => None,
    };
    let mut family: Option<(&'static str, &'static str)> = None;
    let mut refused = Vec::new();
    for func in &lowered.program.funcs {
        for op in &func.values {
            let Some(pair) = crossing(func, op) else {
                continue;
            };
            let first = *family.get_or_insert(pair);
            if pair != first {
                refused.push((func.name.clone(), pair, first, op.origin.location));
                break;
            }
        }
    }
    let mut names = rustc_hash::FxHashSet::default();
    for (name, (retain, release), (first_retain, first_release), at) in refused {
        let why = format!(
            "a host handle counted by `{retain}`/`{release}` as a value, where this program's \
             host handles are counted by `{first_retain}`/`{first_release}`: one tag \
             (`NTS_TAG_HANDLE_HOST`) carries one pair"
        );
        lowered.diagnostics.push(nts_diagnostics::Diagnostic::error(
            "NTS2006",
            why.clone(),
            at,
        ));
        lowered
            .program
            .uncompiled
            .push(crate::hir::Uncompiled::refused(name.clone(), why));
        names.insert(name);
    }
    if !names.is_empty() {
        lowered
            .program
            .funcs
            .retain(|func| !names.contains(&func.name));
        drop_callers_of_refused(lowered);
    }
}

fn settle(lowered: &mut lower::Lowered) {
    // Before that: a branch whose condition is already a constant is not two
    // arms, and the arm nothing can enter may be code this compiler cannot
    // represent. See `fold::decided_branches`, which exists because a copy of a
    // generic folds `typeof held` to a literal and the comparison beside it was
    // left for a backend that would never see it.
    fold::decided_branches(&mut lowered.program);
    // First of all: everything below reads the block graph, and a block nothing
    // can reach is not part of it. See `dce::prune_unreachable`.
    lower::catch_calls::prune_unreachable(lowered);
    // Two rules with the same shape and nothing else in common: what may be
    // stored on the stack, and what may be called from a foreign frame.
    let problems = native_storage::check(&lowered.program)
        .into_iter()
        .chain(native_callback::check(&lowered.program));
    let mut refused = rustc_hash::FxHashSet::default();
    for (at, value, why) in problems {
        let func = &lowered.program.funcs[at];
        lowered.diagnostics.push(nts_diagnostics::Diagnostic::error(
            "NTS2006",
            why,
            func.value(value).origin.location,
        ));
        // **Recorded, not only reported.** A wrapper asked later why a function
        // is missing reads `program.uncompiled`, and a name absent from it gets
        // the generic "was not compiled" -- the effect, with the cause left
        // unsaid. 54 declined exports said exactly that on 2026-09-15, and this
        // and the global reader below were the two places that dropped a
        // function without saying why.
        lowered
            .program
            .uncompiled
            .push(crate::hir::Uncompiled::refused(
                func.name.clone(),
                (*why).to_owned(),
            ));
        refused.insert(func.name.clone());
    }
    lowered.program.funcs.retain(|f| !refused.contains(&f.name));
    // A third rule of the same shape, with its own loop only because its
    // sentence names the two representations and so cannot be a `&'static str`.
    // See `dispatch::check`: what a dispatch slot's implementations must agree
    // about, which the JVM has refused as `NTS4009` since it was written while
    // C and LLVM read the pointer and trust it.
    let mut unreachable_calls = rustc_hash::FxHashSet::default();
    for (at, value, why) in dispatch::check(&lowered.program)
        .into_iter()
        .chain(bridges::check(&lowered.program))
        .chain(table_results::check(&lowered.program))
    {
        let func = &lowered.program.funcs[at];
        lowered.diagnostics.push(nts_diagnostics::Diagnostic::error(
            "NTS1001",
            why.clone(),
            func.value(value).origin.location,
        ));
        // Recorded as well as reported, for the reason the loop above gives:
        // a wrapper asked later why a function is missing reads `uncompiled`,
        // and a name absent from it gets "was not compiled" with the cause
        // left unsaid.
        lowered
            .program
            .uncompiled
            .push(crate::hir::Uncompiled::refused(func.name.clone(), why));
        unreachable_calls.insert(func.name.clone());
    }
    lowered
        .program
        .funcs
        .retain(|f| !unreachable_calls.contains(&f.name));
    // Before `put_bases_first`, which reads bases to decide field order. A
    // token layout is empty, so the base this gives it moves no field -- but
    // the ordering is stated rather than left to look arbitrary, because a
    // token layout that ever gains a field would make the other order wrong
    // and nothing else would say so.
    relate_tokens_to_the_slot_they_reach(&mut lowered.program);
    put_bases_first(&mut lowered.program);
    // Before anything looks at the program: a function that calls a refused one
    // has a call to nothing in it.
    drop_callers_of_refused(lowered);
    drop_classes_without_layouts(&mut lowered.program);
    lower::settle_printer_checks(lowered);
    fold::decided_branches(&mut lowered.program);
    if lower::catch_calls::has_raising_checks(lowered) {
        lower::catch_calls::prune_unreachable(lowered);
        drop_callers_of_refused(lowered);
        // Each wave samples the same stable set of ordinary callees. A wave
        // consumes at least one guarded statement or body (including replacement
        // by a closure's terminal fallback, which has no checks). Those sets only
        // shrink. Cutting a statement can expose another one at its continuation.
        while lower::catch_calls::refuse_uncarried(lowered) {
            drop_callers_of_refused(lowered);
        }
    }
    lowered.arrivals.module_statements.clear();
    dce::prune_unreachable_blocks(&mut lowered.program);
    if single_holders::refuse_shared(&mut lowered.program, &mut lowered.diagnostics) {
        drop_callers_of_refused(lowered);
    }
    // Before anything looks at the shape of a function: a suspension rewrites
    // one function into two and moves its locals into a frame, and every
    // analysis after this should see the result rather than the source.
    let sites = &mut lowered.arrivals.catch_calls;
    let split = suspend::transform_with_sites(&mut lowered.program, |from, to, map, copy| {
        let previous = if copy {
            sites.get(from).cloned()
        } else {
            sites.remove(from)
        };
        if let Some(old) = previous {
            sites.insert(
                to.to_owned(),
                old.into_iter()
                    .map(|(id, check)| (map(id), check))
                    .collect(),
            );
        } else if copy {
            sites.remove(to);
        }
    });
    lowered.diagnostics.extend(split);
    // Last, because it reports against `module#init` and the passes above are
    // what decide whether there is one.
    drop_readers_of_unwritten_globals(lowered);
}

/// Closure classes whose one method is a function that is no longer here, by
/// the type ids that name them and the method they lost.
///
/// A named function taken as a *value* becomes a closure whose single method is
/// that function. Refusing the function drops the method, and the class is left
/// with a dispatch table that cannot be filled -- but the class, its descriptor
/// and its single static instance are all still emitted, and so is every site
/// that takes the value. C accepts the result. The failure is a null
/// dereference on the first call, three layers from the function that was
/// refused.
///
/// `runtime/node/timers` is the whole shape: `host.install(processTimers,
/// processImmediate)`, where `processTimers` is refused for reading a name from
/// an enclosing scope. The module compiled, the addon loaded, and `setTimeout`
/// crashed. Its sibling in the same program lost its *body* instead of its
/// table, which clang caught -- the same defect, and only the loud half was
/// visible.
fn uncallable_closures(
    lowered: &lower::Lowered,
    present: &rustc_hash::FxHashSet<String>,
) -> rustc_hash::FxHashMap<TypeId, String> {
    let mut found = rustc_hash::FxHashMap::default();
    for layout in &lowered.program.layouts {
        // A constructor token and a provided error class are both closure
        // types and both mean to be -- `typeof TypeError` is `"function"` --
        // and neither has a method, because nothing calls a class value.
        if !layout.types.iter().any(|ty| has_a_closure_body(*ty)) {
            continue;
        }
        // Two ways to lose the method, and both were seen in one program.
        // Naming a function that is no longer here is the loud half: the
        // descriptor takes its address and nothing defines it, so C says so.
        // Having no method at all is the quiet half: the table is a null
        // pointer, C is content, and the call reads through it.
        let lost = layout
            .methods
            .values()
            .find(|method| !present.contains(method.as_str()))
            .cloned()
            .or_else(|| {
                layout
                    .methods
                    .is_empty()
                    .then(|| format!("{}#call", layout.name))
            });
        let Some(lost) = lost else { continue };
        for ty in &layout.types {
            found.insert(*ty, lost.clone());
        }
    }
    found
}

/// Every function name the program still defines, plus the resumptions a
/// generator split will provide.
fn present_names(lowered: &lower::Lowered) -> rustc_hash::FxHashSet<String> {
    let resumptions: Vec<String> = lowered
        .program
        .funcs
        .iter()
        .filter_map(suspend::provides)
        .collect();
    let refused: rustc_hash::FxHashSet<&str> = lowered
        .program
        .refused_bodies()
        .map(|entry| entry.name.as_str())
        .collect();
    lowered
        .program
        .funcs
        .iter()
        // The signature declared for a method whose own body was refused is
        // for calls through its table; a direct call has nothing to run.
        .filter(|func| !func.abstract_declaration || !refused.contains(func.name.as_str()))
        .map(|func| func.name.clone())
        .chain(resumptions)
        .collect()
}

/// Why excision cuts a value out of module evaluation: what its statement
/// needed that is gone.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Doom {
    /// A call to a function that is no longer here, or a closure over one.
    Calls(String),
    /// A read of a module-scope binding evaluation does not assign: one whose
    /// own statement was skipped or cut, so the slot holds its zero -- or, for
    /// a skipped reassignment, a value the program never computes there.
    Reads(String),
}

impl Doom {
    /// The clause after "because it".
    fn because(&self) -> String {
        match self {
            Self::Calls(callee) => format!("calls `{callee}`, which was refused above"),
            Self::Reads(global) => {
                format!(
                    "reads `{global}`, which a module statement evaluation skips would have assigned"
                )
            }
        }
    }
}

/// What [`doomed_values`] found.
struct Doomed {
    doomed: rustc_hash::FxHashMap<ValueId, Doom>,
    /// The functions something holds that captured a doomed value.
    unusable: Vec<(ValueId, Doom)>,
}

/// Every value in this function that depends on something no longer defined,
/// each with the name whose absence dooms it.
///
/// The name is carried along so the diagnostic on a lost global can say which
/// refusal reached it. Forward from every seed: an op that reads a doomed value
/// is doomed, to a fixpoint. A seed's own *arguments* are not -- they were
/// computed before it and reading them is still fine, so what is left behind is
/// dead rather than wrong.
///
/// **And every read of a global evaluation does not assign**: one in
/// `unwritten`, or one whose store here is doomed. `const made = make()` with
/// `make` refused cut the store and kept `const label = made.label`, which read
/// a null `made` while the module loaded -- SIGSEGV, in every function of the
/// program, refused or not. A read is a seed like a missing call, so its
/// statement is cut and what *it* assigns goes unwritten in turn.
fn doomed_values(
    func: &Func,
    present: &rustc_hash::FxHashSet<String>,
    held: &Held,
    (unwritten, fields): (
        &Unset,
        (&interface_access::Plan, &rustc_hash::FxHashMap<u32, String>),
    ),
    global_names: &[String],
    keeps: impl Fn(ValueId) -> bool,
) -> Doomed {
    let read = |global: u32| {
        Doom::Reads(
            global_names
                .get(global as usize)
                .cloned()
                .unwrap_or_else(|| global.to_string()),
        )
    };
    let mut doomed: rustc_hash::FxHashMap<ValueId, Doom> = rustc_hash::FxHashMap::default();
    for (index, op) in func.values.iter().enumerate() {
        // Two ways to name a function that is gone: calling it, and *being* it.
        // The second is a closure over a refused function, which has no method
        // left to dispatch to, where nothing holds it -- see `held_functions`.
        //
        // **Both spellings of the second, and the pair has to match the scan in
        // `drop_callers_of_refused` exactly**, which is why both ask `held`. A
        // closure with no captures is a singleton and arrives as `ClosureStatic`; one the lowering gives a
        // frame arrives as `ObjectNew`. When this knew only the first and the
        // scan knew both, the scan kept finding an `ObjectNew` in the module
        // initializer that this would not mark doomed -- so `excise_from_initializer`
        // reported having excised something, the initializer survived with the
        // allocation intact, and the next round found it again. `nts check
        // runtime/node` ran for ten minutes at 100% and never finished.
        let called = ValueId(u32::try_from(index).unwrap_or(u32::MAX));
        let absent = match &op.kind {
            OpKind::Call { .. } if refused::missing_callee(func, called, present).is_some() => {
                refused::missing_callee(func, called, present).map(str::to_owned)
            }
            _ if held.lost.contains_key(&called) => held.lost.get(&called).cloned(),
            // And the third, which the scan in `drop_callers_of_refused` knows:
            // an interface field whose family lost a supplier's body. Without
            // it the scan found the read every round and this never cut it.
            _ => fields
                .0
                .missing_dependency(func, &op.kind, fields.1)
                .map(str::to_owned),
        };
        let cause = match op.kind {
            OpKind::GlobalGet(global) if unwritten.reads(&func.name, global, &op.origin) => {
                Some(read(global))
            }
            _ => absent.map(Doom::Calls),
        };
        if let Some(cause) = cause {
            doomed.insert(ValueId(u32::try_from(index).unwrap_or(u32::MAX)), cause);
        }
    }
    let mut unusable = Vec::new();
    if doomed.is_empty() {
        return Doomed { doomed, unusable };
    }
    for _ in 0..func.values.len() {
        let mut grew = false;
        for (index, op) in func.values.iter().enumerate() {
            let value = ValueId(u32::try_from(index).unwrap_or(u32::MAX));
            if doomed.contains_key(&value) {
                continue;
            }
            let inherited = operands_of(&op.kind)
                .iter()
                .find_map(|operand| doomed.get(operand).cloned());
            if let Some(name) = inherited {
                doomed.insert(value, name);
                grew = true;
            }
        }
        // **And the object a doomed store or constructor would have filled.**
        // The rule above leaves a seed's arguments standing, and for a
        // constructor call its first is the allocation it was to fill: `const
        // held = new Holder(refused)` kept `held = ObjectNew` and lost only the
        // call, so the global held an object no constructor wrote --
        // `held.callback(1)` read a null callback and the program died of
        // SIGSEGV. Doomed with what was to fill it, the store is cut and `held`
        // is a stale global whose readers are refused. (Re-derived from Codex
        // 3e0d29f34; a literal's own stores since #1955.)
        for value in (0..func.values.len()).map(|at| ValueId(u32::try_from(at).unwrap_or(u32::MAX)))
        {
            if let Some(cause) = doomed.get(&value).cloned()
                && let Some(made) =
                    unset_bindings::unmakes(func, value, |at| doomed.contains_key(&at))
                && !doomed.contains_key(&made)
                && !held.kept.contains(&made)
                && !unusable.iter().any(|(function, _)| *function == made)
            {
                // A function is kept without what it captured where something
                // holds it, and stops where it is called.
                if keeps(made) {
                    unusable.push((made, cause));
                } else {
                    doomed.insert(made, cause);
                    grew = true;
                }
            }
        }
        let lost: rustc_hash::FxHashSet<u32> = doomed
            .keys()
            .filter_map(|value| match func.values[value.0 as usize].kind {
                OpKind::GlobalSet { global, .. } => Some(global),
                _ => None,
            })
            .collect();
        for (index, op) in func.values.iter().enumerate() {
            let value = ValueId(u32::try_from(index).unwrap_or(u32::MAX));
            if let OpKind::GlobalGet(global) = op.kind
                && lost.contains(&global)
                && !doomed.contains_key(&value)
            {
                doomed.insert(value, read(global));
                grew = true;
            }
        }
        if !grew {
            break;
        }
    }
    Doomed { doomed, unusable }
}

/// Remove the module-scope statements that depend on a refused call, keeping
/// the rest of the module's evaluation.
///
/// Returns whether it could. The excision is only sound where nothing removed
/// is needed by control flow: a module-scope `if` whose condition came from the
/// refused call has no answer here, and this says so by declining rather than
/// by inventing one. Every one of the twelve modules is a flat sequence, which
/// is what a list of `const` initializers lowers to.
///
/// What survives is exactly what `drop_readers_of_unwritten_globals` needs: a
/// global whose `global.set` went with the statement is not written by the
/// initializer that remains, so its readers are dropped and no others are.
/// What an excision from the module initializer takes away, named before it goes.
///
/// Two lists because they answer two questions and only one of them has a name
/// to give: a **global** that loses its assignment can say which binding goes
/// unwritten, and a bare **call** can only say that a statement was dropped. The
/// second list is what was missing -- the report used to be per global, so a
/// statement whose value nothing stores was cut in silence.
struct Cuts {
    /// The lost values those assignments speak for.
    covered: rustc_hash::FxHashSet<ValueId>,
    /// A global that loses its assignment: which one, why, and where the
    /// assignment was written.
    globals: Vec<(u32, Doom, nts_semantic_schema::Origin)>,
    /// A statement whose value nothing stores: why, which additional call was
    /// removed, and where.
    statements: Vec<(Doom, Option<String>, ValueId)>,
}

fn cuts_to_report(func: &Func, doomed: &rustc_hash::FxHashMap<ValueId, Doom>) -> Cuts {
    // The globals that lose their assignment, named before the ops go.
    let mut lost: Vec<(u32, Doom, nts_semantic_schema::Origin)> = Vec::new();
    let mut lost_values: Vec<ValueId> = Vec::new();
    for block in &func.blocks {
        for value in &block.ops {
            let Some(cause) = doomed.get(value) else {
                continue;
            };
            if let OpKind::GlobalSet { global, .. } = func.values[value.0 as usize].kind {
                lost.push((
                    global,
                    cause.clone(),
                    func.values[value.0 as usize].origin.clone(),
                ));
                lost_values.push(*value);
            }
        }
    }

    // **And the statements that were *only* effects, which said nothing at all.**
    //
    // The report above is per **global**, so a statement whose value nothing
    // stores was cut in silence. `console.log("before"); main(); console.log(
    // "after")` with `main` refused built an artefact that printed `before` and
    // `after` and exited 0, where node prints the middle line too -- a program
    // that does less than its source says, with no diagnostic anywhere and a
    // zero exit code. The Assistant lane reduced it; the React lane had met the
    // same thing twice through a refused entry point, where the only sign was a
    // function missing from the emitted C.
    //
    // Excising a call is a *behaviour* change either way -- a dropped
    // initializer loses its effects too -- so the honest rule is that every cut
    // call is named, and the per-global message is the special case that can say
    // which binding went unwritten. A call whose result a lost global stores is
    // already covered by that line, transitively: `doomed` propagates forward
    // from the missing callee, so the `GlobalSet` is doomed *because* it reads
    // the call, and reporting both would be two lines about one statement.
    let mut covered: rustc_hash::FxHashSet<ValueId> = lost_values.iter().copied().collect();
    let mut frontier = lost_values;
    while let Some(value) = frontier.pop() {
        for operand in verify::operands(&func.values[value.0 as usize].kind) {
            if doomed.contains_key(&operand) && covered.insert(operand) {
                frontier.push(operand);
            }
        }
    }
    // **One statement, one line.** The rule above -- that a call whose result a lost
    // global stores is covered by the global's line -- leaves the case where nothing
    // is stored at all. `observe("...", arraysDestructured())` is two doomed calls in
    // one statement, the outer reading the inner, and it printed the same cause twice,
    // at `140:1` and again at `140:46`. `main();`, one call, printed once.
    //
    // So a doomed call whose result another doomed **call** reads is the inner half of
    // one statement and the outer one speaks for it. Keyed on the consumer being a
    // *call* rather than any doomed op, which is what keeps this from silencing a
    // statement: the survivor of the chain is then something this loop reports. A
    // doomed op between two doomed calls is walked through for the same reason.
    //
    // **And only where the cause is the same**, which is the difference between
    // deduplicating and losing a cause. `takesTwo(refused(), refusedAgain())` is one
    // statement with *two* refused callees, and the outer call carries only one of
    // them: suppressing by position would leave the other named nowhere, which is
    // what `integrity`'s `top-level-kept` rule asks about -- every call the
    // initializer lost is reported. So one statement can still print two lines, and
    // they say different things.
    let mut inner: rustc_hash::FxHashSet<ValueId> = rustc_hash::FxHashSet::default();
    for block in &func.blocks {
        for value in &block.ops {
            if !matches!(func.values[value.0 as usize].kind, OpKind::Call { .. }) {
                continue;
            }
            let Some(cause) = doomed.get(value) else {
                continue;
            };
            let mut frontier: Vec<ValueId> = verify::operands(&func.values[value.0 as usize].kind);
            let mut seen: rustc_hash::FxHashSet<ValueId> = rustc_hash::FxHashSet::default();
            while let Some(operand) = frontier.pop() {
                let Some(reason) = doomed.get(&operand) else {
                    continue;
                };
                if !seen.insert(operand) {
                    continue;
                }
                if reason == cause {
                    inner.insert(operand);
                }
                frontier.extend(verify::operands(&func.values[operand.0 as usize].kind));
            }
        }
    }
    let mut dropped = Vec::new();
    for block in &func.blocks {
        for value in &block.ops {
            let Some(cause) = doomed.get(value) else {
                continue;
            };
            if covered.contains(value) || inner.contains(value) {
                continue;
            }
            let op = &func.values[value.0 as usize];
            if let OpKind::Call { callee, .. } = &op.kind {
                let additional_call = match callee {
                    // A refused argument can doom a call long before the
                    // callee itself loses a body. The argument's refusal
                    // alone does not say which call was removed.
                    Callee::Direct(name) if !matches!(cause, Doom::Calls(root) if root == name) => {
                        Some(name.clone())
                    }
                    _ => None,
                };
                dropped.push((cause.clone(), additional_call, *value));
            }
        }
    }
    Cuts {
        covered,
        globals: lost,
        statements: dropped,
    }
}

fn excise_from_initializer(
    lowered: &mut lower::Lowered,
    present: &rustc_hash::FxHashSet<String>,
    uncallable: &rustc_hash::FxHashMap<TypeId, String>,
    unwritten: &Unset,
) -> bool {
    let global_names: Vec<String> = lowered
        .program
        .globals
        .iter()
        .map(|global| global.name.clone())
        .collect();
    let named: rustc_hash::FxHashSet<&str> = present.iter().map(String::as_str).collect();
    let unavailable = lowered
        .program
        .interface_access
        .unavailable(&lowered.program, &named);
    let Program {
        funcs,
        interface_access,
        ..
    } = &lowered.program;
    let Some(at) = funcs
        .iter()
        .position(|func| func.name == lower::MODULE_INIT)
    else {
        return false;
    };
    let func = &funcs[at];

    // Forward from every call to something that is no longer defined: an op
    // that reads a doomed value is doomed, to a fixpoint. The call's own
    // *arguments* are not -- they were computed before it and reading them is
    // still fine, so what is left behind is dead rather than wrong.
    let uses = std::cell::OnceCell::new();
    let Doomed { doomed, unusable } = doomed_values(
        func,
        present,
        &Held::of(lowered, uncallable),
        (unwritten, (interface_access, &unavailable)),
        &global_names,
        |value| {
            held_functions::made(func.value(value)).is_some() && {
                let uses = uses.get_or_init(|| held_functions::Uses::collect(func));
                let stops = |op: &Op| held_functions::may_stop_at(lowered, op);
                held_functions::fate(func, uses, value, stops).held
            }
        },
    );
    if doomed.is_empty() {
        return false;
    }
    if !unusable.is_empty() {
        let named = globals_by_name(lowered);
        let refused = unusable
            .into_iter()
            .map(|(value, cause)| (value, refusal_behind(lowered, &named, &cause)))
            .collect();
        held_functions::refuse(lowered, refused);
        return true;
    }

    // Control flow is the one thing this cannot cut. A terminator reading a
    // doomed value, or a block parameter carrying one, is a statement whose
    // *shape* depends on the refusal rather than only its value.
    if let Some((value, what)) = uncuttable(func, &doomed) {
        let stopped = stop_where_it_decides(lowered, at, &doomed, value);
        if !stopped {
            blame_the_uncuttable(lowered, at, &doomed, value, what);
        }
        return stopped;
    }

    let cuts = cuts_to_report(func, &doomed);
    // Before the stops, whose words name the refusal behind each binding.
    record_lost(lowered, &cuts);
    let func = &lowered.program.funcs[at];
    let stops = unset_bindings::stops(lowered, func, &doomed, &cuts.covered);
    let messages: Vec<String> = stops
        .reads
        .iter()
        .map(|(_, global)| unset_bindings::message(lowered, *global))
        .collect();
    let func = &mut lowered.program.funcs[at];
    for ((read, _), message) in stops.reads.iter().zip(messages) {
        unset_bindings::stop_before(func, *read, message);
    }
    if !cut(func, &doomed) {
        return false;
    }
    report_cuts(lowered, at, cuts, &stops);
    true
}

/// End module evaluation by name at the reads of unset bindings that `value`,
/// which decides control flow, rests on. Answers whether there was one the
/// program may stop at ([`unset_bindings::deciding`]).
fn stop_where_it_decides(
    lowered: &mut lower::Lowered,
    at: usize,
    doomed: &rustc_hash::FxHashMap<ValueId, Doom>,
    value: ValueId,
) -> bool {
    let reads = unset_bindings::deciding(lowered, &lowered.program.funcs[at], doomed, value);
    if reads.is_empty() {
        return false;
    }
    for (read, global) in reads {
        let message = unset_bindings::message(lowered, global);
        let location = lowered.program.funcs[at].value(read).origin.location;
        if unset_bindings::stop_at(&mut lowered.program.funcs[at], read, message) {
            let because = doomed.get(&read).map(Doom::because).unwrap_or_default();
            lowered.cut_module_evaluation(dropped_statement(&because, true, "", location));
        }
    }
    lower::catch_calls::prune_unreachable(lowered);
    true
}

/// The report of a module-scope statement evaluation loses: what the program
/// does where it stood, and why.
fn dropped_statement(
    because: &str,
    stops: bool,
    more: &str,
    location: nts_diagnostics::Location,
) -> nts_diagnostics::Diagnostic {
    let after = if stops {
        "the program this builds stops here by name when it runs"
    } else {
        "the rest of the module's evaluation still runs, so the program this builds does less \
         than its source says"
    };
    nts_diagnostics::Diagnostic::error(
        "NTS1003",
        format!("this module-scope statement was dropped because it {because}; {after}{more}"),
        location,
    )
}

/// **Why it could not be cut, at the line that stopped it.**
///
/// This used to be three silent `return false`s, and the caller then drops the
/// whole initializer -- so every deferred global goes unwritten and every
/// function reading one cascades. In `http` that is nearly the module: `no
/// function of that name was compiled` for `createServer`, and the refusal it
/// points at is `unicodeEscape reads SHORT_ESCAPES, whose initializer was not
/// compiled -- see the refusal above that says which`, where **there is no
/// refusal above**. Two of fourteen modules lose their initializer this way and
/// neither said so.
///
/// A whole-program consequence with no diagnostic is the shape record 0271 is
/// about. This names the statement that costs a module its surface, which is
/// what anyone fixing it has to find first.
fn blame_the_uncuttable(
    lowered: &mut lower::Lowered,
    at: usize,
    doomed: &rustc_hash::FxHashMap<ValueId, Doom>,
    value: ValueId,
    what: &str,
) {
    let location = lowered.program.funcs[at].value(value).origin.location;
    let depends = match doomed.get(&value) {
        Some(Doom::Calls(callee)) => format!("depends on `{callee}`, which was refused above"),
        Some(cause @ Doom::Reads(_)) => cause.because(),
        None => "depends on a refused call".to_owned(),
    };
    // The drop that follows is the cut (`drop_callers_of_refused`).
    lowered.diagnostics.push(nts_diagnostics::Diagnostic::error(
        "NTS1003",
        format!(
            "module evaluation was dropped whole rather than cut here: this \
             statement's {what} {depends}, so cutting it would change the shape of \
             the evaluation rather than its value -- every module-scope binding is \
             left unwritten and every function reading one is refused with it"
        ),
        location,
    ));
}

/// The refusal behind `cause`, for the program to name when it stops at what
/// the cut left unset. `named` is every global by its name.
fn refusal_behind(
    lowered: &lower::Lowered,
    named: &rustc_hash::FxHashMap<String, u32>,
    cause: &Doom,
) -> String {
    match cause {
        Doom::Calls(callee) => format!(
            "it calls `{callee}`, {}",
            why_a_callee_is_missing(&lowered.program, callee)
        ),
        Doom::Reads(name) => named
            .get(name)
            .and_then(|global| lowered.stale_globals.get(global))
            .map_or_else(
                || format!("it {}", cause.because()),
                |stale| stale.reason.clone(),
            ),
    }
}

fn globals_by_name(lowered: &lower::Lowered) -> rustc_hash::FxHashMap<String, u32> {
    let globals = lowered.program.globals.iter().zip(0..);
    globals
        .map(|(global, at)| (global.name.clone(), at))
        .collect()
}

/// Record the bindings an excision leaves stale, with the refusal behind each.
///
/// A store cut out of evaluation leaves the global stale, whatever else still
/// writes it: `try { actual = early(3) } catch { actual = 7 }` keeps the catch's
/// store and loses the one that runs. See `Lowered::stale_globals`.
fn record_lost(lowered: &mut lower::Lowered, cuts: &Cuts) {
    let named = globals_by_name(lowered);
    for (global, cause, _) in &cuts.globals {
        let reason = refusal_behind(lowered, &named, cause);
        lowered
            .stale_globals
            .entry(*global)
            .or_insert(Stale { reason, from: None })
            .from = None;
    }
}

/// Say what an excision took out of module evaluation.
fn report_cuts(lowered: &mut lower::Lowered, at: usize, cuts: Cuts, stops: &unset_bindings::Stops) {
    for (global, cause, origin) in cuts.globals {
        let name = lowered
            .program
            .globals
            .get(global as usize)
            .map_or_else(|| global.to_string(), |global| global.name.clone());
        lowered.cut_module_evaluation(nts_diagnostics::Diagnostic::error(
            "NTS1003",
            format!(
                "the initializer of `{name}` was not compiled because it {}; the rest of \
                 the module's evaluation still runs",
                cause.because()
            ),
            origin.location,
        ));
    }

    let location = |lowered: &lower::Lowered, value: ValueId| {
        lowered.program.funcs[at].value(value).origin.location
    };
    let mut said = rustc_hash::FxHashSet::default();
    for (cause, additional_call, value) in cuts.statements {
        let additional_call = additional_call
            .map(|name| format!(". The cut includes calls to `{name}`."))
            .unwrap_or_default();
        let place = location(lowered, value);
        let stopped = stops.effects.contains(&value);
        let dropped = dropped_statement(&cause.because(), stopped, &additional_call, place);
        // A lost table loses a store for each of its entries, all written by one
        // expression: the reader is told once.
        if said.insert((place, dropped.message.clone())) {
            lowered.cut_module_evaluation(dropped);
        }
    }
    for &(value, global) in &stops.stores {
        let place = location(lowered, value);
        let name = lowered.program.globals[global as usize].name.clone();
        let because = Doom::Reads(name).because();
        lowered.cut_module_evaluation(dropped_statement(&because, true, "", place));
    }
}

/// What to say about a callee that is not in the program, for a cascade to carry.
/// The doomed value, if any, that decides the initializer's shape rather than
/// only a value in it: what a terminator reads, a block parameter, or an
/// argument carried to another block.
fn uncuttable(
    func: &Func,
    doomed: &rustc_hash::FxHashMap<ValueId, Doom>,
) -> Option<(ValueId, &'static str)> {
    for block in &func.blocks {
        // The condition of an operation's own raise test goes with the
        // operation; its arguments are carried values like any other.
        let cut_condition = match &block.terminator {
            Terminator::Branch { cond, .. } if raise_check_cut(func, block, doomed).is_some() => {
                Some(*cond)
            }
            _ => None,
        };
        if let Some(&value) = operands_of_terminator(&block.terminator)
            .iter()
            .find(|value| Some(**value) != cut_condition && doomed.contains_key(value))
        {
            return Some((value, "control flow"));
        }
        if let Some(&param) = block.params.iter().find(|param| doomed.contains_key(param)) {
            return Some((param, "block parameter"));
        }
        let carried: Vec<&Vec<ValueId>> = match &block.terminator {
            Terminator::Jump { args, .. } => vec![args],
            Terminator::Branch {
                then_args,
                else_args,
                ..
            } => vec![then_args, else_args],
            Terminator::Return(_) | Terminator::Unreachable | Terminator::FellThrough => Vec::new(),
        };
        if let Some(&value) = carried
            .iter()
            .flat_map(|args| args.iter())
            .find(|value| doomed.contains_key(value))
        {
            return Some((value, "value carried to another block"));
        }
    }
    None
}

/// The jump that replaces `block`'s branch where the branch is a doomed
/// operation's own raise test
/// ([`nts_semantic_schema::GeneratedReason::RaiseCheck`]): cutting the
/// operation cuts its test, so evaluation carries on along the else-arm, and
/// the raise path goes with it. Only the condition position qualifies; the
/// else-arm's arguments must still survive the cut ([`uncuttable`]), and a
/// branch the source wrote is the statement's shape and is never taken here.
///
/// **Why the test is told apart by its origin.** A string-building operation
/// tests its result against the string limit and branches to a throw-only
/// block: `br exceeds, throw, done`. That is the shape of the source's
/// `if (refused() > 0) { throw e } else { y = 1 }` too, where taking the
/// else-arm would run `y = 1`, which cutting the statement does not. Only the
/// lowering knows which one it made, so it says so on the condition.
fn raise_check_cut(
    func: &Func,
    block: &Block,
    doomed: &rustc_hash::FxHashMap<ValueId, Doom>,
) -> Option<Terminator> {
    let Terminator::Branch {
        cond,
        else_target,
        else_args,
        ..
    } = &block.terminator
    else {
        return None;
    };
    (doomed.contains_key(cond)
        && func.values[cond.0 as usize].origin.generated
            == Some(nts_semantic_schema::GeneratedReason::RaiseCheck))
    .then(|| Terminator::Jump {
        target: *else_target,
        args: else_args.clone(),
    })
}

/// Take every doomed op out of its block, answering whether any was there.
///
/// **Progress is what the callers loop on, so it is measured, not assumed.**
/// `doomed` is seeded from every value the lowering made, including ops an
/// earlier round already cut, so it is never empty again after the first cut.
/// Answering "cut" for it while the reason the caller came back for was
/// something the seeds could not see made `nts hir` spin forever on a module
/// that read a refused interface field
/// (`tests/outcomes/a-module-reading-an-interface-field-whose-getter-was-refused`).
/// A round that cuts nothing declines, and the caller drops evaluation whole,
/// loudly.
fn cut(func: &mut Func, doomed: &rustc_hash::FxHashMap<ValueId, Doom>) -> bool {
    let mut removed = false;
    let carried_on: Vec<(usize, Terminator)> = func
        .blocks
        .iter()
        .enumerate()
        .filter_map(|(index, block)| Some((index, raise_check_cut(func, block, doomed)?)))
        .collect();
    for (index, terminator) in carried_on {
        func.blocks[index].terminator = terminator;
        removed = true;
    }
    for block in &mut func.blocks {
        let held = block.ops.len();
        block.ops.retain(|value| !doomed.contains_key(value));
        removed |= block.ops.len() != held;
    }
    removed
}

fn why_a_callee_is_missing(program: &Program, callee: &str) -> String {
    // **Which silence it is**, where `uncompiled` has nothing either. That
    // fallback was one sentence for two situations, and the Assistant lane's
    // `integrity` counts the difference: with the member half recorded, 269
    // cascades over the 27 runtime modules still blame a name with no refusal of
    // its own, and every one of them is a *plain function*.
    //
    // The larger group says something specific, so it should say it.
    // `extractSizeAlgorithm` is a generic: the program defines
    // `extractSizeAlgorithm<erased>`, `<str>` and `<viewu8>` and nothing under
    // the bare name, and `WritableStream<4943>#constructor` emits
    // `call extractSizeAlgorithm` -- a call naming none of the three. Nothing
    // refused it; the **call** is wrong, and it is the same defect as two statics
    // of one name emitting one call, which `8482afb63` fixed a table over. Saying
    // "refused above" there sends a reader looking for a refusal nobody made;
    // naming the instantiations points at the call.
    if let Some((_, reason)) = program
        .uncompiled
        .iter()
        .map(|entry| (&entry.name, &entry.reason))
        .find(|(name, _)| *name == callee)
    {
        return format!("and {reason}");
    }
    // **And a raising call names a raising instantiation**: `f@raises` against
    // `f<str>@raises`. Asked with the suffix on, the prefix test found nothing,
    // so the raising caller of a generic said "which nothing in this program
    // defines" where its ordinary twin named the instantiations -- the stream
    // `nextTick@raises` cascades, rootless only in their raising half.
    // Each half names only its own instantiations: an ordinary call lists no
    // `@raises` copy, and a raising call lists only those.
    let (stem, raising) = callee
        .strip_suffix(lower::RAISING_SUFFIX)
        .map_or((callee, false), |stem| (stem, true));
    let instantiated: Vec<&str> = program
        .funcs
        .iter()
        .filter(|func| {
            func.name.starts_with(stem)
                && func.name[stem.len()..].starts_with('<')
                && func.name.ends_with(lower::RAISING_SUFFIX) == raising
        })
        .map(|func| func.name.as_str())
        .take(3)
        .collect();
    if instantiated.is_empty() {
        return "which nothing in this program defines".to_owned();
    }
    format!(
        "which this program compiles only as instantiations ({}), so this call names none of \
         them",
        instantiated.join(", ")
    )
}

fn drop_callers_of_refused(lowered: &mut lower::Lowered) {
    loop {
        let mut owned = present_names(lowered);
        lower::catch_calls::stop_missing(lowered, &owned);
        if held_functions::stop_direct_calls(lowered, &owned) {
            owned = present_names(lowered);
        }
        // Recomputed each round, like `present`: dropping a body can be what
        // empties the next closure's method slot.
        let present = owned.iter().map(String::as_str).collect();
        let uncallable = uncallable_closures(lowered, &owned);
        // Module evaluation may hold one: see `held_functions`.
        let held = Held::of(lowered, &uncallable);
        let unavailable_fields = lowered
            .program
            .interface_access
            .unavailable(&lowered.program, &present);
        let mut refused = Vec::new();
        for func in &lowered.program.funcs {
            // Over the ops each block still *holds*, not over `func.values`.
            // A value list keeps everything the lowering ever made, including
            // what a pass has since taken out of the control flow -- so
            // scanning it makes an excised call look present forever, and the
            // loop below re-excises nothing and never terminates. A call that
            // is in no block cannot run.
            let missing = lower::catch_calls::placed_blocks(
                func,
                lowered.arrivals.module_statements.contains_key(&func.name),
            )
            .flat_map(|(_, block)| block.ops.iter())
            .find_map(|value| {
                let op = &func.values[value.0 as usize];
                if let Some(name) = refused::missing_callee(func, *value, &owned) {
                    return Some((name.to_owned(), op.origin.clone()));
                }
                match &op.kind {
                    _ if func.name == lower::MODULE_INIT && held.lost.contains_key(value) => {
                        let lost = held.lost.get(value)?;
                        Some((lost.clone(), op.origin.clone()))
                    }
                    // Holding a closure whose method was refused is as
                    // fatal as calling the function directly, and quieter:
                    // the call would not link, and this compiles.
                    //
                    // **`ObjectNew` and not only `ClosureStatic`, and the
                    // gap between them was a segfault.** A closure with no
                    // captures is a singleton and arrives as
                    // `ClosureStatic`; one the lowering gives a frame
                    // arrives as `object.new frame : managed<closure#0>`,
                    // and that is most of them. So a refused arrow body left
                    // the *signature's* declaration shell in the dispatch
                    // table -- a function whose one block is `unreachable`,
                    // which is `__builtin_unreachable()` in C -- and the
                    // indirect call jumped into it.
                    //
                    // Reported by the React lane: `k in c` written as a plain
                    // function refuses and cascades correctly, and the same
                    // expression written in an arrow compiled and died with
                    // signal 11. A guard that runs on one path only, and the
                    // path it missed is the common one.
                    //
                    // `uncallable` is keyed by closure type, so an ordinary
                    // object's allocation finds nothing here and this is not
                    // a test of every `ObjectNew` in the program.
                    OpKind::ClosureStatic | OpKind::ObjectNew { .. } => match &op.ty {
                        HirType::Managed(ManagedType::Object(ty))
                            if func.name != lower::MODULE_INIT =>
                        {
                            uncallable
                                .get(ty)
                                .map(|lost| (lost.clone(), op.origin.clone()))
                        }
                        _ => None,
                    },
                    _ => lowered
                        .program
                        .interface_access
                        .missing_dependency(func, &op.kind, &unavailable_fields)
                        .map(|name| (name.to_owned(), op.origin.clone())),
                }
            });
            if let Some((name, origin)) = missing {
                refused.push((func.name.clone(), name, origin));
            }
        }
        if refused.is_empty() {
            retire_unavailable_fields(lowered, &unavailable_fields);
            return;
        }
        for (caller, callee, origin) in refused {
            // The module initializer is a *sequence of independent statements*,
            // and dropping it whole costs a module every global it has for one
            // refused call. Twelve of the node profile's twenty-two modules lost
            // theirs that way -- `channel` alone darkened five -- and the shape
            // is always the same: one statement near the end calls something
            // refused, so `osInformation` is never assigned and ten exports that
            // have nothing to do with it are dropped as reading an unwritten
            // global.
            //
            // Three instruments read that wrongly, which is why it survived
            // every measurement: `emit-c` says "no function of that name was
            // compiled", which reads as an export-table problem; `hir` reports
            // no refusal on any of the ten lines, because nothing is wrong with
            // them; and a chain-root analysis names the *consts* as roots.
            //
            // So the statements that depend on the refused call are excised and
            // the rest of the evaluation still runs. `excise_from_initializer`
            // says whether it could, and where it could not this falls back to
            // dropping the whole thing, which is what it always did.
            if caller == lower::MODULE_INIT
                && excise_from_initializer(
                    lowered,
                    &present_names(lowered),
                    &uncallable,
                    &Unset::stale(lowered),
                )
            {
                continue;
            }
            // **"Refused above" is a claim about the output, and it is not
            // always true.** A callee can be missing because it was refused --
            // the common case, and there is a diagnostic above to find -- or
            // because nothing ever declared it, which no diagnostic reports
            // because nothing went wrong anywhere a source line points at.
            // `hir::generics` records the second shape twice in its own
            // comments: "with no refusal above", on a reader who went looking
            // and found nothing.
            //
            // `uncompiled` is where a pass that drops a name says why. Read
            // here, the sentence names the cause instead of asserting a
            // refusal the reader cannot find: an interface method with no
            // implementer says so, and everything else still reads as before.
            let why = why_a_callee_is_missing(&lowered.program, &callee);
            let diagnostic = nts_diagnostics::Diagnostic::error(
                "NTS1003",
                format!("`{caller}` cannot be compiled because it calls `{callee}`, {why}"),
                origin.location,
            );
            // Module evaluation itself, which excision above could not cut:
            // dropped whole.
            if lower::evaluates_module_scope(&caller) {
                lowered.cut_module_evaluation(diagnostic);
            } else {
                lowered.diagnostics.push(diagnostic);
            }
            // **And recorded, not only reported.** The comment above already
            // knew the symptom -- "`emit-c` says *no function of that name was
            // compiled*, which reads as an export-table problem" -- and the
            // cause is that `uncompiled` held only what `note_uncompiled` saw,
            // which is a function refused *at* its own body. A caller dropped
            // here was in neither list, so the napi wrapper had nothing to say
            // about it and fell back to reporting its absence.
            //
            // The Node lane counted **105** such lines across 26 modules, each
            // telling a reader a name is missing and sending them nowhere,
            // against 257 declines that do name a reason. `fs` alone is 59.
            //
            // The same omission as `drop_orphaned_bodies` one layer down, found
            // the same day and for the same reason: a pass that removes
            // something is the only thing that knows why, and a diagnostic is
            // read by a person while a list is read by the next pass.
            //
            // **The same sentence the line above carries.** This recorded a
            // hardcoded `which was refused above` while `why` -- the root, just
            // resolved, twenty lines up -- sat in scope unused. So the NTS1003
            // a reader sees named the cause and the entry the *napi wrapper*
            // reads did not, and the wrapper prints its entry verbatim
            // (`codegen/napi/src/lib.rs:3382`).
            //
            // Measured before the change: **8,139 of 12,110** cascade lines
            // across 25 `runtime/node` modules ended in the bare fallback, and
            // **184 of 184** wrapper lines that name a callee did. Every export
            // ranking this repository has produced was built by chasing the
            // third that carried a root.
            //
            // A cascade of a cascade composes, which is the point: `a` calls
            // `b` calls `c`, and `a`'s entry now carries what stopped `c`.
            if !lowered
                .program
                .uncompiled
                .iter()
                .map(|entry| (&entry.name, &entry.reason))
                .any(|(at, _)| *at == caller)
            {
                lowered
                    .program
                    .uncompiled
                    .push(crate::hir::Uncompiled::refused(
                        caller.clone(),
                        format!("it calls `{callee}`, {why}"),
                    ));
            }
            held_functions::drop_bodies(lowered, &std::iter::once(caller).collect());
        }
    }
}

/// should call this.
/// Hold each field and each module-scope variable as narrowly as its contents
/// allow, before the bodies that read them are specialized.
///
/// `number` is a double, but a slot every store puts a small whole number into
/// holds one every time -- and an `int32` is half the storage and integer
/// arithmetic on the other side of the load.
///
/// Two of the three kinds of storage. [`elements`] is the third and runs after
/// this, because what an array holds depends on what the fields feeding it were
/// narrowed to.
/// Operations whose answer is one of their own operands, in every function.
/// Every reader of an entry that lost a supplier's body is refused or cut by
/// now, so the entry has nothing left to answer: drop its declared shell from
/// the program and its row from every table.
fn retire_unavailable_fields(
    lowered: &mut lower::Lowered,
    unavailable: &rustc_hash::FxHashMap<u32, String>,
) {
    let slots: rustc_hash::FxHashSet<u32> = unavailable.keys().copied().collect();
    let shells = lowered.program.interface_access.retire(&slots);
    if shells.is_empty() {
        return;
    }
    lowered
        .program
        .funcs
        .retain(|func| !shells.contains(&func.name));
    for layout in &mut lowered.program.layouts {
        layout.methods.retain(|slot, _| !slots.contains(slot));
    }
}

/// A call to a function that only hands back one of its parameters is that
/// argument.
///
/// Not inlining: no body is copied, so the whole-function facts `0027` keeps
/// small functions for are untouched -- the callee stays, for every caller this
/// does not reach. What it buys is what a C compiler finds on its own and the
/// backends that have none do not: `widen(value: unknown) { return value }`
/// called on an erased number left the erasure, its tag read and its unerase
/// behind a call, and the Wasm lane's `eraseNumbers` kernel ran 7.5x behind
/// node. With the argument in its place, the tag read and the unerase see the
/// erasure and fold.
///
/// Only an exact forwarder: one block, nothing in it but parameters, returning
/// an ordinary parameter at the type it declared it, called directly with no
/// frame -- so the answer is the argument and nothing else happens.
///
/// A forwarder whose every call was answered has no caller left, and is pruned
/// here as reachability would have: left in place it is a `static` function
/// nothing calls, which C's `-Wunused-function` refuses. Answers how many calls
/// were forwarded and how many functions that left unreachable.
fn forward_identities(program: &mut Program, roots: reachable::Roots<'_>) -> (usize, usize) {
    let forwards: rustc_hash::FxHashMap<String, usize> = program
        .funcs
        .iter()
        .filter_map(|func| {
            let [block] = func.blocks.as_slice() else {
                return None;
            };
            let Terminator::Return(Some(value)) = block.terminator else {
                return None;
            };
            let OpKind::Param(at) = func.value(value).kind else {
                return None;
            };
            let param = func.params.get(at as usize)?;
            (block
                .ops
                .iter()
                .all(|op| matches!(func.value(*op).kind, OpKind::Param(_)))
                && matches!(
                    param.shape,
                    ParamShape::Ordinary | ParamShape::TextDestination
                )
                && param.ty == func.return_type)
                .then(|| (func.name.clone(), at as usize))
        })
        .collect();
    if forwards.is_empty() {
        return (0, 0);
    }
    let mut forwarded = 0;
    for func in &mut program.funcs {
        let mut answer: rustc_hash::FxHashMap<ValueId, ValueId> = rustc_hash::FxHashMap::default();
        for block in &func.blocks {
            for value in &block.ops {
                let op = func.value(*value);
                let OpKind::Call {
                    callee: Callee::Direct(name),
                    args,
                    frame: None,
                } = &op.kind
                else {
                    continue;
                };
                if let Some(&at) = forwards.get(name)
                    && let Some(&argument) = args.get(at)
                    && func.value(argument).ty == op.ty
                {
                    answer.insert(*value, argument);
                }
            }
        }
        if answer.is_empty() {
            continue;
        }
        forwarded += answer.len();
        let of = |value: ValueId| answer.get(&value).copied().unwrap_or(value);
        for block in &mut func.blocks {
            block.ops.retain(|value| !answer.contains_key(value));
            simplify::substitute_terminator(&mut block.terminator, of);
        }
        for op in &mut func.values {
            simplify::substitute(&mut op.kind, of);
        }
        // The call is gone from its block but not from the arena, which is what
        // reachability walks: left as a call it would keep the forwarder alive.
        // It is its argument, so it says so.
        for (call, argument) in &answer {
            func.values[call.0 as usize].kind = OpKind::Convert(*argument);
        }
    }
    let orphaned = if forwarded > 0 {
        reachable::prune(program, roots)
    } else {
        0
    };
    (forwarded, orphaned)
}

/// `simplify` over every function, then the branches the tags it decided
/// leave: a comparison of two constants and the branch on it.
///
/// Deciding one can leave the arm it ruled out with nothing jumping to it,
/// which the verifier refuses as `Unreachable`, so the blocks go too -- the
/// same pair lowering runs, for the same reason (`fold::decided_branches`).
/// `collect_orphans` takes their values.
///
/// A ruled-out arm can hold a function's last call, so the call graph is
/// pruned again, as after every other pass that removes calls. A `throw new
/// RangeError(...)` behind a check that folds kept that class's `toString`
/// (the runtime prints an uncaught error by it); with the throw gone nothing
/// calls it, and a C `static` nothing calls is refused under `-Werror`
/// (`compiler/core/tests/programs/a-throw-behind-a-check-that-folds`). The
/// walk reads the blocks as they are after the decision, so a throw that
/// stays keeps what prints it.
fn simplify_and_decide(program: &mut Program, roots: reachable::Roots<'_>) -> usize {
    let simplified = simplify_all(program);
    let decided = fold::decided_branches(program);
    if decided > 0 {
        dce::prune_unreachable_blocks(program);
        reachable::prune(program, roots);
    }
    simplified + decided
}

fn simplify_all(program: &mut Program) -> usize {
    program.funcs.iter_mut().map(simplify::simplify).sum()
}

/// Call a closure directly where the field it came from can hold only one.
///
/// Run before `reshape_calls`, so a call this makes direct is a call the
/// inliner can inline and the interprocedural analysis can read a callee's
/// facts through. A dispatch is opaque to both, and that opacity is most of
/// what it costs: `benchmarks/cases/optional-chain` went 87.98 us to 35.17 us on
/// this, and `tests/memory/callback-field` went from 35 counting
/// operations to 1 — a reference cannot be borrowed across a call nothing can
/// name, which is record 0091's shape.
fn devirtualize_closures(program: &mut Program) -> usize {
    let held = fields::closures(program);
    fields::devirtualize(program, &held)
}

fn narrow_storage(program: &mut Program, analyses: &[flow::Analysis], roots: reachable::Roots<'_>) {
    let outward = reachable::root_names(program, roots)
        .into_iter()
        .chain(reachable::callback_names(program))
        .collect();
    let storage = fields::StorageGroups::build(program);
    let exposed = exposure::analyze(&storage, &outward);
    let widths = fields::representations(&storage, analyses, &exposed.fields);
    fields::narrow(program, &widths);

    // A global had no analysis at all until this, so every read of one was TOP
    // -- and a TOP in a loop makes the arithmetic after it floating point
    // whatever the slot holds. The width below is the smaller half of that; the
    // facts `globals::analyze` puts into the fixpoint are the rest.
    let facts = globals::analyze(program, analyses);
    let widths = globals::representations(program, &facts);
    globals::narrow(program, &widths);

    // An integral array element permits integer dispatch and smaller storage.
    // It obeys the same external-mutation boundary as fields.
    let facts = elements::analyze(program, analyses, &exposed.elements);
    let widths = elements::representations(program, &facts);
    elements::narrow(program, &widths);
}

/// What the provider inserts: reference counting's retains and releases, or,
/// without counting, the sink that keeps a floating `GObject` the program's
/// rather than the first container's (`floating`).
#[derive(Default)]
struct ProvidedMemory {
    slot_versions: contents::Versioning,
    counting: rc::Report,
    contents: contents::Report,
    entry_decisions: Vec<own::EntryDecision>,
    accumulators: accumulators::Report,
}

fn optimize_contents(
    program: &mut Program,
    options: &PreparationOptions<'_>,
    observe_contents: bool,
    foreign_counts: bool,
    memory_solves: &mut Vec<memory::Solve>,
    mut cycle_seal: Option<&mut memory::CycleSeal>,
) -> (accumulators::Report, contents::Inputs, bool) {
    let provider = options.provider;
    let native = matches!(
        options.backend,
        backend::Backend::C | backend::Backend::Llvm
    );
    let candidates = if options.specialize_numbers {
        accumulators::discover(program)
    } else {
        accumulators::Discovery::default()
    };
    let facts = memory::Contents::for_preparation(
        program,
        provider,
        native,
        &candidates,
        observe_contents,
        foreign_counts,
    );
    memory_solves.extend(facts.as_ref().map(|facts| memory::Solve {
        revision: memory::SolveRevision::BeforeCounting,
        work: facts.work(),
    }));
    let layouts = facts
        .as_ref()
        .filter(|_| native)
        .map_or_else(tables::NativeLayouts::default, |facts| {
            tables::plan_native_layouts(program, facts)
        });
    let mut inputs = facts
        .as_ref()
        .filter(|_| provider == Memory::ReferenceCounting)
        .map_or_else(contents::Inputs::default, contents::Inputs::of);
    let numeric = candidates.plan(program, facts.as_ref());
    // Claims are decided on the same proof. A proved one is licensed before
    // the rewrites, and what lowering converted of it as an erased value
    // folds back to its narrow form, which they carry to the raw read with
    // its other uses; an unproved one's uses take the read's own payload
    // last, which neither rewrite touches.
    let claims = claims::Plan::of(program, facts.as_ref());
    let licensed = claims.license(program, native);
    // A proved claim's tag tests are constants now; what they guarded (a
    // symbol's `TypeError`) is unreachable.
    if licensed.folded != 0 && fold::decided_branches(program) != 0 {
        dce::prune_unreachable_blocks(program);
    }
    if licensed.proved != 0
        && let Some(seal) = cycle_seal.as_deref_mut()
    {
        seal.checkpoint(program, "claims::Plan::license");
    }
    let changed_layouts = !layouts.is_empty();
    let accumulators = numeric.apply(program);
    if accumulators.rewritten != 0
        && let Some(seal) = cycle_seal.as_deref_mut()
    {
        seal.checkpoint(program, "accumulators::Plan::apply");
    }
    let rewritten = layouts.apply(program);
    if changed_layouts && let Some(seal) = cycle_seal.as_deref_mut() {
        seal.checkpoint(program, "tables::NativeLayouts::apply");
    }
    if changed_layouts {
        tables::readonly_loops::optimize(program);
    }
    if provider == Memory::ReferenceCounting {
        inputs.map_raw_reads(rewritten);
    }
    let claimed = claims.apply(program);
    if claimed.unproved != 0
        && let Some(seal) = cycle_seal
    {
        seal.checkpoint(program, "claims::Plan::apply");
    }
    (
        accumulators,
        inputs,
        changed_layouts || claimed.unproved > 0,
    )
}

fn elide_contents(
    program: &mut Program,
    cleanup: contents::CleanupPlan,
    cycle_seal: Option<&mut memory::CycleSeal>,
) -> contents::Report {
    let report = contents::elide(program, cleanup);
    if !report.elisions.is_empty()
        && let Some(seal) = cycle_seal
    {
        seal.checkpoint(program, "contents::elide");
    }
    report
}

#[expect(
    clippy::too_many_lines,
    reason = "the ownership passes and their collector provenance are kept in execution order"
)]
fn provide(
    program: &mut Program,
    options: &PreparationOptions<'_>,
    observe_contents: bool,
    foreign_counts: bool,
    memory_solves: &mut Vec<memory::Solve>,
    mut cycle_seal: Option<&mut memory::CycleSeal>,
) -> Result<ProvidedMemory, nts_diagnostics::Diagnostic> {
    macro_rules! checkpoint {
        ($pass:literal) => {
            if let Some(seal) = cycle_seal.as_deref_mut() {
                seal.checkpoint(program, $pass);
            }
        };
    }
    match options.provider {
        Memory::ReferenceCounting => {
            let mut entry_decisions = own::entries::materialize(program);
            let changed_entries = own::entries::implementations(&entry_decisions)
                .next()
                .is_some();
            if changed_entries && let Some(seal) = cycle_seal.as_deref_mut() {
                for (original, body) in own::entries::implementations(&entry_decisions) {
                    seal.copy_body(original, body);
                }
                seal.checkpoint(program, "own::entries::materialize");
            }
            // Materialization redirects direct callers to private bodies. A
            // borrowed source entry can now be unreachable under closed roots;
            // leaving its unknown arguments here would veto the surviving
            // callers' slot contracts. Use the same reachability owner as the
            // later prune, before taking any ownership snapshot. Open roots
            // retain their borrowed entries; unknown roots grant no pruning.
            if changed_entries
                && let Some(reachable::OwnedRoots::Entry(entries)) = program.roots.clone()
            {
                reachable::prune(program, reachable::Roots::Entry(&entries));
                checkpoint!("reachable::prune after entry materialization");
            }
            let mut summaries =
                own::summarize_with_foreign_counts(program, &program.layouts, foreign_counts);
            let slot_versions = contents::slots::versioning::materialize(program, &summaries);
            if !slot_versions.lineage.is_empty()
                && let Some(seal) = cycle_seal.as_deref_mut()
            {
                for copy in &slot_versions.lineage {
                    seal.copy_body(&copy.source, &copy.function);
                    seal.follow(
                        &copy.source,
                        &copy.function,
                        copy.operations.iter().map(|(&new, &old)| (old, new)),
                    );
                }
                seal.checkpoint(program, "contents::slots::versioning::materialize");
            }
            own::entries::record_slot_copies(&mut entry_decisions, &slot_versions.lineage);
            if !slot_versions.versions.is_empty()
                && let Some(reachable::OwnedRoots::Entry(entries)) = program.roots.clone()
            {
                reachable::prune(program, reachable::Roots::Entry(&entries));
                checkpoint!("reachable::prune after slot versioning");
            }
            let (accumulators, inputs, changed_layouts) = optimize_contents(
                program,
                options,
                observe_contents,
                foreign_counts,
                memory_solves,
                cycle_seal.as_deref_mut(),
            );
            if changed_layouts || !slot_versions.versions.is_empty() {
                summaries =
                    own::summarize_with_foreign_counts(program, &program.layouts, foreign_counts);
            }
            let cleanup = inputs.prepare(program);
            let mut counted = rc::insert_summarized(program, &summaries)?;
            checkpoint!("rc::insert_summarized");
            let contents = elide_contents(program, cleanup, cycle_seal);
            counted.retains -= contents.inserted_retains_removed;
            counted.releases -= contents.inserted_releases_removed;
            Ok(ProvidedMemory {
                slot_versions,
                counting: counted,
                contents,
                entry_decisions,
                accumulators,
            })
        }
        Memory::NoGc => {
            let (accumulators, _, _) = optimize_contents(
                program,
                options,
                observe_contents,
                foreign_counts,
                memory_solves,
                None,
            );
            floating::sink(program);
            Ok(ProvidedMemory {
                accumulators,
                ..ProvidedMemory::default()
            })
        }
        Memory::HostGc => {
            let (accumulators, _, _) = optimize_contents(
                program,
                options,
                observe_contents,
                foreign_counts,
                memory_solves,
                None,
            );
            // Lowering also records native frame lifetimes (`for await`).
            // Host references need no such ownership operations. Keep foreign
            // counted handles: a host GC cannot discharge their contract, and
            // the managed driver must diagnose any surviving marker.
            for func in &mut program.funcs {
                let values = &func.values;
                for block in &mut func.blocks {
                    block.ops.retain(|id| {
                        if let OpKind::Retain(of) | OpKind::Release(of) = values[id.0 as usize].kind
                        {
                            return !values[of.0 as usize].ty.may_hold_a_reference();
                        }
                        true
                    });
                }
            }
            Ok(ProvidedMemory {
                accumulators,
                ..ProvidedMemory::default()
            })
        }
    }
}

/// Numbers proven into integers across the whole program: folding, bounds,
/// storage, signatures and then bodies, each on a fresh analysis. Answers how
/// many values were specialized, conversions inserted and checks removed.
fn specialize_numbers_of(
    program: &mut Program,
    roots: reachable::Roots<'_>,
) -> (usize, usize, usize) {
    let (mut specialized, mut conversions, mut checks_removed) = (0, 0, 0);
    // Before anything is analyzed: where it succeeds, every analysis below
    // starts from a program whose arrays cannot grow, which is what lets it
    // trust an allocated length at all.
    checks_removed += bounds::prove_stores_cannot_grow(program, roots);
    // Analyzed as a program rather than a function at a time: a parameter is
    // written by callers and a call's result by the callee, and neither is
    // visible from inside.
    let analyses = interprocedural::analyze_program(program, roots);
    for (func, analysis) in program.funcs.iter_mut().zip(&analyses) {
        // Folding first, because a folded constant is a smaller thing to
        // specialize and because a coercion of a known value should never
        // reach the backend as a call.
        fold::fold(func, analysis);
        fold::whole_indices(func, analysis);
    }

    // Re-analyzed, since folding changed what the operations are — and a
    // folded return value is a sharper fact for every caller.
    let analyses = interprocedural::analyze_program(program, roots);

    // Bounds first, because proving an access safe *sharpens the facts*
    // rather than merely removing a test. A `charCodeAt` that might be out
    // of range might be NaN, and a NaN cannot be an integer -- so a scan by
    // code unit stayed floating point until this ran, and running it after
    // specialization was too late to matter. It runs again at the end, for
    // what specialization itself sharpens.
    let lengths = bounds::ProgramLengths::of(program, &analyses);
    for (func, analysis) in program.funcs.iter_mut().zip(&analyses) {
        checks_removed += bounds::eliminate_checks(func, analysis, &lengths);
    }

    let analyses = interprocedural::analyze_program(program, roots);
    narrow_storage(program, &analyses, roots);

    // Signatures before bodies. A parameter narrowed to an integer changes
    // what its body can prove about everything derived from it, and every
    // caller converts to the narrower type rather than widening back.
    let outward: rustc_hash::FxHashSet<String> = reachable::root_names(program, roots)
        .into_iter()
        .map(str::to_owned)
        .collect();
    // A root's arguments are unknowable, but almost every one of them is a
    // whole number. One test at the boundary makes that a fact the analysis
    // below can use, at the cost of a copy of the body.
    guards::install(program, &outward);

    let analyses = interprocedural::analyze_program(program, roots);
    // A copy taking whole numbers proves a count of one to be a count.
    for (func, analysis) in program.funcs.iter_mut().zip(&analyses) {
        fold::whole_indices(func, analysis);
    }
    signatures::specialize(program, &analyses, &outward);
    // A test that bought nothing is a test and a copy for nothing. Whether
    // it bought anything is only knowable now.
    if guards::retract(program) > 0 {
        reachable::prune(program, roots);
    }
    let expected = signatures::expected(program);

    let analyses = interprocedural::analyze_program(program, roots);
    // A caller inside the program that already proves what a guard tests calls
    // the guard's copy directly; `specialize` then converts its arguments to
    // the copy's narrower parameters, as for any call.
    guards::call_whole_directly(program, &analyses);
    for (func, analysis) in program.funcs.iter_mut().zip(&analyses) {
        let report = specialize::specialize(func, analysis, &expected);
        specialized += report.specialized;
        conversions += report.conversions;
    }
    (specialized, conversions, checks_removed)
}

#[must_use]
pub fn prepare_unverified(snapshot: &SemanticSnapshot, options: &Options<'_>) -> Prepared {
    RawProgram::lower(snapshot, options.entry_files, options.foreign)
        .into_unverified(&PreparationOptions::from(options))
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum MemoryObservation {
    Off,
    Report,
    Emission,
    Contents,
}

struct EarlyPreparation {
    program: Program,
    cycle_seal: Option<memory::CycleSeal>,
    foreign_counts: bool,
    memory: Option<memory::Report>,
    memory_solves: Vec<memory::Solve>,
    untested: Vec<verify::Invalid>,
    rejected: Vec<nts_diagnostics::Diagnostic>,
    diagnostics: Vec<nts_diagnostics::Diagnostic>,
    cloned: usize,
    copied: usize,
    devirtualized: usize,
    specialized: usize,
    conversions: usize,
    checks_removed: usize,
    erased_reads_answered: usize,
    pruned: usize,
    framed: usize,
    cohorts: usize,
    simplified: usize,
    narrowed: usize,
}

/// Refuse a module that waits while it is evaluated, in a product a host enters.
///
/// A library, a Node addon and a JVM class are loaded by a call that returns
/// before such a module has finished, and nothing tells the caller when it has:
/// an export called then would read bindings that do not exist yet. An
/// executable has no caller.
fn refuse_waiting_modules_in_a_library(lowered: &mut lower::Lowered) {
    if lowered.program.entry_unwind != Some(EntryUnwind::Resuming) {
        return;
    }
    let Some(awaited) = lowered
        .program
        .funcs
        .iter()
        .find(|func| func.name == lower::MODULES_UNSETTLED)
        .map(|func| func.origin.location)
    else {
        return;
    };
    let why = "a top-level `await` in a library, a Node addon or a JVM class, whose caller has no \
               way to know when the module has finished evaluating, is not supported; an \
               executable (`--main`) waits for it";
    lowered.cut_module_evaluation(nts_diagnostics::Diagnostic::error(
        "NTS1001",
        why.to_owned(),
        awaited,
    ));
    lowered.program.uncompiled.push(Uncompiled::refused(
        lower::MODULE_INIT.to_owned(),
        why.to_owned(),
    ));
    lowered
        .program
        .funcs
        .retain(|func| func.name != lower::MODULE_INIT && func.name != lower::MODULES_UNSETTLED);
}

#[expect(
    clippy::too_many_lines,
    reason = "the passes in their order, one statement each: split, the order is no longer in one place"
)]
fn prepare_early(
    mut lowered: lower::Lowered,
    foreign: rustc_hash::FxHashMap<String, runtime::ForeignCall>,
    options: &PreparationOptions<'_>,
    observation: MemoryObservation,
) -> EarlyPreparation {
    let specialize_numbers = options.specialize_numbers;
    // First: whether this backend provides each helper a `typeof` asks about,
    // so that the comparison, its branch and the arm the backend cannot run
    // fold away before anything reads them (`features`).
    features::fold_provided(&mut lowered.program, options.provided);
    let untested = string_limit::untested(&lowered.program)
        .into_iter()
        .map(|(at, value)| verify::Invalid::UntestedRefusal {
            func: lowered.program.funcs[at].name.clone(),
            value,
        })
        .collect();
    // Before the check, and every analysis after it, reads them.
    lowered.program.targets = options.targets;
    lowered.program.roots = Some(options.roots.to_owned());
    lowered.program.backend = Some(options.backend);
    lowered.program.entry_unwind = Some(options.entry_unwind);
    linked_sources::settle(&mut lowered, options.roots);
    // On the program the lowering produced, before any pass renumbers a value
    // the lowering recorded an obligation about.
    let mut rejected = std::mem::take(&mut lowered.rejected);
    rejected.extend(obligations::take_checked(
        &mut lowered.program,
        &lowered.arrivals.at_signature,
    ));
    // Before `settle`, whose callback check reads it.
    lowered.program.callbacks_checkpoint = options.callbacks_checkpoint;
    lowered.program.foreign = foreign;
    stack_checks::prepare(&mut lowered.program, options.backend);
    // After the stack checks, as every body `settle` drops: their call graph
    // reads what each closure field was seen to hold.
    refuse_waiting_modules_in_a_library(&mut lowered);
    // Before anything reads an element: a packed type's hole marks fold away
    // here, so nothing after sees them, and a holey type's reads take their
    // checks (`holes::settle`).
    holes::settle(&mut lowered.program);
    settle(&mut lowered);
    table_results::guard(&mut lowered.program);
    settle_host_handles(&mut lowered, options.provider);
    materialize_null_globals(&mut lowered);
    unset_bindings::end_at_stops(&mut lowered);
    let mut program = lowered.program;

    // Before prune clears absent method names: a refused override is not an
    // unreachable slot when a kept base method can still dispatch through it.
    held_functions::guard(&mut program, &lowered.refused_functions);
    refused::guard_slots(&mut program);

    // First, before anything expensive. Everything that survives here gets
    // analyzed interprocedurally, specialized, proven and emitted, and a
    // function nothing can call should pay for none of that.
    let mut pruned = reachable::prune(&mut program, options.roots);
    let folded_validation = views::fold_method_validation(&mut program);
    let settled_species = views::settle_species_tests(&mut program);
    if folded_validation || settled_species {
        fold::decided_branches(&mut program);
        dce::prune_unreachable_blocks(&mut program);
        pruned += reachable::prune(&mut program, options.roots);
    }
    // Before a reader can be copied into its caller, which reads by its name.
    let open_json = json_trees::builds_one(&program);
    // Before the first analysis of calls, to which the shared arms are a
    // function like any other.
    keyed_arms::share(&mut program);

    unerase::type_scalar_arrays(&mut program);
    let devirtualized = devirtualize_closures(&mut program);

    let (cloned, copied, dropped) = reshape_calls(&mut program, options.roots);
    // A call through a receiver the whole program gives only a few classes, as
    // a test per class; then the arms' closure calls, which now have a class,
    // made direct. See `class_sets`.
    if class_sets::guard_calls(&mut program, options.roots) > 0 {
        let held = fields::closures(&program);
        fields::devirtualize(&mut program, &held);
    }
    let (forwarded, orphaned) = forward_identities(&mut program, options.roots);
    let pruned = pruned + dropped + orphaned;
    let unions_split = split_unions(&mut program);
    interface_access::materialize(&mut program);
    // After the copies that give a call its class, so that only an access
    // through an interface whose class is lost is tested.
    interface_fields::guard(&mut program);
    if open_json {
        json_trees::guard(&mut program);
    }
    // A field dispatch only a few classes move the field for, as a test for
    // each: after the guard, so it sees only the calls `materialize` made.
    small_dispatch::answer_by_class(&mut program);
    written_roots::narrow(&mut program, options.roots);
    written_storage::narrow(&mut program);

    // Before the numbers are specialized, so that a field which is only ever a
    // local variable's worth of state is typed like one. See `scalarize`. A
    // constructor whose every call it took apart is called by nothing after,
    // and goes as an inlined body's callee does.
    if scalarize::scalarize(&mut program) > 0 {
        reachable::prune(&mut program, options.roots);
    }

    let (specialized, mut conversions, checks_removed) = if specialize_numbers {
        specialize_numbers_of(&mut program, options.roots)
    } else {
        (0, 0, 0)
    };

    // Identities become visible only once specialization has decided
    // representations: `x | 0` is a coercion until `x` is known to be an `i32`,
    // and then it is nothing. Removing them here keeps every pass below from
    // tracking values that are copies of other values.
    let narrowed = narrow_widths(&mut program) + shed_erasure(&mut program) + unions_split;

    for func in &mut program.funcs {
        bounds::expand_presence_tests(func);
    }
    // Before the decision below takes the arms it leaves unreachable.
    let known_entries = present_entries::fold(&mut program, options.roots);
    let mut simplified =
        simplify_and_decide(&mut program, options.roots) + forwarded + known_entries;
    // A class test whose classes nothing makes any more is decided too, and the
    // arm it rules out can hold the only maker of another class: to a fixpoint,
    // which ends because each round takes a test away. An allocation taken
    // apart above is collected first, so that it makes nothing.
    while unmade_classes::asks(&program) {
        collect_orphans(&mut program);
        if unmade_classes::settle_tests(&mut program) == 0 {
            break;
        }
        simplified += simplify_and_decide(&mut program, options.roots);
    }

    // Reconcile *after* the passes that rewrite operands, not before.
    //
    // It ran before `shed_erasure` at first, which was too early: that pass
    // removes `x | 0` once `x` is known to be an `i32`, and removing an
    // identity means every reader of it moves to the value underneath -- which
    // may be of another type than the one the reader was reconciled against.
    // The unit tests caught it where two corpora did not, on a `+` whose right
    // operand went back to being an `i64` under a `double`.
    // Before `reconcile`, which is what fixes up the operand types the new
    // arithmetic arrives with, and before `dce`, which collects the call it
    // leaves behind. See [`substring`].
    // Counted with the simplifications: a substring answered from its
    // endpoints is an operation that turned out to be its own operands, which
    // is what that number means.
    simplified += program
        .funcs
        .iter_mut()
        .map(substring::elide)
        .sum::<usize>();

    conversions += reconcile(&mut program);

    // **The same rule again, now that the stores have their fields' types.**
    //
    // `simplify` above runs before `reconcile`, and a field read whose answer
    // was just written is declined there whenever the two disagree about
    // machine type -- which a stored literal always does: it is lowered as the
    // `f64` the expression had, and the load has already been narrowed to the
    // field's `i32`. So `c.seed = 5; return c.seed` did not forward while
    // `c.seed = (…) & 65535; return c.seed` did, the mask having made the
    // stored value an `i32` before either pass saw it.
    //
    // The evidence for that was not reachable from any dump, which is what made
    // it worth fixing rather than documenting: `nts hir` shows `f64` on both
    // sides and `nts hir --prepared` shows `i32` on both sides, and the
    // mismatch exists only between them. The JVM lane read both, found matching
    // types and a pass that declined anyway, and was one command from reporting
    // it broken.
    //
    // Here rather than folded into `simplify`: before `dce`, which collects the
    // loads this leaves unread, and still before `rc::insert`, which is what
    // keeps the counts on the program this leaves behind.
    simplified += program
        .funcs
        .iter_mut()
        .map(simplify::forward_stores)
        .sum::<usize>();

    // A settled string field is read once per object: out of the loops its
    // object outlives, and once along a dominating chain (`cse`). After
    // forwarding, which answers a read from its own store first, and before
    // the orphans it leaves are collected and before ownership, which places
    // the counts on what this leaves.
    simplified += cse::settled_reads_once(&mut program, options.roots);

    // Specialization orphans values by design — a folded constant leaves its
    // unfolded original with no readers — and the C emitter declares a local for
    // everything it assigns.
    collect_orphans(&mut program);

    // A read a fold answered as a constant is an orphan the collection above
    // took out of its block, and a global those leave unread is written for
    // nothing. Before escape and ownership, so the value is placed and counted
    // as one nothing stores; its orphans, a value only the store used, go
    // with it. A counted foreign handle's store stays: the host sees it held.
    simplified += drop_unread_global_stores(
        &mut program,
        if options.provider == Memory::ReferenceCounting {
            StoreDuty::InertOnly
        } else {
            StoreDuty::None
        },
    );

    // What the first bounds pass left checked on an erased slot answers
    // `undefined` out of range rather than trapping. After that pass, so a
    // proven read keeps its load; before escape and counting, which have to see
    // the call that replaces it.
    let erased_reads_answered = program
        .funcs
        .iter_mut()
        .map(bounds::answer_erased_reads)
        .sum();

    // Entry sharing, memory, regions and reference counting use the same
    // foreign-handle capability. The remaining transformations cannot
    // introduce a handle type absent from this program.
    let foreign_counts = own::holds_foreign_counts(&program);

    // A table key read and then written looks the key up once, where the
    // backend's tables answer an entry (`entries::share`). After simplification,
    // which leaves the reads and writes the program keeps; before escape and
    // counting, which have to see the calls that replace them.
    entries::share_with_foreign_counts(&mut program, options.table_entries(), foreign_counts);
    if matches!(
        options.backend,
        backend::Backend::C | backend::Backend::Llvm
    ) {
        simplified += program
            .funcs
            .iter_mut()
            .map(substring::elide_borrowing_calls)
            .sum::<usize>();
    }

    // A scalar survives erasure only when optimization could not recover its
    // concrete representation. Materialize its owned payload now, as ordinary
    // calls visible to escape analysis and reference counting. Erase itself
    // remains a free repackaging operation.
    possibly_undefined::lower_erasures(&mut program);
    boxing::materialize(&mut program);

    // A string a call builds only for its caller to append is built in the
    // caller's string instead, under counting (`destinations`). Before escape
    // and counting, which have to see the variants and the calls sent to them.
    let variants = destinations::pass(
        &mut program,
        options.provider,
        options.roots,
        options.backend,
        foreign_counts,
    );

    // One refusal test for each run of string-building operations nothing
    // else observes (`refusal_spans`). After the variants and the folds that
    // decide each operation's final form, which is what says whether it
    // carries a refusal; before escape and counting, which count on the tests
    // that are left.
    refusal_spans::carry(&mut program, &variants);

    // A decided test leaves a jump, not a lifetime boundary. Canonicalize all
    // straight-line chains before escape, ownership and counting: retaining a
    // field load only because its proved-away guard split a block is wasted
    // work that a backend cannot remove once the counts are explicit.
    simplified += program
        .funcs
        .iter_mut()
        .map(dce::merge_straight_lines)
        .sum::<usize>();

    // Frame placement and the collector-root closure read one immutable
    // revision, before cloning bodies and making their ownership explicit.
    let cycle_seal = (options.provider == Memory::ReferenceCounting)
        .then(|| memory::CycleSeal::of(&program))
        .flatten();
    let mut memory_solves = Vec::new();
    let (framed, cohorts, memory) = if options.provider == Memory::HostGc {
        (0, 0, None)
    } else {
        let observe = matches!(
            observation,
            MemoryObservation::Report | MemoryObservation::Emission
        );
        let placement = memory::frame_placement(
            &program,
            options.provider,
            foreign_counts,
            cycle_seal.as_ref().map(memory::CycleSeal::cycles),
            observe,
        );
        memory_solves.push(memory::Solve {
            revision: memory::SolveRevision::BeforeFramePlacement,
            work: placement.work,
        });
        let framed = placement.plan.apply(&mut program);
        simplified += placement.embedded.apply(&mut program);
        // Cohorts are placed where the plan was solved, before anything
        // renumbers the revision, and only reference counting resets a
        // region (`regions::place_cohorts`).
        let cohorts = if options.provider == Memory::ReferenceCounting {
            regions::place_cohorts(&mut program, placement.cohorts)
        } else {
            0
        };
        (framed, cohorts, placement.report)
    };

    EarlyPreparation {
        program,
        cycle_seal,
        foreign_counts,
        memory,
        memory_solves,
        untested,
        rejected,
        diagnostics: lowered.diagnostics,
        cloned,
        copied,
        devirtualized,
        specialized,
        conversions,
        checks_removed,
        erased_reads_answered,
        pruned,
        framed,
        cohorts,
        simplified,
        narrowed,
    }
}

fn prepare_lowered(
    lowered: lower::Lowered,
    source: LoweringSource<'_>,
    options: &PreparationOptions<'_>,
    observation: MemoryObservation,
) -> Prepared {
    // Lowering indexes bindings by declaration. Preparation reads the same
    // bindings by the foreign key each lowered call names.
    fn rekey(
        foreign: &runtime::ForeignTable,
    ) -> rustc_hash::FxHashMap<String, runtime::ForeignCall> {
        foreign
            .values()
            .map(|bound| (bound.key.clone(), bound.clone()))
            .collect()
    }
    let foreign = rekey(&source.foreign);
    let source = (options.provider == Memory::ReferenceCounting).then_some(source);
    let EarlyPreparation {
        mut program,
        cycle_seal,
        foreign_counts,
        mut memory,
        mut memory_solves,
        untested,
        mut rejected,
        diagnostics,
        cloned,
        copied,
        devirtualized,
        specialized,
        conversions,
        checks_removed,
        erased_reads_answered,
        pruned,
        framed,
        cohorts,
        simplified,
        narrowed,
    } = prepare_early(lowered, foreign, options, observation);
    let (late, collector_descriptor_failure) = memory::CycleSeal::prepare(
        cycle_seal,
        &mut program,
        || {
            let source = source.ok_or(REPLAY_UNCOUNTED)?;
            let early = prepare_early(
                source.relower()?,
                rekey(&source.foreign),
                options,
                MemoryObservation::Off,
            );
            Ok((early.program, early.cycle_seal))
        },
        |program, seal, replay| {
            let mut replay_solves = Vec::new();
            let (report, solves) = if replay {
                (None, &mut replay_solves)
            } else {
                (memory.as_mut(), &mut memory_solves)
            };
            prepare_late(
                program,
                options,
                observation,
                foreign_counts,
                report,
                seal,
                solves,
            )
        },
    );
    rejected.extend(late.rejected);
    Prepared {
        untested,
        collector_descriptor_failure,
        slot_versions: late.slot_versions,
        entry_decisions: late.entry_decisions,
        memory,
        memory_solves,
        memory_sites: late.memory_sites,
        accumulators: late.accumulators,
        contents: late.contents,
        cloned,
        copied,
        devirtualized,
        regions: late.regions,
        program,
        diagnostics,
        rejected,
        specialized,
        conversions: conversions + late.conversions,
        checks_removed: checks_removed + late.checks_removed,
        erased_reads_answered,
        checks_kept: late.checks_kept,
        pruned: pruned + late.pruned,
        counting: late.counting,
        framed,
        cohorts,
        simplified: simplified + late.simplified,
        narrowed,
    }
}

struct LatePreparation {
    slot_versions: contents::Versioning,
    entry_decisions: Vec<own::EntryDecision>,
    memory_sites: Option<Result<memory::EmissionSites, String>>,
    accumulators: accumulators::Report,
    contents: contents::Report,
    regions: regions::Report,
    rejected: Option<nts_diagnostics::Diagnostic>,
    conversions: usize,
    checks_removed: usize,
    checks_kept: usize,
    pruned: usize,
    counting: rc::Report,
    simplified: usize,
}

#[expect(
    clippy::too_many_lines,
    reason = "the final passes and their collector provenance are kept in execution order"
)]
fn prepare_late(
    program: &mut Program,
    options: &PreparationOptions<'_>,
    observation: MemoryObservation,
    foreign_counts: bool,
    mut memory: Option<&mut memory::Report>,
    mut cycle_seal: Option<&mut memory::CycleSeal>,
    memory_solves: &mut Vec<memory::Solve>,
) -> LatePreparation {
    let specialize_numbers = options.specialize_numbers;
    macro_rules! checkpoint {
        ($pass:literal) => {
            if let Some(seal) = cycle_seal.as_deref_mut() {
                seal.checkpoint(program, $pass);
            }
        };
    }
    // Calls a region serves (`regions`): everything one makes allocated in a
    // region given back where its result is last read. After frame placement,
    // which decides what lives in a frame, and before counting, which places
    // the reset (the region's handle dies after its last hold) and passes the
    // uncounted clones by.
    let mut region_lineage = rustc_hash::FxHashMap::default();
    let mut regions = if options.provider == Memory::ReferenceCounting {
        let report = regions::rewrite_observing(program, foreign_counts, |original, variant| {
            if let Some(seal) = cycle_seal.as_deref_mut() {
                seal.copy_body(original, variant);
            }
            if memory.is_some() {
                region_lineage.insert(variant.to_owned(), original.to_owned());
            }
        });
        // A function every call of which a region now serves is called only as
        // its clone, and a function nothing calls is a C `static` its compiler
        // warns about: `-Werror` refused json-parse's `ascendingByIndex`.
        if report.sites > 0 {
            checkpoint!("regions::rewrite");
            reachable::prune(program, options.roots);
            checkpoint!("reachable::prune after regions");
        }
        report
    } else {
        regions::Report::default()
    };

    // Reference counting, after everything that could move or remove an
    // operation: a retain inserted before dead-code elimination would keep
    // alive exactly what that pass was about to drop.
    let mut rejected = None;
    let ProvidedMemory {
        slot_versions,
        counting,
        contents,
        mut entry_decisions,
        accumulators,
    } = provide(
        program,
        options,
        observation == MemoryObservation::Contents,
        foreign_counts,
        memory_solves,
        cycle_seal.as_deref_mut(),
    )
    .unwrap_or_else(|failure| {
        rejected = Some(failure);
        ProvidedMemory::default()
    });
    // Recorded on the program rather than left in the options, because a
    // backend is handed the program alone and one of them has to act on this.
    // Set here, beside the pass it describes, so the two cannot drift.
    program.provider = options.provider;
    // Bounds checks last, once the facts are as sharp as they are going to get:
    // a check is removed only where the index was proven, and specialization
    // and folding are what sharpen the index.
    let mut checks_removed = 0;
    let mut conversions = 0;
    if specialize_numbers {
        let analyses = interprocedural::analyze_program(program, options.roots);
        let lengths = bounds::ProgramLengths::of(program, &analyses);
        for (func, analysis) in program.funcs.iter_mut().zip(&analyses) {
            checks_removed += bounds::eliminate_checks(func, analysis, &lengths);
        }
        if checks_removed != 0 {
            checkpoint!("bounds::eliminate_checks");
        }
        let formatted = program
            .funcs
            .iter_mut()
            .zip(&analyses)
            .map(|(func, analysis)| concat::format_int32_fragments(func, analysis))
            .sum::<usize>();
        if formatted != 0 {
            checkpoint!("concat::format_int32_fragments");
        }
        // **This pass narrows, so something has to reconcile after it.**
        //
        // Removing a bounds check is not only removing a branch: an unchecked
        // `str.unit` is an `i32` where the checked one was an `f64`, which the
        // comment above its first run says in its own words --- "a code unit
        // stayed floating point until this ran". Every earlier narrowing is
        // followed by `insert_conversions` or by `reconcile`; this one was the
        // last thing to touch the program, and its consumers were left holding
        // the old width.
        //
        // `({ k: "ABC" }).k.charCodeAt(2) - Math.floor(0.1)` reached the
        // verifier as `OperandsDiffer { i32, f64 }` from a lowering whose own
        // output was well typed, and `emit-c` then wrote nothing. It needed an
        // *inline* object literal, because only that lets the field read be
        // forwarded to the stored constant, which is what lets this pass prove
        // the index in range at all.
        //
        // Found by instrumenting each stage in turn: no mismatch existed after
        // the specialize loop, after `narrow_widths`, after `reconcile`, after
        // `dce` or after frame placement --- and one did after this.
        conversions = reconcile(program);
        checkpoint!("reconcile after bounds");
    }
    // Each class test that can name its object does, which leaves the box it was
    // asked through with no reader: before the collection below.
    if matches!(
        options.backend,
        backend::Backend::C | backend::Backend::Llvm
    ) && class_tests::name_objects(program) != 0
    {
        checkpoint!("class_tests::name_objects");
    }
    // **What every pass above removed, collected once they are done.** The
    // prunes and collections earlier in preparation each run after the pass
    // that needed them, and the passes after them still fold, narrow and
    // remove: `namedAlpha.name` folds to a string after the last prune, so
    // the closure value it read made nothing and its `#call` stayed, and the
    // last bounds pass leaves the constant it replaced with no reader. A
    // backend declares what the program keeps, so what is kept is what can
    // run. Rows stay whole (`reachable::prune_last`). Before the native
    // tables are projected, which read the rows this leaves.
    let pruned = reachable::prune_last(program, options.roots);
    checkpoint!("reachable::prune_last");
    collect_orphans(program);
    checkpoint!("collect_orphans");
    // And the reads these passes and that prune took: a store is removed now
    // only where counting gave it no reference to hold.
    let simplified = drop_unread_global_stores(
        program,
        if options.provider == Memory::ReferenceCounting {
            StoreDuty::References
        } else {
            StoreDuty::None
        },
    );
    checkpoint!("drop_unread_global_stores");
    // Each append to a cohort's array names its region, once counting is
    // placed: no pass before reads an append under a second name.
    if options.provider == Memory::ReferenceCounting {
        regions::name_region_appends(program);
        checkpoint!("regions::name_region_appends");
    }
    let checks_kept = program
        .funcs
        .iter()
        .flat_map(|func| &func.values)
        .filter(|op| {
            matches!(
                op.kind,
                OpKind::ArrayGet { checked: true, .. }
                    | OpKind::ArraySet { checked: true, .. }
                    | OpKind::RecordSlot { checked: true, .. }
            )
        })
        .count();

    native_dispatch::plan(program);
    checkpoint!("native_dispatch::plan");
    if matches!(
        options.backend,
        backend::Backend::C | backend::Backend::Llvm
    ) {
        program.inline_strings = string_storage::prepare(program, own::eliding());
        checkpoint!("string_storage::prepare");
    }
    if specialize_numbers {
        // After the final native continuation copies, so each arithmetic
        // operation has the proof for its own identity.
        mark_exact(program, options.roots);
        checkpoint!("mark_exact");
    }
    if let Some(memory) = memory.as_deref_mut() {
        memory.compare_legacy(
            program,
            options.provider,
            &region_lineage,
            &entry_decisions,
            &slot_versions.lineage,
        );
    }
    let mut memory_sites = memory
        .as_deref()
        .filter(|_| observation == MemoryObservation::Emission)
        .map(|report| {
            report.emission_sites(
                program,
                &region_lineage,
                &entry_decisions,
                &slot_versions.lineage,
            )
        });

    // Last, once nothing reads or rewrites a function as a whole: each native
    // function's throw-only blocks into a cold function of their own, so the
    // hot code's machine code is its own (`cold_regions`). The census keeps
    // its sites where their operations went.
    if matches!(
        options.backend,
        backend::Backend::C | backend::Backend::Llvm
    ) {
        let outlinings = cold_regions::outline(program);
        if !outlinings.is_empty()
            && let Some(seal) = cycle_seal
        {
            for outlining in &outlinings {
                seal.follow(
                    &outlining.from,
                    &outlining.into,
                    outlining.values.iter().copied(),
                );
            }
            seal.checkpoint(program, "cold_regions::outline");
        }
        if let Some(Ok(sites)) = &mut memory_sites {
            sites.follow(&outlinings);
        }
        if options.provider == Memory::ReferenceCounting {
            entry_decisions.extend(outlinings.iter().map(cold_regions::entry_decision));
            entry_decisions.sort_by(|a, b| a.function.cmp(&b.function));
        }
    }

    // Last of all, on the blocks and operations the backend will emit: a view
    // names the reads it serves and the block or operation its loads go at,
    // so nothing may move or renumber either after. Outlining cold regions
    // rewrites a function's blocks, so it comes first.
    if matches!(
        options.backend,
        backend::Backend::C | backend::Backend::Llvm
    ) {
        program.string_views = string_units::plan(program, options.roots);
        program.array_views = array_storage::plan(program);
    }

    // Report against final value/function identities. This inventory only
    // records Unknown facts; it changes no operation or allocation decision.
    if options.provider == Memory::ReferenceCounting {
        regions.placement =
            regions::placement::inventory_with_foreign_counts(program, foreign_counts);
    }

    LatePreparation {
        slot_versions,
        entry_decisions,
        memory_sites,
        accumulators,
        contents,
        regions,
        rejected,
        conversions,
        checks_removed,
        checks_kept,
        pruned,
        counting,
        simplified,
    }
}

/// Take erasure off every site that never needed it, then fold what that left.
///
/// Two steps rather than one pass, because the second is true whether or not
/// the first fired: `typeof v === "number"` lowers to a string allocation and
/// a string compare, and the tag the comparison is really about is already in
/// hand either way.
fn shed_erasure(program: &mut Program) -> usize {
    let narrowed = narrow_erasure(program);
    for func in &mut program.funcs {
        tags::fold_comparisons(func);
    }
    narrowed
}

/// Take erasure off every site that never needed it.
///
/// Run before the peepholes rather than after: narrowing leaves an unerase that
/// is now the identity and a tag read that is now a constant, and removing
/// those is `simplify`'s job and `fold`'s. A pass that also swept up after
/// itself would be two passes wearing one name -- and the first placement of
/// this one *was* after them, which left the dead unerase in the emitted C.
fn narrow_erasure(program: &mut Program) -> usize {
    // Returns and parameters feed each other in both directions. A narrowed
    // return is a narrowed argument at the next call, which is what lets that
    // callee's parameter narrow; a narrowed parameter is a narrowed value to
    // return, which is what lets this function's return narrow. So both to a
    // fixpoint rather than in whichever order catches most of it.
    //
    // It terminates on its own -- every round strictly removes erasure and no
    // round adds any -- and the bound is there so that a later pass joining
    // this loop without that property cannot hang the compiler instead of
    // being noticed.
    let mut narrowed = 0;
    for _ in 0..8 {
        let round = unerase::narrow_returns(program) + unerase::narrow_parameters(program);
        narrowed += round;
        if round == 0 {
            break;
        }
    }
    // Arrays last: a parameter or a result that has become a `double` is a
    // `double` stored into an array, which is what lets the array narrow too.
    // The other order narrows nothing on the second pass.
    let escapes = escape::analyze_program(program);
    for (func, escapes) in program.funcs.iter_mut().zip(&escapes) {
        narrowed += unerase::narrow_arrays(func, escapes, &program.signature_faces);
    }
    narrowed
}
/// Settle what calls what, before anything reads a call.
///
/// **Monomorphize** first, because a clone's parameter is a different type and
/// everything downstream should see it that way -- and because the dispatch it
/// turns into a direct call is a call the interprocedural analysis can follow.
///
/// **Merge** two frames where a callee hands back what it allocated, which is
/// the one shape no summary can answer: placement is per function and the
/// allocation is in the wrong one. Not an inliner -- see [`inline`], and
/// `docs/records/0027` for the general one that was measured and deleted.
///
/// **Prune** after both, because a function reached only through a clone, or
/// copied into every caller it had, is a function nothing calls -- and one that
/// still contains the dispatch the clone exists to avoid.
fn reshape_calls(program: &mut Program, roots: reachable::Roots<'_>) -> (usize, usize, usize) {
    let cloned = monomorphize::monomorphize(program);
    if cloned > 0 && !program.supplied_call_slots.is_empty() {
        fields::devirtualize_supplied(program);
    }
    let copied = inline::inline(program);
    (cloned, copied, reachable::prune(program, roots))
}

/// Split every union-typed block parameter the program allows. Reports how many.
///
/// Called before specialization, and that is the whole of why it is a separate
/// step rather than part of one: run afterwards it would find every payload
/// already committed to a double, which is the conversion it exists to remove.
/// Narrow every arithmetic value to the width its result is truncated to.
///
/// Runs before `reconcile`, which is what inserts the truncation wherever a
/// value that stayed wide feeds one that did not -- see [`narrow`], where that
/// boundary is the induction variable and there is exactly one of them.
///
/// # That last clause is false, and the counterexample is in the blockers
///
/// `reconcile` is `specialize::reconcile_stores`: it puts **stores and block
/// edges** back in agreement with their slots. A *binary operator's operands*
/// are neither, and `insert_conversions` --- which does reconcile those --- runs
/// inside `specialize`, one step **before** this. So a value narrowed here whose
/// consumer is an arithmetic operator has nothing left to fix it:
///
/// ```text
///   ({ k: "ABC" }).k.charCodeAt(2) - Math.floor(0.1)
///
///   nts hir              str.unit … : f64     sub … : f64     well typed
///   nts hir --prepared   str.unit … : i32     const 0 : f64   OperandsDiffer
/// ```
///
/// The verifier catches it, so it is not a wrong answer --- `emit-c` writes
/// nothing and reports `invalid HIR: OperandsDiffer { … }`, which is Rust's
/// `Debug` with no source location.
///
/// It is rare because it needs `forward_stores` to have replaced a `field.get`
/// with the stored constant first, which only an *inline* object literal
/// allows: a named object, a string literal, or `.length` instead of
/// `charCodeAt` are all fine. Found by `fuzz-expressions.mjs` at seed 55, from
/// an expression no one would write, and pre-existing since at least
/// 2026-09-18.
///
/// `blockers/a-narrowed-unit-read-beside-a-float` holds it. The fix is either
/// ordering --- an operand reconcile after this rather than before --- or
/// teaching `reconcile_stores` about binary operands, and it should not be
/// guessed at: the same boundary is where a *managed* value must **not** be
/// converted, which cost a separate bug the same night.
fn narrow_widths(program: &mut Program) -> usize {
    program.funcs.iter_mut().map(narrow::narrow_truncated).sum()
}

/// A function name `taken` does not hold: `base`, or `base#2`, `base#3`...
///
/// For a function a pass makes from another (`drive#Closure0`, `member#into`).
/// `#` cannot appear in a TypeScript identifier, so only the compiler's own
/// names can collide -- a method `into` on a class `member` is `member#into`
/// too -- and a duplicate definition is a link error. Bounded by the number of
/// names taken, since that is how many there are to step past.
pub(crate) fn unclaimed_name<S>(taken: &rustc_hash::FxHashSet<S>, base: String) -> String
where
    S: std::borrow::Borrow<str> + std::hash::Hash + Eq,
{
    if !taken.contains(base.as_str()) {
        return base;
    }
    (2..=taken.len() + 1)
        .map(|n| format!("{base}#{n}"))
        .find(|candidate| !taken.contains(candidate.as_str()))
        .unwrap_or(base)
}

/// Mark the integer arithmetic that provably fits its type, from facts
/// computed for the program as it now is ([`exact`]).
fn mark_exact(program: &mut Program, roots: reachable::Roots<'_>) {
    let analyses = interprocedural::analyze_program(program, roots);
    for (func, analysis) in program.funcs.iter_mut().zip(&analyses) {
        exact::mark(func, analysis);
    }
}

/// Dead parameters and values, after specialization has orphaned them.
fn collect_orphans(program: &mut Program) {
    for func in &mut program.funcs {
        dce::collect(func);
    }
}

fn split_unions(program: &mut Program) -> usize {
    // Only a scalar payload is split (`split::splittable`), and a scalar's tag
    // is its representation's: the signature faces that decide a function
    // value's tag never reach this pass.
    program.funcs.iter_mut().map(split::split_unions).sum()
}

/// Objects whose reference reaches a block the object does not dominate.
///
/// The frame cannot hold one. A frame object's header is immortal, so the
/// retain that would keep it alive returns immediately and its fields are given
/// back by `rc::release_value` where its live range ends -- which means that
/// range has to cover every value that can still reach it, and the release has
/// to be emitted somewhere the object is in scope.
///
/// At a join it is neither. `acrossTheHierarchy` throws a `TypeError` from one
/// arm and a `RangeError` from another and catches both, so the handler's
/// parameter names two objects and neither arm dominates it. Extending liveness
/// there produced a release naming a value that does not dominate its use --
/// twenty-four `NotDominated` entries across six inserted blocks, under
/// `NTS_RC=1` only, because `Memory::NoGc` inserts nothing.
///
/// So the answer for those is the heap, where the retain is real and the whole
/// question is the runtime's. It costs an allocation on a path that merges two
/// thrown objects and reads a field off the survivor; it buys back the
/// invariant that a frame object is released exactly where it is still named.
fn undominated_names(
    func: &Func,
    layouts: &[Layout],
    stores: &liveness::CalleeStores<'_>,
) -> rustc_hash::FxHashSet<ValueId> {
    let Ok(names) =
        liveness::object_names_with(func, stores).map_err(liveness::Failure::for_optional)
    else {
        // Without the complete name relation no frame lifetime is proved.
        return func
            .values
            .iter()
            .enumerate()
            .filter(|(_, op)| matches!(op.kind, OpKind::ObjectNew { .. }))
            .map(|(at, _)| ValueId(u32::try_from(at).unwrap_or(u32::MAX)))
            .collect();
    };
    if names.is_empty() {
        return rustc_hash::FxHashSet::default();
    }
    let mut defined_in: Vec<Option<BlockId>> = vec![None; func.values.len()];
    for (index, block) in func.blocks.iter().enumerate() {
        let at = BlockId(u32::try_from(index).unwrap_or(0));
        for value in block.ops.iter().chain(&block.params) {
            if let Some(slot) = defined_in.get_mut(value.0 as usize) {
                *slot = Some(at);
            }
        }
    }
    let reachable = verify::reachable_blocks(func);
    let idom = verify::dominators(func, &reachable);
    let dominates = |over: BlockId, under: BlockId| {
        let mut at = Some(under);
        while let Some(block) = at {
            if block == over {
                return true;
            }
            at = idom[block.0 as usize];
        }
        false
    };

    let mut refused = rustc_hash::FxHashSet::default();
    for (alias, roots) in &names {
        let Some(Some(used_in)) = defined_in.get(alias.0 as usize).copied() else {
            continue;
        };
        for root in roots {
            let Some(Some(made_in)) = defined_in.get(root.0 as usize).copied() else {
                continue;
            };
            // Only an object with reference fields, because the walk over
            // those fields is the whole of what has to be placed. Without them
            // `own::counted_here` does not count the object at all, there is no
            // release to emit and nothing to dominate -- and refusing the frame
            // anyway cost `duck-typed`, `imported-instanceof`, `in-narrowing`,
            // `instanceof-class` and `upcast` seventeen heap allocations each,
            // for objects holding nothing but numbers.
            if !dominates(made_in, used_in)
                && !own::reference_fields(func, layouts, *root).is_empty()
            {
                refused.insert(*root);
            }
        }
    }
    refused
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[allow(clippy::unwrap_used)]
    fn preparation_check_keeps_the_program_and_rejection_precedence() {
        let mut prepared = prepare_unverified(
            &SemanticSnapshot::default(),
            &Options::new(
                crate::hir::backend::Backend::C,
                crate::hir::EntryUnwind::Terminal,
            ),
        );
        prepared.check().unwrap();
        prepared
            .program
            .identity_projections
            .insert("missing-adapter".to_owned(), "missing-target".to_owned());
        assert!(matches!(prepared.check(), Err(Unprepared::Invalid(_))));
        let diagnostic = nts_diagnostics::Diagnostic::error(
            "NTS1001",
            "a governed rejection takes precedence over invalid HIR",
            nts_diagnostics::Location {
                file: nts_diagnostics::SourceId(0),
                span: nts_diagnostics::Span { start: 0, end: 0 },
            },
        );
        prepared.rejected.push(diagnostic.clone());
        let Err(Unprepared::Rejected(rejected)) = prepared.check() else {
            panic!("the same check used by emission must keep rejection precedence");
        };
        assert_eq!(rejected, [diagnostic]);
        assert_eq!(
            prepared.rejected, rejected,
            "checking retains listing diagnostics"
        );
        assert!(
            prepared
                .program
                .identity_projections
                .contains_key("missing-adapter")
        );
    }

    #[test]
    #[allow(clippy::unwrap_used, clippy::expect_used)]
    fn literal_null_reference_arguments_do_not_reinterpret_undefined() {
        use nts_frontend_ts::Frontend;
        let config = camino::Utf8Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../tests/refusals/a-promise-settler-captured-by-a-closure/tsconfig.json");
        let snapshot = Frontend::new(env!("CARGO_MANIFEST_DIR"))
            .with_checkers(std::num::NonZeroU16::MIN)
            .snapshot(&config)
            .unwrap();
        assert!(!snapshot.has_errors());
        let prepared = prepare(
            &snapshot,
            crate::hir::backend::Backend::C,
            crate::hir::EntryUnwind::Terminal,
        )
        .expect("the promise guard verifies");
        let mut caller = prepared
            .program
            .funcs
            .iter()
            .find(|f| f.name == "made")
            .unwrap()
            .clone();
        let target = caller
            .values
            .iter()
            .find_map(|op| match &op.kind {
                OpKind::Call {
                    callee: Callee::Direct(name),
                    ..
                } => Some(name),
                _ => None,
            })
            .unwrap();
        let params = &prepared
            .program
            .funcs
            .iter()
            .find(|f| &f.name == target)
            .unwrap()
            .params;
        assert_eq!(params.len(), 2);
        let origin = caller.origin.clone();
        let payload = ValueId(u32::try_from(caller.values.len()).unwrap());
        caller.values.push(Op {
            kind: OpKind::ConstNull,
            ty: HirType::Managed(ManagedType::Array(Box::new(HirType::NUMBER))),
            origin: origin.clone(),
        });
        // The last two cases erase a null pointer under their own absence
        // contract. Peeling their Erase must not make them literal nulls.
        for kind in [
            OpKind::ConstNull,
            OpKind::ConstUndefined,
            OpKind::Param(0),
            OpKind::Erase {
                value: payload,
                absent: Absent::Undefined,
                slots: Absent::Impossible,
            },
            OpKind::Erase {
                value: payload,
                absent: Absent::Impossible,
                slots: Absent::Impossible,
            },
        ] {
            let literal_null = matches!(kind, OpKind::ConstNull);
            let raw = ValueId(u32::try_from(caller.values.len()).unwrap());
            caller.values.push(Op {
                kind,
                ty: HirType::Erased,
                origin: origin.clone(),
            });
            let mut args = vec![ValueId(0); UNIFORM_ARGUMENTS];
            args.push(raw);
            let inputs = reference_arguments(&caller, 0, &args, params, false).unwrap();
            assert_eq!(inputs.read_backs.len(), 1);
            let input = &inputs.read_backs[0].1;
            assert_eq!(input.ty, params[1].ty);
            if literal_null {
                assert!(matches!(input.kind, OpKind::ConstNull));
            } else {
                assert!(matches!(input.kind, OpKind::Unerase { value , .. } if value == raw));
            }
        }
    }

    #[test]
    #[allow(clippy::unwrap_used, clippy::expect_used)]
    fn awaited_catch_reasons_are_read_only_on_rejected_edges() {
        use nts_frontend_ts::Frontend;
        let config = camino::Utf8Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/programs/caught-await-reasons/tsconfig.json");
        let snapshot = Frontend::new(env!("CARGO_MANIFEST_DIR"))
            .with_checkers(std::num::NonZeroU16::MIN)
            .snapshot(&config)
            .unwrap();
        assert!(!snapshot.has_errors());
        let prepared = prepare(
            &snapshot,
            crate::hir::backend::Backend::C,
            crate::hir::EntryUnwind::Terminal,
        )
        .expect("the actual fully prepared program verifies");
        let mut tested = 0;
        for func in &prepared.program.funcs {
            for (index, block) in func.blocks.iter().enumerate() {
                for value in &block.ops {
                    let OpKind::Call {
                        callee: Callee::External(name),
                        args,
                        ..
                    } = &func.value(*value).kind
                    else {
                        continue;
                    };
                    if name != "nts_promise_reason" {
                        continue;
                    }
                    tested += 1;
                    let target = BlockId(u32::try_from(index).unwrap());
                    let mut guarded = 0;
                    for predecessor in &func.blocks {
                        assert!(
                            !matches!(&predecessor.terminator,
                            Terminator::Jump { target: jumped, .. } if *jumped == target),
                            "a reason read cannot have an unchecked incoming edge"
                        );
                        let Terminator::Branch {
                            cond,
                            then_target,
                            else_target,
                            ..
                        } = &predecessor.terminator
                        else {
                            continue;
                        };
                        if *then_target != target {
                            continue;
                        }
                        assert_ne!(*else_target, target);
                        let OpKind::Call {
                            callee: Callee::External(check),
                            args: checked,
                            ..
                        } = &func.value(*cond).kind
                        else {
                            panic!("unguarded rejection read");
                        };
                        assert_eq!(check, "nts_promise_is_rejected");
                        assert_eq!(
                            func.value(args[0]).kind,
                            func.value(checked[0]).kind,
                            "the branch tests the same awaited frame slot"
                        );
                        assert!(!predecessor.ops.contains(value));
                        guarded += 1;
                    }
                    assert_eq!(guarded, 1, "each reason has a dedicated rejected edge");
                }
            }
        }
        assert_eq!(
            tested, 2,
            "both actual catch consumers must survive production"
        );
    }

    // Helpers that demonstrably do not change a length. Adding a name here
    // is a claim about its contract, so it belongs beside the reason.
    const KEEPS_ITS_LENGTH: &[&str] = &[
        // Reads. The `_ref`/`_str`/`_value` families are the same
        // operation at another element type, and the header marks several
        // `NTS_READS_ONLY` and takes `const NtsArray *`, which is the
        // contract rather than the name.
        "nts_array_at",
        "nts_array_at_element",
        "nts_array_at_ref",
        "nts_array_at_foreign",
        "nts_array_at_optional",
        "nts_array_element",
        // Reads the actual storage count without resizing or allocating.
        "nts_array_length",
        // A hole's questions and stops, the holey flag copied to a copy
        // and a copy's holes filled: none resizes anything.
        "nts_array_hole_is",
        "nts_array_hole_at_value",
        "nts_array_present_from_value",
        "nts_array_hole_read",
        "nts_array_hole_read_value",
        "nts_array_hole_checked",
        "nts_array_hole_checked_value",
        "nts_array_dense_value",
        "nts_array_hole_put_value",
        "nts_array_dense",
        "nts_array_holes_carried",
        "nts_array_holes_filled",
        "nts_array_holes_filled_value",
        "nts_array_holes_made_value",
        "nts_array_has_index_value",
        "nts_array_index_of",
        "nts_array_index_of_ref",
        "nts_array_index_of_str",
        "nts_array_index_of_str_value",
        "nts_array_last_index_of",
        "nts_array_includes",
        "nts_array_includes_ref",
        "nts_array_includes_str",
        "nts_array_includes_str_value",
        "nts_array_join",
        // Read string or number elements into a new string, or answer null
        // past the string limit.
        "nts_array_join_num_bounded",
        "nts_array_join_str_bounded",
        // Reads each element's text into a new string. A printer it runs
        // is program code whose own effects the call graph carries.
        "nts_array_join_any",
        // Whole-array producers: the *result* is new, the receiver is not
        // resized.
        "nts_array_concat",
        "nts_array_concat_ref",
        "nts_array_concat_foreign",
        "nts_array_concat_value",
        "nts_array_slice",
        "nts_array_slice_ref",
        "nts_array_slice_value",
        "nts_array_slice_foreign",
        "nts_array_slice_value",
        "nts_array_new",
        "nts_array_new_uninitialized",
        "nts_array_new_in",
        "nts_array_new_uninitialized_in",
        "nts_array_from",
        // In-place, same length.
        "nts_array_fill",
        "nts_array_fill_bool",
        "nts_array_fill_ref",
        "nts_array_fill_foreign",
        "nts_array_fill_value",
        "nts_array_reverse",
        "nts_array_sort",
        "nts_array_sort_str",
        "nts_array_reverse_bool",
        "nts_array_reverse_value",
        "nts_array_at_bool",
        "nts_array_at_value",
        "nts_array_includes_bool",
        "nts_array_includes_value",
        "nts_array_index_of_bool",
        "nts_array_index_of_value",
        "nts_array_last_index_of_bool",
        "nts_array_last_index_of_ref",
        "nts_array_last_index_of_str",
        "nts_array_last_index_of_value",
        "nts_array_concat_bool",
        "nts_array_slice_bool",
        "nts_array_extend_bool",
        "nts_array_extend_value",
        "nts_array_set",
        "nts_array_get",
        "nts_array_copy_within",
        // `extend` grows `dst`, but its callers build a literal whose size
        // is known -- see the note on the declaration. It is listed here
        // deliberately rather than omitted, so the claim is visible.
        "nts_array_extend",
        "nts_array_extend_ref",
        "nts_array_extend_foreign",
        // A loan of the element block to C for one call (`CHandles`), and
        // its end: C reads the block, and nothing resizes the array.
        "nts_array_handles",
        "nts_array_unlend",
        // Checks the immutable flag and returns the same array.
        "nts_array_writable",
        // An array made from C's, for a callback: the result is new.
        "nts_array_from_handles",
    ];

    /// Every `nts_array_` helper is classified for whether it changes a length.
    ///
    /// [`changes_array_length`] is a literal list of five prefixes, and
    /// [`arrays_can_grow`] feeds it to the JVM backend's representation choice
    /// **whole-program** -- `types.rs` builds its `grows` flag from it once per
    /// program. So a sixth length-changing helper left off that list does not
    /// fail at the list: the helper works, and every array in the program gets a
    /// representation that cannot change length. On the JVM that is a bare
    /// `[D`, which has no way to express a truncation at all, and it surfaces as
    /// an emission failure or a verifier rejection a long way from the one line
    /// that caused it.
    ///
    /// The prefix match is what has hidden this. `nts_array_splice_ref` is
    /// caught by `starts_with("nts_array_splice")` for free, so every `_ref`
    /// variant ever added passed through without anyone touching the list -- it
    /// has looked maintained because it has never needed maintaining, and a
    /// genuinely new family is exactly the case a prefix cannot cover.
    ///
    /// So the list is asserted against the signature table rather than trusted
    /// beside it. A new `nts_array_` helper fails here, naming both places, in
    /// preference to succeeding into a wrong representation.
    #[test]
    fn every_array_helper_says_whether_it_changes_a_length() {
        let mut unclassified = Vec::new();
        for name in crate::hir::runtime::declared_names() {
            if !name.starts_with("nts_array_") {
                continue;
            }
            if changes_array_length(name, &[]) || KEEPS_ITS_LENGTH.contains(&name) {
                continue;
            }
            unclassified.push(name);
        }
        assert!(
            unclassified.is_empty(),
            "these `nts_array_` helpers are classified nowhere: {unclassified:?}. \
             Add each to `changes_array_length` if it resizes the receiver, or to \
             `KEEPS_ITS_LENGTH` above with the reason it does not. Leaving one out \
             does not fail where it is used -- it makes `arrays_can_grow` answer \
             `false` and every array in the program take a representation that \
             cannot change length."
        );
    }

    /// Every `nts_array_` helper is decided for whether a field borrow survives it.
    ///
    /// [`keeps_field_borrows`] is a list of exact names, and a helper left off
    /// it is merely retained around -- so silence is safe and this test is not
    /// guarding against a wrong answer. It is guarding against an unasked
    /// question: a new helper should be *decided*, and one that runs program
    /// code, or releases a foreign element, must be decided **no** with a
    /// reason beside it, or the next person to see the list short will add it.
    #[test]
    fn every_array_helper_is_decided_for_field_borrows() {
        // Each of these can run code that is not a runtime array operation, so
        // a borrow across it is not safe. Adding a name is a claim; say why.
        const MAY_RUN_OTHER_CODE: &[&str] = &[
            // Retaining or releasing a foreign element can call into the
            // platform (a GObject `dispose`, a COM `Release`), which can call
            // back into the program.
            "nts_array_at_foreign",
            "nts_array_concat_foreign",
            "nts_array_extend_foreign",
            "nts_array_set_length_foreign",
            "nts_array_slice_foreign",
            // Each releases or retains values, and a value can be a handle.
            "nts_array_set_length_value",
            "nts_array_at_value",
            "nts_array_fill_value",
            "nts_array_sort_writeback_value",
            // Runs each element's printer, which is program code.
            "nts_array_join_any",
            // A loan of the element block to C for one call, and its end; C
            // runs while the block is lent.
            "nts_array_handles",
            "nts_array_unlend",
            // An array made from C's handles, retaining each.
            "nts_array_from_handles",
            // Checks the immutable flag before a store and returns the same
            // array. Probably harmless; kept out until a measured borrow across
            // it is wanted, since being wrong here is a use-after-free.
            "nts_array_writable",
        ];
        let mut undecided = Vec::new();
        for name in crate::hir::runtime::declared_names() {
            if !name.starts_with("nts_array_") {
                continue;
            }
            let keeps = keeps_field_borrows(name);
            let refused = MAY_RUN_OTHER_CODE.contains(&name);
            assert!(!(keeps && refused), "`{name}` is both kept and refused");
            if !keeps && !refused {
                undecided.push(name);
            }
        }
        assert!(
            undecided.is_empty(),
            "these `nts_array_` helpers are decided nowhere for field borrows: \
             {undecided:?}. Add each to `READS_ELEMENTS` if it writes nothing, to \
             `KEEPS_FIELD_BORROWS` if it touches only element storage of its \
             array and runs no other code, or to \
             `MAY_RUN_OTHER_CODE` above with the reason it can."
        );
        // And nothing on the list that the runtime does not declare: a renamed
        // helper must not leave a stale name standing for a contract nobody
        // checks any more.
        for name in READS_ELEMENTS.iter().chain(KEEPS_FIELD_BORROWS) {
            assert!(
                crate::hir::runtime::helper_names().any(|declared| declared == *name),
                "`{name}` is listed as keeping field borrows but the runtime declares no such helper"
            );
        }
    }

    fn layout(name: &str, id: u32, fields: Vec<Field>) -> Layout {
        Layout {
            types: vec![TypeId(id)],
            name: name.to_owned(),
            interfaces: Vec::new(),
            fields,
            methods: std::collections::BTreeMap::new(),
            base: None,
        }
    }

    #[test]
    fn message_membership_belongs_to_object_properties_not_compiler_storage() {
        let message = || field("message", HirType::Managed(ManagedType::String));
        for id in [
            0,
            SYNTHETIC_TYPE_FLOOR - 1,
            PROVIDED_ERRORS,
            CONSTRUCTOR_TOKENS - 1,
        ] {
            assert_eq!(
                layout("Object", id, vec![message()]).message_field(),
                Some(0)
            );
        }
        for id in [
            SYNTHETIC_CELLS,
            SYNTHETIC_OBJC_STATES,
            HANDLE_BOX_GOBJECT,
            HANDLE_BOX_OBJC,
            HANDLE_BOX_COM,
            BOXED_RECORD,
            SYNTHETIC_FRAMES,
            SYNTHETIC_GENERATOR_FRAMES,
            SYNTHETIC_GENERATOR_REQUESTS,
            SYNTHETIC_CLOSURES,
            SYNTHETIC_CLASS_TOKENS,
            CONSTRUCTOR_TOKENS,
            u32::MAX,
        ] {
            assert_eq!(layout("Storage", id, vec![message()]).message_field(), None);
        }
        let mut unknown = layout("Unknown", 0, vec![message()]);
        unknown.types.clear();
        assert_eq!(unknown.message_field(), None);
    }

    /// A frame object whose name reaches a block it does not dominate.
    ///
    /// Both objects in `liveness::tests::joining` are thrown from one arm of a
    /// branch and caught at a join, so neither arm dominates the handler. With
    /// a reference field each there is nowhere to put the walk that gives that
    /// field back, and the frame is refused for both.
    #[test]
    fn an_object_named_where_it_does_not_dominate_cannot_be_framed() {
        let mut func = liveness::tests::joining();
        let holder = layout(
            "Holder",
            7,
            vec![Field {
                name: "message".to_owned().into(),
                ty: HirType::Managed(ManagedType::String),
                readonly: false,
                declared_by: None,
                written: None,
            }],
        );
        for value in [ValueId(1), ValueId(4)] {
            func.values[value.0 as usize].ty = HirType::Managed(ManagedType::Object(TypeId(7)));
        }
        let refused = undominated_names(&func, std::slice::from_ref(&holder), &|_| None);
        assert!(refused.contains(&ValueId(1)));
        assert!(refused.contains(&ValueId(4)));
    }

    /// The same shape with nothing to give back. `own::counted_here` does not
    /// count an object with no reference fields, so there is no release to
    /// place and no reason to refuse the frame -- and refusing anyway cost five
    /// memory cases seventeen heap allocations each.
    #[test]
    fn an_object_with_no_reference_fields_keeps_its_frame() {
        let mut func = liveness::tests::joining();
        let holder = layout(
            "Holder",
            7,
            vec![Field {
                name: "count".to_owned().into(),
                ty: HirType::Float { bits: 64 },
                readonly: false,
                declared_by: None,
                written: None,
            }],
        );
        for value in [ValueId(1), ValueId(4)] {
            func.values[value.0 as usize].ty = HirType::Managed(ManagedType::Object(TypeId(7)));
        }
        assert!(undominated_names(&func, std::slice::from_ref(&holder), &|_| None).is_empty());
    }

    /// Two types that differ only in what they extend are two classes.
    ///
    /// `class Circle extends Shape {}` adds nothing, so it has `Shape`'s fields
    /// and `Shape`'s dispatch table. Layouts are structural and merged them,
    /// which gave `Circle` `Shape`'s descriptor and made `s instanceof Circle`
    /// true of a `Shape`.
    ///
    /// The base is compared inside `same_shape` rather than beside it at the
    /// two call sites, so that neither can forget -- which is the failure this
    /// project has paid for repeatedly.
    #[test]
    fn a_base_keeps_two_identical_shapes_apart() {
        let shape = Layout {
            types: vec![TypeId(1)],
            name: "Shape".to_owned(),
            interfaces: Vec::new(),
            fields: vec![field("size", HirType::NUMBER)],
            methods: std::collections::BTreeMap::new(),
            base: None,
        };
        let derived_fields = vec![field("size", HirType::NUMBER)];

        // Identical in every structural respect, and not the same class.
        assert!(
            !shape.same_shape(&derived_fields, &DispatchMethods::new(), Some(TypeId(1))),
            "an empty subclass must not merge into what it extends",
        );
        // And a type with the same base is still merged on shape, which is what
        // keeps two spellings of one anonymous type from becoming two layouts.
        assert!(shape.same_shape(&derived_fields, &DispatchMethods::new(), None));
    }

    /// A row is the entries it holds, not how many selectors the program had
    /// numbered when the layout was made.
    ///
    /// A dense row carried its length: `[None, None]` and `[]` were two rows,
    /// so two layouts of one shape and no entries stayed apart only because
    /// one was made after more selectors existed (`runtime/node/assert`'s
    /// `{ highWaterMark }` record and member environment). Sparse, they are one
    /// row and share. An entry still separates them: one present selector, or
    /// the same body at another selector.
    #[test]
    fn a_row_is_its_entries_not_its_length() {
        let fields = vec![field("highWaterMark", HirType::NUMBER)];
        let empty = Layout {
            types: vec![TypeId(1)],
            name: "Type1".to_owned(),
            interfaces: Vec::new(),
            fields: fields.clone(),
            methods: DispatchMethods::new(),
            base: None,
        };
        assert!(
            empty.same_shape(&fields, &DispatchMethods::new(), None),
            "two rows with no entries are one row, whenever each was made",
        );
        let one = DispatchMethods::from([(3, "Type1#get".to_owned())]);
        assert!(
            !empty.same_shape(&fields, &one, None),
            "one present selector keeps the layouts apart",
        );
        let filled = Layout {
            methods: one.clone(),
            ..empty
        };
        assert!(filled.same_shape(&fields, &one, None));
        let moved = DispatchMethods::from([(4, "Type1#get".to_owned())]);
        assert!(
            !filled.same_shape(&fields, &moved, None),
            "the same body at another selector is another row",
        );
    }

    /// A reorder moves each arm's index, and each arm's index is its own.
    ///
    /// [`remap_field_accesses`] rewrites what an op reads at after
    /// [`put_bases_first`] moves a layout's fields. It knew two ops, both of
    /// which name their layout through the **operand's type** -- and an open or
    /// shared read's operand is erased and names nothing, so its layouts come
    /// from its arms. An op left unrewritten still holds an index in range, so
    /// it still loads something: the failure is a wrong field, silently.
    ///
    /// Here the two arms move in *opposite* directions -- index 0 to 1 in one
    /// and 1 to 0 in the other -- which is a case no single rewritten number
    /// could satisfy, and so is a test of the per-arm rewrite rather than of a
    /// rewrite that happens to agree.
    #[test]
    fn a_reorder_moves_every_arm_of_an_open_read() {
        let integer = HirType::Int {
            bits: 32,
            signed: true,
        };
        let program = |arms: Vec<FieldArm>| {
            let values = vec![
                Op {
                    kind: OpKind::ObjectNew {
                        frame: false,
                        region: None,
                    },
                    ty: HirType::Erased,
                    origin: origin(),
                },
                Op {
                    kind: OpKind::OpenFieldGet {
                        object: ValueId(0),
                        arms,
                    },
                    ty: integer.clone(),
                    origin: origin(),
                },
            ];
            Program {
                layouts: vec![
                    layout(
                        "Plain",
                        1,
                        vec![
                            field("count", integer.clone()),
                            field("other", integer.clone()),
                        ],
                    ),
                    layout(
                        "Tagged",
                        2,
                        vec![
                            field("tag", integer.clone()),
                            field("count", integer.clone()),
                        ],
                    ),
                ],
                funcs: vec![Func {
                    name: "f".to_owned(),
                    params: Vec::new(),
                    return_type: HirType::Void,
                    values,
                    blocks: vec![Block {
                        params: Vec::new(),
                        ops: vec![ValueId(0), ValueId(1)],
                        terminator: Terminator::Return(None),
                    }],
                    origin: origin(),
                    exported: true,
                    raises: false,
                    initializes_receiver: false,
                    async_result: None,
                    frame: None,
                    abstract_declaration: false,
                    obligations: Vec::new(),
                    exact: rustc_hash::FxHashMap::default(),
                    written_return: None,
                    result_absent: crate::hir::Absent::Impossible,
                    validation: None,
                    written_return_elements: Vec::new(),
                }],
                ..Program::default()
            }
        };

        // `Plain` swaps its two fields and `Tagged` swaps its two, so `count`
        // goes 0 -> 1 in the first and 1 -> 0 in the second.
        let moved = vec![vec![1, 0], vec![1, 0]];
        let both_arms = || {
            vec![
                FieldArm {
                    ty: TypeId(1),
                    field: 0,
                },
                FieldArm {
                    ty: TypeId(2),
                    field: 1,
                },
            ]
        };
        let mut subject = program(both_arms());
        remap_field_accesses(&mut subject, &moved);
        let OpKind::OpenFieldGet { arms, .. } = &subject.funcs[0].values[1].kind else {
            panic!("the op is still an open read");
        };
        assert_eq!(arms[0].field, 1, "the first arm moves with its layout");
        assert_eq!(arms[1].field, 0, "and the second arm's moved the other way");

        // **The control.** An identity permutation must leave the op alone, or
        // the assertions above would pass over a rewrite that always fires.
        let mut untouched = program(both_arms());
        remap_field_accesses(&mut untouched, &[vec![0, 1], vec![0, 1]]);
        let OpKind::OpenFieldGet { arms, .. } = &untouched.funcs[0].values[1].kind else {
            panic!("the op is still an open read");
        };
        assert_eq!((arms[0].field, arms[1].field), (0, 1));
    }

    fn field(name: &str, ty: HirType) -> Field {
        Field {
            name: name.to_owned().into(),
            ty,
            readonly: false,
            declared_by: None,
            written: None,
        }
    }

    fn object(id: u32) -> HirType {
        HirType::Managed(ManagedType::Object(TypeId(id)))
    }

    fn origin() -> nts_semantic_schema::Origin {
        nts_semantic_schema::Origin::source(nts_diagnostics::Location {
            file: nts_diagnostics::SourceId(0),
            span: nts_diagnostics::Span::new(0, 1),
        })
    }

    /// One `new Array(4)`, indexed, and handed to a call. Whether its length is
    /// still four where it is read depends on nothing local — only on whether
    /// anything in the *program* can change one.
    fn allocating(pushes: bool) -> Program {
        let numbers = HirType::Managed(ManagedType::Array(Box::new(HirType::NUMBER)));
        let mut values = vec![
            Op {
                kind: OpKind::ConstFloat(4.0),
                ty: HirType::NUMBER,
                origin: origin(),
            },
            Op {
                kind: OpKind::ArrayNew {
                    length: ValueId(0),
                    fill: ArrayFill::Holes,
                    region: None,
                },
                ty: numbers.clone(),
                origin: origin(),
            },
            Op {
                kind: OpKind::Call {
                    callee: Callee::External("nts_array_fill".to_owned()),
                    args: vec![ValueId(1)],
                    frame: None,
                },
                ty: numbers,
                origin: origin(),
            },
        ];
        if pushes {
            values.push(Op {
                kind: OpKind::Call {
                    callee: Callee::External("nts_array_push".to_owned()),
                    args: vec![ValueId(1), ValueId(0)],
                    frame: None,
                },
                ty: HirType::NUMBER,
                origin: origin(),
            });
        }
        let ops = (0..values.len())
            .map(|index| ValueId(u32::try_from(index).unwrap_or(0)))
            .collect();
        Program {
            funcs: vec![Func {
                name: "f".to_owned(),
                params: Vec::new(),
                return_type: HirType::Void,
                values,
                blocks: vec![Block {
                    params: Vec::new(),
                    ops,
                    terminator: Terminator::Return(None),
                }],
                origin: origin(),
                exported: true,
                raises: false,
                initializes_receiver: false,
                async_result: None,
                frame: None,
                abstract_declaration: false,
                obligations: Vec::new(),
                exact: rustc_hash::FxHashMap::default(),
                written_return: None,
                result_absent: crate::hir::Absent::Impossible,
                validation: None,
                written_return_elements: Vec::new(),
            }],
            globals: Vec::new(),
            layouts: Vec::new(),
            ..Program::default()
        }
    }

    /// The condition that lets a bounds check be removed on an array the
    /// function passed to something. Getting this wrong removes a check that
    /// can fail, so it is pinned from both sides.
    #[test]
    fn an_allocated_length_is_exact_only_while_nothing_can_grow_an_array() {
        let quiet = allocating(false);
        assert!(!arrays_can_grow(&quiet));
        assert!(allocated_length_is_exact(
            &quiet.funcs[0],
            &ArrayReaders::new(),
            ValueId(1),
            false
        ));

        // The same function, in a program that pushes somewhere. `fill` cannot
        // grow it and `push` can, and this does not distinguish them — passing
        // the array anywhere is now enough to lose the length.
        let growing = allocating(true);
        assert!(arrays_can_grow(&growing));
        assert!(!allocated_length_is_exact(
            &growing.funcs[0],
            &ArrayReaders::new(),
            ValueId(1),
            true
        ));
    }

    /// A closure captures by **storing into its frame**, so the array never
    /// appears in a call's argument list -- the frame does. The old test asked
    /// only about `OpKind::Call { args }` and therefore kept the claim here,
    /// folding `.length` past a `push` the closure made: `const seen: number[] =
    /// []; const push = (): void => { seen.push(1) }; push(); return seen.length`
    /// answered 0 where node answers 1.
    ///
    /// The second half is the one that keeps the whitelist honest: an array the
    /// function only *reads* must still keep its claim in a program that can
    /// grow arrays, or the fix would have removed the optimisation rather than
    /// narrowed it.
    #[test]
    fn a_field_store_hands_an_array_over_as_surely_as_a_call_does() {
        let captured = capturing();
        assert!(arrays_can_grow(&captured));
        assert!(!allocated_length_is_exact(
            &captured.funcs[0],
            &ArrayReaders::new(),
            ValueId(1),
            true
        ));

        let read_only = only_read();
        assert!(arrays_can_grow(&read_only));
        assert!(allocated_length_is_exact(
            &read_only.funcs[0],
            &ArrayReaders::new(),
            ValueId(1),
            true
        ));
    }

    /// `%1 = array.new; %2 = object.new frame; field.set %2.0 = %1; call f(%2)`,
    /// with the `push` in a **second function** -- the closure's body.
    ///
    /// That placement is the whole test and the first version of it got it wrong:
    /// with the push in the same function, `args: [array, ..]` mentions the array
    /// and the *old* blacklist declined it too, so the test passed either way and
    /// measured nothing. The real shape has the caller handing over only a frame
    /// and the growth happening somewhere it cannot see.
    fn capturing() -> Program {
        let numbers = HirType::Managed(ManagedType::Array(Box::new(HirType::NUMBER)));
        let values = vec![
            Op {
                kind: OpKind::ConstFloat(4.0),
                ty: HirType::NUMBER,
                origin: origin(),
            },
            Op {
                kind: OpKind::ArrayNew {
                    length: ValueId(0),
                    fill: ArrayFill::Holes,
                    region: None,
                },
                ty: numbers.clone(),
                origin: origin(),
            },
            Op {
                kind: OpKind::ObjectNew {
                    frame: true,
                    region: None,
                },
                ty: HirType::Erased,
                origin: origin(),
            },
            Op {
                kind: OpKind::FieldSet {
                    object: ValueId(2),
                    field: 0,
                    value: ValueId(1),
                },
                ty: HirType::Void,
                origin: origin(),
            },
            // The frame is what is handed over; the array is not an argument.
            Op {
                kind: OpKind::Call {
                    callee: Callee::Direct("Closure0#call".to_owned()),
                    args: vec![ValueId(2)],
                    frame: None,
                },
                ty: HirType::Void,
                origin: origin(),
            },
            Op {
                kind: OpKind::Length(ValueId(1)),
                ty: HirType::NUMBER,
                origin: origin(),
            },
        ];
        let mut program = one_function(values, numbers.clone());
        // The closure's own body: it reads the array back out of the frame and
        // pushes. Nothing here is in the caller's `values`, which is the point.
        let pushes = vec![
            Op {
                kind: OpKind::ConstFloat(1.0),
                ty: HirType::NUMBER,
                origin: origin(),
            },
            Op {
                kind: OpKind::ObjectNew {
                    frame: true,
                    region: None,
                },
                ty: HirType::Erased,
                origin: origin(),
            },
            Op {
                kind: OpKind::FieldGet {
                    object: ValueId(1),
                    field: 0,
                },
                ty: numbers,
                origin: origin(),
            },
            Op {
                kind: OpKind::Call {
                    callee: Callee::External("nts_array_push".to_owned()),
                    args: vec![ValueId(2), ValueId(0)],
                    frame: None,
                },
                ty: HirType::NUMBER,
                origin: origin(),
            },
        ];
        let mut closure = one_function(pushes, HirType::Void);
        closure.funcs[0].name = "Closure0#call".to_owned();
        program.funcs.append(&mut closure.funcs);
        program
    }

    /// The control: allocated, indexed and measured, handed to nothing. The
    /// `push` is on a *different* array, so the program is growable and this one
    /// still keeps its length.
    fn only_read() -> Program {
        let numbers = HirType::Managed(ManagedType::Array(Box::new(HirType::NUMBER)));
        let values = vec![
            Op {
                kind: OpKind::ConstFloat(4.0),
                ty: HirType::NUMBER,
                origin: origin(),
            },
            Op {
                kind: OpKind::ArrayNew {
                    length: ValueId(0),
                    fill: ArrayFill::Holes,
                    region: None,
                },
                ty: numbers.clone(),
                origin: origin(),
            },
            Op {
                kind: OpKind::ArrayNew {
                    length: ValueId(0),
                    fill: ArrayFill::Holes,
                    region: None,
                },
                ty: numbers.clone(),
                origin: origin(),
            },
            Op {
                kind: OpKind::ArrayGet {
                    array: ValueId(1),
                    index: ValueId(0),
                    checked: false,
                },
                ty: HirType::NUMBER,
                origin: origin(),
            },
            Op {
                kind: OpKind::Length(ValueId(1)),
                ty: HirType::NUMBER,
                origin: origin(),
            },
            Op {
                kind: OpKind::Retain(ValueId(1)),
                ty: HirType::Void,
                origin: origin(),
            },
            Op {
                kind: OpKind::Call {
                    callee: Callee::External("nts_array_push".to_owned()),
                    args: vec![ValueId(2), ValueId(0)],
                    frame: None,
                },
                ty: HirType::NUMBER,
                origin: origin(),
            },
        ];
        one_function(values, numbers)
    }

    fn one_function(values: Vec<Op>, _ty: HirType) -> Program {
        let ops = (0..values.len())
            .map(|index| ValueId(u32::try_from(index).unwrap_or(0)))
            .collect();
        Program {
            funcs: vec![Func {
                name: "f".to_owned(),
                params: Vec::new(),
                return_type: HirType::Void,
                values,
                blocks: vec![Block {
                    params: Vec::new(),
                    ops,
                    terminator: Terminator::Return(None),
                }],
                origin: origin(),
                exported: true,
                raises: false,
                initializes_receiver: false,
                async_result: None,
                frame: None,
                abstract_declaration: false,
                obligations: Vec::new(),
                exact: rustc_hash::FxHashMap::default(),
                written_return: None,
                result_absent: crate::hir::Absent::Impossible,
                validation: None,
                written_return_elements: Vec::new(),
            }],
            globals: Vec::new(),
            layouts: Vec::new(),
            ..Program::default()
        }
    }

    #[test]
    fn only_types_that_can_lead_back_to_themselves_can_be_in_a_cycle() {
        // The question a cycle collector has to ask about every object, answered
        // once per type instead. `Wrapper` holds a reference and still cannot be
        // in a cycle, which is the case that matters: it is the common one.
        let program = Program {
            funcs: Vec::new(),
            globals: Vec::new(),
            layouts: vec![
                // 0: Node { next: Node } -- a cycle in one line.
                layout("Node", 1, vec![field("next", object(1))]),
                // 1: Leaf { value: number }
                layout("Leaf", 2, vec![field("value", HirType::NUMBER)]),
                // 2: Wrapper { inner: Leaf }
                layout("Wrapper", 3, vec![field("inner", object(2))]),
                // 3: Left { right: Right } and 4: Right { left: Left }
                layout("Left", 4, vec![field("right", object(5))]),
                layout("Right", 5, vec![field("left", object(4))]),
                // 5: Tree { children: Tree[] } -- through an array.
                layout(
                    "Tree",
                    6,
                    vec![field(
                        "children",
                        HirType::Managed(ManagedType::Array(Box::new(object(6)))),
                    )],
                ),
            ],
            ..Program::default()
        };

        assert_eq!(
            program.cyclic_layouts(),
            vec![true, false, false, true, true, true],
        );
    }

    #[test]
    #[allow(clippy::expect_used)]
    fn raw_map_helpers_keep_the_key_edges_and_the_descriptor_decisions() {
        let call = |name: &str, args: Vec<ValueId>| OpKind::Call {
            callee: Callee::External(name.to_owned()),
            args,
            frame: None,
        };
        let op = |kind, ty| Op {
            kind,
            ty,
            origin: origin(),
        };
        let erase = |value| {
            op(
                OpKind::Erase {
                    value: ValueId(value),
                    absent: Absent::Impossible,
                    slots: Absent::Impossible,
                },
                HirType::Erased,
            )
        };
        for key in [object(1), HirType::Erased] {
            let map = HirType::Managed(ManagedType::Map(
                Box::new(key.clone()),
                Box::new(HirType::Erased),
            ));
            let kind = tables::key_kind(&key);
            let mut program = one_function(
                vec![
                    op(OpKind::ConstInt(i128::from(kind)), tables::KIND_TYPE),
                    op(call("nts_map_new", vec![ValueId(0)]), map.clone()),
                    op(
                        OpKind::ObjectNew {
                            frame: false,
                            region: None,
                        },
                        object(1),
                    ),
                    erase(2),
                    op(OpKind::ConstFloat(2.5), HirType::NUMBER),
                    erase(4),
                    op(
                        call(
                            "nts_map_set",
                            vec![ValueId(1), ValueId(3), ValueId(5), ValueId(0)],
                        ),
                        map.clone(),
                    ),
                ],
                HirType::Void,
            );
            program.layouts = vec![
                layout("Key", 1, vec![field("map", map.clone())]),
                layout("Other", 2, vec![field("payload", HirType::Erased)]),
            ];
            let placement = program.cycles();
            let seal = memory::CycleSeal::of(&program).expect("well-formed descriptor inputs");
            assert_eq!(placement.cyclic, [true, false]);
            assert!(placement.buffers(&map) && placement.array(&object(1)));
            let plan = tables::plan_native_layouts(&program, &memory::Contents::observe(&program));
            assert!(!plan.is_empty());
            plan.apply(&mut program);
            let rewritten = &program.funcs[0].value(ValueId(1)).kind;
            assert!(
                matches!(rewritten, OpKind::Call { callee: Callee::External(name), .. }
                if name == "nts_map_new_f64")
            );
            let emission = program.cycles();
            assert_eq!(placement.cyclic, emission.cyclic);
            assert_eq!(placement.buffers(&map), emission.buffers(&map));
            assert_eq!(placement.array(&object(1)), emission.array(&object(1)));
            assert_eq!(placement.array(&object(2)), emission.array(&object(2)));
            assert_eq!(seal.check(&program, "tables::NativeLayouts::apply"), None);
        }
    }

    /// A terminal-only payload whose erased source is shared with the hot
    /// block (`shared`) or packaged for the cold call alone.
    fn terminal_erasure_program(shared: bool) -> Program {
        let op = |kind, ty| Op {
            kind,
            ty,
            origin: origin(),
        };
        let call = |name: &str, args| OpKind::Call {
            callee: Callee::External(name.to_owned()),
            args,
            frame: None,
        };
        let mut program = one_function(
            vec![
                op(
                    OpKind::ObjectNew {
                        frame: false,
                        region: None,
                    },
                    object(1),
                ),
                op(
                    OpKind::Erase {
                        value: ValueId(0),
                        absent: Absent::Impossible,
                        slots: Absent::Impossible,
                    },
                    HirType::Erased,
                ),
                op(OpKind::ConstBool(true), HirType::Bool),
                op(
                    OpKind::ConstString("bad field".into()),
                    HirType::Managed(ManagedType::String),
                ),
                op(call("nts_string_truthy", vec![ValueId(3)]), HirType::Bool),
                op(
                    call("nts_uncaught", vec![ValueId(1), ValueId(3)]),
                    HirType::Void,
                ),
                op(
                    OpKind::FieldSet {
                        object: ValueId(0),
                        field: 0,
                        value: ValueId(1),
                    },
                    HirType::Void,
                ),
            ],
            HirType::Void,
        );
        program.layouts = vec![layout(
            "ErrorWithPayload",
            1,
            vec![field("payload", HirType::Erased)],
        )];
        let func = &mut program.funcs[0];
        func.blocks[0].ops = (0..=2).map(ValueId).collect();
        func.blocks[0].terminator = Terminator::Branch {
            cond: ValueId(2),
            then_target: BlockId(1),
            then_args: Vec::new(),
            else_target: BlockId(2),
            else_args: Vec::new(),
        };
        if !shared {
            // The arena is an input to Cycles as well as the placed operations.
            func.values.pop();
        }
        func.blocks.extend([
            Block {
                params: Vec::new(),
                ops: vec![ValueId(3), ValueId(4), ValueId(5)],
                terminator: Terminator::Unreachable,
            },
            Block {
                params: Vec::new(),
                ops: if shared { vec![ValueId(6)] } else { Vec::new() },
                terminator: Terminator::Return(None),
            },
        ]);
        program
    }

    fn check_empty_terminal_contents(program: &mut Program, seal: &mut memory::CycleSeal) {
        let options = PreparationOptions {
            provider: Memory::ReferenceCounting,
            ..PreparationOptions::new(backend::Backend::C, EntryUnwind::Terminal)
        };
        let before = memory::CycleSeal::checkpoint_runs();
        let (accumulators, inputs, changed_layouts) =
            optimize_contents(program, &options, false, false, &mut Vec::new(), Some(seal));
        assert_eq!(accumulators.rewritten, 0);
        assert!(!changed_layouts);
        let cleanup = inputs.prepare(program);
        let contents = elide_contents(program, cleanup, Some(seal));
        assert!(contents.elisions.is_empty());
        assert_eq!(memory::CycleSeal::checkpoint_runs(), before);
    }

    #[allow(clippy::expect_used)]
    fn outline_terminal_erasure(shared: bool) -> Program {
        let mut program = terminal_erasure_program(shared);
        let seal = memory::CycleSeal::of(&program).expect("well-formed descriptor inputs");
        assert_eq!(seal.cycles().cyclic, [shared]);
        let before = memory::CycleSeal::checkpoint_runs();
        let mut replayed = false;
        let (outlined, failure) = memory::CycleSeal::prepare(
            Some(seal),
            &mut program,
            || {
                replayed = true;
                let original = terminal_erasure_program(shared);
                let seal = memory::CycleSeal::of(&original);
                Ok((original, seal))
            },
            |program, seal, _| {
                let seal = seal.expect("both runs have a sealed revision");
                check_empty_terminal_contents(program, seal);
                let outlined = cold_regions::outline(program);
                for outline in &outlined {
                    seal.follow(&outline.from, &outline.into, outline.values.iter().copied());
                }
                seal.checkpoint(program, "cold_regions::outline");
                outlined
            },
        );
        assert_eq!(outlined.len(), 1);
        assert_eq!(failure, None);
        assert!(!replayed);
        assert_eq!(memory::CycleSeal::checkpoint_runs(), before);
        assert_eq!(program.cycles().cyclic, [shared]);
        let cold = &program.funcs[1];
        let expected = if shared { HirType::Erased } else { object(1) };
        assert_eq!(cold.params[0].ty, expected);
        assert_eq!(
            cold.values
                .iter()
                .any(|op| matches!(op.kind, OpKind::Erase { .. })),
            !shared,
        );
        assert_eq!(
            program.funcs[0].blocks[0].ops.contains(&ValueId(1)),
            shared,
            "terminal-only packaging leaves the hot block",
        );
        program
    }

    #[test]
    fn outlining_preserves_terminal_erasure_sources() {
        for shared in [false, true] {
            outline_terminal_erasure(shared);
        }
    }

    #[test]
    #[allow(clippy::expect_used)]
    fn an_expansion_after_outlining_names_its_pass() {
        let program = outline_terminal_erasure(false);
        for (repeat, pass) in [
            (true, "injected self-edge"),
            (false, "expansion not reproduced on rerun"),
        ] {
            let mut subject = program.clone();
            let seal = memory::CycleSeal::of(&subject).expect("well-formed descriptors");
            let ((), failure) = memory::CycleSeal::prepare(
                Some(seal),
                &mut subject,
                || Ok((program.clone(), memory::CycleSeal::of(&program))),
                |program, seal, replay| {
                    let seal = seal.expect("both runs have a sealed revision");
                    check_empty_terminal_contents(program, seal);
                    seal.checkpoint(program, "before injection");
                    if repeat || !replay {
                        program.layouts[0].fields.push(field("self", object(1)));
                    }
                    seal.checkpoint(program, "injected self-edge");
                },
            );
            assert!(matches!(
                failure,
                Some(verify::Invalid::CollectorDescriptorExpanded {
                    pass: actual,
                    layout,
                    site: Some(_),
                }) if actual == pass && layout == "ErrorWithPayload"
            ));
        }
    }

    /// A program lowered by hand ([`RawProgram::from_lowered`]) keeps no
    /// lowering inputs: its collector failure is named by that refusal, and
    /// the late passes never run a second time.
    #[test]
    #[allow(clippy::expect_used)]
    fn a_hand_lowered_program_refuses_collector_replay_by_name() {
        let program = outline_terminal_erasure(false);
        let mut lowered = lower::Lowered::default();
        lowered.program = program.clone();
        let raw = RawProgram::from_lowered(lowered, &runtime::ForeignTable::default());
        let mut subject = program;
        let seal = memory::CycleSeal::of(&subject).expect("well-formed descriptors");
        let ((), failure) = memory::CycleSeal::prepare(
            Some(seal),
            &mut subject,
            || raw.source.relower().map(|lowered| (lowered.program, None)),
            |program, seal, replay| {
                assert!(!replay, "a hand-lowered program has nothing to replay");
                let seal = seal.expect("the first run is sealed");
                check_empty_terminal_contents(program, seal);
                program.layouts[0].fields.push(field("self", object(1)));
                seal.checkpoint(program, "injected self-edge");
            },
        );
        assert!(matches!(
            failure,
            Some(verify::Invalid::CollectorDescriptorExpanded {
                pass,
                layout,
                site: Some(_),
            }) if pass == REPLAY_WITHOUT_INPUTS && layout == "ErrorWithPayload"
        ));
    }

    #[test]
    #[allow(clippy::expect_used)]
    fn a_different_pre_late_hir_stops_replay_before_attribution() {
        let mut subject = terminal_erasure_program(false);
        let seal = memory::CycleSeal::of(&subject).expect("well-formed descriptors");
        let ((), failure) = memory::CycleSeal::prepare(
            Some(seal),
            &mut subject,
            || {
                let mut different = terminal_erasure_program(false);
                // The change leaves the proof and the HIR's shape alone.
                different.funcs[0].values[2].kind = OpKind::ConstBool(false);
                let seal = memory::CycleSeal::of(&different);
                Ok((different, seal))
            },
            |program, _, replay| {
                assert!(
                    !replay,
                    "the late passes must not run on a different revision"
                );
                program.layouts[0].fields.push(field("self", object(1)));
            },
        );
        assert_eq!(
            failure,
            Some(verify::Invalid::CollectorDescriptorUnproved {
                pass: "pre-late HIR differs on rerun",
            })
        );
    }

    use nts_frontend_ts::{
        Frontend,
        transform::{NodeTypes, SourceTransform, TransformInput},
    };

    #[derive(Debug)]
    struct CaptureOverlay(&'static str);

    impl SourceTransform for CaptureOverlay {
        fn identity(&self) -> String {
            self.0.to_owned()
        }

        fn transform(&mut self, file: &TransformInput<'_>, _: &NodeTypes<'_>) -> Option<String> {
            (file.path.file_name() == Some("main.ts")).then(|| self.0.to_owned())
        }

        fn revise(&mut self, _: &camino::Utf8Path, _: &[(u32, u32)]) -> Option<String> {
            None
        }
    }

    #[derive(Debug)]
    struct OverlayProject<'a> {
        directory: &'a camino::Utf8Path,
        overlay: std::sync::Mutex<&'static str>,
    }

    #[allow(clippy::expect_used)]
    impl ReplayCapture for OverlayProject<'_> {
        fn recapture(&self) -> Option<SemanticSnapshot> {
            let overlay = *self.overlay.lock().expect("private capture input");
            let snapshot = Frontend::new(self.directory)
                .with_checkers(std::num::NonZeroU16::MIN)
                .with_transform(Box::new(CaptureOverlay(overlay)))
                .snapshot_for_compilation(&self.directory.join("tsconfig.json"))
                .expect("capture the project with its overlay");
            assert!(!snapshot.has_errors());
            Some(snapshot)
        }
    }

    #[test]
    #[allow(clippy::expect_used)]
    fn a_changed_source_overlay_stops_collector_replay_by_name() {
        const ORIGINAL: &str = "export function work(n: number): number { return n + 1; }";
        const CHANGED: &str = "export function work(n: number): number { return n + 2; }";
        let directory = crate::scratch::ScratchDir::in_target("collector-replay-overlay");
        std::fs::write(
            directory.join("tsconfig.json"),
            r#"{"compilerOptions":{"strict":true,"types":[]},"files":["main.ts"]}"#,
        )
        .expect("write project configuration");
        std::fs::write(
            directory.join("main.ts"),
            "export function work(n: number): number { return n + 0; }",
        )
        .expect("write source");
        let input = OverlayProject {
            directory: &directory,
            overlay: std::sync::Mutex::new(ORIGINAL),
        };
        let options = PreparationOptions {
            provider: Memory::ReferenceCounting,
            ..PreparationOptions::new(backend::Backend::C, EntryUnwind::Terminal)
        };
        for (replacement, expected_pass) in [
            (ORIGINAL, "injected unreadable operand"),
            (CHANGED, "pre-late HIR differs on rerun"),
        ] {
            *input.overlay.lock().expect("private capture input") = ORIGINAL;
            let snapshot = input.recapture().expect("the original snapshot");
            let entries = nts_frontend_ts::entry_uris(&directory.join("tsconfig.json"), &snapshot);
            let raw = RawProgram::lower_with_capture(
                &snapshot,
                entries,
                runtime::ForeignTable::default(),
                &input,
            );
            drop(snapshot);
            let EarlyPreparation {
                mut program,
                cycle_seal,
                ..
            } = prepare_early(
                raw.lowered,
                rustc_hash::FxHashMap::default(),
                &options,
                MemoryObservation::Off,
            );
            *input.overlay.lock().expect("private capture input") = replacement;
            let ((), failure) = memory::CycleSeal::prepare(
                cycle_seal,
                &mut program,
                || {
                    let recreated = prepare_early(
                        raw.source.relower().expect("the replay snapshot"),
                        rustc_hash::FxHashMap::default(),
                        &options,
                        MemoryObservation::Off,
                    );
                    Ok((recreated.program, recreated.cycle_seal))
                },
                |program, seal, replay| {
                    assert!(!replay || replacement == ORIGINAL);
                    let func = program
                        .funcs
                        .iter_mut()
                        .find(|func| func.name == "work")
                        .expect("the overlay function survived preparation");
                    func.values.push(Op {
                        kind: OpKind::Convert(ValueId(u32::MAX)),
                        ty: HirType::NUMBER,
                        origin: func.origin.clone(),
                    });
                    seal.expect("the original input was readable")
                        .checkpoint(program, "injected unreadable operand");
                },
            );
            assert_eq!(
                failure,
                Some(verify::Invalid::CollectorDescriptorUnproved {
                    pass: expected_pass
                })
            );
        }
    }

    #[test]
    fn a_field_of_unknown_layout_is_assumed_to_lead_anywhere() {
        // Unknown has to mean yes. A type this program has no layout for could
        // lead back, and a collector that skipped the object on that basis would
        // skip a cycle.
        let program = Program {
            funcs: Vec::new(),
            globals: Vec::new(),
            layouts: vec![layout("Holder", 1, vec![field("other", object(99))])],
            ..Program::default()
        };
        assert_eq!(program.cyclic_layouts(), vec![true]);
        let mut scalar_targets = Vec::new();
        program.reaches(
            &HirType::Managed(ManagedType::BoxedBigInt),
            &[],
            &[],
            &mut scalar_targets,
        );
        assert!(
            scalar_targets.is_empty(),
            "a boxed integer cannot retain an object"
        );
    }

    #[test]
    fn a_number_lowers_to_a_double_until_specialized() {
        // The conservative choice, and the one specialization exists to improve on.
        assert_eq!(HirType::NUMBER, HirType::Float { bits: 64 });
    }

    #[test]
    fn scalars_and_managed_references_are_disjoint() {
        // What a write barrier is decided from: an exact scalar needs none and
        // can live in a register; a managed reference needs both a barrier and a
        // root slot across a safepoint.
        let scalar = HirType::Int {
            bits: 32,
            signed: true,
        };
        let managed = HirType::Managed(ManagedType::String);

        assert!(scalar.is_scalar() && !scalar.is_managed());
        assert!(managed.is_managed() && !managed.is_scalar());
    }

    #[test]
    fn void_and_never_are_distinct() {
        // `never` says control does not come back, which lets a backend drop
        // everything after the call. `void` says it does, with no value.
        assert_ne!(HirType::Void, HirType::Never);
        assert!(!HirType::Never.is_scalar());
    }
}
