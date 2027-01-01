//! The type a `JSON.parse` call gets from the place it is written into.
//!
//! The checker types every such call `any`, and lets that `any` into a place
//! of any type at all: an annotated variable, a declared result, a parameter,
//! a field, an assertion. The place says what the text is for. [`typed`] finds
//! it for each call and writes it into the snapshot as the call's own type,
//! before anything lowers, so every later pass meets an expression of that
//! type and none has to know where the type came from.
//!
//! A call has a place when its value goes nowhere else on the way there:
//! parentheses, `satisfies`, an assertion to `any` or `unknown`, an arm of a
//! choice. So has one held by a `const` whose every use is written into one
//! same type. Anything else keeps the untyped tree.

use nts_semantic_schema::{
    DeclarationModifiers, MemberKind, NodeId, SemanticSnapshot, SignatureId, SymbolId, TypeId,
    TypeKind, TypeRecord, VariableKind, syntax, walk,
};

use super::super::{Absence, FuncBuilder, LoweringSnapshot, absence_of_member, snapshot_queries};

/// How far out a place is looked for.
const DEPTH: usize = 64;

/// What an expression's value goes into.
struct Place {
    ty: TypeId,
    /// `null` is taken by a `??` or `||` on the way, so it is no mismatch.
    null: bool,
    /// The expressions the value passes through, innermost first, each with
    /// whether that `null` is still in it.
    through: Vec<(NodeId, bool)>,
}

/// Where the walk out from an expression ends.
enum End {
    Place(Place),
    Arrow(Place, ArrowResult),
    /// The declaration of a name with no type of its own, and what the value
    /// passes through unchanged on the way.
    Name(NodeId, Vec<(NodeId, bool)>),
}

/// One call, and what else takes its type with it.
struct Typed {
    call: NodeId,
    place: Place,
    /// A `const`'s declaration, name and uses, where one holds it.
    held: Vec<NodeId>,
    arrow: Option<ArrowResult>,
}

/// An inferred arrow signature and, for an array map, the result allocation
/// whose representation depends on it.
struct ArrowResult {
    callable: NodeId,
    map: Option<(NodeId, TypeId)>,
}

/// `snapshot` with every `JSON.parse` call's place written as its type, or
/// `None` where none has one.
pub(in crate::hir::lower) fn typed(snapshot: &SemanticSnapshot) -> Option<SemanticSnapshot> {
    // Most programs parse nothing, and indexing one is work.
    snapshot
        .nodes
        .iter()
        .any(|node| node.text.as_ref().is_some_and(|text| text == "parse"))
        .then_some(())?;
    let indexed = LoweringSnapshot::new(snapshot);
    let probe = FuncBuilder::probe(&indexed);
    let mut found = Vec::new();
    for at in 0..snapshot.nodes.len() {
        let call = NodeId(u32::try_from(at).ok()?);
        if probe
            .call_site(call)
            .is_some_and(|site| probe.is_json_parse(site.callee))
            && probe.parsed_text(call).is_some()
        {
            found.extend(of_a_call(&probe, call));
        }
    }
    if found.is_empty() {
        return None;
    }
    let mut typed = snapshot.clone();
    write(&mut typed, found);
    Some(typed)
}

fn of_a_call(probe: &FuncBuilder<'_>, call: NodeId) -> Option<Typed> {
    match walk_out(probe, call)? {
        End::Place(place) => Some(Typed {
            call,
            place,
            held: Vec::new(),
            arrow: None,
        }),
        End::Arrow(place, arrow) => Some(Typed {
            call,
            place,
            held: Vec::new(),
            arrow: Some(arrow),
        }),
        End::Name(declaration, through) => {
            let mut held = of_a_name(probe, call, declaration)?;
            held.place.through.extend(through);
            Some(held)
        }
    }
}

/// The call a `const` holds, where every use of the name is written into the
/// same type. One use of any other kind reads the tree itself.
fn of_a_name(probe: &FuncBuilder<'_>, call: NodeId, declaration: NodeId) -> Option<Typed> {
    if probe.variable_kind(declaration) != Some(VariableKind::Const) {
        return None;
    }
    let name = probe.children(declaration).first().copied()?;
    if probe.kind_of(name) != Some(syntax::IDENTIFIER) {
        return None;
    }
    let symbol = probe.node(name).symbol?;
    if exported(probe.snapshot, symbol) {
        return None;
    }
    let mut held = vec![declaration];
    held.extend(
        probe.children(declaration).into_iter().filter(|&child| {
            child == name || probe.kind_of(child).is_some_and(syntax::is_type_node)
        }),
    );
    let mut agreed: Option<Place> = None;
    for &mention in probe.snapshot.mentions_of(symbol) {
        if mention == name || mention == declaration {
            continue;
        }
        if probe.kind_of(mention) != Some(syntax::IDENTIFIER) {
            return None;
        }
        let End::Place(mut place) = walk_out(probe, mention)? else {
            return None;
        };
        held.push(mention);
        match &mut agreed {
            None => agreed = Some(place),
            Some(agreed) if agreed.ty == place.ty && agreed.null == place.null => {
                agreed.through.append(&mut place.through);
            }
            Some(_) => return None,
        }
    }
    let place = agreed?;
    // A name for a primitive is read as one wherever it is used already.
    holds_containers(probe.snapshot, place.ty).then_some(Typed {
        call,
        place,
        held,
        arrow: None,
    })
}

/// Out from `from` to what its value is written into.
fn walk_out(probe: &FuncBuilder<'_>, from: NodeId) -> Option<End> {
    let (mut at, mut null, mut chosen) = (from, false, false);
    let mut through: Vec<(NodeId, bool)> = Vec::new();
    for _ in 0..DEPTH {
        let parent = probe.operand_parent(at)?;
        let children = probe.children(parent);
        match probe.kind_of(parent)? {
            syntax::PARENTHESIZED_EXPRESSION
            | syntax::SATISFIES_EXPRESSION
            | syntax::NON_NULL_EXPRESSION => {}
            syntax::CONDITIONAL_EXPRESSION if children.first() != Some(&at) => chosen = true,
            syntax::BINARY_EXPRESSION
                if matches!(
                    children
                        .get(1)
                        .and_then(|&operator| probe.kind_of(operator)),
                    Some(syntax::BAR_BAR_TOKEN | syntax::QUESTION_QUESTION_TOKEN)
                ) =>
            {
                chosen = true;
                if children.first() == Some(&at) {
                    null = true;
                    for (_, null) in &mut through {
                        *null = true;
                    }
                }
            }
            syntax::AS_EXPRESSION | syntax::TYPE_ASSERTION_EXPRESSION => {
                let ty = *probe.snapshot.node_types.get(&parent)?;
                if says_a_type(probe.snapshot, ty) {
                    return Some(End::Place(Place { ty, null, through }));
                }
            }
            syntax::VARIABLE_DECLARATION if children.last() == Some(&at) => {
                return match written(probe, at) {
                    Some(ty) => Some(End::Place(Place { ty, null, through })),
                    None => (!null && !chosen).then_some(End::Name(parent, through)),
                };
            }
            _ => {
                if let Some((ty, result)) = arrow_result(probe, from, at, parent) {
                    return Some(End::Arrow(Place { ty, null, through }, result));
                }
                let ty = written(probe, at)?;
                if probe.invocation(parent).is_some()
                    && a_library_call(probe, parent)
                    && !holds_containers(probe.snapshot, ty)
                {
                    return None;
                }
                return Some(End::Place(Place { ty, null, through }));
            }
        }
        through.push((parent, false));
        at = parent;
    }
    None
}

fn arrow_result(
    probe: &FuncBuilder<'_>,
    from: NodeId,
    at: NodeId,
    parent: NodeId,
) -> Option<(TypeId, ArrowResult)> {
    let callable = match probe.kind_of(parent)? {
        syntax::RETURN_STATEMENT => probe.enclosing_callable(parent)?,
        syntax::ARROW_FUNCTION => parent,
        _ => return None,
    };
    if probe.kind_of(callable) != Some(syntax::ARROW_FUNCTION)
        || walk::child(probe.snapshot, callable, "type").is_some()
        || probe
            .node(callable)
            .modifiers
            .contains(DeclarationModifiers::ASYNC)
        || !matches!(
            probe
                .snapshot
                .types
                .get(probe.declared_result_type(callable)?.0 as usize)?
                .kind,
            TypeKind::Any
        )
    {
        return None;
    }
    if let Some(ty) = probe.contextual_return_type(callable)
        && says_a_type(probe.snapshot, ty)
    {
        return Some((
            ty,
            ArrowResult {
                callable,
                map: None,
            },
        ));
    }
    // When an `any` body wins inference of Array.map's result, the checked
    // parameter also returns `any`. A parse that is the whole mapping result
    // can instead read directly into the element slot of the written array.
    if callable != parent || probe.through_parentheses(at) != from {
        return None;
    }
    let map = probe.operand_parent(callable)?;
    let site = probe.invocation(map)?;
    let (receiver, member) = probe.member_access_key(site.callee)?;
    if member.public_name() != Some("map")
        || !a_library_call(probe, map)
        || !matches!(
            probe
                .snapshot
                .types
                .get(probe.snapshot.node_types.get(&receiver)?.0 as usize)?
                .kind,
            TypeKind::Array(_)
        )
        || site.arguments(probe).first() != Some(&callable)
    {
        return None;
    }
    let array = written(probe, map)?;
    let TypeKind::Array(element) = probe.snapshot.types.get(array.0 as usize)?.kind else {
        return None;
    };
    says_a_type(probe.snapshot, element).then_some((
        element,
        ArrowResult {
            callable,
            map: Some((map, array)),
        },
    ))
}

/// The one type the position `at` is written in states.
fn written(probe: &FuncBuilder<'_>, at: NodeId) -> Option<TypeId> {
    // A getter has no signature of its own: its result is its annotation's.
    let parent = probe.operand_parent(at)?;
    if probe.kind_of(parent) == Some(syntax::RETURN_STATEMENT)
        && let Some(getter) = probe.enclosing_callable(parent)
        && probe.kind_of(getter) == Some(syntax::GET_ACCESSOR)
    {
        let annotation = walk::child(probe.snapshot, getter, "type")?;
        let ty = *probe.snapshot.node_types.get(&annotation)?;
        return says_a_type(probe.snapshot, ty).then_some(ty);
    }
    match probe.destination_types(at, 0)?.as_slice() {
        [ty] if says_a_type(probe.snapshot, *ty) => Some(*ty),
        _ => None,
    }
}

/// Whether `ty` says what a text must hold: not `any`, `unknown`, `object` or
/// `{}`, and not an absence alone.
fn says_a_type(snapshot: &SemanticSnapshot, ty: TypeId) -> bool {
    match snapshot.types.get(ty.0 as usize).map(|record| &record.kind) {
        None
        | Some(
            TypeKind::Any
            | TypeKind::Unknown
            | TypeKind::Evolving
            | TypeKind::Never
            | TypeKind::Void
            | TypeKind::Undefined
            | TypeKind::Null
            | TypeKind::NonPrimitive
            | TypeKind::Unsupported { .. },
        ) => false,
        Some(TypeKind::Union(members)) => {
            let mut present = members
                .iter()
                .filter(|&&member| absence_of_member(snapshot, member).is_none())
                .peekable();
            present.peek().is_some() && present.all(|&member| says_a_type(snapshot, member))
        }
        Some(TypeKind::Object { properties }) => {
            !properties.is_empty() || snapshot.index_signatures.contains_key(&ty)
        }
        Some(_) => true,
    }
}

/// Whether `ty` is an array or an object of fields, an absence aside: what a
/// parse builds, and a library's own parameter types mostly are not.
fn holds_containers(snapshot: &SemanticSnapshot, ty: TypeId) -> bool {
    match snapshot.types.get(ty.0 as usize).map(|record| &record.kind) {
        Some(TypeKind::Array(_) | TypeKind::Tuple(_)) => true,
        Some(TypeKind::Object { properties }) => {
            snapshot.index_signatures.contains_key(&ty)
                || (!properties.is_empty()
                    && properties
                        .iter()
                        .all(|property| property.kind == MemberKind::Field))
        }
        Some(TypeKind::Union(members)) => {
            let mut present = members
                .iter()
                .filter(|&&member| absence_of_member(snapshot, member).is_none())
                .peekable();
            present.peek().is_some() && present.all(|&member| holds_containers(snapshot, member))
        }
        _ => false,
    }
}

/// Whether `call` calls a declaration with no body the program has: a
/// library's, which converts what it is given by its own rules.
fn a_library_call(probe: &FuncBuilder<'_>, call: NodeId) -> bool {
    let Some(declaration) = probe
        .snapshot
        .call_targets
        .get(&call)
        .and_then(|target| target.callee)
    else {
        return true;
    };
    let file = probe.node(declaration).origin.location.file;
    probe
        .snapshot
        .sources
        .get(file.0 as usize)
        .is_none_or(|source| snapshot_queries::is_a_declaration_path(&source.uri))
}

fn exported(snapshot: &SemanticSnapshot, symbol: SymbolId) -> bool {
    snapshot
        .modules
        .iter()
        .any(|module| module.exports.iter().any(|(_, export)| *export == symbol))
}

fn write(snapshot: &mut SemanticSnapshot, found: Vec<Typed>) {
    let mut through = Vec::new();
    for Typed {
        call,
        place,
        held,
        arrow,
    } in found
    {
        let ty = if place.null {
            or_null(snapshot, place.ty)
        } else {
            place.ty
        };
        snapshot.node_types.insert(call, ty);
        for node in held {
            snapshot.node_types.insert(node, ty);
        }
        if let Some(arrow) = arrow {
            write_arrow_result(snapshot, &arrow, place.ty);
        }
        through.extend(place.through.into_iter().map(|(node, null)| {
            let ty = if null { ty } else { place.ty };
            (node, ty)
        }));
    }
    // A choice whose arms all have a type now is of the place's, and one with
    // an arm that is still `any` stays `any`. Each pass settles one more
    // choice around a choice.
    loop {
        let before = through.len();
        through.retain(|&(node, ty)| {
            if !arms_fit(snapshot, node, ty) {
                return true;
            }
            snapshot.node_types.insert(node, ty);
            false
        });
        if through.len() == before {
            return;
        }
    }
}

fn write_arrow_result(snapshot: &mut SemanticSnapshot, arrow: &ArrowResult, result: TypeId) {
    let Some(&ty) = snapshot.node_types.get(&arrow.callable) else {
        return;
    };
    let TypeKind::Function(signature) = snapshot.types[ty.0 as usize].kind else {
        return;
    };
    let mut signature = snapshot.signatures[signature.0 as usize].clone();
    if signature.return_type != result {
        signature.return_type = result;
        let id = SignatureId(u32::try_from(snapshot.signatures.len()).unwrap_or(u32::MAX));
        snapshot.signatures.push(signature);
        let ty = record(snapshot, TypeKind::Function(id));
        snapshot.node_types.insert(arrow.callable, ty);
        if let Some(declared) = snapshot.declared_signatures.get_mut(&arrow.callable) {
            *declared = id;
        }
    }
    if let Some((call, array)) = arrow.map {
        snapshot.node_types.insert(call, array);
    }
}

/// Whether each expression `node` may answer has a type of its own, and is no
/// absence `ty` leaves out.
fn arms_fit(snapshot: &SemanticSnapshot, node: NodeId, ty: TypeId) -> bool {
    let arms: &[&str] = match snapshot_queries::kind_at(snapshot, node) {
        Some(syntax::CONDITIONAL_EXPRESSION) => &["whenTrue", "whenFalse"],
        Some(syntax::BINARY_EXPRESSION) => &["left", "right"],
        _ => &["expression"],
    };
    arms.iter().all(|arm| {
        let Some(&given) =
            walk::child(snapshot, node, arm).and_then(|arm| snapshot.node_types.get(&arm))
        else {
            return false;
        };
        let opaque = matches!(
            snapshot
                .types
                .get(given.0 as usize)
                .map(|record| &record.kind),
            None | Some(TypeKind::Any | TypeKind::Unknown)
        );
        !opaque
            && absence_of_member(snapshot, given)
                .is_none_or(|absence| admits(snapshot, ty, absence))
    })
}

fn admits(snapshot: &SemanticSnapshot, ty: TypeId, absence: Absence) -> bool {
    match &snapshot.types[ty.0 as usize].kind {
        TypeKind::Union(members) => members
            .iter()
            .any(|&member| absence_of_member(snapshot, member) == Some(absence)),
        _ => absence_of_member(snapshot, ty) == Some(absence),
    }
}

/// `ty | null`.
fn or_null(snapshot: &mut SemanticSnapshot, ty: TypeId) -> TypeId {
    let mut members = match &snapshot.types[ty.0 as usize].kind {
        TypeKind::Union(members) => members.clone(),
        _ => vec![ty],
    };
    if admits(snapshot, ty, Absence::Null) {
        return ty;
    }
    let null = record(snapshot, TypeKind::Null);
    members.push(null);
    record(snapshot, TypeKind::Union(members))
}

/// The type of this kind, made where the checker made none.
fn record(snapshot: &mut SemanticSnapshot, kind: TypeKind) -> TypeId {
    if let Some(at) = snapshot
        .types
        .iter()
        .position(|record| record.kind == kind && record.symbol.is_none())
    {
        return TypeId(u32::try_from(at).unwrap_or(u32::MAX));
    }
    let ty = TypeId(u32::try_from(snapshot.types.len()).unwrap_or(u32::MAX));
    snapshot.types.push(TypeRecord { kind, symbol: None });
    ty
}
