//! The record a step of an iterator answers, read where the body laid it out.
//!
//! `next() { if (i < n) return { value: i++, done: false };
//! return { value: undefined, done: true }; }` answers one of two records. Their
//! `value` slots differ, so each has a layout of its own and what the call
//! answers is erased. A walk then asks the record which it is before it reads a
//! field ([`Answer::Records`]). A body that answers one record is read directly.
//!
//! What it asks is the layout, so records of one layout are one arm: `{ value:
//! undefined, done: false }` and `{ value: null, done: false }` differ only in
//! what their slot holds, and the arm reads the slot.

use std::rc::Rc;

use nts_semantic_schema::{LiteralValue, TypeKind};

use crate::hir::{Layout, tags::payload_is_a_reference};

use super::{
    Absent, ClassTest, Diagnostic, FuncBuilder, HirType, ManagedType, NodeId, OpKind, Origin,
    Terminator, TypeId, ValueId, absent_of_result, may_merge, objects_in,
};

/// Refused, where a slot with room for one absence is given both.
const ONE_POINTER: &str = "a `next()` whose records hold `null` and `undefined` as one `value`";

/// What `next()` answers.
#[derive(Clone)]
pub(super) enum Answer {
    /// One record, and where its fields are.
    Record { ty: HirType, fields: Box<Fields> },
    /// An erased value, which is one of these.
    Records(Rc<[Record]>),
}

/// Where a known record holds what a step answers.
#[derive(Clone)]
pub(super) struct Fields {
    done: u32,
    value: Slot,
}

/// The records of one layout an erased answer can be.
pub(super) struct Record {
    types: Vec<TypeId>,
    /// `None` where the record has no `done`, or one that is `undefined`: the
    /// iterator goes on.
    done: Option<u32>,
    value: Value,
}

/// What a walk reads as the `value` of a record, where it is not the last one.
#[derive(Clone)]
enum Value {
    Field(Slot),
    /// It has no `value`.
    Undefined,
    /// Only a record that says it is `done` holds this one, whose `value` a walk
    /// does not read.
    Last,
}

/// A field that holds a `value`.
#[derive(Clone, PartialEq, Eq)]
pub(super) struct Slot {
    field: u32,
    ty: HirType,
    absences: Absences,
    /// Whether an absence is all it holds, which its erased slot tells.
    nothing: bool,
}

/// The absences a `value` may be.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
struct Absences {
    null: bool,
    undefined: bool,
}

impl Absences {
    fn of(absent: Absent) -> Self {
        Self {
            null: absent == Absent::Null,
            undefined: absent == Absent::Undefined,
        }
    }

    const fn or(self, other: Self) -> Self {
        Self {
            null: self.null || other.null,
            undefined: self.undefined || other.undefined,
        }
    }

    /// What a null pointer in such a slot is; `None` where it could be either.
    const fn pointer(self) -> Option<Absent> {
        match (self.null, self.undefined) {
            (true, true) => None,
            (true, false) => Some(Absent::Null),
            (false, true) => Some(Absent::Undefined),
            (false, false) => Some(Absent::Impossible),
        }
    }
}

impl Answer {
    /// What the call of `next` answers in.
    pub(super) const fn ty(&self) -> &HirType {
        match self {
            Self::Record { ty, .. } => ty,
            Self::Records(_) => &HirType::Erased,
        }
    }

    /// Which absence a null element is, by what the records hold. One that holds
    /// nothing else may be a last one, so it says only where no other does.
    pub(super) fn absent(&self) -> Option<Absent> {
        let known = |absent: &Absent| *absent != Absent::Impossible;
        let records = match self {
            Self::Record { fields, .. } => {
                return fields.value.absences.pointer().filter(known);
            }
            Self::Records(records) => records,
        };
        let absences = |nothing: bool| {
            records
                .iter()
                .filter_map(|record| match &record.value {
                    Value::Field(slot) if slot.nothing == nothing => Some(slot.absences),
                    Value::Undefined if nothing => Some(Absences::of(Absent::Undefined)),
                    _ => None,
                })
                .fold(Absences::default(), Absences::or)
                .pointer()
        };
        absences(false)
            .filter(known)
            .or_else(|| absences(true).filter(known))
    }

    /// The records it can be.
    pub(super) fn records(&self) -> Vec<TypeId> {
        match self {
            Self::Record { ty, .. } => match ty {
                HirType::Managed(ManagedType::Object(record)) => vec![*record],
                _ => Vec::new(),
            },
            Self::Records(records) => types_of(records.iter()),
        }
    }

    /// Those whose `value` a walk reads: not one that only says it is over.
    pub(super) fn records_read(&self) -> Vec<TypeId> {
        match self {
            Self::Record { .. } => self.records(),
            Self::Records(records) => types_of(
                records
                    .iter()
                    .filter(|record| !matches!(record.value, Value::Last)),
            ),
        }
    }
}

fn types_of<'a>(records: impl IntoIterator<Item = &'a Record>) -> Vec<TypeId> {
    records
        .into_iter()
        .flat_map(|record| record.types.iter().copied())
        .collect()
}

/// What the elements of a walk are whose steps answer `records`. The checker let
/// the program declare the elements to be `declared`s, so a record whose `value`
/// cannot be one is a last one. Where a record holds any value at all, or nothing
/// is declared and they hold several, the elements are erased. `None` where a
/// null pointer could be either absence and no declaration says which.
fn settle_the_values(records: &mut [Record], declared: Option<HirType>) -> Option<HirType> {
    let slots = || {
        records.iter().filter_map(|record| match &record.value {
            Value::Field(slot) if !slot.nothing => Some(slot),
            _ => None,
        })
    };
    let any = declared == Some(HirType::Erased);
    let declared = declared.filter(|_| !any);
    let holds_nothing = records.iter().any(|record| match &record.value {
        Value::Field(slot) => slot.nothing,
        Value::Undefined => true,
        Value::Last => false,
    });
    let first = slots().next();
    let alike = |slot: &Slot| {
        first.is_some_and(|first| (&slot.ty, slot.absences) == (&first.ty, first.absences))
    };
    let element = match (declared, first) {
        (Some(declared), _)
            if slots().any(|slot| slot.ty == declared)
                && slots().all(|slot| slot.ty != HirType::Erased) =>
        {
            declared
        }
        (declared, Some(first))
            if slots().all(alike)
                && (declared.is_some() || !holds_nothing)
                && !(any && first.leaves_an_absence_out()) =>
        {
            if first.leaves_an_absence_out() {
                first.absences.pointer()?;
            }
            first.ty.clone()
        }
        _ => {
            let tells =
                |slot: &Slot| !slot.leaves_an_absence_out() || slot.absences.pointer().is_some();
            return slots().all(tells).then_some(HirType::Erased);
        }
    };
    for record in records.iter_mut() {
        let holds_one = match &record.value {
            Value::Field(slot) if !slot.nothing => slot.ty == element,
            // An element that is absent is a null reference.
            Value::Field(_) | Value::Undefined => payload_is_a_reference(&element),
            Value::Last => true,
        };
        if !holds_one {
            record.value = Value::Last;
        }
    }
    Some(element)
}

impl Slot {
    /// Whether it holds an absence as a null pointer, which does not say which.
    fn leaves_an_absence_out(&self) -> bool {
        self.absences != Absences::default() && payload_is_a_reference(&self.ty)
    }

    fn join(&mut self, other: &Self) {
        self.nothing &= other.nothing;
        self.absences = self.absences.or(other.absences);
    }
}

impl Record {
    /// Read `other`, which is laid out where this one is, in the same arm.
    fn join(&mut self, other: Self) {
        self.types.extend(other.types);
        match (&mut self.value, other.value) {
            (_, Value::Last) => {}
            (Value::Field(slot), Value::Field(other)) => slot.join(&other),
            (value, other) => *value = other,
        }
    }
}

/// Whether two objects are laid out as one already.
fn one_layout(one: &Layout, other: &Layout) -> bool {
    may_merge(&one.name, &other.name) && one.same_shape(&other.fields, &other.methods, other.base)
}

/// Whether two objects may yet be laid out as one: they differ at most in which
/// objects their fields hold, and those may be laid out as one themselves.
fn may_become_one(one: &Layout, other: &Layout) -> bool {
    let holds_objects = |ty: &HirType| {
        let mut held = Vec::new();
        objects_in(ty, &mut held);
        !held.is_empty()
    };
    one.fields.len() == other.fields.len()
        && one.fields.iter().zip(&other.fields).all(|(one, other)| {
            one.name == other.name
                && (one.ty == other.ty || holds_objects(&one.ty) && holds_objects(&other.ty))
        })
}

/// Read `other` as `one` is, where both are one record with the same fields in
/// the same places; whether they are.
fn read_alike(one: &mut Answer, other: &Answer) -> bool {
    let (Answer::Record { fields: one, .. }, Answer::Record { fields: other, .. }) = (one, other)
    else {
        return false;
    };
    let places = |of: &Fields| (of.done, of.value.field);
    let alike = places(one) == places(other) && one.value.ty == other.value.ty;
    if alike {
        one.value.join(&other.value);
    }
    alike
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
        let expected = declared.as_ref().map(|(_, element)| element.clone());
        let (read, element) = match several.split_first() {
            None => self.answered(sequence, answer, expected.clone())?,
            Some((first, rest)) => {
                let (mut read, element) = self.answered(sequence, *first, None)?;
                for other in rest {
                    if !read_alike(&mut read, &self.answered(sequence, *other, None)?.0) {
                        return Err(self.unsupported(
                            sequence,
                            "a walk of an interface whose `next()` bodies answer different records",
                        ));
                    }
                }
                // The call answers in the declared record where that is theirs.
                if let Some((mut known, _)) = declared
                    && read_alike(&mut known, &read)
                {
                    read = known;
                }
                (read, element)
            }
        };
        // An element that may be either absence is erased, and a null pointer
        // in the slot is the one the record's own type has.
        if let Answer::Record { fields, .. } = &read
            && fields.value.leaves_an_absence_out()
            && expected == Some(HirType::Erased)
        {
            if fields.value.absences.pointer().is_none() {
                return Err(self.unsupported(sequence, ONE_POINTER));
            }
            return Ok((read, HirType::Erased));
        }
        Ok((read, element))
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
        let value = Slot {
            field: value,
            ty: element.clone(),
            absences: self
                .member_property(record, &"value".into())
                .map(|member| Absences::of(absent_of_result(self.snapshot, member.ty)))
                .unwrap_or_default(),
            nothing: false,
        };
        Ok((
            Answer::Record {
                ty: result,
                fields: Box::new(Fields { done, value }),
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
        let mut arms: Vec<(Record, Layout)> = Vec::new();
        for ty in self.union_holders(members) {
            match self.record_of(sequence, ty) {
                Ok((record, layout)) => {
                    match arms
                        .iter_mut()
                        .find(|(_, known)| one_layout(known, &layout))
                    {
                        Some((known, _)) => known.join(record),
                        None => arms.push((record, layout)),
                    }
                }
                // Another object of the program that has the shape of a member.
                // One that arrives after all stops by name.
                Err(_) if !members.contains(&ty) => {}
                Err(refused) => return Err(refused),
            }
        }
        // An arm takes every object that ends up laid out as its own, so what
        // it reads has to hold for those too.
        for at in 1..arms.len() {
            let (before, after) = arms.split_at_mut(at);
            let (record, layout) = &mut after[0];
            for (other, _) in before
                .iter_mut()
                .filter(|(_, other)| may_become_one(other, layout))
            {
                if let (Value::Field(one), Value::Field(two)) =
                    (&mut other.value, &mut record.value)
                {
                    one.join(two);
                    two.join(one);
                }
            }
        }
        let mut records: Vec<Record> = arms.into_iter().map(|(record, _)| record).collect();
        let Some(element) = settle_the_values(&mut records, element) else {
            return Err(self.unsupported(sequence, ONE_POINTER));
        };
        records.sort_by_key(|record| matches!(record.value, Value::Last));
        Ok((Answer::Records(records.into()), element))
    }

    fn record_of(&mut self, sequence: NodeId, ty: TypeId) -> Result<(Record, Layout), Diagnostic> {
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
            (Some(field), Some(declared)) => {
                let ty = layout.fields[field as usize].ty.clone();
                let undefined = is(declared, &TypeKind::Undefined);
                let null = is(declared, &TypeKind::Null);
                let nothing = ty == HirType::Erased && (undefined || null);
                let absences = if undefined || null {
                    Absences { null, undefined }
                } else {
                    Absences::of(absent_of_result(self.snapshot, declared))
                };
                Value::Field(Slot {
                    field,
                    ty,
                    absences,
                    nothing,
                })
            }
            (None, Some(_)) => {
                return Err(
                    self.unsupported(sequence, "a `next()` result whose `value` is not a field")
                );
            }
        };
        let types = vec![ty];
        Ok((Record { types, done, value }, layout))
    }

    /// Whether `step`, what `next()` answered, says the iterator is done.
    pub(super) fn step_is_done(
        &mut self,
        step: ValueId,
        answer: &Answer,
        origin: &Origin,
    ) -> Result<ValueId, Diagnostic> {
        match answer {
            Answer::Record { fields, .. } => {
                Ok(self.field_of_a_step(step, fields.done, HirType::Bool, origin))
            }
            Answer::Records(records) => self.read_a_record(
                (step, &HirType::Bool),
                records.iter().map(|record| (&*record.types, record.done)),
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
            Answer::Record { fields, .. } => {
                Ok(self.read_a_slot(step, &fields.value, element, origin))
            }
            Answer::Records(records) => self.read_a_record(
                (step, element),
                records.iter().map(|record| (&*record.types, &record.value)),
                origin,
                |this, object, value| match value {
                    Value::Last => None,
                    Value::Field(slot) if slot.ty == *element || *element == HirType::Erased => {
                        Some(this.read_a_slot(object, slot, element, origin))
                    }
                    Value::Field(_) | Value::Undefined => {
                        Some(this.push(OpKind::ConstUndefined, element.clone(), origin.clone()))
                    }
                },
            ),
        }
    }

    /// The `value` in `slot`, which is an `element` or is erased to be one.
    fn read_a_slot(
        &mut self,
        object: ValueId,
        slot: &Slot,
        element: &HirType,
        origin: &Origin,
    ) -> ValueId {
        let value = self.field_of_a_step(object, slot.field, slot.ty.clone(), origin);
        if *element != HirType::Erased {
            return value;
        }
        let absent = slot.absences.pointer().unwrap_or(Absent::Impossible);
        self.erased(value, absent, origin)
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
    fn read_a_record<'a, F>(
        &mut self,
        (step, ty): (ValueId, &HirType),
        records: impl Iterator<Item = (&'a [TypeId], F)>,
        origin: &Origin,
        read: impl Fn(&mut Self, ValueId, F) -> Option<ValueId>,
    ) -> Result<ValueId, Diagnostic> {
        let joined = self.new_block();
        let answered = self.push_block_param(joined, ty.clone(), origin.clone());
        for (types, field) in records {
            let is = self.push(
                OpKind::InstanceOf {
                    value: step,
                    classes: types.to_vec(),
                    test: ClassTest::Layout,
                },
                HirType::Bool,
                origin.clone(),
            );
            let (yes, no) = self.split_on(is);
            self.switch_to(yes);
            self.lower_arm(|this| {
                let record = HirType::Managed(ManagedType::Object(types[0]));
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
