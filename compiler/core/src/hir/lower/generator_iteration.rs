//! Lower generator and iterator-result operations, including async steps, generator dispatch, and value-presence checks.

use super::iterable_walks::Next;
use super::{
    BinOp, Callee, Diagnostic, Exit, FuncBuilder, GeneratorKind, HirType, Layout, ManagedType,
    NodeId, OpKind, Origin, PropertyKey, SemanticSnapshot, Terminator, TypeId, TypeKind, ValueId,
    Walk, abstract_generator_kind, contains_kind, has_finally, kind_at, provided, syntax, walk,
    without_the_raising_suffix,
};
use crate::hir::{generator_frame, is_generator_frame};

/// A generator a walk steps, and how to close it ([`FuncBuilder::close_generator`]).
#[derive(Clone)]
pub(super) struct GeneratorClose {
    /// The walk, for the origin of what the close emits.
    pub at: NodeId,
    pub frame: ValueId,
    /// The walk's own resumption, direct or through the slot.
    pub resume: Callee,
    /// Whether that resumption is the raising one, whose flag is tested.
    pub raises: bool,
}

/// A suspended body may run cleanup code when closed.
pub(super) fn generator_close_runs_code(snapshot: &SemanticSnapshot, node: NodeId) -> bool {
    let mut found = false;
    walk(snapshot, node, &mut |child| {
        found = found
            || (kind_at(snapshot, child) == Some(syntax::TRY_STATEMENT)
                && has_finally(snapshot, child)
                && contains_kind(snapshot, child, syntax::YIELD_EXPRESSION));
    });
    found
}

/// The element type of an `IteratorResult<T, …>`, where this type is one.
///
/// Recognised **by name**, deliberately, and the reason is the one
/// `decompose.rs` gives for its own name list: "a rule like *carry any library
/// interface whose members are representable* is the version that sounds
/// principled and pulls the graph in through the first type whose members
/// happen to qualify; a name is a decision that can be read."
///
/// Both spellings arrive. A `next()` annotated `IteratorResult<T>` returns the
/// union of the two arms, and one annotated `IteratorYieldResult<T>` returns a
/// single arm — so this answers for the union and for either arm alone, and the
/// element comes from whichever arm yields. The return arm's `value` is
/// `TReturn`, represented independently when an async walk awaits it.
pub(super) fn iterator_result_element(snapshot: &SemanticSnapshot, ty: TypeId) -> Option<TypeId> {
    let record = snapshot.types.get(ty.0 as usize)?;
    match &record.kind {
        // The union. Every member has to be one of the two arms, so that a
        // wider union that merely contains them is not mistaken for one.
        TypeKind::Union(members) => {
            let mut yielded = None;
            for member in members {
                match provided(snapshot, *member) {
                    Some("IteratorYieldResult") => {
                        yielded = iterator_result_value(snapshot, *member);
                    }
                    Some("IteratorReturnResult") => {}
                    _ => return None,
                }
            }
            yielded
        }
        // The yield arm alone, which is what a `next()` annotated
        // `IteratorYieldResult<T>` returns. The *return* arm alone is not
        // provided for: it yields nothing, so there is no element to name, and
        // its `value` is the `TReturn` that gets no slot — a `next()` that can
        // only finish is a shape nothing in the corpus writes, and refusing it
        // says so rather than inventing an element type.
        TypeKind::Object { .. } if provided(snapshot, ty) == Some("IteratorYieldResult") => {
            iterator_result_value(snapshot, ty)
        }
        _ => None,
    }
}

/// The type of `value` in an object `next()` answers.
pub(super) fn iterator_result_value(snapshot: &SemanticSnapshot, arm: TypeId) -> Option<TypeId> {
    let TypeKind::Object { properties } = &snapshot.types.get(arm.0 as usize)?.kind else {
        return None;
    };
    properties
        .iter()
        .find(|property| property.name.is_name("value"))
        .map(|property| property.ty)
}

/// Internal storage for the other arm of the public `value` property.
fn iterator_completion_key() -> PropertyKey {
    PropertyKey::Private("@iteratorCompletion".into())
}

/// Can a value of this type be a *finished* iterator result?
///
/// The union can, and its `value` is therefore only readable where something
/// has ruled the return arm out. The yield arm alone cannot: its `done` is
/// `false` by declaration, so its `value` is the element and reading it needs
/// no proof at all.
///
/// **This is the whole guard**, and the reason there is no new analysis behind
/// it: TypeScript narrows `IteratorResult<T>` by `done` itself, so inside
/// `if (!r.done)` the checker has already replaced the union with the yield
/// arm. Asking the narrowed type is asking the language's own rule rather than
/// a second, weaker derivation of it -- which is what a `flow.rs` relation on
/// the `done` field would have been, and it would have disagreed with the
/// checker the first time the two were spelled differently.
fn may_be_a_finished_iterator_result(snapshot: &SemanticSnapshot, ty: TypeId) -> bool {
    iterator_result_element(snapshot, ty).is_some()
        && matches!(
            snapshot.types.get(ty.0 as usize).map(|record| &record.kind),
            Some(TypeKind::Union(_)),
        )
}

impl FuncBuilder<'_> {
    /// One turn of the iteration protocol: the call that advances the iterator,
    /// and the `done` it answered with.
    ///
    /// One step of an `async function*`, which is a promise made and awaited.
    ///
    /// A synchronous generator's step is one call that answers `done`. This is
    /// four things, and the shape is forced by there being **no caller standing
    /// in front of the resumption** once it awaits:
    ///
    /// ```text
    ///   p = nts_promise_new()      the promise for this step
    ///   frame.result = p           where the resumption will find it
    ///   retain frame               the resumption may hand it to the runtime
    ///   resume(frame)              runs until it yields, awaits, or finishes
    ///   done = await p != 0        the suspension, in *this* function's frame
    /// ```
    ///
    /// The `await` is an ordinary [`OpKind::Await`] in the enclosing `async`
    /// function, so the loop's own suspension machinery is the one that already
    /// works -- this adds no second mechanism for waiting.
    ///
    /// **The element does not ride the promise.** It is left in `yielded`, and
    /// the body reads it from the frame exactly as a synchronous generator's
    /// body does, so an async walk allocates one promise per step and no
    /// `{ value, done }` object ever.
    ///
    /// The retain mirrors the entry of an ordinary `async` function: a
    /// resumption that suspends leaves the frame with the runtime, which holds
    /// it until the subscription fires, and `give_the_frame_back` returns the
    /// reference at every exit that is not a suspension -- each `yield`
    /// included, because a yield ends the step.
    pub(super) fn async_generator_step(
        &mut self,
        id: NodeId,
        frame: ValueId,
        resume: Callee,
        queue: Option<&super::async_generators::Queue>,
        origin: &Origin,
    ) -> Result<(ValueId, ValueId), Diagnostic> {
        if self.async_result.is_none()
            && !self
                .generator
                .as_ref()
                .is_some_and(|frame| frame.kind == GeneratorKind::Async)
        {
            return Err(self.unsupported(
                id,
                "a `for await` outside an `async` function, whose step has nowhere to suspend",
            ));
        }
        // One whose requests queue is asked for its next element as anybody
        // else asks, and answers with an `IteratorResult`.
        if let Some(queue) = queue {
            return self.queued_step(id, frame, queue, origin);
        }
        let promise = self.start_step(frame, resume, origin);
        let settled = self.push(
            OpKind::Await {
                promise,
                rejects_to: None,
            },
            HirType::NUMBER,
            origin.clone(),
        );
        self.record_rejection(id, settled)?;
        let zero = self.push(OpKind::ConstFloat(0.0), HirType::NUMBER, origin.clone());
        let done = self.push(
            OpKind::Binary {
                op: BinOp::Ne,
                lhs: settled,
                rhs: zero,
            },
            HirType::Bool,
            origin.clone(),
        );
        Ok((frame, done))
    }

    /// Both come from a single `next()`, and the result is handed back so the
    /// body can read the element out of the same one.
    pub(super) fn protocol_step(
        &mut self,
        id: NodeId,
        walk: &Walk,
        origin: &Origin,
    ) -> Result<(ValueId, ValueId), Diagnostic> {
        if let Walk::Generator {
            frame,
            resume,
            asynchronous: true,
            queue,
            ..
        } = walk
        {
            return self.async_generator_step(id, *frame, resume.clone(), queue.as_deref(), origin);
        }
        if let Walk::Generator {
            frame,
            resume,
            raises,
            ..
        } = walk
        {
            let answered = self.resume_generator(id, *frame, resume.clone(), *raises, origin)?;
            return Ok((*frame, answered));
        }
        let Walk::Protocol {
            iterator,
            next,
            result,
            done,
            ..
        } = walk
        else {
            return Err(self.unsupported(id, "a `for...of` with no cursor and no iterator"));
        };
        let (iterator, done) = (*iterator, *done);
        let step = match next {
            Next::Method {
                callee,
                raises,
                rest,
            } => {
                let mut args = vec![iterator];
                if let Some(rest) = rest {
                    args.push(self.array_from_values(id, Vec::new(), rest)?);
                }
                let step = self.push(
                    OpKind::Call {
                        callee: callee.clone(),
                        args,
                        frame: None,
                    },
                    result.clone(),
                    origin.clone(),
                );
                if *raises {
                    self.implicit_raise_test(id, origin)?;
                }
                step
            }
            Next::Held(function) => self.call_held(id, iterator, *function, result)?,
        };
        let answered = self.push(
            OpKind::FieldGet {
                object: step,
                field: done,
            },
            HirType::Bool,
            origin.clone(),
        );
        Ok((step, answered))
    }

    /// Resumption returns `done`. Check the raise before the caller can
    /// inspect it or read the frame's yielded value.
    fn resume_generator(
        &mut self,
        at: NodeId,
        frame: ValueId,
        resume: Callee,
        raises: bool,
        origin: &Origin,
    ) -> Result<ValueId, Diagnostic> {
        let direct = matches!(resume, Callee::Direct(_));
        let done = self.call_generator_resume(frame, resume, origin);
        if raises {
            if direct && !self.iterators.generator_request(at) {
                self.emit_the_raise_test(origin);
            } else {
                self.implicit_raise_test(at, origin)?;
            }
        }
        Ok(done)
    }

    fn call_generator_resume(
        &mut self,
        frame: ValueId,
        resume: Callee,
        origin: &Origin,
    ) -> ValueId {
        self.push(
            OpKind::Call {
                callee: resume,
                args: vec![frame],
                frame: None,
            },
            HirType::Bool,
            origin.clone(),
        )
    }

    /// Whether a type is a generator frame, and what it yields.
    ///
    /// Named beside [`Self::generator_element`] rather than folded into it
    /// because the question differs: that one is handed a frame's type id and
    /// asks what it yields, and this one is handed *any* representation and asks
    /// whether it is a frame at all.
    ///
    /// A frame, or an abstract generator, and nothing else: `Iterator<T>` has a
    /// type argument too, but it holds a user's iterator as well as a frame, so
    /// a call on it takes the interface's dispatch.
    pub(super) fn generator_element_of(&self, ty: &HirType) -> Option<HirType> {
        let HirType::Managed(ManagedType::Object(frame)) = ty else {
            return None;
        };
        if !is_generator_frame(*frame) && abstract_generator_kind(self.snapshot, *frame).is_none() {
            return None;
        }
        self.generator_element(*frame)
    }

    /// A generator's frame, and what stepping it looks like.
    ///
    /// The frame is already here -- calling the generator made it, and calling
    /// one runs none of the body -- so unlike [`Self::protocol_walk`] this
    /// builds nothing. What it has to find is the *name* of the resumption,
    /// which does not exist yet: [`crate::hir::suspend`] splits the generator into
    /// an entry and a resumption long after this runs. The name is derived from
    /// the generator's, and the generator is whatever call produced this value.
    ///
    /// A generator walked **anywhere but where it was made** therefore has no
    /// name to take, and is not refused: the frame itself knows which body to
    /// resume, so [`Self::generator_dispatch`] reads the slot the abstract
    /// generator declares. A parameter, a field and a call that returned one all
    /// go that way. This paragraph said that case was "refused, by name" for as
    /// long as the dispatch had existed, which is the failure record 0161 is
    /// about: a true sentence goes false when the code beside it moves, and
    /// nothing checks a comment.
    ///
    /// So the *only* thing the direct path needs is certainty that the call it
    /// is naming is the generator's own. `self.generator_calls` carries that,
    /// and the op does not -- see the field. Guessing from the op emitted a call
    /// to `make__resume` for a plain `make` that merely handed a generator back.
    pub(super) fn generator_walk(
        &mut self,
        sequence: NodeId,
        value: ValueId,
    ) -> Result<Walk, Diagnostic> {
        self.generator_resumption(sequence, value, true)
    }

    fn generator_resumption(
        &mut self,
        sequence: NodeId,
        value: ValueId,
        walking: bool,
    ) -> Result<Walk, Diagnostic> {
        let HirType::Managed(ManagedType::Object(frame)) = self.values[value.0 as usize].ty else {
            unreachable!("the caller matched an object type");
        };
        // Cloned so the borrow of `values` ends here: building the indirect
        // dispatch needs `&mut self`, because naming the slot may have to lay
        // the abstract generator out.
        let made_here = match &self.values[value.0 as usize].kind {
            OpKind::Call {
                callee: Callee::Direct(name),
                ..
            } if self.generator_calls.contains(&value) => Some(name.clone()),
            _ => None,
        };
        let declared = self.generator_declared(frame).unwrap_or(frame);
        let asynchronous =
            abstract_generator_kind(self.snapshot, declared) == Some(GeneratorKind::Async);
        let carries = !asynchronous
            && (self.raises
                || self.a_try_in_this_function_would_catch()
                || self.a_walk_closed_from_here_runs_code()
                || self.async_body.is_some()
                || (!walking && self.async_result.is_some()));
        let (resume, raises) = if let Some(name) = made_here {
            self.direct_generator_resumption(
                sequence,
                frame,
                &name,
                !walking && !asynchronous,
                carries,
            )?
        } else {
            let raises = carries && self.generator_family_raises(sequence, declared)?;
            let mut resume = self.generator_dispatch(sequence, declared)?;
            if raises {
                let Callee::Virtual { slot, declared } = &mut resume else {
                    unreachable!("a generator dispatch has a frame slot");
                };
                *slot = crate::hir::suspend::RAISING_RESUME_PLACEHOLDER;
                declared.push_str(super::RAISING_SUFFIX);
            }
            (resume, raises)
        };
        let Some(layout) = self.generator_element(frame) else {
            return Err(self.unsupported(sequence, "a generator whose element was not reserved"));
        };
        // **A generator with no `yield` in it has element `never`**, and the
        // walk reads the frame's `yielded` slot inside the loop body -- a body
        // that can never run, since the resumption answers `done` immediately.
        // The read is still *emitted*, and a value of type `never` reaching
        // code generation is **invalid HIR**: `emit-c` prints `refusing to emit
        // code from invalid HIR`, writes nothing and exits 0.
        //
        // Refused by name instead. That is strictly better than what stood
        // here -- a program that produced no output and no diagnostic naming
        // the construct -- and it is the honest shape of the gap: nothing can
        // be read out of an uninhabited slot, and giving it a width here would
        // disagree with the field `suspend.rs` actually built (measured:
        // `expected Int { bits: 32 }, found Float { bits: 64 }`).
        let queue = match self.async_generator_class(value) {
            Some(class) => self.queue_of(sequence, class)?,
            None => None,
        };
        Ok(Walk::Generator {
            frame: value,
            resume,
            element: layout,
            asynchronous,
            raises,
            queue,
        })
    }

    fn direct_generator_resumption(
        &self,
        at: NodeId,
        frame: TypeId,
        name: &str,
        written: bool,
        carries: bool,
    ) -> Result<(Callee, bool), Diagnostic> {
        let (ordinary, suffix) = without_the_raising_suffix(name);
        let raises = if written {
            // The call that made the frame may have had a different handler.
            carries && (!suffix.is_empty() || self.direct_generator_raises(at, frame)?)
        } else {
            !suffix.is_empty()
        };
        let body = if raises && suffix.is_empty() {
            format!("{ordinary}{}", super::RAISING_SUFFIX)
        } else if raises {
            name.to_owned()
        } else {
            ordinary.to_owned()
        };
        Ok((
            Callee::Direct(crate::hir::suspend::resume_name(&body)),
            raises,
        ))
    }

    fn direct_generator_raises(&self, at: NodeId, frame: TypeId) -> Result<bool, Diagnostic> {
        let Some(declaration) = self
            .generators
            .iter()
            .find_map(|(&node, &index)| (generator_frame(index) == frame).then_some(node))
        else {
            return Ok(false);
        };
        let Some(symbol) = self
            .name_node(declaration)
            .and_then(|name| self.node(name).symbol)
        else {
            return Ok(false);
        };
        self.generator_body_raises(at, declaration, symbol.0)
    }

    fn generator_family_raises(&self, at: NodeId, declared: TypeId) -> Result<bool, Diagnostic> {
        let Some(targets) = self.iterators.generator_targets(declared) else {
            self.check_untracked_generator_step(at)?;
            return Ok(false);
        };
        // A closure's raising body exists where the program's closures carry a
        // raise; elsewhere a `throw` in one ends the program.
        let mut raises = false;
        if self.iterators.an_anonymous_generator_makes(declared) {
            raises = self.hierarchy.closures_carry && self.hierarchy.raising_call_slot.is_some();
            if !raises {
                self.check_untracked_generator_step(at)?;
            }
        }
        for target in targets {
            raises |= self.generator_body_raises(at, target.declaration, target.symbol)?;
        }
        Ok(raises)
    }

    fn generator_body_raises(
        &self,
        at: NodeId,
        body: NodeId,
        symbol: u32,
    ) -> Result<bool, Diagnostic> {
        let raises = self.throwing.contains(&symbol);
        if raises && !self.raising.contains(&body) {
            return Err(self.unsupported(at, "a generator whose raising resumption is unavailable"));
        }
        Ok(raises)
    }

    fn check_untracked_generator_step(&self, at: NodeId) -> Result<(), Diagnostic> {
        if self.a_try_in_this_function_would_catch() {
            return Err(self.unsupported(
                at,
                "a `for...of` inside a `try` over a generator this site did not make -- it \
                 arrived as a parameter, a field or another call's result, so the step \
                 dispatches at the resumption slot, which holds the ordinary body, and a \
                 `throw` from it would end the program rather than reach this handler",
            ));
        }
        if self.a_walk_closed_from_here_runs_code() {
            return Err(self.unsupported(
                at,
                "a `for...of` over a generator this site did not make, inside a walk whose \
                 close runs code -- the step dispatches at the resumption slot, which holds \
                 the ordinary body, and a `throw` from it would end the program without \
                 closing the walk",
            ));
        }
        Ok(())
    }

    /// What the `n`th generator yields, from the reservation the lowering made.
    ///
    /// The frames are handed out in source order, so the id says which
    /// generator this is; asking the frame's *layout* would not work, because
    /// [`crate::hir::suspend`] has not built one yet.
    /// **Total, and it was not.** The subtraction assumed the argument *is* a
    /// frame, which every caller satisfied by having matched on one first --
    /// until `generator_element_of` asked the question of any object type at
    /// all, which is the whole point of that helper. An ordinary object's id is
    /// below the frame range, so it underflowed.
    ///
    /// In release it wrapped to a number no reservation matches and the `find`
    /// answered `None`, which is the right answer by accident. The gate's
    /// overflow-checked build said so; `cargo test --release` cannot.
    /// What a generator's frame holds in its `yielded` slot.
    ///
    /// **`never` is answered truthfully**, and a reader that cannot store one
    /// deals with it. Mapping it to a number here was tried and is wrong: the
    /// frame's slot type is decided by `suspend.rs` from the generator's
    /// `yield`s, so a different answer here disagrees with the field that
    /// actually exists -- `expected Int { bits: 32 }, found Float { bits: 64 }`
    /// in a `module#init` that had inlined the walk.
    ///
    /// `function* g() {}` walked by a `for...of` reads this slot before testing
    /// whether there is anything in it, and a `never` reaching code generation
    /// is invalid HIR. That is **not new** -- it predates the `next()` work,
    /// and both compilers refuse the same program -- and it is recorded rather
    /// than half-fixed here. `generator_next` handles its own case, where the
    /// result object's slot is the compiler's own and can hold a zero.
    pub(super) fn generator_element(&self, frame: TypeId) -> Option<HirType> {
        // A concrete frame names its declaration; the abstract generator *is*
        // the declaration, and carries the same type argument directly.
        let declared = self.generator_declared(frame).unwrap_or(frame);
        let argument = *self
            .snapshot
            .type_arguments
            .get(&declared)
            .and_then(|arguments| arguments.first())?;
        Some(crate::hir::suspend::yielded_slot(self.represent(argument)?))
    }

    /// How to resume a generator this call site did not make.
    ///
    /// The receiver is typed as the abstract generator — that is what a
    /// parameter declared `Generator<T, …>` holds — so the slot it declares is
    /// the dispatch, and the name it declares gives the call its signature. Both
    /// come from the layout rather than being rebuilt here, because a slot
    /// numbered twice is a slot two places must agree about.
    /// `g.next()` where `g` is a generator the program is holding.
    ///
    /// **A generator value is a frame, and a frame has no `next`.** It is
    /// *resumed*: the resumption answers whether it produced anything and
    /// leaves the element in the frame's `yielded` slot -- which
    /// `a-generator-method` recorded as "exactly the two halves of an
    /// `IteratorResult`, so what is missing is not the step but the object".
    /// The object arrived on 2026-09-19, so this is the step it was missing.
    ///
    /// `value` is stored unconditionally, from `yielded`. When the generator is
    /// finished that slot holds whatever it last left there -- and nothing can
    /// read it, because `refuse_unguarded_iterator_value` permits `.value` only
    /// where the checker has ruled the finished arm out. The same guarantee the
    /// `{ done: true, value: undefined }` zero rests on, reached from the other
    /// side.
    ///
    /// **An argument is refused.** `g.next(v)` resumes the suspended `yield`
    /// *with* `v`, which the resumption's signature has no parameter for;
    /// dropping it would be a wrong answer rather than a missing one.
    pub(super) fn generator_next(
        &mut self,
        id: NodeId,
        frame: ValueId,
        member: NodeId,
        arguments: &[NodeId],
    ) -> Result<ValueId, Diagnostic> {
        if !arguments.is_empty() {
            return Err(self.unsupported(
                id,
                "a `next(v)` that sends a value into a generator, which its resumption has no \
                 parameter for",
            ));
        }
        // **Share the walk's resumption selector.** It decides whether the
        // resumption is named directly -- a frame made
        // by a call in this function -- or dispatched through a slot, and
        // asking that question again here got it wrong: `generator_dispatch`
        // wants a *layout* for the frame, and a frame made here has a synthetic
        // type the snapshot has never heard of, so `const g = upto(n);
        // g.next()` refused with `an object type that is not in the snapshot`.
        let Walk::Generator {
            resume,
            element,
            raises,
            ..
        } = self.generator_resumption(id, frame, false)?
        else {
            return Err(self.unsupported(id, "a generator whose walk is not a frame"));
        };
        let Some(HirType::Managed(ManagedType::Object(result))) = self.type_of(id) else {
            return Err(self.unrepresentable(id, "a `next()` result"));
        };
        let layout = self.layout_of(id, result)?;
        if !self.is_a_provided_iterator_result(&layout) {
            return Err(self.unsupported(id, "a `next()` whose result is not an `IteratorResult`"));
        }

        let origin = self.origin(member);
        let done = self.resume_generator(id, frame, resume, raises, &origin)?;
        // **The same fact `begin_generator` refuses, said at the call.** That
        // refusal fires while lowering the *generator*; this is a different
        // function, and `generator_element` answers from the type argument
        // rather than from whether the generator was accepted -- so a `next()`
        // built the read anyway and stored a `never` into the result's slot:
        // `StoreType { expected: Int { bits: 32 }, found: Never }`.
        if matches!(element, HirType::Never) {
            return Err(self.unsupported(
                id,
                "a `next()` on a generator that yields nothing, whose frame has no element slot \
                 to answer with",
            ));
        }
        self.generator_answer(frame, done, element, result, &layout, member)
    }

    /// `IteratorClose` of a generator: what leaving a walk of one early, an
    /// array pattern that stops short of its end and `return()` all do.
    ///
    /// By its state ([`crate::hir::suspend::FIELD_STATE`]). Suspended at the
    /// `k`th `yield`, it is resumed with `-(k + 1)` there, so the `yield` lands in the
    /// way out it lowered -- every `finally` around it runs -- and answers
    /// `done` unless a `finally` yields again. Not started, it finishes without
    /// running anything; finished, it stays so. Either answers `done`.
    pub(super) fn close_generator(
        &mut self,
        close: &GeneratorClose,
        origin: &Origin,
    ) -> Result<ValueId, Diagnostic> {
        const STATE: HirType = HirType::Int {
            bits: 32,
            signed: true,
        };
        let state = self.push(
            OpKind::FieldGet {
                object: close.frame,
                field: crate::hir::suspend::FIELD_STATE,
            },
            STATE,
            origin.clone(),
        );
        let zero = self.push(OpKind::ConstInt(0), STATE, origin.clone());
        let suspended = self.push(
            OpKind::Binary {
                op: BinOp::Gt,
                lhs: state,
                rhs: zero,
            },
            HirType::Bool,
            origin.clone(),
        );
        let resumed = self.new_block();
        let finished = self.new_block();
        let join = self.new_block();
        let done = self.push_block_param(join, HirType::Bool, origin.clone());
        self.terminate(Terminator::Branch {
            cond: suspended,
            then_target: resumed,
            then_args: Vec::new(),
            else_target: finished,
            else_args: Vec::new(),
        });
        self.switch_to(resumed);
        // `-(k + 1)`, clear of the finished state `-1` (`FIELD_STATE`).
        let minus_one = self.push(OpKind::ConstInt(-1), STATE, origin.clone());
        let closing = self.push(
            OpKind::Binary {
                op: BinOp::Sub,
                lhs: minus_one,
                rhs: state,
            },
            STATE,
            origin.clone(),
        );
        self.field_set(
            close.frame,
            crate::hir::suspend::FIELD_STATE,
            closing,
            origin,
        );
        let answered = self.resume_generator(
            close.at,
            close.frame,
            close.resume.clone(),
            close.raises,
            origin,
        )?;
        self.terminate(Terminator::Jump {
            target: join,
            args: vec![answered],
        });
        self.switch_to(finished);
        let completed = self.push(OpKind::ConstInt(-1), STATE, origin.clone());
        self.field_set(
            close.frame,
            crate::hir::suspend::FIELD_STATE,
            completed,
            origin,
        );
        let yes = self.push(OpKind::ConstBool(true), HirType::Bool, origin.clone());
        self.terminate(Terminator::Jump {
            target: join,
            args: vec![yes],
        });
        self.switch_to(join);
        Ok(done)
    }

    /// The body of a walk over a generator, which a way out of it closes: a
    /// `break`, a `return`, a `continue` or `break` to an outer loop, a `throw`
    /// lowered here, or one a call or a rejected `await` in the body raises
    /// ([`Self::lower_closing_body`]). Running to the end closes nothing; the
    /// generator is done.
    /// A `continue` of this walk stays inside it.
    pub(super) fn lower_generator_body(
        &mut self,
        close: GeneratorClose,
        depth: usize,
        lower: impl FnOnce(&mut Self) -> Result<(), Diagnostic>,
    ) -> Result<(), Diagnostic> {
        let at = close.at;
        self.lower_closing_body(at, Exit::Generator(close), depth, lower)
    }

    /// A walk's generator closed on a way out of it; on a `throw`'s, anything
    /// the close raises is discarded and the original throw goes on.
    pub(super) fn close_walked_generator(
        &mut self,
        close: &GeneratorClose,
        pending: Option<ValueId>,
    ) -> Result<(), Diagnostic> {
        let origin = self.origin(close.at);
        if pending.is_none() {
            self.close_generator(close, &origin)?;
            return Ok(());
        }
        let close = close.clone();
        self.close_discarding(close.at, |this| {
            this.close_generator(&close, &origin)?;
            Ok(())
        })
    }

    /// Whether closing `frame` runs code: whether a generator that can be
    /// behind it has a `finally` around a `yield`, which a close resumes into.
    /// A frame of one generator answers for it; one typed as an abstract
    /// generator answers for every generator extending it, the program being
    /// closed.
    pub(super) fn closing_runs_code(&self, frame: ValueId) -> bool {
        let HirType::Managed(ManagedType::Object(ty)) = &self.values[frame.0 as usize].ty else {
            return true;
        };
        self.closing_a_generator_runs_code(*ty)
    }

    /// [`Self::closing_runs_code`] for a generator of type `ty`, a frame's or an
    /// abstract one's.
    pub(super) fn closing_a_generator_runs_code(&self, ty: TypeId) -> bool {
        let runs = |node| generator_close_runs_code(self.snapshot, node);
        if is_generator_frame(ty) {
            return self
                .generators
                .iter()
                .find(|(_, index)| generator_frame(**index) == ty)
                .is_none_or(|(node, _)| runs(*node));
        }
        self.generators.iter().any(|(node, index)| {
            self.generator_declared(generator_frame(*index))
                .is_none_or(|declared| declared == ty)
                && runs(*node)
        })
    }

    /// What closes the generator a walk steps, where a way out of the walk has
    /// to: a synchronous frame. An async generator's close is a promise the walk
    /// awaits ([`Self::async_close_of`]), so it answers `None`.
    pub(super) fn generator_close_of(walk: &Walk, at: NodeId) -> Option<GeneratorClose> {
        match walk {
            Walk::Generator {
                frame,
                resume,
                asynchronous: false,
                raises,
                ..
            } => Some(GeneratorClose {
                at,
                frame: *frame,
                resume: resume.clone(),
                raises: *raises,
            }),
            _ => None,
        }
    }

    /// `g.return(v)` where `g` is a generator the program is holding: the
    /// close a walk makes when it is left early ([`Self::close_generator`]), and
    /// the result that close answers.
    ///
    /// `value` is read from `yielded`, as `next()` reads it, which is the
    /// element exactly where the close answers *not done* -- a `finally` that
    /// yielded on the way out. Where it answers `done` the value is `v`, and
    /// nothing can read it there: `refuse_unguarded_iterator_value` permits
    /// `.value` only where the checker has ruled the finished arm out. So `v`
    /// is evaluated, for its effects, and given no slot, as `TReturn` has none.
    pub(super) fn generator_return(
        &mut self,
        id: NodeId,
        frame: ValueId,
        member: NodeId,
        arguments: &[NodeId],
    ) -> Result<ValueId, Diagnostic> {
        if arguments.len() > 1 {
            return Err(self.unsupported(id, "a `return()` with more than one argument"));
        }
        let walk = self.generator_resumption(id, frame, false)?;
        let Some(close) = Self::generator_close_of(&walk, id) else {
            return Err(self.unsupported(id, "a `return()` on a value that is not a generator"));
        };
        let Walk::Generator { element, .. } = walk else {
            unreachable!("a close is made only for a generator walk");
        };
        let Some(HirType::Managed(ManagedType::Object(result))) = self.type_of(id) else {
            return Err(self.unrepresentable(id, "a `return()` result"));
        };
        let layout = self.layout_of(id, result)?;
        if !self.is_a_provided_iterator_result(&layout) {
            return Err(
                self.unsupported(id, "a `return()` whose result is not an `IteratorResult`")
            );
        }
        if matches!(element, HirType::Never) {
            return Err(self.unsupported(
                id,
                "a `return()` on a generator that yields nothing, whose frame has no element \
                 slot to answer with",
            ));
        }
        for argument in arguments {
            self.lower_expression(*argument)?;
        }
        let origin = self.origin(member);
        let done = self.close_generator(&close, &origin)?;
        self.generator_answer(frame, done, element, result, &layout, member)
    }

    /// Resume at the suspended yield with an abrupt completion. With no
    /// applicable handler the dispatcher returns without taking the reason.
    pub(super) fn generator_throw(
        &mut self,
        id: NodeId,
        frame: ValueId,
        member: NodeId,
        arguments: &[NodeId],
    ) -> Result<ValueId, Diagnostic> {
        let HirType::Managed(ManagedType::Object(ty)) = self.values[frame.0 as usize].ty else {
            unreachable!("the receiver is a generator");
        };
        let declared = self.generator_declared(ty).unwrap_or(ty);
        if !self.iterators.receives_generator_throw(declared)
            || self.iterators.generator_targets(declared).is_none()
        {
            return Err(self.unsupported(id, "a `throw()` on a generator of an untracked family"));
        }
        if self.iterators.throw_can_reach_delegation(self, declared) {
            return Err(self.unsupported(
                id,
                "a synchronous generator `throw()` that may reach a `yield*`",
            ));
        }
        let Walk::Generator {
            resume, element, ..
        } = self.generator_resumption(id, frame, false)?
        else {
            unreachable!("a generator resumption uses a frame");
        };
        let Some(HirType::Managed(ManagedType::Object(result))) = self.type_of(id) else {
            return Err(self.unrepresentable(id, "a `throw()` result"));
        };
        let layout = self.layout_of(id, result)?;
        if !self.is_a_provided_iterator_result(&layout) {
            return Err(self.unsupported(id, "a `throw()` whose result is not an `IteratorResult`"));
        }

        let origin = self.origin(member);
        let reason = match arguments {
            [] => self.push(OpKind::ConstUndefined, HirType::Erased, origin.clone()),
            [value] => {
                let reason = self.lower_expecting(*value, &HirType::Erased)?;
                self.coerce(reason, &HirType::Erased, *value)?
            }
            _ => return Err(self.unsupported(id, "a `throw()` with more than one argument")),
        };
        let done = self.inject_generator_throw(id, frame, resume, reason, &origin)?;
        self.generator_answer(frame, done, element, result, &layout, member)
    }

    fn inject_generator_throw(
        &mut self,
        id: NodeId,
        frame: ValueId,
        resume: Callee,
        reason: ValueId,
        origin: &Origin,
    ) -> Result<ValueId, Diagnostic> {
        use crate::hir::suspend::{EXECUTING_STATE, FIELD_STATE, STATE_TYPE, THROW_STATE};

        let state = self.push(
            OpKind::FieldGet {
                object: frame,
                field: FIELD_STATE,
            },
            STATE_TYPE,
            origin.clone(),
        );
        let executing = self.small(EXECUTING_STATE, origin);
        let busy = self.compare(BinOp::Eq, state, executing, origin);
        let (reentered, inactive) = self.split_on(busy);
        self.switch_to(reentered);
        self.lower_arm(|this| {
            this.throw_provided_error(id, "TypeError", "Generator is already running")
        })?;
        self.switch_to(inactive);
        let offset = self.small(THROW_STATE, origin);
        let injecting = self.push(
            OpKind::Binary {
                op: BinOp::Add,
                lhs: state,
                rhs: offset,
            },
            STATE_TYPE,
            origin.clone(),
        );
        self.field_set(frame, FIELD_STATE, injecting, origin);
        // The reason belongs to the resumption until it takes it at the
        // landing. All other states return with the reason still in flight.
        self.runtime_call("nts_raise", vec![reason], HirType::Void, origin.clone());
        let done = self.call_generator_resume(frame, resume, origin);
        let flag = self.runtime_call("nts_raising", Vec::new(), STATE_TYPE, origin.clone());
        let zero = self.small(0, origin);
        let pending = self.compare(BinOp::Ne, flag, zero, origin);
        let (thrown, answered) = self.split_on(pending);
        self.switch_to(thrown);
        self.lower_arm(|this| {
            let completed = this.small(-1, origin);
            this.field_set(frame, FIELD_STATE, completed, origin);
            let reason = this.runtime_call(
                "nts_raise_take",
                Vec::new(),
                HirType::Erased,
                origin.clone(),
            );
            this.throw_erased(id, reason)
        })?;
        self.switch_to(answered);
        Ok(done)
    }

    fn generator_answer(
        &mut self,
        frame: ValueId,
        done: ValueId,
        element: HirType,
        result: TypeId,
        layout: &Layout,
        member: NodeId,
    ) -> Result<ValueId, Diagnostic> {
        let origin = self.origin(member);
        let yielded = self.push(
            OpKind::FieldGet {
                object: frame,
                field: crate::hir::suspend::FIELD_YIELDED,
            },
            element,
            origin.clone(),
        );
        let object = self.allocate(HirType::Managed(ManagedType::Object(result)), &origin);
        self.field_set(object, 0, done, &origin);
        let value = self.coerce(yielded, &layout.fields[1].ty.clone(), member)?;
        self.field_set(object, 1, value, &origin);
        Ok(object)
    }

    pub(super) fn generator_dispatch(
        &mut self,
        id: NodeId,
        ty: TypeId,
    ) -> Result<Callee, Diagnostic> {
        let slot = self
            .hierarchy
            .generator_slot
            .ok_or_else(|| self.unsupported(id, "a generator walked in a program with none"))?;
        let layout = self.layout_of(id, ty)?;
        let declared = layout.methods.get(&slot).cloned().ok_or_else(|| {
            self.unsupported(id, "a `for...of` over a value that is not a generator")
        })?;
        Ok(Callee::Virtual { slot, declared })
    }

    /// The abstract generator a frame extends: the `Generator<T, …>` the
    /// declaration wrote, or that the checker gave an unannotated `function*`
    /// -- or its context's ([`Self::generator_in_context`]).
    ///
    /// The same walk [`Self::generator_element`] needs one step earlier, so it
    /// is one function rather than two that must keep agreeing about which
    /// declaration a frame id belongs to.
    ///
    /// Answers `None` for any id that is not a generator frame, which is what
    /// makes it usable as a question rather than an assertion --
    /// `laid_out_as_a_prefix` asks it of every object type it meets.
    pub(super) fn generator_declared(&self, frame: TypeId) -> Option<TypeId> {
        let which = frame
            .0
            .checked_sub(crate::hir::SYNTHETIC_GENERATOR_FRAMES)? as usize;
        let node = self
            .generators
            .iter()
            .find(|(_, index)| **index == which)
            .map(|(node, _)| *node)?;
        let own = self.declared_result_type(node)?;
        Some(self.generator_in_context(node, own))
    }

    /// The abstract generator the generator `node` extends, given the one its
    /// own signature returns: its context's, where that is one of the same
    /// kind.
    ///
    /// **The context first.** `type Make = () => Generator<number>` is
    /// `Generator<number, any, any>`, and a closure stored as one is typed from
    /// its body as `Generator<number, void, any>`: two abstract generators, two
    /// layouts. A frame extending its own would be returned through `Make`
    /// typed as the other, whose resumption no frame overrides. So where the
    /// context names an abstract generator of the closure's kind
    /// ([`Self::contextual_return_type`]), the frame extends that one, and the
    /// shell, the frame and every call agree. It is the wider type, which the
    /// checker accepted the closure as: each `yield` is coerced to its element
    /// and the completion and `next`'s argument are the context's. A
    /// `function*` declaration has no context, and keeps its own.
    ///
    /// Both `begin_generator` and [`Self::generator_declared`] read the result
    /// through [`Self::declared_result_type`] before applying this context, so
    /// the frame and its readers name the same abstract generator.
    pub(super) fn generator_in_context(&self, node: NodeId, own: TypeId) -> TypeId {
        let kind = abstract_generator_kind(self.snapshot, own);
        self.contextual_return_type(node)
            .filter(|context| {
                kind.is_some() && abstract_generator_kind(self.snapshot, *context) == kind
            })
            .unwrap_or(own)
    }

    /// The layout an `IteratorResult<T>` gets, which nothing decomposes.
    ///
    /// **Provided rather than read**, the way `builtin::error_fields` is and for
    /// the reason that header gives: the two arms carry an optional property,
    /// `done?: false`, and an optional property needs a presence bit -- which
    /// changes a layout rather than adding to it. Providing one means neither
    /// arm is ever decomposed, so the modifier is never seen. A walk through
    /// `AsyncFromSyncIterator` needs storage for `TReturn`. The default
    /// `TReturn = any` uses the erased value representation.
    ///
    /// Per instantiation, unlike `Error`'s: the element comes from the yield
    /// arm, so `IteratorResult<number>` and `IteratorResult<string>` are two
    /// layouts and two names.
    ///
    /// `None` when this is not one, which is not the same as `Some(Err(..))` --
    /// a type this recognises but cannot represent the element of is a refusal,
    /// not a fall-through to the ordinary path.
    /// Whether a layout is one [`Self::provided_iterator_layout`] made.
    ///
    /// **Asked of the type, not of the name.** The name was the test until
    /// 2026-09-20, and it could not stay one: a provided layout is per
    /// instantiation, so its name has to distinguish `IteratorResult<Buffer[]>`
    /// from `IteratorResult<unknown>` -- and a name that distinguishes them
    /// cannot also be a constant to compare against. One string was doing two
    /// jobs and the jobs pull in opposite directions.
    ///
    /// `Layout::types` carries the instantiation this layout was built for, and
    /// `iterator_result_element` is the predicate the provider itself asks, so
    /// the two cannot drift.
    pub(super) fn is_a_provided_iterator_result(&self, layout: &Layout) -> bool {
        layout
            .types
            .first()
            .is_some_and(|ty| iterator_result_element(self.snapshot, *ty).is_some())
    }

    /// The two arms share `value` when their representations agree. That also
    /// preserves the layout of a structural `{ done, value }` returned through
    /// the iterator result signature.
    pub(super) fn iterator_completion_field(&self, layout: &Layout) -> Option<u32> {
        let ty = *layout.types.first()?;
        if !self.iterators.awaits_result(ty)
            || !matches!(
                self.snapshot.types.get(ty.0 as usize)?.kind,
                TypeKind::Union(_)
            )
        {
            return None;
        }
        layout
            .index_of_key(&iterator_completion_key())
            .or_else(|| layout.index_of("value"))
    }

    pub(super) fn provided_iterator_layout(
        &mut self,
        id: NodeId,
        ty: TypeId,
    ) -> Option<Result<Layout, Diagnostic>> {
        let element = iterator_result_element(self.snapshot, ty)?;
        Some((|| {
            let value = self
                .represent(element)
                .ok_or_else(|| self.unrepresentable(id, "an iterator's element"))?;
            // **An uninhabited yield arm still needs a slot.** A generator with
            // no `yield` in it has element `never`, so `IteratorYieldResult<never>`
            // can never be constructed and `next()` can only answer
            // `{ done: true }` -- but a layout has a fixed shape, so the slot
            // exists and has to have a width.
            //
            // The same decision as the zero this layout already stores for the
            // finished arm, and it rests on the same guarantee:
            // `refuse_unguarded_iterator_value` permits a `.value` read only
            // where the checker has ruled the finished arm out, and for a
            // `never` element that narrowing gives a value of type `never`
            // which no program can then use. Without this the field was
            // `HirType::Never` and the read of it was **invalid HIR** --
            // `a value of type \`never\` reached code generation`.
            let value = crate::hir::suspend::yielded_slot(value);
            self.materialize(id, &value)?;
            let mut fields = crate::hir::builtin::iterator_result_fields(value);
            if self.iterators.awaits_result(ty)
                && let TypeKind::Union(arms) = &self.snapshot.types[ty.0 as usize].kind
                && let Some(completion) = arms.iter().find_map(|arm| {
                    (provided(self.snapshot, *arm) == Some("IteratorReturnResult"))
                        .then(|| iterator_result_value(self.snapshot, *arm))
                        .flatten()
                })
            {
                let completion = match self.snapshot.types[completion.0 as usize].kind {
                    TypeKind::Any | TypeKind::Void | TypeKind::Undefined => HirType::Erased,
                    _ => self.represent(completion).ok_or_else(|| {
                        self.unrepresentable(id, "an awaited iterator completion")
                    })?,
                };
                let completion = crate::hir::suspend::yielded_slot(completion);
                if completion != fields[1].ty {
                    self.materialize(id, &completion)?;
                    let mut field = fields[1].clone();
                    field.name = iterator_completion_key();
                    field.ty = completion;
                    fields.push(field);
                }
            }
            let layout = Layout {
                types: vec![ty],
                // **Per instantiation, so the name has to be too.**
                // `iterator_result_element` gives a different element for
                // `IteratorResult<Buffer[]>` and `IteratorResult<unknown>`, so the
                // two layouts differ -- and both were named by the bare constant,
                // which the C emitter turns into a struct name. That is two
                // `struct NtsObj_IteratorResult` definitions in one translation
                // unit:
                //
                //   error: redefinition of 'NtsObj_IteratorResult'
                //   error: static assertion failed ... sizeof(...) == 48
                //
                // `http` and `process` both stopped building on it, and neither is
                // a shape any example carries. `Type{id}` is what every anonymous
                // layout is already distinguished by and it is unique by
                // construction.
                name: format!("{}{}", crate::hir::builtin::ITERATOR_RESULT, ty.0),
                interfaces: Vec::new(),
                fields,
                methods: std::collections::BTreeMap::new(),
                base: None,
            };
            self.layouts.push(layout.clone());
            Ok(layout)
        })())
    }

    /// May `value` be read off an iterator result here?
    ///
    /// `IteratorResult<T>`'s `value` is `T` on the yield arm and `TReturn` on
    /// the return arm. An ordinary `.value` read uses the yielded slot and
    /// requires that the checker has ruled out the finished arm. The implicit
    /// async walk can read its completion slot on the finished edge.
    ///
    /// Refused by name otherwise. That is strictly better than what stood here
    /// before -- the whole type was unrepresentable, so `for...of` over a
    /// hand-written iterator refused too -- and it is the difference between a
    /// construct this compiler declines and one it answers `0` for.
    ///
    /// **Two callers, because two paths reach the slot.** `member_of` lowers
    /// `r.value`, and `read_for_pattern` lowers `const { value } = r`. Written
    /// once, at the first, the second still read the zero: `probe.sh` had node
    /// answering `undefined` and this compiler answering `0` for a destructured
    /// `value` off a finished result, with the refusal already in the tree and
    /// looking like it covered the question.
    ///
    /// `protocol_step` needs no call: it builds its `FieldGet` directly on the
    /// edge where `done` is false, which is the proof by construction.
    pub(super) fn refuse_unguarded_iterator_value(
        &self,
        at: NodeId,
        receiver: ValueId,
        name: &str,
    ) -> Result<(), Diagnostic> {
        let HirType::Managed(ManagedType::Object(ty)) = self.values[receiver.0 as usize].ty else {
            return Ok(());
        };
        if name != "value"
            || self.receiver_cannot_be_finished(at)
            || !may_be_a_finished_iterator_result(self.snapshot, ty)
        {
            return Ok(());
        }
        Err(self.unsupported(
            at,
            "reading `value` off an iterator result that may be finished, which needs `done` ruled out at the read -- the slot holds the yielded representation and has no room for the `undefined` a finished iterator answers",
        ))
    }

    /// Has the checker already ruled out the finished arm at this read?
    ///
    /// The value's `HirType` carries the type the receiver was *built* at, and
    /// narrowing does not rewrite it: `const r = it.next()` makes one SSA value
    /// typed with the union, and reading `r` inside `if (!r.done)` hands back
    /// that same value. The narrowing lives on the *node*, which is where this
    /// looks.
    ///
    /// Asked of the receiver expression rather than of the access, because the
    /// access's own type is `value`'s and the question is about the object.
    ///
    /// **`false` for anything that is not an access**, which is how the
    /// destructuring caller gets its answer without asserting one.
    fn receiver_cannot_be_finished(&self, access: NodeId) -> bool {
        if !matches!(
            self.kind_of(access),
            Some(syntax::PROPERTY_ACCESS_EXPRESSION | syntax::ELEMENT_ACCESS_EXPRESSION)
        ) {
            return false;
        }
        let Some(receiver) = self.children(access).first().copied() else {
            return false;
        };
        let Some(narrowed) = self.snapshot.node_types.get(&receiver).copied() else {
            return false;
        };
        iterator_result_element(self.snapshot, narrowed).is_some()
            && !may_be_a_finished_iterator_result(self.snapshot, narrowed)
    }
}
