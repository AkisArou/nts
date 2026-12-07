//! A captured string can carry an accumulator through its cell slot.

use std::cell::OnceCell;

use rustc_hash::{FxHashMap, FxHashSet};

use super::STRING;
use crate::hir::{
    self, BlockId, Func, HirType, ManagedType, OpKind, Program, ValueId, escape::Escapes,
    fields::LayoutIndex,
};

pub(super) struct Facts<'a> {
    program: &'a Program,
    layouts: OnceCell<LayoutIndex>,
    escapes: OnceCell<Vec<Escapes>>,
}

pub(super) struct Store {
    block: BlockId,
    after: usize,
    object: ValueId,
    value: ValueId,
}

pub(super) fn stores(func: &Func) -> impl Iterator<Item = Store> + '_ {
    func.blocks
        .iter()
        .enumerate()
        .flat_map(move |(block, body)| {
            body.ops
                .iter()
                .enumerate()
                .filter_map(move |(offset, &id)| {
                    let OpKind::FieldSet {
                        object,
                        field: 0,
                        value,
                    } = func.value(id).kind
                    else {
                        return None;
                    };
                    (func.value(value).ty == STRING && captured_cell(&func.value(object).ty))
                        .then_some(Store {
                            block: BlockId(
                                u32::try_from(block).expect("HIR block index fits in a BlockId"),
                            ),
                            after: offset + 1,
                            object,
                            value,
                        })
                })
        })
}

fn captured_cell(ty: &HirType) -> bool {
    matches!(ty, HirType::Managed(ManagedType::Object(id))
        if (hir::SYNTHETIC_CELLS..hir::SYNTHETIC_MEMBER_ENVIRONMENTS).contains(&id.0))
}

impl<'a> Facts<'a> {
    pub(super) fn new(program: &'a Program) -> Self {
        Self {
            program,
            layouts: OnceCell::new(),
            escapes: OnceCell::new(),
        }
    }

    pub(super) fn add_edges(
        &self,
        func: &Func,
        index: usize,
        stores: &[Store],
        edges: &mut [Vec<usize>],
    ) -> bool {
        if stores.is_empty()
            || !hir::cfg::cyclic_blocks(func).is_ok_and(|cyclic| {
                stores
                    .iter()
                    .any(|store| cyclic.is_cyclic(store.block) == Some(true))
            })
        {
            return false;
        }
        let escapes = &self
            .escapes
            .get_or_init(|| hir::escape::analyze_program(self.program))[index];
        let mut identities = FxHashMap::default();
        let mut changed = false;
        for store in stores {
            let Some(cell) = cell_identity(func, store.object, &mut identities) else {
                continue;
            };
            if escapes.escapes(cell) {
                continue;
            }
            let reads = self.next_reads(func, cell, store, &mut identities);
            changed |= !reads.is_empty();
            edges[store.value.0 as usize].extend(reads.into_iter().map(|value| value.0 as usize));
        }
        changed
    }

    /// Carry the slot to its first read on each path. Another access ends
    /// that path's authority. Re-entering the allocation creates a new cell.
    fn next_reads(
        &self,
        func: &Func,
        cell: ValueId,
        store: &Store,
        identities: &mut FxHashMap<ValueId, Option<ValueId>>,
    ) -> Vec<ValueId> {
        let mut reads = Vec::new();
        let mut seen = FxHashSet::default();
        let mut pending = vec![(store.block, store.after)];
        while let Some((block, start)) = pending.pop() {
            if !seen.insert((block, start)) {
                continue;
            }
            let body = &func.blocks[block.0 as usize];
            let access = body.ops[start..]
                .iter()
                .copied()
                .find_map(|op| self.access(func, cell, op, identities));
            match access {
                Some(Access::Read(read)) => reads.push(read),
                Some(Access::Stop) => {}
                None => pending.extend(body.terminator.successors().into_iter().map(|to| (to, 0))),
            }
        }
        reads
    }

    fn access(
        &self,
        func: &Func,
        cell: ValueId,
        op: ValueId,
        identities: &mut FxHashMap<ValueId, Option<ValueId>>,
    ) -> Option<Access> {
        if op == cell {
            return Some(Access::Stop);
        }
        let value = func.value(op);
        match &value.kind {
            OpKind::FieldGet { object, field } | OpKind::FieldSet { object, field, .. } => {
                match cell_identity(func, *object, identities) {
                    Some(other) if other == cell => {
                        if *field == 0
                            && value.ty == STRING
                            && matches!(value.kind, OpKind::FieldGet { .. })
                        {
                            Some(Access::Read(op))
                        } else {
                            Some(Access::Stop)
                        }
                    }
                    None if captured_cell(&func.value(*object).ty) => Some(Access::Stop),
                    _ => None,
                }
            }
            OpKind::Call { args, .. } => {
                // A captured cell is an ordinary field of the closure
                // environment. Use the same transitive classification as
                // callback reachability, including views of arguments.
                let types = hir::exposure::reachable_types(
                    self.program,
                    self.layouts
                        .get_or_init(|| LayoutIndex::build(self.program)),
                    args.iter()
                        .flat_map(|&arg| hir::carried_values(func, arg))
                        .map(|arg| &func.value(arg).ty),
                );
                types
                    .iter()
                    .any(|ty| {
                        captured_cell(ty)
                            || matches!(
                                ty,
                                HirType::Erased
                                    | HirType::NativePointer(_)
                                    | HirType::PossiblyUndefined(_)
                            )
                    })
                    .then_some(Access::Stop)
            }
            kind if hir::flow::runs_elsewhere(kind) => Some(Access::Stop),
            _ => None,
        }
    }
}

enum Access {
    Read(ValueId),
    Stop,
}

/// All identity carriers must trace to one local allocation. Ambiguous
/// incoming cells and loads from another container give no origin.
fn cell_identity(
    func: &Func,
    object: ValueId,
    known: &mut FxHashMap<ValueId, Option<ValueId>>,
) -> Option<ValueId> {
    if !captured_cell(&func.value(object).ty) {
        return None;
    }
    *known.entry(object).or_insert_with(|| {
        let mut roots = hir::carried_values(func, object).filter(|&value| {
            let kind = &func.value(value).kind;
            !matches!(kind, OpKind::BlockParam(_)) && hir::carried_source(kind).is_none()
        });
        let root = roots.next()?;
        (roots.next().is_none() && matches!(func.value(root).kind, OpKind::ObjectNew { .. }))
            .then_some(root)
    })
}
