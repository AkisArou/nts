//! `SemanticSnapshot` — the compiler's only view of TypeScript.
//!
//! # Why this crate exists
//!
//! No TypeScript compiler object may escape the frontend. In the proof of
//! concept that rule was a discipline, because the compiler was itself written
//! in TypeScript and could reach a `ts.Type` at any point. Here it is
//! structural: the frontend owns every checker object, and downstream crates
//! consume only the owned data in [`SemanticSnapshot`].
//!
//! # This crate has no I/O
//!
//! Deliberately. It is pure data plus validation, so the whole compiler can
//! depend on it without depending on how a snapshot gets produced. `nts-frontend-ts`
//! is what talks to a checker; swapping that out touches nothing here.
//!
//! # Provenance is not optional
//!
//! Every node carries an [`Origin`] from v1 of this schema, and every HIR
//! operation carries one in turn. Provenance is the one property that cannot be
//! retrofitted — once a lowering has run without it, the mapping back to source
//! is gone.

pub mod binding;
pub mod children;
pub mod declaration;
pub mod implementations;
pub mod keys;
pub mod origin;
pub mod protocol;
pub mod reachability;
pub mod schema;
pub mod syntax;
pub mod text;
pub mod value_transfers;
/// Navigating a snapshot's nodes -- pure queries several passes want the same
/// answers to, and two of them had their own copy before this.
pub mod walk;

pub use declaration::{
    DeclarationIdentity, DeclarationIndex, DeclarationSite, DeclarationSource, DeclarationSourceId,
};
pub use keys::WellKnownSymbol;
pub use origin::{GeneratedReason, Origin, ScopeId};
pub use protocol::{ITERATION, is_an_iteration_protocol, iteration_protocol_of};
pub use schema::{
    Accessor, AmbientAccess, AmbientGlobal, AmbientMember, AmbientMemberKind, AmbientValue,
    BuiltinBinding, CallTarget, ConstantValue, DeclarationModifiers, HeritageKind, ImportPhase,
    IndexSignature, JvmAttributes, Library, LiteralValue, MemberKind, ModuleId, ModuleRecord,
    NativeAttributes, NodeData, NodeId, NodeKind, NodeRecord, ParameterRecord, ProjectSemantics,
    PropertyKey, PropertyRecord, SCHEMA_VERSION, SemanticSnapshot, SignatureId, SignatureRecord,
    SnapshotError, StrictOptionSource, SymbolFlags, SymbolId, SymbolRecord, TupleElementKind,
    TupleType, TypeId, TypeKind, TypePredicate, TypeRecord, ValueDeclaration, ValueProvenance,
    VariableKind,
};
pub use text::JsText;
