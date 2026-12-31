//! Native safety checks for explicit source assertions.
//!
//! A checker narrowing has already tested its value. An `as` has not: both
//! paths may read the same payload, but only the assertion needs to establish
//! the licence first. The plan is shared with synchronous-effect analysis.

use super::{
    Absent, BinOp, ClassTest, Diagnostic, FuncBuilder, HirType, ManagedType, NodeId, OpKind,
    TypeId, ValueId, syntax,
};
use crate::hir::tags;

pub(super) mod forwarded;
mod literals;

#[derive(Debug, Clone)]
enum Check {
    Primitive {
        target: HirType,
        tag: u32,
    },
    Class(TypeId),
    Present,
    Literals {
        target: HirType,
        members: Vec<nts_semantic_schema::LiteralValue>,
    },
    LiteralBudget,
}

/// The check an assertion needs before its payload is read.
///
/// A forwarded generic value can keep its existing carrier. Otherwise `x!`
/// is checked where its target is a reference: after it the program
/// trusts the pointer, folds its own `=== null` guards away and dereferences
/// it, so a null that got through is a crash rather than a JavaScript answer.
/// A scalar target has no pointer to trust, so it stays the type-only claim it
/// is in JavaScript, and `claimed_reads` reads it as its consumer takes it:
/// `digits().at(99)! + 1` is NaN, as node's `undefined + 1` is,
/// `typeof m.get(k)!` asks the tag, and `return digits().at(99)!` declines.
fn check(probe: &FuncBuilder<'_>, id: NodeId) -> Option<Check> {
    if probe.kind_of(id) == Some(syntax::NON_NULL_EXPRESSION) {
        return probe
            .type_of(id)
            .is_some_and(|target| {
                target.is_managed() || matches!(target, HirType::NativePointer(_))
            })
            .then_some(Check::Present);
    }
    if probe.kind_of(id) != Some(syntax::AS_EXPRESSION) {
        return None;
    }
    let target = probe.type_of(id)?;
    let source = *probe.children(id).first()?;
    // The assertion's *source* decides whether this is an erased boundary.
    // Recovery of an earlier Erase may remove a representation round trip,
    // but cannot remove the membership obligation of `unknown as 64`.
    if probe.type_of(source) == Some(HirType::Erased) {
        let ty = *probe.snapshot.node_types.get(&id)?;
        match literals::members(probe.snapshot, ty) {
            Ok(Some(members)) => return Some(Check::Literals { target, members }),
            Err(()) => return Some(Check::LiteralBudget),
            Ok(None) => {}
        }
    }
    let tag = match &target {
        HirType::Bool => tags::BOOLEAN,
        HirType::BigInt => tags::BIGINT,
        HirType::Float { bits: 64 } => tags::NUMBER,
        HirType::Managed(ManagedType::String) => tags::STRING,
        HirType::Managed(ManagedType::Symbol) => tags::SYMBOL,
        HirType::Managed(ManagedType::Object(class)) if is_nominal_class(probe, *class) => {
            return Some(Check::Class(*class));
        }
        _ => return None,
    };
    Some(Check::Primitive { target, tag })
}

/// Admission after lowering may retain an erased-to-primitive assertion's
/// checked target, rather than stripping back to its unchecked source type.
/// This reads the same plan as `lower`; it creates no optimizer fact.
pub(super) fn checks_erased_primitive(
    probe: &FuncBuilder<'_>,
    id: NodeId,
    target: &HirType,
) -> bool {
    let Some(source) = probe.children(id).first().copied() else {
        return false;
    };
    probe.type_of(source) == Some(HirType::Erased)
        && matches!(check(probe, id),
            Some(Check::Primitive { target: checked, .. } | Check::Literals { target: checked, .. })
                if checked == *target)
}

pub(super) fn is_nominal_class(probe: &FuncBuilder<'_>, ty: TypeId) -> bool {
    probe
        .snapshot
        .types
        .get(ty.0 as usize)
        .and_then(|record| record.symbol)
        .and_then(|symbol| probe.snapshot.symbols.get(symbol.0 as usize))
        .is_some_and(|record| {
            record.declarations.iter().any(|declaration| {
                probe
                    .kind_of(*declaration)
                    .is_some_and(super::declares_a_class)
            })
        })
        || crate::hir::is_provided_error_type(ty)
        || probe
            .name_of_type(ty)
            .is_some_and(crate::hir::builtin::is_error)
}

/// The same checks that lowering emits, before any payload is read.
/// This is conservative when a contextual copy later proves the operand.
pub(super) fn can_throw(probe: &FuncBuilder<'_>, id: NodeId) -> bool {
    // A typed parse throws `SyntaxError` and `TypeError` (`json_parse`).
    if super::json_parse::typed_parse(probe, id).is_some() {
        return true;
    }
    let Some(inner) = probe.children(id).first().copied() else {
        return false;
    };
    match check(probe, id) {
        Some(Check::Literals { .. } | Check::LiteralBudget) => true,
        Some(Check::Primitive { target, .. }) => {
            probe.type_of(inner) != Some(target) || removes_absence(probe, inner, id)
        }
        Some(Check::Class(class)) => {
            probe.type_of(inner) != Some(HirType::Managed(ManagedType::Object(class)))
                || removes_absence(probe, inner, id)
        }
        // Asked of what the operand can produce (`read_type`), not of how the
        // checker narrowed it: `node.value!` after `node.value = "x"` reads a
        // getter that can still answer null.
        Some(Check::Present) => {
            probe.type_of(inner).is_some_and(|ty| ty == HirType::Erased)
                || probe
                    .read_type(inner)
                    .is_some_and(|ty| probe.admits_absence(ty))
        }
        None => false,
    }
}

fn removes_absence(probe: &FuncBuilder<'_>, source: NodeId, target: NodeId) -> bool {
    let allowed = probe.absences_of(target).unwrap_or_default();
    probe
        .absences_of(source)
        .unwrap_or_default()
        .iter()
        .any(|tag| !allowed.contains(tag))
}

pub(super) fn lower(
    builder: &mut FuncBuilder<'_>,
    id: NodeId,
    value: ValueId,
) -> Result<ValueId, Diagnostic> {
    if builder.kind_of(id) == Some(syntax::SATISFIES_EXPRESSION) {
        return Ok(value);
    }
    let source = builder.children(id).first().copied().unwrap_or(id);
    if builder.kind_of(id) == Some(syntax::NON_NULL_EXPRESSION)
        && let Some(parameter) = forwarded::parameter(builder, id)
        && let Some(carrier) = builder.represent(parameter)
    {
        // An optional read may carry a tag beyond what fits in T's storage.
        // Leave it intact until a slot or an operation actually needs a
        // concrete representation.
        if builder.values[value.0 as usize].ty == HirType::Erased {
            return Ok(value);
        }
        return builder.coerce(value, &carrier, source);
    }
    let plan = check(builder, id);
    if let Some(erased) = widen_to_erased(builder, id, source, value, plan.as_ref()) {
        return erased;
    }
    ensure_erasable(builder, id, value, plan.as_ref())?;
    // A membership check belongs to the cast itself. An access that follows
    // it must not delay its failure until after an index or RHS side effect.
    let deferred = !matches!(plan, Some(Check::Literals { .. } | Check::LiteralBudget))
        && super::access::defer_presence(builder, id, value);
    let mut allowed = builder.absences_of(id).unwrap_or_default();
    if deferred {
        // A null receiver is rejected by the access after its index/RHS has
        // run. Keep establishing the representation of every present value.
        allowed.extend([tags::NULL, tags::UNDEFINED]);
    }
    let target = match &plan {
        Some(Check::Primitive { target, .. }) => Some(target.clone()),
        Some(Check::Class(class)) => Some(HirType::Managed(ManagedType::Object(*class))),
        _ => None,
    };
    if let Some(target) = target
        && let Some(recovered) =
            recover_matching(builder, id, source, value, &target, &allowed, deferred)
    {
        return recovered;
    }
    match plan {
        Some(Check::LiteralBudget) => {
            return Err(builder.unsupported(
                id,
                "a literal assertion whose membership exceeds the checked type-graph budget",
            ));
        }
        Some(Check::Literals { target, members }) => {
            return literals::lower(builder, id, value, target, members, &allowed);
        }
        Some(Check::Primitive { target, tag }) => {
            let origin = builder.origin(id);
            let erased = builder.coerce(value, &HirType::Erased, source)?;
            let matches = tag_matches(builder, id, erased, tag);
            let mismatch = disallowed(builder, id, erased, matches, &allowed);
            reject_when(
                builder,
                id,
                mismatch,
                "TypeError",
                "The asserted native representation does not match the value",
            )?;
            return Ok(builder.push(OpKind::unerase(erased), target, origin));
        }
        Some(Check::Class(class)) => {
            let target = HirType::Managed(ManagedType::Object(class));
            builder.materialize(id, &target)?;
            let origin = builder.origin(id);
            let erased = builder.coerce(value, &HirType::Erased, source)?;
            let matches = builder.push(
                OpKind::InstanceOf {
                    value: erased,
                    classes: builder.classes_under(class),
                    test: ClassTest::Class,
                },
                HirType::Bool,
                origin.clone(),
            );
            let mismatch = disallowed(builder, id, erased, matches, &allowed);
            reject_when(
                builder,
                id,
                mismatch,
                "TypeError",
                "The asserted native class does not match the value",
            )?;
            return Ok(builder.push(OpKind::unerase(erased), target, origin));
        }
        Some(Check::Present) if !deferred && can_throw(builder, id) => {
            if let Some(absent) = builder.absence_of(id, value) {
                reject_when(
                    builder,
                    id,
                    absent,
                    "TypeError",
                    "A non-null assertion received null or undefined",
                )?;
            }
        }
        _ => {}
    }
    // A scalar `x!` over an erased value is the type-only claim it is in
    // JavaScript, read as its consumer takes it (`claimed_reads`).
    if builder.kind_of(id) == Some(syntax::NON_NULL_EXPRESSION) {
        return super::claimed_reads::narrowed(builder, id, value);
    }
    builder.narrowed(id, value)
}

/// Widening to unknown keeps the runtime type available for any later cast.
fn widen_to_erased(
    builder: &mut FuncBuilder<'_>,
    id: NodeId,
    source: NodeId,
    value: ValueId,
    plan: Option<&Check>,
) -> Option<Result<ValueId, Diagnostic>> {
    if builder.type_of(id) != Some(HirType::Erased)
        || matches!(plan, Some(Check::Literals { .. } | Check::LiteralBudget))
    {
        return None;
    }
    if actual_is_unerasable(builder, value) {
        return Some(Err(builder.unsupported(
            id,
            "an assertion to unknown from a value with no erased representation",
        )));
    }
    Some(builder.coerce(value, &HirType::Erased, source))
}

fn recover_matching(
    builder: &mut FuncBuilder<'_>,
    id: NodeId,
    source: NodeId,
    value: ValueId,
    target: &HirType,
    allowed: &[u32],
    deferred: bool,
) -> Option<Result<ValueId, Diagnostic>> {
    // Recover only an existing representation, never the assertion's claim.
    // This also removes a proved erasure round trip before any guard or ABI
    // conversion is emitted. Absence remains a separate proof obligation.
    let (concrete, absent) = match builder.values[value.0 as usize].kind {
        OpKind::Erase { value, absent, .. } => (
            value,
            match absent {
                Absent::Impossible => None,
                Absent::Null => Some(tags::NULL),
                Absent::Undefined => Some(tags::UNDEFINED),
            },
        ),
        _ => (value, None),
    };
    let have = &builder.values[concrete.0 as usize].ty;
    let compatible = *have == *target
        || matches!((have, target),
        (HirType::Managed(ManagedType::Object(from)), HirType::Managed(ManagedType::Object(to)))
            if builder.descends_from(*from, *to));
    if !compatible {
        return None;
    }
    // **A placeholder is not a claim.** `null as unknown as Fiber` -- React's
    // fiber before it renders one, the expression form of `let x!: T` -- asserts
    // presence of the null constant itself, a check that could only fail. Node
    // evaluates it to `null`, so it is the null pointer, which a reference
    // holds; checking it threw at module init and ended every native React
    // program. A value that *may* be absent stays checked: the compiler
    // trusts the asserted type from here on, reading through it and folding
    // `=== null` by it, so an unchecked absence would be a crash at the read.
    let placeholder = matches!(builder.values[concrete.0 as usize].kind, OpKind::ConstNull)
        && matches!(target, HirType::Managed(_) | HirType::NativePointer(_));
    Some((|| {
        let needs_presence = !deferred
            && !placeholder
            && if concrete == value {
                removes_absence(builder, source, id)
            } else {
                absent.is_some_and(|tag| !allowed.contains(&tag))
            };
        if needs_presence && let Some(absent) = builder.absence_of(id, concrete) {
            reject_when(
                builder,
                id,
                absent,
                "TypeError",
                "The asserted native representation requires a present value",
            )?;
        }
        builder.coerce(concrete, target, id)
    })())
}

pub(super) fn disallowed(
    builder: &mut FuncBuilder<'_>,
    id: NodeId,
    value: ValueId,
    mut matches: ValueId,
    allowed: &[u32],
) -> ValueId {
    let origin = builder.origin(id);
    for tag in allowed {
        let absent = tag_matches(builder, id, value, *tag);
        matches = builder.push(
            OpKind::Binary {
                op: BinOp::BitOr,
                lhs: matches,
                rhs: absent,
            },
            HirType::Bool,
            origin.clone(),
        );
    }
    builder.push(
        OpKind::Unary {
            op: super::UnOp::Not,
            operand: matches,
        },
        HirType::Bool,
        origin,
    )
}

/// A concrete slot can read the intersection's payload, if its layout is
/// the payload's layout. A slot of T also accepts T's own absences.
pub(super) fn read_forwarded_parameter(
    builder: &mut FuncBuilder<'_>,
    id: NodeId,
    source: NodeId,
    value: ValueId,
    want: &HirType,
) -> Option<Result<ValueId, Diagnostic>> {
    let parameter = forwarded::parameter(builder, source)?;
    let usage = if builder.represent(parameter).as_ref() == Some(want) {
        let parts = builder.parts_of(parameter);
        PayloadUse::ParameterSlot {
            null: parts.null,
            undefined: parts.undefined,
        }
    } else if forwarded::payload(builder, source).as_ref() == Some(want) {
        PayloadUse::ConcreteSlot
    } else {
        return None;
    };
    Some(read_payload(builder, id, value, want.clone(), usage))
}

#[derive(Clone, Copy)]
pub(super) enum PayloadUse {
    /// The declared type already supplies the payload's contract.
    ParameterSlot {
        null: bool,
        undefined: bool,
    },
    ConcreteSlot,
    /// A field a key chose at run time: its value was every field's together,
    /// and it holds the absences its own type names.
    Field {
        null: bool,
        undefined: bool,
    },
    /// JavaScript throws on an absent operand.
    Operation,
    /// The access guard checks absence after evaluating the key or arguments.
    DeferredReceiver,
}

/// The one checked projection of a generic carrier. A receiver may defer its
/// absence check until its index or arguments have been evaluated.
pub(super) fn read_payload(
    builder: &mut FuncBuilder<'_>,
    id: NodeId,
    value: ValueId,
    want: HirType,
    usage: PayloadUse,
) -> Result<ValueId, Diagnostic> {
    if matches!(usage, PayloadUse::Operation)
        && let Some(absent) = builder.absence_of(id, value)
    {
        reject_when(
            builder,
            id,
            absent,
            "TypeError",
            "The value has no present payload",
        )?;
    }
    if builder.values[value.0 as usize].ty != HirType::Erased {
        return Ok(value);
    }
    if let PayloadUse::ParameterSlot { null, undefined } = usage {
        for (excluded, tag) in [(!null, tags::NULL), (!undefined, tags::UNDEFINED)] {
            if excluded {
                let absent = tag_matches(builder, id, value, tag);
                decline_when(
                    builder,
                    id,
                    absent,
                    "The native slot cannot hold this absent value",
                );
            }
        }
    } else {
        let tag = tags::of_registered_with(&want, |face| builder.is_a_signature(face))
            .ok_or_else(|| builder.unrepresentable(id, "a generic payload"))?;
        let matches = tag_matches(builder, id, value, tag);
        let allowed: &[u32] = match usage {
            PayloadUse::DeferredReceiver
            | PayloadUse::Field {
                null: true,
                undefined: true,
            } => &[tags::NULL, tags::UNDEFINED],
            PayloadUse::Field { null: true, .. } => &[tags::NULL],
            PayloadUse::Field {
                undefined: true, ..
            } => &[tags::UNDEFINED],
            _ => &[],
        };
        let wrong = disallowed(builder, id, value, matches, allowed);
        decline_when(
            builder,
            id,
            wrong,
            "The value has no matching native payload",
        );
    }
    builder.read_narrowed_representation(id, value, want)
}

pub(super) fn present_payload(
    builder: &mut FuncBuilder<'_>,
    id: NodeId,
    value: ValueId,
) -> Result<ValueId, Diagnostic> {
    match forwarded::payload(builder, id) {
        Some(want) => read_payload(builder, id, value, want, PayloadUse::Operation),
        None => Ok(value),
    }
}

fn tag_matches(builder: &mut FuncBuilder<'_>, id: NodeId, value: ValueId, tag: u32) -> ValueId {
    let origin = builder.origin(id);
    let unsigned = HirType::Int {
        bits: 32,
        signed: false,
    };
    let found = builder.push(OpKind::TagOf { value }, unsigned.clone(), origin.clone());
    let wanted = builder.push(OpKind::ConstInt(i128::from(tag)), unsigned, origin.clone());
    builder.push(
        OpKind::Binary {
            op: BinOp::Eq,
            lhs: found,
            rhs: wanted,
        },
        HirType::Bool,
        origin,
    )
}

fn actual_is_unerasable(builder: &FuncBuilder<'_>, value: ValueId) -> bool {
    let ty = &builder.values[value.0 as usize].ty;
    ty != &HirType::Erased && !super::erasable(ty)
}

/// A getter read the checker narrowed by assignment, dereferenced where it
/// stands: checked first, since that narrowing tested nothing.
///
/// After `div.nodeValue = "x"` the checker types `div.nodeValue` as `string`,
/// but the getter answers what it answers -- an element's `nodeValue` is null
/// whatever is assigned. JavaScript then throws a `TypeError` reading
/// `div.nodeValue.length`; trusting the narrowing read through a null pointer.
/// Only a dereference is checked: an absence question about the read (`+`,
/// `=== null`, `??`) is answered from its declaration (`read_type`) instead,
/// and gives JavaScript's answer rather than a throw.
pub(super) fn dereferenced_getter_read(
    builder: &mut FuncBuilder<'_>,
    id: NodeId,
    value: ValueId,
) -> Result<ValueId, Diagnostic> {
    if !getter_read_can_throw(builder, id) {
        return Ok(value);
    }
    if super::access::defer_presence(builder, id, value) {
        return Ok(value);
    }
    if let Some(absent) = builder.absence_of(id, value) {
        reject_when(
            builder,
            id,
            absent,
            "TypeError",
            "A getter the program had assigned to answered null or undefined, and its result was dereferenced",
        )?;
    }
    Ok(value)
}

/// Whether [`dereferenced_getter_read`] checks the read at `id`: one fact for
/// lowering and for the effect analysis that decides who can catch it.
pub(super) fn getter_read_can_throw(probe: &FuncBuilder<'_>, id: NodeId) -> bool {
    probe.kind_of(id) == Some(syntax::PROPERTY_ACCESS_EXPRESSION)
        && probe.dereferenced(id)
        && probe.narrowed_past_absence(id)
}

/// A native safety failure is a checked `TypeError` where the program can
/// handle it. At an unhandled entry, decline the case by name rather than
/// presenting an added native assertion failure as JavaScript's result.
fn reject_when(
    builder: &mut FuncBuilder<'_>,
    id: NodeId,
    condition: ValueId,
    class: &str,
    message: &str,
) -> Result<(), Diagnostic> {
    if builder.raises
        || builder.a_handler_in_this_function_would_catch()
        || builder.async_result.is_some()
    {
        return builder.refuse_when(id, condition, class, message);
    }
    decline_when(builder, id, condition, message);
    Ok(())
}

/// Where `condition` holds, decline the case by name (`nts: refused:`): the
/// input broke a promise the program made -- a native assertion, a `!`, an
/// index signature's type -- and no answer this program can give is
/// JavaScript's. Never a `TypeError`, which a handler could catch where
/// JavaScript threw nothing.
pub(super) fn decline_when(
    builder: &mut FuncBuilder<'_>,
    id: NodeId,
    condition: ValueId,
    message: &str,
) {
    let rejected = builder.new_block();
    let accepted = builder.new_block();
    builder.terminate(super::super::Terminator::Branch {
        cond: condition,
        then_target: rejected,
        then_args: Vec::new(),
        else_target: accepted,
        else_args: Vec::new(),
    });
    builder.switch_to(rejected);
    // A native stop is not a JavaScript completion. Running source cleanup
    // could print out of order, throw into a catch, or return past this stop.
    let origin = builder.origin(id);
    let reason = builder.push(
        OpKind::ConstString(message.to_owned().into()),
        HirType::Managed(ManagedType::String),
        origin.clone(),
    );
    builder.runtime_call("nts_assertion_failed", vec![reason], HirType::Void, origin);
    builder.terminate(super::super::Terminator::Unreachable);
    builder.switch_to(accepted);
}

fn ensure_erasable(
    builder: &FuncBuilder<'_>,
    id: NodeId,
    value: ValueId,
    plan: Option<&Check>,
) -> Result<(), Diagnostic> {
    // Only a check that reads the value's tag needs it erased. A non-null
    // assertion tests the value's own absence -- for a host handle, a pointer
    // compared with NULL -- and a handle has no erased form to refuse over
    // (blockers/a-non-null-assertion-on-a-host-handle-is-refused).
    if matches!(
        plan,
        Some(Check::Primitive { .. } | Check::Class(_) | Check::Literals { .. })
    ) && actual_is_unerasable(builder, value)
    {
        return Err(builder.unsupported(
            id,
            "a checked assertion from a value with no erased representation",
        ));
    }
    Ok(())
}
