//! Source catch ownership of a placed call, through dependency settlement.

use super::super::{Callee, Func, Uncompiled, dce, refused, why_a_callee_is_missing};
use super::{
    Diagnostic, FuncBuilder, HirType, Lowered, ManagedType, NodeId, OpKind, Terminator, ValueId,
};
use nts_diagnostics::Location;
use rustc_hash::{FxHashMap, FxHashSet};
use std::collections::BTreeMap;
use std::sync::Arc;

/// A value is present only if the builder placed the direct call inside a
/// source catch. A raising check waits for the ordinary callee to settle.
pub(in crate::hir) type Sites = FxHashMap<ValueId, Option<RaisingCheck>>;

#[derive(Debug, Default)]
pub(super) struct Context {
    pub(super) bodies: Vec<NodeId>,
    pub(super) sites: Sites,
    pub(super) raising_check: Option<Diagnostic>,
    pub(super) guarded_calls: Vec<FxHashMap<NodeId, Diagnostic>>,
}

#[derive(Debug, Clone)]
pub(in crate::hir) struct RaisingCheck {
    diagnostic: Diagnostic,
    /// Closure dispatch already has a named refusal entry for an unavailable
    /// raising body. Keep that same entry if the deferred check still fails.
    closure_entry: Option<Arc<[Func]>>,
}

impl RaisingCheck {
    pub(super) fn new(diagnostic: Diagnostic) -> Self {
        Self {
            diagnostic,
            closure_entry: None,
        }
    }
}

/// A missing direct dependency in a catch is a terminal call-site refusal.
/// Process the first one in each block and remove newly unreachable tails
/// before the ordinary cascade inspects them.
pub(in crate::hir) fn stop_missing(lowered: &mut Lowered, present: &FxHashSet<String>) {
    if lowered.arrivals.catch_calls.is_empty() {
        return;
    }
    let mut cuts = Vec::new();
    for (index, func) in lowered.program.funcs.iter().enumerate() {
        let Some(sites) = lowered.arrivals.catch_calls.get(&func.name) else {
            continue;
        };
        let mut function_cuts = Vec::new();
        for (block, body) in func.blocks.iter().enumerate() {
            if let Some((at, name)) = body.ops.iter().enumerate().find_map(|(at, value)| {
                if sites.contains_key(value)
                    && let OpKind::Call { callee, .. } = &func.value(*value).kind
                {
                    return refused::missing_callee(callee, present).map(|name| (at, name));
                }
                None
            }) {
                let why = why_a_callee_is_missing(&lowered.program, name);
                function_cuts.push((block, at, format!("it calls `{name}`, {why}")));
            }
        }
        if !function_cuts.is_empty() {
            cuts.push((index, function_cuts));
        }
    }
    for (index, cuts) in cuts {
        let func = &mut lowered.program.funcs[index];
        for (block, at, reason) in cuts {
            refused::stop_at_call(func, block, at, reason);
        }
        dce::prune_unreachable(func);
    }
}

/// Check the deferred raising obligations after availability has settled.
/// A placed call is still here only when its named target really exists.
pub(in crate::hir) fn refuse_uncarried(lowered: &mut Lowered) -> bool {
    let mut refused = false;
    let mut fallback = BTreeMap::new();
    lowered.program.funcs.retain(|func| {
        let Some(sites) = lowered.arrivals.catch_calls.get(&func.name) else {
            return true;
        };
        let check = func
            .blocks
            .iter()
            .flat_map(|block| &block.ops)
            .filter(|&&value| {
                matches!(
                    func.value(value).kind,
                    OpKind::Call {
                        callee: Callee::Direct(_),
                        ..
                    }
                )
            })
            .find_map(|value| sites.get(value).and_then(Option::as_ref));
        let Some(check) = check else {
            return true;
        };
        if let Some(entries) = &check.closure_entry {
            for entry in entries.iter() {
                fallback.insert(entry.name.clone(), entry.clone());
            }
        } else {
            lowered.program.uncompiled.push(Uncompiled::refused(
                func.name.clone(),
                check.diagnostic.message.clone(),
            ));
            lowered.diagnostics.push(check.diagnostic.clone());
        }
        refused = true;
        false
    });
    for func in &mut lowered.program.funcs {
        if let Some(entry) = fallback.remove(&func.name) {
            *func = entry;
        }
    }
    lowered.program.funcs.extend(fallback.into_values());
    refused
}

impl FuncBuilder<'_> {
    pub(super) fn is_in_catch(&self, location: Location) -> bool {
        self.catch.bodies.iter().rev().any(|body| {
            let body = self.location(*body);
            body.file == location.file
                && body.span.start <= location.span.start
                && location.span.end <= body.span.end
        })
    }

    pub(super) fn take_catch_raising_check(&mut self, location: Location) -> Option<Diagnostic> {
        if self
            .catch
            .raising_check
            .as_ref()
            .is_some_and(|check| check.primary == location)
        {
            self.catch.raising_check.take()
        } else {
            None
        }
    }

    pub(super) fn has_catch_raising_checks(&self, name: &str) -> bool {
        self.arrivals
            .catch_calls
            .get(name)
            .is_some_and(|sites| sites.values().any(Option::is_some))
    }

    pub(super) fn keep_raising_closure_fallback(
        &mut self,
        name: &str,
        entry: impl FnOnce() -> Vec<Func>,
    ) {
        if !self.has_catch_raising_checks(name) {
            return;
        }
        let entry: Arc<[Func]> = entry().into();
        for check in self
            .arrivals
            .catch_calls
            .get_mut(name)
            .into_iter()
            .flat_map(FxHashMap::values_mut)
            .flatten()
        {
            check.closure_entry = Some(Arc::clone(&entry));
        }
    }

    /// A missing declaration has no direct name for dependency settlement.
    /// Its method receiver and supplied arguments have already been evaluated.
    pub(super) fn stop_at_missing_method(
        &mut self,
        call: NodeId,
        diagnostic: Diagnostic,
        ty: HirType,
    ) -> ValueId {
        self.take_catch_raising_check(diagnostic.primary);
        let origin = self.origin(call);
        let reason = self.push(
            OpKind::ConstString(diagnostic.message.into()),
            HirType::Managed(ManagedType::String),
            origin.clone(),
        );
        self.runtime_call("nts_refused", vec![reason], HirType::Void, origin.clone());
        self.terminate(Terminator::Unreachable);
        // As for a call returning never, expression lowering can finish in
        // a block with no predecessor. Preparation removes that continuation.
        let after = self.new_block();
        self.switch_to(after);
        self.push(OpKind::ConstUndefined, ty, origin)
    }
}
