//! Functions that were refused, where module evaluation holds one as a value.
//!
//! The rule is `docs/language/boundaries.md`, "A refused statement at module
//! scope". A function that makes a refused function is refused with it. Module
//! evaluation is not one body but many statements, and one that only holds the
//! function (`const api = { f, g }`, `table.set("g", g)`) needs nothing that is
//! missing: it is kept, and the function stops the program by name where it is
//! called ([`guard`]).
//!
//! A statement that hands the function to code that may call it is kept in an
//! executable's entry module, whose evaluation is what the program is for. In
//! any other module it is lost as a call of the function is, because a stop
//! there would end every program that imports the module.
//!
//! A function nothing holds is lost too, so a program pays for the stops of the
//! functions it can still reach and for no others.

use std::collections::BTreeMap;

use rustc_hash::{FxHashMap, FxHashSet};

use super::{
    Callee, Func, HirType, Layout, ManagedType, Op, OpKind, Program, Terminator, TypeId, ValueId,
    carried_source, has_a_closure_body, lower, operands_of, refused, unset_bindings,
};

/// What is still known of each function whose body was refused, for its stop.
#[derive(Debug, Clone, Default)]
pub(super) struct Refused {
    /// The signature of each body the cascade dropped.
    signatures: FxHashMap<String, Func>,
    /// The signature layout that each function's class extends where one of them
    /// is made, for the bodies refused while they were lowered.
    pub(super) bases: FxHashMap<String, TypeId>,
}

/// Who uses each value, over the operations blocks still hold.
#[derive(Default)]
pub(super) struct Uses {
    of: FxHashMap<ValueId, Vec<ValueId>>,
    /// The block parameters a value arrives in.
    joins: FxHashMap<ValueId, Vec<ValueId>>,
    reads: FxHashMap<u32, Vec<ValueId>>,
}

impl Uses {
    pub(super) fn collect(func: &Func) -> Self {
        let mut uses = Self::default();
        for block in &func.blocks {
            for &value in &block.ops {
                uses.note(value, func.value(value));
            }
            let arriving = match &block.terminator {
                Terminator::Jump { target, args } => vec![(target, args)],
                Terminator::Branch {
                    then_target,
                    then_args,
                    else_target,
                    else_args,
                    ..
                } => vec![(then_target, then_args), (else_target, else_args)],
                Terminator::Return(_) | Terminator::Unreachable | Terminator::FellThrough => {
                    Vec::new()
                }
            };
            for (target, args) in arriving {
                let params = &func.blocks[target.0 as usize].params;
                for (arg, param) in args.iter().zip(params) {
                    uses.joins.entry(*arg).or_default().push(*param);
                }
            }
        }
        uses
    }

    fn note(&mut self, value: ValueId, op: &Op) {
        if let OpKind::GlobalGet(global) = op.kind {
            self.reads.entry(global).or_default().push(value);
        }
        for operand in operands_of(&op.kind) {
            self.of.entry(operand).or_default().push(value);
        }
    }

    /// The operations that read `value`.
    pub(super) fn of(&self, value: ValueId) -> &[ValueId] {
        self.of.get(&value).map_or(&[], Vec::as_slice)
    }

    /// The reads of a module binding.
    pub(super) fn reads(&self, global: u32) -> &[ValueId] {
        self.reads.get(&global).map_or(&[], Vec::as_slice)
    }
}

/// What becomes of one refused function's value in module evaluation.
#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct Fate {
    /// Whether something still holds it.
    pub(super) held: bool,
    /// The operations evaluation loses with it.
    pub(super) lost: Vec<ValueId>,
    /// The bindings it is kept in.
    pub(super) bindings: Vec<u32>,
}

/// Follow `value`, a refused function, through the values and the bindings that
/// carry it to what module evaluation does with it. `stops` answers whether the
/// program may stop at an operation.
///
/// A binding evaluation never reads keeps nothing: only functions could read
/// it, and each is refused for it as for any binding evaluation does not assign.
pub(super) fn fate(func: &Func, uses: &Uses, value: ValueId, stops: impl Fn(&Op) -> bool) -> Fate {
    let mut fate = Fate::default();
    let mut seen = FxHashSet::default();
    let mut carrying = vec![value];
    while let Some(at) = carrying.pop() {
        if !seen.insert(at) {
            continue;
        }
        if let Some(joins) = uses.joins.get(&at) {
            // What decides between it and another value cannot be cut.
            fate.held = true;
            carrying.extend(joins);
        }
        for &user in uses.of(at) {
            let op = func.value(user);
            match &op.kind {
                // What it captured, stored into it while it is made.
                OpKind::FieldSet { object, value, .. } if *object == at && *value != at => {}
                OpKind::GlobalSet { global, .. } => {
                    let reads = uses.reads(*global);
                    if reads.is_empty() {
                        fate.lost.push(user);
                    } else {
                        fate.held = true;
                        fate.bindings.push(*global);
                        carrying.extend(reads);
                    }
                }
                kind if carried_source(kind) == Some(at) => carrying.push(user),
                _ if may_call(func, op) && !stops(op) => fate.lost.push(user),
                _ => fate.held = true,
            }
        }
    }
    fate
}

/// Whether an operation given a function may call it. The runtime calls one
/// only where it is handed the slot to call it through.
fn may_call(func: &Func, op: &Op) -> bool {
    match &op.kind {
        OpKind::Call {
            callee: Callee::External(_),
            args,
            ..
        } => args
            .iter()
            .any(|arg| matches!(func.value(*arg).kind, OpKind::DispatchSlot(_))),
        OpKind::Call { .. } | OpKind::PromiseSubscribe { .. } => true,
        _ => false,
    }
}

/// Whether the program may stop at an operation of its module evaluation: only
/// an executable's evaluation is the whole of what it runs, and only its entry
/// modules are what it is for.
pub(super) fn may_stop_at(lowered: &lower::Lowered, op: &Op) -> bool {
    unset_bindings::runs_alone(lowered) && lowered.entry_sources.contains(&op.origin.location.file)
}

/// The class of the function an operation makes, if it makes one.
pub(super) fn made(op: &Op) -> Option<TypeId> {
    match (&op.kind, &op.ty) {
        (
            OpKind::ClosureStatic | OpKind::ObjectNew { .. },
            HirType::Managed(ManagedType::Object(ty)),
        ) if has_a_closure_body(*ty) => Some(*ty),
        _ => None,
    }
}

/// The refused functions module evaluation still has, each by the name of the
/// method it lost.
#[derive(Debug, Default)]
pub(super) struct Held {
    /// The functions something holds, where evaluation makes them.
    pub(super) kept: FxHashSet<ValueId>,
    /// The operations evaluation loses, a function nothing holds among them.
    pub(super) lost: FxHashMap<ValueId, String>,
    /// The bindings one is kept in.
    pub(super) bindings: FxHashSet<u32>,
}

impl Held {
    /// `refused` is every function class with a method that is gone, with that
    /// method's name.
    pub(super) fn of(lowered: &lower::Lowered, refused: &FxHashMap<TypeId, String>) -> Self {
        let mut held = Self::default();
        let init = lowered
            .program
            .funcs
            .iter()
            .find(|func| func.name == lower::MODULE_INIT);
        let Some(func) = init.filter(|_| !refused.is_empty()) else {
            return held;
        };
        let made: Vec<(ValueId, &String)> = func
            .blocks
            .iter()
            .flat_map(|block| &block.ops)
            .filter_map(|&value| Some((value, refused.get(&made(func.value(value))?)?)))
            .collect();
        if made.is_empty() {
            return held;
        }
        let uses = Uses::collect(func);
        for (value, method) in made {
            let fate = fate(func, &uses, value, |op| may_stop_at(lowered, op));
            held.lost
                .extend(fate.lost.into_iter().map(|lost| (lost, method.clone())));
            held.bindings.extend(fate.bindings);
            if fate.held {
                held.kept.insert(value);
            } else {
                held.lost.insert(value, method.clone());
            }
        }
        held
    }
}

/// Refuse the functions `lost` makes in module evaluation: each captured a value
/// evaluation lost, for the reason beside it, and is held all the same.
pub(super) fn refuse(lowered: &mut lower::Lowered, lost: Vec<(ValueId, String)>) {
    let Some(at) = lowered
        .program
        .funcs
        .iter()
        .position(|func| func.name == lower::MODULE_INIT)
    else {
        return;
    };
    for (value, reason) in lost {
        let op = lowered.program.funcs[at].value(value);
        let location = op.origin.location;
        let Some(layout) = made(op).and_then(|ty| {
            let mut layouts = lowered.program.layouts.iter();
            layouts.find(|layout| layout.types.contains(&ty))
        }) else {
            continue;
        };
        let body = format!("{}#call", layout.name);
        let gone: FxHashSet<String> = layout.methods.values().cloned().collect();
        let why = format!("it uses a value module evaluation lost: {reason}");
        lowered.diagnostics.push(nts_diagnostics::Diagnostic::error(
            "NTS1003",
            format!("`{body}` cannot be compiled because {why}"),
            location,
        ));
        lowered
            .program
            .uncompiled
            .push(super::Uncompiled::refused(body, why));
        drop_bodies(lowered, &gone);
    }
}

/// Take the bodies of `gone` out of the program, keeping the signature of each
/// that is a function's: what holds the function still calls it there.
pub(super) fn drop_bodies(lowered: &mut lower::Lowered, gone: &FxHashSet<String>) {
    for func in &lowered.program.funcs {
        if let Some(receiver) = func.params.first()
            && let HirType::Managed(ManagedType::Object(ty)) = receiver.ty
            && has_a_closure_body(ty)
            && gone.contains(&func.name)
        {
            let signature = lower::declaration_shell(func, &func.name, receiver.ty.clone());
            let signatures = &mut lowered.refused_functions.signatures;
            signatures.insert(func.name.clone(), signature);
        }
    }
    let funcs = &mut lowered.program.funcs;
    funcs.retain(|func| !gone.contains(&func.name));
}

/// Call a stop where an entry module's evaluation calls a refused function's
/// body by its name, which nothing defines.
/// Answers whether there was one.
pub(super) fn stop_direct_calls(lowered: &mut lower::Lowered, present: &FxHashSet<String>) -> bool {
    let Some(at) = lowered
        .program
        .funcs
        .iter()
        .position(|func| func.name == lower::MODULE_INIT)
    else {
        return false;
    };
    let func = &lowered.program.funcs[at];
    let calls: Vec<(ValueId, String)> = func
        .blocks
        .iter()
        .flat_map(|block| &block.ops)
        .filter_map(|&value| {
            let name = refused::missing_callee(func, value, present)?;
            let class = refused::closure_of(&lowered.program, name)?;
            may_stop_at(lowered, func.value(value)).then(|| {
                (
                    value,
                    refused::why_not_called(&lowered.program, class, name),
                )
            })
        })
        .collect();
    let stopped = !calls.is_empty();
    for (value, message) in calls {
        let name = refused::fresh_name(&lowered.program, "call");
        let stop = refused::stopped_call(&lowered.program.funcs[at], value, &name, message);
        lowered.program.funcs.push(stop);
        if let OpKind::Call { callee, .. } =
            &mut lowered.program.funcs[at].values[value.0 as usize].kind
        {
            *callee = Callee::Direct(name);
        }
    }
    stopped
}

/// Fill the slots of each refused function that something still makes: module
/// evaluation, which holds one where a function would be refused with it.
pub(super) fn guard(program: &mut Program, refused: &Refused) {
    if program.uncompiled.is_empty() {
        return;
    }
    let made: FxHashSet<TypeId> = program
        .funcs
        .iter()
        .flat_map(|func| {
            let placed = func.blocks.iter().flat_map(|block| &block.ops);
            placed.filter_map(|&value| made(func.value(value)))
        })
        .collect();
    for layout in &mut program.layouts {
        if layout.types.iter().any(|ty| made.contains(ty))
            && let Some(base) = refused.bases.get(&layout.name)
        {
            layout.base = Some(*base);
        }
    }
    let by_name: FxHashMap<&str, usize> = program
        .funcs
        .iter()
        .enumerate()
        .map(|(at, func)| (func.name.as_str(), at))
        .collect();
    let layouts = super::fields::LayoutIndex::build(program);
    let mut stops: Vec<(usize, Vec<u32>, Func)> = Vec::new();
    for (at, layout) in program.layouts.iter().enumerate() {
        let Some(&receiver) = layout.types.iter().find(|ty| made.contains(ty)) else {
            continue;
        };
        for (method, slots) in lost_entries(program, layout, &by_name) {
            let contract = refused
                .signatures
                .get(&method)
                .or_else(|| inherited(program, &layouts, &by_name, layout, *slots.first()?));
            let receiver = HirType::Managed(ManagedType::Object(receiver));
            stops.push((
                at,
                slots,
                stop_for(program, layout, &method, contract, receiver),
            ));
        }
    }
    for (at, slots, stop) in stops {
        for slot in slots {
            program.layouts[at].methods.insert(slot, stop.name.clone());
        }
        program.funcs.push(stop);
    }
}

/// The entries of a function's class that nothing defines, with their slots. A
/// class with no table at all lost every entry.
fn lost_entries(
    program: &Program,
    layout: &Layout,
    by_name: &FxHashMap<&str, usize>,
) -> BTreeMap<String, Vec<u32>> {
    let mut entries: BTreeMap<String, Vec<u32>> = BTreeMap::new();
    if layout.methods.is_empty() {
        for (slot, entry) in [
            (program.closure_slot, "call"),
            (program.erased_call_slot, "erased_call"),
        ] {
            if let Some(slot) = slot {
                entries.insert(format!("{}#{entry}", layout.name), vec![slot]);
            }
        }
        return entries;
    }
    for (&slot, method) in &layout.methods {
        if !by_name.contains_key(method.as_str()) {
            entries.entry(method.clone()).or_default().push(slot);
        }
    }
    entries
}

/// What `slot` of a function's class is called with: as the signature it extends
/// declares, or as any function's uniform entry, which all have one signature.
fn inherited<'a>(
    program: &'a Program,
    layouts: &super::fields::LayoutIndex,
    by_name: &FxHashMap<&str, usize>,
    layout: &Layout,
    slot: u32,
) -> Option<&'a Func> {
    let declared = |layout: &Layout| {
        let at = by_name.get(layout.methods.get(&slot)?.as_str())?;
        Some(&program.funcs[*at])
    };
    let signature = layout.base.and_then(|base| layouts.of_class(base));
    if let Some(func) = signature.and_then(|at| declared(&program.layouts[at])) {
        return Some(func);
    }
    let uniform = program.uniform_call_slots().any(|uniform| uniform == slot);
    let mut others = program.layouts.iter().filter(|_| uniform);
    others.find_map(declared)
}

/// The stop for `method` of a function's class. With no contract, no call in the
/// program names its signature, and it takes the function alone.
fn stop_for(
    program: &Program,
    layout: &Layout,
    method: &str,
    contract: Option<&Func>,
    receiver: HirType,
) -> Func {
    let message = refused::why_not_called(program, layout, method);
    let name = format!("nts$refused${method}");
    if let Some(contract) = contract {
        return refused::stopped_entry(name, contract, receiver, message);
    }
    let origin = program.funcs[0].origin.clone();
    let receiver = refused::param("this", receiver, &origin);
    refused::stopped(name, vec![receiver], HirType::Void, message, &origin)
}
