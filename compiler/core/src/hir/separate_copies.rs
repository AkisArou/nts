//! Which type parameters keep the copies of a generic function apart although
//! each is held tagged.
//!
//! `number | undefined` and `boolean | null` are one representation, a value
//! with its tag beside it, so calls with either share one copy, and its body
//! asks the tag. That stops where the body needs a fact no tag carries:
//!
//! - **What a test left, held inside something.** After `x !== undefined` the
//!   value is a `T & {}`, and a `(T & {})[]` is an array of numbers for one of
//!   the two calls and of booleans for the other.
//! - **A type each copy has an instance of.** `Bag<number | undefined>` and
//!   `Bag<boolean | null>` are two classes with their own fields and methods,
//!   and `{ value: T }` is two records, each written as JSON by its own fields'
//!   types. A body names one of them.
//!
//! A copy of a function that writes neither is shared as before. One that writes
//! either is named for the kinds of value its parameter holds as well
//! ([`kinds`]), so the two calls get a copy each.

use nts_semantic_schema::{
    NodeId, SemanticSnapshot, SignatureRecord, TypeId, TypeKind, syntax, walk,
};
use rustc_hash::FxHashSet;

use super::generics::{Sources, spell};
use super::instantiate::{Owner, Templates, arguments, parameters_in};
use super::lower::{names_a_body, present_parts, provided, representation, tested_parameter};
use super::{HirType, ManagedType};

/// What a function must know when choosing which calls can share a body.
#[derive(Debug, Default)]
pub(super) struct CopyParameters {
    /// A caller names these layouts in its own signature. Every call to the
    /// body must bind their parameters to the same source types.
    pub layouts: FxHashSet<TypeId>,
    /// The body's own types also distinguish the represented kinds of a
    /// tagged parameter.
    pub kinds: FxHashSet<TypeId>,
}

/// Whether the machine type's name needs the source identity appended for
/// a caller-visible layout. The concrete object name already carries its
/// type id. Each scalar machine name stands for at most one source id without
/// a suffix, even if a snapshot holds two records of the same primitive kind.
pub(super) fn needs_layout_identity(
    snapshot: &SemanticSnapshot,
    representation: &HirType,
    source: TypeId,
) -> bool {
    if matches!(representation, HirType::Managed(ManagedType::Object(id)) if *id == source) {
        return false;
    }
    let at = source.0 as usize;
    let Some(kind) = snapshot.types.get(at).map(|ty| &ty.kind) else {
        return true;
    };
    let scalar = matches!(
        (representation, kind),
        (HirType::Bool, TypeKind::Boolean)
            | (HirType::Float { bits: 64 }, TypeKind::Number)
            | (HirType::BigInt, TypeKind::BigInt)
            | (HirType::Managed(ManagedType::String), TypeKind::String)
            | (HirType::Managed(ManagedType::Symbol), TypeKind::Symbol)
    );
    !scalar || snapshot.types[..at].iter().any(|ty| &ty.kind == kind)
}

/// Parameters held inside a layout named at the call boundary. The checker
/// substitutes that layout separately at each call site. A synthetic join
/// of two source bindings can give the body a third layout.
pub(super) fn signature_layouts(
    snapshot: &SemanticSnapshot,
    declaration: NodeId,
    signature: &SignatureRecord,
    into: &mut FxHashSet<TypeId>,
) {
    let mut pending = vec![signature.return_type];
    if matches!(
        snapshot
            .types
            .get(signature.return_type.0 as usize)
            .map(|ty| &ty.kind),
        Some(TypeKind::Structured)
    ) && walk::child(snapshot, declaration, "type").is_none()
    {
        inferred_result_types(snapshot, declaration, &mut pending);
    }
    pending.extend(signature.parameters.iter().map(|parameter| parameter.ty));
    pending.extend(signature.this_type);
    let mut seen = FxHashSet::default();
    let mut held = Vec::new();
    while let Some(ty) = pending.pop() {
        if !seen.insert(ty) {
            continue;
        }
        let Some(record) = snapshot.types.get(ty.0 as usize) else {
            continue;
        };
        match &record.kind {
            TypeKind::Object { .. } | TypeKind::Structured | TypeKind::Tuple(_)
                if provided(snapshot, ty).is_none() =>
            {
                parameters_in(snapshot, ty, &mut held);
            }
            TypeKind::Array(element) => pending.push(*element),
            TypeKind::Union(members) | TypeKind::Intersection(members) => {
                pending.extend(members.iter().copied());
            }
            TypeKind::Function(id) => {
                if let Some(callback) = snapshot.signatures.get(id.0 as usize) {
                    pending.push(callback.return_type);
                    pending.extend(callback.parameters.iter().map(|parameter| parameter.ty));
                }
            }
            TypeKind::Object { .. } | TypeKind::Structured => {
                pending.extend(arguments(snapshot, ty));
            }
            _ => {}
        }
    }
    into.extend(
        held.into_iter()
            .filter(|ty| signature.type_parameters.contains(ty)),
    );
}

/// The frontend leaves a generic signature's inferred result shallow to bound
/// type expansion. The return expressions already have owned checker types.
/// Those types expose the templates a caller instantiates, including when a
/// return reads a binding instead of constructing the value there.
fn inferred_result_types(snapshot: &SemanticSnapshot, declaration: NodeId, into: &mut Vec<TypeId>) {
    let Some(body) = walk::child(snapshot, declaration, "body") else {
        return;
    };
    if walk::kind_of(snapshot, body) != Some(syntax::BLOCK) {
        into.extend(snapshot.node_types.get(&body).copied());
        return;
    }
    let mut pending = vec![body];
    while let Some(node) = pending.pop() {
        let kind = walk::kind_of(snapshot, node);
        if kind == Some(syntax::RETURN_STATEMENT) {
            if let Some(value) = walk::child(snapshot, node, "expression") {
                into.extend(snapshot.node_types.get(&value).copied());
            }
        } else if !names_a_body(kind) && kind != Some(syntax::CONSTRUCTOR) {
            pending.extend(walk::children(snapshot, node));
        }
    }
}

/// Every type parameter of a generic function that keeps its copies apart, by
/// the types its body and its signature mention.
pub(super) fn parameters(templates: &Templates<'_>) -> FxHashSet<TypeId> {
    let snapshot = templates.snapshot();
    let mut apart = Vec::new();
    for ty in templates.instantiated_by_functions() {
        // A library type is one layout whatever it is given: a `Map<string, T>`
        // is a table of `T`.
        if provided(snapshot, ty).is_none() {
            parameters_in(snapshot, ty, &mut apart);
        }
    }
    for (at, record) in snapshot.types.iter().enumerate() {
        let element = match record.kind {
            TypeKind::Array(element) => Some(element),
            _ => None,
        };
        let ty = TypeId(u32::try_from(at).unwrap_or(u32::MAX));
        for held in arguments(snapshot, ty).into_iter().chain(element) {
            tested_in(snapshot, held, &mut apart);
        }
    }
    let of_a_function = |ty: &TypeId| matches!(templates.owner_of(*ty), Some(Owner::Function(_)));
    apart.into_iter().filter(of_a_function).collect()
}

/// The type parameters `ty` is what a test left of, itself or as a member of a
/// union.
fn tested_in(snapshot: &SemanticSnapshot, ty: TypeId, into: &mut Vec<TypeId>) {
    match snapshot.types.get(ty.0 as usize).map(|record| &record.kind) {
        Some(TypeKind::Union(members)) => {
            for member in members {
                tested_in(snapshot, *member, into);
            }
        }
        Some(TypeKind::Intersection(members)) => into.extend(tested_parameter(snapshot, members)),
        _ => {}
    }
}

/// What a tagged `parameter` holds when it is present, spelled for a copy's name:
/// empty where that is anything.
pub(super) fn kinds(snapshot: &SemanticSnapshot, parameter: TypeId, sources: &Sources) -> String {
    let mut kinds: Vec<String> = sources
        .every(parameter)
        .into_iter()
        .flat_map(|source| present_parts(snapshot, source))
        .map(|part| representation(snapshot, part))
        .map(|held| held.map_or_else(|| "erased".to_owned(), |held| spell(&held)))
        .collect();
    kinds.sort();
    kinds.dedup();
    if kinds.iter().any(|kind| kind == "erased") {
        return String::new();
    }
    let mut suffix = String::new();
    for kind in kinds {
        suffix.push_str("_of_");
        suffix.push_str(&kind);
    }
    suffix
}
