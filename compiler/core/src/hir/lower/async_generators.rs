//! Lower the body of an `async function*`, and the requests made of one.
//!
//! # Who settles
//!
//! Whoever steps an async generator is not standing there when the step ends,
//! so the **body** answers: it settles the promise of the step in progress,
//! which is in its own frame ([`OpKind::OwnFrame`]), where it yields, where it
//! finishes and where a throw leaves it. What [`crate::hir::suspend`] adds is
//! only the state machine: a [`OpKind::Yield`] here stops and nothing more.
//!
//! What it settles with depends on who can ask ([`super::queued_generators`]):
//!
//! ```text
//! direct   the element in `yielded`, and `done` as a number on the promise:
//!          one `for await` steps it, and no object is made
//! queued   an `IteratorResult` on a promise of the request's own: `next()`,
//!          `return()` and `throw()` are called by hand, and wait their turn
//! ```
//!
//! # The three functions of a queued class
//!
//! `#request` makes a request: it runs the generator, or finishes at once where
//! the body has, or queues where one is being served. `#take` moves the next
//! waiting request into the frame. `#drain` answers every request made of a
//! generator that has finished. They are the specification's
//! `AsyncGeneratorEnqueue`, `AsyncGeneratorStart`'s queue and
//! `AsyncGeneratorDrainQueue`, written once per class because the promise and
//! its `IteratorResult` are of that class.
//!
//! # Ticks
//!
//! `yield e` awaits `e`, `return e` awaits `e`, and a generator closed at a
//! `yield` awaits what `return()` was given before it leaves. Each is one
//! microtask even for a plain value, and other work can be seen to run in it.
//! A plain value is awaited in hand ([`crate::hir::settled`]): the tick, with
//! no promise made for it.

use super::exceptions::{Exit, Handler};
use super::iterable_walks::Walk;
use super::queued_generators::Answers;
use super::suspended_bodies::AsyncResult;
use super::{
    Absent, BinOp, BlockId, Callee, Copy, Diagnostic, Facts, Func, FuncBuilder, GeneratorKind,
    HirType, Layout, LayoutCollector, Lowered, LoweringSnapshot, ManagedType, NO_FOREIGN, NodeId,
    OpKind, Origin, Param, ParamShape, Shared, Terminator, TypeId, TypeKind, ValueId, provided,
};
use crate::hir::suspend::{
    FIELD_HEAD, FIELD_KIND, FIELD_SENT, FIELD_STATE, FIELD_STEP_RESULT, FIELD_TAIL, FIELD_YIELDED,
    REQUEST_FIELD_KIND, REQUEST_FIELD_NEXT, REQUEST_FIELD_PROMISE, REQUEST_FIELD_SENT,
    REQUEST_NEXT, REQUEST_RETURN, REQUEST_THROW, queued_generator_prefix, queued_request_fields,
    step_promise,
};

const I32: HirType = HirType::Int {
    bits: 32,
    signed: true,
};

/// What a queued class's requests are made of.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Queue {
    /// The abstract generator every such frame extends.
    pub(super) class: TypeId,
    /// That class's emitted name, which its functions are named after.
    name: String,
    /// The `IteratorResult` its promises carry, and its `value` slot.
    pub(super) result: TypeId,
    value: HirType,
    /// A request waiting for the ones before it.
    request: TypeId,
}

impl Queue {
    pub(super) fn promise(&self) -> HirType {
        promise_of_result(self.result)
    }

    fn generator(&self) -> HirType {
        HirType::Managed(ManagedType::Object(self.class))
    }

    fn waiting(&self) -> HirType {
        HirType::Managed(ManagedType::Object(self.request))
    }

    fn function(&self, which: &str) -> String {
        format!("{}#{which}", self.name)
    }
}

fn promise_of_result(result: TypeId) -> HirType {
    HirType::Managed(ManagedType::Promise(Box::new(HirType::Managed(
        ManagedType::Object(result),
    ))))
}

/// The `async function*` whose body is being lowered.
#[derive(Clone)]
pub(super) struct AsyncBody {
    /// Its own frame, typed as the class it extends.
    own: ValueId,
    /// Set where its requests queue.
    queue: Option<std::rc::Rc<Queue>>,
}

/// An async generator a `for await` steps, closed on a way out of the loop.
#[derive(Clone)]
pub(super) struct AsyncClose {
    pub(super) at: NodeId,
    pub(super) frame: ValueId,
    pub(super) resume: Callee,
    pub(super) queue: Option<std::rc::Rc<Queue>>,
}

impl FuncBuilder<'_> {
    /// The queue of an async generator's class, where it has one, with its
    /// layouts made and its functions asked for.
    pub(super) fn queue_of(
        &mut self,
        at: NodeId,
        class: TypeId,
    ) -> Result<Option<std::rc::Rc<Queue>>, Diagnostic> {
        if !self.queued_generators.contains_key(&class) {
            return Ok(None);
        }
        let layout = self.layout_of(at, class)?;
        let field = |field: u32| layout.fields.get(field as usize).map(|field| &field.ty);
        let (
            Some(HirType::Managed(ManagedType::Promise(result))),
            Some(HirType::Managed(ManagedType::Object(request))),
        ) = (field(FIELD_STEP_RESULT), field(FIELD_HEAD))
        else {
            return Err(self.unsupported(at, "an async generator whose queue is not laid out"));
        };
        let HirType::Managed(ManagedType::Object(result)) = **result else {
            return Err(self.unrepresentable(at, "an async generator's `IteratorResult`"));
        };
        let request = *request;
        let value = self.layout_of(at, result)?.fields[1].ty.clone();
        self.arrivals.async_generators.entry(class).or_insert(at);
        Ok(Some(std::rc::Rc::new(Queue {
            class,
            name: layout.name,
            result,
            value,
            request,
        })))
    }

    /// The layouts a queued class needs beside its own: its requests', and its
    /// `IteratorResult`'s where the program never reads one.
    pub(super) fn lay_out_queue(
        &mut self,
        at: NodeId,
        class: TypeId,
        layout: &Layout,
    ) -> Result<(), Diagnostic> {
        let Some(answers) = self
            .queued_generators
            .get(&class)
            .map(|asked| asked.answers)
        else {
            return Ok(());
        };
        let Some((result, request, promise)) = self.queue_types(class) else {
            return Ok(());
        };
        if let Answers::Result(result) = answers {
            self.layout_of(at, result)?;
        } else {
            let Some(element) = self.generator_element(class) else {
                return Err(self.unrepresentable(at, "an async generator's element"));
            };
            self.materialize(at, &element)?;
            self.layouts.push(Layout {
                types: vec![result],
                name: format!("{}#result", layout.name),
                interfaces: Vec::new(),
                fields: crate::hir::builtin::iterator_result_fields(element),
                methods: std::collections::BTreeMap::new(),
                base: None,
            });
        }
        self.layouts.push(Layout {
            types: vec![request],
            name: format!("{}#request", layout.name),
            interfaces: Vec::new(),
            fields: queued_request_fields(&promise, request),
            methods: std::collections::BTreeMap::new(),
            base: None,
        });
        Ok(())
    }

    /// A queued class's result type, request type and promise.
    fn queue_types(&self, class: TypeId) -> Option<(TypeId, TypeId, HirType)> {
        let answers = self.queued_generators.get(&class)?.answers;
        let index = super::suspended_bodies::abstract_generators(self.snapshot)
            .iter()
            .position(|other| *other == class)?;
        let result = match answers {
            Answers::Result(result) => result,
            Answers::Unread | Answers::Several => crate::hir::generator_result(index),
        };
        Some((
            result,
            crate::hir::generator_request(index),
            promise_of_result(result),
        ))
    }

    /// The fields a queued class begins with, or `None` for one stepped
    /// directly.
    pub(super) fn queued_prefix(&self, class: TypeId) -> Option<Vec<crate::hir::Field>> {
        let (_, request, promise) = self.queue_types(class)?;
        Some(queued_generator_prefix(&promise, request))
    }

    /// A generator's statements, and falling off their end: the end of the
    /// walk, and `return e` is the `TReturn` a `for...of` discards, so both are
    /// one exit, which [`crate::hir::suspend`] makes the *done* a resumption
    /// answers.
    ///
    /// An async one runs inside a handler of its own. Nothing is standing
    /// around its resumption to catch what leaves it, so a throw or a rejected
    /// `await` that nothing in the body catches rejects the step in progress.
    pub(super) fn lower_generator_block(
        &mut self,
        id: NodeId,
        body: NodeId,
    ) -> Result<(), Diagnostic> {
        let origin = self.origin(id);
        let Some((class, queued)) = self
            .generator
            .as_ref()
            .filter(|frame| frame.kind == GeneratorKind::Async)
            .map(|frame| (frame.declared, frame.queued))
        else {
            self.lower_block(body)?;
            if !self.is_terminated() {
                self.terminate(Terminator::Return(None));
            }
            return Ok(());
        };
        let queue = self.queue_of(id, class)?;
        debug_assert_eq!(queue.is_some(), queued, "one answer per class");
        let own = self.push(
            OpKind::OwnFrame,
            HirType::Managed(ManagedType::Object(class)),
            origin.clone(),
        );
        self.async_body = Some(AsyncBody { own, queue });
        self.carry_the_throws_of(&[body]);
        let entry = self.bindings.clone();
        self.exits.push(Exit::Handler(Handler::empty()));
        let lowered = self.lower_block(body);
        let Some(Exit::Handler(frame)) = self.exits.pop() else {
            unreachable!("pushed immediately above")
        };
        lowered?;
        if !self.is_terminated() {
            self.finish_async_generator(&origin);
        }
        if let Some(handler) = frame.block {
            let thrown = self.open_handler(handler, &frame, &entry, &origin);
            self.switch_to(handler);
            self.fail_async_generator(thrown, &origin);
        }
        Ok(())
    }

    fn own_body(&self) -> AsyncBody {
        self.async_body
            .clone()
            .expect("only an async generator's body answers a request")
    }

    fn field(&mut self, object: ValueId, field: u32, ty: HirType, origin: &Origin) -> ValueId {
        self.push(OpKind::FieldGet { object, field }, ty, origin.clone())
    }

    pub(super) fn small(&mut self, value: i32, origin: &Origin) -> ValueId {
        self.push(OpKind::ConstInt(i128::from(value)), I32, origin.clone())
    }

    pub(super) fn compare(
        &mut self,
        op: BinOp,
        lhs: ValueId,
        rhs: ValueId,
        origin: &Origin,
    ) -> ValueId {
        self.push(
            OpKind::Binary { op, lhs, rhs },
            HirType::Bool,
            origin.clone(),
        )
    }

    pub(super) fn is_none(&mut self, value: ValueId, ty: HirType, origin: &Origin) -> ValueId {
        let none = self.push(OpKind::ConstNull, ty, origin.clone());
        self.compare(BinOp::Eq, value, none, origin)
    }

    /// Branch on `cond` into two new blocks, `(taken, otherwise)`.
    pub(super) fn split_on(&mut self, cond: ValueId) -> (BlockId, BlockId) {
        let taken = self.new_block();
        let otherwise = self.new_block();
        self.terminate(Terminator::Branch {
            cond,
            then_target: taken,
            then_args: Vec::new(),
            else_target: otherwise,
            else_args: Vec::new(),
        });
        (taken, otherwise)
    }

    pub(super) fn jump_to(&mut self, target: BlockId) {
        self.terminate(Terminator::Jump {
            target,
            args: Vec::new(),
        });
    }

    fn call_own(
        &mut self,
        queue: &Queue,
        which: &str,
        args: Vec<ValueId>,
        returns: HirType,
        origin: &Origin,
    ) -> ValueId {
        self.push(
            OpKind::Call {
                callee: Callee::Direct(queue.function(which)),
                args,
                frame: None,
            },
            returns,
            origin.clone(),
        )
    }

    /// The promise of the request being served, taken out of the frame: the
    /// generator is idle from here unless the queue gives it another.
    fn take_promise(&mut self, queue: &Queue, own: ValueId, origin: &Origin) -> ValueId {
        let promise = self.field(own, FIELD_STEP_RESULT, queue.promise(), origin);
        let none = self.push(OpKind::ConstNull, queue.promise(), origin.clone());
        self.field_set(own, FIELD_STEP_RESULT, none, origin);
        promise
    }

    /// Fulfil the request being served with an `IteratorResult`. One without a
    /// value is `{ value: undefined }`, whose slot holds its zero: see
    /// [`Self::refuse_unguarded_iterator_value`].
    fn answer(
        &mut self,
        queue: &Queue,
        own: ValueId,
        value: Option<ValueId>,
        finished: bool,
        origin: &Origin,
    ) {
        let result = ManagedType::Object(queue.result);
        let object = self.allocate(HirType::Managed(result.clone()), origin);
        let done = self.push(OpKind::ConstBool(finished), HirType::Bool, origin.clone());
        self.field_set(object, 0, done, origin);
        let value = value.unwrap_or_else(|| {
            self.push(
                crate::hir::zero_of(&queue.value),
                queue.value.clone(),
                origin.clone(),
            )
        });
        self.field_set(object, 1, value, origin);
        let promise = self.take_promise(queue, own, origin);
        let tag = self.push(
            OpKind::ConstInt(i128::from(crate::hir::tags::of_reference(&result))),
            HirType::Int {
                bits: 32,
                signed: false,
            },
            origin.clone(),
        );
        self.runtime_call(
            "nts_promise_fulfill_tagged",
            // An object made just above, so never the null the last names.
            vec![promise, object, tag, tag],
            HirType::Void,
            origin.clone(),
        );
    }

    /// Answer a `for await`'s step: `done` as the number its promise carries.
    fn answer_step(&mut self, own: ValueId, done: f64, origin: &Origin) {
        let promise = self.field(own, FIELD_STEP_RESULT, step_promise(), origin);
        let done = self.push(OpKind::ConstFloat(done), HirType::NUMBER, origin.clone());
        self.runtime_call(
            "nts_promise_fulfill_number",
            vec![promise, done],
            HirType::Void,
            origin.clone(),
        );
    }

    /// Finish: answer *done*, and every request still waiting after it.
    fn finish_async_generator(&mut self, origin: &Origin) {
        let body = self.own_body();
        match &body.queue {
            None => self.answer_step(body.own, 1.0, origin),
            Some(queue) => {
                self.answer(queue, body.own, None, true, origin);
                self.drain_what_waits(queue, body.own, origin);
            }
        }
        self.terminate(Terminator::Return(None));
    }

    /// Finish by a throw nothing in the body caught: reject this request, and
    /// answer the ones still waiting as a finished generator does.
    fn fail_async_generator(&mut self, thrown: ValueId, origin: &Origin) {
        let body = self.own_body();
        let promise = match &body.queue {
            None => self.field(body.own, FIELD_STEP_RESULT, step_promise(), origin),
            Some(queue) => self.take_promise(queue, body.own, origin),
        };
        self.runtime_call(
            "nts_promise_reject_value",
            vec![promise, thrown],
            HirType::Void,
            origin.clone(),
        );
        if let Some(queue) = &body.queue {
            self.drain_what_waits(queue, body.own, origin);
        }
        self.terminate(Terminator::Return(None));
    }

    fn drain_what_waits(&mut self, queue: &Queue, own: ValueId, origin: &Origin) {
        let more = self.call_own(queue, "take", vec![own], HirType::Bool, origin);
        let (waiting, idle) = self.split_on(more);
        self.switch_to(waiting);
        self.call_own(queue, "drain", vec![own], HirType::Void, origin);
        self.jump_to(idle);
        self.switch_to(idle);
    }

    /// One microtask and nothing else: `await undefined`.
    pub(super) fn await_nothing(&mut self, origin: &Origin) {
        let nothing = self.push(OpKind::ConstBool(false), HirType::Bool, origin.clone());
        self.push(
            OpKind::Await {
                promise: nothing,
                rejects_to: None,
            },
            HirType::Bool,
            origin.clone(),
        );
    }

    /// `Await(value)`, where the source has no `await` to lower: what `yield`
    /// and `return` do with their operand in an async generator, and a close
    /// with what it was given.
    ///
    /// `payload` is what a thenable settles with, which only the context knows.
    pub(super) fn await_operand(
        &mut self,
        at: NodeId,
        value: ValueId,
        payload: &HirType,
    ) -> Result<ValueId, Diagnostic> {
        let ty = self.values[value.0 as usize].ty.clone();
        let followed = matches!(ty, HirType::Erased)
            || !self.thenable_candidates(&ty).is_empty()
            || self.binding_thenable(at)?.is_some();
        let promise = match &ty {
            HirType::Managed(ManagedType::Promise(_)) => value,
            HirType::Erased => self.promise_of_erased(at, value)?,
            _ if followed => self.settled_around(at, value, payload.clone())?,
            _ => value,
        };
        let settles = match &self.values[promise.0 as usize].ty {
            HirType::Managed(ManagedType::Promise(settles)) => (**settles).clone(),
            in_hand => in_hand.clone(),
        };
        let origin = self.origin(at);
        let awaited = self.push(
            OpKind::Await {
                promise,
                rejects_to: None,
            },
            settles,
            origin,
        );
        self.record_rejection(at, awaited)?;
        Ok(awaited)
    }

    /// `PromiseResolve` of a value only the run-time tag knows: a promise is
    /// itself, and anything else is settled into one of its own.
    pub(super) fn promise_of_erased(
        &mut self,
        at: NodeId,
        value: ValueId,
    ) -> Result<ValueId, Diagnostic> {
        let origin = self.origin(at);
        let ty = HirType::Managed(ManagedType::Promise(Box::new(HirType::Erased)));
        let promised =
            self.runtime_call("nts_is_promise", vec![value], HirType::Bool, origin.clone());
        let joined = self.new_block();
        let promise = self.push_block_param(joined, ty.clone(), origin.clone());
        let (given, plain) = self.split_on(promised);
        self.switch_to(given);
        let given = self.push(OpKind::unerase(value), ty, origin);
        self.terminate(Terminator::Jump {
            target: joined,
            args: vec![given],
        });
        self.switch_to(plain);
        let settled = self.settled_around(at, value, HirType::Erased)?;
        self.terminate(Terminator::Jump {
            target: joined,
            args: vec![settled],
        });
        self.switch_to(joined);
        Ok(promise)
    }

    /// `yield e` in an `async function*`: await it, answer with it and stop.
    pub(super) fn lower_async_yield(
        &mut self,
        id: NodeId,
        operand: Option<NodeId>,
    ) -> Result<ValueId, Diagnostic> {
        let yields = self
            .generator
            .as_ref()
            .map_or(HirType::NUMBER, |frame| frame.yields.clone());
        let element = match operand {
            None => {
                let origin = self.origin(id);
                self.await_nothing(&origin);
                None
            }
            Some(operand) => {
                let value = self.lower_expression(operand)?;
                let promised = matches!(
                    self.values[value.0 as usize].ty,
                    HirType::Managed(ManagedType::Promise(_))
                );
                let awaited = self.await_operand(operand, value, &yields)?;
                // The operand's type is the promise's, which is silent about
                // the absence it settles with.
                let absent =
                    promised.then(|| self.settles_absent(self.through_assertions(operand)));
                let origin = self.origin(id);
                let awaited = self.element_for(awaited, absent, Some(&yields), &origin);
                Some((awaited, operand))
            }
        };
        let origin = self.origin(id);
        let element = match element {
            // `x: number | Promise<number>` is held erased, and awaited is one
            // representation whichever it was.
            Some((value, operand))
                if self.values[value.0 as usize].ty == HirType::Erased
                    && yields != HirType::Erased
                    && self.awaits_only(operand, &yields) =>
            {
                self.push(OpKind::unerase(value), yields.clone(), origin)
            }
            Some((value, operand)) if self.yields_something() => {
                self.coerce(value, &yields, operand)?
            }
            // Nothing can read the element of a generator that yields none, or
            // the `undefined` a bare `yield` gives one that does.
            _ => self.push(crate::hir::zero_of(&yields), yields, origin),
        };
        self.answer_with_an_element(id, element, |this, sent| this.throw_erased(id, sent))
    }

    /// Whether every arm of an operand's union, awaited, is held as `want`.
    fn awaits_only(&self, operand: NodeId, want: &HirType) -> bool {
        let Some(TypeKind::Union(arms)) = self
            .snapshot
            .node_types
            .get(&operand)
            .map(|ty| self.after_substitution(*ty))
            .and_then(|ty| self.snapshot.types.get(ty.0 as usize))
            .map(|record| &record.kind)
        else {
            return false;
        };
        arms.iter().all(|arm| {
            let settled = (provided(self.snapshot, *arm) == Some("Promise"))
                .then(|| self.snapshot.type_arguments.get(arm)?.first().copied())
                .flatten();
            self.represent(settled.unwrap_or(*arm)).as_ref() == Some(want)
        })
    }

    /// Whether the generator's element is one a consumer can read, rather than
    /// `never`, whose slot is a placeholder
    /// ([`crate::hir::suspend::yielded_slot`]).
    fn yields_something(&self) -> bool {
        self.generator
            .as_ref()
            .and_then(|frame| self.snapshot.type_arguments.get(&frame.declared))
            .and_then(|arguments| arguments.first())
            .and_then(|element| self.represent(*element))
            .is_some_and(|element| element != HirType::Never)
    }

    /// Answer the step in progress with an element and stop until the next one.
    /// The value is what that one sent, where the program reads it. `receive` is
    /// given what a `throw()` sent.
    pub(super) fn answer_with_an_element(
        &mut self,
        id: NodeId,
        element: ValueId,
        receive: impl FnOnce(&mut Self, ValueId) -> Result<(), Diagnostic>,
    ) -> Result<ValueId, Diagnostic> {
        let origin = self.origin(id);
        let body = self.own_body();
        let Some(queue) = body.queue.clone() else {
            let closed = self.stop_for_a_step(body.own, element, &origin);
            let (leaving, stepped) = self.split_on(closed);
            self.switch_to(leaving);
            self.lower_arm(|this| {
                this.await_nothing(&origin);
                this.leave_async_generator(&origin)
            })?;
            self.switch_to(stepped);
            return self.value_of_a_yield(id, None);
        };
        let (kind, sent) = self.stop_for_a_request(&queue, body.own, element, &origin);
        let next = self.small(REQUEST_NEXT, &origin);
        let stepped = self.compare(BinOp::Eq, kind, next, &origin);
        let (stepped, abrupt) = self.split_on(stepped);
        self.switch_to(abrupt);
        self.lower_arm(|this| {
            let throw = this.small(REQUEST_THROW, &origin);
            let thrown = this.compare(BinOp::Eq, kind, throw, &origin);
            let (thrown, returns) = this.split_on(thrown);
            this.switch_to(thrown);
            this.lower_arm(|this| receive(this, sent))?;
            this.switch_to(returns);
            this.await_operand(id, sent, &HirType::Erased)?;
            this.leave_async_generator(&origin)
        })?;
        self.switch_to(stepped);
        self.value_of_a_yield(id, Some(sent))
    }

    /// Answer a `for await`'s step with an element and stop. Answers whether it
    /// was resumed to return, the one way out such a loop has.
    fn stop_for_a_step(&mut self, own: ValueId, element: ValueId, origin: &Origin) -> ValueId {
        self.field_set(own, FIELD_YIELDED, element, origin);
        self.answer_step(own, 0.0, origin);
        self.push(OpKind::Yield { value: None }, HirType::Bool, origin.clone())
    }

    /// Answer a request with an element, and stop until there is another: one
    /// waiting already is served without stopping. Answers that one's kind and
    /// what it sent.
    fn stop_for_a_request(
        &mut self,
        queue: &Queue,
        own: ValueId,
        element: ValueId,
        origin: &Origin,
    ) -> (ValueId, ValueId) {
        self.answer(queue, own, Some(element), false, origin);
        let more = self.call_own(queue, "take", vec![own], HirType::Bool, origin);
        let (resumed, parked) = self.split_on(more);
        self.switch_to(parked);
        self.push(OpKind::Yield { value: None }, HirType::Void, origin.clone());
        self.jump_to(resumed);
        self.switch_to(resumed);
        let kind = self.field(own, FIELD_KIND, I32, origin);
        let sent = self.field(own, FIELD_SENT, HirType::Erased, origin);
        (kind, sent)
    }

    /// A `yield`'s value: what `next(v)` sent, or the `undefined` a `for await`
    /// sends, at the type the checker gives the expression.
    fn value_of_a_yield(
        &mut self,
        id: NodeId,
        sent: Option<ValueId>,
    ) -> Result<ValueId, Diagnostic> {
        if self.is_a_statement(id) {
            let origin = self.origin(id);
            return Ok(self.push(OpKind::ConstFloat(0.0), HirType::Void, origin));
        }
        let ty = self
            .type_of(id)
            .ok_or_else(|| self.unrepresentable(id, "the value of a `yield`"))?;
        let Some(sent) = sent else {
            return self.absent_at(OpKind::ConstUndefined, Some(ty), id);
        };
        let origin = self.origin(id);
        Ok(match ty {
            HirType::Erased | HirType::Void => sent,
            ty => self.push(OpKind::unerase(sent), ty, origin),
        })
    }

    /// `yield*` over another async generator: every request made of this one is
    /// made of that one until it finishes, and what it answers is answered here
    /// without being awaited again.
    ///
    /// ```text
    /// next     it finished: go on after the `yield*`
    /// return   awaited here first; it finished: leave as `return` does
    /// throw    it finished: go on after the `yield*`
    /// ```
    pub(super) fn delegate_to_async(
        &mut self,
        id: NodeId,
        inner: &AsyncClose,
        (walk, element): (&Walk, &HirType),
        yields: &HirType,
    ) -> Result<(), Diagnostic> {
        let origin = self.origin(id);
        let body = self.own_body();
        let header = self.new_block();
        // What the inner one is asked: a request's kind and value, or for a
        // walk that only steps and closes, whether it closes.
        let asked: Vec<ValueId> = if body.queue.is_some() {
            let kind = self.small(REQUEST_NEXT, &origin);
            let sent = self.push(OpKind::ConstUndefined, HirType::Erased, origin.clone());
            vec![kind, sent]
        } else {
            vec![self.push(OpKind::ConstBool(false), HirType::Bool, origin.clone())]
        };
        let types: Vec<HirType> = asked
            .iter()
            .map(|value| self.values[value.0 as usize].ty.clone())
            .collect();
        self.terminate(Terminator::Jump {
            target: header,
            args: asked,
        });
        let asks: Vec<ValueId> = types
            .into_iter()
            .map(|ty| self.push_block_param(header, ty, origin.clone()))
            .collect();
        self.switch_to(header);
        let (stepped, done) = self.ask_the_inner(id, inner, &asks, &origin)?;
        let (finished, answered) = self.split_on(done);

        self.switch_to(answered);
        let absent = self.absence_in_a_walk(walk, None, element);
        let element = self.field(stepped, FIELD_YIELDED, element.clone(), &origin);
        let element = self.element_for(element, absent, Some(yields), &origin);
        let element = self.coerce(element, yields, id)?;
        if let Some(queue) = body.queue.clone() {
            let (kind, sent) = self.stop_for_a_request(&queue, body.own, element, &origin);
            self.hand_on_the_request(id, header, kind, sent, &origin)?;
        } else {
            let closed = self.stop_for_a_step(body.own, element, &origin);
            let (closing, stepping) = self.split_on(closed);
            self.switch_to(closing);
            self.await_nothing(&origin);
            self.jump_to_with(header, vec![closed]);
            self.switch_to(stepping);
            self.jump_to_with(header, vec![closed]);
        }

        self.switch_to(finished);
        let returned = match asks.as_slice() {
            [kind, _] => {
                let returns = self.small(REQUEST_RETURN, &origin);
                self.compare(BinOp::Eq, *kind, returns, &origin)
            }
            asks => asks[0],
        };
        let (leaving, after) = self.split_on(returned);
        self.switch_to(leaving);
        self.lower_arm(|this| this.leave_async_generator(&origin))?;
        self.switch_to(after);
        Ok(())
    }

    fn jump_to_with(&mut self, target: BlockId, args: Vec<ValueId>) {
        self.terminate(Terminator::Jump { target, args });
    }

    /// Make one request of the generator a `yield*` delegates to and await its
    /// answer: where its element is, and whether it finished.
    fn ask_the_inner(
        &mut self,
        id: NodeId,
        inner: &AsyncClose,
        asks: &[ValueId],
        origin: &Origin,
    ) -> Result<(ValueId, ValueId), Diagnostic> {
        if let Some(queue) = &inner.queue {
            let (kind, sent) = match asks {
                [kind, sent] => (*kind, *sent),
                asks => {
                    let kind = self.kind_of_a_close(asks[0], origin);
                    let sent = self.push(OpKind::ConstUndefined, HirType::Erased, origin.clone());
                    (kind, sent)
                }
            };
            let frame = self.coerce(inner.frame, &queue.generator(), id)?;
            let promise = self.request(queue, frame, kind, sent, origin);
            return self.settled_request(id, queue, promise, origin);
        }
        let [closing] = asks else {
            return Err(self.unsupported(id, "a `yield*` whose requests its inner cannot queue"));
        };
        let (closes, steps) = self.split_on(*closing);
        self.switch_to(closes);
        self.resume_to_return(inner.frame, origin);
        self.jump_to(steps);
        self.switch_to(steps);
        self.async_generator_step(id, inner.frame, inner.resume.clone(), None, origin)
    }

    /// The request a `for await`'s step or close is.
    fn kind_of_a_close(&mut self, closing: ValueId, origin: &Origin) -> ValueId {
        let joined = self.new_block();
        let kind = self.push_block_param(joined, I32, origin.clone());
        let (closes, steps) = self.split_on(closing);
        for (block, request) in [(closes, REQUEST_RETURN), (steps, REQUEST_NEXT)] {
            self.switch_to(block);
            let request = self.small(request, origin);
            self.jump_to_with(joined, vec![request]);
        }
        self.switch_to(joined);
        kind
    }

    /// Send a request on to the inner generator. What a `return()` was given is
    /// awaited first, and a rejection of it is thrown there instead.
    fn hand_on_the_request(
        &mut self,
        id: NodeId,
        header: BlockId,
        kind: ValueId,
        sent: ValueId,
        origin: &Origin,
    ) -> Result<(), Diagnostic> {
        let returns = self.small(REQUEST_RETURN, origin);
        let returns = self.compare(BinOp::Eq, kind, returns, origin);
        let (returns, others) = self.split_on(returns);
        self.switch_to(others);
        self.jump_to_with(header, vec![kind, sent]);
        self.switch_to(returns);
        let entry = self.bindings.clone();
        self.exits.push(Exit::Handler(Handler::empty()));
        let awaited = self.await_operand(id, sent, &HirType::Erased);
        let Some(Exit::Handler(frame)) = self.exits.pop() else {
            unreachable!("pushed immediately above")
        };
        let awaited = awaited?;
        self.jump_to_with(header, vec![kind, awaited]);
        if let Some(handler) = frame.block {
            let reason = self.open_handler(handler, &frame, &entry, origin);
            self.switch_to(handler);
            let throws = self.small(REQUEST_THROW, origin);
            self.jump_to_with(header, vec![throws, reason]);
            self.bindings = entry;
        }
        Ok(())
    }

    /// Leave the body as `return` does: every `finally` and every iterator
    /// walked across it, innermost first, and then the end.
    fn leave_async_generator(&mut self, origin: &Origin) -> Result<(), Diagnostic> {
        self.unwind_to(0, None)?;
        if !self.is_terminated() {
            self.finish_async_generator(origin);
        }
        Ok(())
    }

    /// `return e` in an `async function*`, which awaits `e`. The value has no
    /// slot in an `IteratorResult`, as `TReturn` never has.
    pub(super) fn return_from_async_generator(
        &mut self,
        id: NodeId,
        expression: Option<NodeId>,
    ) -> Result<(), Diagnostic> {
        if let Some(expression) = expression {
            let value = self.lower_expression(expression)?;
            self.await_operand(expression, value, &HirType::Erased)?;
        }
        let origin = self.origin(id);
        self.leave_async_generator(&origin)
    }

    /// The class of an async generator held in `frame`, or `None` for anything
    /// else.
    pub(super) fn async_generator_class(&self, frame: ValueId) -> Option<TypeId> {
        let HirType::Managed(ManagedType::Object(ty)) = self.values[frame.0 as usize].ty else {
            return None;
        };
        let class = self.generator_declared(ty).unwrap_or(ty);
        (super::abstract_generator_kind(self.snapshot, class) == Some(GeneratorKind::Async))
            .then_some(class)
    }

    /// `g.next(v)`, `g.return(v)` or `g.throw(e)` on an async generator.
    pub(super) fn async_generator_request(
        &mut self,
        id: NodeId,
        frame: ValueId,
        class: TypeId,
        kind: i32,
        arguments: &[NodeId],
    ) -> Result<ValueId, Diagnostic> {
        let Some(queue) = self.queue_of(id, class)? else {
            return Err(self.unsupported(
                id,
                "a request of an async generator whose class nothing was seen to step by hand",
            ));
        };
        if self.type_of(id) != Some(queue.promise()) {
            return Err(self.unsupported(
                id,
                "a request of a generic async generator with more than one element type",
            ));
        }
        let frame = self.coerce(frame, &queue.generator(), id)?;
        let origin = self.origin(id);
        let sent = match arguments {
            [] => self.push(OpKind::ConstUndefined, HirType::Erased, origin.clone()),
            [value] => {
                let sent = self.lower_expecting(*value, &HirType::Erased)?;
                self.coerce(sent, &HirType::Erased, *value)?
            }
            _ => {
                return Err(self.unsupported(
                    id,
                    "a request of an async generator with more than one argument",
                ));
            }
        };
        let kind = self.small(kind, &origin);
        Ok(self.request(&queue, frame, kind, sent, &origin))
    }

    fn request(
        &mut self,
        queue: &Queue,
        frame: ValueId,
        kind: ValueId,
        sent: ValueId,
        origin: &Origin,
    ) -> ValueId {
        self.call_own(
            queue,
            "request",
            vec![frame, kind, sent],
            queue.promise(),
            origin,
        )
    }

    /// A `for await`'s step of a queued generator: `next()`, awaited. Answers
    /// the result object and its `done`.
    pub(super) fn queued_step(
        &mut self,
        id: NodeId,
        frame: ValueId,
        queue: &Queue,
        origin: &Origin,
    ) -> Result<(ValueId, ValueId), Diagnostic> {
        let frame = self.coerce(frame, &queue.generator(), id)?;
        let nothing = self.push(OpKind::ConstUndefined, HirType::Erased, origin.clone());
        let next = self.small(REQUEST_NEXT, origin);
        let promise = self.request(queue, frame, next, nothing, origin);
        self.settled_request(id, queue, promise, origin)
    }

    /// Await a request's promise: the result object, and its `done`.
    fn settled_request(
        &mut self,
        id: NodeId,
        queue: &Queue,
        promise: ValueId,
        origin: &Origin,
    ) -> Result<(ValueId, ValueId), Diagnostic> {
        let result = self.push(
            OpKind::Await {
                promise,
                rejects_to: None,
            },
            HirType::Managed(ManagedType::Object(queue.result)),
            origin.clone(),
        );
        self.record_rejection(id, result)?;
        let done = self.field(result, 0, HirType::Bool, origin);
        Ok((result, done))
    }

    /// Have every call in these regions that can hand its throw back do so:
    /// a promise is what the throw reaches here, with no `try` written around
    /// the call. One that cannot ends the program, as it does in any `async`
    /// function.
    pub(super) fn carry_the_throws_of(&mut self, regions: &[NodeId]) {
        let mut handled = Vec::new();
        let mut uncarried = Vec::new();
        for region in regions {
            self.check_call_within(*region, &mut handled, &mut Some(&mut uncarried));
        }
        self.raising_calls.extend(handled);
    }

    /// The body of a `for await` over an async generator, which every way out
    /// of it closes.
    pub(super) fn lower_async_walk_body(
        &mut self,
        close: AsyncClose,
        depth: usize,
        lower: impl FnOnce(&mut Self) -> Result<(), Diagnostic>,
    ) -> Result<(), Diagnostic> {
        let at = close.at;
        self.lower_closing_body(at, Exit::AsyncGenerator(close), depth, lower)
    }

    /// What closes the async generator a walk steps.
    pub(super) fn async_close_of(walk: &Walk, at: NodeId) -> Option<AsyncClose> {
        match walk {
            Walk::Generator {
                frame,
                resume,
                asynchronous: true,
                queue,
                ..
            } => Some(AsyncClose {
                at,
                frame: *frame,
                resume: resume.clone(),
                queue: queue.clone(),
            }),
            _ => None,
        }
    }

    /// `AsyncIteratorClose` of the generator a `for await` steps, on a way out
    /// of the loop: resumed at the `yield` it stopped at to return, and awaited
    /// until every `finally` there has run. On a `throw`'s way out, what the
    /// close itself throws is discarded.
    pub(super) fn close_async_walk(
        &mut self,
        close: &AsyncClose,
        pending: Option<ValueId>,
    ) -> Result<(), Diagnostic> {
        if pending.is_some() {
            let close = close.clone();
            return self.close_discarding(close.at, |this| this.close_async_generator(&close));
        }
        self.close_async_generator(close)
    }

    fn close_async_generator(&mut self, close: &AsyncClose) -> Result<(), Diagnostic> {
        let origin = self.origin(close.at);
        let (promise, settles) = if let Some(queue) = &close.queue {
            let frame = self.coerce(close.frame, &queue.generator(), close.at)?;
            let nothing = self.push(OpKind::ConstUndefined, HirType::Erased, origin.clone());
            let returns = self.small(REQUEST_RETURN, &origin);
            (
                self.request(queue, frame, returns, nothing, &origin),
                HirType::Managed(ManagedType::Object(queue.result)),
            )
        } else {
            self.resume_to_return(close.frame, &origin);
            (
                self.start_step(close.frame, close.resume.clone(), &origin),
                HirType::NUMBER,
            )
        };
        let closed = self.push(
            OpKind::Await {
                promise,
                rejects_to: None,
            },
            settles,
            origin,
        );
        self.record_rejection(close.at, closed)
    }

    /// Have a generator stepped directly return at the `yield` it stopped at,
    /// the next time it is resumed: `-(k + 1)` is state `k`'s way out
    /// ([`crate::hir::suspend::FIELD_STATE`]).
    fn resume_to_return(&mut self, frame: ValueId, origin: &Origin) {
        let state = self.field(frame, FIELD_STATE, I32, origin);
        let minus_one = self.small(-1, origin);
        let closing = self.push(
            OpKind::Binary {
                op: BinOp::Sub,
                lhs: minus_one,
                rhs: state,
            },
            I32,
            origin.clone(),
        );
        self.field_set(frame, FIELD_STATE, closing, origin);
    }

    /// Run one step of a generator stepped directly, and answer the promise it
    /// settles. See [`Self::async_generator_step`].
    pub(super) fn start_step(
        &mut self,
        frame: ValueId,
        resume: Callee,
        origin: &Origin,
    ) -> ValueId {
        let promise = self.runtime_call(
            "nts_promise_new",
            Vec::new(),
            step_promise(),
            origin.clone(),
        );
        self.push(
            OpKind::FieldSet {
                object: frame,
                field: FIELD_STEP_RESULT,
                value: promise,
            },
            HirType::Void,
            origin.clone(),
        );
        self.push(OpKind::Retain(frame), HirType::Void, origin.clone());
        self.push(
            OpKind::Call {
                callee: resume,
                args: vec![frame],
                frame: None,
            },
            HirType::Void,
            origin.clone(),
        );
        promise
    }

    /// One of a queued class's functions, whose first parameter is the
    /// generator.
    fn queue_function(
        &mut self,
        queue: &Queue,
        which: &str,
        at: NodeId,
        rest: &[(&str, HirType)],
        returns: HirType,
        body: impl FnOnce(&mut Self, &[ValueId], &Origin) -> Result<(), Diagnostic>,
    ) -> Result<Func, Diagnostic> {
        let origin = self.origin(at);
        let mut params = Vec::new();
        let mut values = Vec::new();
        for (name, ty) in std::iter::once(("generator", queue.generator()))
            .chain(rest.iter().map(|(name, ty)| (*name, ty.clone())))
        {
            let index = u32::try_from(params.len()).unwrap_or(0);
            values.push(self.push(OpKind::Param(index), ty.clone(), origin.clone()));
            params.push(Param {
                name: name.to_owned(),
                shape: ParamShape::Ordinary,
                ty,
                origin: origin.clone(),
                known: Facts::TOP,
                written: None,
            });
        }
        body(self, &values, &origin)?;
        Ok(self.finish(queue.function(which), params, returns, origin, false))
    }

    fn lower_request(&mut self, at: NodeId, queue: &Queue) -> Result<Func, Diagnostic> {
        let rest = [("kind", I32), ("sent", HirType::Erased)];
        self.queue_function(
            queue,
            "request",
            at,
            &rest,
            queue.promise(),
            |this, params, origin| {
                let &[generator, kind, sent] = params else {
                    unreachable!("three parameters were just made");
                };
                let promise = this.runtime_call(
                    "nts_promise_new",
                    Vec::new(),
                    queue.promise(),
                    origin.clone(),
                );
                let serving = this.field(generator, FIELD_STEP_RESULT, queue.promise(), origin);
                let idle = this.is_none(serving, queue.promise(), origin);
                let (starts, waits) = this.split_on(idle);

                this.switch_to(waits);
                let request = this.allocate(queue.waiting(), origin);
                this.field_set(request, REQUEST_FIELD_KIND, kind, origin);
                this.field_set(request, REQUEST_FIELD_SENT, sent, origin);
                this.field_set(request, REQUEST_FIELD_PROMISE, promise, origin);
                let tail = this.field(generator, FIELD_TAIL, queue.waiting(), origin);
                let first = this.is_none(tail, queue.waiting(), origin);
                let (first, after) = this.split_on(first);
                let queued = this.new_block();
                this.switch_to(first);
                this.field_set(generator, FIELD_HEAD, request, origin);
                this.jump_to(queued);
                this.switch_to(after);
                this.field_set(tail, REQUEST_FIELD_NEXT, request, origin);
                this.jump_to(queued);
                this.switch_to(queued);
                this.field_set(generator, FIELD_TAIL, request, origin);
                this.terminate(Terminator::Return(Some(promise)));

                this.switch_to(starts);
                this.field_set(generator, FIELD_STEP_RESULT, promise, origin);
                this.field_set(generator, FIELD_KIND, kind, origin);
                this.field_set(generator, FIELD_SENT, sent, origin);
                this.start_or_drain(at, queue, generator, kind, origin)?;
                this.terminate(Terminator::Return(Some(promise)));
                Ok(())
            },
        )
    }

    /// Serve the request in the frame: step the body, or answer as a finished
    /// generator. One that has not begun is finished by a `return()` or a
    /// `throw()` without running at all.
    fn start_or_drain(
        &mut self,
        at: NodeId,
        queue: &Queue,
        generator: ValueId,
        kind: ValueId,
        origin: &Origin,
    ) -> Result<(), Diagnostic> {
        let state = self.field(generator, FIELD_STATE, I32, origin);
        let zero = self.small(0, origin);
        let drains = self.new_block();
        let steps = self.new_block();
        let served = self.new_block();
        let unstarted = self.compare(BinOp::Eq, state, zero, origin);
        let (fresh, begun) = self.split_on(unstarted);
        self.switch_to(fresh);
        let next = self.small(REQUEST_NEXT, origin);
        let steps_it = self.compare(BinOp::Eq, kind, next, origin);
        let abandoned = self.new_block();
        self.terminate(Terminator::Branch {
            cond: steps_it,
            then_target: steps,
            then_args: Vec::new(),
            else_target: abandoned,
            else_args: Vec::new(),
        });
        self.switch_to(abandoned);
        let finished = self.small(-1, origin);
        self.field_set(generator, FIELD_STATE, finished, origin);
        self.jump_to(drains);
        self.switch_to(begun);
        let is_finished = self.compare(BinOp::Lt, state, zero, origin);
        self.terminate(Terminator::Branch {
            cond: is_finished,
            then_target: drains,
            then_args: Vec::new(),
            else_target: steps,
            else_args: Vec::new(),
        });
        self.switch_to(drains);
        self.call_own(queue, "drain", vec![generator], HirType::Void, origin);
        self.jump_to(served);
        self.switch_to(steps);
        let step = self.generator_dispatch(at, queue.class)?;
        self.push(OpKind::Retain(generator), HirType::Void, origin.clone());
        self.push(
            OpKind::Call {
                callee: step,
                args: vec![generator],
                frame: None,
            },
            HirType::Void,
            origin.clone(),
        );
        self.jump_to(served);
        self.switch_to(served);
        Ok(())
    }

    fn lower_take(&mut self, at: NodeId, queue: &Queue) -> Result<Func, Diagnostic> {
        self.queue_function(
            queue,
            "take",
            at,
            &[],
            HirType::Bool,
            |this, params, origin| {
                let generator = params[0];
                let head = this.field(generator, FIELD_HEAD, queue.waiting(), origin);
                let empty = this.is_none(head, queue.waiting(), origin);
                let (empty, waiting) = this.split_on(empty);
                this.switch_to(empty);
                let no = this.push(OpKind::ConstBool(false), HirType::Bool, origin.clone());
                this.terminate(Terminator::Return(Some(no)));
                this.switch_to(waiting);
                for (from, to, ty) in [
                    (REQUEST_FIELD_PROMISE, FIELD_STEP_RESULT, queue.promise()),
                    (REQUEST_FIELD_KIND, FIELD_KIND, I32),
                    (REQUEST_FIELD_SENT, FIELD_SENT, HirType::Erased),
                ] {
                    let value = this.field(head, from, ty, origin);
                    this.field_set(generator, to, value, origin);
                }
                let next = this.field(head, REQUEST_FIELD_NEXT, queue.waiting(), origin);
                let last = this.is_none(next, queue.waiting(), origin);
                this.field_set(generator, FIELD_HEAD, next, origin);
                let (last, taken) = this.split_on(last);
                this.switch_to(last);
                let none = this.push(OpKind::ConstNull, queue.waiting(), origin.clone());
                this.field_set(generator, FIELD_TAIL, none, origin);
                this.jump_to(taken);
                this.switch_to(taken);
                let yes = this.push(OpKind::ConstBool(true), HirType::Bool, origin.clone());
                this.terminate(Terminator::Return(Some(yes)));
                Ok(())
            },
        )
    }

    fn lower_drain(&mut self, at: NodeId, queue: &Queue) -> Result<Func, Diagnostic> {
        self.queue_function(
            queue,
            "drain",
            at,
            &[],
            HirType::Void,
            |this, params, origin| {
                let generator = params[0];
                let each = this.new_block();
                this.jump_to(each);
                this.switch_to(each);
                let served = this.new_block();
                let kind = this.field(generator, FIELD_KIND, I32, origin);
                let next = this.small(REQUEST_NEXT, origin);
                let steps = this.compare(BinOp::Eq, kind, next, origin);
                let (steps, abrupt) = this.split_on(steps);
                this.switch_to(steps);
                this.answer(queue, generator, None, true, origin);
                this.jump_to(served);
                this.switch_to(abrupt);
                let throw = this.small(REQUEST_THROW, origin);
                let throws = this.compare(BinOp::Eq, kind, throw, origin);
                let (throws, returns) = this.split_on(throws);
                this.switch_to(throws);
                let reason = this.field(generator, FIELD_SENT, HirType::Erased, origin);
                this.reject_request(queue, generator, reason, origin);
                this.jump_to(served);
                // A `return(v)` awaits `v`, and the ones behind it wait for that.
                this.switch_to(returns);
                let promise = HirType::Managed(ManagedType::Promise(Box::new(HirType::Void)));
                this.call_own(queue, "awaitReturn", vec![generator], promise, origin);
                this.terminate(Terminator::Return(None));
                this.switch_to(served);
                let more = this.call_own(queue, "take", vec![generator], HirType::Bool, origin);
                let done = this.new_block();
                this.terminate(Terminator::Branch {
                    cond: more,
                    then_target: each,
                    then_args: Vec::new(),
                    else_target: done,
                    else_args: Vec::new(),
                });
                this.switch_to(done);
                this.terminate(Terminator::Return(None));
                Ok(())
            },
        )
    }

    fn reject_request(
        &mut self,
        queue: &Queue,
        generator: ValueId,
        reason: ValueId,
        origin: &Origin,
    ) {
        let promise = self.take_promise(queue, generator, origin);
        self.runtime_call(
            "nts_promise_reject_value",
            vec![promise, reason],
            HirType::Void,
            origin.clone(),
        );
    }

    /// `AsyncGeneratorAwaitReturn`: a `return(v)` made of a finished generator
    /// answers once `v` settles.
    fn lower_await_return(&mut self, at: NodeId, queue: &Queue) -> Result<Func, Diagnostic> {
        let returns = HirType::Managed(ManagedType::Promise(Box::new(HirType::Void)));
        self.queue_function(
            queue,
            "awaitReturn",
            at,
            &[],
            returns.clone(),
            |this, params, origin| {
                let generator = params[0];
                let promise =
                    this.runtime_call("nts_promise_new", Vec::new(), returns, origin.clone());
                this.async_result = Some(AsyncResult {
                    promise,
                    payload: HirType::Void,
                    // It settles with no value at all.
                    absent: Absent::Impossible,
                    written: None,
                });
                let sent = this.field(generator, FIELD_SENT, HirType::Erased, origin);
                let entry = this.bindings.clone();
                this.exits.push(Exit::Handler(Handler::empty()));
                let awaited = this.await_operand(at, sent, &HirType::Erased);
                let Some(Exit::Handler(frame)) = this.exits.pop() else {
                    unreachable!("pushed immediately above")
                };
                awaited?;
                this.answer(queue, generator, None, true, origin);
                let served = this.new_block();
                this.jump_to(served);
                if let Some(handler) = frame.block {
                    let reason = this.open_handler(handler, &frame, &entry, origin);
                    this.switch_to(handler);
                    this.reject_request(queue, generator, reason, origin);
                    this.jump_to(served);
                }
                this.switch_to(served);
                this.drain_what_waits(queue, generator, origin);
                this.runtime_call(
                    "nts_promise_fulfill_void",
                    vec![promise],
                    HirType::Void,
                    origin.clone(),
                );
                this.terminate(Terminator::Return(Some(promise)));
                Ok(())
            },
        )
    }
}

/// What a throw leaves for a promise at a node, with no `try` around it: an
/// `async function*`'s body, a `for await`, and the statements of a module that
/// waits, whose importers its error goes to.
pub(super) fn rejecting_regions(probe: &FuncBuilder<'_>, at: NodeId) -> Vec<NodeId> {
    if let Some((true, _)) = super::for_each_parts(probe, at) {
        return vec![at];
    }
    if probe.kind_of(at) == Some(super::syntax::SOURCE_FILE) {
        return super::async_modules::rejecting_statements(probe, at);
    }
    let modifiers = probe.node(at).modifiers;
    if modifiers.contains(nts_semantic_schema::DeclarationModifiers::ASYNC)
        && modifiers.contains(nts_semantic_schema::DeclarationModifiers::GENERATOR)
    {
        return probe
            .children(at)
            .into_iter()
            .filter(|child| probe.kind_of(*child) == Some(super::syntax::BLOCK))
            .collect();
    }
    Vec::new()
}

/// The functions of every queued class a body named: see the module's own
/// words.
pub(super) fn lower_queue_functions(
    layout_collector: &mut LayoutCollector,
    snapshot: &LoweringSnapshot<'_>,
    shared: &Shared,
    lowered: &mut Lowered,
    wanted: &mut std::collections::BTreeSet<usize>,
) {
    type Lower<'a> = fn(&mut FuncBuilder<'a>, NodeId, &Queue) -> Result<Func, Diagnostic>;
    fn functions<'a>() -> [Lower<'a>; 4] {
        [
            FuncBuilder::lower_request,
            FuncBuilder::lower_take,
            FuncBuilder::lower_drain,
            FuncBuilder::lower_await_return,
        ]
    }
    for (class, at) in std::mem::take(&mut lowered.arrivals.async_generators) {
        for lower in functions() {
            let mut builder = shared.builder(
                snapshot,
                NO_FOREIGN.get_or_init(rustc_hash::FxHashMap::default),
                Copy::default(),
            );
            let func = builder.queue_of(at, class).and_then(|queue| match queue {
                Some(queue) => lower(&mut builder, at, &queue),
                None => Err(builder.unsupported(at, "a queue of a class that has none")),
            });
            match func {
                Ok(func) => lowered.program.funcs.push(func),
                Err(diagnostic) => lowered.diagnostics.push(diagnostic),
            }
            builder.arrivals.async_generators.clear();
            builder.harvest(wanted, &mut lowered.arrivals);
            layout_collector.collect(&mut lowered.program, builder.layouts.into_layouts());
        }
    }
}
