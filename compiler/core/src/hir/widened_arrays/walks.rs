//! Walks that may come to an index their array has no element at, and the holes
//! a `map` then leaves in its result.
//!
//! `map` answers an array as long as the one it walks, with a hole wherever
//! that one had no element: at a hole of its own, and past the end of an array
//! the callback made shorter. An array of numbers or booleans has no slot that
//! says so. So a result that may be left such a hole holds values
//! ([`Classes::leave_holes`](super::Classes::leave_holes)), as an array seen
//! under a wider name does, and every other result keeps its slots.
//!
//! **The predicate, in one place.** A result is dense, and its walk asks
//! nothing, unless the program is seen to do one of two things:
//!
//! - the callback shortens the array it walks ([`shortened`]): something in the
//!   walk's own loop takes elements off an array of that element, or calls a
//!   function directly that does ([`shortens`]);
//! - the array walked holds values, and the program makes a hole in such an
//!   array ([`Walks::made`]), or this one may have been left one.
//!
//! A call nothing here can name -- a stored closure, a virtual method -- counts
//! as neither. The walk stays dense and pays nothing; where the call did shorten
//! the array, the checked read past its end stops by name.

use rustc_hash::{FxHashMap, FxHashSet};

use super::super::holes::values::{AT, CHECKED, KEPT, PUT, forget, makes_holes};
use super::super::{
    BinOp, BlockId, Callee, Func, HirType, Op, OpKind, Program, Terminator, ValueId, resized_array,
    shortens_array, verify,
};
use super::{element, external, live, viewable};

/// Where `map` passes over an index its receiver has no element at.
pub(super) struct Kept {
    pub(super) function: usize,
    pub(super) result: ValueId,
    pub(super) receiver: ValueId,
    /// The callback may have made the receiver shorter.
    pub(super) shortened: bool,
}

#[derive(Default)]
pub(super) struct Walks {
    /// The questions whether an array has an element ([`AT`]) that a callback
    /// may have changed the answer to.
    shortened: FxHashSet<(usize, ValueId)>,
    pub(super) kept: Vec<Kept>,
    /// Some array of values has a hole.
    pub(super) made: bool,
}

/// The element types of the arrays a function may take elements off, beside
/// those it makes.
type Shortens<'a> = FxHashMap<&'a str, FxHashSet<HirType>>;

impl Walks {
    pub(super) fn of(program: &Program) -> Self {
        let mut walks = Self::default();
        let asks = |func: &Func| live(func).any(|(_, op)| named(op, AT).is_some());
        if !program.funcs.iter().any(asks) {
            return walks;
        }
        if program.funcs.iter().any(takes_any_off) {
            let shortens = shortens(program);
            for (function, func) in program.funcs.iter().enumerate() {
                for at in shortened(func, &shortens) {
                    walks.shortened.insert((function, at));
                }
            }
        }
        for (function, func) in program.funcs.iter().enumerate() {
            walks.keep(function, func);
        }
        walks.made = !walks.kept.is_empty() && program.funcs.iter().any(makes_holes);
        walks
    }

    fn keep(&mut self, function: usize, func: &Func) {
        let asked: FxHashMap<&[ValueId], ValueId> = live(func)
            .filter_map(|(id, op)| Some((named(op, AT)?, id)))
            .collect();
        for (_, op) in live(func) {
            if let Some(&[result, receiver, index]) = named(op, KEPT) {
                let shortened = asked
                    .get([receiver, index].as_slice())
                    .is_some_and(|at| self.shortened.contains(&(function, *at)));
                self.kept.push(Kept {
                    function,
                    result,
                    receiver,
                    shortened,
                });
            }
        }
    }

    /// Whether a result of numbers or booleans may be left a hole.
    pub(super) fn may_leave_holes(&self, program: &Program) -> bool {
        self.kept.iter().any(|kept| {
            let result = &program.funcs[kept.function].value(kept.result).ty;
            (kept.shortened || self.made)
                && element(result).is_some_and(|element| *element != HirType::Erased)
        })
    }

    /// Once each array's slots are chosen: the end of an array of numbers or
    /// booleans is asked about where the callback may have moved it, and what
    /// `map` passes over becomes the hole or the stop.
    pub(super) fn answer(&self, program: &mut Program) {
        for &(function, id) in &self.shortened {
            ask_the_length(&mut program.funcs[function], id);
        }
        if self.kept.is_empty() {
            return;
        }
        for func in &mut program.funcs {
            for block in 0..func.blocks.len() {
                let mut ops = std::mem::take(&mut func.blocks[block].ops);
                ops.retain(|&id| answer_kept(func, id));
                func.blocks[block].ops = ops;
            }
        }
    }
}

/// Make [`KEPT`] the hole in the result, or the stop where the result cannot
/// say it has one. `false` where the operation goes: the walk reads on, and
/// stops at the read.
fn answer_kept(func: &mut Func, id: ValueId) -> bool {
    let Some(&[result, receiver, index]) = named(func.value(id), KEPT) else {
        return true;
    };
    let (name, array) = if holds_values(func, result) {
        (PUT, result)
    } else if holds_values(func, receiver) {
        (CHECKED, receiver)
    } else {
        forget(func, id);
        return false;
    };
    func.values[id.0 as usize].kind = OpKind::Call {
        callee: Callee::External(name.to_owned()),
        args: vec![array, index],
        frame: None,
    };
    true
}

/// Make the question `id` whether its index is past the end of an array of
/// numbers or booleans, where the walk can pass over it.
fn ask_the_length(func: &mut Func, id: ValueId) {
    let Some(&[array, index]) = named(func.value(id), AT) else {
        return;
    };
    let block = func
        .blocks
        .iter()
        .position(|block| block.ops.contains(&id))
        .expect("a walk's question is in a block");
    if holds_values(func, array) || !passes_over(func, block, id) {
        return;
    }
    let mut length = func.value(id).clone();
    length.kind = OpKind::Length(array);
    length.ty = HirType::NUMBER;
    let rhs = ValueId(u32::try_from(func.values.len()).expect("HIR value limit"));
    func.values.push(length);
    let ops = &mut func.blocks[block].ops;
    let at = ops.iter().position(|&op| op == id).expect("found above");
    ops.insert(at, rhs);
    func.values[id.0 as usize].kind = OpKind::Binary {
        op: BinOp::Ge,
        lhs: index,
        rhs,
    };
}

/// Whether the walk that asks `id` at the end of `block` goes on to the next
/// index where there is no element: every one but a `map` whose result cannot
/// say it has a hole.
fn passes_over(func: &Func, block: usize, id: ValueId) -> bool {
    match &func.blocks[block].terminator {
        Terminator::Branch {
            cond, then_target, ..
        } if *cond == id => func.blocks[then_target.0 as usize]
            .ops
            .iter()
            .map(|&op| func.value(op))
            .all(|op| {
                named(op, CHECKED).is_none()
                    && named(op, KEPT).is_none_or(|args| holds_values(func, args[0]))
            }),
        _ => false,
    }
}

fn holds_values(func: &Func, array: ValueId) -> bool {
    func.value(array).ty == super::array_of_values()
}

fn named<'a>(op: &'a Op, wanted: &str) -> Option<&'a [ValueId]> {
    external(op)
        .filter(|(name, _)| *name == wanted)
        .map(|(_, args)| args)
}

/// The element of the array `op` may take elements off, but for one `func`
/// makes: `None` for an operation that takes none.
fn takes_off<'a>(func: &'a Func, op: &Op) -> Option<(ValueId, &'a HirType)> {
    let (name, args) = external(op)?;
    if !shortens_array(name, args) {
        return None;
    }
    let array = resized_array(func, &op.kind)?;
    Some((array, element(&func.value(array).ty)?))
}

fn takes_any_off(func: &Func) -> bool {
    live(func).any(|(_, op)| takes_off(func, op).is_some())
}

fn made_here(func: &Func, array: ValueId) -> bool {
    matches!(func.value(array).kind, OpKind::ArrayNew { .. })
}

fn directly_called(op: &Op) -> Option<&str> {
    match &op.kind {
        OpKind::Call {
            callee: Callee::Direct(name),
            ..
        } => Some(name),
        _ => None,
    }
}

fn shortens(program: &Program) -> Shortens<'_> {
    let mut found = Shortens::default();
    let mut work = Vec::new();
    for func in &program.funcs {
        for (_, op) in live(func) {
            if let Some((array, element)) = takes_off(func, op)
                && !made_here(func, array)
                && found.entry(&func.name).or_default().insert(element.clone())
            {
                work.push((func.name.as_str(), element.clone()));
            }
        }
    }
    if work.is_empty() {
        return found;
    }
    let mut callers: FxHashMap<&str, Vec<&str>> = FxHashMap::default();
    for func in &program.funcs {
        for callee in live(func).filter_map(|(_, op)| directly_called(op)) {
            callers.entry(callee).or_default().push(&func.name);
        }
    }
    while let Some((callee, element)) = work.pop() {
        for &caller in callers.get(callee).into_iter().flatten() {
            if found.entry(caller).or_default().insert(element.clone()) {
                work.push((caller, element.clone()));
            }
        }
    }
    found
}

/// The questions in `func` that something in the same walk may change the
/// answer to.
fn shortened(func: &Func, shortens: &Shortens<'_>) -> Vec<ValueId> {
    let asked: Vec<(usize, ValueId, ValueId)> = func
        .blocks
        .iter()
        .enumerate()
        .flat_map(|(block, held)| held.ops.iter().map(move |&id| (block, id)))
        .filter_map(|(block, id)| Some((block, id, named(func.value(id), AT)?[0])))
        .collect();
    let may_shorten = |op: &Op, receiver: ValueId| {
        let Some(walked) = element(&func.value(receiver).ty) else {
            return false;
        };
        let one = |other: &HirType| walked == other || viewable(walked, other);
        if let Some((array, element)) = takes_off(func, op) {
            return array == receiver || one(element) && !made_here(func, array);
        }
        directly_called(op)
            .and_then(|name| shortens.get(name))
            .is_some_and(|elements| elements.iter().any(one))
    };
    let candidates: Vec<_> = asked
        .into_iter()
        .filter(|&(_, _, receiver)| live(func).any(|(_, op)| may_shorten(op, receiver)))
        .collect();
    if candidates.is_empty() {
        return Vec::new();
    }
    let loops = Loops::of(func);
    candidates
        .into_iter()
        .filter(|&(block, _, receiver)| {
            loops.around(block).into_iter().any(|inside| {
                func.blocks[inside]
                    .ops
                    .iter()
                    .any(|&op| may_shorten(func.value(op), receiver))
            })
        })
        .map(|(_, id, _)| id)
        .collect()
}

/// The loop each walk is: the lowering asks for an element first thing in the
/// body, whose one way in is the loop's header.
struct Loops {
    before: Vec<Vec<usize>>,
    dominators: Vec<Option<BlockId>>,
}

impl Loops {
    fn of(func: &Func) -> Self {
        let mut before = vec![Vec::new(); func.blocks.len()];
        for (at, block) in func.blocks.iter().enumerate() {
            for target in block.terminator.successors() {
                before[target.0 as usize].push(at);
            }
        }
        Self {
            before,
            dominators: verify::dominators(func, &verify::reachable_blocks(func)),
        }
    }

    fn dominates(&self, header: usize, block: usize) -> bool {
        let mut at = Some(block);
        while let Some(block) = at {
            if block == header {
                return true;
            }
            at = self.dominators[block]
                .map(|over| over.0 as usize)
                .filter(|&over| over != block);
        }
        false
    }

    /// The blocks of the loop whose body starts at `body`: what reaches the
    /// header again without passing it.
    fn around(&self, body: usize) -> FxHashSet<usize> {
        let mut inside = FxHashSet::default();
        let &[header] = self.before[body].as_slice() else {
            return inside;
        };
        inside.insert(header);
        let mut work: Vec<usize> = self.before[header]
            .iter()
            .copied()
            .filter(|&back| self.dominates(header, back))
            .collect();
        while let Some(block) = work.pop() {
            if inside.insert(block) {
                work.extend(&self.before[block]);
            }
        }
        inside
    }
}
