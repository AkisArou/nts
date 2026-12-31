//! The record a step of an iterator answers, read where the body laid it out.
//!
//! `next() { if (i < n) return { value: i++, done: false };
//! return { value: undefined, done: true }; }` answers one of two records. Their
//! `value` slots differ, so each has a layout of its own and what the call
//! answers is erased. A walk then asks the record which it is before it reads a
//! field ([`Answer::Records`]). A body that answers one record is read directly.

use std::rc::Rc;

use nts_semantic_schema::{LiteralValue, TypeKind};

use crate::hir::tags::payload_is_a_reference;

use super::{
    Absent, ClassTest, Diagnostic, FuncBuilder, HirType, ManagedType, NodeId, OpKind, Origin,
    Terminator, TypeId, ValueId, absent_of_result,
};

/// What `next()` answers.
#[derive(Clone)]
pub(super) enum Answer {
    /// One record, and which of its fields are `done` and `value`.
    Record { ty: HirType, done: u32, value: u32 },
    /// An erased value, which is one of these.
    Records(Rc<[Record]>),
}

/// One record an erased answer can be.
pub(super) struct Record {
    ty: TypeId,
    /// `None` where the record has no `done`, or one that is `undefined`: the
    /// iterator goes on.
    done: Option<u32>,
    value: Value,
}

/// What a walk reads as the `value` of a record, where it is not the last one.
#[derive(Clone)]
enum Value {
    Field(Slot),
    /// It has no `value`, or one that is `undefined`.
    Undefined,
    /// Only a record that says it is `done` holds this one, whose `value` a walk
    /// does not read.
    Last,
}

/// A field that holds a `value`.
#[derive(Clone)]
struct Slot {
    field: u32,
    ty: HirType,
    /// Which absence the slot's own representation leaves out.
    absent: Absent,
}

impl Answer {
    /// What the call of `next` answers in.
    pub(super) const fn ty(&self) -> &HirType {
        match self {
            Self::Record { ty, .. } => ty,
            Self::Records(_) => &HirType::Erased,
        }
    }

    /// Which absence a null element of one of several records is; `None` for a
    /// known record, whose type says.
    pub(super) fn absent(&self) -> Option<Absent> {
        let Self::Records(records) = self else {
            return None;
        };
        let absences = records.iter().filter_map(|record| match &record.value {
            Value::Field(slot) => Some(slot.absent),
            Value::Undefined => Some(Absent::Undefined),
            Value::Last => None,
        });
        Some(
            absences
                .reduce(|known, next| {
                    if known == Absent::Impossible {
                        next
                    } else {
                        known
                    }
                })
                .unwrap_or(Absent::Impossible),
        )
    }

    /// The records it can be.
    pub(super) fn records(&self) -> Vec<TypeId> {
        match self {
            Self::Record { ty, .. } => match ty {
                HirType::Managed(ManagedType::Object(record)) => vec![*record],
                _ => Vec::new(),
            },
            Self::Records(records) => records.iter().map(|record| record.ty).collect(),
        }
    }
}

/// What the elements of a walk are whose steps answer `records`. The checker let
/// the program declare the elements to be `declared`s, so a record that holds
/// anything else as its `value` is a last one. Where nothing is declared and the
/// records hold values of several representations, the elements are erased.
fn settle_the_values(records: &mut [Record], declared: Option<HirType>) -> HirType {
    let slots = || {
        records.iter().filter_map(|record| match &record.value {
            Value::Field(slot) => Some(slot),
            Value::Undefined | Value::Last => None,
        })
    };
    let first = slots().next();
    let alike = |slot: &Slot| first.is_some_and(|first| slot.reads_as(first));
    let element = match declared.filter(|declared| *declared != HirType::Erased) {
        Some(declared) if slots().any(|slot| slot.ty == declared) => declared,
        declared => match first {
            Some(first)
                if slots().all(alike)
                    && (declared.is_some()
                        || !records
                            .iter()
                            .any(|record| matches!(record.value, Value::Undefined))) =>
            {
                first.ty.clone()
            }
            _ => return HirType::Erased,
        },
    };
    for record in records {
        match &record.value {
            Value::Field(slot) if slot.ty == element => {}
            // An element that is `undefined` is a null reference.
            Value::Undefined if payload_is_a_reference(&element) => {}
            _ => record.value = Value::Last,
        }
    }
    element
}

impl Slot {
    /// Whether the two fields hold what they hold in one way.
    fn reads_as(&self, other: &Self) -> bool {
        self.ty == other.ty && self.absent == other.absent
    }
}

/// Whether two answers are one record each, with the same fields in the same
/// places.
fn reads_alike(one: &(Answer, HirType), other: &(Answer, HirType)) -> bool {
    match (one, other) {
        (
            (Answer::Record { done, value, .. }, element),
            (
                Answer::Record {
                    done: other_done,
                    value: other_value,
                    ..
                },
                other_element,
            ),
        ) => (done, value, element) == (other_done, other_value, other_element),
        _ => false,
    }
}

impl FuncBuilder<'_> {
    /// How a walk reads what `next()` answers, and what its elements are. It is
    /// declared to answer a `declared`, and `answer` is what the function called
    /// does answer. Where that is declared from one of several bodies, whichever
    /// that is, `several` are the types those answer, and they have to lay `done`
    /// and `value` out alike. Emits nothing.
    pub(super) fn read_answers_as(
        &mut self,
        sequence: NodeId,
        (declared, answer): (Option<TypeId>, TypeId),
        several: &[TypeId],
    ) -> Result<(Answer, HirType), Diagnostic> {
        let declared = declared.and_then(|ty| self.one_record(sequence, ty).ok());
        let Some((first, rest)) = several.split_first() else {
            let element = declared.map(|(_, element)| element);
            return self.answered(sequence, answer, element);
        };
        let read = self.answered(sequence, *first, None)?;
        for other in rest {
            if !reads_alike(&read, &self.answered(sequence, *other, None)?) {
                return Err(self.unsupported(
                    sequence,
                    "a walk of an interface whose `next()` bodies answer different records",
                ));
            }
        }
        Ok(declared
            .filter(|declared| reads_alike(&read, declared))
            .unwrap_or(read))
    }

    /// How a `ty` is read, whose elements are declared to be `element`s.
    fn answered(
        &mut self,
        sequence: NodeId,
        ty: TypeId,
        element: Option<HirType>,
    ) -> Result<(Answer, HirType), Diagnostic> {
        if self.represent_result(ty) == Some(HirType::Erased)
            && let Some(TypeKind::Union(members)) =
                self.snapshot.types.get(ty.0 as usize).map(|ty| &ty.kind)
        {
            let members = members.clone();
            return self.one_of_several(sequence, &members, element);
        }
        self.one_record(sequence, ty)
    }

    /// `{ value, done }`, by name and in whatever order the type declares them.
    /// An `IteratorResult<T>` has one layout for both of its arms.
    fn one_record(
        &mut self,
        sequence: NodeId,
        ty: TypeId,
    ) -> Result<(Answer, HirType), Diagnostic> {
        let Some(result) = self.represent_result(ty) else {
            return Err(self.unsupported(sequence, "a `next()` whose result has no representation"));
        };
        let HirType::Managed(ManagedType::Object(record)) = result else {
            return Err(self.unsupported(sequence, "a `next()` that does not return an object"));
        };
        let layout = self.layout_of(sequence, record)?;
        let (Some(done), Some(value)) = (layout.index_of("done"), layout.index_of("value")) else {
            return Err(self.unsupported(
                sequence,
                "a `next()` result without both `value` and `done`",
            ));
        };
        if layout.fields[done as usize].ty != HirType::Bool {
            return Err(self.unsupported(
                sequence,
                "a `next()` result whose `done` is not always a boolean",
            ));
        }
        let element = layout.fields[value as usize].ty.clone();
        Ok((
            Answer::Record {
                ty: result,
                done,
                value,
            },
            element,
        ))
    }

    /// [`Self::answered`] for a union of `members`.
    fn one_of_several(
        &mut self,
        sequence: NodeId,
        members: &[TypeId],
        element: Option<HirType>,
    ) -> Result<(Answer, HirType), Diagnostic> {
        let mut records = Vec::new();
        for ty in self.union_holders(members) {
            match self.record_of(sequence, ty) {
                Ok(record) => records.push(record),
                // Another object of the program that has the shape of a member.
                // One that arrives after all stops by name.
                Err(_) if !members.contains(&ty) => {}
                Err(refused) => return Err(refused),
            }
        }
        let element = settle_the_values(&mut records, element);
        Ok((Answer::Records(records.into()), element))
    }

    fn record_of(&mut self, sequence: NodeId, ty: TypeId) -> Result<Record, Diagnostic> {
        if !matches!(
            self.represent(ty),
            Some(HirType::Managed(ManagedType::Object(_)))
        ) {
            return Err(self.unsupported(sequence, "a `next()` that does not return an object"));
        }
        let layout = self.layout_of(sequence, ty)?;
        let field = |name: &str| {
            let declared = self
                .member_property(ty, &name.into())
                .map(|member| member.ty);
            (layout.index_of(name), declared)
        };
        let is = |ty: TypeId, kind: &TypeKind| {
            self.snapshot.types.get(ty.0 as usize).map(|ty| &ty.kind) == Some(kind)
        };
        let (done, last) = match field("done") {
            (Some(at), Some(declared)) if layout.fields[at as usize].ty == HirType::Bool => {
                let last = is(declared, &TypeKind::Literal(LiteralValue::Boolean(true)));
                (Some(at), last)
            }
            (_, None) => (None, false),
            (_, Some(declared)) if is(declared, &TypeKind::Undefined) => (None, false),
            _ => {
                return Err(self.unsupported(
                    sequence,
                    "a `next()` result whose `done` is not always a boolean",
                ));
            }
        };
        let value = match field("value") {
            _ if last => Value::Last,
            (_, None) => Value::Undefined,
            (_, Some(declared)) if is(declared, &TypeKind::Undefined) => Value::Undefined,
            (Some(field), Some(declared)) => Value::Field(Slot {
                field,
                ty: layout.fields[field as usize].ty.clone(),
                absent: absent_of_result(self.snapshot, declared),
            }),
            (None, Some(_)) => {
                return Err(
                    self.unsupported(sequence, "a `next()` result whose `value` is not a field")
                );
            }
        };
        Ok(Record { ty, done, value })
    }

    /// Whether `step`, what `next()` answered, says the iterator is done.
    pub(super) fn step_is_done(
        &mut self,
        step: ValueId,
        answer: &Answer,
        origin: &Origin,
    ) -> Result<ValueId, Diagnostic> {
        match answer {
            Answer::Record { done, .. } => {
                Ok(self.field_of_a_step(step, *done, HirType::Bool, origin))
            }
            Answer::Records(records) => self.read_a_record(
                (step, &HirType::Bool),
                records.iter().map(|record| (record.ty, record.done)),
                origin,
                |this, object, done| {
                    Some(match done {
                        Some(done) => this.field_of_a_step(object, done, HirType::Bool, origin),
                        None => this.push(OpKind::ConstBool(false), HirType::Bool, origin.clone()),
                    })
                },
            ),
        }
    }

    /// The `value` of `step`, an `element`.
    pub(super) fn step_value(
        &mut self,
        step: ValueId,
        (answer, element): (&Answer, &HirType),
        origin: &Origin,
    ) -> Result<ValueId, Diagnostic> {
        match answer {
            Answer::Record { value, .. } => {
                Ok(self.field_of_a_step(step, *value, element.clone(), origin))
            }
            Answer::Records(records) => self.read_a_record(
                (step, element),
                records
                    .iter()
                    .map(|record| (record.ty, record.value.clone())),
                origin,
                |this, object, value| match value {
                    Value::Last => None,
                    Value::Undefined => {
                        Some(this.push(OpKind::ConstUndefined, element.clone(), origin.clone()))
                    }
                    Value::Field(slot) => {
                        let ty = slot.ty.clone();
                        let value = this.field_of_a_step(object, slot.field, ty, origin);
                        Some(if slot.ty == *element {
                            value
                        } else {
                            this.erased(value, slot.absent, origin)
                        })
                    }
                },
            ),
        }
    }

    fn field_of_a_step(
        &mut self,
        object: ValueId,
        field: u32,
        ty: HirType,
        origin: &Origin,
    ) -> ValueId {
        self.push(OpKind::FieldGet { object, field }, ty, origin.clone())
    }

    /// Read an erased `step`, one of `records`, into a `ty`: `read` does it for
    /// each, given the record and what `records` says of it, or says that a walk
    /// does not come there. That and any other object stop by name.
    fn read_a_record<F>(
        &mut self,
        (step, ty): (ValueId, &HirType),
        records: impl Iterator<Item = (TypeId, F)>,
        origin: &Origin,
        read: impl Fn(&mut Self, ValueId, F) -> Option<ValueId>,
    ) -> Result<ValueId, Diagnostic> {
        let joined = self.new_block();
        let answered = self.push_block_param(joined, ty.clone(), origin.clone());
        for (record, field) in records {
            let is = self.push(
                OpKind::InstanceOf {
                    value: step,
                    classes: vec![record],
                    test: ClassTest::Layout,
                },
                HirType::Bool,
                origin.clone(),
            );
            let (yes, no) = self.split_on(is);
            self.switch_to(yes);
            self.lower_arm(|this| {
                let record = HirType::Managed(ManagedType::Object(record));
                let object = this.push(OpKind::unerase(step), record, origin.clone());
                match read(this, object, field) {
                    Some(value) => this.terminate(Terminator::Jump {
                        target: joined,
                        args: vec![value],
                    }),
                    None => this.stop_here(
                        origin,
                        "a `next()` that was not done and answered a `value` of another type",
                    ),
                }
                Ok(())
            })?;
            self.switch_to(no);
        }
        self.stop_here(
            origin,
            "a `next()` that answered an object of another shape than its type says",
        );
        self.switch_to(joined);
        Ok(answered)
    }
}
