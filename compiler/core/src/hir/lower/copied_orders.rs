//! The order an object literal with a spread gives its keys.
//!
//! JavaScript lists a copy's keys in the order the literal first gives each: a
//! spread's in the order of its source, then the written ones that are new. The
//! checker's type of the literal has the written properties first. A type that
//! only copies make is laid out in the copies' order, so its keys are the
//! layout's.
//!
//! A type something else orders keeps the order it has, and listing the keys of
//! a copy whose own order differs is refused
//! ([`FuncBuilder::copies_list_their_keys`](super::FuncBuilder::copies_list_their_keys)).

use nts_semantic_schema::{PropertyKey, SemanticSnapshot};
use rustc_hash::{FxHashMap, FxHashSet};

use super::{
    FuncBuilder, MemberKind, NodeId, TypeId, TypeKind, declared_record_parent,
    member_layouts::WrittenOrders, names::class_symbol, provided, syntax,
};

/// The order of each field-name set (sorted) that literals with a spread write
/// in one order, and that nothing in `written` or the program's declarations
/// orders otherwise.
pub(super) fn copied_orders(
    snapshot: &SemanticSnapshot,
    probe: &FuncBuilder,
    written: &WrittenOrders,
) -> FxHashMap<Vec<String>, Vec<String>> {
    let copies = super::copied_keys::copies(probe);
    if copies.is_empty() {
        return FxHashMap::default();
    }
    let ordered = ordered_elsewhere(snapshot, probe);
    let mut orders = FxHashMap::default();
    // A copy of a copy takes the order the first was given, so again until the
    // orders settle: each round settles the copies one spread further out, and
    // each of those has more names than its source.
    for _ in 0..=copies.len() {
        let next = orders_from(probe, &copies, written, &ordered, &orders);
        if next == orders {
            break;
        }
        orders = next;
    }
    orders
}

fn orders_from(
    probe: &FuncBuilder,
    copies: &[NodeId],
    written: &WrittenOrders,
    ordered: &FxHashSet<Vec<String>>,
    orders: &FxHashMap<Vec<String>, Vec<String>>,
) -> FxHashMap<Vec<String>, Vec<String>> {
    let mut found: FxHashMap<Vec<String>, Vec<String>> = FxHashMap::default();
    let mut disputed: FxHashSet<Vec<String>> = FxHashSet::default();
    for literal in copies {
        let Some(names) = names_a_copy_gives(probe, *literal, written, orders) else {
            continue;
        };
        let signature = sorted(&names);
        if written.agreed.contains_key(&signature)
            || written.disputed.contains(&signature)
            || ordered.contains(&signature)
        {
            continue;
        }
        if found
            .insert(signature.clone(), names.clone())
            .is_some_and(|already| already != names)
        {
            disputed.insert(signature);
        }
    }
    found.retain(|signature, _| !disputed.contains(signature));
    found
}

/// The names `literal` gives its object, each where it is first given; `None`
/// where they cannot be told from its types, or it adds none to its source's.
fn names_a_copy_gives(
    probe: &FuncBuilder,
    literal: NodeId,
    written: &WrittenOrders,
    orders: &FxHashMap<Vec<String>, Vec<String>>,
) -> Option<Vec<String>> {
    if let Some(rest) = probe.object_rest_site(literal) {
        let from = probe.class_behind(rest.source_type?);
        let mut names = required_fields(probe.snapshot, from)?;
        let signature = sorted(&names);
        if let Some(order) = written
            .agreed
            .get(&signature)
            .or_else(|| orders.get(&signature))
        {
            names.clone_from(order);
        }
        let excluded = rest.excluded?;
        names.retain(|name| !excluded.iter().any(|key| key.is_name(name)));
        let actual = probe.own_names(rest.target)?;
        return (sorted(&names) == actual && names.len() < signature.len()).then_some(names);
    }
    let mut names: Vec<String> = Vec::new();
    let mut first: Option<Vec<String>> = None;
    for member in probe.children(literal) {
        let given = match probe.kind_of(member) {
            Some(syntax::SPREAD_ASSIGNMENT) => {
                let source = *probe.children(member).first()?;
                let ty = *probe.snapshot.node_types.get(&source)?;
                let mut held = required_fields(probe.snapshot, probe.class_behind(ty))?;
                let signature = sorted(&held);
                if let Some(order) = written
                    .agreed
                    .get(&signature)
                    .or_else(|| orders.get(&signature))
                {
                    held.clone_from(order);
                }
                if names.is_empty() {
                    first = Some(signature);
                }
                held
            }
            Some(syntax::PROPERTY_ASSIGNMENT | syntax::SHORTHAND_PROPERTY_ASSIGNMENT) => {
                vec![probe.member_key(member)?.public_name()?.to_owned()]
            }
            _ => return None,
        };
        for name in given {
            if !names.contains(&name) {
                names.push(name);
            }
        }
    }
    // `{ ...row, done: true }` has the order `row` has, whichever that is.
    (first != Some(sorted(&names))).then_some(names)
}

/// The names of `ty`'s properties in the checker's order, where each is a
/// public field every value of it has.
fn required_fields(snapshot: &SemanticSnapshot, ty: TypeId) -> Option<Vec<String>> {
    let TypeKind::Object { properties } = &snapshot.types.get(ty.0 as usize)?.kind else {
        return None;
    };
    properties
        .iter()
        .map(|property| {
            let PropertyKey::Name(name) = &property.name else {
                return None;
            };
            (!property.optional && property.kind == MemberKind::Field).then(|| name.clone())
        })
        .collect()
}

/// The field-name sets of the types whose order is not a literal's to give: a
/// class's, and an interface's that a class or another interface is built on,
/// whose layout has it first; the standard library's, which the runtime builds;
/// and one with an optional property, of which a literal may write a part.
fn ordered_elsewhere(snapshot: &SemanticSnapshot, probe: &FuncBuilder) -> FxHashSet<Vec<String>> {
    let built_on: FxHashSet<TypeId> = probe
        .hierarchy
        .implements
        .values()
        .flatten()
        .copied()
        .collect();
    let mut ordered = FxHashSet::default();
    for (at, record) in snapshot.types.iter().enumerate() {
        let TypeKind::Object { properties } = &record.kind else {
            continue;
        };
        let ty = TypeId(u32::try_from(at).unwrap_or(u32::MAX));
        if properties.iter().any(|property| property.optional)
            || class_symbol(snapshot, ty).is_some()
            || provided(snapshot, ty).is_some()
            || built_on.contains(&ty)
            || declared_record_parent(snapshot, probe.hierarchy, ty).is_some()
        {
            let names: Vec<String> = properties
                .iter()
                .filter_map(|property| property.name.public_name().map(str::to_owned))
                .collect();
            ordered.insert(sorted(&names));
        }
    }
    ordered
}

fn sorted(names: &[String]) -> Vec<String> {
    let mut sorted = names.to_vec();
    sorted.sort();
    sorted
}
