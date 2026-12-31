//! Indexed reads whose context can carry an absent element.

use super::{
    BinOp, BlockId, Branch, Diagnostic, FuncBuilder, HirType, JumpTarget, ManagedType, NodeId,
    OpKind, Terminator, UnOp, ValueId, access, erasable, syntax,
};

use super::keyed_fields::ClosedAccess;
use crate::hir::tags;

pub(super) mod locals;

/// A subscript whose use can ask whether it found anything.
pub(super) enum Tested {
    /// `s[i]` on a string: the receiver and the index.
    Unit(NodeId, NodeId),
    Element,
    /// `o[k]`, whose `index` is the key's position among the names.
    Key(ClosedAccess),
}

#[derive(Clone, Copy)]
pub(super) struct IndexedRead {
    at: NodeId,
    array: ValueId,
    index: ValueId,
    pub(super) present: ValueId,
}

#[derive(Clone)]
pub(super) enum IndexUse {
    Truth,
    Compare(PresenceComparison),
    TypeOf,
    And(NodeId, HirType),
}

#[derive(Clone, Copy)]
pub(super) struct PresenceComparison {
    pub(super) written: u32,
    pub(super) equal: bool,
    pub(super) strict: bool,
}

impl PresenceComparison {
    fn on_undefined(self) -> bool {
        self.equal == (!self.strict || self.written == tags::UNDEFINED)
    }
}

impl FuncBuilder<'_> {
    pub(super) fn indexed_presence_comparison(
        &self,
        operator: u16,
        lhs: NodeId,
        rhs: NodeId,
    ) -> Option<(NodeId, PresenceComparison)> {
        let equal = match operator {
            syntax::EQUALS_EQUALS_TOKEN | syntax::EQUALS_EQUALS_EQUALS_TOKEN => true,
            syntax::EXCLAMATION_EQUALS_TOKEN | syntax::EXCLAMATION_EQUALS_EQUALS_TOKEN => false,
            _ => return None,
        };
        let tag = |at| {
            let at = self.through_parentheses(at);
            if self.kind_of(at) == Some(syntax::NULL_KEYWORD) {
                Some(tags::NULL)
            } else {
                self.is_the_undefined_literal(at).then_some(tags::UNDEFINED)
            }
        };
        let (value, written) = if let Some(written) = tag(rhs) {
            (lhs, written)
        } else {
            (rhs, tag(lhs)?)
        };
        let strict = matches!(
            operator,
            syntax::EQUALS_EQUALS_EQUALS_TOKEN | syntax::EXCLAMATION_EQUALS_EQUALS_TOKEN
        );
        Some((
            value,
            PresenceComparison {
                written,
                equal,
                strict,
            },
        ))
    }

    /// The subscripts that would stop when they cannot produce a payload: an
    /// index into an array or a string, and a key of an object whose type lists
    /// its names. Property keys, erased slots and checked optional reads have
    /// their own carriers.
    pub(super) fn tested_index(&self, at: NodeId) -> Option<Tested> {
        if self.kind_of(at) != Some(syntax::ELEMENT_ACCESS_EXPRESSION) {
            return None;
        }
        let [receiver, index] = self.children(at).as_slice().try_into().ok()?;
        if let Some(access) = self.closed_access(at) {
            return (!self.pending_chain(receiver) && !self.closed_read_holds_undefined(&access))
                .then_some(Tested::Key(access));
        }
        if self.pending_chain(receiver)
            || self.names_a_property(at)
            || self.type_of(at) == Some(HirType::Erased)
            || !matches!(
                self.type_of(index),
                Some(HirType::Int { .. } | HirType::Float { .. })
            )
        {
            return None;
        }
        let string = match self.type_of(receiver)? {
            HirType::Managed(ManagedType::String) => true,
            HirType::Managed(ManagedType::Array(element) | ManagedType::View(element))
                if *element != HirType::Erased =>
            {
                false
            }
            _ => return None,
        };
        Some(if string {
            Tested::Unit(receiver, index)
        } else {
            Tested::Element
        })
    }

    pub(super) fn begin_tested_index(
        &mut self,
        operand: NodeId,
    ) -> Option<Result<IndexedRead, Diagnostic>> {
        let at = self.through_parentheses(operand);
        let tested = self.tested_index(at)?;
        Some((|| {
            self.check_ambient_value_root(at)?;
            self.check_native_brand_read(at)?;
            let (array, index, guard) = match tested {
                Tested::Key(access) => {
                    let (object, position) = self.locate_closed(&access)?;
                    let present = self.names_a_closed_key(at, position);
                    return Ok(IndexedRead {
                        at,
                        array: object,
                        index: position,
                        present,
                    });
                }
                Tested::Unit(receiver, key) => {
                    let (array, guard) = access::receiver(self, receiver)?;
                    (array, self.lower_expression(key)?, guard)
                }
                Tested::Element => self.element_access_parts(at)?,
            };
            if let Some(guard) = guard {
                let key = access::index_key(self, at, index);
                access::require(self, at, &guard, &key, false)?;
            }
            self.read_from.insert(at, array);
            let present = self.push(
                OpKind::IndexPresent { array, index },
                HirType::Bool,
                self.origin(at),
            );
            Ok(IndexedRead {
                at,
                array,
                index,
                present,
            })
        })())
    }

    pub(super) fn load_tested_index(&mut self, read: IndexedRead) -> Result<ValueId, Diagnostic> {
        let IndexedRead {
            at, array, index, ..
        } = read;
        let array_type = &self.values[array.0 as usize].ty;
        if *array_type == HirType::Managed(ManagedType::String) {
            let origin = self.origin(at);
            let unit = self.push(
                OpKind::StringUnitAt {
                    string: array,
                    index,
                    checked: false,
                },
                HirType::Int {
                    bits: 32,
                    signed: true,
                },
                origin.clone(),
            );
            return Ok(self.runtime_call(
                "nts_string_from_char_code",
                vec![unit],
                HirType::Managed(ManagedType::String),
                origin,
            ));
        }
        if let Some(access) = self.closed_access(at) {
            return self.read_closed(&access, array, index, true, None);
        }
        self.element_of_with_check(at, array, index, false)
    }

    pub(super) fn indexed_observation(
        &mut self,
        id: NodeId,
        read: IndexedRead,
        use_of_read: IndexUse,
    ) -> Result<ValueId, Diagnostic> {
        let (missing, ty) = match &use_of_read {
            IndexUse::Truth | IndexUse::And(_, HirType::Bool) => {
                (OpKind::ConstBool(false), HirType::Bool)
            }
            IndexUse::Compare(test) => (OpKind::ConstBool(test.on_undefined()), HirType::Bool),
            IndexUse::TypeOf => (
                OpKind::ConstString("undefined".into()),
                HirType::Managed(ManagedType::String),
            ),
            IndexUse::And(_, ty) => (OpKind::ConstUndefined, ty.clone()),
        };
        let missing = self.push(missing, ty.clone(), self.origin(id));
        self.lower_branching_value_at(
            id,
            ty,
            read.present,
            Branch::Indexed(read, use_of_read),
            Branch::Value(missing),
        )
    }

    pub(super) fn observe_present_index(
        &mut self,
        id: NodeId,
        read: IndexedRead,
        use_of_read: IndexUse,
    ) -> Result<ValueId, Diagnostic> {
        let value = self.load_tested_index(read)?;
        match use_of_read {
            IndexUse::Truth => Ok(self.indexed_truth(read.at, value)),
            IndexUse::Compare(test) => Ok(self.compare_indexed_presence(id, read.at, value, test)),
            IndexUse::TypeOf => self.typeof_loaded(id, read.at, value),
            IndexUse::And(right, ty) => {
                let condition = self.indexed_truth(read.at, value);
                let (yes, no) = if ty == HirType::Bool {
                    (Branch::Truth(right), Branch::Value(condition))
                } else {
                    let value = self.indexed_payload(read.at, value, Some(&ty))?;
                    (Branch::Expression(right), Branch::Value(value))
                };
                self.lower_branching_value_at(id, ty, condition, yes, no)
            }
        }
    }

    fn indexed_truth(&mut self, at: NodeId, value: ValueId) -> ValueId {
        if self.narrow_slot_of(value).is_some() {
            return self.runtime_call(
                crate::hir::widened_arrays::TRUTHY,
                vec![value],
                HirType::Bool,
                self.origin(at),
            );
        }
        self.truthy(at, value)
    }

    fn indexed_payload(
        &mut self,
        at: NodeId,
        value: ValueId,
        destination: Option<&HirType>,
    ) -> Result<ValueId, Diagnostic> {
        // The erased arm must forward the slot before the join chooses a
        // representation. Erasing a widened slot's claim keeps the payload.
        if destination == Some(&HirType::Erased) && self.narrow_slot_of(value).is_some() {
            return self.coerce(value, &HirType::Erased, at);
        }
        Ok(value)
    }

    fn compare_indexed_presence(
        &mut self,
        id: NodeId,
        at: NodeId,
        value: ValueId,
        test: PresenceComparison,
    ) -> ValueId {
        if self.narrow_slot_of(value).is_some() {
            return self.array_slot_absence(id, value, !test.strict, test.written, !test.equal);
        }
        let origin = self.origin(id);
        if test.strict && self.values[value.0 as usize].ty == HirType::Erased {
            let ty = HirType::Int {
                bits: 32,
                signed: false,
            };
            let tag = self.push(OpKind::TagOf { value }, ty.clone(), origin.clone());
            let expected = self.push(
                OpKind::ConstInt(i128::from(test.written)),
                ty,
                origin.clone(),
            );
            let op = if test.equal { BinOp::Eq } else { BinOp::Ne };
            return self.push(
                OpKind::Binary {
                    op,
                    lhs: tag,
                    rhs: expected,
                },
                HirType::Bool,
                origin,
            );
        }
        if (!test.strict
            || self
                .absences_of(at)
                .is_some_and(|tags| tags.contains(&test.written)))
            && let Some(absent) = self.absence_of(at, value)
        {
            if test.equal {
                return absent;
            }
            return self.push(
                OpKind::Unary {
                    op: UnOp::Not,
                    operand: absent,
                },
                HirType::Bool,
                origin,
            );
        }
        self.push(OpKind::ConstBool(!test.equal), HirType::Bool, origin)
    }

    /// The right operand is shared by the missing edge and the in-range
    /// payload that fails the test. In particular we lower its effects once.
    pub(super) fn indexed_or_else(
        &mut self,
        id: NodeId,
        read: IndexedRead,
        right: NodeId,
        nullish: bool,
        ty: Option<HirType>,
    ) -> Result<ValueId, Diagnostic> {
        let present = self.new_block();
        let fallback = self.new_block();
        self.branch_empty(read.present, present, fallback);
        self.switch_to(present);
        let value = self.load_tested_index(read)?;
        let mut keep = self.current;
        if nullish {
            let absent = if self.narrow_slot_of(value).is_some() {
                Some(self.array_slot_absence(id, value, true, tags::UNDEFINED, false))
            } else {
                self.absence_of(read.at, value)
            };
            if let Some(absent) = absent {
                keep = self.new_block();
                self.branch_empty(absent, fallback, keep);
            }
        } else {
            keep = self.new_block();
            let truthy = self.indexed_truth(read.at, value);
            self.branch_empty(truthy, keep, fallback);
        }
        let ty = ty.or_else(|| {
            (self.expecting == Some(HirType::Erased) && self.narrow_slot_of(value).is_some())
                .then_some(HirType::Erased)
        });
        let (yes, no) = if ty == Some(HirType::Bool) {
            self.switch_to(keep);
            let yes = self.push(OpKind::ConstBool(true), HirType::Bool, self.origin(id));
            (Branch::Value(yes), Branch::Truth(right))
        } else {
            self.switch_to(keep);
            let payload = self.indexed_payload(read.at, value, ty.as_ref())?;
            let yes = if payload == value {
                Branch::Present(value)
            } else {
                Branch::Value(payload)
            };
            (yes, Branch::Expression(right))
        };
        self.lower_value_arms(id, ty, (keep, yes), (fallback, no))
    }

    pub(super) fn lower_truth(&mut self, site: NodeId, at: NodeId) -> Result<ValueId, Diagnostic> {
        if let Some(read) = self.begin_tested_index(at) {
            return self.indexed_observation(at, read?, IndexUse::Truth);
        }
        let value = self.lower_expression(at)?;
        Ok(self.truthy(site, value))
    }

    pub(super) fn indexed_logical_result(&self, id: NodeId) -> Option<HirType> {
        if self.discards_result(id) {
            return Some(HirType::Void);
        }
        if self.result_is_tested_for_truth(id) {
            return Some(HirType::Bool);
        }
        let ty = self.type_of(id);
        if self.expecting == Some(HirType::Erased) || ty == Some(HirType::Erased) {
            return Some(HirType::Erased);
        }
        ty.filter(|ty| {
            matches!(ty, HirType::Managed(_))
                && self
                    .absences_of(id)
                    .is_some_and(|tags| tags == [tags::UNDEFINED])
        })
    }

    fn result_is_tested_for_truth(&self, mut id: NodeId) -> bool {
        use nts_semantic_schema::walk;
        while let Some(parent) = self.operand_parent(id) {
            let kind = self.kind_of(parent);
            let child = match kind {
                Some(syntax::PARENTHESIZED_EXPRESSION) => {
                    id = parent;
                    continue;
                }
                Some(syntax::BINARY_EXPRESSION) => {
                    if self.connective(parent).is_some() {
                        id = parent;
                        continue;
                    }
                    return false;
                }
                Some(syntax::PREFIX_UNARY_EXPRESSION) => return self.connective(parent).is_some(),
                Some(syntax::IF_STATEMENT | syntax::WHILE_STATEMENT | syntax::DO_STATEMENT) => {
                    "expression"
                }
                Some(syntax::CONDITIONAL_EXPRESSION | syntax::FOR_STATEMENT) => "condition",
                _ => return false,
            };
            return walk::child(self.snapshot, parent, child) == Some(id);
        }
        false
    }

    /// For an existing jump consumer, keep the bounds test on its own edge so
    /// a loop or a following read can use the proof.
    pub(super) fn jump_on_tested_index(
        &mut self,
        condition: NodeId,
        targets: (JumpTarget<'_>, JumpTarget<'_>),
        tests: &mut Vec<BlockId>,
    ) -> Option<Result<(), Diagnostic>> {
        let read = self.begin_tested_index(condition)?;
        Some((|| {
            let read = read?;
            let (yes, no) = targets;
            let present = self.new_block();
            tests.push(self.current);
            self.terminate(Terminator::Branch {
                cond: read.present,
                then_target: present,
                then_args: Vec::new(),
                else_target: no.0,
                else_args: no.1.to_vec(),
            });
            self.switch_to(present);
            let value = self.load_tested_index(read)?;
            let truthy = self.indexed_truth(condition, value);
            tests.push(self.current);
            self.terminate(Terminator::Branch {
                cond: truthy,
                then_target: yes.0,
                then_args: yes.1.to_vec(),
                else_target: no.0,
                else_args: no.1.to_vec(),
            });
            Ok(())
        })())
    }

    /// An erased store or return can observe `undefined`. Keep that meaning
    /// at the destination, even when the checker has narrowed the read itself.
    pub(super) fn lower_preserving_absence(
        &mut self,
        at: NodeId,
        destination: &HirType,
    ) -> Result<ValueId, Diagnostic> {
        if destination == &HirType::Erased
            && let Some(read) = self.lower_indexed_value_with_absence(self.through_parentheses(at))
        {
            return read;
        }
        self.lower_expecting(at, destination)
    }

    /// An erased consumer can observe `undefined` even when the checker types
    /// the element access as its payload. The current length, after the receiver
    /// and index have run, determines whether that payload exists.
    fn lower_indexed_value_with_absence(
        &mut self,
        at: NodeId,
    ) -> Option<Result<ValueId, Diagnostic>> {
        if self.kind_of(at) != Some(syntax::ELEMENT_ACCESS_EXPRESSION) {
            return None;
        }
        let children = self.children(at);
        let [receiver, index] = children.as_slice() else {
            return None;
        };
        if let Some(access) = self.closed_access(at) {
            return (!self.pending_chain(*receiver))
                .then(|| self.lower_closed_read(&access, Some(HirType::Erased)));
        }
        let HirType::Managed(ManagedType::Array(element) | ManagedType::View(element)) =
            self.type_of(*receiver)?
        else {
            return None;
        };
        if *element == HirType::Erased
            || !erasable(&element)
            || self.pending_chain(*receiver)
            || self.names_a_property(at)
            || !matches!(
                self.type_of(*index),
                Some(HirType::Int { .. } | HirType::Float { .. })
            )
        {
            return None;
        }
        Some(self.read_index_or_undefined(at))
    }

    fn read_index_or_undefined(&mut self, at: NodeId) -> Result<ValueId, Diagnostic> {
        self.check_ambient_value_root(at)?;
        self.check_native_brand_read(at)?;
        let (array, index, guard) = self.element_access_parts(at)?;
        if let Some(guard) = guard {
            let key = access::index_key(self, at, index);
            access::require(self, at, &guard, &key, false)?;
        }
        self.read_from.insert(at, array);
        if !matches!(
            self.values[array.0 as usize].ty,
            HirType::Managed(ManagedType::Array(_) | ManagedType::View(_))
        ) {
            return self.element_of(at, array, index);
        }
        let origin = self.origin(at);
        let index = self.coerce(index, &HirType::NUMBER, at)?;
        let whole = self.push(
            OpKind::Unary {
                op: UnOp::ToUint32,
                operand: index,
            },
            HirType::Int {
                bits: 32,
                signed: false,
            },
            origin.clone(),
        );
        let offset = self.push(OpKind::Convert(whole), HirType::NUMBER, origin.clone());
        let canonical = self.push(
            OpKind::Binary {
                op: BinOp::Eq,
                lhs: index,
                rhs: offset,
            },
            HirType::Bool,
            origin.clone(),
        );
        let check_length = self.new_block();
        let absent = self.new_block();
        let present = self.new_block();
        let done = self.new_block();
        let answer = self.push_block_param(done, HirType::Erased, origin.clone());
        self.branch_empty(canonical, check_length, absent);
        self.switch_to(check_length);
        let length = self.push(OpKind::Length(array), HirType::NUMBER, origin.clone());
        let fits = self.push(
            OpKind::Binary {
                op: BinOp::Lt,
                lhs: offset,
                rhs: length,
            },
            HirType::Bool,
            origin.clone(),
        );
        self.branch_empty(fits, present, absent);

        self.switch_to(present);
        let read = self.element_of(at, array, offset)?;
        let read = self.coerce_from(read, &HirType::Erased, at, at)?;
        self.terminate(Terminator::Jump {
            target: done,
            args: vec![read],
        });
        self.switch_to(absent);
        let missing = self.push(OpKind::ConstUndefined, HirType::Erased, origin);
        self.terminate(Terminator::Jump {
            target: done,
            args: vec![missing],
        });
        self.switch_to(done);
        Ok(answer)
    }
}
