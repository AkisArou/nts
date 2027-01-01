//! `SemanticSnapshot` v1 — the versioned, serializable frontend output.
//!
//! # Representation
//!
//! Everything is a flat `Vec` indexed by a newtype id. No `Rc`, no `RefCell`,
//! no back-pointers. This is deliberate and is the single hardest decision to
//! reverse later:
//!
//! - the whole snapshot serializes with `postcard` in one pass;
//! - ids are `Copy` and 4 bytes, so analysis maps stay small;
//! - a cache key is a digest over the bytes, not a graph walk;
//! - cycles in the *data* (a type referring to itself) cost nothing, because
//!   the reference is an index rather than a pointer.
//!
//! # Versioning
//!
//! [`SCHEMA_VERSION`] participates in every cache key. Changing any type in this
//! module without bumping it will serve stale artifacts, so the bump is not
//! optional bookkeeping — it is the correctness mechanism.

use nts_diagnostics::SourceFile;
use rustc_hash::FxHashMap;
use serde::{Deserialize, Serialize};

use crate::origin::Origin;

/// Bump on **any** change to the types in this module.
///
/// The snapshot is versioned. The frontend's snapshot cache stores this beside
/// every entry and serves an entry only when it matches
/// (`frontend-ts/src/cache.rs`), so a stale snapshot cannot be silently reused
/// across a schema change.
///
/// **An additive field is a change too.** One marked `#[serde(default)]`
/// does not fail on a snapshot written before it existed: it reads as
/// absent, so a program's `@ntsVtable` would lose its slot without a word.
/// The frontend's own cache is additionally keyed on the compiler binary
/// (`built_by` in `frontend-ts/src/cache.rs`), which is why a missed bump has
/// not been an emergency there; anything else that keeps a snapshot across
/// binaries has only this number. W2's `vtable`, `hresult` and `factory`
/// landed at 26 without one, and two lanes' bumps met on a rebase as the
/// same line and merged into none: whoever lands second takes the next
/// number, and checks that it did. 30: `composable` and `overridable`, for a
/// class written over a composable Windows Runtime class; and GTK's `vfunc`
/// and `gtype`, which landed at 29 without one. 31: `SourceFile::rewritten_by`,
/// a file a source transform rewrote before it was read. 32: `via`, the
/// interface a Windows Runtime class's member is called through. 33:
/// `listener`, a Windows Runtime class's `addEventListener`. 34: `iterate`, a
/// Windows Runtime vector's `for...of`. 35: `SourceFile::rewritten_map`,
/// where a rewritten file's text came from. 36: a type alias carries its
/// `native` tags, a Windows Runtime interface's `@ntsQuery` IID. 37:
/// `runtime_class`, a sealed Windows Runtime class a binding declares. 40:
/// `TypeKind::Evolving`, the checker's `autoType` kept apart from its `anyType`
/// -- two facts one variant had been flattening. 41: `vfunc_out`, the out
/// parameters a `GObject` override answers as a tuple. 42: `intrinsic`, the
/// compiler-defined declaration a call names (`@ntsIntrinsic gobject.signal`).
/// 43: `bound_by` and `is`, a declaration bound by delegation and its
/// `instanceof` test (`@ntsBoundBy`, `@ntsIs`), and `bound_types`, the types
/// those bindings resolve to. 44: declaration-attached JVM contracts and their
/// three-way parameter-retention evidence. 45: `packages`, a module's
/// pkg-config packages (`@ntsPackage`). 46: `SymbolRecord::library`, the
/// library a symbol the program does not declare comes from. 47: the atomic
/// native frontend switch: nts-owned semantic facts, exact property keys,
/// lossless JavaScript text, and removal of unused predicate-subject fields.
/// 48: effective project settings and governed-construct lowering checks.
/// 49: effective checker strictness options, reported without nts policy.
/// 50: the complete native strict-option group and the native-resolved config
/// responsible for each disabled member, for project compile policy.
/// 51: owned source contexts and declaration sites, including external symbols
/// and selected overloads, for inspection-to-final-capture rebinding.
/// 52: checker-proved membership in the global value and type binding tables.
/// 53: tuple element kinds, initial fixed prefix and readonly metadata.
/// 55: `SourceFile::root`, the program's root files.
/// 56: `declared_signatures`, an implementation's own signature where its
/// overloads' first differs.
/// 57: checked value declaration provenance and compatible ambient-global links.
/// 58: checked Node timer provider type and entry points.
/// 59: `GeneratedReason::StackGuard`, the generated origin of a stack check.
/// 60: `ambient_values` and `ambient_members` with `AmbientValue`, `AmbientAccess` and `AmbientMember`, and the erased-static-field modifier.
/// 61: `value_transfers`, the checked suppliers at owned value sites.
/// 62: `GeneratedReason::RaiseCheck`, the generated origin of an operation's raise test.
/// 63: `value_transfers` removed again, with the module-cut supplier tracking that read it.
/// 64: `SourceFile::bundled_by`, the compiler provider that supplied a source no disk holds.
/// 65: `SourceFile::bundled` replaces it, with that provider and the text it supplied.
/// 66: `source_builtin_calls`, the checked source function that supplies a call through the builtin surface.
/// 67: `source_builtin_modules`, the checked source module whose classes supply a library namespace's.
/// 68: `TypeKind::KeyOf`, the keys of a type parameter.
pub const SCHEMA_VERSION: u32 = 69;

/// A TypeScript symbol, as the checker resolved it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct SymbolId(pub u32);

/// A TypeScript type, as the checker computed it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct TypeId(pub u32);

/// A call signature.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct SignatureId(pub u32);

/// A node in the flattened AST.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct NodeId(pub u32);

/// A module in the source graph.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct ModuleId(pub u32);

/// Effective project settings used by the checker and runtime-semantic checks.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "independent effective TypeScript settings"
)]
pub struct ProjectSemantics {
    pub use_define_for_class_fields: bool,
    pub experimental_decorators: bool,
    pub emit_decorator_metadata: bool,
    pub verbatim_module_syntax: bool,
    pub preserve_const_enums: bool,
    pub isolated_modules: bool,
    /// The native checker's effective strict bundle; individual options can
    /// override it. This records checker configuration, not an nts requirement.
    pub strict: bool,
    pub strict_null_checks: bool,
    pub no_implicit_any: bool,
    pub strict_function_types: bool,
    pub strict_bind_call_apply: bool,
    pub strict_property_initialization: bool,
    pub strict_builtin_iterator_return: bool,
    pub no_implicit_this: bool,
    pub use_unknown_in_catch_variables: bool,
    /// Independent native default true; explicit false is refused at compilation.
    pub always_strict: bool,
    pub no_unchecked_indexed_access: bool,
    pub exact_optional_property_types: bool,
    /// The actual setting and configuration that disabled an effective strict
    /// option. Empty for strict projects; absent provenance is never guessed.
    pub disabled_strict_sources: Vec<StrictOptionSource>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StrictOptionSource {
    pub name: String,
    /// Normalized workspace URI, including `..` for a configuration outside it.
    pub configuration: String,
    /// The individual option, or `strict` for an inherited bundle default.
    pub setting: String,
}

impl Default for ProjectSemantics {
    fn default() -> Self {
        Self {
            use_define_for_class_fields: true,
            experimental_decorators: false,
            emit_decorator_metadata: false,
            verbatim_module_syntax: false,
            preserve_const_enums: false,
            isolated_modules: false,
            strict: true,
            strict_null_checks: true,
            no_implicit_any: true,
            strict_function_types: true,
            strict_bind_call_apply: true,
            strict_property_initialization: true,
            strict_builtin_iterator_return: true,
            no_implicit_this: true,
            use_unknown_in_catch_variables: true,
            always_strict: true,
            no_unchecked_indexed_access: false,
            exact_optional_property_types: false,
            disabled_strict_sources: Vec::new(),
        }
    }
}

/// The complete semantic view of one compilation.
///
/// Produced by the native frontend; consumed by `nts-core`. Nothing
/// downstream of this type is permitted to call the TypeScript checker.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SemanticSnapshot {
    /// Must equal [`SCHEMA_VERSION`]; checked by [`SemanticSnapshot::validate`].
    pub schema_version: u32,
    pub semantics: ProjectSemantics,
    /// Indexed by `nts_diagnostics::SourceId`.
    pub sources: Vec<SourceFile>,
    /// Interned source contents and owning checked projects, including libraries
    /// outside the captured syntax set. Locators alone do not certify semantics.
    pub declaration_sources: Vec<crate::DeclarationSource>,
    /// Captured source to its owning declaration context. Diagnostic-only
    /// sources have no entry.
    pub source_contexts: FxHashMap<nts_diagnostics::SourceId, crate::DeclarationSourceId>,
    /// JavaScript sources whose ordinary type errors the frontend suppresses.
    pub unchecked_javascript: std::collections::BTreeSet<nts_diagnostics::SourceId>,
    /// Indexed by [`ModuleId`].
    pub modules: Vec<ModuleRecord>,
    /// Indexed by [`SymbolId`].
    pub symbols: Vec<SymbolRecord>,
    /// Indexed by [`TypeId`].
    pub types: Vec<TypeRecord>,
    /// Reachable standard symbols, identified by the native checker. A key is
    /// compared with this `TypeId`, never with a description or internal name.
    pub well_known_symbols: std::collections::BTreeMap<crate::WellKnownSymbol, TypeId>,
    /// Indexed by [`SignatureId`].
    pub signatures: Vec<SignatureRecord>,
    /// Indexed by [`NodeId`]. Flattened from the native AST into nts child slots.
    pub nodes: Vec<NodeRecord>,
    /// The exceptional value references whose checker binding is erased.
    pub ambient_values: std::collections::BTreeMap<NodeId, AmbientValue>,
    /// Direct member accesses through erased ambient receivers. The access
    /// names the runtime member. A bracket key keeps its own expression symbol.
    pub ambient_members: std::collections::BTreeMap<NodeId, AmbientMember>,
    /// Index signatures of a type — `[key: string]: T`.
    ///
    /// The single fact that decides representation: a type with an index
    /// signature cannot be a flat struct with fixed field offsets, because its
    /// keys are not known at compile time. Missing it means emitting a struct for
    /// something that needs a map, and every dynamic key silently misses.
    pub index_signatures: FxHashMap<TypeId, Vec<IndexSignature>>,
    /// Base types of a class or interface type, in declaration order.
    ///
    /// `extends` first, then `implements`. Needed because the property list of a
    /// derived type is *flattened* — it already contains inherited members, with
    /// nothing to say where they came from. On the JVM only own fields belong in
    /// `field_info`; in C, base fields must come first at fixed offsets so an
    /// upcast is a no-op pointer cast.
    pub base_types: FxHashMap<TypeId, Vec<TypeId>>,
    /// Type arguments of a generic type reference, in declaration order.
    ///
    /// A generic class arrives here as *two* object types: the declaration, whose
    /// arguments are its own type parameters, and one instantiation per distinct
    /// use, whose arguments are what it was instantiated at and whose properties
    /// the checker has already substituted. Both carry the declaring symbol, so
    /// they can be grouped; zipping the two argument lists is what turns `T` into
    /// `number` for the bodies, which the checker does not substitute because the
    /// AST nodes inside a generic method are shared by every instantiation.
    ///
    /// A side map rather than a field on [`TypeKind::Object`], for the reason
    /// [`Self::base_types`] is one: it is a fact *about* a type that only some
    /// types have, and putting it in the kind would make every match on an object
    /// type mention it.
    pub type_arguments: FxHashMap<TypeId, Vec<TypeId>>,
    /// Declared outer/local parameter count of a reference's native target.
    /// The argument vector may additionally carry a receiver's `this` binding.
    /// Absent is unknown; a present zero proves a nongeneric declaration.
    /// Captured where carried dispatch needs it, rather than for every reference.
    pub reference_parameter_counts: FxHashMap<TypeId, u32>,
    /// Compile-time constant value of a node, where the checker folded one.
    ///
    /// Covers enum members and the sites that read them. `Color.Red` becomes an
    /// immediate rather than a property load, and a `const enum` member *must*
    /// fold: the enum object does not exist at runtime, so a backend that emitted
    /// a load would be reading a member of nothing.
    pub constants: FxHashMap<NodeId, ConstantValue>,
    /// Which signature each call site resolves to.
    ///
    /// The difference between emitting a static call and emitting a dispatch. A
    /// backend that does not know the callee has to go through a function value;
    /// one that does can emit `call helper` and inline it.
    pub call_targets: FxHashMap<NodeId, CallTarget>,
    /// Source entries selected for builtins, indexed by the original call site.
    pub source_builtin_calls: std::collections::BTreeMap<NodeId, SourceBuiltinCall>,
    /// Source modules selected for library namespaces, indexed by the
    /// namespace's global symbol in the application's program. The checker's
    /// facts keep the library's declarations; lowering reads each class of the
    /// namespace as the module's export of that name.
    pub source_builtin_modules: std::collections::BTreeMap<SymbolId, SourceBuiltinModule>,
    /// The checked source implementation selected for the Node timer globals.
    pub node_timers: Option<NodeTimerProvider>,
    /// What the checker said about this program.
    ///
    /// A snapshot is produced even when the program does not typecheck, because
    /// an editor or a diagnostic run wants it either way. Deciding whether to
    /// *build* is a separate question — see [`SemanticSnapshot::has_errors`].
    pub diagnostics: Vec<nts_diagnostics::Diagnostic>,
    /// Type assigned to a node, for the nodes that have one.
    ///
    /// Sparse on purpose: only nodes the lowering actually needs a type for are
    /// queried, which is what keeps the frontend's round-trip count bounded by
    /// file count rather than node count.
    pub node_types: FxHashMap<NodeId, TypeId>,
    /// The signature a function-like declaration declares, where it is not the
    /// one its type's first call signature gives.
    ///
    /// A declaration's type is its *symbol's*: for an overloaded function or
    /// method that is the overload set, whose first signature is the first
    /// overload's. So an implementation `from(value: unknown)` behind a generic
    /// first overload `from<T>(value: T)` read as generic, with the overload's
    /// type parameters, which its body never names. The checker's own
    /// signature of the declaration says what the body binds; it is recorded
    /// only where the two differ, which is every declaration of an overload set
    /// but the first.
    #[serde(default)]
    pub declared_signatures: FxHashMap<NodeId, SignatureId>,
    /// Each type a program does not own but uses, mapped to the type that
    /// implements it: lib.dom.d.ts's `Element` to `nts:dom`'s `Element`
    /// handle, where an overlay says `/** @ntsBoundBy "nts:dom" Element */
    /// interface Element {}`.
    ///
    /// Derived from the nodes and `node_types` once every file is in, so that
    /// everything deciding a representation from the snapshot alone -- a
    /// closure's signature, a native parameter, a local -- gives a bound type
    /// one answer. runtime/chromium/docs/lib-dom.md, "bind by delegation".
    #[serde(default)]
    pub bound_types: FxHashMap<TypeId, TypeId>,
}

/// Modifiers written on a declaration.
///
/// Derived from the declaration's own modifier keywords, so this costs no round
/// trips — but it is stored rather than re-walked, because scanning children for
/// keyword kinds at every use is the kind of thing that gets written slightly
/// differently in each backend.
///
/// These map close to directly onto emission: `static`, `abstract` and `final`
/// (from `readonly`) are JVM access flags on `method_info` and `field_info`, and
/// `async` decides whether a function lowers to a state machine at all.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Hash, Serialize, Deserialize)]
pub struct DeclarationModifiers(pub u16);

impl DeclarationModifiers {
    pub const EXPORT: Self = Self(1 << 0);
    pub const DEFAULT: Self = Self(1 << 1);
    pub const DECLARE: Self = Self(1 << 2);
    pub const ABSTRACT: Self = Self(1 << 3);
    pub const STATIC: Self = Self(1 << 4);
    pub const READONLY: Self = Self(1 << 5);
    pub const ASYNC: Self = Self(1 << 6);
    pub const OVERRIDE: Self = Self(1 << 7);
    pub const PUBLIC: Self = Self(1 << 8);
    pub const PRIVATE: Self = Self(1 << 9);
    pub const PROTECTED: Self = Self(1 << 10);
    /// `const` as a modifier, as on `const enum`. Not the `const` of a variable
    /// declaration — that lives in [`NodeRecord::flags`].
    pub const CONST: Self = Self(1 << 11);
    /// The `*` of `function*` — a generator declaration.
    ///
    /// Not a modifier in the grammar: it is the declaration's `asteriskToken`,
    /// a child node rather than a keyword in the modifier list. It is recorded
    /// as one because that is where every other "what kind of function is this"
    /// question is already answered, and because the alternative is for the
    /// lowering to go looking for a token whose kind it shares with the
    /// multiplication operator.
    pub const GENERATOR: Self = Self(1 << 12);
    /// A source static field that the TypeScript emitter does not install.
    pub const ERASED_STATIC_FIELD: Self = Self(1 << 13);

    #[must_use]
    pub const fn contains(self, other: Self) -> bool {
        (self.0 & other.0) == other.0
    }

    #[must_use]
    pub const fn union(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }

    #[must_use]
    pub const fn is_empty(self) -> bool {
        self.0 == 0
    }
}

/// What a heritage clause declares.
///
/// A class carries one clause per keyword, and the clause's *node data* small
/// bits are the discriminator: `0` for `extends`, `1` for `implements`. Nothing
/// in the node kind distinguishes them, so reading the wrong field makes an
/// interface list look like a base class — which on the JVM is the difference
/// between `super_class` and the `interfaces` table.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum HeritageKind {
    Extends,
    Implements,
}

/// When an import's binding is acquired.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ImportPhase {
    Value,
    Type,
    Defer,
    Source,
}

impl ImportPhase {
    #[must_use]
    pub const fn from_data(data: NodeData) -> Option<Self> {
        let small = match data {
            NodeData::Children { small, .. } | NodeData::Flags { small } => small,
            NodeData::ListLength(_) => return None,
        };
        match small {
            0 => Some(Self::Value),
            1 => Some(Self::Type),
            2 => Some(Self::Defer),
            3 => Some(Self::Source),
            _ => None,
        }
    }
}

impl HeritageKind {
    /// Classify a `HeritageClause` from its node data.
    #[must_use]
    pub const fn from_data(data: NodeData) -> Self {
        match data {
            NodeData::Children { small: 0, .. } => Self::Extends,
            _ => Self::Implements,
        }
    }
}

/// How a variable was declared.
///
/// From the variable-kind facts on `VariableDeclarationList`, not its node data bits
/// the encoder documentation points at. `const` is what lets a backend treat a
/// binding as immutable without proving it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum VariableKind {
    Var,
    Let,
    Const,
    /// `using x = …` — a block-scoped binding disposed at scope exit.
    Using,
    /// `await using x = …`, whose disposal is awaited.
    AwaitUsing,
}

impl VariableKind {
    /// This declaration kind in nts's semantic node flags.
    #[must_use]
    pub const fn node_flags(self) -> u32 {
        match self {
            Self::Var => 0,
            Self::Let => 1,
            Self::Const => 2,
            Self::Using => 4,
            Self::AwaitUsing => 6,
        }
    }

    /// Classify a `VariableDeclarationList` by its node flags.
    ///
    /// **`Using` is tested first, and the order is the whole of it.** The
    /// frontend's flags are `Let = 1 << 0`, `Const = 1 << 1`, `Using = 1 << 2`,
    /// and `await using` is spelled `Const | Using` — its own source says the
    /// two "would otherwise be mutually exclusive". So a plain `using` has
    /// neither `Let` nor `Const` set and read as **`Var`**, and an
    /// `await using` read as **`Const`**.
    ///
    /// Neither answer was wrong in a way anything noticed, because nothing in
    /// this compiler had heard of `using` at all: the declaration lowered as an
    /// ordinary binding and `[Symbol.dispose]` was **never called**. A program
    /// using it compiled, ran, and silently did nothing at scope exit —
    /// `docs/records/notebooks/typescript-ledger.md` even listed `using` among shapes
    /// "probed and passing", which it is only if the probe stops at whether it
    /// compiles.
    #[must_use]
    pub const fn from_flags(flags: u32) -> Self {
        if flags & 4 != 0 {
            if flags & 2 != 0 {
                Self::AwaitUsing
            } else {
                Self::Using
            }
        } else if flags & 2 != 0 {
            Self::Const
        } else if flags & 1 != 0 {
            Self::Let
        } else {
            Self::Var
        }
    }

    /// Whether this declaration disposes its binding when the scope ends.
    #[must_use]
    pub const fn disposes(self) -> bool {
        matches!(self, Self::Using | Self::AwaitUsing)
    }
}

/// A value the checker folded at compile time.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum ConstantValue {
    Number(f64),
    String(crate::JsText),
}

// Constants are compared for identity rather than numeric equality, and the
// checker does not fold a NaN.
impl Eq for ConstantValue {}

/// What a call site reaches.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct CallTarget {
    /// The signature the checker selected, after overload resolution.
    pub signature: SignatureId,
    /// The callee's declaration, when it is in the decoded program.
    ///
    /// `None` for a call into a file outside the decoded set — an imported or
    /// ambient function. The signature is still known, so the call can be typed
    /// exactly; only the direct symbol reference is unavailable.
    pub callee: Option<NodeId>,
    /// Selected overload, including declarations outside the captured AST.
    pub declaration: Option<crate::DeclarationSite>,
}

/// A source function supplying a call through the builtin surface.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct SourceBuiltinCall {
    pub function: NodeId,
    /// The function takes the receiver's representation before written arguments.
    pub instance: bool,
}

/// A source module supplying a library namespace, as `Temporal`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SourceBuiltinModule {
    pub module: ModuleId,
    /// The namespace members the provider claims, sorted. A program can hold a
    /// value of another member's type, which one of these returned; it cannot
    /// name that member as a value.
    pub members: Vec<String>,
}

/// Entries and layout from the same checked source provider revision.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct NodeTimerProvider {
    pub timeout: TypeId,
    pub schedule: NodeId,
    pub cancel: NodeId,
}

/// The declaration files that supply the Node timer globals across versions
/// of `@types/node`. The package identity is part of the match.
#[must_use]
pub fn is_node_timer_declaration(path: &str) -> bool {
    path.rsplit('/').next() == Some("timers.d.ts") && Library::of_path(path) == Some(Library::Node)
}

/// One module in the source graph.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModuleRecord {
    pub file: nts_diagnostics::SourceId,
    /// Resolved module specifiers this module imports.
    pub imports: Vec<ModuleId>,
    /// Symbols this module exports, by exported name.
    pub exports: Vec<(String, SymbolId)>,
    /// Root node of the module's AST.
    pub root: NodeId,
}

/// A resolved symbol.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SymbolRecord {
    pub name: PropertyKey,
    /// A checker-identified intrinsic binding. Spelling alone never supplies it.
    pub builtin: Option<BuiltinBinding>,
    pub flags: SymbolFlags,
    /// Where the symbol is declared. A merged declaration has more than one.
    ///
    /// Nodes rather than spans: a span answers "where in the text", and every
    /// consumer that wants the declaration then has to search for it. A node is
    /// strictly more — its span is on its origin — and it is what reachability
    /// walks along to get from a reference to a definition.
    ///
    /// Empty for a symbol declared outside the decoded file set, which is honest:
    /// there is no node to point at.
    pub declarations: Vec<NodeId>,
    /// Every declaration, including ambient/merged declarations outside the
    /// captured syntax set. Native checker handles never enter this table.
    pub declaration_sites: Vec<crate::DeclarationSite>,
    /// The symbol's type, if the checker resolved one.
    pub ty: Option<TypeId>,
    /// The symbol this one aliases, for an `import` or `export` specifier.
    ///
    /// TypeScript gives an imported name a symbol of its own, declared at the
    /// import site: `import { count } from "./a"` binds a *local* `count`
    /// whose whole content is a pointer to `a.ts`'s. A consumer that looks the
    /// local one up in module scope finds nothing — which is why every read of
    /// an imported value was refused as "a name from an enclosing scope".
    ///
    /// Followed to the end of the chain, so a re-export costs a reader one hop
    /// rather than as many as the program happens to have.
    pub aliased: Option<SymbolId>,
    /// The checker's declaring symbol, not a receiver's structural type or a
    /// name-based guess. A library member can reach its canonical global owner
    /// through this chain even when source names only a primitive instance.
    pub owner: Option<SymbolId>,
    /// A global constructor value whose checked type is this declared owner
    /// type, authenticated through the owner's prototype's global identity.
    /// This is not inferred by removing a suffix from an interface name.
    pub constructor_value: Option<SymbolId>,
    /// The library that declares a symbol the program does not: its feature's
    /// family (`es:JSON`, `web:fetch`, `node:fs`), which is what a builtin's
    /// provider is chosen by. `None` where any declaration is in the decoded
    /// file set -- the program's own, however a library also declares it --
    /// and so set only where `declarations` is empty. Decided from the first
    /// declaration's file by [`Library::of_path`], the one classifier every
    /// frontend calls.
    pub library: Option<Library>,
    /// Checker-owned value declarations, independently of merged type declarations.
    /// Required for a global value, and present for a separate ambient binding
    /// whose runtime supplier is a checked global.
    pub value_provenance: Option<ValueProvenance>,
}

/// Value-namespace provenance. A type augmentation does not create a value.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ValueProvenance {
    pub declarations: Vec<ValueDeclaration>,
    /// A separate ambient binding emits no local value. The checker compares
    /// its type with the actual global's type before it can use that supplier.
    pub ambient_global: Option<AmbientGlobal>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ValueDeclaration {
    pub site: crate::DeclarationSite,
    pub library: Option<Library>,
    pub is_value: bool,
    pub emits: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct AmbientGlobal {
    pub symbol: SymbolId,
    pub identical_type: bool,
}

impl SymbolRecord {
    /// Check the declaration coverage before a reader consumes value identity.
    pub fn checked_value_provenance(&self) -> Result<Option<&ValueProvenance>, SnapshotError> {
        let invalid = |why| {
            SnapshotError::Project(format!(
                "invalid value provenance for `{}`: {why}",
                self.name
            ))
        };
        let Some(provenance) = &self.value_provenance else {
            return if self.flags.contains(SymbolFlags::GLOBAL_VALUE) {
                Err(invalid("missing checker value provenance"))
            } else {
                Ok(None)
            };
        };
        if provenance.declarations.len() != self.declaration_sites.len()
            || !provenance
                .declarations
                .iter()
                .zip(&self.declaration_sites)
                .all(|(value, site)| value.site == *site)
            || provenance
                .declarations
                .iter()
                .any(|value| match value.site.kind {
                    crate::syntax::INTERFACE_DECLARATION
                    | crate::syntax::TYPE_ALIAS_DECLARATION
                    | crate::syntax::TYPE_PARAMETER
                    | crate::syntax::TYPE_LITERAL => value.is_value || value.emits,
                    crate::syntax::VARIABLE_DECLARATION
                    | crate::syntax::PARAMETER
                    | crate::syntax::BINDING_ELEMENT
                    | crate::syntax::FUNCTION_DECLARATION
                    | crate::syntax::CLASS_DECLARATION => !value.is_value,
                    _ => value.emits && !value.is_value,
                })
        {
            return Err(invalid("value facts contradict the symbol's declarations"));
        }
        if provenance.ambient_global.is_some()
            && (self.owner.is_some()
                || self.flags.contains(SymbolFlags::FUNCTION)
                || self.flags.contains(SymbolFlags::GLOBAL_VALUE)
                || provenance.declarations.iter().any(|value| value.emits)
                || !provenance.declarations.iter().any(|value| value.is_value))
        {
            return Err(invalid(
                "an ambient global link has an owned, emitting or non-ambient binding",
            ));
        }
        Ok(Some(provenance))
    }

    /// The checked global value's library, independently of its type's owners.
    #[must_use]
    pub fn value_library(&self) -> Option<&Library> {
        let provenance = self.value_provenance.as_ref()?;
        if !self.flags.contains(SymbolFlags::GLOBAL_VALUE)
            || provenance
                .declarations
                .iter()
                .any(|declaration| declaration.emits && declaration.library.is_none())
        {
            return None;
        }
        provenance
            .declarations
            .iter()
            .filter(|declaration| declaration.is_value)
            .find_map(|declaration| declaration.library.as_ref())
    }
}

/// Bindings whose meaning the compiler implements directly. A local or a
/// property with the same written name is a different symbol.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum BuiltinBinding {
    Undefined,
    NaN,
    Infinity,
    GlobalThis,
    Arguments,
}

/// Which library a declaration file belongs to.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Library {
    /// TypeScript's ECMAScript libraries: `lib.es*.d.ts`, `lib.decorators*`,
    /// `lib.scripthost`.
    Es,
    /// TypeScript's web libraries: `lib.dom*.d.ts` and `lib.webworker*.d.ts`.
    Dom,
    /// `@types/node`.
    Node,
    /// Any other package's declarations, by its name (`@scope/name` whole).
    Package(String),
}

impl Library {
    /// The library a declaration file belongs to, from its path as the
    /// checker names it: a file TypeScript bundles (`lib.*.d.ts`), or one under
    /// a `node_modules` directory, by the package it is in. `None` for any
    /// other file, which is the program's.
    #[must_use]
    pub fn of_path(path: &str) -> Option<Self> {
        if let Some((_, inside)) = path.rsplit_once("/node_modules/") {
            let mut segments = inside.split('/');
            let first = segments.next()?;
            let package = if first.starts_with('@') {
                format!("{first}/{}", segments.next()?)
            } else {
                first.to_owned()
            };
            return Some(if package == "@types/node" {
                Self::Node
            } else {
                Self::Package(package)
            });
        }
        let file = path.rsplit('/').next().unwrap_or(path);
        let name = file.strip_prefix("lib.")?.strip_suffix(".d.ts")?;
        if name.starts_with("dom") || name.starts_with("webworker") {
            Some(Self::Dom)
        } else if name.starts_with("es")
            || name.starts_with("decorators")
            || name.starts_with("scripthost")
        {
            Some(Self::Es)
        } else {
            None
        }
    }
}

#[cfg(test)]
mod library_tests {
    use super::Library;

    #[test]
    fn a_declaration_file_names_its_library() {
        assert_eq!(
            Library::of_path("bundled:///libs/lib.es5.d.ts"),
            Some(Library::Es)
        );
        assert_eq!(
            Library::of_path("bundled:///libs/lib.es2015.promise.d.ts"),
            Some(Library::Es)
        );
        assert_eq!(
            Library::of_path("bundled:///libs/lib.dom.d.ts"),
            Some(Library::Dom)
        );
        assert_eq!(
            Library::of_path("bundled:///libs/lib.webworker.importscripts.d.ts"),
            Some(Library::Dom)
        );
        assert_eq!(
            Library::of_path("/p/node_modules/@types/node/globals.d.ts"),
            Some(Library::Node)
        );
        assert_eq!(
            Library::of_path("/p/node_modules/.pnpm/x/node_modules/@nts/gi-gtk/index.d.ts"),
            Some(Library::Package("@nts/gi-gtk".to_owned()))
        );
        assert_eq!(
            Library::of_path("/p/node_modules/left-pad/index.d.ts"),
            Some(Library::Package("left-pad".to_owned()))
        );
        assert_eq!(Library::of_path("/p/src/main.ts"), None);
        assert_eq!(Library::of_path("/p/src/lib.helpers.ts"), None);
    }
}

/// What kind of entity a symbol names.
///
/// A bitflag rather than an enum because TypeScript genuinely merges kinds —
/// a class is a value and a type, a namespace can merge with a function.
/// Global binding meanings are independent checker-proved scope facts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct SymbolFlags(pub u32);

impl SymbolFlags {
    pub const VARIABLE: Self = Self(1 << 0);
    pub const FUNCTION: Self = Self(1 << 1);
    pub const CLASS: Self = Self(1 << 2);
    pub const INTERFACE: Self = Self(1 << 3);
    pub const TYPE_ALIAS: Self = Self(1 << 4);
    pub const ENUM: Self = Self(1 << 5);
    pub const MODULE: Self = Self(1 << 6);
    pub const PROPERTY: Self = Self(1 << 7);
    pub const METHOD: Self = Self(1 << 8);
    /// Exact merged-symbol identity in the checked global value table. This
    /// does not imply a compiler/provider owns the binding or its suppliers.
    pub const GLOBAL_VALUE: Self = Self(1 << 9);
    /// The independent global type meaning. Local import aliases do not gain
    /// either meaning by sharing a name; their denoted target retains its facts.
    pub const GLOBAL_TYPE: Self = Self(1 << 10);

    #[must_use]
    pub const fn contains(self, other: Self) -> bool {
        (self.0 & other.0) == other.0
    }

    #[must_use]
    pub const fn union(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }
}

/// A type as the checker computed it.
///
/// This is a *projection* of TypeScript's type model, not a copy of it. Only
/// what the compiler needs to choose a representation and lower an operation
/// is recorded; variance annotations and inference state are not.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TypeRecord {
    pub kind: TypeKind,
    /// Set when the type came from a named declaration.
    pub symbol: Option<SymbolId>,
}

/// One position in the checker's tuple shape. These are mutually exclusive
/// kinds, not the checker's bit flags or a promise about a runtime array.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum TupleElementKind {
    Required,
    Optional,
    /// The element type of an array spread, as in `...number[]`.
    Rest,
    /// An unexpanded tuple/type-parameter spread, as in `...T`.
    Variadic,
}

/// Ordered tuple positions and their shape from the same checker reference.
/// Consumers must consult the kinds before expanding arguments or folding a
/// length; the number of positions is not a runtime arity.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TupleType {
    pub elements: Vec<TypeId>,
    pub element_flags: Vec<TupleElementKind>,
    /// Required/optional prefix before the first Rest/Variadic position.
    /// Required suffixes after a spread are allowed and do not extend it.
    /// This is neither minimum length nor runtime arity.
    pub fixed_length: u32,
    /// The checker's readonly view, not proof that no writable alias exists.
    pub readonly: bool,
}

/// The closed set of type shapes the compiler understands.
///
/// Reachable behavior either lowers statically or produces a precise
/// diagnostic. [`TypeKind::Unsupported`] is how the second case is represented —
/// it carries the checker's own rendering so the diagnostic can quote it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum TypeKind {
    Any,
    /// The checker's *evolving* type: `var x;`, `const xs = []`, `let n = null`.
    ///
    /// **`any` meaning "not yet", where [`TypeKind::Any`] means "no trust".** The
    /// checker keeps them as two intrinsics -- `c.anyType` and `c.autoType`, the
    /// second created with `ObjectFlagsNonInferrableType` -- and fills an evolving
    /// declaration in from its assignments as it walks, so **every later mention
    /// of the name carries what it settled on**. Written `any` never settles.
    ///
    /// They are two facts and a consumer that gives them one representation is
    /// wrong about one of them: erasing an evolving declaration threw away a
    /// `string[]` the assignments had already proven and cost 243 recorded test262
    /// passes. `docs/records/notebooks/any-unknown.md` asks for the distinction in as many words --
    /// provenance is "retained" -- and this is where it is kept.
    ///
    /// A `TypeKind` of its own rather than a flag on `Any`, because every reader
    /// has to decide: the lowering must not represent one (something better is
    /// knowable), and `erasure.rs` must not count one as a site needing a
    /// representation. A flag is a thing a `match` can miss.
    Evolving,
    Unknown,
    Never,
    Void,
    Undefined,
    Null,
    Boolean,
    Number,
    BigInt,
    String,
    Symbol,
    /// A symbol with one statically known identity, usable as a member name.
    UniqueSymbol,
    /// TypeScript's `object`: a nonprimitive value with no known structure.
    NonPrimitive,
    /// A literal type: `42`, `"ok"`, `true`.
    Literal(LiteralValue),
    /// A named object type, class instance, or interface.
    Object {
        properties: Vec<PropertyRecord>,
    },
    Array(TypeId),
    Tuple(TupleType),
    Union(Vec<TypeId>),
    Intersection(Vec<TypeId>),
    Function(SignatureId),
    /// An unresolved type parameter, before specialization.
    TypeParameter {
        name: String,
        constraint: Option<TypeId>,
        /// The checker's polymorphic receiver parameter, independently of its
        /// printed name or constraint. Ordinary `T extends C` is false.
        is_this: bool,
    },
    /// `T extends U ? X : Y`.
    Conditional {
        check: TypeId,
        extends: TypeId,
        true_type: Option<TypeId>,
        false_type: Option<TypeId>,
    },
    /// `T[K]`.
    IndexedAccess {
        object: TypeId,
        index: TypeId,
    },
    /// `keyof T`, for a type parameter `T`: the keys of the type it stands for.
    /// Of a type whose members are known the checker says the names themselves.
    KeyOf(TypeId),
    /// A template literal type: the literal segments interleaved with the
    /// placeholder types.
    TemplateLiteral {
        texts: Vec<String>,
        types: Vec<TypeId>,
    },
    /// An opaque nominal, provided or generic type. Its identity and type
    /// arguments remain available without traversing its member graph. This is
    /// distinct from an empty object, and carries no native checker flag bits.
    Structured,

    /// The checker produced something this schema does not model.
    ///
    /// Reaching one of these in a lowering is a diagnostic, never a silent
    /// fallback to a dynamic representation.
    Unsupported {
        rendered: String,
    },
}

/// An index signature: `[key: K]: V`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct IndexSignature {
    pub key: TypeId,
    pub value: TypeId,
    pub readonly: bool,
}

/// What a type predicate narrows, and how.
///
/// `function isFish(p: Pet): p is Fish` tells the compiler that inside the true
/// branch of a call to it, `p` has type `Fish`. That is what turns a virtual
/// dispatch into a direct call: the concrete type is known statically, so the
/// method can be resolved rather than looked up.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TypePredicate {
    /// The type the parameter is narrowed to. Absent for a bare `asserts x`.
    pub narrowed_to: Option<TypeId>,
    /// An `asserts` predicate: it narrows for the rest of the enclosing scope
    /// rather than only inside a branch, and returns `void`.
    pub asserts: bool,
}

/// Whether a member is a field or an accessor pair.
///
/// An accessor looks like a property at the source level and is a *call* at the
/// machine level. Emitting a field load for `obj.value` when `value` is a getter
/// reads whatever happens to sit at that offset.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Accessor {
    Get,
    Set,
    /// Both a getter and a setter are declared.
    GetSet,
}

/// One member of an object type.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PropertyRecord {
    pub name: PropertyKey,
    pub ty: TypeId,
    /// Never written after construction.
    ///
    /// Semantic, not syntactic. A property made readonly by `Readonly<T>` or a
    /// mapped type carries no `readonly` keyword on any declaration, so the
    /// modifier alone misses it. Directly load-bearing: `ACC_FINAL` on the JVM,
    /// `const` in C, hoistable loads, and no write barrier on a reference field
    /// that is never stored to.
    pub readonly: bool,
    /// Declared `x?: T`.
    ///
    /// Changes layout: an optional property needs a presence bit or an undefined
    /// slot, so it cannot share a representation with a required one.
    pub optional: bool,
    /// What the member is, which is what decides whether it has storage.
    /// The node that declares this member, where one does.
    ///
    /// **The subject of "where was this declared" is the member**, which is what
    /// this record is, so it goes here rather than in a `(TypeId, name) -> NodeId`
    /// map beside it. That map would be a second structure keyed by what this one
    /// is already keyed by, and it agrees until somebody adds a member through one
    /// path and not the other.
    ///
    /// The distinction is not a rule: `declared_by` went on `Field` because the
    /// subject of "which class declares this" is the field, and `ClassIdentity`
    /// went *beside* the layout because a layout is a merge of several classes and
    /// the subject there is the class. Ask what the fact is about.
    ///
    /// `None` for a member with no declaration to point at -- a computed one from
    /// `Readonly<T>` or a mapped type, and anything the checker synthesised.
    ///
    /// What it is for: a generator *method* reserves a frame keyed by its
    /// declaration node, and a call had a receiver type and a member name and no
    /// way to reach one. See `blockers/a-generator-method`.
    pub declaration: Option<NodeId>,
    pub kind: MemberKind,
    /// Declared on this type rather than inherited.
    ///
    /// The checker returns a flattened member list, so without this a backend
    /// cannot tell `Circle.radius` from `Circle.id` — and emitting an inherited
    /// field as an own one duplicates the superclass's storage.
    pub own: bool,
}

/// A member's semantic key. A string, a private name and a unique symbol are
/// different keys even when their descriptions have the same spelling.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum PropertyKey {
    Name(String),
    Private(String),
    /// Always a `UniqueSymbol` type in this snapshot; its description is display
    /// information, never identity.
    Symbol(TypeId),
}

impl PropertyKey {
    #[must_use]
    pub fn public_name(&self) -> Option<&str> {
        match self {
            Self::Name(name) => Some(name),
            Self::Private(_) | Self::Symbol(_) => None,
        }
    }

    #[must_use]
    pub fn is_name(&self, name: &str) -> bool {
        self.public_name() == Some(name)
    }

    /// The emitted member namespace is disjoint for all three kinds. Prefixes
    /// are applied to string keys too: a user can write any prefix as a string.
    #[must_use]
    pub fn storage_name(&self) -> String {
        match self {
            Self::Name(name) => format!("n:{name}"),
            Self::Private(name) => format!("p:{name}"),
            Self::Symbol(id) => format!("s:{}", id.0),
        }
    }
}

impl From<String> for PropertyKey {
    fn from(name: String) -> Self {
        Self::Name(name)
    }
}

impl From<&str> for PropertyKey {
    fn from(name: &str) -> Self {
        Self::Name(name.to_owned())
    }
}

impl std::fmt::Display for PropertyKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Name(name) | Self::Private(name) => f.write_str(name),
            Self::Symbol(id) => write!(f, "[symbol #{}]", id.0),
        }
    }
}

/// What a member of a type is.
///
/// One question with one answer, rather than a flag per kind. The three are
/// mutually exclusive and only one of them has storage, which is the thing every
/// reader actually wants to know.
///
/// Telling a method from a field needs this, and the *type* cannot do it:
/// `f(x: number): number` and `f: (x: number) => number` declare members of the
/// same type and are not the same thing. The first is dispatched and has no
/// storage; the second is a field holding a closure. Reading only the type sees
/// a function either way, which is why every function-typed property was once
/// dropped from the layout, methods and fields together -- and reading one
/// answered "`twice`, which `Ops` does not declare", a message about the type
/// for a field the compiler had removed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum MemberKind {
    /// Storage. The only one of the three that is laid out.
    Field,
    /// A call that looks like a load.
    Accessor(Accessor),
    /// A call the dispatch table holds.
    Method,
}

impl MemberKind {
    /// Whether this member is laid out in the object.
    #[must_use]
    pub fn is_stored(self) -> bool {
        matches!(self, Self::Field)
    }
}

/// The value of a literal type.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum LiteralValue {
    Boolean(bool),
    Number(f64),
    String(crate::JsText),
    BigInt(String),
}

// `f64` is not `Eq`, but literal types are compared for identity rather than
// numeric equality, and the checker never produces a NaN literal type.
impl Eq for LiteralValue {}

/// A call signature.
///
/// # There is deliberately no `is_async`
///
/// There was one until 2026-09-15, and it was the constant `false`: the checker
/// reports `async` on a *declaration*, never on a signature, so the single
/// construction site had nothing to put there. Three readers treated it as real
/// -- `signature_name`'s `A` marker, which therefore never appeared; a
/// `foreign function ... generic, async, or constructor` refusal whose async
/// disjunct could not fire; and a component of `signature_key` that was a
/// constant.
///
/// Populating it would have been a *bug*, not a fix. `async function f():
/// Promise<T>` and `function f(): Promise<T>` are **one type** to the checker,
/// interchangeable in a `() => Promise<T>` slot, so marking one of them would
/// split a single type across two layouts -- and for a function type the layout
/// *name* is its identity, the hazard recorded on `name_is_identity`.
///
/// Lowering reads `async` off the declaration's modifiers, which is where the
/// checker states it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SignatureRecord {
    pub parameters: Vec<ParameterRecord>,
    pub return_type: TypeId,
    pub type_parameters: Vec<TypeId>,
    /// A `new` signature rather than a call signature.
    pub is_construct: bool,
    /// What a call to this narrows, for a type-guard function.
    pub type_predicate: Option<TypePredicate>,
    /// A declared `this: T` parameter's type, which is not among
    /// `parameters`: what a method bound to a C function takes as its
    /// instance.
    #[serde(default)]
    pub this_type: Option<TypeId>,
}

/// One parameter of a signature.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ParameterRecord {
    pub name: String,
    pub ty: TypeId,
    pub optional: bool,
    pub rest: bool,
}

/// What kind of node this is.
///
/// Lists are explicit groups rather than syntax kinds, so a group cannot be
/// accidentally compared with a token or expression tag.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum NodeKind {
    /// An nts-owned syntax tag from [`syntax`]. Native kinds are normalized
    /// before capture, preserving stable consumer slots across checker pins.
    Syntax(u16),
    /// A `NodeList`: the encoded parent of a syntactic group.
    List,
}

/// Semantic child roles and per-kind flags. Text lives on the node; source
/// representation indexes and byte offsets are not part of this schema.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum NodeData {
    /// Which of the node kind's child properties are present, as a bitmask in
    /// visitor order.
    Children { present: u8, small: u8 },
    /// Per-kind flags for a node whose value is in [`NodeRecord::text`].
    Flags { small: u8 },
    /// Number of entries, for a [`NodeKind::List`].
    ListLength(u32),
}

/// The value provenance of a bare reference to an erased namespace declaration.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AmbientValue {
    pub declaration: SymbolId,
    pub access: AmbientAccess,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum AmbientAccess {
    /// The checked runtime identity also carried in the node's symbol slot.
    Read(SymbolId),
    Incompatible {
        supplier: SymbolId,
        expected: String,
        actual: String,
    },
    Unbound,
    Write,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum AmbientMemberKind {
    Static,
    Namespace,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct AmbientMember {
    pub kind: AmbientMemberKind,
    /// The member selected by the supplier's checked type. For source
    /// statics, lowering must still establish the runtime class identity
    /// before using this declaration.
    pub target: Option<SymbolId>,
}

/// One node of the flattened AST.
///
/// Arena identities, source origins and semantic syntax roles are owned by nts,
/// independently of the frontend's AST storage and traversal implementation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NodeRecord {
    pub kind: NodeKind,
    pub origin: Origin,
    pub parent: Option<NodeId>,
    pub children: Vec<NodeId>,
    /// Resolved symbol, where the node names one. For a compatible ambient read
    /// this is its runtime supplier. The original declaration is in
    /// [`SemanticSnapshot::ambient_values`].
    pub symbol: Option<SymbolId>,
    /// Nts-owned variable-kind, ambient and optional-chain facts. The frontend
    /// projects named adapter attributes into these stable bits.
    pub flags: u32,
    /// Modifier keywords written on this declaration.
    pub modifiers: DeclarationModifiers,
    /// Sparse declaration attributes. A box keeps annotation strings/lists out
    /// of every ordinary AST node; only tagged declarations allocate them.
    pub native: Option<Box<NativeAttributes>>,
    pub data: NodeData,
    /// Resolved text, for nodes whose data is a string index.
    pub text: Option<crate::JsText>,
}

/// A declaration's JVM invocation contract, supplied by `nts bind` or an author.
/// Descriptor grammar is interpreted by the JVM binding layer, not the frontend.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JvmAttributes {
    /// `@ntsJvm <kind> <owner.member:descriptor>`, without re-deriving the ABI
    /// from TypeScript's lossy numeric and generic types.
    pub binding: String,
    /// None means unanalysed: assume retention. Some([]) is the explicit
    /// `@ntsJvmKeeps none` proof; Some(indices) names retained parameters.
    pub keeps: Option<Vec<u32>>,
}

/// Explicit native contracts from leading declaration documentation.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct NativeAttributes {
    /// A JVM member contract attached to this declaration.
    #[serde(default)]
    pub jvm: Option<JvmAttributes>,
    /// Unknown and duplicate ABI tags survive for lowering to diagnose.
    pub abi: Option<String>,
    /// None is unclassified; Some(empty) is a malformed explicit annotation.
    /// Named pointer parameters may not be retained or returned by the callee.
    pub no_escape: Option<Vec<String>>,
    /// The headers a native binding **module** describes, e.g. `sys/utsname.h`.
    ///
    /// A module tag, unlike the two above: a header declares the whole binding,
    /// not one function in it. Angle brackets and quotes are stripped here so
    /// the emitter decides how to spell the include.
    pub headers: Option<Vec<String>>,
    /// Feature-test macros the headers are read under, e.g. `_GNU_SOURCE`.
    ///
    /// Also a module tag, and not cosmetic: glibc's `struct utsname` names its
    /// sixth member `domainname` under `__USE_GNU` and `__domainname` without
    /// it, so the same header yields two different structs and only one of them
    /// is the one a binding was written against.
    pub defines: Option<Vec<String>>,
    /// `@ntsFree g_free`: the function that releases the string a native
    /// function returns, once it has been copied. Absent, the string is
    /// borrowed and C keeps it.
    pub free: Option<String>,
    /// `@ntsSymbol g_signal_connect_data`: the C symbol a declaration binds,
    /// when its TypeScript name is another. Several typed views of one C
    /// function -- one per signal of a `GObject` -- each need a name of their own.
    pub symbol: Option<String>,
    /// `@ntsThrows error nts_gerror_take_message`: the parameter C reports a
    /// failure through (`GError **error`), which a caller may leave out to have
    /// the failure thrown, and the function that turns a reported error into
    /// its message.
    #[serde(default)]
    pub throws: Option<String>,
    /// `@ntsCall g_file_query_info_async_promise`: a method a binding declares
    /// on a handle whose body is a function of the program's -- the Promise
    /// form of an `_async` method -- called with the receiver first.
    #[serde(default)]
    pub call: Option<String>,
    /// `@ntsDefault flags=7 cancellable=null`: what the compiler passes for an
    /// optional parameter the caller leaves out. The raw text, like `abi`:
    /// `hir::native::parse_defaults` is its one reader, so a malformed tag is
    /// refused there with a reason naming it.
    #[serde(default)]
    pub defaults: Option<String>,
    /// `@ntsGet get_label` / `@ntsSet set_label`, on a property a binding
    /// declares beside the methods it names: `label.label` reads through the
    /// first and `label.label = t` writes through the second, each the method
    /// call it names, with the receiver as its instance.
    #[serde(default)]
    pub get: Option<String>,
    #[serde(default)]
    pub set: Option<String>,
    /// `@ntsConstruct gtk_button_new`, on the construct signature of a value a
    /// binding declares beside a handle's type: `new GtkButton({ label })` is
    /// that function, called with nothing, and then the setter of each
    /// property the literal writes, in order.
    #[serde(default)]
    pub construct: Option<String>,
    /// `@ntsSelector initWithUTF8String:`: the declaration is an Objective-C
    /// message, not a C symbol. On a method, the receiver is `this`. On a
    /// function it is the class `@ntsClass` names.
    #[serde(default)]
    pub selector: Option<String>,
    /// `@ntsClass NSString`: the class a function's message is sent to, which
    /// makes the function a class method.
    #[serde(default)]
    pub class: Option<String>,
    /// `@ntsProtocol NSXMLParserDelegate`, on an interface an `objc:` module
    /// declares: the Objective-C protocol it is, by the runtime's name, where
    /// TypeScript may say `XMLParserDelegate` as Swift does.
    #[serde(default)]
    pub protocol: Option<String>,
    /// `@ntsFramework Foundation AppKit`: the frameworks a binding **module**
    /// needs at link time. A module tag, like `@ntsHeader`. There is no header
    /// here, because an Objective-C header cannot be included from C.
    #[serde(default)]
    pub frameworks: Option<Vec<String>>,
    /// `@ntsLibrary gdi32`: the C libraries a declaration needs at link time,
    /// one `-l` each. On a function, or on the module for all of them -- the
    /// nearest enclosing one that names any, as `@ntsFramework` is read. A
    /// program links only the libraries of the functions it calls.
    #[serde(default)]
    pub libraries: Option<Vec<String>>,
    /// `@ntsPackage gtk4 harfbuzz-gobject`: the pkg-config packages a binding
    /// **module**'s headers and symbols come from. A module tag, read where
    /// `@ntsHeader` is: a program compiles and links against the packages of
    /// every module it holds a declaration from -- a function it calls, a
    /// struct it lays out -- and of no other. A module with no `@ntsHeader`
    /// is reached by nothing, so its packages are not either.
    #[serde(default)]
    pub packages: Option<Vec<String>>,
    /// `@ntsVtable 6 Parse`: the declaration is a COM method, called through
    /// slot 6 of the receiver's function table rather than a symbol, and the
    /// name the metadata gives that slot -- the second half of the claim, so
    /// that a slot number and a method cannot disagree without it showing.
    #[serde(default)]
    pub vtable: Option<String>,
    /// `@ntsHresult`: the C function returns an HRESULT, and the declared
    /// result is written through one more parameter; a failure is thrown.
    #[serde(default)]
    pub hresult: Option<String>,
    /// `@ntsFactory Windows.Data.Json.JsonValue 5F6B544A-...`: a static of a
    /// runtime class, whose receiver is the class's activation factory as that
    /// interface.
    #[serde(default)]
    pub factory: Option<String>,
    /// `@ntsQuery 913337E9-...`: a method taking only `this` that is the
    /// object as another of its COM interfaces, by `QueryInterface`.
    #[serde(default)]
    pub query: Option<String>,
    /// `@ntsActivate Windows.Foundation.Collections.PropertySet <IID>`: a
    /// runtime class's default constructor, answering its default interface.
    #[serde(default)]
    pub activate: Option<String>,
    /// `@ntsVia <IID>`, on a member a Windows Runtime class declares from
    /// one of its other interfaces (`button.content`, `IContentControl`'s):
    /// the receiver is asked for that interface, and the member called on it.
    #[serde(default)]
    pub via: Option<String>,
    /// `@ntsListener add` or `@ntsListener remove`, on the
    /// `addEventListener`/`removeEventListener` a Windows Runtime class
    /// declares over its events: the call registers or removes the listener
    /// with the event its `Event<…>` type names (`winrt:types`), keeping the
    /// token the source answers for the removal.
    #[serde(default)]
    pub listener: Option<String>,
    /// `@ntsIterate get_Size GetAt`, on the `[Symbol.iterator]` a Windows
    /// Runtime vector declares (`IVector<T>`, `IVectorView<T>`): `for...of`
    /// walks it by count, `GetAt(i)` while `i < get_Size()`, each a method of
    /// the same instantiation -- no iterator object, and no query.
    #[serde(default)]
    pub iterate: Option<String>,
    /// `@ntsVfunc GtkButtonClass clicked`: a `GObject` virtual function -- the
    /// member `clicked` of the class struct `GtkButtonClass` -- declared as
    /// `vfunc_clicked(this: GtkButton)`, which a subclass the program writes
    /// overrides. It has no C symbol.
    #[serde(default)]
    pub vfunc: Option<String>,
    /// `@ntsVfuncOut minimum? natural?`, beside `@ntsVfunc`: the slot's
    /// trailing out parameters, which the declaration answers as a tuple, as
    /// GJS's override returns them (`vfunc_measure(o, s): [min, nat, …]`),
    /// rather than takes. Each by name, `?` where GTK may pass NULL for it;
    /// the slot's C signature takes each as a pointer to the tuple element's
    /// type, after the ins.
    #[serde(default)]
    pub vfunc_out: Option<String>,
    /// `@ntsIntrinsic gobject.property`: a declaration the compiler defines
    /// itself, named by its family and its name rather than by the function's
    /// own name -- `c:types`' `property()` and `signal()`, which declare a
    /// `GObject` class's properties and signals. Lowering dispatches on this
    /// value, never on what the function is called. GIR also emits
    /// `gobject.get-by-name <kind> <property>`,
    /// `gobject.set-by-name <kind> <property>` and
    /// `gobject.construct-by-name <kind> <property>` for compiler-produced
    /// property thunks. Kinds are i/u/l/L/z/d/p; the property is its actual
    /// `GObject` name. A matching C symbol spelling alone supplies no intrinsic.
    #[serde(default)]
    pub intrinsic: Option<String>,
    /// `@ntsGType gtk_button_get_type`, on the phantom `__c_gtype` member of
    /// the value a binding declares beside a `GObject` class: the function
    /// answering the class's `GType`, which a subclass the program writes
    /// registers under. On a member because the snapshot keeps a value with a
    /// construct signature as that signature, members and all dropped, and
    /// the member's declaration is still in the tree.
    #[serde(default)]
    pub gtype: Option<String>,
    /// `@ntsComposable Microsoft.UI.Xaml.Application <factory IID> <slot>
    /// [xaml]`: a composable Windows Runtime class a program may write a class
    /// over, with the factory whose `CreateInstance(outer, out inner)` at
    /// `slot` composes one.
    #[serde(default)]
    pub composable: Option<String>,
    /// `@ntsRuntimeClass <class>`: a sealed Windows Runtime class a binding
    /// declares as a TypeScript class of its constructors -- the platform's,
    /// every member a vtable call, none a function of this program, and no
    /// class the program may write a class over.
    #[serde(default)]
    pub runtime_class: Option<String>,
    /// `@ntsOverride <IID> <slot> <name>`: a method a subclass of a composable
    /// class may override, answered at `slot` of the interface `IID` names.
    #[serde(default)]
    pub overridable: Option<String>,
    /// `@ntsReference <parameter> <IID> ...`: each named parameter, typed
    /// `T | null`, crosses as an `IReference<T>` -- C#'s `T?` -- of the
    /// instantiation `IID` names, made for the call; a property's setter
    /// parameter is `value`.
    #[serde(default)]
    pub reference: Option<String>,
    /// `@ntsConstant <value>`, on an ambient `const` a binding declares --
    /// Win32's `WM_CREATE: c_uint` -- whose value the metadata gives: a read
    /// of it is that number, folded where it is read, and nothing is linked.
    #[serde(default)]
    pub constant: Option<String>,
    /// `@ntsBoundBy <module> <name>`: a declaration the program does not own --
    /// lib.dom.d.ts's `interface Element`, `declare var document` -- implemented
    /// by `name` in `module` (`"nts:dom" Element`). A use of it lowers as the
    /// same-named member of the bound declaration (runtime/chromium/docs/lib-dom.md,
    /// "bind by delegation"); the program is still typed by the original.
    #[serde(default)]
    pub bound_by: Option<String>,
    /// `@ntsIs <function> <id>`: how `instanceof` asks whether a handle is of
    /// this interface -- `nts_dom_is(handle, 5)`, Blink's own wrapper-type test.
    #[serde(default)]
    pub is: Option<String>,
}

/// Why a snapshot was rejected.
#[derive(Debug, thiserror::Error)]
pub enum SnapshotError {
    #[error("snapshot schema version {found} does not match compiler schema {expected}")]
    SchemaMismatch { expected: u32, found: u32 },

    #[error("{what} id {id} is out of range ({len} present)")]
    DanglingId {
        what: &'static str,
        id: u32,
        len: usize,
    },

    /// A generator of files for the program -- its Objective-C binding --
    /// could not make them, and says why.
    #[error("{0}")]
    Generated(String),

    /// The project declares something this compiler does not know, such as
    /// a package claiming a platform surface that is none of the known ones.
    #[error("{0}")]
    Project(String),

    #[error("failed to serialize snapshot: {0}")]
    Serialize(String),
}

impl SemanticSnapshot {
    /// The Node-owned Timeout interface, including type aliases that resolve
    /// to it. Its namespace and package are checked declaration properties.
    #[must_use]
    pub fn is_node_timeout(&self, ty: TypeId) -> bool {
        let Some(symbol) = self
            .types
            .get(ty.0 as usize)
            .and_then(|record| record.symbol)
            .and_then(|id| self.symbols.get(id.0 as usize))
        else {
            return false;
        };
        symbol.name.is_name("Timeout")
            && symbol.library == Some(Library::Node)
            && symbol
                .owner
                .and_then(|id| self.symbols.get(id.0 as usize))
                .is_some_and(|owner| {
                    owner.name.is_name("NodeJS") && owner.library == Some(Library::Node)
                })
    }
    /// The receiver bound of a checker-identified polymorphic `this`.
    /// A matching name or a constraint alone does not establish this fact.
    #[must_use]
    pub fn polymorphic_this_constraint(&self, ty: TypeId) -> Option<TypeId> {
        let TypeKind::TypeParameter {
            is_this: true,
            constraint: Some(constraint),
            ..
        } = &self.types.get(ty.0 as usize)?.kind
        else {
            return None;
        };
        self.types.get(constraint.0 as usize)?;
        Some(*constraint)
    }

    #[must_use]
    pub fn key_is_well_known(&self, key: &PropertyKey, well_known: crate::WellKnownSymbol) -> bool {
        match key {
            PropertyKey::Symbol(id) => self.well_known_symbols.get(&well_known) == Some(id),
            PropertyKey::Name(_) | PropertyKey::Private(_) => false,
        }
    }
    /// Only an identifier expression can read one of these bindings. A string
    /// literal or a property's name carries text but does not read the symbol.
    #[must_use]
    pub fn builtin_binding_at(&self, node: NodeId) -> Option<BuiltinBinding> {
        let node = self.nodes.get(node.0 as usize)?;
        (node.kind == NodeKind::Syntax(crate::syntax::IDENTIFIER))
            .then_some(node.symbol)
            .flatten()
            .and_then(|symbol| self.symbols.get(symbol.0 as usize))
            .and_then(|symbol| symbol.builtin)
    }
    /// Whether the program implements a declaration of its own under `symbol`.
    ///
    /// A library's declarations are in files this compiler does not decode, so
    /// a symbol only the library declares has none here; an augmentation of one
    /// -- `declare global { interface Set<T> { ... } }`, or anything in a `.d.ts`
    /// -- is ambient. A declaration that is neither is the program's: a module's
    /// own `class Set` is a class, not the library's `Set`.
    #[must_use]
    pub fn implements_its_own(&self, symbol: SymbolId) -> bool {
        self.symbols.get(symbol.0 as usize).is_some_and(|record| {
            record.declarations.iter().any(|at| {
                self.nodes
                    .get(at.0 as usize)
                    .is_some_and(|node| node.flags & crate::syntax::NODE_FLAGS_AMBIENT == 0)
            })
        })
    }

    /// The name of the library type `ty` is, where it is one: what a provided
    /// type -- `Map`, `Set`, `Promise`, `Date`, an error class -- is recognized
    /// by. `None` for a type the program declares itself, whatever it is called;
    /// see [`Self::implements_its_own`].
    #[must_use]
    pub fn provided_name(&self, ty: TypeId) -> Option<&str> {
        let symbol = self.types.get(ty.0 as usize)?.symbol?;
        if self.implements_its_own(symbol) {
            return None;
        }
        self.symbols.get(symbol.0 as usize)?.name.public_name()
    }

    /// A global symbol as a validation error names it: its name, which global
    /// meanings the checker gave it, the library deciding its provider, and
    /// the files declaring it. Declaration sources are validated by then.
    fn describe_global(&self, symbol: &SymbolRecord) -> String {
        let meanings = match (
            symbol.flags.contains(SymbolFlags::GLOBAL_TYPE),
            symbol.flags.contains(SymbolFlags::GLOBAL_VALUE),
        ) {
            (true, true) => "a global type and value",
            (true, false) => "a global type",
            (false, true) => "a global value",
            (false, false) => "not global",
        };
        let library = match &symbol.library {
            None => "the program's own".to_owned(),
            Some(Library::Es) => "library es".to_owned(),
            Some(Library::Dom) => "library dom".to_owned(),
            Some(Library::Node) => "library @types/node".to_owned(),
            Some(Library::Package(name)) => format!("library {name}"),
        };
        let mut files: Vec<&str> = Vec::new();
        for site in &symbol.declaration_sites {
            let path = self.declaration_sources[site.source.0 as usize]
                .path
                .as_str();
            if !files.contains(&path) {
                files.push(path);
            }
        }
        let declared = match files.len() {
            0 => "with no declaration site".to_owned(),
            1..=4 => format!("declared in {}", files.join(", ")),
            more => format!(
                "declared in {} and {} more",
                files[..4].join(", "),
                more - 4
            ),
        };
        format!("`{}` ({meanings}, {library}, {declared})", symbol.name)
    }

    /// The producer uses the same name check as validation before promoting a
    /// supplier. An identity it cannot match stays an unresolved read.
    #[must_use]
    pub fn matches_ambient_supplier(&self, declaration: SymbolId, supplier: SymbolId) -> bool {
        supplier != declaration
            && self
                .symbols
                .get(supplier.0 as usize)
                .is_some_and(|supplier| {
                    self.symbols
                        .get(declaration.0 as usize)
                        .is_some_and(|declaration| supplier.name == declaration.name)
                })
    }

    fn validate_ambient_values(&self) -> Result<(), SnapshotError> {
        for (&node, value) in &self.ambient_values {
            self.check_node(node.0)?;
            check(
                value.declaration.0,
                "ambient value declaration",
                self.symbols.len(),
            )?;
            let declaration = &self.symbols[value.declaration.0 as usize];
            let node = &self.nodes[node.0 as usize];
            let (symbol, supplier) = match &value.access {
                AmbientAccess::Read(supplier) => (*supplier, Some(*supplier)),
                AmbientAccess::Incompatible { supplier, .. } => {
                    (value.declaration, Some(*supplier))
                }
                AmbientAccess::Unbound | AmbientAccess::Write => (value.declaration, None),
            };
            if let Some(supplier) = supplier {
                check(supplier.0, "ambient value supplier", self.symbols.len())?;
                if !self.matches_ambient_supplier(value.declaration, supplier) {
                    return Err(SnapshotError::Project(format!(
                        "invalid ambient supplier for `{}`",
                        declaration.name
                    )));
                }
            }
            if node.kind != NodeKind::Syntax(crate::syntax::IDENTIFIER)
                || node.symbol != Some(symbol)
                || !declaration.declarations.iter().any(|id| {
                    self.nodes
                        .get(id.0 as usize)
                        .is_some_and(|node| node.flags & crate::syntax::NODE_FLAGS_AMBIENT != 0)
                })
            {
                return Err(SnapshotError::Project(format!(
                    "invalid ambient reference to `{}`",
                    declaration.name
                )));
            }
        }
        for (&access, member) in &self.ambient_members {
            self.check_node(access.0)?;
            let node = &self.nodes[access.0 as usize];
            if let Some(target) = member.target {
                check(target.0, "ambient member target", self.symbols.len())?;
            }
            if !matches!(
                node.kind,
                NodeKind::Syntax(
                    crate::syntax::PROPERTY_ACCESS_EXPRESSION
                        | crate::syntax::ELEMENT_ACCESS_EXPRESSION
                )
            ) || member.target.is_some_and(|symbol| {
                node.symbol != Some(symbol)
                    || (node.kind == NodeKind::Syntax(crate::syntax::PROPERTY_ACCESS_EXPRESSION)
                        && node
                            .children
                            .last()
                            .and_then(|key| self.nodes.get(key.0 as usize))
                            .and_then(|key| key.symbol)
                            != Some(symbol))
            }) {
                return Err(SnapshotError::Project(
                    "invalid ambient member access".into(),
                ));
            }
        }
        Ok(())
    }

    fn validate_symbols(&self) -> Result<(), SnapshotError> {
        for symbol in &self.symbols {
            self.check_key(&symbol.name)?;
            if let Some(provenance) = symbol.checked_value_provenance()? {
                if let Some(ambient) = provenance.ambient_global {
                    check(
                        ambient.symbol.0,
                        "ambient global symbol",
                        self.symbols.len(),
                    )?;
                    let global = &self.symbols[ambient.symbol.0 as usize];
                    if !global.flags.contains(SymbolFlags::GLOBAL_VALUE)
                        || symbol.name != global.name
                    {
                        return Err(SnapshotError::Project(format!(
                            "invalid ambient global identity for `{}`",
                            symbol.name
                        )));
                    }
                }
                for value in &provenance.declarations {
                    let source = &self.declaration_sources[value.site.source.0 as usize];
                    if value.library != Library::of_path(source.path.as_str())
                        || (value.is_value
                            && matches!(
                                value.site.kind,
                                crate::syntax::INTERFACE_DECLARATION
                                    | crate::syntax::TYPE_ALIAS_DECLARATION
                            ))
                    {
                        return Err(SnapshotError::Project(format!(
                            "value provenance contradicts the declaration of `{}`",
                            symbol.name
                        )));
                    }
                    if value.emits
                        && symbol.declarations.iter().any(|&node| {
                            self.node_site(node) == Some(value.site)
                                && self.nodes[node.0 as usize].flags
                                    & crate::syntax::NODE_FLAGS_AMBIENT
                                    != 0
                        })
                    {
                        return Err(SnapshotError::Project(format!(
                            "ambient declaration of `{}` cannot emit a value",
                            symbol.name
                        )));
                    }
                }
            }
            for related in [symbol.aliased, symbol.owner, symbol.constructor_value]
                .into_iter()
                .flatten()
            {
                check(related.0, "symbol", self.symbols.len())?;
            }
            if let Some(value) = symbol.constructor_value {
                let value = &self.symbols[value.0 as usize];
                if !symbol.flags.contains(SymbolFlags::GLOBAL_TYPE)
                    || symbol.flags.contains(SymbolFlags::GLOBAL_VALUE)
                    || !value.flags.contains(SymbolFlags::GLOBAL_VALUE)
                    || value.value_library() != symbol.library.as_ref()
                {
                    return Err(SnapshotError::Project(format!(
                        "invalid checked constructor-value identity: {} has the constructor \
                         value {}, where a global type that is not a value is expected, \
                         constructed by a global value of the same library",
                        self.describe_global(symbol),
                        self.describe_global(value),
                    )));
                }
            }
            if let Some(TypeId(ty)) = symbol.ty {
                check(ty, "type", self.types.len())?;
            }
        }

        // A declaring owner is a forest, independently of alias/type edges.
        // Validate once in linear time, including owners not reached by a root.
        let mut owners = vec![0_u8; self.symbols.len()];
        for start in 0..self.symbols.len() {
            let mut path = Vec::new();
            let mut at = Some(start);
            while let Some(index) = at {
                match owners[index] {
                    2 => break,
                    1 => {
                        return Err(SnapshotError::Project(
                            "cyclic symbol declaring owners".into(),
                        ));
                    }
                    _ => {}
                }
                owners[index] = 1;
                path.push(index);
                at = self.symbols[index].owner.map(|owner| owner.0 as usize);
            }
            for index in path {
                owners[index] = 2;
            }
        }

        Ok(())
    }

    /// Reject a snapshot the rest of the compiler cannot safely trust.
    ///
    /// Called once at the frontend boundary. Everything downstream indexes these
    /// arenas directly, so a dangling id must be caught here rather than
    /// panicking three passes later with no context.
    pub fn validate(&self) -> Result<(), SnapshotError> {
        if self.schema_version != SCHEMA_VERSION {
            return Err(SnapshotError::SchemaMismatch {
                expected: SCHEMA_VERSION,
                found: self.schema_version,
            });
        }

        self.validate_declarations()?;
        for &nts_diagnostics::SourceId(file) in &self.unchecked_javascript {
            check(file, "source", self.sources.len())?;
        }

        for (index, node) in self.nodes.iter().enumerate() {
            if let Some(NodeId(parent)) = node.parent {
                self.check_node(parent)?;
                debug_assert_ne!(parent as usize, index, "a node may not be its own parent");
            }
            for &NodeId(child) in &node.children {
                self.check_node(child)?;
            }
            if let Some(SymbolId(symbol)) = node.symbol {
                check(symbol, "symbol", self.symbols.len())?;
            }
        }

        self.validate_symbols()?;
        self.validate_ambient_values()?;
        for (&call, binding) in &self.source_builtin_calls {
            self.check_node(call.0)?;
            self.check_node(binding.function.0)?;
        }
        for (&global, supplied) in &self.source_builtin_modules {
            check(global.0, "symbol", self.symbols.len())?;
            check(supplied.module.0, "module", self.modules.len())?;
        }
        if let Some(timers) = self.node_timers {
            check(timers.timeout.0, "type", self.types.len())?;
            self.check_node(timers.schedule.0)?;
            self.check_node(timers.cancel.0)?;
        }

        for (index, record) in self.types.iter().enumerate() {
            if let TypeKind::Object { properties } = &record.kind {
                for property in properties {
                    self.check_key(&property.name)?;
                }
            }
            if let TypeKind::Tuple(tuple) = &record.kind {
                if tuple.elements.len() != tuple.element_flags.len() {
                    return Err(SnapshotError::Project(format!(
                        "tuple #{index} has {} element types but {} element kinds",
                        tuple.elements.len(),
                        tuple.element_flags.len()
                    )));
                }
                let prefix = tuple
                    .element_flags
                    .iter()
                    .take_while(|kind| {
                        matches!(
                            kind,
                            TupleElementKind::Required | TupleElementKind::Optional
                        )
                    })
                    .count();
                if tuple.fixed_length as usize != prefix {
                    return Err(SnapshotError::Project(format!(
                        "tuple #{index} has fixed prefix {} but its element kinds describe {prefix}",
                        tuple.fixed_length
                    )));
                }
                for &TypeId(element) in &tuple.elements {
                    check(element, "tuple element type", self.types.len())?;
                }
            }
        }
        for id in self.well_known_symbols.values() {
            self.check_key(&PropertyKey::Symbol(*id))?;
        }
        for (&TypeId(id), &count) in &self.reference_parameter_counts {
            check(id, "type", self.types.len())?;
            let Some(arguments) = self.type_arguments.get(&TypeId(id)) else {
                return Err(SnapshotError::Project(format!(
                    "reference #{id} has a declared parameter count but no argument vector"
                )));
            };
            if arguments.len() < count as usize || arguments.len() > count as usize + 1 {
                return Err(SnapshotError::Project(format!(
                    "reference #{id} has {} arguments for {count} declared parameters; only one receiver binding may follow the declared prefix",
                    arguments.len()
                )));
            }
        }

        for (&NodeId(node), &TypeId(ty)) in &self.node_types {
            self.check_node(node)?;
            check(ty, "type", self.types.len())?;
        }

        for (&TypeId(used), &TypeId(bound)) in &self.bound_types {
            check(used, "type", self.types.len())?;
            check(bound, "type", self.types.len())?;
        }

        Ok(())
    }

    fn check_key(&self, key: &PropertyKey) -> Result<(), SnapshotError> {
        if let PropertyKey::Symbol(id) = key {
            check(id.0, "symbol-key type", self.types.len())?;
            if self.types[id.0 as usize].kind != TypeKind::UniqueSymbol {
                return Err(SnapshotError::Project(format!(
                    "the member key's type #{} is not a unique symbol",
                    id.0
                )));
            }
        }
        Ok(())
    }

    fn check_node(&self, id: u32) -> Result<(), SnapshotError> {
        check(id, "node", self.nodes.len())
    }

    /// Whether the program failed to typecheck.
    ///
    /// No backend may emit code for a program where this is true. A C backend
    /// handed `function f(a: number): string { return a; }` would emit a function
    /// declared to return a string and returning a double — the generated code
    /// would be wrong in a way nothing downstream could detect.
    #[must_use]
    pub fn has_errors(&self) -> bool {
        self.diagnostics
            .iter()
            .any(|d| d.severity == nts_diagnostics::Severity::Error)
    }

    /// Content digest over the snapshot, for cache keys.
    ///
    /// Includes [`SCHEMA_VERSION`], so a schema change invalidates every cached
    /// artifact derived from a snapshot without any separate bookkeeping.
    ///
    /// **Canonical, which serialising the struct directly is not.** Postcard
    /// writes a map in its *iteration* order, and an `FxHashMap` rebuilt by
    /// deserialisation places colliding keys differently from one built in
    /// discovery order -- so one snapshot hashed before and after a trip through
    /// the cache answered two different digests, which is not what "content
    /// digest" means and not usable as the cache key this is for. Measured on
    /// `runtime/node/stream`: `dac75654...` when built, `486b38a3...` when
    /// loaded, and stable from the second load on. So the maps are hashed **by
    /// sorted key** and the digest is a function of the content alone.
    ///
    /// **Only the digest was affected**, which is worth recording beside the
    /// fix: `emit-c` over the same project is byte-identical across that
    /// boundary -- 3,846,091 bytes in 14 files, built and loaded -- so no pass
    /// reads those maps in an order that reaches the output.
    ///
    /// The fields are concatenated rather than serialised as one value, which is
    /// unambiguous because every variable-length part carries postcard's own
    /// length prefix and the order here is fixed.
    ///
    /// **The destructuring is exhaustive on purpose.** A field left out of a
    /// digest makes two unequal snapshots answer alike, and for a cache key that
    /// is a stale hit -- the one failure `frontend-ts`'s freshness bookkeeping
    /// exists to prevent. Adding a field to the snapshot is therefore a compile
    /// error here rather than a silent gap.
    pub fn digest(&self) -> Result<[u8; 16], SnapshotError> {
        let Self {
            schema_version,
            semantics,
            sources,
            declaration_sources,
            source_contexts,
            unchecked_javascript,
            modules,
            symbols,
            types,
            well_known_symbols,
            signatures,
            nodes,
            ambient_values,
            ambient_members,
            index_signatures,
            base_types,
            type_arguments,
            reference_parameter_counts,
            constants,
            call_targets,
            source_builtin_calls,
            source_builtin_modules,
            node_timers,
            diagnostics,
            node_types,
            declared_signatures,
            bound_types,
        } = self;
        let mut bytes = Vec::new();
        encode(&mut bytes, schema_version)?;
        encode(&mut bytes, semantics)?;
        encode(&mut bytes, sources)?;
        encode(&mut bytes, declaration_sources)?;
        encode(&mut bytes, &by_key(source_contexts))?;
        encode(&mut bytes, unchecked_javascript)?;
        encode(&mut bytes, modules)?;
        encode(&mut bytes, symbols)?;
        encode(&mut bytes, types)?;
        encode(&mut bytes, well_known_symbols)?;
        encode(&mut bytes, signatures)?;
        encode(&mut bytes, nodes)?;
        encode(&mut bytes, ambient_values)?;
        encode(&mut bytes, ambient_members)?;
        encode(&mut bytes, diagnostics)?;
        encode(&mut bytes, &by_key(index_signatures))?;
        encode(&mut bytes, &by_key(base_types))?;
        encode(&mut bytes, &by_key(type_arguments))?;
        encode(&mut bytes, &by_key(reference_parameter_counts))?;
        encode(&mut bytes, &by_key(constants))?;
        encode(&mut bytes, &by_key(call_targets))?;
        encode(&mut bytes, source_builtin_calls)?;
        encode(&mut bytes, source_builtin_modules)?;
        encode(&mut bytes, node_timers)?;
        encode(&mut bytes, &by_key(node_types))?;
        encode(&mut bytes, &by_key(declared_signatures))?;
        encode(&mut bytes, &by_key(bound_types))?;
        Ok(xxhash_rust::xxh3::xxh3_128(&bytes).to_le_bytes())
    }
}

/// Append one field's encoding to a digest's input.
fn encode<T: Serialize>(bytes: &mut Vec<u8>, part: &T) -> Result<(), SnapshotError> {
    let encoded =
        postcard::to_allocvec(part).map_err(|e| SnapshotError::Serialize(e.to_string()))?;
    bytes.extend_from_slice(&encoded);
    Ok(())
}

/// A map's entries in key order, for a digest that must not depend on layout.
///
/// Borrowed rather than cloned: `node_types` alone holds about 190,000 entries
/// for a runtime module, and a digest is not worth copying it.
fn by_key<K: Ord, V>(map: &FxHashMap<K, V>) -> Vec<(&K, &V)> {
    let mut entries: Vec<(&K, &V)> = map.iter().collect();
    entries.sort_unstable_by(|a, b| a.0.cmp(b.0));
    entries
}

/// Bounds-check an arena index.
///
/// Free rather than a method: it needs the length, not the snapshot, and taking
/// `&self` would imply it consults more state than it does.
fn check(id: u32, what: &'static str, len: usize) -> Result<(), SnapshotError> {
    if (id as usize) < len {
        Ok(())
    } else {
        Err(SnapshotError::DanglingId { what, id, len })
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;
    use nts_diagnostics::{Location, SourceId, Span};

    fn tuple_snapshot(shape: TupleType) -> SemanticSnapshot {
        let mut value = snapshot(Vec::new());
        value.types = vec![
            TypeRecord {
                kind: TypeKind::Number,
                symbol: None,
            },
            TypeRecord {
                kind: TypeKind::Tuple(shape),
                symbol: None,
            },
        ];
        value
    }

    #[test]
    fn tuple_metadata_survives_serialization_and_changes_the_digest() {
        use TupleElementKind::{Optional, Required, Rest, Variadic};
        let shapes = [
            (vec![], 0, true),
            (vec![Required, Required], 2, false),
            (vec![Required, Optional], 2, true),
            (vec![Required, Rest, Required], 1, false),
            (vec![Rest, Required], 0, false),
            (vec![Required, Variadic, Required], 1, false),
        ];
        for (element_flags, fixed_length, readonly) in shapes {
            let value = tuple_snapshot(TupleType {
                elements: vec![TypeId(0); element_flags.len()],
                element_flags,
                fixed_length,
                readonly,
            });
            value.validate().unwrap();
            let bytes = postcard::to_allocvec(&value).unwrap();
            let loaded: SemanticSnapshot = postcard::from_bytes(&bytes).unwrap();
            loaded.validate().unwrap();
            assert_eq!(loaded.types, value.types);
            assert_eq!(loaded.digest().unwrap(), value.digest().unwrap());
            let mut changed = loaded;
            let TypeKind::Tuple(tuple) = &mut changed.types[1].kind else {
                unreachable!()
            };
            tuple.readonly = !tuple.readonly;
            assert_ne!(changed.digest().unwrap(), value.digest().unwrap());
        }
        let mut value = tuple_snapshot(TupleType {
            elements: vec![TypeId(0); 2],
            element_flags: vec![Required, Optional],
            fixed_length: 2,
            readonly: false,
        });
        let before = value.digest().unwrap();
        let TypeKind::Tuple(tuple) = &mut value.types[1].kind else {
            unreachable!()
        };
        tuple.element_flags[1] = Rest;
        tuple.fixed_length = 1;
        value.validate().unwrap();
        assert_ne!(before, value.digest().unwrap());
    }

    #[test]
    fn malformed_tuple_shapes_are_rejected_at_the_boundary() {
        use TupleElementKind::{Required, Rest};
        let shape = TupleType {
            elements: vec![TypeId(0); 3],
            element_flags: vec![Required, Rest, Required],
            fixed_length: 1,
            readonly: false,
        };
        let mut mismatch = shape.clone();
        mismatch.element_flags.pop();
        assert!(
            tuple_snapshot(mismatch)
                .validate()
                .unwrap_err()
                .to_string()
                .contains("3 element types but 2 element kinds")
        );
        for fixed_length in [0, 2, 3, u32::MAX] {
            let mut mismatch = shape.clone();
            mismatch.fixed_length = fixed_length;
            assert!(
                tuple_snapshot(mismatch)
                    .validate()
                    .unwrap_err()
                    .to_string()
                    .contains("fixed prefix")
            );
        }
        let mut dangling = shape;
        dangling.elements[2] = TypeId(99);
        assert!(matches!(
            tuple_snapshot(dangling).validate(),
            Err(SnapshotError::DanglingId {
                what: "tuple element type",
                id: 99,
                ..
            })
        ));
        assert!(
            postcard::from_bytes::<TupleElementKind>(&[4]).is_err(),
            "unknown element kinds cannot deserialize"
        );
    }

    #[test]
    fn checker_strictness_options_are_serialized_and_hashed_independently() {
        let baseline = snapshot(Vec::new());
        for option in 0..12 {
            let mut changed = baseline.clone();
            let semantics = &mut changed.semantics;
            match option {
                0 => semantics.strict = !semantics.strict,
                1 => semantics.strict_null_checks = !semantics.strict_null_checks,
                2 => semantics.no_unchecked_indexed_access = !semantics.no_unchecked_indexed_access,
                3 => {
                    semantics.exact_optional_property_types =
                        !semantics.exact_optional_property_types;
                }
                4 => semantics.no_implicit_any = !semantics.no_implicit_any,
                5 => semantics.strict_function_types = !semantics.strict_function_types,
                6 => semantics.strict_bind_call_apply = !semantics.strict_bind_call_apply,
                7 => {
                    semantics.strict_property_initialization =
                        !semantics.strict_property_initialization;
                }
                8 => {
                    semantics.strict_builtin_iterator_return =
                        !semantics.strict_builtin_iterator_return;
                }
                9 => semantics.no_implicit_this = !semantics.no_implicit_this,
                10 => {
                    semantics.use_unknown_in_catch_variables =
                        !semantics.use_unknown_in_catch_variables;
                }
                11 => semantics.always_strict = !semantics.always_strict,
                _ => unreachable!(),
            }
            changed.validate().unwrap();
            assert_ne!(changed.digest().unwrap(), baseline.digest().unwrap());
            let bytes = postcard::to_allocvec(&changed).unwrap();
            let loaded: SemanticSnapshot = postcard::from_bytes(&bytes).unwrap();
            assert_eq!(loaded.semantics, changed.semantics);
            assert_eq!(loaded.digest().unwrap(), changed.digest().unwrap());
        }
    }

    #[test]
    fn strict_option_provenance_is_serialized_and_hashed() {
        let mut value = snapshot(Vec::new());
        value.semantics.no_implicit_any = false;
        let no_origin = value.digest().unwrap();
        value
            .semantics
            .disabled_strict_sources
            .push(StrictOptionSource {
                name: "noImplicitAny".to_owned(),
                configuration: "nts-workspace:///../base.json".to_owned(),
                setting: "strict".to_owned(),
            });
        assert_ne!(value.digest().unwrap(), no_origin);
        let loaded: SemanticSnapshot =
            postcard::from_bytes(&postcard::to_allocvec(&value).unwrap()).unwrap();
        assert_eq!(loaded.semantics, value.semantics);
        assert_eq!(loaded.digest().unwrap(), value.digest().unwrap());
        value.semantics.disabled_strict_sources[0].configuration =
            "nts-workspace:///other.json".to_owned();
        assert_ne!(loaded.digest().unwrap(), value.digest().unwrap());
    }

    #[test]
    fn receiver_parameter_fact_survives_the_cache_and_changes_the_digest() {
        let mut value = snapshot(Vec::new());
        value.types = vec![
            TypeRecord {
                kind: TypeKind::Object {
                    properties: Vec::new(),
                },
                symbol: None,
            },
            TypeRecord {
                kind: TypeKind::TypeParameter {
                    name: "SameName".into(),
                    constraint: Some(TypeId(0)),
                    is_this: false,
                },
                symbol: None,
            },
        ];
        assert_eq!(value.polymorphic_this_constraint(TypeId(1)), None);
        let ordinary = value.digest().unwrap();
        if let TypeKind::TypeParameter { is_this, .. } = &mut value.types[1].kind {
            *is_this = true;
        }
        assert_ne!(ordinary, value.digest().unwrap());
        assert_eq!(
            value.polymorphic_this_constraint(TypeId(1)),
            Some(TypeId(0))
        );
        let bytes = postcard::to_allocvec(&value).unwrap();
        let loaded: SemanticSnapshot = postcard::from_bytes(&bytes).unwrap();
        assert_eq!(loaded.types, value.types);
        assert_eq!(loaded.digest().unwrap(), value.digest().unwrap());
        assert_eq!(
            loaded.polymorphic_this_constraint(TypeId(1)),
            Some(TypeId(0))
        );
        if let TypeKind::TypeParameter { constraint, .. } = &mut value.types[1].kind {
            *constraint = None;
        }
        assert_eq!(value.polymorphic_this_constraint(TypeId(1)), None);
        if let TypeKind::TypeParameter { constraint, .. } = &mut value.types[1].kind {
            *constraint = Some(TypeId(99));
        }
        assert_eq!(value.polymorphic_this_constraint(TypeId(1)), None);
        assert_eq!(value.polymorphic_this_constraint(TypeId(99)), None);
    }

    #[test]
    fn reference_parameter_facts_are_hashed_serialized_and_validated() {
        let mut value = snapshot(Vec::new());
        value.types.push(TypeRecord {
            kind: TypeKind::Structured,
            symbol: None,
        });
        value.type_arguments.insert(TypeId(0), Vec::new());
        let unknown = value.digest().unwrap();
        value.reference_parameter_counts.insert(TypeId(0), 0);
        assert_ne!(
            unknown,
            value.digest().unwrap(),
            "known zero is a distinct fact"
        );
        let bytes = postcard::to_allocvec(&value).unwrap();
        let decoded: SemanticSnapshot = postcard::from_bytes(&bytes).unwrap();
        assert_eq!(decoded.reference_parameter_counts[&TypeId(0)], 0);
        assert_eq!(decoded.digest().unwrap(), value.digest().unwrap());
        assert!(value.validate().is_ok());
        value.reference_parameter_counts.insert(TypeId(0), 2);
        assert!(value.validate().is_err(), "a truncated prefix is malformed");
        value.reference_parameter_counts.insert(TypeId(0), 0);
        value.type_arguments.insert(TypeId(0), vec![TypeId(0); 2]);
        assert!(
            value.validate().is_err(),
            "more than one trailing receiver binding is malformed"
        );
        value.type_arguments.remove(&TypeId(0));
        assert!(
            value.validate().is_err(),
            "missing arguments are not known zero"
        );
        value.reference_parameter_counts.clear();
        value.reference_parameter_counts.insert(TypeId(99), 0);
        assert!(
            value.validate().is_err(),
            "metadata may not name a missing type"
        );
    }

    fn origin() -> Origin {
        Origin::source(Location {
            file: SourceId(0),
            span: Span::new(0, 1),
        })
    }

    fn node(parent: Option<NodeId>, children: Vec<NodeId>) -> NodeRecord {
        NodeRecord {
            kind: NodeKind::Syntax(0),
            origin: origin(),
            parent,
            children,
            symbol: None,
            flags: 0,
            modifiers: DeclarationModifiers::default(),
            native: None,
            data: NodeData::Children {
                present: 0,
                small: 0,
            },
            text: None,
        }
    }

    fn snapshot(nodes: Vec<NodeRecord>) -> SemanticSnapshot {
        SemanticSnapshot {
            schema_version: SCHEMA_VERSION,
            nodes,
            ..SemanticSnapshot::default()
        }
    }

    #[test]
    fn wrong_schema_version_is_rejected() {
        let snap = SemanticSnapshot {
            schema_version: SCHEMA_VERSION + 1,
            ..SemanticSnapshot::default()
        };
        assert!(matches!(
            snap.validate(),
            Err(SnapshotError::SchemaMismatch { .. })
        ));
    }

    #[test]
    fn dangling_child_is_rejected_at_the_boundary() {
        // The whole point of validate(): catch this here, not when a lowering
        // pass indexes out of bounds with no source context to report.
        let snap = snapshot(vec![node(None, vec![NodeId(7)])]);
        assert!(matches!(
            snap.validate(),
            Err(SnapshotError::DanglingId {
                what: "node",
                id: 7,
                ..
            })
        ));
    }

    #[test]
    fn well_formed_snapshot_validates() {
        let snap = snapshot(vec![
            node(None, vec![NodeId(1)]),
            node(Some(NodeId(0)), vec![]),
        ]);
        assert!(snap.validate().is_ok());
    }

    #[test]
    fn digest_changes_when_content_changes() {
        let a = snapshot(vec![node(None, vec![])]);
        let b = snapshot(vec![node(None, vec![]), node(None, vec![])]);
        assert_ne!(a.digest().unwrap(), b.digest().unwrap());
    }

    #[test]
    fn digest_is_stable_across_calls() {
        let snap = snapshot(vec![node(None, vec![])]);
        assert_eq!(snap.digest().unwrap(), snap.digest().unwrap());
    }

    /// A snapshot loaded from the cache digests as the one that was stored.
    ///
    /// **Sparse keys, and twenty thousand of them, both of which matter.** Dense
    /// keys `0..n` round-trip stably at every size up to 200,000, because
    /// insertion order only decides a slot when two keys collide -- so a probe
    /// written that way reports the invariant holding when it does not. That is
    /// how the real defect survived being looked for, and it is why this test
    /// looks like an arena rather than like a minimal case.
    #[test]
    fn a_digest_is_the_same_before_and_after_the_cache() {
        let mut snap = SemanticSnapshot::default();
        let mut x: u32 = 12_345;
        for _ in 0..20_000 {
            x = x.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            snap.node_types.insert(NodeId(x >> 3), TypeId(x % 977));
            snap.constants
                .insert(NodeId(x >> 5), ConstantValue::Number(f64::from(x % 1_000)));
        }
        let before = snap.digest().unwrap();
        let bytes = postcard::to_allocvec(&snap).unwrap();
        let loaded: SemanticSnapshot = postcard::from_bytes(&bytes).unwrap();
        assert_eq!(
            before,
            loaded.digest().unwrap(),
            "the digest changed across a serialisation round trip"
        );
    }
}
