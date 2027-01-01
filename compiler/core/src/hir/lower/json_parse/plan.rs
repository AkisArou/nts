//! How a type is read: what each JSON kind it admits is read as, and the
//! readers that takes. A type this has no plan for is refused by name.

use nts_semantic_schema::{
    JsText, LiteralValue, MemberKind, NodeId, PropertyKey, TupleElementKind, TypeId, TypeKind,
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
    Tuple {
        reader: String,
        have: HirType,
    },
    Tagged {
        key: String,
        arms: Vec<(Vec<Literals>, Read)>,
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
    pub(super) fn spelled(&self) -> Vec<String> {
        match self {
            Self::Numbers(values) => values.iter().map(|value| value.0.to_string()).collect(),
            Self::Strings(values) => values.iter().map(super::spelling::string_literal).collect(),
            Self::Truth(value) => vec![value.to_string()],
        }
    }

    fn overlaps(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Numbers(a), Self::Numbers(b)) => a.iter().any(|value| b.contains(value)),
            (Self::Strings(a), Self::Strings(b)) => a.iter().any(|value| b.contains(value)),
            (Self::Truth(a), Self::Truth(b)) => a == b,
            _ => false,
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
            Self::Object { .. } | Self::Table { .. } | Self::Tagged { .. } => {
                "an object".to_owned()
            }
            Self::Array { .. } | Self::Tuple { .. } => "an array".to_owned(),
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
            | Self::Tuple { reader, .. }
            | Self::Table { reader, .. } => reader.clone(),
            Self::Tagged { key, arms } => {
                let readers: Vec<String> = arms.iter().map(|(_, read)| read.key()).collect();
                format!("tagged {}: {}", named(key), readers.join(" | "))
            }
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
pub(super) fn listed(mut every: Vec<String>) -> String {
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

#[derive(Debug, Clone)]
pub(super) struct Position {
    pub ty: HirType,
    pub slot: Slot,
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

/// Readers reachable from one typed parse. The ordinary pass can name a
/// container by its finalized element plan. A cycle needs names that can
/// be used before its elements are planned.
#[derive(Default)]
pub(super) struct Planning {
    pub readers: Vec<(String, Shape)>,
    pub cycle: bool,
    pub machine: Option<String>,
    open: Vec<TypeId>,
}

impl Planning {
    fn forward(&mut self, ty: TypeId) -> Result<Option<String>, String> {
        let open = self.open.contains(&ty);
        if self.machine.is_some() {
            let name = self.name(ty, String::new);
            if open || self.readers.iter().any(|(reader, _)| *reader == name) {
                return Ok(Some(name));
            }
        } else if open {
            self.cycle = true;
            return Err("a recursive type, whose depth the type does not bound".to_owned());
        }
        Ok(None)
    }

    fn name(&self, ty: TypeId, direct: impl FnOnce() -> String) -> String {
        self.machine.as_ref().map_or_else(direct, |machine| {
            format!("{machine}#open{}>#jsonRead", ty.0)
        })
    }

    pub(super) fn for_machine(name: String) -> Self {
        Self {
            machine: Some(name),
            ..Self::default()
        }
    }
}

impl FuncBuilder<'_> {
    fn planned_json_reader(
        &mut self,
        site: NodeId,
        plan: &mut Planning,
        name: String,
        shape: Shape,
    ) {
        if plan.machine.is_some() {
            plan.readers.push((name, shape));
        } else {
            self.request_json_reader(name, shape, site);
        }
    }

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
            TypeKind::Array(_) | TypeKind::Tuple(_) => into.arrays.push(ty),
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
    /// `plan` holds the readers being planned and detects back edges.
    pub(super) fn read_plan(
        &mut self,
        at: NodeId,
        ty: TypeId,
        have: &HirType,
        plan: &mut Planning,
    ) -> Result<Slot, String> {
        let mut kinds = Kinds::default();
        self.json_kinds(ty, &mut kinds)?;
        // The whole text's own reader is another one.
        if kinds.container || (kinds.any && !plan.open.is_empty()) {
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
                [object] => reads.push(self.read_plan_named(at, *object, plan)?),
                objects => reads.push(self.read_plan_tagged(at, objects, plan)?),
            }
            match kinds.arrays.as_slice() {
                [] => {}
                [array] => reads.push(self.read_plan_array(at, *array, plan)?),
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
        plan: &mut Planning,
    ) -> Result<Read, String> {
        match self.represent(ty) {
            Some(HirType::Managed(ManagedType::Object(object))) => {
                let reader = self.read_plan_object(at, object, plan)?;
                Ok(Read::Object { reader, ty: object })
            }
            Some(HirType::Managed(ManagedType::Table(key, have))) if *key == STRING => {
                self.read_plan_table(at, ty, *have, plan)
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
    fn read_plan_object(
        &mut self,
        at: NodeId,
        ty: TypeId,
        plan: &mut Planning,
    ) -> Result<String, String> {
        let described = || describe(self.snapshot, ty);
        if let Some(name) = plan.forward(ty)? {
            return Ok(name);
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
        plan.open.push(ty);
        let members = properties
            .iter()
            .map(|property| self.read_plan_member(at, &layout, property, listed, plan))
            .collect::<Result<_, _>>();
        plan.open.pop();
        let name = plan.name(ty, || format!("{}#jsonRead{}", layout.name, ty.0));
        if listed {
            self.request_inner_untyped(at);
        }
        self.planned_json_reader(
            at,
            plan,
            name.clone(),
            Shape::Object {
                ty,
                members: members?,
                listed,
            },
        );
        Ok(name)
    }

    fn read_plan_member(
        &mut self,
        at: NodeId,
        layout: &crate::hir::Layout,
        property: &nts_semantic_schema::PropertyRecord,
        listed: bool,
        plan: &mut Planning,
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
            .read_plan(at, property.ty, &ty, plan)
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
        plan: &mut Planning,
    ) -> Result<Read, String> {
        if let Some(reader) = plan.forward(ty)? {
            return Ok(Read::Table { reader, have });
        }
        let value = self
            .snapshot
            .index_signatures
            .get(&ty)
            .and_then(|signatures| signatures.first())
            .map(|signature| signature.value)
            .ok_or("a dictionary whose entry type the checker did not record")?;
        plan.open.push(ty);
        let element = self
            .read_plan(at, value, &have, plan)
            .map_err(|why| format!("{why}, in a dictionary's entry"));
        plan.open.pop();
        let element = element?;
        let reader = plan.name(ty, || container_reader("Record", &element.key(), &have));
        self.planned_json_reader(
            at,
            plan,
            reader.clone(),
            Shape::Table {
                element,
                have: have.clone(),
            },
        );
        Ok(Read::Table { reader, have })
    }

    /// The reader of an array of checker type `ty`.
    fn read_plan_array(
        &mut self,
        at: NodeId,
        ty: TypeId,
        plan: &mut Planning,
    ) -> Result<Read, String> {
        if matches!(
            self.snapshot.types.get(ty.0 as usize).map(|r| &r.kind),
            Some(TypeKind::Tuple(_))
        ) {
            return self.read_plan_tuple(at, ty, plan);
        }
        let Some(HirType::Managed(ManagedType::Array(have))) = self.represent(ty) else {
            return Err("an array with no array representation".to_owned());
        };
        if let Some(reader) = plan.forward(ty)? {
            return Ok(Read::Array {
                reader,
                have: *have,
            });
        }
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
        plan.open.push(ty);
        let element = self
            .read_plan(at, element_ty, &have, plan)
            .map_err(|why| format!("{why}, in an array's element"));
        plan.open.pop();
        let element = element?;
        let reader = plan.name(ty, || container_reader("Array", &element.key(), &have));
        self.planned_json_reader(
            at,
            plan,
            reader.clone(),
            Shape::Array {
                element,
                have: (*have).clone(),
            },
        );
        Ok(Read::Array {
            reader,
            have: *have,
        })
    }

    fn read_plan_tuple(
        &mut self,
        at: NodeId,
        ty: TypeId,
        plan: &mut Planning,
    ) -> Result<Read, String> {
        let TypeKind::Tuple(tuple) = &self.snapshot.types[ty.0 as usize].kind else {
            return Err("a tuple whose positions the checker did not record".to_owned());
        };
        if tuple
            .element_flags
            .iter()
            .any(|flag| *flag != TupleElementKind::Required)
        {
            return Err("a tuple whose type does not fix its length".to_owned());
        }
        let have = self.represent(ty).ok_or("a tuple with no representation")?;
        if let Some(reader) = plan.forward(ty)? {
            return Ok(Read::Tuple { reader, have });
        }
        let types = match &have {
            HirType::Managed(ManagedType::Array(slot)) => {
                vec![(**slot).clone(); tuple.elements.len()]
            }
            HirType::Managed(ManagedType::Object(_)) => self
                .layout_of(at, ty)
                .map_err(|why| why.message)?
                .fields
                .into_iter()
                .map(|field| field.ty)
                .collect(),
            _ => return Err(format!("a tuple held as {have:?}")),
        };
        plan.open.push(ty);
        let positions = tuple
            .elements
            .iter()
            .zip(types)
            .enumerate()
            .map(|(index, (&item, ty))| {
                let slot = self
                    .read_plan(at, item, &ty, plan)
                    .map_err(|why| format!("{why}, in tuple position {index}"))?;
                Ok(Position { ty, slot })
            })
            .collect::<Result<Vec<_>, String>>();
        plan.open.pop();
        let reader = plan.name(ty, || format!("Tuple{}>#jsonRead", ty.0));
        self.planned_json_reader(
            at,
            plan,
            reader.clone(),
            Shape::Tuple {
                positions: positions?,
                have: have.clone(),
            },
        );
        Ok(Read::Tuple { reader, have })
    }

    fn read_plan_tagged(
        &mut self,
        at: NodeId,
        objects: &[TypeId],
        plan: &mut Planning,
    ) -> Result<Read, String> {
        let (key, tags) = self
            .json_discriminator(objects)
            .ok_or("a union of object types, which this reader does not tell apart")?;
        let arms = tags
            .into_iter()
            .zip(objects)
            .map(|(tag, &ty)| Ok((tag, self.read_plan_named(at, ty, plan)?)))
            .collect::<Result<_, String>>()?;
        Ok(Read::Tagged { key, arms })
    }

    /// Pick one required field whose literal values name exactly one arm.
    fn json_discriminator(&self, objects: &[TypeId]) -> Option<(String, Vec<Vec<Literals>>)> {
        let properties = |ty: TypeId| match &self.snapshot.types.get(ty.0 as usize)?.kind {
            TypeKind::Object { properties } => Some(properties),
            _ => None,
        };
        if !objects.iter().all(|&ty| super::plain_object(self, ty)) {
            return None;
        }
        for candidate in properties(*objects.first()?)? {
            let PropertyKey::Name(key) = &candidate.name else {
                continue;
            };
            if u16::try_from(key.encode_utf16().count()).is_err() {
                continue;
            }
            let tags = objects
                .iter()
                .map(|&ty| {
                    let property = properties(ty)?.iter().find(|p| p.name == candidate.name)?;
                    self.json_tag_values(property)
                })
                .collect::<Option<Vec<_>>>();
            if let Some(tags) = tags
                && disjoint_tags(&tags)
            {
                return Some((key.clone(), tags));
            }
        }
        None
    }

    fn json_tag_values(
        &self,
        property: &nts_semantic_schema::PropertyRecord,
    ) -> Option<Vec<Literals>> {
        if property.optional || property.kind != MemberKind::Field {
            return None;
        }
        let mut kinds = Kinds::default();
        self.json_kinds(property.ty, &mut kinds).ok()?;
        if kinds.null
            || kinds.any
            || kinds.container
            || !kinds.objects.is_empty()
            || !kinds.arrays.is_empty()
            || self.read_admits(property.ty, Absence::Undefined)
        {
            return None;
        }
        let scalars = scalar_reads(&kinds);
        if scalars.is_empty() {
            return None;
        }
        let mut tags = Vec::new();
        for scalar in scalars {
            match scalar {
                Read::Literals(Literals::Strings(strings))
                    if strings
                        .iter()
                        .any(|text| u16::try_from(text.encode_utf16().count()).is_err()) =>
                {
                    return None;
                }
                Read::Literals(literal) => tags.push(literal),
                Read::Bool => tags.extend([Literals::Truth(false), Literals::Truth(true)]),
                _ => return None,
            }
        }
        Some(tags)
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

fn disjoint_tags(tags: &[Vec<Literals>]) -> bool {
    tags.iter().enumerate().all(|(index, arm)| {
        arm.iter().all(|values| {
            tags[..index]
                .iter()
                .flatten()
                .all(|other| !values.overlaps(other))
        })
    })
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
