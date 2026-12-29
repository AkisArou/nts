//! A **synchronous** sequence an async generator's `yield*` walks.
//!
//! The language walks one through an `AsyncFromSyncIterator`: every step takes
//! an element, awaits it, and answers a promise of the result, which the walk
//! awaits in turn. No object here stands for that iterator. What of it a
//! program can see is when things run, so this walks the sequence as a plain
//! `for...of` does and spends the microtasks it would:
//!
//! ```text
//! an element           Await(element), then one more
//! the end              two
//! a rejected element   Await(element), the sequence closed, then one more
//! left early           two where the sequence was closed, and one where it has
//!                      no `return` to call
//! ```
//!
//! Each one more is a microtask with no promise made for it
//! ([`crate::hir::settled`]).

use super::exceptions::Exit;
use super::generator_iteration::GeneratorClose;
use super::iterable_walks::Walk;
use super::iterator_close::Selection;
use super::loop_flow::Loop;
use super::{
    Diagnostic, FuncBuilder, HirType, ManagedType, NodeId, OpKind, Origin, Step, Terminator,
    ValueId,
};

/// A synchronous sequence walked asynchronously, and what a way out of the walk
/// does to it.
#[derive(Clone)]
pub(super) struct FromSync {
    at: NodeId,
    closes: Option<GeneratorClose>,
}

impl FuncBuilder<'_> {
    /// The [`FromSync`] of such a walk, or `None` for one that is asynchronous
    /// itself.
    pub(super) fn walk_from_sync(
        &self,
        id: NodeId,
        walk: &Walk,
    ) -> Result<Option<FromSync>, Diagnostic> {
        let closes = match walk {
            Walk::Generator {
                asynchronous: true, ..
            } => return Ok(None),
            Walk::Generator { .. } => Self::generator_close_of(walk, id),
            Walk::Protocol { iterator, .. } if self.has_a_return(*iterator) => {
                return Err(self.unsupported(
                    id,
                    "a `yield*` in an async generator over a synchronous iterator with a `return`",
                ));
            }
            Walk::Native(_) => {
                return Err(self.unsupported(
                    id,
                    "a `yield*` in an async generator over a host's own sequence",
                ));
            }
            _ => None,
        };
        Ok(Some(FromSync { at: id, closes }))
    }

    /// Take the next step, whose throw reaches the loop a microtask later.
    pub(super) fn step_from_sync(
        &mut self,
        from: &FromSync,
        walk: &Walk,
        origin: &Origin,
    ) -> Result<(ValueId, ValueId), Diagnostic> {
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
    pub(super) fn test_from_sync(&mut self, cond: ValueId, record: &Loop, origin: &Origin) {
        let finished = self.new_block();
        self.terminate(Terminator::Branch {
            cond,
            then_target: record.body,
            then_args: Vec::new(),
            else_target: finished,
            else_args: Vec::new(),
        });
        self.switch_to(finished);
        self.await_nothing(origin);
        self.await_nothing(origin);
        let args = self.carried_now(&record.carried);
        let (exit, _) = self.exit_of(record.depth);
        self.terminate(Terminator::Jump { target: exit, args });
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
        exits.extend(from.closes.clone().map(Exit::Generator));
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
        self.test_from_sync(cond, &record, &origin);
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
        let closes = |this: &mut Self| this.close_walked_generator(&close, None);
        // What the close itself throws comes a microtask sooner: it rejects the
        // promise `return()` answers, with no result to await first.
        if pending.is_some() {
            self.close_discarding(from.at, |this| {
                closes(this)?;
                this.await_nothing(&origin);
                Ok(())
            })?;
        } else {
            self.across(vec![Exit::Tick(from.at)], closes)?;
            self.await_nothing(&origin);
        }
        self.await_nothing(&origin);
        Ok(())
    }

    /// Whether [`Self::close_from_sync`] runs any of the program's own code.
    pub(super) fn closing_from_sync_runs_code(&self, from: &FromSync) -> bool {
        from.closes
            .as_ref()
            .is_some_and(|close| self.closing_runs_code(close.frame))
    }
}
