//! Source catch ownership of a placed call, through dependency settlement.

use super::super::{
    Block, BlockId, Callee, Func, Uncompiled, dce, refused, verify, why_a_callee_is_missing,
};
use super::module_evaluation::StatementCut;
use super::{
    Diagnostic, FuncBuilder, HirType, Lowered, ManagedType, NodeId, OpKind, Terminator, ValueId,
};
use nts_diagnostics::Location;
use rustc_hash::{FxHashMap, FxHashSet};
use std::collections::BTreeMap;
use std::ops::Range;
use std::sync::Arc;

/// A value is present only if the builder placed the direct call inside a
/// source catch, or on a path one shape of a value of unknown type takes
/// ([`FuncBuilder::on_one_arrival`]). A raising check waits for the ordinary
/// callee to settle.
pub(in crate::hir) type Sites = FxHashMap<ValueId, Option<RaisingCheck>>;

#[derive(Debug, Default)]
pub(super) struct Context {
    pub(super) bodies: Vec<NodeId>,
    pub(super) sites: Sites,
    /// Inside [`FuncBuilder::on_one_arrival`].
    pub(super) one_arrival: bool,
    pub(super) raising_check: Option<Diagnostic>,
    pub(super) guarded_calls: Vec<FxHashMap<NodeId, Diagnostic>>,
    pub(super) module_statements: Vec<ModuleStatement>,
    pub(super) unobserved_constants: Vec<crate::hir::linked_sources::Constant>,
    pub(super) module_raising_sites: FxHashSet<Location>,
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

/// A source statement can be skipped without changing the initializer's
/// surrounding control flow. Its continuation stays available until the check
/// either approves the statement or takes that bypass.
#[derive(Debug, Clone)]
pub(in crate::hir) struct ModuleStatement {
    pub(super) entry: BlockId,
    pub(super) continuation: BlockId,
    pub(super) values: Range<usize>,
    pub(super) cut: StatementCut,
}

pub(in crate::hir) fn placed_blocks(
    func: &Func,
    protect_continuations: bool,
) -> impl Iterator<Item = (usize, &Block)> {
    let reachable = protect_continuations.then(|| verify::reachable_blocks(func));
    func.blocks.iter().enumerate().filter(move |(index, _)| {
        reachable.as_ref().is_none_or(|blocks| {
            blocks.contains(&BlockId(u32::try_from(*index).unwrap_or(u32::MAX)))
        })
    })
}

fn prune_function(func: &mut Func, statements: Option<&mut Vec<ModuleStatement>>) {
    let Some(statements) = statements.filter(|statements| !statements.is_empty()) else {
        dce::prune_unreachable(func);
        return;
    };
    let mut roots = vec![BlockId(0)];
    roots.extend(statements.iter().map(|statement| statement.continuation));
    if let Some(moved) = dce::prune_unreachable_from(func, roots) {
        statements.retain_mut(|statement| {
            let Some(entry) = moved[statement.entry.0 as usize] else {
                return false;
            };
            let Some(continuation) = moved[statement.continuation.0 as usize] else {
                unreachable!("a statement's continuation is a protected root");
            };
            statement.entry = entry;
            statement.continuation = continuation;
            true
        });
    }
}

pub(in crate::hir) fn prune_unreachable(lowered: &mut Lowered) {
    for func in &mut lowered.program.funcs {
        let statements = lowered.arrivals.module_statements.get_mut(&func.name);
        prune_function(func, statements);
    }
}

pub(in crate::hir) fn has_raising_checks(lowered: &Lowered) -> bool {
    lowered
        .arrivals
        .catch_calls
        .values()
        .any(|sites| sites.values().any(Option::is_some))
}

/// Whether the call `value` of `func` is one of [`Sites`], so that losing its
/// callee stops the call rather than refusing the function ([`stop_missing`]).
pub(in crate::hir) fn owns(lowered: &Lowered, func: &str, value: ValueId) -> bool {
    lowered
        .arrivals
        .catch_calls
        .get(func)
        .is_some_and(|sites| sites.contains_key(&value))
}

/// A missing direct dependency at one of [`Sites`] is a terminal call-site refusal.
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
        for (block, body) in placed_blocks(
            func,
            lowered.arrivals.module_statements.contains_key(&func.name),
        ) {
            if let Some((at, name)) = body.ops.iter().enumerate().find_map(|(at, value)| {
                sites
                    .contains_key(value)
                    .then(|| refused::missing_callee(func, *value, present))
                    .flatten()
                    .map(|name| (at, name))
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
        prune_function(func, lowered.arrivals.module_statements.get_mut(&func.name));
    }
}

/// Apply one wave of surviving checks from the same availability snapshot.
/// Module evaluation refuses the source statement. Each other body is still
/// whole here, so removing it also removes the promise of a resumption.
pub(in crate::hir) fn refuse_uncarried(lowered: &mut Lowered) -> bool {
    let mut refused = Vec::new();
    let mut cuts = Vec::new();
    for (index, func) in lowered.program.funcs.iter().enumerate() {
        let Some(sites) = lowered.arrivals.catch_calls.get(&func.name) else {
            continue;
        };
        let statements = lowered.arrivals.module_statements.get(&func.name);
        let checks = placed_raising_checks(func, sites, statements.is_some());
        if let Some(statements) = statements {
            let checks: Vec<_> = checks.collect();
            for (at, statement) in statements.iter().enumerate() {
                if let Some((_, check)) = checks
                    .iter()
                    .find(|(value, _)| statement.values.contains(&(value.0 as usize)))
                {
                    cuts.push((index, at, check.diagnostic.clone()));
                }
            }
        } else if let Some((_, check)) = checks.into_iter().next() {
            debug_assert!(!super::evaluates_module_scope(&func.name));
            refused.push((func.name.clone(), check.clone()));
        }
    }
    if refused.is_empty() && cuts.is_empty() {
        return false;
    }
    let regions = cut_module_statements(lowered, cuts);
    let is_cut_declaration = |func: &Func| {
        !super::evaluates_module_scope(&func.name)
            && regions
                .iter()
                .any(|region| contains(*region, func.origin.location))
    };
    let mut fallback = BTreeMap::new();
    let mut removed = FxHashSet::default();
    for (name, check) in refused {
        removed.insert(name.clone());
        if let Some(entries) = check.closure_entry {
            for entry in entries.iter() {
                fallback.insert(entry.name.clone(), entry.clone());
            }
        } else {
            lowered
                .program
                .uncompiled
                .push(Uncompiled::refused(name, check.diagnostic.message.clone()));
            lowered.diagnostics.push(check.diagnostic);
        }
    }
    lowered.program.funcs.retain_mut(|func| {
        if removed.contains(&func.name) {
            return false;
        }
        // A directly named declaration inside a cut statement has no
        // GlobalGet for the stale binding check to see.
        if is_cut_declaration(func) {
            lowered.program.uncompiled.push(Uncompiled::refused(
                func.name.clone(),
                "its declaration belongs to a statement module evaluation skips".to_owned(),
            ));
            removed.insert(func.name.clone());
            return false;
        }
        if let Some(entry) = fallback.remove(&func.name) {
            *func = entry;
            removed.insert(func.name.clone());
        }
        true
    });
    for entry in fallback
        .into_values()
        .filter(|func| !is_cut_declaration(func))
    {
        removed.insert(entry.name.clone());
        lowered.program.funcs.push(entry);
    }
    for name in removed {
        lowered.arrivals.catch_calls.remove(&name);
    }
    prune_unreachable(lowered);
    true
}

fn placed_raising_checks<'a>(
    func: &'a Func,
    sites: &'a Sites,
    protect_continuations: bool,
) -> impl Iterator<Item = (ValueId, &'a RaisingCheck)> {
    placed_blocks(func, protect_continuations)
        .flat_map(|(_, block)| &block.ops)
        .filter_map(|&value| {
            let check = sites.get(&value)?.as_ref()?;
            matches!(
                func.value(value).kind,
                OpKind::Call {
                    callee: Callee::Direct(_),
                    ..
                }
            )
            .then_some((value, check))
        })
}

fn cut_module_statements(
    lowered: &mut Lowered,
    cuts: Vec<(usize, usize, Diagnostic)>,
) -> Vec<Location> {
    let mut reports = Vec::new();
    for (index, at, diagnostic) in cuts.into_iter().rev() {
        let func = &mut lowered.program.funcs[index];
        let Some(statements) = lowered.arrivals.module_statements.get_mut(&func.name) else {
            unreachable!("only a module evaluation statement can be cut");
        };
        let statement = statements.remove(at);
        let calls: std::collections::BTreeSet<_> = func.values[statement.values]
            .iter()
            .filter_map(|op| match &op.kind {
                OpKind::Call {
                    callee: Callee::Direct(name),
                    ..
                } => Some(name.clone()),
                _ => None,
            })
            .collect();
        let entry = &mut func.blocks[statement.entry.0 as usize];
        entry.ops.clear();
        entry.terminator = Terminator::Jump {
            target: statement.continuation,
            args: Vec::new(),
        };
        reports.push((
            statement.cut,
            diagnostic,
            calls.into_iter().collect::<Vec<_>>(),
        ));
    }
    reports
        .into_iter()
        .rev()
        .flat_map(|(cut, diagnostic, calls)| {
            cut.report(lowered, diagnostic, &calls);
            cut.evaluated_regions
        })
        .collect()
}

fn contains(body: Location, location: Location) -> bool {
    body.file == location.file
        && body.span.start <= location.span.start
        && location.span.end <= body.span.end
}

impl FuncBuilder<'_> {
    pub(super) fn is_in_catch(&self, location: Location) -> bool {
        self.catch
            .bodies
            .iter()
            .rev()
            .any(|body| contains(self.location(*body), location))
    }

    /// Lower the path a value of unknown type takes when it is one thing the
    /// program makes. A call there of a body that is refused, or that nothing
    /// has, stops by name where it would run: the function is whole for every
    /// other value, which a refusal of it would take away.
    pub(super) fn on_one_arrival<T>(&mut self, lower: impl FnOnce(&mut Self) -> T) -> T {
        let outer = std::mem::replace(&mut self.catch.one_arrival, true);
        let lowered = lower(self);
        self.catch.one_arrival = outer;
        lowered
    }

    /// Whether a direct call placed at `location` stops by name where its body
    /// is missing, rather than taking its caller with it.
    pub(super) fn stops_where_missing(&self, location: Location) -> bool {
        self.catch.one_arrival || self.is_in_catch(location)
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
