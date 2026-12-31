//! An interface with a `[Symbol.iterator]` or a `next` whose value is no object
//! laid out for it.
//!
//! `Iterable<number>` names what a value can do, and an array, a `Set` and a
//! generator can all do it. A walk that calls the function an object holds in a
//! field reads that field where the interface's own layout puts it, so it has to
//! know that the object has that layout. The conversions a program spells out are
//! checked where they are written. These are not:
//!
//! - an override that answers a generator where the interface declares an
//!   `Iterable<number>`. The walk is refused, since the declarations say so;
//! - a value that went through an erased slot, a `Map`'s for one. The walk asks
//!   the object for its class and stops by name.
//!
//! Only walks that read such a field, and array patterns, ask: the test is one
//! compare of the object's class for each that implements the interface, before
//! the first step.

use super::iterable_walks::Acquisition;
use super::iterator_calls::Entry;
use super::{
    Absent, ClassTest, Diagnostic, FuncBuilder, HirType, ManagedType, NodeId, OpKind, TypeId, UnOp,
    ValueId,
};

impl FuncBuilder<'_> {
    /// Before a walk at `at` acquires an iterator from `value`, a `ty`, as
    /// `acquired` says: where it reads a function out of a field, that `value`
    /// has the layout of a `ty`.
    pub(super) fn check_what_is_walked(
        &mut self,
        at: NodeId,
        (value, ty): (ValueId, TypeId),
        acquired: &Acquisition,
    ) -> Result<(), Diagnostic> {
        let HirType::Managed(ManagedType::Object(iterator)) = acquired.iterator else {
            return Ok(());
        };
        if acquired.holds_its_method()
            || acquired.reserved.is_none() && self.held_next(at, iterator)?.is_some()
        {
            self.stop_at_another_layout(at, value, ty)?;
        }
        Ok(())
    }

    /// Stop by name where `value`, an interface `ty`, is no object the program
    /// makes for it: one with the interface's own layout, or of a class or a
    /// literal related to it. Any other has neither its fields nor a row in its
    /// table of methods. Nothing is asked of a type that is no interface.
    pub(super) fn stop_at_another_layout(
        &mut self,
        at: NodeId,
        value: ValueId,
        ty: TypeId,
    ) -> Result<(), Diagnostic> {
        if !self.hierarchy.faces.contains(&ty) {
            return Ok(());
        }
        if self.an_override_answers_a_generator_for(ty) {
            return Err(self.unsupported(
                at,
                "a walk of an interface that a method of the program answers with a generator",
            ));
        }
        let mut classes = self.with_subclasses(vec![ty]);
        let literals = self.hierarchy.literal_methods.owners();
        classes.extend(literals.filter(|owner| self.descends_from(*owner, ty)));
        classes.sort_unstable_by_key(|ty| ty.0);
        classes.dedup();
        let origin = self.origin(at);
        let value = self.erased(value, Absent::Impossible, &origin);
        let known = self.push(
            OpKind::InstanceOf {
                value,
                classes,
                test: ClassTest::Class,
            },
            HirType::Bool,
            origin.clone(),
        );
        let foreign = self.push(
            OpKind::Unary {
                op: UnOp::Not,
                operand: known,
            },
            HirType::Bool,
            origin,
        );
        self.stop_when(
            at,
            foreign,
            "a walk of an interface over a value that is no object of a class implementing it",
        );
        Ok(())
    }

    /// Whether a method declared to answer a `ty` has an override that answers a
    /// generator, whose frame has no field of a `ty`.
    fn an_override_answers_a_generator_for(&self, ty: TypeId) -> bool {
        self.hierarchy
            .member_fillers
            .get()
            .into_iter()
            .flat_map(super::interfaces::MemberFillers::each)
            .any(|(root, key, bodies)| {
                self.member_return_type(root, &key.key)
                    .and_then(|declared| self.represent_result(declared))
                    == Some(HirType::Managed(ManagedType::Object(ty)))
                    && bodies.iter().any(|body| self.generators.contains_key(body))
            })
    }
}

impl Acquisition {
    /// Whether `[Symbol.iterator]` is a function the object holds in a field.
    const fn holds_its_method(&self) -> bool {
        matches!(self.entry, Entry::Held(_))
    }
}
