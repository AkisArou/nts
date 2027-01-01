//! Read or update array elements and lower array methods, choosing counted-element helpers where ownership requires them.

use super::iteration_callbacks::IterationCallback;
use super::{
    Absent, ArrayFill, BinOp, Branch, Callee, Diagnostic, FuncBuilder, HirType, ManagedType,
    MethodsOf, NodeId, NumericBuiltin, OpKind, Origin, Step, Terminator, TypeKind, UnOp, ValueId,
    access, claimed_reads, describe, iteration_method, property_keys, syntax,
};
use crate::hir::array_helpers::{self, ArrayOp, Slots};

/// An Objective-C property: its declaration, and the selectors that read and
/// write it. `setter` is `None` for a `readonly` one.
/// One argument of a `push` or an `unshift`, evaluated before any insert.
pub(super) enum Pending {
    Value(ValueId),
    Spread(Spread),
}

/// A `...ys` argument as it was evaluated: the array and the length it had.
pub(super) struct Spread {
    node: NodeId,
    source: ValueId,
    slot: HirType,
    count: ValueId,
}

impl FuncBuilder<'_> {
    /// The runtime helper that performs `op` on an array of `element`, or the
    /// refusal of `what`: a typed array's elements are narrower than any slot
    /// a helper reads.
    pub(super) fn array_helper(
        &self,
        at: NodeId,
        op: ArrayOp,
        element: &HirType,
        what: &str,
    ) -> Result<&'static str, Diagnostic> {
        Slots::of(element)
            .and_then(|slots| array_helpers::helper(op, slots))
            .ok_or_else(|| self.unsupported(at, &format!("{what} a typed array")))
    }

    /// Whether this expression is a name already bound to an array value.
    ///
    /// Only a plain identifier, and only when the binding is in hand: this is
    /// asked *before* the receiver is lowered, so it answers for the case where
    /// the representation is already decided and says nothing otherwise.
    pub(super) fn holds_an_array(&self, object: NodeId) -> bool {
        self.kind_of(object) == Some(syntax::IDENTIFIER)
            && self
                .node(object)
                .symbol
                .and_then(|symbol| self.bindings.get(&symbol.0))
                .is_some_and(|value| {
                    matches!(
                        self.values[value.0 as usize].ty,
                        HirType::Managed(ManagedType::Array(_))
                    )
                })
    }

    /// `xs.length = n`: the runtime's helper for the array's elements, which
    /// knows whether a counted element dropped off the end is released.
    pub(super) fn set_array_length(
        &mut self,
        id: NodeId,
        array: ValueId,
        value: ValueId,
        origin: Origin,
    ) -> Result<(), Diagnostic> {
        let HirType::Managed(ManagedType::Array(element)) =
            self.values[array.0 as usize].ty.clone()
        else {
            return Err(self.unsupported(id, "an array length on something else"));
        };
        // A length that may grow makes holes, and a hole in an array of
        // `T | null` would read as `null` (`Self::null_only_element`). Emptying
        // it makes none.
        let emptied = matches!(
            self.values[value.0 as usize].kind,
            OpKind::ConstFloat(zero) if zero == 0.0
        ) || matches!(self.values[value.0 as usize].kind, OpKind::ConstInt(0));
        // `id` is the assignment or the `xs.length` it writes; the array is the
        // access's object either way.
        let access = if self.kind_of(id) == Some(syntax::PROPERTY_ACCESS_EXPRESSION) {
            Some(id)
        } else {
            self.children(id).first().copied()
        };
        if !emptied
            && access
                .and_then(|access| self.children(access).first().copied())
                .and_then(|object| self.read_type(object))
                .is_some_and(|ty| self.null_only_element(ty))
        {
            return Err(self.unsupported(
                id,
                "a length written to an array of `T | null`, which may leave holes that read \
                 as `undefined` where a null slot of it reads as `null`",
            ));
        }
        // A typed array's `length` is a number's: nothing it drops is counted.
        let slots = Slots::of(&element).unwrap_or(Slots::Numbers);
        let (array, slots) = if matches!(slots, Slots::Numbers | Slots::Booleans)
            && self.grows_a_locally_allocated_array(array, value)
        {
            let with_holes = HirType::Managed(ManagedType::Array(Box::new(HirType::Erased)));
            // A second view of this array gives the representation pass the
            // requirement that its slots hold the holes this store leaves.
            (self.coerce(array, &with_holes, id)?, Slots::Values)
        } else {
            (array, slots)
        };
        let helper = array_helpers::helper(ArrayOp::SetLength, slots)
            .ok_or_else(|| self.unsupported(id, "a length written to this array"))?;
        let length = &self.values[value.0 as usize];
        if crate::hir::holes::constant_length_op(length).is_none()
            && !matches!(length.kind, OpKind::Length(_))
        {
            self.guard_array_length(id, value)?;
        }
        self.runtime_call(helper, vec![array, value], HirType::Void, origin);
        Ok(())
    }

    /// A valid constant length larger than an allocation whose length has
    /// not grown since it was allocated in this block. A module initializer
    /// can reload such an allocation from the global it has just filled.
    fn grows_a_locally_allocated_array(&self, array: ValueId, length: ValueId) -> bool {
        let op = |value: ValueId| &self.values[value.0 as usize];
        let constant = |value| crate::hir::holes::constant_length_op(op(value));
        let Some(length) = constant(length).filter(|length| *length != 0) else {
            return false;
        };
        let block = &self.blocks[self.current.0 as usize].ops;
        let seed = match op(array).kind {
            OpKind::GlobalGet(global) => {
                let Some(read_at) = block.iter().position(|&id| id == array) else {
                    return false;
                };
                let Some(seed) = block[..read_at]
                    .iter()
                    .rev()
                    .find_map(|&id| match op(id).kind {
                        OpKind::GlobalSet {
                            global: held,
                            value,
                        } if held == global => Some(value),
                        _ => None,
                    })
                else {
                    return false;
                };
                seed
            }
            _ => array,
        };
        let OpKind::ArrayNew {
            length: initial, ..
        } = op(seed).kind
        else {
            return false;
        };
        let Some(initial) = constant(initial).filter(|&initial| length > initial) else {
            return false;
        };
        let Some(initialized_at) = block.iter().position(|&id| id == seed) else {
            return false;
        };
        block[initialized_at + 1..].iter().all(|&id| {
            let kind = &op(id).kind;
            match kind {
                OpKind::ArraySet { index, .. } => {
                    constant(*index).is_some_and(|index| index < initial)
                }
                _ => !crate::hir::bounds::may_move_a_length(kind),
            }
        })
    }

    /// `xs[i]`, as a read. Writes are handled by the assignment lowering.
    pub(super) fn lower_element_access(&mut self, id: NodeId) -> Result<ValueId, Diagnostic> {
        self.check_ambient_value_root(id)?;
        self.check_native_brand_read(id)?;
        if let Some(read) = self.lower_realm_function_metadata(id) {
            return read;
        }
        if let Some(read) = self.lower_realm_function(id) {
            return read;
        }
        if self.checked_computed_static_member(id).is_some() {
            return self.lower_property_access(id);
        }
        // `xs?.[i]`, which is three children because the `?.` is a token of its
        // own between the receiver and the index -- the same shape `a?.b` has,
        // and it reaches here before the two-child forms below can fail on it.
        if let [object, dot, index] = self.children(id).as_slice()
            && self.kind_of(*dot) == Some(syntax::QUESTION_DOT_TOKEN)
        {
            return self.lower_optional_element(id, *object, *index);
        }
        // **An index link is a link, and this has to be asked before anything
        // decides what kind of index it is.** `a?.p[i]` reads the element after
        // the arms have merged, so the read happens on the absent path too --
        // on C that aborts, and on the JVM an element of `undefined` is
        // `undefined`, which a trailing `??` folds to the same answer the
        // short-circuit would have given. Agreement by coincidence of the
        // surrounding operator, on one backend.
        //
        // **It sat below `lower_string_index` and that left one shape out.** A
        // *string* index -- `a?.label[1]` -- was intercepted there and never
        // reached the question, so it was neither refused nor right: the
        // compiled program **segfaults**, signal 11, on 9 of 29 cases, on every
        // backend. Not a decline, not a wrong number, a crash, and it long
        // predates the guard -- the guard simply never covered it, because the
        // dispatch above it had already chosen a kind of index.
        //
        // So the chain question goes first. What kind of index it is only
        // matters once it is established that the index runs at all.
        if let Some(object) = self.children(id).first()
            && self.pending_chain(*object)
        {
            return self.lower_chain(id);
        }
        // A member named by a **string** is a forward lookup, and the checker has
        // already folded it -- so it is asked before the reverse mapping, whose
        // index is a value rather than a name.
        if let Some(folded) = self.folded_enum_member(id)? {
            return Ok(folded);
        }
        if let Some(name) = self.enum_reverse_member(id)? {
            return Ok(name);
        }
        if self.ambient_member_kind(id) == Some(nts_semantic_schema::AmbientMemberKind::Namespace)
            || self.ambient_key_namespace_export(id).is_some()
            || self.children(id).first().is_some_and(|&receiver| {
                self.ambient_in_member_key(id) && self.builtin_global_reference(receiver).is_some()
            })
            || self.names_a_property(id)
        {
            return self.lower_property_access(id);
        }
        if let Some(read) = self.lower_string_index(id)? {
            return Ok(read);
        }
        if let Some(access) = self.closed_access(id) {
            return self.lower_closed_read(&access, None);
        }
        if self.indexes_a_mixed_discriminant(id) {
            return self.lower_property_access(id);
        }
        let (array, index, guard) = self.element_access_parts(id)?;
        if let Some(guard) = guard {
            let key = access::index_key(self, id, index);
            access::require(self, id, &guard, &key, false)?;
        }
        self.read_from.insert(id, array);
        self.element_of(id, array, index)
    }

    /// Split out so that `xs?.[i]` can share it: the optional form lowers its
    /// receiver first, to ask whether it is absent, and then wants exactly this
    /// read in the arm where it is not.
    pub(super) fn element_of(
        &mut self,
        id: NodeId,
        array: ValueId,
        index: ValueId,
    ) -> Result<ValueId, Diagnostic> {
        self.element_of_with_check(id, array, index, true)
    }

    #[expect(clippy::too_many_lines, reason = "over 100 lines once formatted")]
    pub(super) fn element_of_with_check(
        &mut self,
        id: NodeId,
        array: ValueId,
        index: ValueId,
        checked: bool,
    ) -> Result<ValueId, Diagnostic> {
        if matches!(self.values[array.0 as usize].ty, HirType::NativePointer(_)) {
            return self.native_load(id, array, index);
        }
        if self.values[index.0 as usize].ty == HirType::Managed(ManagedType::String)
            && (matches!(
                self.values[array.0 as usize].ty,
                HirType::Managed(ManagedType::Array(_))
            ) || self.erased_but_proven_an_array(id, array))
        {
            return Err(self.unsupported(
                id,
                "an array or tuple element read with a computed string key",
            ));
        }
        // The element's representation comes from the *array*, not from the
        // access node's type. Under `noUncheckedIndexedAccess` — which is what
        // TypeScript actually knows — that type is `number | undefined`, and
        // there is no `undefined` to put in a double. What is stored in the
        // slot is a number; the `!` the author wrote is the claim that one is
        // there, and the bounds test is what checks it.
        // A view indexes exactly as an array does: same operation, different
        // storage, which is what lets the bounds check, its elimination and the
        // verifier go on working unchanged. The backends decide the addressing
        // from the receiver's type.
        // `table[key]` on a string-keyed table, which is a lookup rather than
        // an addressed slot. `V | undefined` is what the language says it
        // answers and what `nts_map_get` returns, so the erased result is the
        // honest one and `narrowed` puts it back where the checker has already
        // taken the `undefined` away.
        if matches!(
            self.values[array.0 as usize].ty,
            HirType::Managed(ManagedType::Table(_, _))
        ) {
            let source = *self
                .children(id)
                .last()
                .expect("element access has an index");
            let key = property_keys::capture(self, source, index)?;
            let read = property_keys::apply(self, id, array, key, property_keys::Action::Get)?;
            return claimed_reads::narrowed(self, id, read);
        }
        if self.open_key_nodes(id).is_some() {
            return self.lower_open_key(id, array, index, None);
        }

        // An array the checker proved and the representation did not. There is
        // no element type to read a width from, so the width comes from the
        // descriptor at run time and the answer is erased -- which is also the
        // only type that can carry the `undefined` an out-of-range read gives,
        // and the reason this form does not need the bounds trap the static one
        // takes.
        if self.erased_but_proven_an_array(id, array) {
            let origin = self.origin(id);
            let null_slot = self.null_slot(self.children(id).first().copied(), &origin);
            return Ok(self.runtime_call(
                "nts_array_element",
                vec![array, index, null_slot],
                HirType::Erased,
                origin,
            ));
        }
        // **An out-of-range read the program is handling is `undefined`, not an
        // abort.**
        //
        // The trapping read below is right for the common case and its comment
        // says why: a `double` slot has nowhere to put an `undefined`, so the
        // representation comes from the array and the bounds test is what makes
        // that honest. What it cannot be is the answer when the *program* has
        // said it expects an absence.
        //
        // `type_of(id)` is exactly that question. Under
        // `noUncheckedIndexedAccess` the checker types every element access
        // `T | undefined` and then narrows it away at each `!`, each `?? d` and
        // each preceding length test -- so a still-erased access type is the
        // checker reporting that this program does not know the index is in
        // range, which is the one case where the language's `undefined` is
        // observable rather than a technicality.
        //
        //     const hexLow = unhexTable[nextChar] ?? -1;
        //     if (!(hexLow >= 0)) { ... }
        //
        // `querystring`'s table is 256 entries and `nextChar` is a
        // `charCodeAt`. `unescapeBuffer("%0<CJK>")` **aborted the process**
        // where node answers a replacement character, and the source was
        // already correct: the `??` is not the author being defensive, it is
        // the author doing what the type demands.
        //
        // `nts_array_element` is the read that answers `undefined` out of
        // range, and it already exists for the case a guard proved an array
        // without proving what it holds. Both other backends emit it, so this
        // is a routing decision rather than an ABI change.
        //
        // **`xs[i]!` keeps the trapping read**, which is what the comment above
        // means by "the claim that one is there". Under
        // `noUncheckedIndexedAccess` the checker types *every* element access
        // `T | undefined` and narrows at the parent, so `type_of(id)` alone
        // routes `xs[i]!` here too -- and that is every counted loop in the
        // corpus paying a call and a tag test for an index the author has
        // already sworn to.
        //
        // An abort on a violated `!` is the documented bargain and it stays.
        // What changes is only the access that made no such claim.
        let asserted = self
            .node(id)
            .parent
            .is_some_and(|parent| self.kind_of(parent) == Some(syntax::NON_NULL_EXPRESSION));
        if !asserted
            && self.view_element(array).is_some()
            && matches!(
                self.values[index.0 as usize].ty,
                HirType::Int { .. } | HirType::Float { .. }
            )
            && self.view_read_admits_undefined(id)
        {
            return Ok(self.view_read_or_undefined(array, index, &self.origin(id)));
        }
        // **And only where the slot itself cannot hold the absence.**
        //
        // That is the whole of the reason the trap exists -- "there is no
        // `undefined` to put in a double" -- so where the element type is
        // already erased the slot *can* hold one, and paying a call to learn
        // that is a cost with nothing bought. `unknown[]` is the case:
        // `benchmarks/cases/erasure-stored-unknown` reads `values[i]` 200,000
        // times in its inner loop, and routing it here turned a load into a
        // call in the hottest loop of a benchmark. Caught by emitting the bench
        // program and grepping for the call, before any timing.
        //
        // So the read stays an `ArrayGet`, and an out-of-range one is answered
        // after bounds elimination: `bounds::answer_erased_reads` gives what is
        // still checked `undefined` rather than a trap, and a read proven in
        // range keeps its load.
        let slot_holds_the_absence = matches!(
            self.values[array.0 as usize].ty,
            HirType::Managed(ManagedType::Array(ref element)) if **element == HirType::Erased
        );
        // **And an `any` read of a typed array is one too**, which is what a
        // copy re-typed from `any` reads: `xs[i]` is still `any` to the
        // checker, and `any` admits `undefined` -- JavaScript's answer past
        // the end, which the copy must give as its erased original would. So
        // it reads through `nts_array_element` like the rest. A copy takes an
        // array only where every such read feeds a number
        // (`ClosedParameters::admits`), and there `ToNumber` makes the absent
        // read NaN, as `undefined` is to every one of those consumers.
        let checked_any = self
            .snapshot
            .node_types
            .get(&id)
            .and_then(|ty| self.snapshot.types.get(ty.0 as usize))
            .is_some_and(|record| matches!(record.kind, TypeKind::Any));
        if !asserted
            && !slot_holds_the_absence
            && matches!(
                self.values[array.0 as usize].ty,
                HirType::Managed(ManagedType::Array(_))
            )
            && self.type_of(id) == Some(HirType::Erased)
        {
            let origin = self.origin(id);
            let numbers = matches!(
                self.values[array.0 as usize].ty,
                HirType::Managed(ManagedType::Array(ref element)) if **element == HirType::NUMBER
            );
            let erased = self.push(
                OpKind::Erase {
                    value: array,
                    absent: Absent::Impossible,
                    slots: Absent::Impossible,
                },
                HirType::Erased,
                origin.clone(),
            );
            let null_slot = self.null_slot(self.children(id).first().copied(), &origin);
            let read = self.runtime_call(
                "nts_array_element",
                vec![erased, index, null_slot],
                HirType::Erased,
                origin.clone(),
            );
            if checked_any && numbers {
                return Ok(self.runtime_call(
                    "nts_value_to_number",
                    vec![read],
                    HirType::NUMBER,
                    origin,
                ));
            }
            return Ok(read);
        }
        let ty = match self.values[array.0 as usize].ty.clone() {
            HirType::Managed(ManagedType::Array(element)) => *element,
            HirType::Managed(ManagedType::View(kind)) => kind.value_type().clone(),
            HirType::Managed(ManagedType::Template) => HirType::Managed(ManagedType::String),
            _ => return Err(self.not_an_array(id)),
        };
        let origin = self.origin(id);
        let read = self.push(
            OpKind::ArrayGet {
                array,
                index,
                checked,
            },
            ty.clone(),
            origin.clone(),
        );
        let read = self.hole_read(id, array, read, &ty, &origin);
        if self.kept_member(id).is_some() {
            return self.take_answer(id, read);
        }
        // A typed array's element is narrower than the `number` every
        // expression around it is typed in -- TypeScript says `Uint8Array[i]`
        // is a `number`, and it is. Converting here keeps the HIR well typed
        // without asking the checker, which under `noUncheckedIndexedAccess`
        // would answer `number | undefined` and have no representation to give.
        //
        // It is not a cost so much as a statement of where the value is:
        // `hir::specialize` puts the arithmetic back into the narrow type where
        // that is what the program does, and `hir::simplify` drops a conversion
        // that turned out to be the identity.
        if matches!(ty, HirType::Int { .. } | HirType::Float { bits: 32 }) {
            return Ok(self.push(OpKind::Convert(read), HirType::NUMBER, origin));
        }
        // A heterogeneous tuple is an `NtsArray` of references, so its slots
        // agree on width and disagree on type: reading position 1 of
        // `[string[], number[]]` gives the *array's* element type, which is
        // position 0's. The access node's type is the declared one and this
        // restores it.
        //
        // Guarded on both being managed and on the access having a
        // representation at all, because the comment above says what the
        // access type is for an ordinary array under
        // `noUncheckedIndexedAccess`: `T | undefined`, which represents to
        // nothing. Where it does represent, a homogeneous array's access type
        // equals its element type and this is the identity, which
        // `hir::simplify` drops.
        // **An erased slot is read back through its tag, not cast.** The
        // paragraph above is right about a tuple whose slots are references --
        // they agree on width, so restoring the declared type is a cast. A
        // tuple-union rest parameter whose positions disagree is an array of
        // *erased* values instead, and its slots are `NtsValue`, so the same
        // `Convert` emitted `v17 = (NtsString *)v16;` against a struct:
        // ``operand of type 'NtsValue' where arithmetic or pointer type is
        // required``. One branch, two storage shapes, and only one of them is a
        // cast.
        //
        // Asked before the `Convert` and of the *position* rather than of the
        // access node, because under `noUncheckedIndexedAccess` the access type
        // is `T | undefined` and represents to nothing -- which is exactly the
        // guard the branch below carries, and why a scalar position fell
        // through it entirely.
        if ty == HirType::Erased
            && let Some(want) = self.tuple_position_representation(id)
            && want != HirType::Erased
        {
            return Ok(self.push(OpKind::unerase(read), want, origin));
        }
        if self.reads_a_tuple(id)
            && let Some(declared @ HirType::Managed(_)) = self.type_of(id)
            && declared != ty
        {
            return Ok(self.push(OpKind::Convert(read), declared, origin));
        }
        if ty == HirType::Erased && self.reads_tagged_recursive_array_slot(id) {
            return self.project_recursive_array_slot(id, read);
        }
        Ok(read)
    }

    fn indexes_a_mixed_discriminant(&self, at: NodeId) -> bool {
        self.member_reference(at).is_some_and(|member| {
            self.type_of(member.receiver) == Some(HirType::Erased)
                && self.checked_expression_key(member.key).is_some_and(|key| {
                    key.public_name()
                        .is_some_and(|name| self.mixed_discriminant_receiver(at, name).is_some())
                })
        })
    }

    pub(super) fn reads_tagged_recursive_array_slot(&self, id: NodeId) -> bool {
        if self.kind_of(id) != Some(syntax::ELEMENT_ACCESS_EXPRESSION) {
            return false;
        }
        let Some(receiver) = self
            .children(id)
            .first()
            .and_then(|&node| self.read_type(node))
        else {
            return false;
        };
        let parts = self.parts_of(receiver);
        matches!(parts.present.as_slice(), [array]
            if super::representations::array_slot_is_tagged(self.snapshot, *array))
    }

    pub(super) fn project_recursive_array_slot(
        &mut self,
        id: NodeId,
        read: ValueId,
    ) -> Result<ValueId, Diagnostic> {
        if self.keeps_its_tag(id, read) || claimed_reads::keeps_an_absence(self, id, None) {
            return Ok(read);
        }
        if let Some(HirType::Managed(ManagedType::Array(_))) = self.type_of(id) {
            // Covariance can expose a tagged recursive array through a wider
            // element type. Establish the loaded value's kind before taking
            // its payload. An explicit test of the load keeps the tag.
            let origin = self.origin(id);
            let is_array = self.call_runtime("nts_is_array", vec![read], HirType::Bool, &origin);
            let allowed = self.absences_of(id).unwrap_or_default();
            let wrong = super::assertions::disallowed(self, id, read, is_array, &allowed);
            super::assertions::decline_when(
                self,
                id,
                wrong,
                "a recursive array read as a non-array",
            );
        }
        self.narrowed(id, read)
    }

    /// Keep a numeric read in its slot representation unless its consumer
    /// observes absence or accepts it at a destination.
    fn view_read_admits_undefined(&self, id: NodeId) -> bool {
        use crate::hir::claims::Use;
        match claimed_reads::use_of(self, id) {
            Use::Asks | Use::Text => true,
            Use::Numeric | Use::Equal => false,
            Use::Other => {
                self.type_of(id) == Some(HirType::Erased)
                    || self.destination_admits_undefined(id)
                    || (self.expecting_at == Some(self.through_parentheses(id))
                        && self.expecting == Some(HirType::Erased)
                        && self.operand_parent(id).is_some_and(|parent| {
                            matches!(
                                self.kind_of(parent),
                                Some(syntax::RETURN_STATEMENT | syntax::ARROW_FUNCTION)
                            )
                        }))
            }
        }
    }

    /// A read of an array of references whose type admits `undefined`, marked
    /// so that a hole answers it (`hir::holes`): where the element type is
    /// holey the mark maps the hole to the null pointer, which is this
    /// type's `undefined`, and where it is packed the mark folds away before
    /// anything else reads the program.
    fn hole_read(
        &mut self,
        id: NodeId,
        array: ValueId,
        read: ValueId,
        ty: &HirType,
        origin: &Origin,
    ) -> ValueId {
        let arrays = matches!(
            self.values[array.0 as usize].ty,
            HirType::Managed(ManagedType::Array(_))
        );
        if !arrays || !crate::hir::tags::payload_is_a_reference(ty) || ty.counting().is_some() {
            return read;
        }
        let Some(&checked) = self.snapshot.node_types.get(&id) else {
            return read;
        };
        if self.absence_of_type(checked, ty, false) != Absent::Undefined {
            return read;
        }
        self.runtime_call(
            crate::hir::holes::HOLE_READ,
            vec![read],
            ty.clone(),
            origin.clone(),
        )
    }

    /// A copy made by iterating an array of references -- a spread, `Array.from`,
    /// a rest element, a rest parameter a call spreads into -- reads each hole
    /// as `undefined`, where the `slice` or `concat` it is made with keeps the
    /// hole. Marked after the copy (`hir::holes`): where the
    /// element type `checked` gives admits `undefined`, the copy's holes become
    /// it; where it does not, the copy stops by name if it holds one, as a read
    /// of one does. In a packed type the mark folds away.
    pub(super) fn iterated_copy(
        &mut self,
        checked: Option<nts_semantic_schema::TypeId>,
        copy: ValueId,
        helper: &str,
        origin: &Origin,
    ) {
        let HirType::Managed(ManagedType::Array(element)) = self.values[copy.0 as usize].ty.clone()
        else {
            return;
        };
        let copies = matches!(
            array_helpers::operation(helper),
            Some((ArrayOp::Slice | ArrayOp::Concat, _))
        );
        if copies && crate::hir::widened_arrays::may_hold_values(&element) {
            self.runtime_call(
                crate::hir::holes::values::FILLED,
                vec![copy],
                HirType::Void,
                origin.clone(),
            );
            return;
        }
        if !crate::hir::holes::KEEPS_HOLES.contains(&helper) {
            return;
        }
        let admits = checked
            .and_then(
                |array| match self.snapshot.types.get(array.0 as usize).map(|r| &r.kind) {
                    Some(TypeKind::Array(element)) => Some(*element),
                    _ => None,
                },
            )
            .is_some_and(|checked| {
                self.absence_of_type(checked, &element, false) == Absent::Undefined
            });
        let mark = if admits {
            crate::hir::holes::HOLES_FILLED
        } else {
            crate::hir::holes::DENSE
        };
        self.runtime_call(mark, vec![copy], HirType::Void, origin.clone());
    }

    /// The array and index of an `xs[i]`, lowered in source order.
    pub(super) fn element_access_parts(
        &mut self,
        id: NodeId,
    ) -> Result<(ValueId, ValueId, Option<access::Guard>), Diagnostic> {
        let children = self.children(id);
        let [array, index] = children.as_slice() else {
            return Err(self.unsupported(id, "an element access of unexpected shape"));
        };
        let (array_value, guard) = access::receiver(self, *array)?;
        if !matches!(
            self.values[array_value.0 as usize].ty,
            HirType::Managed(
                ManagedType::Array(_)
                    | ManagedType::Template
                    | ManagedType::View(_)
                    | ManagedType::Table(_, _)
            ) | HirType::NativePointer(_)
        ) && !self.erased_but_proven_an_array(id, array_value)
            && self.open_key_nodes(id).is_none()
        {
            if self.ambient_in_member_key(id) {
                self.lower_expression(*index)?;
            }
            return Err(self.not_an_array(id));
        }
        let index_value = if property_keys::string_record(self, array_value) {
            // Null and undefined are key values, not absent string pointers.
            self.lower_expecting(*index, &HirType::Erased)?
        } else {
            self.lower_expression(*index)?
        };
        Ok((array_value, index_value, guard))
    }

    /// A receiver with no array *representation* that the checker nevertheless
    /// says is an array.
    ///
    /// `Array.isArray(xs)` is what produces one. The guard narrows `xs` to
    /// `any[]`, which is a fact about the value and not a representation for
    /// it: the value is still the sixteen erased bytes it arrived as, so every
    /// site that switches on a lowered type sees `Erased` and refuses. Thirty
    /// of those refusals read `indexing an array of any, which is not an
    /// array`, which is the two halves disagreeing in one sentence.
    ///
    /// Both halves are required, and the lowered half is the one that carries
    /// the weight. The checker's answer alone would also be `true` for a
    /// receiver that *does* have a representation, and this is a fallback for
    /// the one that does not.
    pub(super) fn erased_but_proven_an_array(&self, id: NodeId, receiver: ValueId) -> bool {
        matches!(self.values[receiver.0 as usize].ty, HirType::Erased)
            && self.receiver_is_an_array(id)
    }

    /// `xs[i]` where `xs` is not an array, named by what it is.
    ///
    /// From the checker rather than from the lowered value: a receiver with no
    /// representation has no lowered type to report, and those are most of
    /// these. Thirty-two instances read `indexing something that is not an
    /// array`, which says nothing about which thirty-two.
    pub(super) fn not_an_array(&self, id: NodeId) -> Diagnostic {
        let described = self
            .children(id)
            .first()
            .and_then(|object| self.snapshot.node_types.get(object))
            .map_or_else(
                || "an untyped receiver".to_owned(),
                |ty| describe(self.snapshot, *ty),
            );
        self.unsupported(id, &format!("indexing {described}, which is not an array"))
    }

    /// Why a member other than `length` is not readable here, in the words that
    /// send a reader to the right place.
    ///
    /// Three sentences and they are not interchangeable: an array has only a
    /// length, a union lays its fields out differently in each member, and
    /// anything else simply has none.
    pub(super) fn not_a_length(
        &mut self,
        id: NodeId,
        value: ValueId,
        member_name: &str,
        sequence: bool,
    ) -> Diagnostic {
        // `buffer`, `byteLength` and `byteOffset` land here: a typed array
        // is an array of a known width and not a view onto storage
        // something else can also see, so it has a length and nothing else.
        // Computed before the call rather than inside it: `why_not_shared` lays
        // out the arms it is asked about, so it needs `&mut self` where
        // `unsupported` is holding `&self`.
        let erased = self.values[value.0 as usize].ty == HirType::Erased;
        let asked = if sequence || !erased {
            None
        } else {
            self.why_not_shared(id, member_name)
        };
        let message = if sequence {
            format!("`{member_name}`, where an array has only `length`")
        } else if let Some(why) = asked {
            why
        } else if erased {
            // Erased, and `why_not_shared` could not say why -- it declined
            // rather than answered, which means the receiver's node carried no
            // union type to ask about. The old sentence, kept for exactly the
            // case it was ever true of.
            format!("`{member_name}` on a union, whose members lay their fields out differently")
        } else {
            format!("`{member_name}`, a property of a value with no fields")
        };
        self.unsupported(id, &message)
    }

    /// Whether this `.length` reads an erased value the checker has proved is
    /// an array.
    ///
    /// `Array.isArray` narrows an `unknown` to `any[]`, and `any` deliberately
    /// has no representation -- `docs/records/notebooks/any-unknown.md` forbids one, because it is
    /// the checker announcing it has stopped providing safety. So the narrowing
    /// lowered and **the `.length` it was performed in order to reach did not**,
    /// which is the wrong half to lose: the test is the thing that made the fact
    /// true.
    ///
    /// A length needs no element type. It is in the header every reference
    /// carries, so reading it through the tag is sound for exactly the value the
    /// guard proved -- and this gives a representation to the *result of a
    /// runtime array test*, not to `any`.
    ///
    /// Elements stay refused. Their **width** is unknown, so reading one would
    /// be a guess about storage rather than about type -- the line `AnyView`
    /// draws for views, drawn here for the same reason. `internal/errors.ts:520`
    /// indexes the same narrowed value two lines after the `.length` this
    /// clears, so the chain stops there rather than here.
    pub(super) fn proven_array_length(&self, id: NodeId, value: ValueId) -> bool {
        self.values[value.0 as usize].ty == HirType::Erased && self.receiver_is_an_array(id)
    }

    /// Whether the receiver of this member access is an array by the checker's
    /// reckoning, whatever its representation.
    ///
    /// The receiver rather than the access, for `reads_a_tuple`'s reason one
    /// file over: the access's own type is what `noUncheckedIndexedAccess` and
    /// narrowing leave behind, and the question here is what the value *is*.
    pub(super) fn receiver_is_an_array(&self, id: NodeId) -> bool {
        let Some(receiver) = self.children(id).first().copied() else {
            return false;
        };
        let Some(ty) = self.snapshot.node_types.get(&receiver) else {
            return false;
        };
        matches!(
            self.snapshot
                .types
                .get(ty.0 as usize)
                .map(|record| &record.kind),
            Some(TypeKind::Array(_))
        )
    }

    /// The separator a `join` was given, or the comma it defaults to.
    ///
    /// `[1,2].join()` is `"1,2"` and not `"1Infinity2"`, which is what the
    /// numeric table's arity filling would supply -- so `join` is handled
    /// outside that table on all three receivers, and this is the one place
    /// that knows what the default is.
    ///
    /// **And a separator that may be `undefined` is the comma too**, decided
    /// here where its type is known: `[1,2].join(undefined)` and a
    /// `join(sep?: string)` called without one are `"1,2"`. Handed to the
    /// runtime as it was, it was a null string, which C dereferenced -- and
    /// the runtime cannot be the one to decide, because `null` joins as
    /// `"null"` and a null pointer is both. TypeScript's `separator?: string`
    /// admits `undefined` and never `null`, so a separator whose type admits
    /// `null` came past the checker and is refused rather than guessed at.
    pub(super) fn join_separator(
        &mut self,
        id: NodeId,
        arguments: &[NodeId],
    ) -> Result<ValueId, Diagnostic> {
        let origin = self.origin(id);
        let text = HirType::Managed(ManagedType::String);
        let Some(argument) = arguments.first().copied() else {
            return Ok(self.push(OpKind::ConstString(",".into()), text, origin));
        };
        let separator = self.lower_expression(argument)?;
        // The type and not the representation: every string is a pointer that
        // may be null, and asking the value would test `","` too.
        match self.absences_of(argument) {
            Some(absences) if absences.is_empty() => return Ok(separator),
            Some(absences) if !absences.contains(&crate::hir::tags::NULL) => {}
            _ => {
                return Err(self.unsupported(
                    argument,
                    "a `join` separator that may be null, which joins as \"null\" where an absent one is a comma",
                ));
            }
        }
        let Some(absent) = self.absence_of(argument, separator) else {
            return Ok(separator);
        };
        let comma = self.push(OpKind::ConstString(",".into()), text.clone(), origin);
        self.lower_branching_value_at(
            id,
            text,
            absent,
            Branch::Value(comma),
            Branch::Present(separator),
        )
    }

    /// A method on an array.
    ///
    /// A runtime call, because an array has no layout to resolve a member
    /// against, or a loop where the method takes a callback. The element's
    /// [`Slots`] decide which helper performs it, and every kind of slot has
    /// one: what differs between kinds is only what an absent element answers
    /// and what a search compares.
    pub(super) fn lower_array_method(
        &mut self,
        id: NodeId,
        receiver: ValueId,
        element: &HirType,
        member: NodeId,
        arguments: &[NodeId],
    ) -> Result<ValueId, Diagnostic> {
        // [`Self::literal_name`] rather than the node's text, because the
        // decoder carries none on a literal: `o["twice"]()` names its method
        // with a `STRING_LITERAL`, and reading `.text` there answered `None`
        // for a name the program spells in full. Three call paths -- a string's
        // methods, an array's and an object's -- each read it the same wrong
        // way, so a bracketed method call was refused as "a computed method
        // name" on every receiver there is.
        let name = self
            .called_member_name(member)
            .ok_or_else(|| self.unsupported(member, "a computed method name"))?;

        // **`toString` on an array *is* `join()`**, and the specification says
        // so in as many words: `Array.prototype.toString` calls the array's
        // `join` when it is callable, which for an ordinary array it is. The
        // separator is the comma `join` already defaults to, so this is a
        // rename rather than a second implementation -- and the numeric and
        // reference paths below each get it, which is why the rename is here
        // and not in either of them.
        //
        // `[1, 2].toString()` is `"1,2"`, `[].toString()` is `""`, and a hole
        // or a `null` contributes nothing between its commas. All three are
        // whatever `join` answers, which is the point: one implementation
        // cannot disagree with itself.
        //
        // Only with no arguments. `Array.prototype.toString` takes none, and a
        // call that passes one is something else -- most likely a method on a
        // subclass -- which keeps its own refusal rather than being silently
        // reinterpreted.
        let name = if name == "toString" && arguments.is_empty() {
            "join".to_owned()
        } else {
            name
        };

        if name == "with" {
            return self.lower_array_with(id, receiver, element, arguments);
        }

        // An element narrower than a double is a typed array's, and a helper
        // compiled for doubles would read pairs of them as one value: not a
        // wrong answer so much as unrelated memory. `hir::elements` refuses to
        // *narrow* an array that reaches a helper for the same reason, seen
        // from the other side.
        let Some(slots) = Slots::of(element) else {
            return Err(self.unsupported(id, &format!("`{name}` on a typed array")));
        };

        // `xs.forEach(v => ...)` is a loop written as a call, and so are `map`
        // and `reduce`. All three are compiled as the loop. See
        // [`Self::lower_iteration`].
        if let Some(walked) = iteration_method(&name) {
            let (callback, seed) = self.iteration_arguments(id, &name, walked, arguments)?;
            // Reading a function value can have effects before the seed is evaluated.
            let callback = if let Some(intrinsic) = self.intrinsic_callback(callback) {
                IterationCallback::Intrinsic {
                    at: callback,
                    intrinsic,
                    callable: self.lower_expression(callback)?,
                }
            } else {
                self.require_written_callback(id, &name, callback)?;
                IterationCallback::Written(callback)
            };
            let seed = match seed {
                Some(seed) => Some(self.lower_seed(id, seed)?),
                None => None,
            };
            return self.lower_iteration(id, receiver, element, callback, walked, seed);
        }

        if let Some(answer) = self.lower_array_form(id, &name, (receiver, element), arguments)? {
            return Ok(answer);
        }
        let array = HirType::Managed(ManagedType::Array(Box::new(element.clone())));
        match name.as_str() {
            "push" => {
                return self.lower_pushes(id, ArrayOp::Push, receiver, arguments, element);
            }
            "unshift" => {
                return self.lower_pushes(id, ArrayOp::Unshift, receiver, arguments, element);
            }
            "toReversed" => return self.lower_to_reversed(id, receiver, element),
            "sort" | "toSorted" => {
                let text = array_helpers::holds_text(element);
                return self.lower_sort(id, (member, &name), (receiver, &array, text), arguments);
            }
            // Outside the table below because its one argument defaults to a
            // comma rather than to a number.
            "join" => return self.lower_array_join(id, member, (receiver, element), arguments),
            // The numeric one is in the table.
            "fill" if slots != Slots::Numbers => {
                return self.lower_wide_fill(id, receiver, element, arguments);
            }
            _ => {}
        }
        self.lower_array_helper(id, (member, &name), receiver, element, arguments)
    }

    /// The argument forms no one helper takes: a search from an index, a `fill`
    /// of a range, a `splice` that inserts and a `concat` of several. `None` for
    /// a call that is not one of them.
    fn lower_array_form(
        &mut self,
        id: NodeId,
        name: &str,
        (receiver, element): (ValueId, &HirType),
        arguments: &[NodeId],
    ) -> Result<Option<ValueId>, Diagnostic> {
        let search = match (name, arguments.len()) {
            ("indexOf", 2..) => ArrayOp::IndexOf,
            ("lastIndexOf", 2..) => ArrayOp::LastIndexOf,
            ("includes", 2..) => ArrayOp::Includes,
            ("fill", 2..) => {
                return self
                    .lower_fill_range(id, receiver, element, arguments)
                    .map(Some);
            }
            ("concat", 2..) => {
                return self
                    .lower_concat_of_several(id, receiver, element, arguments)
                    .map(Some);
            }
            ("splice", 3..) => {
                return self
                    .lower_splice_with_items(id, receiver, element, arguments)
                    .map(Some);
            }
            _ => return Ok(None),
        };
        self.lower_search_from(id, search, (receiver, element), (name, arguments))
            .map(Some)
    }

    /// `xs.join(separator)`. Numbers and strings have joins of their own; every
    /// other element is converted by its own printer, as `String(xs)` converts
    /// it.
    fn lower_array_join(
        &mut self,
        id: NodeId,
        member: NodeId,
        (receiver, element): (ValueId, &HirType),
        arguments: &[NodeId],
    ) -> Result<ValueId, Diagnostic> {
        let separator = self.join_separator(id, arguments)?;
        match element {
            HirType::Float { bits: 64 } => {
                self.checked_array_join(id, "nts_array_join_num_bounded", receiver, separator)
            }
            HirType::Managed(ManagedType::String) => {
                self.checked_array_join(id, "nts_array_join_str_bounded", receiver, separator)
            }
            HirType::Managed(ManagedType::Symbol) => Err(self.unsupported(
                id,
                "a `join` of symbols, which throws where any element is one",
            )),
            _ => {
                let source = self
                    .receiver_of_member(member)
                    .ok_or_else(|| self.unsupported(id, "a `join` with no receiver"))?;
                self.printed_array_join(id, source, receiver, separator)
            }
        }
    }

    /// An array method that is one runtime call: the arguments, the helper the
    /// element's slots choose, and what it answers.
    ///
    /// `pop`, `shift` and `at` answer `T | undefined`. For a reference that is
    /// its null pointer, so the element's type needs no tag; every other slot
    /// has no pattern to spare and answers an erased value -- except where a
    /// caller has narrowed a number's `undefined` away, or converts it through
    /// a `!` (`claimed_reads::read_as_number`): the form that answers NaN is
    /// then the whole answer and costs nothing.
    fn lower_array_helper(
        &mut self,
        id: NodeId,
        (member, name): (NodeId, &str),
        receiver: ValueId,
        element: &HirType,
        arguments: &[NodeId],
    ) -> Result<ValueId, Diagnostic> {
        let slots = Slots::of(element)
            .ok_or_else(|| self.unsupported(id, &format!("`{name}` on a typed array")))?;
        let array = HirType::Managed(ManagedType::Array(Box::new(element.clone())));
        // `xs.concat()` concatenates nothing: a copy, which is `slice`'s.
        let name = if name == "concat" && arguments.is_empty() {
            "slice"
        } else {
            name
        };
        let (op, arity) = match name {
            "pop" => (ArrayOp::Pop, 0),
            "shift" => (ArrayOp::Shift, 0),
            "at" => (ArrayOp::At, 1),
            "indexOf" => (ArrayOp::IndexOf, 1),
            "lastIndexOf" => (ArrayOp::LastIndexOf, 1),
            "includes" => (ArrayOp::Includes, 1),
            "concat" => (ArrayOp::Concat, 1),
            "fill" => (ArrayOp::Fill, 1),
            "reverse" => (ArrayOp::Reverse, 0),
            "slice" => (ArrayOp::Slice, 2),
            "splice" => (ArrayOp::Splice, 2),
            _ => return Err(self.unsupported(member, &format!("this array method, `{name}`"))),
        };

        let mut args = vec![receiver];
        self.lower_method_arguments(id, (MethodsOf::Array, name), arguments, &mut args)?;
        if op == ArrayOp::Concat {
            self.concatenated_arrays(&array, &mut args[1..], arguments)?;
        }
        let mut helper = array_helpers::helper(op, slots)
            .ok_or_else(|| self.unsupported(member, &format!("this array method, `{name}`")))?;
        if matches!(
            op,
            ArrayOp::IndexOf | ArrayOp::LastIndexOf | ArrayOp::Includes
        ) && let (Some(needle), Some(argument)) = (args.get_mut(1), arguments.first())
        {
            helper = self.search_needle(*argument, op, (slots, element), helper, needle)?;
        }

        let mut null_only = false;
        let ty = match op {
            ArrayOp::Pop | ArrayOp::Shift | ArrayOp::At => match slots {
                Slots::Numbers => {
                    let absent = self.type_of(id) == Some(HirType::Erased)
                        && !claimed_reads::read_as_number(self, id);
                    if absent {
                        HirType::Erased
                    } else {
                        helper = match op {
                            ArrayOp::Pop => "nts_array_pop",
                            ArrayOp::Shift => "nts_array_shift",
                            _ => "nts_array_at",
                        };
                        HirType::NUMBER
                    }
                }
                Slots::Booleans | Slots::Values => HirType::Erased,
                Slots::References | Slots::Foreign => {
                    // **`at` on a `(T | null)[]` answers erased.** Its result
                    // can be the stored `null` or `undefined` past the end, and
                    // one null pointer is not both. Only this element kind --
                    // one with no absence, or `undefined` alone, has one answer
                    // per null pointer and keeps the pointer.
                    null_only = op == ArrayOp::At
                        && slots == Slots::References
                        && self
                            .receiver_of_member(member)
                            .and_then(|node| self.read_type(node))
                            .is_some_and(|ty| self.null_only_element(ty));
                    if null_only {
                        helper = "nts_array_at_element";
                        HirType::Erased
                    } else {
                        element.clone()
                    }
                }
            },
            ArrayOp::IndexOf | ArrayOp::LastIndexOf => HirType::NUMBER,
            ArrayOp::Includes => HirType::Bool,
            _ => array,
        };
        let origin = self.origin(id);
        self.fill_array_arguments((id, name), arity, &mut args, &origin)?;
        if args.len() != arity + 1 {
            return Err(self.unsupported(id, "an array method with this many arguments"));
        }
        if null_only {
            let tag = self.null_slot(self.receiver_of_member(member), &origin);
            args.push(tag);
        }
        let answered = ty.clone();
        let result = self.runtime_call(helper, args, ty, origin);
        // An absence the checker does not admit (`strictNullChecks` off, or a
        // narrowed read) is claimed, as a table's `get` is.
        if answered == HirType::Erased && matches!(slots, Slots::Booleans | Slots::Values) {
            return claimed_reads::narrowed(self, id, result);
        }
        Ok(result)
    }

    /// What `indexOf`, `lastIndexOf` or `includes` looks for, at the
    /// representation the helper compares, and the helper that compares it.
    ///
    /// `===` on a string is *value* equality: `["a"].indexOf("a")` is 0 across
    /// two separately built strings, so an array of them has searches of its
    /// own. The needle's type is asked as well as the element's:
    /// `oneOf.includes(value)` with an `unknown` value and a `string[]` is an
    /// ordinary question, and an `unknown` that is not a string is simply
    /// absent, not an error -- so the helper reads the tag.
    fn search_needle(
        &mut self,
        argument: NodeId,
        op: ArrayOp,
        (slots, element): (Slots, &HirType),
        helper: &'static str,
        needle: &mut ValueId,
    ) -> Result<&'static str, Diagnostic> {
        let ty = self.values[needle.0 as usize].ty.clone();
        let erased = ty == HirType::Erased;
        Ok(match slots {
            Slots::Numbers => helper,
            Slots::Values => {
                *needle = self.coerce(*needle, &HirType::Erased, argument)?;
                helper
            }
            Slots::Booleans if ty == HirType::Bool => helper,
            Slots::References if array_helpers::holds_text(element) => match (op, erased) {
                (ArrayOp::IndexOf, false) => "nts_array_index_of_str",
                (ArrayOp::IndexOf, true) => "nts_array_index_of_str_value",
                (ArrayOp::Includes, false) => "nts_array_includes_str",
                (ArrayOp::Includes, true) => "nts_array_includes_str_value",
                (_, false) => "nts_array_last_index_of_str",
                (_, true) => {
                    return Err(self.unsupported(
                        argument,
                        "a `lastIndexOf` on an array of strings for a value that may not be one",
                    ));
                }
            },
            Slots::References | Slots::Foreign if !erased => helper,
            _ => {
                return Err(self.unsupported(
                    argument,
                    "a search of an array for a value of another representation",
                ));
            }
        })
    }

    /// `push` with more than one argument, which appends each in turn.
    ///
    /// `headers.push(name, value)` is how a flat key-value list is built and it
    /// appears twice in the node profile. The runtime helper takes one element,
    /// which is the right shape -- appending two is appending one twice -- so
    /// this is a loop here rather than a variadic there. The value of the
    /// expression is the length after the last, which is what the last call
    /// returns.
    /// `element` is what the array holds, and each argument is built at it.
    ///
    /// **The JVM is what said so.** `xs.push({ a: 1 })` into an `Opts[]` built
    /// the literal at its own one-field type and handed it to
    /// `nts_array_push_ref`, which takes a pointer and asks nothing. C and LLVM
    /// stored it and read field 1 off an object that has no field 1; the JVM
    /// relates classes by name and threw
    /// `ClassCastException: nts.gen.Type67 cannot be cast to nts.gen.Opts`.
    /// Two backends agreeing is not evidence when what they agree about is
    /// something neither of them looks at.
    fn lower_pushes(
        &mut self,
        id: NodeId,
        op: ArrayOp,
        receiver: ValueId,
        arguments: &[NodeId],
        element: &HirType,
    ) -> Result<ValueId, Diagnostic> {
        let origin = self.origin(id);
        let helper = self.array_helper(id, op, element, "an append to")?;
        let unshift = op == ArrayOp::Unshift;
        // **Every argument first, then the inserts.** JavaScript evaluates a
        // call's arguments before the call: `a.push(a.length, a.length)` reads
        // the length twice before either append, and `[9].unshift(1, 2)` puts
        // `1, 2` at the front in that order. Interleaved, the second read saw
        // the first append, and one-at-a-time unshifts reversed the run -- 86
        // of 116 cases wrong on every backend
        // (tests/programs/a-push-and-an-unshift-of-several-arguments).
        let mut pending = Vec::with_capacity(arguments.len());
        for argument in arguments {
            if self.kind_of(*argument) == Some(syntax::SPREAD_ELEMENT) {
                if unshift {
                    return Err(self.unsupported(
                        *argument,
                        "a spread into `unshift`, which keeps the spread's order at the front",
                    ));
                }
                pending.push(Pending::Spread(self.spread_source(*argument)?));
                continue;
            }
            // Coerced, not only lowered expecting: a value with a type of its
            // own -- a class instance pushed onto an interface-typed array --
            // was handed to the helper at the element's representation with
            // no question asked, which is the same pointer cast `coerce`
            // refuses at a parameter. See `lower_array_literal`, which had the
            // same hole and the same segfault.
            let value = self.lower_expecting(*argument, element)?;
            pending.push(Pending::Value(self.coerce(value, element, *argument)?));
        }
        // An unshift inserts its run last to first, so the run keeps its order
        // at the front. Each call answers the length after it, and the last
        // call made is the length the expression has.
        if unshift {
            pending.reverse();
        }
        let mut length = None;
        for item in pending {
            length = Some(match item {
                Pending::Value(value) => self.push(
                    OpKind::Call {
                        callee: Callee::External(helper.to_owned()),
                        args: vec![receiver, value],
                        frame: None,
                    },
                    HirType::NUMBER,
                    origin.clone(),
                ),
                Pending::Spread(spread) => {
                    self.append_each(id, helper, receiver, spread, element)?
                }
            });
        }
        length.map_or_else(
            || {
                // `xs.push()` appends nothing and is the current length.
                Ok(self.push(OpKind::Length(receiver), HirType::NUMBER, origin))
            },
            Ok,
        )
    }

    /// The array a `...ys` argument spreads, and its length **read when the
    /// argument is evaluated** -- before any append, so `xs.push(...xs)`
    /// appends the elements `xs` had, and a loop re-reading the length would
    /// chase its own appends forever.
    fn spread_source(&mut self, spread: NodeId) -> Result<Spread, Diagnostic> {
        let node = *self
            .children(spread)
            .first()
            .ok_or_else(|| self.unsupported(spread, "a spread of nothing"))?;
        let source = self.lower_expression(node)?;
        let source = super::assertions::present_payload(self, node, source)?;
        let HirType::Managed(ManagedType::Array(slot)) = self.values[source.0 as usize].ty.clone()
        else {
            return Err(self.unsupported(node, "a spread of something that is not an array"));
        };
        let origin = self.origin(spread);
        let count = self.push(OpKind::Length(source), HirType::NUMBER, origin);
        Ok(Spread {
            node,
            source,
            slot: *slot,
            count,
        })
    }

    /// `xs.push(...ys)`'s appends: every element of `ys` the argument saw, in
    /// order, through the helper one argument takes, each coerced to what `xs`
    /// holds. An earlier append only grows `xs` at its end, so the elements
    /// below `count` are still the ones the spread read.
    fn append_each(
        &mut self,
        id: NodeId,
        helper: &str,
        receiver: ValueId,
        spread: Spread,
        element: &HirType,
    ) -> Result<ValueId, Diagnostic> {
        let Spread {
            node: source_node,
            source,
            slot,
            count,
        } = spread;
        let origin = self.origin(id);
        let zero = self.push(OpKind::ConstFloat(0.0), HirType::NUMBER, origin.clone());
        let (header, body, done) = (self.new_block(), self.new_block(), self.new_block());
        let at = self.push_block_param(header, HirType::NUMBER, origin.clone());
        self.terminate(Terminator::Jump {
            target: header,
            args: vec![zero],
        });
        self.switch_to(header);
        let more = self.push(
            OpKind::Binary {
                op: BinOp::Lt,
                lhs: at,
                rhs: count,
            },
            HirType::Bool,
            origin.clone(),
        );
        self.terminate(Terminator::Branch {
            cond: more,
            then_target: body,
            then_args: Vec::new(),
            else_target: done,
            else_args: Vec::new(),
        });
        self.switch_to(body);
        // In range by the loop's bound, which was the length when the
        // argument was evaluated and only grows if `xs` is `ys`.
        let read = self.push(
            OpKind::ArrayGet {
                array: source,
                index: at,
                checked: false,
            },
            slot,
            origin.clone(),
        );
        let have = self.values[read.0 as usize].ty.clone();
        let absent = self.absence_held_by(source_node, &have);
        let value = self.element_for(read, Some(absent), Some(element), &origin);
        let value = self.coerce(value, element, source_node)?;
        self.push(
            OpKind::Call {
                callee: Callee::External(helper.to_owned()),
                args: vec![receiver, value],
                frame: None,
            },
            HirType::NUMBER,
            origin.clone(),
        );
        let one = self.push(OpKind::ConstFloat(1.0), HirType::NUMBER, origin.clone());
        let next = self.push(
            OpKind::Binary {
                op: BinOp::Add,
                lhs: at,
                rhs: one,
            },
            HirType::NUMBER,
            origin.clone(),
        );
        self.terminate(Terminator::Jump {
            target: header,
            args: vec![next],
        });
        self.switch_to(done);
        Ok(self.push(OpKind::Length(receiver), HirType::NUMBER, origin))
    }

    /// Array.prototype.with: normalize and check the relative index before
    /// allocating a fresh array. The copy does not read the replaced slot.
    /// <https://tc39.es/ecma262/#sec-array.prototype.with>
    fn lower_array_with(
        &mut self,
        id: NodeId,
        receiver: ValueId,
        element: &HirType,
        arguments: &[NodeId],
    ) -> Result<ValueId, Diagnostic> {
        if Slots::of(element).is_none() {
            return Err(self.unsupported(id, "`with` on a typed array"));
        }
        // Evaluate every argument before conversion can throw, including
        // ignored extra arguments. LengthOfArrayLike follows argument evaluation
        // but precedes ToNumber(index), which can itself have effects.
        let values = self.builtin_raw_arguments(
            NumericBuiltin::Method(MethodsOf::Array, "with"),
            arguments,
            None,
        )?;
        let origin = self.origin(id);
        let length = self.push(OpKind::Length(receiver), HirType::NUMBER, origin.clone());
        let index = match values.first().copied() {
            Some(value) => self.builtin_number_argument(
                (id, arguments[0]),
                NumericBuiltin::Method(MethodsOf::Array, "with"),
                1,
                value,
            )?,
            None => self.push(
                OpKind::ConstFloat(f64::NAN),
                HirType::NUMBER,
                origin.clone(),
            ),
        };
        let index = self.coerce(index, &HirType::NUMBER, id)?;
        let index = self.array_with_index(id, index, length)?;
        let replacement = match values.get(1).copied() {
            Some(value) => value,
            None => self.push(OpKind::ConstUndefined, HirType::Erased, origin.clone()),
        };
        let replacement = self.coerce(replacement, element, id)?;
        let ty = HirType::Managed(ManagedType::Array(Box::new(element.clone())));
        let copy = self.push(
            OpKind::ArrayNew {
                length,
                fill: ArrayFill::Filled,
                region: None,
            },
            ty,
            origin.clone(),
        );
        self.copy_array_with_value(id, (receiver, copy), element, (index, replacement), &origin)?;
        Ok(copy)
    }

    fn array_with_index(
        &mut self,
        id: NodeId,
        index: ValueId,
        length: ValueId,
    ) -> Result<ValueId, Diagnostic> {
        let origin = self.origin(id);
        let zero = self.push(OpKind::ConstFloat(0.0), HirType::NUMBER, origin.clone());
        let truncated = self.push(
            OpKind::Unary {
                op: UnOp::Trunc,
                operand: index,
            },
            HirType::NUMBER,
            origin.clone(),
        );
        let nan = self.push(
            OpKind::Binary {
                op: BinOp::Ne,
                lhs: truncated,
                rhs: truncated,
            },
            HirType::Bool,
            origin.clone(),
        );
        let whole = self.lower_branching_value_at(
            id,
            HirType::NUMBER,
            nan,
            Branch::Value(zero),
            Branch::Value(truncated),
        )?;
        let negative = self.push(
            OpKind::Binary {
                op: BinOp::Lt,
                lhs: whole,
                rhs: zero,
            },
            HirType::Bool,
            origin.clone(),
        );
        let from_end = self.push(
            OpKind::Binary {
                op: BinOp::Add,
                lhs: length,
                rhs: whole,
            },
            HirType::NUMBER,
            origin.clone(),
        );
        let actual = self.lower_branching_value_at(
            id,
            HirType::NUMBER,
            negative,
            Branch::Value(from_end),
            Branch::Value(whole),
        )?;
        for (op, limit) in [(BinOp::Lt, zero), (BinOp::Ge, length)] {
            let outside = self.push(
                OpKind::Binary {
                    op,
                    lhs: actual,
                    rhs: limit,
                },
                HirType::Bool,
                origin.clone(),
            );
            self.refuse_when(id, outside, "RangeError", "Invalid index")?;
        }
        Ok(actual)
    }

    fn copy_array_with_value(
        &mut self,
        id: NodeId,
        (source, target): (ValueId, ValueId),
        element: &HirType,
        (index, replacement): (ValueId, ValueId),
        origin: &Origin,
    ) -> Result<(), Diagnostic> {
        let zero = self.push(OpKind::ConstFloat(0.0), HirType::NUMBER, origin.clone());
        let one = self.push(OpKind::ConstFloat(1.0), HirType::NUMBER, origin.clone());
        let length = self.push(OpKind::Length(target), HirType::NUMBER, origin.clone());
        let cursor = self.synthetic_symbol();
        self.bindings.insert(cursor, zero);
        let copying = self.begin_loop(id, &[cursor], false, origin)?;
        let at = self.bindings[&cursor];
        let more = self.push(
            OpKind::Binary {
                op: BinOp::Lt,
                lhs: at,
                rhs: length,
            },
            HirType::Bool,
            origin.clone(),
        );
        self.test_loop(more, &copying);
        self.switch_to(copying.body);
        let replaced = self.push(
            OpKind::Binary {
                op: BinOp::Eq,
                lhs: at,
                rhs: index,
            },
            HirType::Bool,
            origin.clone(),
        );
        let reading = self.new_block();
        let writing = self.new_block();
        let value = self.push_block_param(writing, element.clone(), origin.clone());
        self.terminate(Terminator::Branch {
            cond: replaced,
            then_target: writing,
            then_args: vec![replacement],
            else_target: reading,
            else_args: Vec::new(),
        });
        self.switch_to(reading);
        // Conversion cannot change source length (objects refuse); revisit this bound with ToPrimitive.
        let original = self.push(
            OpKind::ArrayGet {
                array: source,
                index: at,
                checked: false,
            },
            element.clone(),
            origin.clone(),
        );
        self.terminate(Terminator::Jump {
            target: writing,
            args: vec![original],
        });
        self.switch_to(writing);
        self.push(
            OpKind::ArraySet {
                array: target,
                index: at,
                value,
                checked: false,
            },
            HirType::Void,
            origin.clone(),
        );
        let next = self.push(
            OpKind::Binary {
                op: BinOp::Add,
                lhs: at,
                rhs: one,
            },
            HirType::NUMBER,
            origin.clone(),
        );
        self.bindings.insert(cursor, next);
        self.end_loop(&copying, Step::None)
    }

    /// `toReversed()` — `reverse()` on a copy, which is what the specification
    /// says it is: *a new array with the elements in reverse order*.
    ///
    /// Composed from the two helpers that already exist rather than given a
    /// third of its own. A `nts_array_to_reversed` would be a second place that
    /// decides what copying and reversing mean, and the two could then disagree
    /// about a sparse array, a view, or a reference element — the shape this
    /// file has been bitten by repeatedly. It also costs no runtime surface, so
    /// C, LLVM and the JVM answer for it the day it lands instead of two of them
    /// answering and the third red-gating.
    ///
    /// `slice` takes a start and an end and its arity filling supplies the
    /// infinity for "to the end", so the copy is the whole array.
    fn lower_to_reversed(
        &mut self,
        id: NodeId,
        receiver: ValueId,
        element: &HirType,
    ) -> Result<ValueId, Diagnostic> {
        let slice = self.array_helper(id, ArrayOp::Slice, element, "`toReversed` on")?;
        let reverse = self.array_helper(id, ArrayOp::Reverse, element, "`toReversed` on")?;
        let ty = HirType::Managed(ManagedType::Array(Box::new(element.clone())));
        let origin = self.origin(id);
        let zero = self.push(OpKind::ConstFloat(0.0), HirType::NUMBER, origin.clone());
        let end = self.push(
            OpKind::ConstFloat(f64::INFINITY),
            HirType::NUMBER,
            origin.clone(),
        );
        let copy = self.call_runtime(slice, vec![receiver, zero, end], ty.clone(), &origin);
        // It reads every index, so a hole of the receiver is `undefined` in
        // the copy, where `reverse` keeps one.
        if crate::hir::widened_arrays::may_hold_values(element) {
            self.runtime_call(
                crate::hir::holes::values::FILLED,
                vec![copy],
                HirType::Void,
                origin.clone(),
            );
        }
        Ok(self.call_runtime(reverse, vec![copy], ty, &origin))
    }

    /// `xs.concat(a, b, ...)`: the first two in one new array, which no one
    /// else holds yet, and each of the rest appended to it.
    fn lower_concat_of_several(
        &mut self,
        id: NodeId,
        receiver: ValueId,
        element: &HirType,
        arguments: &[NodeId],
    ) -> Result<ValueId, Diagnostic> {
        let concat = self.array_helper(id, ArrayOp::Concat, element, "`concat` on")?;
        let extend = self.array_helper(id, ArrayOp::Extend, element, "`concat` on")?;
        let array = HirType::Managed(ManagedType::Array(Box::new(element.clone())));
        let mut values = Vec::with_capacity(arguments.len());
        for argument in arguments {
            // A literal is built with the receiver's elements, which an empty
            // one's own type does not name.
            values.push(
                if self.kind_of(*argument) == Some(syntax::ARRAY_LITERAL_EXPRESSION) {
                    self.lower_expecting(*argument, &array)?
                } else {
                    self.builtin_raw_argument(*argument, false)?
                },
            );
        }
        self.concatenated_arrays(&array, &mut values, arguments)?;
        let origin = self.origin(id);
        let joined = self.runtime_call(concat, vec![receiver, values[0]], array, origin.clone());
        for (next, argument) in values.iter().zip(arguments).skip(1) {
            if self.values[next.0 as usize].ty == HirType::Managed(ManagedType::Template) {
                return Err(self.unsupported(
                    *argument,
                    "a template's strings after the first argument of `concat`",
                ));
            }
            self.runtime_call(extend, vec![joined, *next], HirType::Void, origin.clone());
        }
        Ok(joined)
    }

    /// `xs.splice(start, count, ...items)`: the items go in at `start`, in
    /// slots opened for them, and the run after them is what is removed. In
    /// that order `start` is read against the length the call found, which a
    /// negative one counts from.
    fn lower_splice_with_items(
        &mut self,
        id: NodeId,
        receiver: ValueId,
        element: &HirType,
        arguments: &[NodeId],
    ) -> Result<ValueId, Diagnostic> {
        let open = self.array_helper(id, ArrayOp::Open, element, "`splice` on")?;
        let splice = self.array_helper(id, ArrayOp::Splice, element, "`splice` on")?;
        let (range, items) = arguments.split_at(2);
        // Every argument is evaluated before either number is converted, and
        // the conversions before the array changes.
        let method = NumericBuiltin::Method(MethodsOf::Array, "splice");
        let raw = self.builtin_raw_arguments(method, range, None)?;
        let mut inserted = Vec::with_capacity(items.len());
        for item in items {
            if self.kind_of(*item) == Some(syntax::SPREAD_ELEMENT) {
                return Err(self.unsupported(*item, "a spread of the elements `splice` inserts"));
            }
            let value = self.lower_expecting(*item, element)?;
            inserted.push(self.coerce(value, element, *item)?);
        }
        let mut numbers = Vec::with_capacity(2);
        for (index, (node, value)) in range.iter().zip(raw).enumerate() {
            let value = self.builtin_number_argument((id, *node), method, index + 1, value)?;
            numbers.push(self.coerce(value, &HirType::NUMBER, *node)?);
        }
        let origin = self.origin(id);
        let count = u32::try_from(inserted.len())
            .map_err(|_| self.unsupported(id, "too many elements for `splice` to insert"))?;
        let room = self.push(
            OpKind::ConstFloat(f64::from(count)),
            HirType::NUMBER,
            origin.clone(),
        );
        let mut at = self.runtime_call(
            open,
            vec![receiver, numbers[0], room],
            HirType::NUMBER,
            origin.clone(),
        );
        let one = self.push(OpKind::ConstFloat(1.0), HirType::NUMBER, origin.clone());
        for value in inserted {
            self.push(
                OpKind::ArraySet {
                    array: receiver,
                    index: at,
                    value,
                    checked: true,
                },
                HirType::Void,
                origin.clone(),
            );
            at = self.push(
                OpKind::Binary {
                    op: BinOp::Add,
                    lhs: at,
                    rhs: one,
                },
                HirType::NUMBER,
                origin.clone(),
            );
        }
        let ty = HirType::Managed(ManagedType::Array(Box::new(element.clone())));
        Ok(self.runtime_call(splice, vec![receiver, at, numbers[1]], ty, origin))
    }

    /// A `reduce` seed: the accumulator's first value.
    ///
    /// The accumulator is a place of the call's type. Its loop parameter
    /// takes the type of what enters it, and every value the callback
    /// delivers converts to that ([`Self::deliver`]).
    pub(super) fn lower_seed(&mut self, id: NodeId, seed: NodeId) -> Result<ValueId, Diagnostic> {
        let value = self.lower_expression(seed)?;
        match self.type_of(id) {
            Some(accumulator) => self.coerce(value, &accumulator, seed),
            None => Ok(value),
        }
    }

    /// `concat` spreads an argument that is an array -- a tagged template's
    /// strings array included, which is one -- and appends any other as one
    /// element. Its helpers take arrays only, so an element is first
    /// made a one-element array of the result's type, whose store converts it
    /// to the element as an array literal's does ([`Self::array_from_values`]).
    /// An erased argument may be either, and which one is a runtime question
    /// this lowering does not ask, so it is refused by name. An array whose
    /// slots are of another kind than the result's is first copied into them.
    fn concatenated_arrays(
        &mut self,
        array: &HirType,
        values: &mut [ValueId],
        arguments: &[NodeId],
    ) -> Result<(), Diagnostic> {
        for (value, argument) in values.iter_mut().zip(arguments) {
            match self.values[value.0 as usize].ty.clone() {
                HirType::Managed(ManagedType::Array(slot)) => {
                    *value = self.array_at_slots(*argument, (*value, &slot), array)?;
                }
                HirType::Managed(ManagedType::Template) => {}
                HirType::Erased => {
                    return Err(self.unsupported(
                        *argument,
                        "a `concat` argument that may or may not be an array",
                    ));
                }
                _ => {
                    *value = self.array_from_values(*argument, vec![(*argument, *value)], array)?;
                }
            }
        }
        Ok(())
    }

    /// `source`, an array of `slot`s, as an array of type `array`: itself where
    /// both keep one kind of slot, and otherwise a new array holding each
    /// element converted.
    pub(super) fn array_at_slots(
        &mut self,
        at: NodeId,
        (source, slot): (ValueId, &HirType),
        array: &HirType,
    ) -> Result<ValueId, Diagnostic> {
        let HirType::Managed(ManagedType::Array(element)) = array else {
            return Err(self.unrepresentable(at, "an array"));
        };
        if Slots::of(slot).is_some() && Slots::of(slot) == Slots::of(element) {
            return Ok(source);
        }
        let push = self.array_helper(at, ArrayOp::Push, element, "elements collected into")?;
        let origin = self.origin(at);
        let count = self.push(OpKind::Length(source), HirType::NUMBER, origin.clone());
        let copy = self.array_with_room(count, array, &origin);
        self.append_each(
            at,
            push,
            copy,
            Spread {
                node: at,
                source,
                slot: slot.clone(),
                count,
            },
            element,
        )?;
        Ok(copy)
    }

    /// Whether this node's type is an array whose element the checker could not
    /// name -- `any[]`, or the evolving `[]`.
    ///
    /// The width of such an array's elements is the runtime descriptor's fact, so
    /// a narrowing to it carries no information and must leave the value erased.
    /// See [`Self::narrowed`], which is the only caller and holds the reasoning.
    pub(super) fn element_says_nothing(&self, id: NodeId) -> bool {
        let Some(ty) = self.snapshot.node_types.get(&id) else {
            return false;
        };
        let Some(TypeKind::Array(element)) =
            self.snapshot.types.get(ty.0 as usize).map(|r| &r.kind)
        else {
            return false;
        };
        matches!(
            self.snapshot.types.get(element.0 as usize).map(|r| &r.kind),
            Some(TypeKind::Any | TypeKind::Evolving)
        )
    }
}
