//! A dispatch slot answers in one representation.
//!
//! A virtual call reads a function pointer out of the receiver's table and calls
//! it at the signature its `declared` names (see `dispatch`). TypeScript lets an
//! override **narrow** its result -- `read(): unknown` overridden by
//! `read(): string | undefined` -- and the two are different representations
//! here: an `NtsValue` and an `NtsString *`. With the override in the table as
//! itself, a caller through the root reads sixteen bytes of `NtsValue` out of a
//! function that returned a pointer: deterministic wrong answers on C and LLVM,
//! and `NTS4009` on the JVM, whose descriptors cannot spell the mistake.
//! `tests/programs/a-nullable-virtual-return-keeps-its-absence` and
//! `a-virtual-return-is-erased-with-its-actual-storage` are the witnesses.
//!
//! Every slot has one result representation, [`slot_result`]'s answer: the root
//! declaration's, except that a `void` root has no result to impose. There the
//! slot discards what an override answers, unless a call through a narrower
//! declaration reads it, and then the slot carries it.
//!
//! Each body and each declaration that answers something else is projected to
//! that result under its own parameters. A call names the projection of the
//! declaration it was lowered against, so its arguments stay the ones that
//! declaration takes: overrides may declare fewer parameters than the root or
//! optional extra ones, and the backends' shared entry arity covers the
//! difference (`dispatch` has what they must agree about). The call site then
//! reads the slot's result back at the type its expression has.
//!
//! Interface declarations take their signature from the interface contract,
//! and their adapters project inputs as well as results. The dispatch check
//! owns layout compatibility for covariant record results.
use std::collections::{BTreeMap, BTreeSet};

use rustc_hash::FxHashMap;

use nts_semantic_schema::{GeneratedReason, Origin, SemanticSnapshot, TypeId, TypeKind};

use super::interfaces::{AbiType, abi_type};
use super::{Hierarchy, LoweringSnapshot, MemberKey, MethodAccessor, declaration_shell};
use crate::hir::{
    Absent, Block, Callee, Func, HirType, Op, OpKind, Param, Program, Terminator, ValueId,
};

/// Bridge member slots whose overrides carry a different result.
///
/// **Linear in the program, by construction.** A runtime module has tens of
/// thousands of functions and hundreds of slots, so every lookup goes through
/// one of two indexes built once: function by name (`index`, kept current as
/// bridges are added) and, per slot, each entry with the layouts holding it
/// (`slot_tables`).
#[expect(
    clippy::too_many_lines,
    reason = "plan and install each slot against one result"
)]
pub(super) fn bridge(
    snapshot: &LoweringSnapshot<'_>,
    hierarchy: &Hierarchy,
    program: &mut Program,
) {
    let mut index: FxHashMap<String, usize> = program
        .funcs
        .iter()
        .enumerate()
        .map(|(at, func)| (func.name.clone(), at))
        .collect();
    let mut made = FxHashMap::default();
    adapt_interfaces(snapshot, hierarchy, program, &mut index, &mut made);
    let calls = virtual_calls(program);
    let owners = owners_by_name(hierarchy);
    let tables = slot_tables(program);
    let probe = super::FuncBuilder::probe(snapshot);
    let mut refused_slots = BTreeMap::new();
    // Sorted, so one compiler on one input makes its bridges in one order.
    let mut slots: Vec<_> = hierarchy.slots.iter().collect();
    slots.sort_by_key(|(_, slot)| **slot);
    for ((root, member, raising), &slot) in slots {
        // A field-access family already supplies its own declaration and entries.
        if program.interface_access.contains_selector(slot) {
            continue;
        }
        let Some(owner) = hierarchy.name.get(root) else {
            continue;
        };
        let ordinary = format!("{owner}#{}", member.emitted_name());
        let root_declaration = if *raising {
            format!("{ordinary}{}", super::RAISING_SUFFIX)
        } else {
            ordinary.clone()
        };
        let root_result = member_result(snapshot, *root, member);
        // A root that cannot raise has no raising copy, and one whose body was
        // refused has no function. The slot still answers what it declares.
        let Some(declared) = [&root_declaration, &ordinary]
            .into_iter()
            .find_map(|name| index.get(name))
            .map(|&at| program.funcs[at].return_type.clone())
            .or_else(|| probe.represent_result(root_result?))
        else {
            continue;
        };
        let through = calls.get(&slot).map(Vec::as_slice).unwrap_or_default();
        let empty = BTreeMap::new();
        let table = tables.get(&slot).unwrap_or(&empty);
        let entries = slot_entries(program, table, through);
        let answers = entries
            .iter()
            .filter_map(|name| index.get(name))
            .map(|&at| &program.funcs[at].return_type);
        let reads = through
            .iter()
            .map(|&(at, value)| &program.funcs[at].value(value).ty);
        let Some(returns) = slot_result(snapshot, hierarchy, &declared, answers, reads)
            // An interface's entries answer its contract by now, and what they
            // discarded is not there to carry.
            .filter(|returns| *returns == declared || !hierarchy.faces.contains(root))
        else {
            let why = format!("a call needs the result discarded by `{root_declaration}`");
            refuse_result_slot(program, &mut refused_slots, slot, &root_declaration, why);
            continue;
        };
        let mut bridges = FxHashMap::default();
        for name in &entries {
            let Some(&at) = index.get(name) else { continue };
            let func = &program.funcs[at];
            if !differs(&func.return_type, &returns) {
                continue;
            }
            let result = entry_result(snapshot, &owners, name, member);
            // A `void` root states nothing about what its overrides answer, and
            // `slot_result` chose a representation each of them converts to.
            if declared != HirType::Void
                && !super::interfaces::converts_result(
                    snapshot,
                    hierarchy,
                    &func.return_type,
                    &returns,
                    result,
                    root_result,
                )
            {
                let why = format!(
                    "the result of `{name}` cannot be represented in the slot of `{root_declaration}`",
                );
                refuse_result_slot(program, &mut refused_slots, slot, &root_declaration, why);
                break;
            }
            let projection = Projection {
                params: func.params.clone(),
                returns: returns.clone(),
                arguments: (0..func.params.len()).map(Argument::Pass).collect(),
                result_absent: result_absent(snapshot, result, &func.return_type),
            };
            let bridge_name = if returns == HirType::Erased {
                format!("{name}@erased")
            } else {
                format!("{name}@{owner}")
            };
            let bridge = intern_projection(
                snapshot,
                program,
                &mut index,
                &mut made,
                at,
                &projection,
                bridge_name,
            );
            for &layout in table.get(name).into_iter().flatten() {
                program.layouts[layout].methods[slot as usize] = Some(bridge.clone());
            }
            bridges.insert(name.as_str(), bridge);
        }
        let absent = result_absent(snapshot, root_result, &returns);
        for &(at, value) in through {
            retarget(program, &index, &bridges, (at, value), &returns, absent);
        }
    }
    refuse_slot_calls(program, &refused_slots);
}

/// The representation a slot answers in, or `None` where a call reads a result
/// that has none.
///
/// The root declaration's, where it declares a result: every override's is
/// assignable to it. A `void` root accepts any override and reads nothing, so
/// its slot discards. A call through a narrower declaration can still read what
/// that one answers, and then the slot carries it: in the representation the
/// answers convert to, where one of them is that, and erased otherwise. A body
/// that answers nothing is never reached by such a call, so what its bridge
/// returns there is never read.
fn slot_result<'a>(
    snapshot: &SemanticSnapshot,
    hierarchy: &Hierarchy,
    declared: &HirType,
    answers: impl Iterator<Item = &'a HirType>,
    reads: impl Iterator<Item = &'a HirType>,
) -> Option<HirType> {
    let answers_something = |ty: &&HirType| !matches!(ty, HirType::Void | HirType::Never);
    let reads: Vec<_> = reads.filter(answers_something).collect();
    if *declared != HirType::Void || reads.is_empty() {
        return Some(declared.clone());
    }
    let mut carried: Vec<&HirType> = Vec::new();
    for ty in answers.filter(answers_something).chain(reads) {
        if !carried.contains(&ty) {
            carried.push(ty);
        }
    }
    let holds = |to: &HirType| {
        carried
            .iter()
            .all(|from| super::interfaces::converts(snapshot, hierarchy, from, to))
    };
    carried
        .iter()
        .copied()
        .find(|to| holds(to))
        .cloned()
        .or_else(|| holds(&HirType::Erased).then_some(HirType::Erased))
}

/// Whether an entry answering `ty` needs a bridge into a slot answering
/// `returns`. Two object pointers are one representation, whose layouts
/// `dispatch::check` compares.
fn differs(ty: &HirType, returns: &HirType) -> bool {
    if *returns == HirType::Void {
        return !matches!(ty, HirType::Void | HirType::Never);
    }
    ty != returns
        && (matches!(ty, HirType::Erased | HirType::Void | HirType::Never)
            || *returns == HirType::Erased)
}

/// What a slot's tables hold and what its calls take their signatures from, in
/// name order: a call's declaration is in no table where every class below it
/// overrides the member.
fn slot_entries(
    program: &Program,
    table: &BTreeMap<String, Vec<usize>>,
    through: &[(usize, ValueId)],
) -> BTreeSet<String> {
    let declared =
        through
            .iter()
            .filter_map(|&(at, value)| match &program.funcs[at].value(value).kind {
                OpKind::Call {
                    callee: Callee::Virtual { declared, .. },
                    ..
                } => Some(declared.clone()),
                _ => None,
            });
    table.keys().cloned().chain(declared).collect()
}

fn refuse_result_slot(
    program: &mut Program,
    refused_slots: &mut BTreeMap<u32, String>,
    slot: u32,
    declaration: &str,
    why: String,
) {
    let name = format!("{declaration}@result-refused");
    program
        .uncompiled
        .push(crate::hir::Uncompiled::refused(name.clone(), why));
    refused_slots.insert(slot, name);
}

/// Every `Callee::Virtual` call in the program, by slot.
fn virtual_calls(program: &Program) -> FxHashMap<u32, Vec<(usize, ValueId)>> {
    let mut calls: FxHashMap<u32, Vec<(usize, ValueId)>> = FxHashMap::default();
    for (at, func) in program.funcs.iter().enumerate() {
        for block in &func.blocks {
            for &value in &block.ops {
                if let OpKind::Call {
                    callee: Callee::Virtual { slot, .. },
                    ..
                } = &func.value(value).kind
                {
                    calls.entry(*slot).or_default().push((at, value));
                }
            }
        }
    }
    calls
}

/// Each slot's entries, in name order, each with the layouts whose table holds
/// it there: one pass over the tables.
fn slot_tables(program: &Program) -> FxHashMap<u32, BTreeMap<String, Vec<usize>>> {
    let mut tables: FxHashMap<u32, BTreeMap<String, Vec<usize>>> = FxHashMap::default();
    for (at, layout) in program.layouts.iter().enumerate() {
        for (slot, entry) in layout.methods.iter().enumerate() {
            let (Some(entry), Ok(slot)) = (entry, u32::try_from(slot)) else {
                continue;
            };
            tables
                .entry(slot)
                .or_default()
                .entry(entry.clone())
                .or_default()
                .push(at);
        }
    }
    tables
}

/// One slot's calling convention, independent of the body it reaches.
#[derive(Debug)]
struct Projection {
    params: Vec<Param>,
    returns: HirType,
    arguments: Vec<Argument>,
    result_absent: Absent,
}

/// Every target argument is explicit. Missing inputs are values, never an
/// identity inferred by zipping unequal parameter lists.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Argument {
    Pass(usize),
    Erase { input: usize, absent: Absent },
    Undefined,
}

impl Projection {
    fn is_identity(&self, target: &Func) -> bool {
        target.params.len() <= self.params.len()
            && self.arguments.len() == target.params.len()
            && self
                .arguments
                .iter()
                .enumerate()
                .all(|(at, argument)| *argument == Argument::Pass(at))
            && if self.returns == HirType::Void {
                matches!(target.return_type, HirType::Void | HirType::Never)
            } else {
                projected_result(
                    ValueId(0),
                    &target.return_type,
                    &self.returns,
                    self.result_absent,
                )
                .is_none()
            }
    }
}

/// Both return-only bridges and structural adapters use this body builder.
/// It introduces only widening conversions licensed before table construction.
fn projected_bridge(name: String, target: &Func, projection: &Projection) -> Func {
    let origin = Origin::generated(target.origin.location, GeneratedReason::AbiProjection);
    // A `Param` op *is* the signature in this IR, and value `i` is parameter `i`.
    let mut values: Vec<Op> = projection
        .params
        .iter()
        .enumerate()
        .map(|(at, param)| Op {
            kind: OpKind::Param(u32::try_from(at).unwrap_or(u32::MAX)),
            ty: param.ty.clone(),
            origin: origin.clone(),
        })
        .collect();
    let push = |values: &mut Vec<Op>, kind: OpKind, ty: HirType| {
        values.push(Op {
            kind,
            ty,
            origin: origin.clone(),
        });
        ValueId(u32::try_from(values.len() - 1).unwrap_or(u32::MAX))
    };
    let args = projected_arguments(&mut values, &origin, projection);
    let answered = push(
        &mut values,
        OpKind::Call {
            callee: Callee::Direct(target.name.clone()),
            args,
            frame: None,
        },
        target.return_type.clone(),
    );
    let answer = if projection.returns == HirType::Void {
        None
    } else {
        Some(
            projected_result(
                answered,
                &target.return_type,
                &projection.returns,
                projection.result_absent,
            )
            .map_or(answered, |kind| {
                push(&mut values, kind, projection.returns.clone())
            }),
        )
    };
    let ops = (projection.params.len()..values.len())
        .map(|at| ValueId(u32::try_from(at).unwrap_or(u32::MAX)))
        .collect();
    Func {
        name,
        params: projection.params.clone(),
        return_type: projection.returns.clone(),
        values,
        blocks: vec![Block {
            params: Vec::new(),
            ops,
            terminator: Terminator::Return(answer),
        }],
        origin,
        exported: false,
        raises: target.raises,
        initializes_receiver: false,
        abstract_declaration: false,
        async_result: None,
        frame: None,
        obligations: Vec::new(),
        exact: rustc_hash::FxHashMap::default(),
        written_return: None,
        result_absent: crate::hir::Absent::Impossible,
        validation: None,
        written_return_elements: Vec::new(),
    }
}

/// Convert a signature result after its semantic contract has licensed the
/// conversion. Compatible reference layouts pass through unchanged.
fn projected_result(
    value: ValueId,
    from: &HirType,
    to: &HirType,
    absent: Absent,
) -> Option<OpKind> {
    match (from, to) {
        (from, to) if from == to => None,
        (HirType::Void | HirType::Never, _) => Some(crate::hir::zero_of(to)),
        (_, HirType::Erased) => Some(OpKind::Erase {
            value,
            absent,
            slots: Absent::Impossible,
        }),
        (HirType::Erased, _) => Some(OpKind::unerase(value)),
        _ => None,
    }
}

fn projected_arguments(
    values: &mut Vec<Op>,
    origin: &Origin,
    projection: &Projection,
) -> Vec<ValueId> {
    projection
        .arguments
        .iter()
        .map(|argument| {
            let kind = match *argument {
                Argument::Pass(input) => return ValueId(u32::try_from(input).unwrap_or(u32::MAX)),
                Argument::Erase { input, absent } => OpKind::Erase {
                    value: ValueId(u32::try_from(input).unwrap_or(u32::MAX)),
                    absent,
                    slots: Absent::Impossible,
                },
                Argument::Undefined => OpKind::ConstUndefined,
            };
            values.push(Op {
                kind,
                ty: HirType::Erased,
                origin: origin.clone(),
            });
            ValueId(u32::try_from(values.len() - 1).unwrap_or(u32::MAX))
        })
        .collect()
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct AdapterKey {
    target: String,
    params: Vec<AbiType>,
    returns: AbiType,
    arguments: Vec<Argument>,
    result_absent: Absent,
}

impl AdapterKey {
    fn of(snapshot: &SemanticSnapshot, target: &Func, projection: &Projection) -> Self {
        Self {
            target: target.name.clone(),
            params: projection
                .params
                .iter()
                .skip(1)
                .map(|param| abi_type(snapshot, &param.ty))
                .collect(),
            returns: abi_type(snapshot, &projection.returns),
            // Only conversions the body performs distinguish projections.
            // A class return bridge and an interface adapter with unchanged
            // inputs must share one body, whatever their source slot.
            arguments: projection.arguments.iter().skip(1).copied().collect(),
            result_absent: if projection.returns == HirType::Erased
                && target.return_type != HirType::Erased
            {
                projection.result_absent
            } else {
                Absent::Impossible
            },
        }
    }
}

/// Class and interface slots share adapters by their complete conversion plan.
/// Joining input facts keeps specialization valid for every contributing slot.
fn intern_projection(
    snapshot: &SemanticSnapshot,
    program: &mut Program,
    index: &mut FxHashMap<String, usize>,
    made: &mut FxHashMap<AdapterKey, String>,
    target: usize,
    projection: &Projection,
    name: String,
) -> String {
    let key = AdapterKey::of(snapshot, &program.funcs[target], projection);
    if let Some(bridge) = made.get(&key) {
        let at = index[bridge];
        for (param, face) in program.funcs[at].params.iter_mut().zip(&projection.params) {
            param.known = param.known.join(face.known);
        }
        return bridge.clone();
    }
    let name = if index.contains_key(&name) {
        format!("{name}${}", program.funcs.len())
    } else {
        name
    };
    let body = &program.funcs[target];
    let bridge = if body.abstract_declaration {
        // Nothing to forward to: the projection of a signature is a signature.
        let mut shell = declaration_shell(body, &name, projection.params[0].ty.clone());
        shell.params.clone_from(&projection.params);
        shell.return_type = projection.returns.clone();
        shell
    } else {
        projected_bridge(name.clone(), body, projection)
    };
    if !body.abstract_declaration && projection.is_identity(body) {
        program
            .identity_projections
            .insert(name.clone(), program.funcs[target].name.clone());
    }
    index.insert(name.clone(), program.funcs.len());
    program.funcs.push(bridge);
    made.insert(key, name.clone());
    name
}

/// Replace interface entries with the interface's complete calling convention.
/// Class slots and direct calls retain their own signatures; an inherited body
/// is resolved by the table, so a subclass override receives its own adapter.
fn adapt_interfaces(
    snapshot: &LoweringSnapshot<'_>,
    hierarchy: &Hierarchy,
    program: &mut Program,
    index: &mut FxHashMap<String, usize>,
    made: &mut FxHashMap<AdapterKey, String>,
) {
    let owners = owners_by_name(hierarchy);
    let tables = slot_tables(program);
    let mut slots: Vec<_> = hierarchy
        .slots
        .iter()
        .filter(|((root, _, _), slot)| {
            hierarchy.faces.contains(root) && !program.interface_access.contains_selector(**slot)
        })
        .collect();
    slots.sort_by_key(|(_, slot)| **slot);
    let probe = super::FuncBuilder::probe(snapshot);
    let mut refused_slots = BTreeMap::new();
    for ((root, member, raising), slot) in slots {
        let Some(owner) = hierarchy.name.get(root) else {
            continue;
        };
        let declared = format!(
            "{owner}#{}{}",
            member.emitted_name(),
            if *raising { super::RAISING_SUFFIX } else { "" }
        );
        let Some(&declaration) = index.get(&declared) else {
            continue;
        };
        let Some(table) = tables.get(slot) else {
            continue;
        };
        let Some(property) = super::interfaces::property(snapshot, *root, &member.key) else {
            continue;
        };
        let Some(contract) = super::interfaces::contract(&probe, property) else {
            continue;
        };
        for (name, holders) in table {
            let Some(&at) = index.get(name) else { continue };
            let target = &program.funcs[at];
            let through = &program.funcs[declaration];
            if target.abstract_declaration || same_signature(through, target) {
                continue;
            }
            let tail = super::interfaces::target_optional_tail(
                &probe,
                member,
                target,
                through.params.len(),
            );
            let Some(projection) = interface_projection(
                snapshot,
                hierarchy,
                through,
                target,
                &contract,
                entry_result(snapshot, &owners, name, member),
                tail.as_ref(),
            ) else {
                if target.params.len() > through.params.len() {
                    let refused =
                        refuse_optional_projection(program, index, holders, *slot, name, owner);
                    refused_slots.entry(*slot).or_insert(refused);
                }
                continue;
            };
            let bridge = intern_projection(
                snapshot,
                program,
                index,
                made,
                at,
                &projection,
                format!("{name}@{owner}"),
            );
            for &layout in holders {
                program.layouts[layout].methods[*slot as usize] = Some(bridge.clone());
            }
        }
    }
    // A missing virtual entry alone is NOT a caller dependency. Convert only
    // these rejected slots to the named missing callee so existing direct-call
    // cascade and module-statement excision handle the refusal before emission.
    refuse_slot_calls(program, &refused_slots);
}

fn refuse_optional_projection(
    program: &mut Program,
    index: &FxHashMap<String, usize>,
    holders: &[usize],
    slot: u32,
    target: &str,
    owner: &str,
) -> String {
    let mut name = format!("{target}@{owner}@optional-tail-refused");
    while index.contains_key(&name) {
        name.push('$');
    }
    for &layout in holders {
        program.layouts[layout].methods[slot as usize] = Some(name.clone());
    }
    program.uncompiled.push(crate::hir::Uncompiled::refused(name.clone(), format!(
        "the optional tail of `{target}` has no matching owned written implementation contract for `{owner}`"
    )));
    name
}

fn refuse_slot_calls(program: &mut Program, refused: &BTreeMap<u32, String>) {
    if refused.is_empty() {
        return;
    }
    for func in &mut program.funcs {
        for block in &func.blocks {
            for value in &block.ops {
                if let OpKind::Call { callee, .. } = &mut func.values[value.0 as usize].kind
                    && let Callee::Virtual { slot, .. } = callee
                    && let Some(name) = refused.get(slot)
                {
                    *callee = Callee::Direct(name.clone());
                }
            }
        }
    }
}

fn same_signature(through: &Func, target: &Func) -> bool {
    through.return_type == target.return_type
        && through.params.len() == target.params.len()
        && through
            .params
            .iter()
            .zip(&target.params)
            .skip(1)
            .all(|(one, other)| one.ty == other.ty)
}

fn interface_projection(
    snapshot: &SemanticSnapshot,
    hierarchy: &Hierarchy,
    through: &Func,
    target: &Func,
    contract: &super::interfaces::Contract,
    result: Option<TypeId>,
    tail: Option<&super::interfaces::OptionalTail>,
) -> Option<Projection> {
    if target.params.is_empty()
        || (target.params.len() > through.params.len()
            && tail.is_none_or(|tail| !tail.matches(target, through.params.len())))
        || !target
            .params
            .iter()
            .zip(&through.params)
            .skip(1)
            .all(|(target, through)| {
                super::interfaces::converts(snapshot, hierarchy, &through.ty, &target.ty)
            })
        || !super::interfaces::converts_result(
            snapshot,
            hierarchy,
            &target.return_type,
            &through.return_type,
            result,
            Some(contract.result),
        )
    {
        return None;
    }
    let mut params = through.params.clone();
    params[0] = target.params[0].clone();
    for param in params.iter_mut().skip(1) {
        // Facts remain valid across shared faces only after joining them at
        // reuse above. Retaining the first face alone would narrow unsafely;
        // discarding every face would prevent body parameter specialization.
        param.written = None;
        param.shape = crate::hir::ParamShape::Ordinary;
    }
    let arguments = target
        .params
        .iter()
        .enumerate()
        .map(|(at, target)| {
            let Some(through) = params.get(at) else {
                return Argument::Undefined;
            };
            if target.ty != HirType::Erased || through.ty == HirType::Erased {
                Argument::Pass(at)
            } else {
                let absent = at
                    .checked_sub(1)
                    .and_then(|at| contract.sources.get(at))
                    .map_or(Absent::Impossible, |ty| {
                        super::absent_of_result(snapshot, *ty)
                    });
                Argument::Erase { input: at, absent }
            }
        })
        .collect();
    Some(Projection {
        params,
        returns: through.return_type.clone(),
        arguments,
        result_absent: result_absent(snapshot, result, &target.return_type),
    })
}

/// Enter the slot at its result, and project that back to the call site's type.
///
/// The call keeps its arguments and takes its signature from the projection of
/// the declaration it was lowered against. It keeps its value id by moving: the
/// call goes to a fresh id and the old one becomes the conversion of it, so
/// every use of the old id reads the value it always did.
fn retarget(
    program: &mut Program,
    index: &FxHashMap<String, usize>,
    bridges: &FxHashMap<&str, String>,
    (at, value): (usize, ValueId),
    returns: &HirType,
    absent: Absent,
) {
    let func = &mut program.funcs[at];
    let moved = ValueId(u32::try_from(func.values.len()).unwrap_or(u32::MAX));
    let op = &mut func.values[value.0 as usize];
    let OpKind::Call {
        callee: Callee::Virtual { declared, .. },
        ..
    } = &mut op.kind
    else {
        return;
    };
    // A declaration whose body was refused refuses this caller by name.
    if !index.contains_key(declared.as_str()) {
        return;
    }
    if let Some(bridge) = bridges.get(declared.as_str()) {
        declared.clone_from(bridge);
    }
    if matches!(op.ty, HirType::Void | HirType::Never) {
        op.ty = returns.clone();
        return;
    }
    let Some(kind) = projected_result(moved, returns, &op.ty, absent) else {
        return;
    };
    let mut call = op.clone();
    call.ty = returns.clone();
    op.kind = kind;
    func.values.push(call);
    for block in &mut func.blocks {
        if let Some(position) = block.ops.iter().position(|op| *op == value) {
            block.ops.insert(position, moved);
            break;
        }
    }
}

/// Each class's instance types, by the name its functions are spelled with.
fn owners_by_name(hierarchy: &Hierarchy) -> FxHashMap<&str, Vec<TypeId>> {
    let mut owners: FxHashMap<&str, Vec<TypeId>> = FxHashMap::default();
    for (ty, name) in &hierarchy.name {
        owners.entry(name.as_str()).or_default().push(*ty);
    }
    for types in owners.values_mut() {
        types.sort_by_key(|ty| ty.0);
    }
    owners
}

/// What a null pointer `entry` returns means, from the checker's type for its
/// member: the same rule `closure_result_absent` applies to a closure's
/// signature, asked of a method's.
fn result_absent(snapshot: &SemanticSnapshot, result: Option<TypeId>, returns: &HirType) -> Absent {
    if !crate::hir::tags::payload_is_a_reference(returns) {
        return Absent::Impossible;
    }
    result.map_or(Absent::Impossible, |result| {
        super::absent_of_result(snapshot, result)
    })
}

fn entry_result(
    snapshot: &SemanticSnapshot,
    owners: &FxHashMap<&str, Vec<TypeId>>,
    entry: &str,
    member: &MemberKey,
) -> Option<TypeId> {
    let (owner, _) = entry.split_once('#')?;
    owners
        .get(owner)
        .into_iter()
        .flatten()
        .find_map(|ty| member_result(snapshot, *ty, member))
}

/// The checker's result type for `member` of `owner`: a getter's property type,
/// or a method's signature's return.
fn member_result(snapshot: &SemanticSnapshot, owner: TypeId, member: &MemberKey) -> Option<TypeId> {
    let TypeKind::Object { properties } = &snapshot.types.get(owner.0 as usize)?.kind else {
        return None;
    };
    let property = properties
        .iter()
        .find(|property| property.name == member.key)?;
    match member.accessor {
        MethodAccessor::Get => Some(property.ty),
        MethodAccessor::Method => super::interfaces::signature(snapshot, property.ty)
            .map(|signature| signature.return_type),
        MethodAccessor::Set => None,
    }
}

#[cfg(test)]
mod optional_tail_tests;
