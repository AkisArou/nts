//! A non-null assertion can forward a generic value to a slot of its own type.

use super::{FuncBuilder, HirType, NodeId, TypeId, syntax};
use crate::hir::lower::absence::{parts_within, tested_parameter};
use nts_semantic_schema::{SymbolId, TypeKind, VariableKind};

/// The checker uses `T & {}` for `x!`. That is also the type of a read
/// after a real test, so representation selection alone cannot tell whether
/// presence was established. Forward the carrier when this particular use
/// puts the value back into a slot declared to hold T.
pub(in crate::hir::lower) fn carrier(
    probe: &FuncBuilder<'_>,
    assertion: NodeId,
) -> Option<HirType> {
    probe.represent(carried_parameter(probe, assertion)?)
}

/// The source type whose absence a forwarded assertion still carries, used
/// where a consumer asks which absence a null pointer stands for.
pub(in crate::hir::lower) fn carried_parameter(
    probe: &FuncBuilder<'_>,
    assertion: NodeId,
) -> Option<TypeId> {
    let assertion = probe.through_parentheses(assertion);
    let parameter = asserted_parameter(probe, assertion)?;
    let (value, parent) = consumer(probe, assertion)?;
    let forwards = if probe.kind_of(parent) == Some(syntax::VARIABLE_DECLARATION) {
        forwarding_binding(probe, parent, parameter, 0).is_some()
    } else {
        super::super::claimed_reads::asks(probe, value)
            || destination(probe, value, 0)
                .is_some_and(|slot| holds_parameter(probe, slot, parameter))
    };
    forwards.then_some(parameter)
}

/// A union that contains T can also take every value of T, including its
/// null or undefined. Payload-only destinations keep the assertion check.
fn holds_parameter(probe: &FuncBuilder<'_>, slot: TypeId, parameter: TypeId) -> bool {
    slot == parameter
        || matches!(&probe.snapshot.types[slot.0 as usize].kind,
            TypeKind::Union(members) if members.contains(&parameter))
}

/// Pick an absence-capable join for a choice that forwards one of these reads.
pub(in crate::hir::lower) fn choice_carrier(
    probe: &FuncBuilder<'_>,
    choice: NodeId,
) -> Option<HirType> {
    let slot = destination(probe, choice, 0)?;
    let [_, _, Some(left), _, Some(right)] = probe.child_slots::<5>(choice)? else {
        return None;
    };
    [left, right]
        .into_iter()
        .filter_map(|arm| asserted_parameter(probe, probe.through_parentheses(arm)))
        .any(|parameter| holds_parameter(probe, slot, parameter))
        .then(|| probe.represent(slot))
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
    let ty = probe.read_type(assertion)?;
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

/// Read the declared slot before selecting its HIR type. A nullable and a
/// non-null object can have the same pointer representation.
fn destination(probe: &FuncBuilder<'_>, id: NodeId, depth: u8) -> Option<TypeId> {
    if depth > 8 {
        return None;
    }
    let (value, parent) = consumer(probe, id)?;
    match probe.kind_of(parent)? {
        syntax::RETURN_STATEMENT => probe.declared_result_type(probe.enclosing_callable(parent)?),
        syntax::ARROW_FUNCTION if probe.children(parent).last() == Some(&value) => {
            contextual_arrow_parameter(probe, parent).or_else(|| probe.declared_result_type(parent))
        }
        syntax::CONDITIONAL_EXPRESSION if probe.children(parent).first() != Some(&value) => {
            destination(probe, parent, depth + 1)
        }
        syntax::VARIABLE_DECLARATION
            if matches!(
                probe.kind_of(probe.through_parentheses(value)),
                Some(syntax::ARRAY_LITERAL_EXPRESSION | syntax::OBJECT_LITERAL_EXPRESSION)
            ) =>
        {
            let [_, _, annotation, Some(initializer)] = probe.child_slots::<4>(parent)? else {
                return None;
            };
            (initializer == value).then_some(())?;
            probe.read_type(annotation?)
        }
        syntax::ARRAY_LITERAL_EXPRESSION => {
            let container = destination(probe, parent, depth + 1)?;
            if let TypeKind::Tuple(positions) =
                &probe.snapshot.types.get(container.0 as usize)?.kind
            {
                let position = probe
                    .children(parent)
                    .iter()
                    .position(|&child| child == value)?;
                positions.elements.get(position).copied()
            } else {
                array_element(probe, container)
            }
        }
        syntax::PROPERTY_ASSIGNMENT | syntax::SHORTHAND_PROPERTY_ASSIGNMENT => {
            let literal = probe.syntactic_parent(parent)?;
            let record = destination(probe, literal, depth + 1)?;
            probe.literal_field_schema(parent, record)
        }
        syntax::BINARY_EXPRESSION => {
            let [target, _, _] = probe.children(parent)[..] else {
                return None;
            };
            if probe.assigned_value(target) != Some(value) || !probe.discards_result(parent) {
                return None;
            }
            assignment_type(probe, target, depth + 1)
        }
        _ => probe.argument_slot_type(parent, value),
    }
}

fn assignment_type(probe: &FuncBuilder<'_>, target: NodeId, depth: u8) -> Option<TypeId> {
    match probe.kind_of(target)? {
        syntax::IDENTIFIER => {
            let symbol = probe.node(target).symbol?;
            let [declaration] = probe.snapshot.symbols.get(symbol.0 as usize)?.declarations[..]
            else {
                return None;
            };
            let parameter = binding_parameter(probe, declaration)?;
            forwarding_binding(probe, declaration, parameter, depth)?;
            Some(parameter)
        }
        syntax::ELEMENT_ACCESS_EXPRESSION => {
            let array = *probe.children(target).first()?;
            array_element(probe, probe.read_type(array)?)
        }
        _ => None,
    }
}

fn array_element(probe: &FuncBuilder<'_>, container: TypeId) -> Option<TypeId> {
    match probe.snapshot.types.get(container.0 as usize)?.kind {
        TypeKind::Array(element) => Some(element),
        _ => None,
    }
}

fn binding_parameter(probe: &FuncBuilder<'_>, declaration: NodeId) -> Option<TypeId> {
    let [_, _, _, Some(initializer)] = probe.child_slots::<4>(declaration)? else {
        return None;
    };
    asserted_parameter(probe, probe.through_parentheses(initializer))
}

/// An inferred local can hold a forwarded value if all its reads forward
/// it too. This matters for `const saved = xs[i]!; xs[j] = saved`. A local
/// later read as a present payload must still check the assertion.
fn forwarding_binding(
    probe: &FuncBuilder<'_>,
    declaration: NodeId,
    parameter: TypeId,
    depth: u8,
) -> Option<SymbolId> {
    if probe.kind_of(declaration) != Some(syntax::VARIABLE_DECLARATION) {
        return None;
    }
    let [Some(name), _, annotation, _] = probe.child_slots::<4>(declaration)? else {
        return None;
    };
    match annotation {
        Some(annotation) if probe.read_type(annotation) == Some(parameter) => {}
        None if probe.declaration_kind(declaration) == VariableKind::Const => {}
        _ => return None,
    }
    let symbol = probe.node(name).symbol?;
    let owner = probe.enclosing_callable(declaration)?;
    probe
        .snapshot
        .mentions_of(symbol)
        .iter()
        .all(|&read| {
            read == name
                || probe.enclosing_callable(read) == Some(owner)
                    && (probe.assigned_value(read).is_some()
                        || destination(probe, read, depth + 1)
                            .is_some_and(|slot| holds_parameter(probe, slot, parameter)))
        })
        .then_some(symbol)
}

pub(in crate::hir::lower) fn binding_carrier(
    probe: &FuncBuilder<'_>,
    declaration: NodeId,
) -> Option<HirType> {
    let parameter = binding_parameter(probe, declaration)?;
    forwarding_binding(probe, declaration, parameter, 0)?;
    probe.represent(parameter)
}

pub(in crate::hir::lower) fn reads_forwarded_binding(
    probe: &FuncBuilder<'_>,
    symbol: SymbolId,
    id: NodeId,
) -> bool {
    let [declaration] = probe.snapshot.symbols[symbol.0 as usize].declarations[..] else {
        return false;
    };
    probe.kind_of(declaration) == Some(syntax::VARIABLE_DECLARATION)
        && binding_parameter(probe, declaration).is_some_and(|parameter| {
            destination(probe, id, 0).is_some_and(|slot| holds_parameter(probe, slot, parameter))
                && forwarding_binding(probe, declaration, parameter, 0).is_some()
        })
}
