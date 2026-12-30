//! Two unit-step indices over the same stable array extent use signed offsets
//! from the end of the element block. For `i < n; j = i + 1; j < n`, the
//! outer offset is `i + 1 - n` and the inner offset is `j - n`. The latter
//! starts at the former, and both loops stop at zero. The outer access uses
//! the preceding element. No separate trip count or moving base is needed.
//!
//! With absolute indices, TBAA makes the extent invariant early enough for
//! LLVM to choose a second induction variable for the inner trip count. C
//! proves the extent invariant later and keeps just the forward index. Keep
//! the alias information and give LLVM both recurrences explicitly.
//!
//! The storage view already proves the slot and extent stable. Only replace
//! counters used to index that view. The outer header, body and latch must be
//! quiet outside the inner loop, so skipping the final empty inner loop also
//! skips only unobservable work. The original signed length guard excludes
//! all lengths below two before a relative offset is used.

use std::borrow::Cow;

use nts_core::hir::array_storage::{FuncViews, Root, View};
use nts_core::hir::{self, BinOp, BlockId, Func, HirType, Op, OpKind, Terminator, ValueId};

use super::{Diagnostic, array_element, name, storage, ty_of, typed_load, typed_store};

const I32: HirType = HirType::Int {
    bits: 32,
    signed: true,
};

#[derive(Debug, Default)]
pub(super) struct Plan(Vec<Nest>);

#[derive(Debug)]
struct Nest {
    view: usize,
    entry: BlockId,
    outer: Loop,
    inner: Loop,
    inner_latch: BlockId,
    start: ValueId,
    increment_outer: ValueId,
    increment_inner: ValueId,
    accesses: Vec<(ValueId, ValueId)>,
}

#[derive(Clone, Copy, Debug)]
struct Loop {
    header: BlockId,
    work: BlockId,
    exit: BlockId,
    index: ValueId,
    compare: ValueId,
    length: ValueId,
    array: ValueId,
}

impl Plan {
    pub(super) fn new(func: &Func, views: Option<&FuncViews>) -> Self {
        let Some(views) = views else {
            return Self::default();
        };
        let mut nests = Vec::new();
        for (number, view) in views.views.iter().enumerate() {
            if let Some(nest) = Nest::find(func, views, number, view) {
                nests.push(nest);
            }
        }
        Self(nests)
    }

    pub(super) fn count(&self) -> usize {
        self.0.len()
    }

    pub(super) fn rewrite<'a>(&self, func: &'a Func) -> Cow<'a, Func> {
        if self.0.is_empty() {
            return Cow::Borrowed(func);
        }
        let mut func = func.clone();
        for nest in &self.0 {
            nest.rewrite(&mut func);
        }
        Cow::Owned(func)
    }

    pub(super) fn loop_end(
        &self,
        func: &Func,
        block: BlockId,
    ) -> Result<Option<String>, Diagnostic> {
        let Some(nest) = self.0.iter().find(|nest| nest.outer.header == block) else {
            return Ok(None);
        };
        let element = ty_of(array_element(func, nest.outer.array)?, func)?;
        let base = storage(nest.view);
        let length = name(nest.outer.length);
        Ok(Some(format!(
            "{base}.extent = sext i32 {length} to i64\n  \
             {base}.end = getelementptr {element}, ptr {base}, i64 {base}.extent"
        )))
    }

    pub(super) fn operation(
        &self,
        func: &Func,
        value: ValueId,
    ) -> Option<Result<String, Diagnostic>> {
        for nest in &self.0 {
            if let Some((_, index)) = nest.accesses.iter().find(|(access, _)| *access == value) {
                return Some(relative_access(func, value, nest, *index));
            }
            if let Terminator::Branch { then_args, .. } = &block(func, nest.outer.header).terminator
                && then_args.first() == Some(&value)
            {
                // Poison for a wrapped subtraction cannot reach the untaken edge.
                return Some(Ok(format!(
                    "{} = sub nsw i32 1, {}",
                    name(value),
                    name(nest.outer.length)
                )));
            }
        }
        None
    }
}

impl Loop {
    fn at(func: &Func, header: BlockId) -> Option<Self> {
        let block = block(func, header);
        let &[index] = block.params.as_slice() else {
            return None;
        };
        let Terminator::Branch {
            cond: compare,
            then_target: work,
            then_args,
            else_target: exit,
            else_args,
        } = &block.terminator
        else {
            return None;
        };
        let OpKind::Binary {
            op: BinOp::Lt,
            lhs,
            rhs: length,
        } = func.value(*compare).kind
        else {
            return None;
        };
        let OpKind::Length(array) = func.value(length).kind else {
            return None;
        };
        if lhs != index
            || func.value(index).ty != I32
            || func.value(length).ty != I32
            || !then_args.is_empty()
            || !else_args.is_empty()
            || !block.ops.contains(&length)
            || !block.ops.contains(compare)
            || !block
                .ops
                .iter()
                .all(|op| [*compare, length, array].contains(op))
        {
            return None;
        }
        Some(Self {
            header,
            work: *work,
            exit: *exit,
            index,
            compare: *compare,
            length,
            array,
        })
    }
}

impl Nest {
    fn find(func: &Func, views: &FuncViews, number: usize, view: &View) -> Option<Self> {
        let (header, initial) = jump_with_value(func, view.at)?;
        if func.value(initial).kind != OpKind::ConstInt(0) {
            return None;
        }
        let outer = Loop::at(func, header)?;
        let (inner_header, start) = jump_with_value(func, outer.work)?;
        let inner = Loop::at(func, inner_header)?;
        // A single inner latch suffices, even if its body contains branches.
        let inner_latch = only_other_predecessor(func, inner.header, outer.work)?;
        let (inner_back, increment_inner) = jump_with_value(func, inner_latch)?;
        let (outer_back, increment_outer) = jump_with_value(func, inner.exit)?;
        if outer_back != outer.header
            || inner_back != inner.header
            || only_other_predecessor(func, outer.header, view.at)? != inner.exit
            || sole_predecessor(func, outer.work)? != outer.header
            || sole_predecessor(func, inner.exit)? != inner.header
            || !block(func, outer.work).params.is_empty()
            || !block(func, inner.exit).params.is_empty()
            || !same_array(func, view.root, outer.array)
            || !same_array(func, view.root, inner.array)
            || func.value(outer.array).ty != view.ty
            || func.value(inner.array).ty != view.ty
            || !plus_one(func, start, outer.index)
            || !plus_one(func, increment_outer, outer.index)
            || !plus_one(func, increment_inner, inner.index)
            || !block(func, inner.exit).ops.iter().all(|&id| {
                id == increment_outer || matches!(func.value(id).kind, OpKind::ConstInt(_))
            })
        {
            return None;
        }
        let mut nest = Self {
            view: number,
            entry: view.at,
            outer,
            inner,
            inner_latch,
            start,
            increment_outer,
            increment_inner,
            accesses: Vec::new(),
        };
        nest.find_accesses(func, views)?;
        Some(nest)
    }

    fn find_accesses(&mut self, func: &Func, views: &FuncViews) -> Option<()> {
        for (block_index, block) in func.blocks.iter().enumerate() {
            let outer_work = block_index == self.outer.work.0 as usize;
            for &id in &block.ops {
                let op = &func.value(id).kind;
                if [
                    self.outer.compare,
                    self.inner.compare,
                    self.start,
                    self.increment_outer,
                    self.increment_inner,
                ]
                .contains(&id)
                {
                    continue;
                }
                if let Some((array, index)) = self.relative_index(op) {
                    if views.access(id).map(|(at, _)| at) != Some(self.view)
                        || func.value(array).ty != func.value(self.outer.array).ty
                        || (outer_work && !matches!(op, OpKind::ArrayGet { .. }))
                        || matches!(op, OpKind::ArraySet { value, .. } if self.renamed(*value))
                    {
                        return None;
                    }
                    self.accesses.push((id, index));
                    continue;
                }
                if (outer_work && !self.quiet_outer_op(func, id))
                    || hir::operands_of(op)
                        .iter()
                        .any(|&value| self.renamed(value))
                {
                    return None;
                }
            }
            let block_id = BlockId(u32::try_from(block_index).expect("HIR block index fits u32"));
            if ![
                self.outer.header,
                self.outer.work,
                self.inner.header,
                self.inner_latch,
                self.inner.exit,
            ]
            .contains(&block_id)
                && hir::operands_of_terminator(&block.terminator)
                    .iter()
                    .any(|&value| self.renamed(value))
            {
                return None;
            }
        }
        if !self
            .accesses
            .iter()
            .any(|&(_, index)| index == self.inner.index)
        {
            return None;
        }
        Some(())
    }

    fn renamed(&self, value: ValueId) -> bool {
        [
            self.outer.index,
            self.inner.index,
            self.outer.compare,
            self.inner.compare,
            self.start,
            self.increment_outer,
            self.increment_inner,
        ]
        .contains(&value)
    }

    fn quiet_outer_op(&self, func: &Func, id: ValueId) -> bool {
        match func.value(id).kind {
            OpKind::ConstInt(_) => true,
            OpKind::FieldGet { .. } | OpKind::GlobalGet(_) => {
                same_array(func, Root::Read(self.outer.array), id)
            }
            _ => false,
        }
    }

    fn relative_index(&self, kind: &OpKind) -> Option<(ValueId, ValueId)> {
        let (OpKind::ArrayGet {
            array,
            index,
            checked: false,
        }
        | OpKind::ArraySet {
            array,
            index,
            checked: false,
            ..
        }) = *kind
        else {
            return None;
        };
        (index == self.outer.index || index == self.inner.index).then_some((array, index))
    }

    fn rewrite(&self, func: &mut Func) {
        let outer = self.outer;
        let inner = self.inner;
        let one = push(func, outer.header, I32, OpKind::ConstInt(1));
        let zero = push(func, outer.header, I32, OpKind::ConstInt(0));
        let first = push(
            func,
            outer.header,
            I32,
            binary(BinOp::Sub, one, outer.length),
        );
        // The narrow offset fits on the taken edge because 2 <= length <= INT32_MAX.
        let enter = push(
            func,
            outer.header,
            HirType::Bool,
            binary(BinOp::Gt, outer.length, one),
        );
        func.blocks[self.entry.0 as usize].terminator = jump(outer.header, vec![]);
        func.blocks[outer.header.0 as usize].params.clear();
        func.blocks[outer.header.0 as usize]
            .ops
            .retain(|&id| id != outer.compare);
        func.blocks[outer.header.0 as usize].terminator =
            branch(enter, outer.work, vec![first], outer.exit);
        func.blocks[outer.work.0 as usize].params.push(outer.index);
        // The original i + 1 can also be the outer latch's increment.
        func.blocks[outer.work.0 as usize].terminator = jump(inner.header, vec![outer.index]);
        func.blocks[inner.header.0 as usize]
            .ops
            .retain(|&id| id != inner.compare);
        func.blocks[inner.header.0 as usize].terminator = jump(inner.work, vec![]);
        let latch = self.inner_latch;
        let more = push(
            func,
            latch,
            HirType::Bool,
            binary(BinOp::Ne, self.increment_inner, zero),
        );
        func.blocks[latch.0 as usize].terminator =
            branch(more, inner.header, vec![self.increment_inner], inner.exit);
        let more = push(
            func,
            inner.exit,
            HirType::Bool,
            binary(BinOp::Ne, self.increment_outer, zero),
        );
        func.blocks[inner.exit.0 as usize].terminator =
            branch(more, outer.work, vec![self.increment_outer], outer.exit);
    }
}

fn block(func: &Func, id: BlockId) -> &hir::Block {
    &func.blocks[id.0 as usize]
}

fn jump_with_value(func: &Func, id: BlockId) -> Option<(BlockId, ValueId)> {
    match &block(func, id).terminator {
        Terminator::Jump { target, args } => match args.as_slice() {
            &[value] => Some((*target, value)),
            _ => None,
        },
        _ => None,
    }
}

fn predecessors(func: &Func, target: BlockId) -> impl Iterator<Item = BlockId> + '_ {
    func.blocks.iter().enumerate().flat_map(move |(at, block)| {
        let from = BlockId(u32::try_from(at).expect("HIR block index fits u32"));
        block
            .terminator
            .successors()
            .into_iter()
            .filter_map(move |to| (to == target).then_some(from))
    })
}

fn only_other_predecessor(func: &Func, target: BlockId, known: BlockId) -> Option<BlockId> {
    let mut incoming = predecessors(func, target).filter(|&from| from != known);
    let other = incoming.next()?;
    incoming.next().is_none().then_some(other)
}

fn sole_predecessor(func: &Func, target: BlockId) -> Option<BlockId> {
    let mut incoming = predecessors(func, target);
    let from = incoming.next()?;
    incoming.next().is_none().then_some(from)
}

fn same_array(func: &Func, root: Root, array: ValueId) -> bool {
    match root {
        Root::Value(value) => value == array,
        Root::Read(read) => {
            let read = &func.value(read).kind;
            matches!(read, OpKind::FieldGet { .. } | OpKind::GlobalGet(_))
                && *read == func.value(array).kind
        }
    }
}

fn plus_one(func: &Func, value: ValueId, index: ValueId) -> bool {
    let OpKind::Binary {
        op: BinOp::Add,
        lhs,
        rhs,
    } = func.value(value).kind
    else {
        return false;
    };
    (lhs == index && func.value(rhs).kind == OpKind::ConstInt(1))
        || (rhs == index && func.value(lhs).kind == OpKind::ConstInt(1))
}

fn relative_access(
    func: &Func,
    value: ValueId,
    nest: &Nest,
    index: ValueId,
) -> Result<String, Diagnostic> {
    use std::fmt::Write as _;

    let out = name(value);
    let index_name = name(index);
    let at = format!("{out}.at");
    let ty = ty_of(array_element(func, nest.outer.array)?, func)?;
    let base = storage(nest.view);
    let mut text = String::new();
    let offset = if index == nest.outer.index {
        // The first offset is 1 - length and the last is -1. Moving one
        // element left from there still fits in i32.
        let _ = write!(text, "{out}.left = sub nsw i32 {index_name}, 1\n  ");
        format!("{out}.left")
    } else {
        index_name
    };
    let _ = write!(
        text,
        "{out}.offset = sext i32 {offset} to i64\n  \
         {at} = getelementptr {ty}, ptr {base}.end, i64 {out}.offset\n  "
    );
    let access = match func.value(value).kind {
        OpKind::ArrayGet { .. } => typed_load(&out, ty, &at),
        OpKind::ArraySet { value, .. } => typed_store(ty, &name(value), &at, &at),
        _ => unreachable!("the plan selects only array accesses"),
    };
    text.push_str(&access);
    Ok(text)
}

fn binary(op: BinOp, lhs: ValueId, rhs: ValueId) -> OpKind {
    OpKind::Binary { op, lhs, rhs }
}

fn push(func: &mut Func, block: BlockId, ty: HirType, kind: OpKind) -> ValueId {
    let value = ValueId(u32::try_from(func.values.len()).expect("HIR value index fits u32"));
    func.values.push(Op {
        kind,
        ty,
        origin: func.origin.clone(),
    });
    func.blocks[block.0 as usize].ops.push(value);
    value
}

fn jump(target: BlockId, args: Vec<ValueId>) -> Terminator {
    Terminator::Jump { target, args }
}

fn branch(
    cond: ValueId,
    then_target: BlockId,
    then_args: Vec<ValueId>,
    else_target: BlockId,
) -> Terminator {
    Terminator::Branch {
        cond,
        then_target,
        then_args,
        else_target,
        else_args: vec![],
    }
}
