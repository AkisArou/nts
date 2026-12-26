//! The effects a placed store owes when no one reads its global.

use std::borrow::{Borrow, Cow};

use rustc_hash::FxHashSet;

use super::{Func, Global, Memory, OpKind, Program, cycles::InertReleases, dce};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum StoreDuty {
    None,
    /// Before counting, removing an inert store leaves an ordinary value
    /// for ownership to release at its last use.
    InertOnly,
    /// After counting, a counted store owes the reference assigned to it.
    References,
}

/// One global-liveness rule for preparation and for a backend that has lost
/// readers after preparation. External linkage is a read. A removed store
/// leaves its initializer effects in place, and collecting its pure operands
/// may expose another unread global.
#[derive(Debug)]
pub struct GlobalStores<'p> {
    globals: &'p [Global],
    external: FxHashSet<u32>,
    duty: StoreDuty,
    inert: Option<InertReleases>,
}

impl<'p> GlobalStores<'p> {
    #[must_use]
    pub fn after_counting(program: &'p Program) -> Self {
        Self {
            globals: &program.globals,
            external: program.external_globals(),
            duty: after_counting(program.provider),
            inert: None,
        }
    }

    /// Drop unread stores in a backend's body view, preserving original body
    /// identity for unchanged code and every `ValueId` in a changed body. Return
    /// the number removed and the globals the resulting bodies name.
    pub fn prune_selected(&self, funcs: &mut [Cow<'_, Func>]) -> (usize, FxHashSet<u32>) {
        self.prune(funcs, Cow::to_mut)
    }

    fn prune<T: Borrow<Func>>(
        &self,
        funcs: &mut [T],
        edit: impl Fn(&mut T) -> &mut Func,
    ) -> (usize, FxHashSet<u32>) {
        if self.globals.is_empty() {
            return (0, FxHashSet::default());
        }
        let mut dropped = 0;
        loop {
            let mut kept = self.external.clone();
            collect_reads(funcs.iter().map(Borrow::borrow), &mut kept);
            if let Some(inert) = &self.inert {
                inert.keep_owed_global_stores(funcs.iter().map(Borrow::borrow), &mut kept);
            } else if self.duty == StoreDuty::References {
                for func in funcs.iter().map(Borrow::borrow) {
                    for value in func.blocks.iter().flat_map(|block| &block.ops) {
                        if let OpKind::GlobalSet { global, value } = func.value(*value).kind
                            && (self.globals[global as usize].ty.is_counted()
                                || func.value(value).ty.is_counted())
                        {
                            kept.insert(global);
                        }
                    }
                }
            }
            let dead = |kind: &OpKind| matches!(kind, OpKind::GlobalSet { global, .. } if !kept.contains(global));
            let mut round = 0;
            for slot in &mut *funcs {
                let func: &Func = (*slot).borrow();
                if !func
                    .blocks
                    .iter()
                    .flat_map(|block| &block.ops)
                    .any(|value| dead(&func.value(*value).kind))
                {
                    continue;
                }
                let func = edit(slot);
                for block in &mut func.blocks {
                    let before = block.ops.len();
                    block
                        .ops
                        .retain(|at| !dead(&func.values[at.0 as usize].kind));
                    round += before - block.ops.len();
                }
                dce::collect(func);
            }
            if round == 0 {
                return (dropped, kept);
            }
            dropped += round;
        }
    }
}

fn after_counting(provider: Memory) -> StoreDuty {
    if provider == Memory::ReferenceCounting {
        StoreDuty::References
    } else {
        StoreDuty::None
    }
}

pub(super) fn drop_unread_global_stores(program: &mut Program, duty: StoreDuty) -> usize {
    let stores = GlobalStores {
        globals: &program.globals,
        external: program.external_globals(),
        duty,
        inert: (duty == StoreDuty::InertOnly).then(|| program.inert_releases()),
    };
    stores.prune(&mut program.funcs, |func| func).0
}

pub(super) fn collect_reads<'f>(
    funcs: impl IntoIterator<Item = &'f Func>,
    read: &mut FxHashSet<u32>,
) {
    for func in funcs {
        for value in func.blocks.iter().flat_map(|block| &block.ops) {
            if let OpKind::GlobalGet(global) = func.value(*value).kind {
                read.insert(global);
            }
        }
    }
}
