//! Presence at reads of arrays made empty and grown only by appends. The
//! contents graph supplies the payload from the writers of those arrays.

use rustc_hash::{FxHashMap, FxHashSet};

use crate::hir::{
    BlockId, Callee, Func, HirType, ManagedType, OpKind, Program, Terminator, ValueId, bounds,
    flow, holes, loops, lower, slot_effects, verify,
};

type Site = (usize, ValueId);
type Globals = FxHashMap<u32, ValueId>;

#[derive(Default)]
pub(in crate::hir) struct Presence(FxHashSet<Site>);

impl Presence {
    pub(in crate::hir) fn holds(&self, function: usize, read: ValueId) -> bool {
        self.0.contains(&(function, read))
    }

    pub(in crate::hir) fn of(program: &Program) -> Self {
        let init = program
            .funcs
            .iter()
            .position(|func| func.name == lower::MODULE_INIT);
        let globals = init.map_or_else(Globals::default, |init| module_arrays(program, init));
        let site = |function: usize, func: &Func, value: ValueId| {
            if let Some(init) = init
                && let OpKind::GlobalGet(global) = func.value(value).kind
            {
                return globals.get(&global).map(|&array| (init, array));
            }
            empty_array(func, value).then_some((function, value))
        };
        let closed = closed_arrays(program, &site, &globals);
        if closed.is_empty() {
            return Self::default();
        }

        let during_init = init
            .filter(|_| !globals.is_empty())
            .and_then(|init| reachable_during_init(program, init));
        let whole = flow::Whole {
            growable: true,
            ..flow::Whole::default()
        };
        let caps = FxHashMap::default();
        let written = flow::Written::default();
        let analysis = |func: &Func| {
            flow::analyze_with(
                func,
                &flow::Context {
                    params: &[],
                    caps: &caps,
                    param_lengths: &[],
                    whole: &whole,
                    written: &written,
                },
            )
        };
        let published =
            init.filter(|_| during_init.is_some())
                .map_or_else(FxHashMap::default, |init| {
                    let func = &program.funcs[init];
                    let arrays: FxHashMap<_, _> = globals
                        .values()
                        .copied()
                        .filter(|&array| closed.contains(&(init, array)))
                        .map(|array| (array, 0.0))
                        .collect();
                    if arrays.is_empty() {
                        return FxHashMap::default();
                    }
                    let push = |kind: &OpKind| {
                        let (owner, array) = site(init, func, loops::pushed_array(kind)?)?;
                        (owner == init).then_some(array)
                    };
                    minimum_on_return(func, &analysis(func), arrays, push)
                        .into_iter()
                        .map(|(array, length)| ((init, array), length))
                        .collect()
                });

        let mut present = FxHashSet::default();
        for (function, func) in program.funcs.iter().enumerate() {
            let local = |value: ValueId| {
                let (owner, array) = site(function, func, value)?;
                // Only a local SSA allocation has a usable length during
                // evaluation. The global may still be uninitialized or short.
                (owner == function && array == value && closed.contains(&(owner, array)))
                    .then_some(array)
            };
            let named_array = |value: ValueId| {
                local(value).map(|array| (function, array)).or_else(|| {
                    if during_init
                        .as_ref()
                        .is_some_and(|seen| seen.contains(&function))
                    {
                        return None;
                    }
                    let array = site(function, func, value)?;
                    published.contains_key(&array).then_some(array)
                })
            };
            if !placed(func).any(|id| {
                matches!(func.value(id).kind, OpKind::ArrayGet { array, .. } if named_array(array).is_some())
            }) {
                continue;
            }
            let analysis = analysis(func);
            prove_reads(func, &analysis, &published, local, named_array, |id| {
                present.insert((function, id));
            });
        }
        Self(present)
    }
}

fn prove_reads(
    func: &Func,
    analysis: &flow::Analysis,
    published: &FxHashMap<Site, f64>,
    local: impl Fn(ValueId) -> Option<ValueId>,
    named_array: impl Fn(ValueId) -> Option<Site>,
    mut present: impl FnMut(ValueId),
) {
    let push = |kind: &OpKind| local(loops::pushed_array(kind)?);
    let lengths = loops::least_lengths_for(
        func,
        analysis,
        placed(func).filter_map(&local).map(|array| (array, 0.0)),
        push,
    );
    lengths.walk(|block, entry| {
        let guards: FxHashSet<_> = analysis
            .strict_bounds(block)
            .iter()
            .filter_map(|&(index, bound)| {
                let OpKind::Length(receiver) = func.value(bounds::widened_from(func, bound)).kind
                else {
                    return None;
                };
                Some((index, named_array(receiver)?))
            })
            .collect();
        let mut appended = FxHashMap::<_, f64>::default();
        for &id in &func.blocks[block.0 as usize].ops {
            let kind = &func.value(id).kind;
            if let Some(array) = push(kind) {
                *appended.entry(array).or_default() += 1.0;
            }
            if let OpKind::ArrayGet { array, index, .. } = *kind
                && let Some(site) = named_array(array)
                && let Some(facts) = bounds::slot_index(analysis, block, index)
            {
                let length = published.get(&site).copied().unwrap_or_else(|| {
                    entry[&site.1] + appended.get(&site.1).copied().unwrap_or(0.0)
                });
                // The guard names the same allocation. Appending can
                // only make an earlier observed length a lower bound.
                if facts.hi < length || guards.contains(&(index, site)) {
                    present(id);
                }
            }
        }
    });
}

fn placed(func: &Func) -> impl Iterator<Item = ValueId> + '_ {
    func.blocks
        .iter()
        .flat_map(|block| block.ops.iter().copied())
}

fn empty_array(func: &Func, value: ValueId) -> bool {
    // At length zero even an allocation with the holes fill has no holes.
    matches!(
        func.value(value),
        crate::hir::Op {
            kind: OpKind::ArrayNew { length, .. },
            ty: HirType::Managed(ManagedType::Array(_)),
            ..
        } if holes::constant_length(func, *length) == Some(0)
    )
}

/// One eager, private module binding, assigned exactly once in the
/// initializer's entry block. Reads of any other binding have unknown origins.
fn module_arrays(program: &Program, init: usize) -> Globals {
    let func = &program.funcs[init];
    let Some(entry) = func.blocks.first() else {
        return Globals::default();
    };
    if func
        .blocks
        .iter()
        .any(|block| block.terminator.successors().contains(&BlockId(0)))
    {
        return Globals::default();
    }
    let exported = program.external_globals();
    let mut globals: Globals = entry
        .ops
        .iter()
        .filter_map(|&id| {
            if let OpKind::GlobalSet { global, value } = func.value(id).kind
                && let Some(slot) = program.globals.get(global as usize)
                && slot.constant
                && slot.deferred
                && !exported.contains(&global)
                && empty_array(func, value)
            {
                Some((global, value))
            } else {
                None
            }
        })
        .collect();
    if globals.is_empty() {
        return globals;
    }
    // A reference loaded in the entry block before the store cannot name its
    // fresh allocation, even if a later push of the loaded value dominates
    // the return. Elsewhere the entry's store has already run.
    let mut assigned = FxHashSet::default();
    for &id in &entry.ops {
        match func.value(id).kind {
            OpKind::GlobalSet { global, .. } if globals.contains_key(&global) => {
                assigned.insert(global);
            }
            OpKind::GlobalGet(global) if !assigned.contains(&global) => {
                globals.remove(&global);
            }
            _ => {}
        }
    }
    let mut seen = FxHashSet::default();
    for func in &program.funcs {
        for id in placed(func) {
            if let OpKind::GlobalSet { global, .. } = func.value(id).kind
                && globals.contains_key(&global)
                && !seen.insert(global)
            {
                globals.remove(&global);
            }
        }
    }
    globals
}

fn closed_arrays(
    program: &Program,
    site: &impl Fn(usize, &Func, ValueId) -> Option<Site>,
    globals: &Globals,
) -> FxHashSet<Site> {
    let mut read: FxHashSet<_> = program
        .funcs
        .iter()
        .enumerate()
        .flat_map(|(function, func)| {
            placed(func).filter_map(move |id| {
                let OpKind::ArrayGet { array, .. } = func.value(id).kind else {
                    return None;
                };
                site(function, func, array)
            })
        })
        .collect();
    if read.is_empty() {
        return read;
    }
    for (function, func) in program.funcs.iter().enumerate() {
        for block in &func.blocks {
            for &id in &block.ops {
                let kind = &func.value(id).kind;
                let push = loops::pushed_array(kind);
                verify::reads(kind).each(|operand| {
                    let Some(array) = site(function, func, operand) else {
                        return;
                    };
                    match *kind {
                        OpKind::ArrayGet {
                            array: receiver,
                            index,
                            ..
                        } if operand == receiver && operand != index => {}
                        OpKind::Length(receiver)
                        | OpKind::Retain(receiver)
                        | OpKind::Release(receiver)
                            if receiver == operand => {}
                        OpKind::GlobalSet { global, value }
                            if array == (function, value)
                                && globals.get(&global) == Some(&value) => {}
                        _ if push == Some(operand) => {}
                        _ => {
                            read.remove(&array);
                        }
                    }
                });
            }
            for operand in verify::terminator_operands(&block.terminator) {
                if let Some(array) = site(function, func, operand) {
                    read.remove(&array);
                }
            }
        }
    }
    read
}

/// A caller after module evaluation can rely on what every normal return of
/// the initializer wrote. Also count any pushes in the return block itself.
fn minimum_on_return(
    func: &Func,
    analysis: &flow::Analysis,
    arrays: FxHashMap<ValueId, f64>,
    push: impl Fn(&OpKind) -> Option<ValueId>,
) -> FxHashMap<ValueId, f64> {
    let lengths = loops::least_lengths_for(func, analysis, arrays, &push);
    let mut minimum = FxHashMap::<_, f64>::default();
    lengths.walk(|block, entry| {
        let body = &func.blocks[block.0 as usize];
        if !matches!(body.terminator, Terminator::Return(_)) {
            return;
        }
        let mut appended = FxHashMap::<_, f64>::default();
        for &id in &body.ops {
            if let Some(array) = push(&func.value(id).kind) {
                *appended.entry(array).or_default() += 1.0;
            }
        }
        for (&array, &length) in entry {
            let length = length + appended.get(&array).copied().unwrap_or(0.0);
            minimum
                .entry(array)
                .and_modify(|previous| *previous = previous.min(length))
                .or_insert(length);
        }
    });
    minimum
}

/// A direct call enters its body during evaluation. If an operation can run
/// code whose body is unresolved, any function could read the unfinished
/// array (including a getter, closure, coercion or host callback).
fn reachable_during_init(program: &Program, init: usize) -> Option<FxHashSet<usize>> {
    let names: FxHashMap<_, _> = program
        .funcs
        .iter()
        .enumerate()
        .map(|(index, func)| (func.name.as_str(), index))
        .collect();
    let around = slot_effects::Around::of(program);
    let mut seen = FxHashSet::default();
    let mut pending = vec![init];
    while let Some(function) = pending.pop() {
        if !seen.insert(function) {
            continue;
        }
        let func = &program.funcs[function];
        if func.abstract_declaration
            || func.blocks.is_empty()
            || program.is_signature_only(&func.name)
        {
            return None;
        }
        for id in placed(func) {
            let kind = &func.value(id).kind;
            if loops::pushed_array(kind).is_some()
                || matches!(kind, OpKind::Call { callee: Callee::External(name), .. }
                    if crate::hir::runtime::cannot_write_authored_bindings(name))
            {
                continue;
            }
            match slot_effects::effect(func, id, around) {
                slot_effects::Effect::Calls(name) => {
                    let &target = names.get(name)?;
                    if target == init {
                        return None;
                    }
                    pending.push(target);
                }
                slot_effects::Effect::Dispatches(_)
                | slot_effects::Effect::Through
                | slot_effects::Effect::Runs
                | slot_effects::Effect::Suspends => return None,
                _ => {}
            }
        }
    }
    Some(seen)
}
