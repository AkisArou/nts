//! Which absence a null pointer among a walk's elements is.
//!
//! A `string | null` is one pointer, and a place that holds any value keeps a
//! tag beside it instead. Storing one there has to say what the null pointer
//! stands for, and an element has no expression of its own to ask: the place's
//! type (`unknown`) does not say, and the pointer cannot. What the walk steps
//! over does, by the checker's type of its elements or, where a source declares
//! nothing, by the records its `next()` answers.
//!
//! An element that is awaited first is asked about again: what a
//! `Promise<string | null>` settles with is the pointer then, and the promise's
//! own type is silent about it.

use nts_semantic_schema::{NodeId, TypeId, TypeKind};

use super::absence::Parts;
use super::answered_records::Answer;
use super::for_await::FromSync;
use super::generator_iteration::{iterator_result_element, iterator_result_value};
use super::iterable_walks::{Binds, Walk};
use super::{
    Absent, Diagnostic, FuncBuilder, HirType, ManagedType, MemberKey, Origin, ValueId, provided,
};
use crate::hir::tags::payload_is_a_reference;

/// A turn of a walk: the sequence, where in it, and what the step answered.
pub(super) type Turn = (ValueId, ValueId, Option<ValueId>);

impl FuncBuilder<'_> {
    /// [`Self::walk_element`] for a place that holds `want`. `sequence` is the
    /// expression walked, where there is one.
    pub(super) fn walk_element_into(
        &mut self,
        walk: &Walk,
        sequence: Option<NodeId>,
        (source, at, stepped): Turn,
        want: Option<&HirType>,
        origin: &Origin,
    ) -> Result<ValueId, Diagnostic> {
        let element = self.walk_element(walk, source, at, stepped, origin)?;
        let have = self.values[element.0 as usize].ty.clone();
        let absent = self.absence_in_a_walk(walk, sequence, &have);
        Ok(self.element_for(element, absent, want, origin))
    }

    /// [`Self::walk_element_into`] where a `for await` or an async generator's
    /// `yield*` awaits the element on the way.
    pub(super) fn awaited_element_into(
        &mut self,
        from: &FromSync,
        (walk, sequence): (&Walk, NodeId),
        turn: Turn,
        want: Option<&HirType>,
        origin: &Origin,
    ) -> Result<ValueId, Diagnostic> {
        let (source, at, stepped) = turn;
        let element = self.walk_element(walk, source, at, stepped, origin)?;
        let have = &self.values[element.0 as usize].ty;
        let absent = self.absence_in_a_walk(walk, Some(sequence), have);
        // A nullable promise is still a pointer in a sequence's storage.
        // Preserve the absence before choosing what to await, even when the
        // head can store the result in a single typed slot.
        let operand = match have {
            HirType::Managed(ManagedType::Promise(_)) => Some(&HirType::Erased),
            _ => want,
        };
        let element = self.element_for(element, absent, operand, origin);
        let element = self.await_an_element(from, element, want, origin)?;
        self.await_nothing(origin);
        let settles = &self.values[element.0 as usize].ty;
        if want != Some(&HirType::Erased) || !payload_is_a_reference(settles) {
            return Ok(element);
        }
        let absent = self.absence_settled_in_a_walk(walk, sequence)?;
        Ok(self.element_for(element, Some(absent), want, origin))
    }

    /// An element stored where a `want` goes, whose null pointer is `absent`.
    pub(super) fn element_for(
        &mut self,
        element: ValueId,
        absent: Option<Absent>,
        want: Option<&HirType>,
        origin: &Origin,
    ) -> ValueId {
        match absent {
            Some(absent @ (Absent::Null | Absent::Undefined)) if want == Some(&HirType::Erased) => {
                self.erased(element, absent, origin)
            }
            _ => element,
        }
    }

    /// The absence a null pointer among a walk's elements stands for: what the
    /// source's type says of them, or else what its `next()` laid out. `None`
    /// where neither says anything. Only a reference can be one.
    pub(super) fn absence_in_a_walk(
        &self,
        walk: &Walk,
        sequence: Option<NodeId>,
        element: &HirType,
    ) -> Option<Absent> {
        if !payload_is_a_reference(element) {
            return Some(Absent::Impossible);
        }
        let types = self.declared_elements(walk, sequence);
        let declared = (!types.is_empty()).then(|| self.parts_of_any(&types, false).absent());
        let answered = walk.answer().and_then(Answer::absent);
        declared
            .filter(|declared| *declared != Absent::Impossible)
            .or(answered)
            .or(declared)
    }

    /// The absence a null pointer among the elements of the array at `array` is.
    pub(super) fn absence_held_by(&self, array: NodeId, element: &HirType) -> Absent {
        if !payload_is_a_reference(element) {
            return Absent::Impossible;
        }
        self.parts_of_any(&self.elements_held_by(Some(array), 0), false)
            .absent()
    }

    /// The same of what the elements settle with. Two records may answer
    /// promises of one representation and of different absences, and then the
    /// pointer one settled with does not say which it came from.
    fn absence_settled_in_a_walk(
        &self,
        walk: &Walk,
        sequence: NodeId,
    ) -> Result<Absent, Diagnostic> {
        let declared = self.declared_elements(walk, Some(sequence));
        let [values, nothing] = walk
            .answer()
            .map_or_else(Default::default, |answer| self.values_of_an_answer(answer));
        // A record that holds nothing else may be a last one, so it says only
        // where no other does.
        let parts = [declared, values, nothing]
            .iter()
            .map(|types| self.parts_of_any(types, true))
            .find(Parts::admit_an_absence)
            .unwrap_or_default();
        if parts.null && parts.undefined {
            return Err(self.unsupported(
                sequence,
                "a wait for elements that settle with `null` and `undefined` as one value",
            ));
        }
        Ok(parts.absent())
    }

    /// What the checker says the elements of a walk are: nothing where it is
    /// silent, and one type for each that a tuple lists.
    fn declared_elements(&self, walk: &Walk, sequence: Option<NodeId>) -> Vec<TypeId> {
        let object = |value: ValueId| match self.values[value.0 as usize].ty {
            HirType::Managed(ManagedType::Object(ty)) => Some(ty),
            _ => None,
        };
        match walk {
            Walk::Protocol { iterator, .. } => object(*iterator)
                .and_then(|ty| self.element_of_an_iterator(ty))
                .into_iter()
                .collect(),
            Walk::Generator { frame, .. } => object(*frame)
                .and_then(|ty| self.element_of_a_generator(ty))
                .into_iter()
                .collect(),
            Walk::Counted {
                binds: Binds::Element,
                ..
            } => self.elements_held_by(sequence, 0),
            Walk::Table { read, .. } => {
                self.elements_held_by(sequence, usize::from(*read == "nts_map_value_at"))
            }
            _ => Vec::new(),
        }
    }

    /// The element types of the array or tuple at `sequence`, or of a table
    /// there, its type argument `at`.
    fn elements_held_by(&self, sequence: Option<NodeId>, at: usize) -> Vec<TypeId> {
        let Some(ty) = sequence.and_then(|node| self.snapshot.node_types.get(&node)) else {
            return Vec::new();
        };
        let held = |ty: TypeId| match &self.snapshot.types.get(ty.0 as usize)?.kind {
            TypeKind::Array(element) => Some(vec![*element]),
            TypeKind::Tuple(tuple) => Some(tuple.elements.clone()),
            _ => Some(vec![*self.snapshot.type_arguments.get(&ty)?.get(at)?]),
        };
        self.parts_of(*ty)
            .present
            .into_iter()
            .filter_map(|ty| held(self.stated(ty)))
            .flatten()
            .collect()
    }

    fn element_of_a_generator(&self, ty: TypeId) -> Option<TypeId> {
        let declared = self.generator_declared(ty).unwrap_or(ty);
        let arguments = self.snapshot.type_arguments.get(&declared)?;
        arguments.first().copied()
    }

    fn element_of_an_iterator(&self, ty: TypeId) -> Option<TypeId> {
        let result = self.implicit_answer(ty, &MemberKey::named("next"))?;
        iterator_result_element(self.snapshot, result)
            .or_else(|| iterator_result_value(self.snapshot, result))
    }

    /// The types of `value` in the records a walk reads one of, and in those
    /// that hold an absence and nothing else.
    fn values_of_an_answer(&self, answer: &Answer) -> [Vec<TypeId>; 2] {
        let (nothing, values) = answer
            .records_read()
            .into_iter()
            .filter_map(|record| self.member_property(record, &"value".into()))
            .map(|member| member.ty)
            .partition(|ty| self.parts_of(*ty).are_only_absences());
        [values, nothing]
    }

    /// The parts of a value of one of `types`, `settled` if it is awaited.
    fn parts_of_any(&self, types: &[TypeId], settled: bool) -> Parts {
        let mut all = Parts::default();
        for ty in types {
            let parts = self.parts_of(*ty);
            all.null |= parts.null;
            all.undefined |= parts.undefined;
            for arm in parts.present {
                let arguments = self.snapshot.type_arguments.get(&arm);
                match arguments.and_then(|arguments| arguments.first()) {
                    Some(payload) if settled && provided(self.snapshot, arm) == Some("Promise") => {
                        let payload = self.parts_of_any(&[*payload], true);
                        all.null |= payload.null;
                        all.undefined |= payload.undefined;
                        all.present.extend(payload.present);
                    }
                    _ => all.present.push(arm),
                }
            }
        }
        all
    }
}
