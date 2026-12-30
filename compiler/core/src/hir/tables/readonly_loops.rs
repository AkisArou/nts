//! Cache raw number Map reads that repeat in a loop without writes. A literal
//! probe can run at entry. For a stable array of keys indexed by a small
//! integer, remember each result at its first original read. In particular,
//! never speculate a checked array access, even if its index fits the cache.
//! The table, its ordered entries and its keyed hashes all use their usual
//! representation. Only the repeating caller has private scratch storage.

mod cache;

use super::super::{
    BlockId, Callee, Func, HirType, ManagedType, OpKind, Program, ValueId, flow, loops,
    operands_of, operands_of_terminator,
    slot_effects::{self, Around, Effect},
};
use super::layout::{GET_F64, NEW_F64};

const MAX_KEYS: u32 = 8;
const MIN_TRIPS: f64 = 64.0;

pub(in crate::hir) fn optimize(program: &mut Program) {
    let around = Around::of(program);
    for func in &mut program.funcs {
        let plans = plans(func, around);
        if plans.is_empty() {
            continue;
        }
        for plan in &plans {
            if let Key::Literal { text } = plan.lookup.key {
                hoist(func, plan, text);
            }
        }
        // Split each original block from the bottom up. A split leaves
        // earlier operations in the original block and moves its suffix.
        for plan in plans.iter().rev() {
            if let Key::Indexed { text, index, slots } = plan.lookup.key {
                cache::install(func, plan, text, index, slots);
            }
        }
        super::super::dce::collect(func);
    }
}

#[derive(Clone, Copy)]
enum Key {
    Literal {
        text: ValueId,
    },
    Indexed {
        text: ValueId,
        index: ValueId,
        slots: u32,
    },
}

#[derive(Clone, Copy)]
struct Lookup {
    call: ValueId,
    boxed: ValueId,
    kind: ValueId,
    key: Key,
}

struct Plan {
    block: BlockId,
    entry: BlockId,
    lookup: Lookup,
}

fn plans(func: &Func, around: Around) -> Vec<Plan> {
    let reads: Vec<_> = func
        .blocks
        .iter()
        .enumerate()
        .flat_map(|(block, body)| {
            body.ops.iter().copied().filter_map(move |call| {
                let (map, boxed, kind) = raw_string_read(func, call)?;
                let OpKind::Erase { value: text, .. } = func.value(boxed).kind else {
                    return None;
                };
                matches!(
                    func.value(text).kind,
                    OpKind::ConstString(_) | OpKind::ArrayGet { .. }
                )
                .then_some((
                    BlockId(u32::try_from(block).expect("HIR block limit")),
                    call,
                    map,
                    boxed,
                    kind,
                    text,
                ))
            })
        })
        .collect();
    if reads.is_empty() {
        return Vec::new();
    }
    let natural = loops::natural_loops(func);
    if natural.is_empty() {
        return Vec::new();
    }
    let dominates = loops::dominance(func);
    let planner = Planner::new(func, around, &natural, &dominates);
    let mut budget = super::super::native_storage::STACK_LIMIT;
    reads
        .into_iter()
        .filter_map(|(block, call, map, boxed, kind, text)| {
            let loop_ = planner.loop_for(block, map, &dominates)?;
            let key = planner.key(block, loop_, [text, boxed, call])?;
            if let Key::Indexed { slots, .. } = key {
                budget = budget.checked_sub(slots * (8 + 1))?;
            }
            Some(Plan {
                block,
                entry: loop_.entry,
                lookup: Lookup {
                    call,
                    boxed,
                    kind,
                    key,
                },
            })
        })
        .collect()
}

struct Planner<'a> {
    func: &'a Func,
    natural: &'a [loops::NaturalLoop],
    readonly: Vec<(BlockId, BlockId)>,
    facts: flow::Analysis,
    owners: Vec<Option<BlockId>>,
    uses: Vec<usize>,
    allows_cache: bool,
}

impl<'a> Planner<'a> {
    fn new(
        func: &'a Func,
        around: Around,
        natural: &'a [loops::NaturalLoop],
        dominates: &impl Fn(BlockId, BlockId) -> bool,
    ) -> Self {
        let facts = flow::analyze(func);
        let incoming = loops::predecessors(func);
        let counted = loops::prefix_loops(func, &facts, &incoming, dominates);
        let readonly = counted
            .into_iter()
            .filter_map(|counted| {
                let loop_ = natural
                    .iter()
                    .find(|loop_| loop_.header == counted.header)?;
                (counted.length >= MIN_TRIPS && readonly(func, loop_, around))
                    .then_some((counted.header, counted.latch))
            })
            .collect();
        let mut owners = vec![None; func.values.len()];
        let mut uses = vec![0; func.values.len()];
        for (at, block) in func.blocks.iter().enumerate() {
            for id in block.params.iter().chain(&block.ops) {
                owners[id.0 as usize] = Some(BlockId(u32::try_from(at).expect("HIR block limit")));
            }
            for operand in block
                .ops
                .iter()
                .flat_map(|&op| operands_of(&func.value(op).kind))
                .chain(operands_of_terminator(&block.terminator))
            {
                uses[operand.0 as usize] += 1;
            }
        }
        // The native frame verifier owns the lifetime of stack storage. Do
        // not add cache slots to a suspending function or compete with the
        // budget for storage the program itself requested.
        let allows_cache = !super::super::native_storage::suspends(func)
            && !func
                .blocks
                .iter()
                .flat_map(|block| &block.ops)
                .any(|&op| matches!(func.value(op).kind, OpKind::NativeLocal { .. }));
        Self {
            func,
            natural,
            readonly,
            facts,
            owners,
            uses,
            allows_cache,
        }
    }

    fn loop_for(
        &self,
        block: BlockId,
        map: ValueId,
        dominates: &impl Fn(BlockId, BlockId) -> bool,
    ) -> Option<&loops::NaturalLoop> {
        let owns_map = self.owners[map.0 as usize]?;
        let loop_ = self
            .natural
            .iter()
            .rev()
            .find(|loop_| loop_.members.contains(&block))?;
        (!loop_.members.contains(&owns_map)
            && dominates(owns_map, loop_.entry)
            && self
                .readonly
                .iter()
                .any(|&(header, latch)| header == loop_.header && dominates(block, latch)))
        .then_some(loop_)
    }

    fn key(&self, block: BlockId, loop_: &loops::NaturalLoop, ids: [ValueId; 3]) -> Option<Key> {
        let [text, _, _] = ids;
        let OpKind::ArrayGet { array, index, .. } = self.func.value(text).kind else {
            return Some(Key::Literal { text });
        };
        let owner = self.owners[array.0 as usize]?;
        if loop_.members.contains(&owner)
            && !matches!(self.func.value(array).kind, OpKind::GlobalGet(_))
        {
            return None;
        }
        if !self.allows_cache
            || self.func.value(text).ty != HirType::Managed(ManagedType::String)
            || !self.can_sink_key(block, ids)
            || !matches!(self.func.value(index).ty, HirType::Int { .. })
        {
            return None;
        }
        let range = self.facts.get(index);
        let slots = (1..=MAX_KEYS).find(|&count| range.hi < f64::from(count))?;
        (range.integral() && !range.maybe_nan && range.lo >= 0.0).then_some(Key::Indexed {
            text,
            index,
            slots,
        })
    }

    fn can_sink_key(&self, block: BlockId, [text, boxed, call]: [ValueId; 3]) -> bool {
        if self.uses[text.0 as usize] != 1 || self.uses[boxed.0 as usize] != 1 {
            return false;
        }
        let ops = &self.func.blocks[block.0 as usize].ops;
        let Some(start) = ops.iter().position(|&id| id == text) else {
            return false;
        };
        let Some(end) = ops.iter().position(|&id| id == call) else {
            return false;
        };
        ops.get(start + 1..end).is_some_and(|between| {
            between.contains(&boxed)
                && between.iter().copied().all(|id| {
                    id == boxed || matches!(self.func.value(id).kind, OpKind::ConstInt(_))
                })
        })
    }
}

fn readonly(func: &Func, loop_: &loops::NaturalLoop, around: Around) -> bool {
    loop_.members.iter().all(|block| {
        func.blocks[block.0 as usize].ops.iter().all(|&op| {
            matches!(
                slot_effects::effect(func, op, around),
                Effect::Nothing
                    | Effect::LoadsGlobal(_)
                    | Effect::LoadsField(..)
                    | Effect::LoadsArms(_)
                    | Effect::LoadsShared(..)
                    | Effect::LoadsElement
                    | Effect::LoadsThrough
            ) || raw_string_read(func, op).is_some()
        })
    })
}

/// A fresh Map created with string keys can widen only to erased, so a
/// numeric read with a string key cannot call Objective-C equality. It also
/// retains nothing. Hash memoization is private to the strings.
fn raw_string_read(func: &Func, call: ValueId) -> Option<(ValueId, ValueId, ValueId)> {
    let OpKind::Call {
        callee: Callee::External(name),
        args,
        frame: None,
    } = &func.value(call).kind
    else {
        return None;
    };
    let &[map, boxed, kind] = args.as_slice() else {
        return None;
    };
    if name != GET_F64
        || !matches!(func.value(kind).kind, OpKind::ConstInt(i) if i == i128::from(super::STRING))
    {
        return None;
    }
    let OpKind::Call {
        callee: Callee::External(new),
        args,
        ..
    } = &func.value(map).kind
    else {
        return None;
    };
    let &[built_kind] = args.as_slice() else {
        return None;
    };
    let string_map = matches!(func.value(built_kind).kind, OpKind::ConstFloat(f) if f.to_bits() == f64::from(super::STRING).to_bits());
    (new == NEW_F64 && string_map).then_some((map, boxed, kind))
}

fn hoist(func: &mut Func, plan: &Plan, text: ValueId) {
    let Lookup {
        call, boxed, kind, ..
    } = plan.lookup;
    let text = cache::copy(func, text);
    let new_boxed = cache::copy(func, boxed);
    let new_kind = cache::copy(func, kind);
    let OpKind::Erase { value, .. } = &mut func.values[new_boxed.0 as usize].kind else {
        unreachable!("literal key is erased");
    };
    *value = text;
    let OpKind::Call { args, .. } = &mut func.values[call.0 as usize].kind else {
        unreachable!("planned read is a call");
    };
    args[1] = new_boxed;
    args[2] = new_kind;
    func.blocks[plan.block.0 as usize]
        .ops
        .retain(|&id| id != call);
    func.blocks[plan.entry.0 as usize]
        .ops
        .extend([text, new_boxed, new_kind, call]);
}
