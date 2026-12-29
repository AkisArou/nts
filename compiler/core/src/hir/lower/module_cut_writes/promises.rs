//! Promise operations that can only affect the replay's private storage.

use crate::hir::{Block, Callee, Op, OpKind, Terminator, ValueId, runtime, verify};
use rustc_hash::{FxHashMap, FxHashSet};

use super::source_facts::{Literal, primitive_representation};

pub(super) struct Promises {
    pub(super) private: FxHashSet<ValueId>,
    possibly_rejected: FxHashSet<ValueId>,
    resolutions: FxHashMap<ValueId, Vec<ValueId>>,
}

impl Promises {
    pub(super) fn may_reject(
        &self,
        value: ValueId,
        may_be_thenable: impl FnMut(ValueId) -> bool,
    ) -> bool {
        !self.private.contains(&value)
            || self.possibly_rejected.contains(&value)
            || self
                .resolutions
                .get(&value)
                .is_some_and(|payloads| payloads.iter().copied().any(may_be_thenable))
    }
}

pub(super) fn analyze(values: &[Op], blocks: &[Block]) -> Promises {
    let mut private = FxHashSet::default();
    let mut possibly_rejected = FxHashSet::default();
    let mut resolutions: FxHashMap<ValueId, Vec<ValueId>> = FxHashMap::default();
    for (index, op) in (0..=u32::MAX).zip(values) {
        if matches!(&op.kind, OpKind::Call { callee: Callee::External(name), args, .. }
            if name == "nts_promise_new" && args.is_empty())
        {
            private.insert(ValueId(index));
        }
    }
    if private.is_empty() {
        return Promises {
            private,
            possibly_rejected,
            resolutions,
        };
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
                    if let Some(&promise) = args.first() {
                        if let ("nts_promise_resolve_value", Some(&payload)) =
                            (name.as_str(), args.get(1))
                        {
                            let mut op = &values[payload.0 as usize];
                            if let OpKind::Erase { value, .. } = op.kind {
                                op = &values[value.0 as usize];
                            }
                            if !primitive_representation(&op.ty) && Literal::of(op).is_none() {
                                resolutions.entry(promise).or_default().push(payload);
                            }
                        } else if !fulfills(name) {
                            possibly_rejected.insert(promise);
                        }
                    }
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
    Promises {
        private,
        possibly_rejected,
        resolutions,
    }
}

fn fulfills(name: &str) -> bool {
    matches!(
        name,
        "nts_promise_fulfill_boolean"
            | "nts_promise_fulfill_number"
            | "nts_promise_fulfill_pointer"
            | "nts_promise_fulfill_reference"
            | "nts_promise_fulfill_tagged"
            | "nts_promise_fulfill_value"
            | "nts_promise_fulfill_void"
    )
}
