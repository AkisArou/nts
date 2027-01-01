//! How a type is read: what each JSON kind it admits is read as, and the
//! readers that takes. A type this has no plan for is refused by name.

use nts_semantic_schema::{
    JsText, LiteralValue, MemberKind, NodeId, PropertyKey, TypeId, TypeKind,
};

use super::{STRING, Shape, observers, untyped::container_reader};
use crate::hir::lower::{
    Absence, FuncBuilder, HirType, ManagedType, absence_of_member, assertions, describe,
};

/// How one value is read: what it is, and whether `null` stands for it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Slot {
    pub read: Read,
    pub null: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Read {
    Number,
    Bool,
    String,
    /// One of these, all of one JSON kind.
    Literals(Literals),
    /// A member whose only value is `null`.
    Null,
    /// By its type's reader.
    Object {
        reader: String,
        ty: TypeId,
    },
    /// By its array reader, whose slots are `have`.
    Array {
        reader: String,
        have: HirType,
    },
    /// A dictionary by its reader, whose entries are `have`.
    Table {
        reader: String,
        have: HirType,
    },
    /// Any value, as the untyped tree (`any`, `unknown`).
    Untyped,
    /// Any object or array, as the untyped tree (`object`).
    Container,
    /// Whichever of these the value's own kind says; no two share a kind.
    OneOf(Vec<Read>),
}

/// Literals of one JSON kind.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Literals {
    Numbers(Vec<Number>),
    Strings(Vec<JsText>),
    Truth(bool),
}

/// A literal type's number, which is never `NaN`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Number(pub f64);

impl Eq for Number {}

impl Literals {
    /// Each one as the program writes it.
    fn spelled(&self) -> Vec<String> {
        match self {
            Self::Numbers(values) => values.iter().map(|value| value.0.to_string()).collect(),
            Self::Strings(values) => values.iter().map(super::spelling::string_literal).collect(),
            Self::Truth(value) => vec![value.to_string()],
        }
    }
}

impl Read {
    fn expected(&self) -> String {
        match self {
            Self::Number => "a number".to_owned(),
            Self::Bool => "a boolean".to_owned(),
            Self::String => "a string".to_owned(),
            Self::Literals(values) => listed(values.spelled()),
            Self::Null => "null".to_owned(),
            Self::Object { .. } | Self::Table { .. } => "an object".to_owned(),
            Self::Array { .. } => "an array".to_owned(),
            Self::Untyped => "a value".to_owned(),
            Self::Container => "an object or an array".to_owned(),
            Self::OneOf(reads) => listed(reads.iter().map(Self::expected).collect()),
        }
    }

    fn key(&self) -> String {
        match self {
            Self::Number => "number".to_owned(),
            Self::Bool => "boolean".to_owned(),
            Self::String => "string".to_owned(),
            Self::Literals(values) => {
                let values: Vec<String> =
                    values.spelled().iter().map(|value| named(value)).collect();
                format!("one of {}", values.join(" "))
            }
            Self::Null => "null".to_owned(),
            Self::Object { reader, .. }
            | Self::Array { reader, .. }
            | Self::Table { reader, .. } => reader.clone(),
            Self::Untyped => "unknown".to_owned(),
            Self::Container => "object".to_owned(),
            Self::OneOf(reads) => {
                let keys: Vec<String> = reads.iter().map(Self::key).collect();
                keys.join(" | ")
            }
        }
    }
}

impl Slot {
    /// What a mismatch says was expected.
    pub(super) fn expected(&self) -> String {
        if !self.null || self.read == Read::Null {
            return self.read.expected();
        }
        match &self.read {
            Read::OneOf(reads) => {
                let mut every: Vec<String> = reads.iter().map(Read::expected).collect();
                every.push("null".to_owned());
                listed(every)
            }
            read => format!("{} or null", read.expected()),
        }
    }

    /// A spelling unique to how it is read, which names an array reader by
    /// its element.
    pub(super) fn key(&self) -> String {
        if self.null && self.read != Read::Null {
            format!("{} | null", self.read.key())
        } else {
            self.read.key()
        }
    }
}

/// `a, b or c`.
fn listed(mut every: Vec<String>) -> String {
    match every.pop() {
        Some(last) if every.is_empty() => last,
        Some(last) => format!("{} or {last}", every.join(", ")),
        None => "nothing".to_owned(),
    }
}

/// A literal in a reader's name: its spelling, with anything but letters and
/// digits as its code unit.
fn named(spelled: &str) -> String {
    spelled
        .encode_utf16()
        .map(|unit| match char::from_u32(u32::from(unit)) {
            Some(c) if c.is_ascii_alphanumeric() => c.to_string(),
            _ => format!("_{unit:x}"),
        })
        .collect()
}

/// One member an object reader fills.
#[derive(Debug, Clone)]
pub(super) struct Member {
    pub key: String,
    pub field: u32,
    pub ty: HirType,
    pub slot: Slot,
    pub required: bool,
}

/// Which values of one kind a type admits.
enum Among<T> {
    Every,
    Only(Vec<T>),
}

impl<T> Default for Among<T> {
    fn default() -> Self {
        Self::Only(Vec::new())
    }
}

impl<T: Clone> Among<T> {
    fn admit(&mut self, value: T) {
        if let Self::Only(values) = self {
            values.push(value);
        }
    }

    /// How they are read, if there are any.
    fn read(&self, every: Read, only: impl FnOnce(Vec<T>) -> Literals) -> Option<Read> {
        match self {
            Self::Every => Some(every),
            Self::Only(values) if values.is_empty() => None,
            Self::Only(values) => Some(Read::Literals(only(values.clone()))),
        }
    }
}

/// A type's members as JSON tells them apart.
#[derive(Default)]
struct Kinds {
    null: bool,
    any: bool,
    container: bool,
    truth: [bool; 2],
    strings: Among<JsText>,
    numbers: Among<Number>,
    objects: Vec<TypeId>,
    arrays: Vec<TypeId>,
}

impl FuncBuilder<'_> {
    /// `ty` in this copy of a generic: what a type parameter was given, and a
    /// template's own instance.
    pub(super) fn json_type(&self, ty: TypeId) -> Result<TypeId, String> {
        let kind = self.snapshot.types.get(ty.0 as usize).map(|r| &r.kind);
        if !matches!(kind, Some(TypeKind::TypeParameter { .. })) {
            return Ok(self.substitution.instance_of(ty).unwrap_or(ty));
        }
        match self.every_source_of(ty).as_deref() {
            Some([source]) => self.json_type(*source),
            Some(_) => Err("a type parameter one copy holds for several types".to_owned()),
            None => Err("a type parameter nothing gives a type".to_owned()),
        }
    }

    fn json_kinds(&self, ty: TypeId, into: &mut Kinds) -> Result<(), String> {
        let ty = self.json_type(ty)?;
        let kind = self
            .snapshot
            .types
            .get(ty.0 as usize)
            .map(|record| &record.kind)
            .ok_or("a type the checker did not record")?;
        match kind {
            TypeKind::Union(members) => {
                for &member in members {
                    self.json_kinds(member, into)?;
                }
            }
            TypeKind::Null => into.null = true,
            // JSON writes no `undefined`: a member that is one is not there.
            TypeKind::Undefined | TypeKind::Void | TypeKind::Never => {}
            TypeKind::Any | TypeKind::Unknown => into.any = true,
            TypeKind::NonPrimitive => into.container = true,
            TypeKind::Number => into.numbers = Among::Every,
            TypeKind::String => into.strings = Among::Every,
            TypeKind::Boolean => into.truth = [true; 2],
            TypeKind::Literal(LiteralValue::Boolean(value)) => {
                into.truth[usize::from(*value)] = true;
            }
            TypeKind::Literal(LiteralValue::Number(value)) => into.numbers.admit(Number(*value)),
            TypeKind::Literal(LiteralValue::String(value)) => into.strings.admit(value.clone()),
            TypeKind::Array(_) => into.arrays.push(ty),
            TypeKind::Tuple(_) => {
                return Err("a tuple, whose length this reader does not check".to_owned());
            }
            TypeKind::Object { .. } => match self.represent(ty) {
                Some(HirType::Managed(ManagedType::Array(_))) => into.arrays.push(ty),
                _ => into.objects.push(ty),
            },
            _ => {
                return Err(format!(
                    "`{}`, which JSON cannot write",
                    describe(self.snapshot, ty)
                ));
            }
        }
        Ok(())
    }

    /// Whether checker type `ty` admits `absence` as one of its members.
    fn read_admits(&self, ty: TypeId, absence: Absence) -> bool {
        match self.snapshot.types.get(ty.0 as usize).map(|r| &r.kind) {
            Some(TypeKind::Union(members)) => members
                .iter()
                .any(|member| absence_of_member(self.snapshot, *member) == Some(absence)),
            _ => absence_of_member(self.snapshot, ty) == Some(absence),
        }
    }

    /// How a value of checker type `ty`, held in a slot of `have`, is read.
    /// `open` is the object types being planned, to find a recursive one.
    pub(super) fn read_plan(
        &mut self,
        at: NodeId,
        ty: TypeId,
        have: &HirType,
        open: &mut Vec<TypeId>,
    ) -> Result<Slot, String> {
        let mut kinds = Kinds::default();
        self.json_kinds(ty, &mut kinds)?;
        // The whole text's own reader is another one.
        if kinds.container || (kinds.any && !open.is_empty()) {
            self.request_inner_untyped(at);
        }
        if kinds.any {
            return Ok(Slot {
                read: Read::Untyped,
                null: false,
            });
        }
        if kinds.null && !matches!(have, HirType::Erased | HirType::Managed(_)) {
            return Err(format!("a `null` held as {have:?}, which has no null"));
        }
        let mut reads = scalar_reads(&kinds);
        if kinds.container {
            reads.push(Read::Container);
        } else {
            match kinds.objects.as_slice() {
                [] => {}
                [object] => reads.push(self.read_plan_named(at, *object, open)?),
                _ => {
                    return Err(
                        "a union of object types, which this reader does not tell apart".to_owned(),
                    );
                }
            }
            match kinds.arrays.as_slice() {
                [] => {}
                [array] => reads.push(self.read_plan_array(at, *array, open)?),
                _ => {
                    return Err(
                        "a union of array types, which this reader does not tell apart".to_owned(),
                    );
                }
            }
        }
        let read = match reads.len() {
            0 if kinds.null => Read::Null,
            0 => return Err("a member JSON cannot write".to_owned()),
            1 => reads.remove(0),
            _ if *have == HirType::Erased => Read::OneOf(reads),
            _ => return Err(format!("a union of several kinds held as {have:?}")),
        };
        Ok(Slot {
            read,
            null: kinds.null,
        })
    }

    /// The reader of an object type: a dictionary's, or its own layout's.
    fn read_plan_named(
        &mut self,
        at: NodeId,
        ty: TypeId,
        open: &mut Vec<TypeId>,
    ) -> Result<Read, String> {
        match self.represent(ty) {
            Some(HirType::Managed(ManagedType::Object(object))) => {
                let reader = self.read_plan_object(at, object, open)?;
                Ok(Read::Object { reader, ty: object })
            }
            Some(HirType::Managed(ManagedType::Table(key, have))) if *key == STRING => {
                self.read_plan_table(at, ty, *have, open)
            }
            Some(other) => Err(format!(
                "`{}`, an object held as {other:?}",
                describe(self.snapshot, ty)
            )),
            None => Err(format!(
                "`{}`, an object with no representation",
                describe(self.snapshot, ty)
            )),
        }
    }

    /// The reader of an object of plain type `ty`, planned and named.
    pub(super) fn read_plan_object(
        &mut self,
        at: NodeId,
        ty: TypeId,
        open: &mut Vec<TypeId>,
    ) -> Result<String, String> {
        let described = || describe(self.snapshot, ty);
        if open.contains(&ty) {
            return Err(format!(
                "a recursive type ({}), whose depth the type does not bound",
                described()
            ));
        }
        if assertions::is_nominal_class(self, ty) {
            return Err(format!(
                "a class ({}), which JSON never produces an instance of",
                described()
            ));
        }
        if !super::plain_object(self, ty) {
            return Err(format!("not a plain object type ({})", described()));
        }
        let layout = self
            .layout_of(at, ty)
            .map_err(|refused| format!("an object whose layout is refused: {}", refused.message))?;
        let Some(TypeKind::Object { properties }) = self
            .snapshot
            .types
            .get(ty.0 as usize)
            .map(|record| record.kind.clone())
        else {
            return Err(format!("not an object type ({})", described()));
        };
        // Its keys are checked where the program can list them.
        let listed = self.json_keys_are_listed(ty);
        open.push(ty);
        let mut members = Vec::new();
        for property in &properties {
            let member = self.read_plan_member(at, &layout, property, listed, open);
            match member {
                Ok(member) => members.push(member),
                Err(why) => {
                    open.pop();
                    return Err(why);
                }
            }
        }
        open.pop();
        let name = format!("{}#jsonRead{}", layout.name, ty.0);
        self.request_json_reader(
            name.clone(),
            Shape::Object {
                ty,
                members,
                listed,
            },
            at,
        );
        Ok(name)
    }

    fn read_plan_member(
        &mut self,
        at: NodeId,
        layout: &crate::hir::Layout,
        property: &nts_semantic_schema::PropertyRecord,
        listed: bool,
        open: &mut Vec<TypeId>,
    ) -> Result<Member, String> {
        let PropertyKey::Name(name) = &property.name else {
            return Err("an object with a symbol or private member".to_owned());
        };
        if property.kind != MemberKind::Field {
            return Err(format!("an object with the method or accessor `{name}`"));
        }
        let Some(field) = layout.index_of_key(&property.name) else {
            return Err(format!("an object whose member `{name}` has no field"));
        };
        let ty = layout.fields[field as usize].ty.clone();
        // One the type requires and lets be `undefined` is not there when the
        // text leaves it out, and only a listing of the keys tells.
        let required =
            !property.optional && (listed || !self.read_admits(property.ty, Absence::Undefined));
        let slot = self
            .read_plan(at, property.ty, &ty, open)
            .map_err(|why| format!("{why}, in the member `{name}`"))?;
        if u16::try_from(name.encode_utf16().count()).is_err() {
            return Err(format!("an object with a key of {} units", name.len()));
        }
        Ok(Member {
            key: name.clone(),
            field,
            ty,
            slot,
            required,
        })
    }

    /// Whether the program can see the keys of an object of type `ty`.
    fn json_keys_are_listed(&self, ty: TypeId) -> bool {
        // Found once per program, by a probe that is no function's, on the
        // first typed parse a program has.
        let snapshot = self.snapshot;
        self.json_observers
            .get_or_init(|| observers::observers(snapshot, &FuncBuilder::probe(snapshot)))
            .lists(snapshot, ty)
    }

    /// The reader of a dictionary of checker type `ty`, whose entries are
    /// `have`.
    fn read_plan_table(
        &mut self,
        at: NodeId,
        ty: TypeId,
        have: HirType,
        open: &mut Vec<TypeId>,
    ) -> Result<Read, String> {
        let value = self
            .snapshot
            .index_signatures
            .get(&ty)
            .and_then(|signatures| signatures.first())
            .map(|signature| signature.value)
            .ok_or("a dictionary whose entry type the checker did not record")?;
        if open.contains(&ty) {
            return Err("a recursive type, whose depth the type does not bound".to_owned());
        }
        open.push(ty);
        let element = self
            .read_plan(at, value, &have, open)
            .map_err(|why| format!("{why}, in a dictionary's entry"));
        open.pop();
        let element = element?;
        let reader = container_reader("Record", &element.key(), &have);
        self.request_json_reader(
            reader.clone(),
            Shape::Table {
                element,
                have: have.clone(),
            },
            at,
        );
        Ok(Read::Table { reader, have })
    }

    /// The reader of an array of checker type `ty`.
    fn read_plan_array(
        &mut self,
        at: NodeId,
        ty: TypeId,
        open: &mut Vec<TypeId>,
    ) -> Result<Read, String> {
        let Some(HirType::Managed(ManagedType::Array(have))) = self.represent(ty) else {
            return Err("an array with no array representation".to_owned());
        };
        let element_ty = match self.snapshot.types.get(ty.0 as usize).map(|r| &r.kind) {
            Some(TypeKind::Array(element)) => Some(*element),
            _ => self
                .snapshot
                .type_arguments
                .get(&ty)
                .and_then(|arguments| arguments.first())
                .copied(),
        }
        .ok_or_else(|| "an array whose element type the checker did not record".to_owned())?;
        if open.contains(&ty) {
            return Err("a recursive type, whose depth the type does not bound".to_owned());
        }
        open.push(ty);
        let element = self
            .read_plan(at, element_ty, &have, open)
            .map_err(|why| format!("{why}, in an array's element"));
        open.pop();
        let element = element?;
        let reader = container_reader("Array", &element.key(), &have);
        self.request_json_reader(
            reader.clone(),
            Shape::Array {
                element,
                have: (*have).clone(),
            },
            at,
        );
        Ok(Read::Array {
            reader,
            have: *have,
        })
    }

    /// Whether every value of `ty` is held as the untyped tree holds it: a
    /// union of scalars, arrays and dictionaries of such values, as deep as it
    /// goes. `type Json = string | Json[] | { [key: string]: Json }` is, and
    /// is read as the tree.
    pub(super) fn held_as_the_tree(&self, ty: TypeId, seen: &mut Vec<TypeId>) -> bool {
        let Ok(ty) = self.json_type(ty) else {
            return false;
        };
        if seen.contains(&ty) {
            return true;
        }
        seen.push(ty);
        let erased = |held: Option<HirType>| match held {
            Some(HirType::Managed(ManagedType::Array(slot))) => *slot == HirType::Erased,
            Some(HirType::Managed(ManagedType::Table(key, slot))) => {
                *key == STRING && *slot == HirType::Erased
            }
            _ => false,
        };
        match self.snapshot.types.get(ty.0 as usize).map(|r| &r.kind) {
            Some(TypeKind::Union(members)) => {
                self.represent(ty) == Some(HirType::Erased)
                    && members
                        .iter()
                        .all(|&member| self.held_as_the_tree(member, seen))
            }
            Some(TypeKind::Array(element)) => {
                erased(self.represent(ty)) && self.held_as_the_tree(*element, seen)
            }
            Some(TypeKind::Object { .. }) => {
                let value = self
                    .snapshot
                    .index_signatures
                    .get(&ty)
                    .and_then(|signatures| signatures.first());
                erased(self.represent(ty))
                    && value.is_some_and(|value| self.held_as_the_tree(value.value, seen))
            }
            Some(
                TypeKind::Any
                | TypeKind::Unknown
                | TypeKind::Null
                | TypeKind::Undefined
                | TypeKind::Boolean
                | TypeKind::Number
                | TypeKind::String
                | TypeKind::Literal(_),
            ) => true,
            _ => false,
        }
    }
}

/// How the scalars of a type are read, a literal beside its whole kind being
/// one of that kind.
fn scalar_reads(kinds: &Kinds) -> Vec<Read> {
    let truth = match kinds.truth {
        [true, true] => Some(Read::Bool),
        [false, false] => None,
        [_, value] => Some(Read::Literals(Literals::Truth(value))),
    };
    let numbers = kinds.numbers.read(Read::Number, Literals::Numbers);
    let strings = kinds.strings.read(Read::String, Literals::Strings);
    [numbers, strings, truth].into_iter().flatten().collect()
}
