//! The functions a module that waits is evaluated by.
//!
//! ```text
//! module{m}#evaluate   its statements: an async body where they await, and
//!                      otherwise a function answering whether they succeeded
//! module{m}#run        #evaluate, then settle what waits for m
//! module{m}#step       run m if it waits and nothing holds it back any more
//! module{m}#visit      `import()` reached m: visit what it imports, then step
//! module{m}#deliver    settle an `import()` of m once m's component settles
//! modules{c}#fail      a member of component c threw
//! module#advance       step every waiting module, in the order they began
//! module#unsettled     whether the program ended before its modules did
//! ```
//!
//! `module#init` still runs what waits for nothing at its place in the order,
//! and calls `#run` at the place of each module that awaits and waits for no
//! other. Everything after that happens in the microtask in which an `#evaluate`
//! settles: `#run` marks its module, and one `#advance` starts every module that
//! frees, exactly the specification's sorted `[[AsyncEvaluationOrder]]` list.
//!
//! One pass over the waiting modules is enough, because a module is ordered
//! after everything it waits for.

use rustc_hash::{FxHashMap, FxHashSet};

use super::super::exceptions::{Exit, Handler};
use super::super::module_evaluation::{
    EVALUATED, EVALUATING, FAILED, StatementCut, module_evaluate_name,
};
use super::super::suspended_bodies::AsyncResult;
use super::super::{
    Absent, BinOp, BlockId, Callee, Copy, Diagnostic, Facts, Func, FuncBuilder, HirType,
    LayoutCollector, Lowered, LoweringSnapshot, ManagedType, NO_FOREIGN, NodeId, Op, OpKind,
    Origin, Param, ParamShape, Shared, Terminator, ValueId,
};
use super::{Component, INT, Plan, RUNNING, Root, WAITING, Wait, Waiting};

/// Whether the program ended with a module still waiting, said on stderr: what
/// an executable's launcher asks once nothing is left to run.
pub const UNSETTLED: &str = "module#unsettled";

const ADVANCE: &str = "module#advance";

fn own(module: usize, which: &str) -> String {
    format!("module{module}#{which}")
}

fn fail_name(component: usize) -> String {
    format!("modules{component}#fail")
}

fn void_promise() -> HirType {
    HirType::Managed(ManagedType::Promise(Box::new(HirType::Void)))
}

/// Every function but the `#evaluate`s, which hold source statements and are
/// lowered with the other modules' ([`super::super::module_evaluation`]).
pub(in crate::hir::lower) fn lower_functions(
    layout_collector: &mut LayoutCollector,
    snapshot: &LoweringSnapshot<'_>,
    shared: &Shared,
    lowered: &mut Lowered,
    wanted: &mut std::collections::BTreeSet<usize>,
) {
    let Some(plan) = shared.module.waiting.as_deref() else {
        return;
    };
    let mut emit =
        |at: usize, lower: &dyn Fn(&mut FuncBuilder<'_>, &Origin) -> Result<Func, Diagnostic>| {
            let mut builder = shared.builder(
                snapshot,
                NO_FOREIGN.get_or_init(FxHashMap::default),
                Copy::default(),
            );
            let origin = builder.origin(snapshot.modules[at].root);
            match lower(&mut builder, &origin) {
                Ok(func) => lowered.program.funcs.push(func),
                Err(diagnostic) => lowered.cut_module_evaluation(diagnostic),
            }
            builder.harvest(wanted, &mut lowered.arrivals);
            layout_collector.collect(&mut lowered.program, builder.layouts.into_layouts());
        };
    let mut first = None;
    for (at, waiting) in plan.modules.iter().enumerate() {
        let Some(waiting) = waiting else { continue };
        first.get_or_insert(at);
        if waiting.awaits {
            emit(at, &|builder, origin| {
                builder.lower_module_run(plan, at, origin)
            });
        }
        if waiting.order.is_some() {
            emit(at, &|builder, origin| {
                Ok(builder.lower_module_visit(plan, at, origin))
            });
        }
        if waiting.order.is_some() || !waiting.waits.is_empty() {
            emit(at, &|builder, origin| {
                Ok(builder.lower_module_step(plan, at, origin))
            });
        }
    }
    let Some(first) = first else { return };
    for (id, component) in plan.components.iter().enumerate() {
        let Some(component) = component else { continue };
        let at = plan
            .component
            .iter()
            .position(|of| *of == id)
            .unwrap_or(first);
        emit(at, &|builder, origin| {
            Ok(builder.lower_modules_fail(id, component, origin))
        });
    }
    for (at, namespace) in shared.module.roles.namespace.iter().enumerate() {
        if namespace.is_some() && plan.holds(at) {
            emit(at, &|builder, origin| {
                builder.lower_module_deliver(plan, at, origin)
            });
        }
    }
    emit(first, &|builder, origin| {
        Ok(builder.lower_modules_advance(plan, origin))
    });
    if plan
        .components
        .iter()
        .flatten()
        .any(|it| it.ends_the_program)
    {
        emit(first, &|builder, origin| {
            Ok(builder.lower_modules_unsettled(plan, origin))
        });
    }
}

impl Plan {
    /// Where `module#init` starts the modules that await and wait for nothing:
    /// before which of `statements`, which are in evaluation order.
    pub(in crate::hir::lower) fn starts(
        &self,
        graph: &super::Graph,
        probe: &FuncBuilder<'_>,
        statements: &[NodeId],
    ) -> Vec<(usize, usize)> {
        self.startup
            .iter()
            .filter(|&&at| {
                self.modules[at]
                    .as_ref()
                    .is_some_and(|it| it.waits.is_empty())
            })
            .map(|&at| {
                let before = statements
                    .iter()
                    .position(|statement| {
                        graph
                            .module_of(probe, *statement)
                            .is_some_and(|module| graph.position[module] > graph.position[at])
                    })
                    .unwrap_or(statements.len());
                (before, at)
            })
            .collect()
    }
}

impl FuncBuilder<'_> {
    /// Lower what follows as the body of a module that awaits, where the module
    /// `statement` is written in does: with a promise its throws reject.
    pub(in crate::hir::lower) fn enter_module_of(&mut self, statement: NodeId) {
        if self
            .snapshot
            .async_modules()
            .is_some_and(|graph| graph.suspends(self, statement))
        {
            let origin = self.origin(statement);
            self.begin_void_async(&origin);
        }
    }

    fn begin_void_async(&mut self, origin: &Origin) -> ValueId {
        let promise = self.runtime_call(
            "nts_promise_new",
            Vec::new(),
            void_promise(),
            origin.clone(),
        );
        self.async_result = Some(AsyncResult {
            promise,
            payload: HirType::Void,
            absent: Absent::Impossible,
            written: None,
        });
        promise
    }

    fn end_void_async(&mut self, promise: ValueId, origin: &Origin) {
        self.runtime_call(
            "nts_promise_fulfill_void",
            vec![promise],
            HirType::Void,
            origin.clone(),
        );
        self.terminate(Terminator::Return(Some(promise)));
    }

    /// `module#init` reached `at`, which awaits and waits for no other module.
    pub(in crate::hir::lower) fn start_module(&mut self, at: usize, origin: &Origin) {
        if !self.is_terminated() {
            self.call_module(own(at, "run"), Vec::new(), void_promise(), origin);
        }
    }

    /// `module{at}#evaluate` of a module that awaits: its statements as an
    /// `async` body, whose variables stay the globals they are.
    pub(in crate::hir::lower) fn lower_awaiting_module(
        &mut self,
        plan: &Plan,
        at: usize,
        statements: &[NodeId],
        refused: &FxHashSet<u32>,
        pending: &FxHashMap<NodeId, StatementCut>,
    ) -> Result<Func, Diagnostic> {
        let origin = self.origin(self.snapshot.modules[at].root);
        let promise = self.begin_void_async(&origin);
        let entry = self.bindings.clone();
        let frame = self.handled_statements(statements, refused, pending)?;
        if !self.is_terminated() {
            self.end_void_async(promise, &origin);
        }
        if let Some(caught) = frame.block {
            let thrown = self.open_handler(caught, &frame, &entry, &origin);
            self.switch_to(caught);
            self.runtime_call(
                "nts_promise_reject_value",
                vec![promise, thrown],
                HirType::Void,
                origin.clone(),
            );
            self.terminate(Terminator::Return(Some(promise)));
        }
        if let Some(stopped_at) = plan.modules[at].as_ref().and_then(|it| it.stopped_at) {
            self.note_each_await(stopped_at);
        }
        Ok(self.finish(
            module_evaluate_name(at),
            Vec::new(),
            void_promise(),
            origin,
            false,
        ))
    }

    /// Store before each `await` what to say if it is the program's last.
    ///
    /// The text is a constant, so this is one store of a static address where a
    /// module of an executable is about to suspend.
    fn note_each_await(&mut self, stopped_at: u32) {
        let mut locations = nts_diagnostics::SourceLocations::new(&self.snapshot.sources);
        for block in 0..self.blocks.len() {
            let mut noted = Vec::new();
            for value in std::mem::take(&mut self.blocks[block].ops) {
                let awaited = &self.values[value.0 as usize];
                // A plain value in hand always answers.
                let stops = matches!(awaited.kind, OpKind::Await { promise, .. }
                    if self.values[promise.0 as usize].ty.is_managed());
                let origin = awaited.origin.clone();
                if stops && let Some((uri, line, _)) = locations.source_position(&origin.location) {
                    let file = uri
                        .split_once(":///")
                        .map_or(uri.as_str(), |(_, path)| path);
                    let text =
                        format!("Warning: Detected unsettled top-level await at {file}:{line}");
                    let mut push = |kind, ty| {
                        let id = ValueId(u32::try_from(self.values.len()).unwrap_or(u32::MAX));
                        self.values.push(Op {
                            kind,
                            ty,
                            origin: origin.clone(),
                        });
                        noted.push(id);
                        id
                    };
                    let text = push(
                        OpKind::ConstString(text.into()),
                        HirType::Managed(ManagedType::String),
                    );
                    push(
                        OpKind::GlobalSet {
                            global: stopped_at,
                            value: text,
                        },
                        HirType::Void,
                    );
                }
                noted.push(value);
            }
            self.blocks[block].ops = noted;
        }
    }

    fn read(&mut self, global: u32, ty: HirType, origin: &Origin) -> ValueId {
        self.push(OpKind::GlobalGet(global), ty, origin.clone())
    }

    fn write(&mut self, global: u32, value: ValueId, origin: &Origin) {
        self.push(
            OpKind::GlobalSet { global, value },
            HirType::Void,
            origin.clone(),
        );
    }

    fn mark(&mut self, global: u32, value: i32, origin: &Origin) {
        let value = self.small(value, origin);
        self.write(global, value, origin);
    }

    /// Continue where `global op value` holds, and go to `otherwise` where not.
    fn require(&mut self, global: u32, op: BinOp, value: i32, otherwise: BlockId, origin: &Origin) {
        let held = self.read(global, INT, origin);
        let value = self.small(value, origin);
        let holds = self.compare(op, held, value, origin);
        self.require_that(holds, otherwise);
    }

    fn require_that(&mut self, holds: ValueId, otherwise: BlockId) {
        let next = self.new_block();
        self.terminate(Terminator::Branch {
            cond: holds,
            then_target: next,
            then_args: Vec::new(),
            else_target: otherwise,
            else_args: Vec::new(),
        });
        self.switch_to(next);
    }

    fn call_module(
        &mut self,
        name: String,
        args: Vec<ValueId>,
        returns: HirType,
        origin: &Origin,
    ) -> ValueId {
        self.push(
            OpKind::Call {
                callee: Callee::Direct(name),
                args,
                frame: None,
            },
            returns,
            origin.clone(),
        )
    }

    /// A member of `component` threw `error`: whoever waits for the component
    /// is told when it is next stepped.
    fn fail_modules(&mut self, component: usize, error: ValueId, origin: &Origin) {
        self.call_module(fail_name(component), vec![error], HirType::Void, origin);
    }

    /// `at` ran to its end; its component has settled if it is the root.
    fn complete_module(&mut self, plan: &Plan, at: usize, origin: &Origin) {
        let (Some(waiting), Some(component)) = (&plan.modules[at], plan.component_of(at)) else {
            return;
        };
        self.mark(waiting.state, state(EVALUATED), origin);
        let done = self.new_block();
        match component.root {
            Root::Known(root) if root != at => {
                self.jump_to(done);
                self.switch_to(done);
                return;
            }
            Root::Known(_) => {}
            Root::Visited(root) => {
                self.require(root, BinOp::Eq, one_past(at), done, origin);
            }
        }
        // A member's failure settled it first.
        self.require(component.outcome, BinOp::Eq, 0, done, origin);
        self.mark(component.outcome, state(EVALUATED), origin);
        if let Some(capability) = component.capability {
            let promise = self.read(capability, void_promise(), origin);
            let none = self.is_none(promise, void_promise(), origin);
            let (none, some) = self.split_on(none);
            self.switch_to(some);
            self.runtime_call(
                "nts_promise_fulfill_void",
                vec![promise],
                HirType::Void,
                origin.clone(),
            );
            self.jump_to(done);
            self.switch_to(none);
        }
        self.jump_to(done);
        self.switch_to(done);
    }

    fn lower_module_run(
        &mut self,
        plan: &Plan,
        at: usize,
        origin: &Origin,
    ) -> Result<Func, Diagnostic> {
        let root = self.snapshot.modules[at].root;
        let promise = self.begin_void_async(origin);
        if let Some(waiting) = &plan.modules[at] {
            self.mark(waiting.state, RUNNING, origin);
        }
        let body = self.call_module(module_evaluate_name(at), Vec::new(), void_promise(), origin);
        let settled = self.new_block();
        self.answer_when_settled(
            root,
            body,
            origin,
            |this| {
                this.complete_module(plan, at, origin);
                this.jump_to(settled);
                Ok(())
            },
            |this, reason| {
                this.fail_modules(plan.component[at], reason, origin);
                this.jump_to(settled);
            },
        )?;
        self.switch_to(settled);
        self.call_module(ADVANCE.to_owned(), Vec::new(), HirType::Void, origin);
        self.end_void_async(promise, origin);
        Ok(self.finish(
            own(at, "run"),
            Vec::new(),
            void_promise(),
            origin.clone(),
            false,
        ))
    }

    /// Await `promise` and continue in one of two ways, each of which ends its
    /// own block.
    fn answer_when_settled(
        &mut self,
        root: NodeId,
        promise: ValueId,
        origin: &Origin,
        fulfilled: impl FnOnce(&mut Self) -> Result<(), Diagnostic>,
        rejected: impl FnOnce(&mut Self, ValueId),
    ) -> Result<(), Diagnostic> {
        let entry = self.bindings.clone();
        self.exits.push(Exit::Handler(Handler::empty()));
        let awaited = self.await_operand(root, promise, &HirType::Void);
        let Some(Exit::Handler(frame)) = self.exits.pop() else {
            unreachable!("pushed immediately above")
        };
        awaited?;
        fulfilled(self)?;
        if let Some(handler) = frame.block {
            let reason = self.open_handler(handler, &frame, &entry, origin);
            self.switch_to(handler);
            rejected(self, reason);
        }
        Ok(())
    }

    fn lower_module_step(&mut self, plan: &Plan, at: usize, origin: &Origin) -> Func {
        let done = self.new_block();
        if let (Some(waiting), Some(component)) = (&plan.modules[at], plan.component_of(at)) {
            self.require(waiting.state, BinOp::Eq, WAITING, done, origin);
            // Another member failed: this one never runs.
            self.require(component.outcome, BinOp::Eq, 0, done, origin);
            self.step_over_waits(plan, at, waiting, done, origin);
            if waiting.awaits {
                self.call_module(own(at, "run"), Vec::new(), void_promise(), origin);
            } else {
                self.mark(waiting.state, state(EVALUATING), origin);
                let ok =
                    self.call_module(module_evaluate_name(at), Vec::new(), HirType::Bool, origin);
                self.require_that(ok, done);
                self.complete_module(plan, at, origin);
            }
        }
        self.jump_to(done);
        self.switch_to(done);
        self.terminate(Terminator::Return(None));
        self.finish(
            own(at, "step"),
            Vec::new(),
            HirType::Void,
            origin.clone(),
            false,
        )
    }

    /// Continue where nothing holds `at` back. Leave for `done` where something
    /// still does, or where what it waited for failed, which fails it too: at
    /// once, whatever else it waits for.
    fn step_over_waits(
        &mut self,
        plan: &Plan,
        at: usize,
        waiting: &Waiting,
        done: BlockId,
        origin: &Origin,
    ) {
        for wait in &waiting.waits {
            let Wait::Component(depended) = wait else {
                continue;
            };
            self.inherit_the_failure_of(plan, at, *depended, done, origin);
        }
        for wait in &waiting.waits {
            match wait {
                Wait::Component(depended) => {
                    if let Some(depended) = &plan.components[*depended] {
                        self.require(depended.outcome, BinOp::Ne, 0, done, origin);
                    }
                }
                Wait::Module(member) => {
                    let Some(member) = &plan.modules[*member] else {
                        continue;
                    };
                    let (Some(theirs), Some(ours)) = (member.order, waiting.order) else {
                        self.require(member.state, BinOp::Eq, state(EVALUATED), done, origin);
                        continue;
                    };
                    // Visited by `import()`: held back by a member that began to
                    // wait first, and not by one still being visited above this.
                    let next = self.new_block();
                    self.require(member.state, BinOp::Ge, WAITING, next, origin);
                    let theirs = self.read(theirs, INT, origin);
                    let ours = self.read(ours, INT, origin);
                    let first = self.compare(BinOp::Lt, theirs, ours, origin);
                    self.terminate(Terminator::Branch {
                        cond: first,
                        then_target: done,
                        then_args: Vec::new(),
                        else_target: next,
                        else_args: Vec::new(),
                    });
                    self.switch_to(next);
                }
            }
        }
    }

    /// Fail `at` and leave for `done` where the component `depended` failed.
    fn inherit_the_failure_of(
        &mut self,
        plan: &Plan,
        at: usize,
        depended: usize,
        done: BlockId,
        origin: &Origin,
    ) {
        let Some(component) = &plan.components[depended] else {
            return;
        };
        let failed = self.new_block();
        self.require(component.outcome, BinOp::Ne, state(FAILED), failed, origin);
        let next = self.current;
        self.switch_to(failed);
        let error = self.read(component.error, HirType::Erased, origin);
        self.fail_modules(plan.component[at], error, origin);
        self.jump_to(done);
        self.switch_to(next);
    }

    /// `InnerModuleEvaluation`, for a module startup did not reach: whether its
    /// component has not failed.
    fn lower_module_visit(&mut self, plan: &Plan, at: usize, origin: &Origin) -> Func {
        let done = self.new_block();
        if let (Some(waiting), Some(component)) = (&plan.modules[at], plan.component_of(at)) {
            self.require(waiting.state, BinOp::Eq, 0, done, origin);
            self.mark(waiting.state, state(EVALUATING), origin);
            if let Root::Visited(root) = component.root {
                let known = self.new_block();
                self.require(root, BinOp::Eq, 0, known, origin);
                self.mark(root, one_past(at), origin);
                self.jump_to(known);
                self.switch_to(known);
            }
            let mut visited = FxHashSet::default();
            let imports: Vec<usize> = self.snapshot.modules[at]
                .imports
                .iter()
                .map(|to| to.0 as usize)
                .filter(|to| visited.insert(*to))
                .collect();
            for to in imports {
                self.visit_import(plan, at, to, done, origin);
            }
            self.mark(waiting.state, WAITING, origin);
            if let (Some(order), Some(count)) = (waiting.order, plan.visited) {
                let place = self.read(count, INT, origin);
                self.write(order, place, origin);
                let one = self.small(1, origin);
                let next = self.push(
                    OpKind::Binary {
                        op: BinOp::Add,
                        lhs: place,
                        rhs: one,
                    },
                    INT,
                    origin.clone(),
                );
                self.write(count, next, origin);
            }
            self.call_module(own(at, "step"), Vec::new(), HirType::Void, origin);
            self.jump_to(done);
            self.switch_to(done);
            let outcome = self.read(component.outcome, INT, origin);
            let failed = self.small(state(FAILED), origin);
            let ok = self.compare(BinOp::Ne, outcome, failed, origin);
            self.terminate(Terminator::Return(Some(ok)));
        }
        self.finish(
            own(at, "visit"),
            Vec::new(),
            HirType::Bool,
            origin.clone(),
            false,
        )
    }

    fn visit_import(&mut self, plan: &Plan, at: usize, to: usize, done: BlockId, origin: &Origin) {
        if let Some(lazy) = self.module.evaluated.get(to).copied().flatten() {
            // Nothing below it waits, so it is evaluated here and now.
            let ok = self.call_module(module_evaluate_name(to), Vec::new(), HirType::Bool, origin);
            let (next, failed) = self.split_on(ok);
            self.switch_to(failed);
            let error = self.read(lazy.error, HirType::Erased, origin);
            self.fail_modules(plan.component[at], error, origin);
            self.jump_to(done);
            self.switch_to(next);
            return;
        }
        if plan.modules[to]
            .as_ref()
            .is_some_and(|it| it.order.is_some())
        {
            let ok = self.call_module(own(to, "visit"), Vec::new(), HirType::Bool, origin);
            if plan.component[to] == plan.component[at] {
                self.require_that(ok, done);
                return;
            }
        }
        if plan.component[to] != plan.component[at] {
            self.inherit_the_failure_of(plan, at, plan.component[to], done, origin);
        }
    }

    fn lower_modules_fail(&mut self, id: usize, component: &Component, origin: &Origin) -> Func {
        let error = self.push(OpKind::Param(0), HirType::Erased, origin.clone());
        let done = self.new_block();
        self.require(component.outcome, BinOp::Eq, 0, done, origin);
        self.write(component.error, error, origin);
        self.mark(component.outcome, state(FAILED), origin);
        let reject = |this: &mut Self, promise: ValueId| {
            this.runtime_call(
                "nts_promise_reject_value",
                vec![promise, error],
                HirType::Void,
                origin.clone(),
            );
        };
        if let Some(capability) = component.capability {
            let promise = self.read(capability, void_promise(), origin);
            let none = self.is_none(promise, void_promise(), origin);
            let (none, some) = self.split_on(none);
            self.switch_to(some);
            reject(self, promise);
            self.jump_to(none);
            self.switch_to(none);
        }
        if component.ends_the_program {
            // Nobody handles this one, which is how the runtime ends a program.
            let promise = self.runtime_call(
                "nts_promise_new",
                Vec::new(),
                void_promise(),
                origin.clone(),
            );
            reject(self, promise);
        }
        self.jump_to(done);
        self.switch_to(done);
        self.terminate(Terminator::Return(None));
        let params = vec![parameter("error", HirType::Erased, origin)];
        self.finish(fail_name(id), params, HirType::Void, origin.clone(), false)
    }

    fn lower_modules_advance(&mut self, plan: &Plan, origin: &Origin) -> Func {
        for &at in &plan.startup {
            if plan.modules[at]
                .as_ref()
                .is_some_and(|it| !it.waits.is_empty())
            {
                self.call_module(own(at, "step"), Vec::new(), HirType::Void, origin);
            }
        }
        // The others began in an order only the program's `import()`s decide.
        if let Some(count) = plan.visited {
            let head = self.new_block();
            let end = self.new_block();
            let place = self.push_block_param(head, INT, origin.clone());
            let zero = self.small(0, origin);
            self.terminate(Terminator::Jump {
                target: head,
                args: vec![zero],
            });
            self.switch_to(head);
            let visited = self.read(count, INT, origin);
            let more = self.compare(BinOp::Lt, place, visited, origin);
            self.require_that(more, end);
            for &at in &plan.on_import {
                let Some(order) = plan.modules[at].as_ref().and_then(|it| it.order) else {
                    continue;
                };
                let next = self.new_block();
                let theirs = self.read(order, INT, origin);
                let here = self.compare(BinOp::Eq, theirs, place, origin);
                self.require_that(here, next);
                self.call_module(own(at, "step"), Vec::new(), HirType::Void, origin);
                self.jump_to(next);
                self.switch_to(next);
            }
            let one = self.small(1, origin);
            let following = self.push(
                OpKind::Binary {
                    op: BinOp::Add,
                    lhs: place,
                    rhs: one,
                },
                INT,
                origin.clone(),
            );
            self.terminate(Terminator::Jump {
                target: head,
                args: vec![following],
            });
            self.switch_to(end);
        }
        self.terminate(Terminator::Return(None));
        self.finish(
            ADVANCE.to_owned(),
            Vec::new(),
            HirType::Void,
            origin.clone(),
            false,
        )
    }

    /// Settle an `import()` of `module`, whose promise is `promise`: now where
    /// its component has settled, and otherwise when it does. Leaves the builder
    /// where the module's namespace is what to fulfil it with.
    pub(in crate::hir::lower) fn settle_import_of(
        &mut self,
        plan: &Plan,
        module: usize,
        promise: ValueId,
        origin: &Origin,
    ) {
        let Some(component) = plan.component_of(module) else {
            return;
        };
        if plan.modules[module]
            .as_ref()
            .is_some_and(|it| it.order.is_some())
        {
            self.call_module(own(module, "visit"), Vec::new(), HirType::Bool, origin);
        }
        let waits = self.new_block();
        let settled = self.new_block();
        self.require(component.outcome, BinOp::Ne, 0, waits, origin);
        self.jump_to(settled);
        self.switch_to(waits);
        self.call_module(
            own(module, "deliver"),
            vec![promise],
            void_promise(),
            origin,
        );
        self.terminate(Terminator::Return(None));
        self.switch_to(settled);
        let failed = self.new_block();
        self.require(component.outcome, BinOp::Ne, state(FAILED), failed, origin);
        let fulfils = self.current;
        self.switch_to(failed);
        let error = self.read(component.error, HirType::Erased, origin);
        self.runtime_call(
            "nts_promise_reject_value",
            vec![promise, error],
            HirType::Void,
            origin.clone(),
        );
        self.terminate(Terminator::Return(None));
        self.switch_to(fulfils);
    }

    fn lower_module_deliver(
        &mut self,
        plan: &Plan,
        at: usize,
        origin: &Origin,
    ) -> Result<Func, Diagnostic> {
        let root = self.snapshot.modules[at].root;
        let (promise_ty, payload) = self.namespace_promise(at)?;
        let import = self.push(OpKind::Param(0), promise_ty.clone(), origin.clone());
        let own_promise = self.begin_void_async(origin);
        let Some(capability) = plan.component_of(at).and_then(|it| it.capability) else {
            return Err(self.unsupported(root, "an `import()` of a module with no promise"));
        };
        let held = self.read(capability, void_promise(), origin);
        let none = self.is_none(held, void_promise(), origin);
        let (none, some) = self.split_on(none);
        let joined = self.new_block();
        let settles = self.push_block_param(joined, void_promise(), origin.clone());
        self.switch_to(some);
        self.terminate(Terminator::Jump {
            target: joined,
            args: vec![held],
        });
        self.switch_to(none);
        let made = self.runtime_call(
            "nts_promise_new",
            Vec::new(),
            void_promise(),
            origin.clone(),
        );
        self.write(capability, made, origin);
        self.terminate(Terminator::Jump {
            target: joined,
            args: vec![made],
        });
        self.switch_to(joined);
        let served = self.new_block();
        self.answer_when_settled(
            root,
            settles,
            origin,
            |this| {
                this.fulfil_with_namespace(root, import, payload, origin)?;
                this.jump_to(served);
                Ok(())
            },
            |this, reason| {
                this.runtime_call(
                    "nts_promise_reject_value",
                    vec![import, reason],
                    HirType::Void,
                    origin.clone(),
                );
                this.jump_to(served);
            },
        )?;
        self.switch_to(served);
        self.end_void_async(own_promise, origin);
        let params = vec![parameter("import", promise_ty, origin)];
        Ok(self.finish(
            own(at, "deliver"),
            params,
            void_promise(),
            origin.clone(),
            false,
        ))
    }

    fn lower_modules_unsettled(&mut self, plan: &Plan, origin: &Origin) -> Func {
        let unsettled = self.new_block();
        for component in plan.components.iter().flatten() {
            if component.ends_the_program {
                self.require(component.outcome, BinOp::Ne, 0, unsettled, origin);
            }
        }
        let no = self.push(OpKind::ConstBool(false), HirType::Bool, origin.clone());
        self.terminate(Terminator::Return(Some(no)));
        self.switch_to(unsettled);
        for &at in &plan.startup {
            let Some(waiting) = &plan.modules[at] else {
                continue;
            };
            let Some(stopped_at) = waiting.stopped_at else {
                continue;
            };
            let next = self.new_block();
            self.require(waiting.state, BinOp::Eq, RUNNING, next, origin);
            let text = self.read(stopped_at, HirType::Managed(ManagedType::String), origin);
            let to_stderr = self.push(OpKind::ConstBool(true), HirType::Bool, origin.clone());
            self.runtime_call(
                "nts_console_write",
                vec![text, to_stderr],
                HirType::Void,
                origin.clone(),
            );
            self.jump_to(next);
            self.switch_to(next);
        }
        let yes = self.push(OpKind::ConstBool(true), HirType::Bool, origin.clone());
        self.terminate(Terminator::Return(Some(yes)));
        self.finish(
            UNSETTLED.to_owned(),
            Vec::new(),
            HirType::Bool,
            origin.clone(),
            // Exported as `module#init` is: the launcher is outside the program.
            true,
        )
    }

    /// End `module{at}#evaluate` with the error its statements threw: the
    /// component's, and `false`.
    pub(in crate::hir::lower) fn fail_waiting_module(
        &mut self,
        plan: &Plan,
        at: usize,
        thrown: ValueId,
        origin: &Origin,
    ) {
        self.fail_modules(plan.component[at], thrown, origin);
        let no = self.push(OpKind::ConstBool(false), HirType::Bool, origin.clone());
        self.terminate(Terminator::Return(Some(no)));
    }
}

fn parameter(name: &str, ty: HirType, origin: &Origin) -> Param {
    Param {
        name: name.to_owned(),
        shape: ParamShape::Ordinary,
        ty,
        origin: origin.clone(),
        known: Facts::TOP,
        written: None,
    }
}

/// A module's index as a component's root holds it, zero being none.
fn one_past(at: usize) -> i32 {
    i32::try_from(at + 1).unwrap_or(i32::MAX)
}

fn state(of: i128) -> i32 {
    i32::try_from(of).unwrap_or(i32::MAX)
}
