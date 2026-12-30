//! `for await` over a **synchronous** sequence.
//!
//! The language walks one through an `AsyncFromSyncIterator`: every step takes
//! an element, awaits it, and answers a promise of the result, which the loop
//! awaits in turn. No object here stands for that iterator. What of it a
//! program can see is when things run, so this walks the sequence as a plain
//! `for...of` does and spends the microtasks it would:
//!
//! ```text
//! an element           Await(element), then one more
//! the end              Await(completion), then one more
//! a rejected element   Await(element), the sequence closed, then one more
//! left early           Await(return().value), then one more where the sequence
//!                      was closed, and one where it has no `return` to call
//! ```
//!
//! Each one more is a microtask with no promise made for it
//! ([`crate::hir::settled`]).

use super::exceptions::Exit;
use super::generator_iteration::GeneratorClose;
use super::iterable_walks::{Head, Walk};
use super::iterator_close::{Action, Selection};
use super::loop_flow::Loop;
use super::{
    ClassTest, Diagnostic, FuncBuilder, GeneratorKind, HirType, ManagedType, NodeId, OpKind,
    Origin, Step, Terminator, TypeId, ValueId, syntax,
};

/// A synchronous sequence a `for await` walks, and what a way out of the loop
/// does to it.
#[derive(Clone)]
pub(super) struct FromSync {
    at: NodeId,
    closes: Option<SyncClose>,
}

#[derive(Clone)]
enum SyncClose {
    Iterator(Action),
    Generator(GeneratorClose),
}

impl SyncClose {
    fn exit(&self) -> Exit {
        match self {
            Self::Iterator(action) => Exit::Iterator(*action),
            Self::Generator(close) => Exit::Generator(close.clone()),
        }
    }
}

impl FuncBuilder<'_> {
    /// The [`FromSync`] of a walk `for await` makes, or `None` for a walk that
    /// is asynchronous itself.
    pub(super) fn walk_from_sync(
        &self,
        id: NodeId,
        walk: &Walk,
    ) -> Result<Option<FromSync>, Diagnostic> {
        let closes = match walk {
            Walk::Generator {
                asynchronous: true, ..
            } => return Ok(None),
            Walk::Generator { .. } => Self::generator_close_of(walk, id).map(SyncClose::Generator),
            Walk::Protocol { iterator, .. }
                if self.kind_of(id) == Some(syntax::YIELD_EXPRESSION)
                    && self.has_a_return(*iterator) =>
            {
                return Err(self.unsupported(
                    id,
                    "a `yield*` in an async generator over a synchronous iterator with a `return`",
                ));
            }
            Walk::Protocol { iterator, .. } => match self.iterators.closes_at(id) {
                None => None,
                Some(selection) if selection.always_returns() => {
                    Some(SyncClose::Iterator(Action {
                        at: id,
                        iterator: *iterator,
                    }))
                }
                Some(_) => {
                    return Err(self.unsupported(
                        id,
                        "a `for await` over a synchronous iterator that may have no `return`",
                    ));
                }
            },
            Walk::Native(_) => {
                return Err(self.unsupported(id, "a `for await` over a host's own sequence"));
            }
            _ => None,
        };
        let suspends = self.async_result.is_some()
            || self
                .generator
                .as_ref()
                .is_some_and(|frame| frame.kind == GeneratorKind::Async);
        if !suspends {
            return Err(self.unsupported(
                id,
                "a `for await` outside an `async` function, whose step has nowhere to suspend",
            ));
        }
        Ok(Some(FromSync { at: id, closes }))
    }

    /// Take the next step, whose throw reaches the loop a microtask later.
    pub(super) fn step_from_sync(
        &mut self,
        from: &FromSync,
        walk: &Walk,
        origin: &Origin,
    ) -> Result<(ValueId, ValueId), Diagnostic> {
        if let Walk::Protocol { result, .. } = walk {
            let HirType::Managed(ManagedType::Object(ty)) = result else {
                return Err(self.unknown_iterator_result(from.at));
            };
            self.check_iterator_result_fields(from.at, *ty)?;
        }
        self.across(vec![Exit::Tick(from.at)], |this| {
            this.protocol_step(from.at, walk, origin)
        })
    }

    /// Lower something with these actions between it and everything around it.
    fn across<T>(
        &mut self,
        exits: Vec<Exit>,
        lower: impl FnOnce(&mut Self) -> Result<T, Diagnostic>,
    ) -> Result<T, Diagnostic> {
        let outside = self.exits.len();
        self.exits.extend(exits);
        let lowered = lower(self);
        self.exits.truncate(outside);
        lowered
    }

    /// Branch into the body, or out of the loop two microtasks later.
    pub(super) fn test_from_sync(
        &mut self,
        from: &FromSync,
        cond: ValueId,
        completion: Option<ValueId>,
        record: &Loop,
        origin: &Origin,
    ) -> Result<(), Diagnostic> {
        let finished = self.new_block();
        self.terminate(Terminator::Branch {
            cond,
            then_target: record.body,
            then_args: Vec::new(),
            else_target: finished,
            else_args: Vec::new(),
        });
        self.switch_to(finished);
        if let Some(result) = completion {
            self.across(vec![Exit::Tick(from.at)], |this| {
                this.await_iterator_result(from.at, result, true)
            })?;
        } else {
            self.await_nothing(origin);
        }
        self.await_nothing(origin);
        let args = self.carried_now(&record.carried);
        let (exit, _) = self.exit_of(record.depth);
        self.terminate(Terminator::Jump { target: exit, args });
        Ok(())
    }

    /// Await the value of the result from a written iterator. A finished
    /// `next()` cannot close the iterator again. `return()` may answer either
    /// arm, and neither arm closes again on rejection.
    pub(super) fn await_iterator_result(
        &mut self,
        at: NodeId,
        result: ValueId,
        finished: bool,
    ) -> Result<(), Diagnostic> {
        let origin = self.origin(at);
        let HirType::Managed(ManagedType::Object(ty)) = self.values[result.0 as usize].ty else {
            return Err(self.unknown_iterator_result(at));
        };
        self.check_iterator_result_fields(at, ty)?;
        let layout = self.layout_of(at, ty)?;
        let yielded = layout.index_of("value");
        let completed = if self.is_a_provided_iterator_result(&layout) {
            self.iterator_completion_field(&layout)
        } else {
            yielded
        };
        if finished {
            return self.await_iterator_field(at, result, &layout, completed, &origin);
        }
        self.check_iterator_close_value(at, &layout, yielded)?;
        if completed != yielded {
            self.check_iterator_close_value(at, &layout, completed)?;
        }
        let Some(done) = self.read_iterator_done(result, &layout, &origin) else {
            return self.await_iterator_field(at, result, &layout, yielded, &origin);
        };
        if completed == yielded {
            return self.await_iterator_field(at, result, &layout, yielded, &origin);
        }
        let (yes, no) = self.split_on(done);
        let join = self.new_block();
        for (block, field) in [(yes, completed), (no, yielded)] {
            self.switch_to(block);
            self.lower_arm(|this| {
                this.await_iterator_field(at, result, &layout, field, &origin)?;
                this.terminate(Terminator::Jump {
                    target: join,
                    args: Vec::new(),
                });
                Ok(())
            })?;
        }
        self.switch_to(join);
        Ok(())
    }

    pub(super) fn await_erased_iterator_return(
        &mut self,
        at: NodeId,
        result: ValueId,
        layouts: &[TypeId],
    ) -> Result<(), Diagnostic> {
        if layouts.is_empty() {
            return Err(self.unknown_iterator_result(at));
        }
        let layouts = self.plain_iterator_return_layouts(at, layouts)?;
        let origin = self.origin(at);
        let join = self.new_block();
        for (ty, layout) in layouts {
            let matches = self.push(
                OpKind::InstanceOf {
                    value: result,
                    classes: vec![ty],
                    test: ClassTest::Layout,
                },
                HirType::Bool,
                origin.clone(),
            );
            let (yes, no) = self.split_on(matches);
            self.switch_to(yes);
            self.lower_arm(|this| {
                let object = this.push(
                    OpKind::unerase(result),
                    HirType::Managed(ManagedType::Object(ty)),
                    origin.clone(),
                );
                this.read_iterator_done(object, &layout, &origin);
                this.await_iterator_field(at, object, &layout, layout.index_of("value"), &origin)?;
                this.terminate(Terminator::Jump {
                    target: join,
                    args: Vec::new(),
                });
                Ok(())
            })?;
            self.switch_to(no);
        }
        let reason = self.push(
            OpKind::ConstString(
                "an erased iterator return result whose `value` layout is unknown".into(),
            ),
            HirType::Managed(ManagedType::String),
            origin.clone(),
        );
        self.runtime_call("nts_refused", vec![reason], HirType::Void, origin.clone());
        self.terminate(Terminator::Unreachable);
        self.switch_to(join);
        Ok(())
    }

    fn unknown_iterator_result(&self, at: NodeId) -> Diagnostic {
        self.unsupported(
            at,
            "a synchronous iterator result whose `done` and `value` layout is unknown",
        )
    }

    fn check_iterator_result_fields(&self, at: NodeId, ty: TypeId) -> Result<(), Diagnostic> {
        for name in ["done", "value"] {
            if self
                .member_property(ty, &name.into())
                .is_some_and(|member| {
                    matches!(member.kind, nts_semantic_schema::MemberKind::Accessor(_))
                })
            {
                return Err(self.unsupported(
                    at,
                    &format!("a synchronous iterator result with a `{name}` accessor"),
                ));
            }
        }
        Ok(())
    }

    fn plain_iterator_return_layouts(
        &mut self,
        at: NodeId,
        types: &[TypeId],
    ) -> Result<Vec<(TypeId, super::Layout)>, Diagnostic> {
        types
            .iter()
            .map(|&ty| {
                self.check_iterator_result_fields(at, ty)?;
                let layout = self.layout_of(at, ty)?;
                if self.is_a_provided_iterator_result(&layout) {
                    return Err(self.unknown_iterator_result(at));
                }
                self.check_iterator_close_value(at, &layout, layout.index_of("value"))?;
                Ok((ty, layout))
            })
            .collect()
    }

    fn check_iterator_close_value(
        &self,
        at: NodeId,
        layout: &super::Layout,
        field: Option<u32>,
    ) -> Result<(), Diagnostic> {
        let Some(field) = field else { return Ok(()) };
        let ty = &layout.fields[field as usize].ty;
        let thenable = match ty {
            HirType::Managed(ManagedType::Object(object)) => {
                self.member_property(*object, &"then".into()).is_some()
                    || !self.thenable_candidates(ty).is_empty()
            }
            HirType::Erased => self.snapshot.types.iter().any(|record| {
                matches!(&record.kind, nts_semantic_schema::TypeKind::Object { properties }
                    if properties.iter().any(|member| member.name.is_name("then")))
            }),
            _ => false,
        };
        if thenable {
            return Err(self.unsupported(
                at,
                "a synchronous iterator close whose `value` may be a non-Promise thenable",
            ));
        }
        Ok(())
    }

    fn read_iterator_done(
        &mut self,
        result: ValueId,
        layout: &super::Layout,
        origin: &Origin,
    ) -> Option<ValueId> {
        let field = layout.index_of("done")?;
        Some(self.push(
            OpKind::FieldGet {
                object: result,
                field,
            },
            layout.fields[field as usize].ty.clone(),
            origin.clone(),
        ))
    }

    fn await_iterator_field(
        &mut self,
        at: NodeId,
        result: ValueId,
        layout: &super::Layout,
        field: Option<u32>,
        origin: &Origin,
    ) -> Result<(), Diagnostic> {
        if let Some(field) = field {
            let value = self.push(
                OpKind::FieldGet {
                    object: result,
                    field,
                },
                layout.fields[field as usize].ty.clone(),
                origin.clone(),
            );
            self.await_operand(at, value, &HirType::Erased)?;
        } else {
            self.await_nothing(origin);
        }
        Ok(())
    }

    /// Await what one step read. Two values are a `[key, value]` pair the
    /// program sees as an array, which is no promise and is awaited in hand.
    pub(super) fn await_from_sync(
        &mut self,
        from: &FromSync,
        head: &Head,
        values: Vec<ValueId>,
        origin: &Origin,
    ) -> Result<Vec<ValueId>, Diagnostic> {
        let values = if let [value] = values.as_slice() {
            let bound = match head {
                Head::InOrder(names) => names.first().copied().flatten(),
                Head::Halves(_) => None,
                Head::Pattern(node) | Head::Assign(node) => Some(*node),
            };
            let bound = bound.and_then(|name| self.type_of(name));
            vec![self.await_an_element(from, *value, bound.as_ref(), origin)?]
        } else {
            self.await_nothing(origin);
            values
        };
        self.await_nothing(origin);
        Ok(values)
    }

    /// `Await(element)`, closing the sequence where that rejects.
    pub(super) fn await_an_element(
        &mut self,
        from: &FromSync,
        element: ValueId,
        want: Option<&HirType>,
        origin: &Origin,
    ) -> Result<ValueId, Diagnostic> {
        let mut exits = vec![Exit::Tick(from.at)];
        exits.extend(from.closes.as_ref().map(SyncClose::exit));
        let payload = want.cloned().unwrap_or(HirType::Erased);
        let awaited = self.across(exits, |this| this.await_operand(from.at, element, &payload))?;
        let awaits = &self.values[awaited.0 as usize].ty;
        Ok(match want {
            Some(want) if *awaits == HirType::Erased && *want != HirType::Erased => {
                self.push(OpKind::unerase(awaited), want.clone(), origin.clone())
            }
            _ => awaited,
        })
    }

    /// `yield*` over a synchronous sequence in an async generator: a `for await`
    /// of it whose body answers with each element.
    pub(super) fn delegate_from_sync(
        &mut self,
        id: NodeId,
        walk: Walk,
        sequence: ValueId,
        yields: &HirType,
    ) -> Result<(), Diagnostic> {
        let origin = self.origin(id);
        let Some(from) = self.walk_from_sync(id, &walk)? else {
            return Err(self.unsupported(id, "a `yield*` of unexpected shape"));
        };
        if matches!(walk, Walk::Protocol { .. } | Walk::Generator { .. }) && self.is_thrown_into() {
            return Err(self.unsupported(
                id,
                "a `throw()` handed down by `yield*` to a synchronous iterator",
            ));
        }
        self.carry_the_throws_of(&[id]);
        let (sequence, index, lent) = self.walk_start(&walk, sequence, &origin)?;
        let carried: Vec<u32> = index.into_iter().collect();
        let steps = !matches!(walk, Walk::Protocol { .. } | Walk::Generator { .. });
        let record = self.begin_loop(id, &carried, steps, &origin)?;
        let (stepped, at) = if let Some(index) = index {
            (None, self.bindings[&index])
        } else {
            let (step, done) = self.step_from_sync(&from, &walk, &origin)?;
            (Some(step), done)
        };
        let cond = self.walk_condition(&walk, at, sequence, &origin)?;
        let completion = stepped.filter(|_| matches!(walk, Walk::Protocol { .. }));
        self.test_from_sync(&from, cond, completion, &record, &origin)?;
        self.switch_to(record.body);
        let element = self.walk_element(&walk, sequence, at, stepped, &origin)?;
        let element = self.await_an_element(&from, element, Some(yields), &origin)?;
        self.await_nothing(&origin);
        let element = self.coerce(element, yields, id)?;
        self.lower_closing_body(id, Exit::FromSync(from), record.depth, |this| {
            this.answer_with_an_element(id, element, |this, _| {
                // Only a sequence with no `throw` of its own gets here.
                this.throw_provided_error(
                    id,
                    "TypeError",
                    "The iterator does not provide a 'throw' method",
                )
            })
            .map(drop)
        })?;
        let step = match index {
            None => Step::None,
            Some(cursor) => Step::Walk {
                cursor,
                walk,
                sequence,
            },
        };
        self.end_loop(&record, step)?;
        self.unlend_walked(lent, &origin);
        Ok(())
    }

    fn has_a_return(&self, iterator: ValueId) -> bool {
        let HirType::Managed(ManagedType::Object(ty)) = self.values[iterator.0 as usize].ty else {
            return false;
        };
        Selection::resolve(self, ty).is_some()
    }

    /// Whether the generator this body is may be sent a `throw()`.
    fn is_thrown_into(&self) -> bool {
        self.generator
            .as_ref()
            .and_then(|frame| self.queued_generators.get(&frame.declared))
            .is_some_and(|requests| requests.throws)
    }

    /// `AsyncIteratorClose` of one, on a way out of the loop.
    pub(super) fn close_from_sync(
        &mut self,
        from: &FromSync,
        pending: Option<ValueId>,
    ) -> Result<(), Diagnostic> {
        let origin = self.origin(from.at);
        let Some(close) = from.closes.clone() else {
            self.await_nothing(&origin);
            return Ok(());
        };
        let closes = |this: &mut Self| match &close {
            SyncClose::Iterator(action) => this.await_iterator_return(*action),
            SyncClose::Generator(close) => {
                this.close_walked_generator(close, None)?;
                this.await_nothing(&origin);
                Ok(())
            }
        };
        // What the close itself throws comes a microtask sooner: it rejects the
        // promise `return()` answers, with no result to await first.
        if pending.is_some() {
            self.close_discarding(from.at, closes)?;
        } else {
            self.across(vec![Exit::Tick(from.at)], closes)?;
        }
        self.await_nothing(&origin);
        Ok(())
    }

    /// Whether [`Self::close_from_sync`] runs any of the program's own code.
    pub(super) fn closing_from_sync_runs_code(&self, from: &FromSync) -> bool {
        match &from.closes {
            Some(SyncClose::Iterator(_)) => true,
            Some(SyncClose::Generator(close)) => self.closing_runs_code(close.frame),
            None => false,
        }
    }
}
