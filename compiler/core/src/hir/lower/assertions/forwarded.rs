//! Keep the source representation of a non-null assertion in a nullable generic copy.

use super::{FuncBuilder, HirType, NodeId, TypeId, syntax};
use crate::hir::lower::absence::{Parts, parts_within, tested_parameter};
use nts_semantic_schema::{SymbolId, TypeKind, walk};
use rustc_hash::FxHashMap;

/// `T & {}` can describe a value after a real test, or the result of `x!`.
/// The latter still carries the original value.
#[derive(Clone)]
pub(in crate::hir::lower) enum Carrier {
    Assertion { source: TypeId, parameter: TypeId },
    Choice(Vec<TypeId>),
}

impl Carrier {
    fn members(&self) -> &[TypeId] {
        match self {
            Self::Assertion { source, .. } => std::slice::from_ref(source),
            Self::Choice(members) => members,
        }
    }

    fn representation(&self, probe: &FuncBuilder<'_>) -> Option<HirType> {
        match self {
            Self::Assertion { source, .. } => probe.represent(*source),
            Self::Choice(members) => probe.represent_union(members),
        }
    }

    pub(in crate::hir::lower) fn parts(&self, probe: &FuncBuilder<'_>) -> Parts {
        let mut joined = Parts::default();
        for &member in self.members() {
            let part = probe.parts_of(member);
            joined.present.extend(part.present);
            joined.null |= part.null;
            joined.undefined |= part.undefined;
        }
        joined
    }
}

pub(in crate::hir::lower) fn carrier(probe: &FuncBuilder<'_>, id: NodeId) -> Option<HirType> {
    carried_value(probe, id)?.representation(probe)
}

pub(in crate::hir::lower) fn carried_value(probe: &FuncBuilder<'_>, id: NodeId) -> Option<Carrier> {
    if probe.sources.is_empty() {
        return None;
    }
    carried(probe, id, &mut FxHashMap::default())
}

/// Follow value-producing expressions and use the schema from the storage
/// they read. Writes through an explicit annotation use the annotation.
fn carried(
    probe: &FuncBuilder<'_>,
    id: NodeId,
    aliases: &mut FxHashMap<NodeId, Option<Carrier>>,
) -> Option<Carrier> {
    let at = probe.through_parentheses(id);
    match probe.kind_of(at)? {
        syntax::IDENTIFIER => {
            let ty = *probe.snapshot.node_types.get(&at)?;
            match &probe.snapshot.types.get(ty.0 as usize)?.kind {
                TypeKind::Intersection(_) | TypeKind::Union(_) => {}
                _ => return None,
            }
            let declaration = declaration_of(probe, probe.node(at).symbol?)?;
            let initializer = initializer(probe, declaration)?;
            if let Some(source) = aliases.get(&declaration) {
                return source.clone();
            }
            // Mark this declaration before following its initializer. Other
            // arms reuse the result, and a cycle supplies no source evidence.
            aliases.insert(declaration, None);
            let source = carried(probe, initializer, aliases);
            aliases.insert(declaration, source.clone());
            source
        }
        syntax::CONDITIONAL_EXPRESSION => choice(probe, at, aliases),
        syntax::NON_NULL_EXPRESSION => {
            let parameter = asserted_parameter(probe, at)?;
            let source = assertion_source(probe, at, parameter)?;
            Some(Carrier::Assertion { source, parameter })
        }
        _ => None,
    }
}

fn assertion_source(
    probe: &FuncBuilder<'_>,
    assertion: NodeId,
    parameter: TypeId,
) -> Option<TypeId> {
    let operand = *probe.children(assertion).first()?;
    // A bracket read uses the element storage, even with noUncheckedIndexedAccess.
    if probe.kind_of(operand) == Some(syntax::ELEMENT_ACCESS_EXPRESSION)
        && let Some(receiver) = probe.children(operand).first()
        && let Some(container) = probe.snapshot.node_types.get(receiver)
        && matches!(probe.snapshot.types[container.0 as usize].kind,
            TypeKind::Array(element) if element == parameter)
    {
        return Some(parameter);
    }
    let source = probe.read_type(operand)?;
    Some(match &probe.snapshot.types[source.0 as usize].kind {
        TypeKind::Union(members) if members.contains(&parameter) => source,
        _ => parameter,
    })
}

fn choice(
    probe: &FuncBuilder<'_>,
    id: NodeId,
    aliases: &mut FxHashMap<NodeId, Option<Carrier>>,
) -> Option<Carrier> {
    let [_, _, Some(left), _, Some(right)] = probe.child_slots::<5>(id)? else {
        return None;
    };
    let left_carried = carried(probe, left, aliases);
    let right_carried = carried(probe, right, aliases);
    if left_carried.is_none() && right_carried.is_none() {
        return None;
    }
    let mut members = Vec::new();
    for (arm, value) in [(left, left_carried), (right, right_carried)] {
        if let Some(value) = value {
            members.extend_from_slice(value.members());
        } else {
            members.push(probe.read_type(arm)?);
        }
    }
    members.sort_unstable();
    members.dedup();
    Some(Carrier::Choice(members))
}

/// A signature inferred from a claim must carry the absence when a return
/// can pass the original value through. A written signature owns its ABI.
pub(in crate::hir::lower) fn inferred_result(
    probe: &FuncBuilder<'_>,
    callable: NodeId,
    result: TypeId,
) -> Option<HirType> {
    use crate::hir::lower::raising_reachability::names_a_body;

    let TypeKind::Intersection(members) = &probe.snapshot.types.get(result.0 as usize)?.kind else {
        return None;
    };
    tested_parameter(probe.snapshot, members)?;
    if walk::child(probe.snapshot, callable, "type").is_some() {
        return None;
    }
    let body = walk::child(probe.snapshot, callable, "body")?;
    if probe.kind_of(body) != Some(syntax::BLOCK) {
        return carrier(probe, body);
    }
    let mut returned = Vec::new();
    let mut pending = vec![body];
    while let Some(node) = pending.pop() {
        let kind = probe.kind_of(node);
        if kind == Some(syntax::RETURN_STATEMENT) {
            if let Some(&value) = probe.children(node).first()
                && let Some(carried) = carried_value(probe, value)
            {
                returned.extend_from_slice(carried.members());
            }
        } else if !names_a_body(kind) && kind != Some(syntax::CONSTRUCTOR) {
            pending.extend(probe.children(node));
        }
    }
    (!returned.is_empty())
        .then(|| probe.represent_union(&returned))
        .flatten()
}

/// A concise arrow returned at a function type with a nullable result must
/// return that result's carrier even when its own signature inferred T & {}.
fn contextual_arrow_parameter(probe: &FuncBuilder<'_>, arrow: NodeId) -> Option<TypeId> {
    if probe.kind_of(arrow) != Some(syntax::ARROW_FUNCTION) {
        return None;
    }
    let body = probe.through_parentheses(*probe.children(arrow).last()?);
    let parameter = asserted_parameter(probe, body)?;
    let (_, parent) = consumer(probe, arrow)?;
    if probe.kind_of(parent) != Some(syntax::RETURN_STATEMENT) {
        return None;
    }
    let context = probe.declared_result_type(probe.enclosing_callable(parent)?)?;
    let TypeKind::Function(signature) = probe.snapshot.types.get(context.0 as usize)?.kind else {
        return None;
    };
    let returning = probe
        .snapshot
        .signatures
        .get(signature.0 as usize)?
        .return_type;
    (returning == parameter).then_some(parameter)
}

pub(in crate::hir::lower) fn contextual_arrow_carrier(
    probe: &FuncBuilder<'_>,
    arrow: NodeId,
) -> Option<HirType> {
    probe.represent_result(contextual_arrow_parameter(probe, arrow)?)
}

fn asserted_parameter(probe: &FuncBuilder<'_>, assertion: NodeId) -> Option<TypeId> {
    if probe.kind_of(assertion) != Some(syntax::NON_NULL_EXPRESSION) {
        return None;
    }
    let ty = *probe.snapshot.node_types.get(&assertion)?;
    let TypeKind::Intersection(members) = &probe.snapshot.types.get(ty.0 as usize)?.kind else {
        return None;
    };
    let parameter = tested_parameter(probe.snapshot, members)?;
    probe
        .sources
        .every(parameter)
        .iter()
        .any(|source| parts_within(probe.snapshot, *source, None).admit_an_absence())
        .then_some(parameter)
}

/// Parentheses do not change the destination.
fn consumer(probe: &FuncBuilder<'_>, mut value: NodeId) -> Option<(NodeId, NodeId)> {
    loop {
        let parent = probe.operand_parent(value)?;
        if probe.kind_of(parent) != Some(syntax::PARENTHESIZED_EXPRESSION) {
            return Some((value, parent));
        }
        value = parent;
    }
}

fn declaration_of(probe: &FuncBuilder<'_>, symbol: SymbolId) -> Option<NodeId> {
    let [declaration] = probe.snapshot.symbols.get(symbol.0 as usize)?.declarations[..] else {
        return None;
    };
    (probe.kind_of(declaration) == Some(syntax::VARIABLE_DECLARATION)).then_some(declaration)
}

fn initializer(probe: &FuncBuilder<'_>, declaration: NodeId) -> Option<NodeId> {
    if probe.kind_of(declaration) != Some(syntax::VARIABLE_DECLARATION) {
        return None;
    }
    let [_, _, None, Some(initializer)] = probe.child_slots::<4>(declaration)? else {
        return None;
    };
    Some(probe.through_parentheses(initializer))
}

pub(in crate::hir::lower) fn binding_carrier(
    probe: &FuncBuilder<'_>,
    declaration: NodeId,
) -> Option<HirType> {
    carrier(probe, initializer(probe, declaration)?)
}
