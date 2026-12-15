//! Promise operations that can only affect the replay's private storage.

use crate::hir::{Block, Callee, Op, OpKind, Terminator, ValueId, runtime, verify};
use rustc_hash::FxHashSet;

pub(super) fn unexposed(values: &[Op], blocks: &[Block]) -> FxHashSet<ValueId> {
    let mut private = FxHashSet::default();
    for (index, op) in (0..=u32::MAX).zip(values) {
        if matches!(&op.kind, OpKind::Call { callee: Callee::External(name), args, .. }
            if name == "nts_promise_new" && args.is_empty())
        {
            private.insert(ValueId(index));
        }
    }
    if private.is_empty() {
        return private;
    }

    // Unknown uses may publish the promise or install an authored reaction.
    // A return can expose it only after this invocation's effects have run.
    let mut expose = |value| {
        private.remove(&value);
    };
    for block in blocks {
        for &value in &block.ops {
            let kind = &values[value.0 as usize].kind;
            match kind {
                OpKind::Call {
                    callee: Callee::External(name),
                    args,
                    ..
                } if runtime::settles_private_promise(name) => {
                    args.iter().skip(1).copied().for_each(&mut expose);
                }
                OpKind::Await { rejects_to, .. } => {
                    if let Some(rejection) = rejects_to {
                        rejection.args.iter().copied().for_each(&mut expose);
                    }
                }
                _ => verify::reads(kind).each(&mut expose),
            }
        }
        if !matches!(block.terminator, Terminator::Return(_)) {
            verify::terminator_operands(&block.terminator)
                .into_iter()
                .for_each(&mut expose);
        }
    }
    private
}
