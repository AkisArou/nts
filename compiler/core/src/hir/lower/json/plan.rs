//! What each value of a `JSON.stringify` is written as, decided from its type:
//! the writers a call names ([`FuncBuilder::json_plan`]).
//!
//! **Two modes.** A type whose every part the program states, and which cannot
//! lead back to itself, is planned *direct*: its writers take only the output.
//! What a value of any other type holds is known only while it is written, so
//! it is planned as a *walk*: its writers also take the walk's state, the
//! containers that are open, which finds a cycle and names it, and where a
//! `TypeError` is left for the call to throw. Every part of a walk that can be
//! planned direct is, so only what needs the state pays for it.

use super::{
    Absent, Enumerated, Held, HirType, Layout, ManagedType, Member, Named, Plan, Shape, Value,
    Writer,
    indent::{self, Gap},
    quoted, same_members, walk,
};
use crate::hir::lower::{self, FuncBuilder, copied_keys::Lister, generic_results::Answer};
use nts_semantic_schema::{MemberKind, NodeId, TupleElementKind, TypeId, TypeKind};
use rustc_hash::{FxHashMap, FxHashSet};

/// Why a value has no plan.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Why {
    /// Planned direct, it needs the walk's state.
    Walks,
    /// The noun phrase for what cannot be written.
    Refused(String),
}

impl Why {
    pub(super) fn refused(what: &str) -> Self {
        Self::Refused(what.to_owned())
    }

    fn within(self, place: &str) -> Self {
        match self {
            Self::Walks => Self::Walks,
            Self::Refused(why) => Self::Refused(format!("{why}, {place}")),
        }
    }
}

impl From<String> for Why {
    fn from(why: String) -> Self {
        Self::Refused(why)
    }
}

/// An owner's writer, and what it writes once that is planned: `None` while it
/// is being planned, which is where a recursive type meets itself.
type Owned = (Named, Option<(Layout, Vec<Member>)>);

/// One planning: the writers it names, which join the builder's only when all
/// of it succeeds, since one of a type that leads to a refused one calls a
/// writer nobody makes.
#[derive(Debug)]
pub(super) struct Planning {
    /// The call, or the walk's first call, for a layout's refusal to name.
    at: NodeId,
    walk: bool,
    writers: Vec<(String, Shape)>,
    /// Each static type's dispatcher, and whether its arms are planned.
    faces: FxHashMap<TypeId, bool>,
    owners: FxHashMap<TypeId, Owned>,
    /// The owners each dispatcher tells apart, checked once all are planned.
    dispatched: Vec<Vec<TypeId>>,
    /// The types a walk already planned direct.
    direct: FxHashMap<TypeId, Named>,
    /// The types known to need the walk, which planning them direct again
    /// would only find again.
    walked: FxHashSet<TypeId>,
}

impl Planning {
    fn new(at: NodeId, walk: bool, walked: FxHashSet<TypeId>) -> Self {
        Self {
            at,
            walk,
            writers: Vec::new(),
            faces: FxHashMap::default(),
            owners: FxHashMap::default(),
            dispatched: Vec::new(),
            direct: FxHashMap::default(),
            walked,
        }
    }

    fn request(&mut self, name: &str, shape: Shape) {
        if !self.writers.iter().any(|(had, _)| had == name) {
            self.writers.push((name.to_owned(), shape));
        }
    }

    /// The functions every writer that walks calls.
    fn request_walk(&mut self) {
        for (name, shape) in walk::state() {
            self.request(name, shape);
        }
    }

    /// A value whose kind only its tag says, held as `absent` says.
    fn any(&mut self, absent: Absent) -> Result<Plan, Why> {
        if !self.walk {
            return Err(Why::Walks);
        }
        self.request_walk();
        self.request(super::QUOTE, Shape::Quote);
        for (name, shape) in walk::erased() {
            self.request(name, shape);
        }
        Ok(Plan::present(Value::Any { absent }))
    }
}

impl FuncBuilder<'_> {
    /// How a value held as `have`, of checker type `ty`, is written, with the
    /// writers that takes asked for; or the noun phrase for why it cannot be.
    pub(super) fn json_plan(
        &mut self,
        at: NodeId,
        argument: NodeId,
        have: &HirType,
        ty: TypeId,
        gap: &mut Gap,
    ) -> Result<Plan, String> {
        let answer = self.copy_answer(argument);
        let mut direct = Planning::new(at, false, FxHashSet::default());
        let planned = self
            .json_value_holding(&mut direct, have, Some(ty), answer.as_ref())
            .and_then(|plan| self.json_told_apart(&direct).map(|()| plan));
        match planned {
            Ok(plan) => {
                if let Gap::Fixed(width) = *gap
                    && let Some((plan, writers)) =
                        indent::specialize(&plan, width, &direct.writers, at)
                {
                    for writer in writers {
                        self.request_json_writer(writer);
                    }
                    *gap = Gap::Compact;
                    return Ok(plan);
                }
                self.commit_json(at, direct);
                return Ok(plan);
            }
            Err(Why::Refused(why)) => return Err(why),
            Err(Why::Walks) => {}
        }
        let mut walk = Planning::new(at, true, direct.walked);
        let planned = self
            .json_value_holding(&mut walk, have, Some(ty), answer.as_ref())
            .and_then(|plan| self.json_told_apart(&walk).map(|()| plan));
        match planned {
            Ok(plan) => {
                self.commit_json(at, walk);
                Ok(plan)
            }
            Err(Why::Refused(why)) => Err(why),
            Err(Why::Walks) => Err("a value whose parts are known only at run time".to_owned()),
        }
    }

    fn json_value_holding(
        &mut self,
        planning: &mut Planning,
        have: &HirType,
        ty: Option<TypeId>,
        answer: Option<&Answer>,
    ) -> Result<Plan, Why> {
        let Some(answer) = answer else {
            return self.json_value(planning, have, ty);
        };
        if *have == HirType::Erased
            && let Some(flow) = answer.kept
            && ty
                .and_then(|ty| self.represent(ty))
                .is_some_and(|checked| flow.keeps_other_falsy(&checked))
        {
            return planning.any(Absent::Impossible);
        }
        let mut plan = self.json_value(planning, have, ty)?;
        match &mut plan.held {
            Held::Erased { nullable, .. } => *nullable |= answer.null,
            held if have.is_managed() => {
                *held = match (answer.null, answer.undefined) {
                    (true, false) => Held::OrNull,
                    (false, true) => Held::OrUndefined,
                    _ => return Ok(plan),
                };
            }
            _ => {}
        }
        Ok(plan)
    }

    /// The writer of objects laid out as `owner`, for the walk of an erased
    /// value, with the layout and members it writes.
    pub(super) fn json_owner_plan(
        &mut self,
        at: NodeId,
        owner: TypeId,
    ) -> Result<(Named, Layout, Vec<Member>), String> {
        let mut planning = Planning::new(at, true, FxHashSet::default());
        let planned = self
            .json_owner(&mut planning, owner)
            .and_then(|named| self.json_told_apart(&planning).map(|()| named));
        match planned {
            Ok(named) => {
                let written = planning.owners.get(&owner).and_then(|(_, had)| had.clone());
                self.commit_json(at, planning);
                written
                    .map(|(layout, members)| (named, layout, members))
                    .ok_or_else(|| "an object with no writer".to_owned())
            }
            Err(Why::Refused(why)) => Err(why),
            Err(Why::Walks) => Err("a value whose parts are known only at run time".to_owned()),
        }
    }

    fn commit_json(&mut self, site: NodeId, planning: Planning) {
        for (name, shape) in planning.writers {
            self.request_json_writer(Writer {
                name,
                shape,
                site,
                specialization: None,
            });
        }
    }

    fn request_json_writer(&mut self, writer: Writer) {
        if !self.json_writers.iter().any(|had| had.name == writer.name) {
            self.json_writers.push(writer);
        }
    }

    /// How a value of checker type `ty`, held as `have`, is written. `ty` is
    /// absent only for an array's or a tuple's element, whose every absence is
    /// written `null` whichever it is.
    fn json_value(
        &mut self,
        planning: &mut Planning,
        have: &HirType,
        ty: Option<TypeId>,
    ) -> Result<Plan, Why> {
        let managed = match have {
            // A number held as an integer is converted where it is written.
            HirType::Float { bits: 64 } | HirType::Int { .. } => {
                return Ok(Plan::present(Value::Number));
            }
            HirType::Bool => return Ok(Plan::present(Value::Bool)),
            HirType::Erased => return self.json_erased(planning, ty),
            HirType::BigInt => {
                return if planning.walk {
                    Ok(Plan::present(Value::BigInt))
                } else {
                    Err(Why::Walks)
                };
            }
            HirType::Managed(managed) => managed,
            _ => return Err(Why::Refused(format!("a value held as {have:?}"))),
        };
        let held = self.json_reference(ty)?;
        let value = match managed {
            ManagedType::String => {
                planning.request(super::QUOTE, Shape::Quote);
                Value::String
            }
            // `object`, or a function's type: what it holds is whatever was
            // put there.
            ManagedType::Object(object)
                if !self.json_has_members(*object) && !self.hierarchy.is_an_error(*object) =>
            {
                if held == Held::OrEither {
                    return Err(Why::refused(
                        "a value of a type a generic computes, whose members the type does not say",
                    ));
                }
                return planning.any(match held {
                    Held::OrNull => Absent::Null,
                    Held::OrUndefined => Absent::Undefined,
                    Held::Present | Held::OrEither | Held::Erased { .. } => Absent::Impossible,
                });
            }
            ManagedType::Object(object) => Value::Object {
                dispatcher: self.json_dispatch(planning, *object)?,
            },
            ManagedType::Array(slot) => self.json_array(planning, slot, ty)?,
            ManagedType::Table(_, slot) => {
                // Held narrower than its type says, as `const wider:
                // Record<string, unknown> = counts` is, it may have been
                // written as wide as the type.
                let stated = ty.and_then(|ty| self.represent(ty));
                let slot = match &stated {
                    Some(HirType::Managed(ManagedType::Table(_, stated)))
                        if **stated == HirType::Erased =>
                    {
                        stated
                    }
                    _ => slot,
                };
                let element = self.json_entry(planning, slot)?;
                let writer = Named {
                    name: format!("Table<{}>#json", element.key()),
                    walks: element.walks(),
                };
                if writer.walks {
                    planning.request_walk();
                }
                // Its keys are strings, whatever its values are.
                planning.request(super::QUOTE, Shape::Quote);
                planning.request(&writer.name, Shape::Table { element });
                Value::Table { writer }
            }
            // None has an own enumerable property.
            ManagedType::Map(..)
            | ManagedType::Set(_)
            | ManagedType::Promise(_)
            | ManagedType::RegExp => Value::Empty,
            ManagedType::Date => {
                return Err(Why::refused(
                    "a `Date`, which `JSON.stringify` writes through its `toJSON`",
                ));
            }
            _ => return Err(Why::Refused(format!("a value held as {have:?}"))),
        };
        Ok(Plan { value, held })
    }

    fn json_array(
        &mut self,
        planning: &mut Planning,
        slot: &HirType,
        ty: Option<TypeId>,
    ) -> Result<Value, Why> {
        let array = ty.and_then(|ty| self.json_array_type(ty));
        let element_ty = array.and_then(|ty| self.json_element_type(ty));
        let answer = ty.and_then(|ty| self.kept_element(ty));
        let mut element = if *slot == HirType::Erased
            && array.is_some_and(|ty| {
                super::super::representations::array_slot_is_tagged(self.snapshot, ty)
            }) {
            // This edge already has a tag. Use the walker for its
            // payload so planning a monomorphic Tree ends here too.
            planning.any(Absent::Impossible)?
        } else {
            self.json_value_holding(planning, slot, element_ty, answer.as_ref())?
        };
        // An array writes either absence `null`.
        if element.held == Held::OrEither {
            element.held = Held::OrNull;
        }
        let name = format!("Array<{}>#json", element.key());
        let have = if self.snapshot.json_array_writers.is_tagged(&name) {
            element = self.json_erased(planning, None)?;
            HirType::Erased
        } else {
            slot.clone()
        };
        let writer = Named {
            name,
            walks: element.walks(),
        };
        if writer.walks {
            planning.request_walk();
        }
        planning.request(&writer.name, Shape::Array { element, have });
        Ok(Value::Array { writer })
    }

    /// Whether `ty` is an object type with members a writer can name.
    fn json_has_members(&self, ty: TypeId) -> bool {
        matches!(
            self.snapshot.types.get(ty.0 as usize).map(|r| &r.kind),
            Some(TypeKind::Object { .. } | TypeKind::Tuple(_))
        )
    }

    /// How a table's entry is written, where the table's values are `slot`:
    /// each is read back erased, so its tag says which absence it holds.
    fn json_entry(&mut self, planning: &mut Planning, slot: &HirType) -> Result<Plan, Why> {
        let have = match slot {
            HirType::Int { .. } => HirType::NUMBER,
            other => other.clone(),
        };
        let plan = self.json_value(planning, &have, None)?;
        Ok(match plan.value {
            Value::Any { .. } => plan,
            value => Plan {
                value,
                held: Held::Erased {
                    have,
                    nullable: true,
                },
            },
        })
    }

    /// What a null pointer of checker type `ty` means: `null`, `undefined`,
    /// or nothing. A reference that may be both is held erased, so a null
    /// pointer that could be either does not arise; refused where it would.
    fn json_reference(&self, ty: Option<TypeId>) -> Result<Held, Why> {
        let Some(ty) = ty else {
            return Ok(Held::OrNull);
        };
        let parts = self.parts_of(ty);
        match parts.absent() {
            Absent::Null => Ok(Held::OrNull),
            Absent::Undefined => Ok(Held::OrUndefined),
            Absent::Impossible if parts.null && parts.undefined => Err(Why::refused(
                "a reference that may be `null` or `undefined`, which one null pointer cannot \
                 tell apart",
            )),
            Absent::Impossible if parts.present.iter().any(|ty| self.json_is_deferred(*ty)) => {
                Ok(Held::OrEither)
            }
            Absent::Impossible => Ok(Held::Present),
        }
    }

    /// Whether the type arguments of a copy decide what `ty` is, and
    /// [`Self::stated`] does not say what they make it.
    fn json_is_deferred(&self, ty: TypeId) -> bool {
        matches!(
            self.snapshot.types.get(ty.0 as usize).map(|r| &r.kind),
            Some(
                TypeKind::TypeParameter { .. }
                    | TypeKind::Conditional { .. }
                    | TypeKind::IndexedAccess { .. }
                    | TypeKind::KeyOf(_)
            )
        )
    }

    /// An erased value of checker type `ty`. `T`, `T | null`, `T | undefined`
    /// or all three, where every `T` is held alike, is the one kind its tag
    /// leaves -- an optional property, or a union of absences with one kind.
    /// Any other is written as whatever its tag says it is.
    fn json_erased(&mut self, planning: &mut Planning, ty: Option<TypeId>) -> Result<Plan, Why> {
        let Some(ty) = ty else {
            return planning.any(Absent::Impossible);
        };
        let parts = self.parts_of(ty);
        // A type the program states is refused here; one only a value has stops
        // where the walk meets it.
        for &member in &parts.present {
            for object in self.object_types_a_value_may_be(member) {
                self.json_converts(object)?;
            }
        }
        let Some((&first, rest)) = parts.present.split_first() else {
            return planning.any(Absent::Impossible);
        };
        let one = self
            .represent(first)
            .filter(|have| *have != HirType::Erased)
            .filter(|have| {
                rest.iter()
                    .all(|member| self.represent(*member).as_ref() == Some(have))
            });
        let Some(have) = one else {
            return planning.any(Absent::Impossible);
        };
        let inner = self.json_value(planning, &have, Some(first))?;
        if inner.held != Held::Present || matches!(inner.value, Value::Any { .. }) {
            return planning.any(Absent::Impossible);
        }
        Ok(Plan {
            value: inner.value,
            held: Held::Erased {
                have,
                nullable: parts.null,
            },
        })
    }

    /// Refuse a type that states a `toJSON`, whose answer is what is written.
    fn json_converts(&self, ty: TypeId) -> Result<(), Why> {
        let converts = lower::interfaces::property(
            self.snapshot,
            ty,
            &nts_semantic_schema::PropertyKey::Name("toJSON".to_owned()),
        );
        match converts {
            Some(_) => Err(Why::refused(
                "an object with a `toJSON` member, which `JSON.stringify` calls",
            )),
            None => Ok(()),
        }
    }

    /// Whether `ty` states a value JSON has no text for: `undefined`, a
    /// function or a symbol, itself or among a union's members.
    pub(super) fn json_states_no_text(&self, ty: TypeId) -> bool {
        let kind = |ty: TypeId| self.snapshot.types.get(ty.0 as usize).map(|r| &r.kind);
        let alone = |ty: TypeId| {
            matches!(
                kind(ty),
                Some(
                    TypeKind::Undefined
                        | TypeKind::Void
                        | TypeKind::Function(_)
                        | TypeKind::Symbol
                        | TypeKind::UniqueSymbol
                )
            )
        };
        match kind(ty) {
            Some(TypeKind::Union(members)) => members.iter().any(|&member| alone(member)),
            _ => alone(ty),
        }
    }

    /// The array type, possibly with an absent member beside it.
    fn json_array_type(&self, ty: TypeId) -> Option<TypeId> {
        let kind = |ty: TypeId| self.snapshot.types.get(ty.0 as usize).map(|r| &r.kind);
        let ty = self.stated(ty);
        Some(match kind(ty)? {
            TypeKind::Union(members) => *members.iter().find(|member| {
                crate::hir::lower::absence_of_member(self.snapshot, **member).is_none()
            })?,
            _ => ty,
        })
    }

    fn json_element_type(&self, array: TypeId) -> Option<TypeId> {
        match &self.snapshot.types.get(array.0 as usize)?.kind {
            TypeKind::Array(element) => Some(*element),
            _ => self
                .snapshot
                .type_arguments
                .get(&array)
                .and_then(|arguments| arguments.first())
                .copied(),
        }
    }

    /// The dispatcher for a value of static object type `face`, planned and
    /// named: one arm per owner the source flow proves reaches the type
    /// (`Families::structural_owners`), each the writer of that owner's own
    /// layout -- an object's own properties are its layout's, whatever the
    /// static type says, which is a lower bound. An object no arm matches
    /// stops by name rather than be read at a layout it does not have.
    fn json_dispatch(&mut self, planning: &mut Planning, face: TypeId) -> Result<Named, Why> {
        if planning.walk
            && let Some(direct) = self.json_direct(planning, face, Self::json_dispatch)?
        {
            return Ok(direct);
        }
        if !planning.walk && planning.walked.contains(&face) {
            return Err(Why::Walks);
        }
        let layout = self
            .layout_of(planning.at, face)
            .map_or_else(|_| "Object".to_owned(), |layout| layout.name);
        let mode = if planning.walk { "Walk" } else { "" };
        let named = Named {
            name: format!("{layout}#jsonOf{mode}{}", face.0),
            walks: planning.walk,
        };
        match planning.faces.get(&face) {
            // Met again while its own arms are planned: a recursive type,
            // whose cycles only the walk finds.
            Some(false) if !planning.walk => return Err(Why::Walks),
            Some(_) => return Ok(named),
            None => {}
        }
        planning.faces.insert(face, false);
        // The type's own layout first: a literal written where the type is
        // wanted is laid out as the type, interface or not.
        let mut owners = vec![face];
        owners.extend(self.held_as(face));
        let mut arms = Vec::with_capacity(owners.len());
        for &owner in &owners {
            arms.push((owner, self.json_owner(planning, owner)?));
        }
        planning.faces.insert(face, true);
        planning.dispatched.push(owners);
        planning.request(
            &named.name,
            Shape::Dispatch {
                owners: arms,
                walks: named.walks,
            },
        );
        Ok(named)
    }

    /// `plan` of `ty` without the walk, where it needs none, its writers
    /// joining `planning`'s; `None` where it does need it.
    fn json_direct(
        &mut self,
        planning: &mut Planning,
        ty: TypeId,
        plan: impl FnOnce(&mut Self, &mut Planning, TypeId) -> Result<Named, Why>,
    ) -> Result<Option<Named>, Why> {
        if planning.walked.contains(&ty) {
            return Ok(None);
        }
        if let Some(named) = planning.direct.get(&ty) {
            return Ok(Some(named.clone()));
        }
        let mut direct = Planning::new(planning.at, false, std::mem::take(&mut planning.walked));
        let planned = plan(self, &mut direct, ty)
            .and_then(|named| self.json_told_apart(&direct).map(|()| named));
        planning.walked = std::mem::take(&mut direct.walked);
        match planned {
            Ok(named) => {
                for (name, shape) in direct.writers {
                    planning.request(&name, shape);
                }
                planning.direct.insert(ty, named.clone());
                Ok(Some(named))
            }
            Err(Why::Walks) => {
                planning.walked.insert(ty);
                Ok(None)
            }
            Err(refused) => Err(refused),
        }
    }

    /// Two owners laid out alike are one layout once objects merge, and a
    /// layout test cannot tell them apart; they must write alike.
    fn json_told_apart(&self, planning: &Planning) -> Result<(), Why> {
        for owners in &planning.dispatched {
            let written: Vec<_> = owners
                .iter()
                .filter_map(|owner| {
                    let (_, had) = planning.owners.get(owner)?;
                    had.as_ref()
                        .map(|(layout, members)| (*owner, layout, members))
                })
                .collect();
            for (at, (owner, layout, members)) in written.iter().enumerate() {
                if let Some((other, ..)) = written[..at].iter().find(|(laid_as, laid, wrote)| {
                    laid.same_shape(&layout.fields, &layout.methods, layout.base)
                        && !same_members(wrote, members)
                        && !self.keys_told_apart(*laid_as, *owner)
                }) {
                    return Err(Why::Refused(format!(
                        "objects of two types laid out alike that write differently ({} and {})",
                        lower::describe(self.snapshot, *other),
                        lower::describe(self.snapshot, *owner)
                    )));
                }
            }
        }
        Ok(())
    }

    /// The writer of an object laid out as `owner`, planned and named.
    fn json_owner(&mut self, planning: &mut Planning, owner: TypeId) -> Result<Named, Why> {
        if let Some((named, _)) = planning.owners.get(&owner) {
            return Ok(named.clone());
        }
        let layout = self.layout_of(planning.at, owner).map_err(|refused| {
            Why::Refused(format!(
                "an object whose layout is refused: {}",
                refused.message
            ))
        })?;
        let named = |walks: bool| Named {
            name: format!(
                "{}#json{}{}",
                layout.name,
                if walks { "Walk" } else { "" },
                owner.0
            ),
            walks,
        };
        planning.owners.insert(owner, (named(planning.walk), None));
        let tuple = crate::hir::is_tuple_layout_name(&layout.name);
        let members = if tuple {
            self.json_positions(planning, owner, &layout)?
        } else {
            self.json_members(planning, owner, &layout)?
        };
        // A text with undeclared keys can contain any JSON value in them.
        let recorded = !tuple && !self.json_record_owners(owner).is_empty();
        if recorded {
            planning.any(Absent::Impossible)?;
        }
        let named = named(recorded || members.iter().any(|member| member.plan.walks()));
        if named.walks {
            planning.request_walk();
        }
        planning.request(
            &named.name,
            Shape::Object {
                ty: owner,
                members: members.clone(),
                tuple,
                constructor: self.json_constructor(owner, tuple),
                walks: named.walks,
            },
        );
        planning
            .owners
            .insert(owner, (named.clone(), Some((layout, members))));
        Ok(named)
    }

    /// The name of the constructor V8 names in a cycle's message.
    fn json_constructor(&self, owner: TypeId, tuple: bool) -> String {
        if tuple {
            return "Array".to_owned();
        }
        // An interface names no constructor: its objects are literals.
        self.name_of_type(owner)
            .filter(|_| lower::printed::is_a_class(self.snapshot, self.hierarchy, owner))
            .unwrap_or("Object")
            .to_owned()
    }

    /// A tuple's positions, which JSON writes as an array's elements.
    fn json_positions(
        &mut self,
        planning: &mut Planning,
        owner: TypeId,
        layout: &Layout,
    ) -> Result<Vec<Member>, Why> {
        let fixed = match self.snapshot.types.get(owner.0 as usize).map(|r| &r.kind) {
            Some(TypeKind::Tuple(tuple)) => {
                tuple.elements.len() == layout.fields.len()
                    && tuple
                        .element_flags
                        .iter()
                        .all(|flag| *flag == TupleElementKind::Required)
            }
            _ => false,
        };
        if !fixed {
            return Err(Why::refused(
                "a tuple whose length its type does not fix, which JSON writes as long as it is",
            ));
        }
        let mut members = Vec::with_capacity(layout.fields.len());
        for (index, field) in layout.fields.iter().enumerate() {
            let plan = self
                .json_value(planning, &field.ty, None)
                .map_err(|why| why.within(&format!("in the element {index}")))?;
            members.push(Member {
                key: String::new(),
                name: index.to_string(),
                field: u32::try_from(index).unwrap_or(u32::MAX),
                ty: field.ty.clone(),
                plan,
            });
        }
        Ok(members)
    }

    /// An object's members in the order `JSON.stringify` writes them.
    fn json_members(
        &mut self,
        planning: &mut Planning,
        object: TypeId,
        layout: &Layout,
    ) -> Result<Vec<Member>, Why> {
        self.json_converts(object)?;
        let mut names: Vec<String> = layout
            .fields
            .iter()
            .filter_map(|f| f.name.public_name().map(str::to_owned))
            .collect();
        names.sort();
        if self.written_order.disputed.contains(&names) {
            return Err(Why::Refused(format!(
                "an object whose literals write its keys `{}` in more than one order, where one \
                 writer has one",
                names.join("`, `")
            )));
        }
        self.copies_list_their_keys(planning.at, object, layout, Lister::Json)
            .map_err(Why::Refused)?;
        let enumerable = self.enumerable_fields(object, layout);
        let enumerable = self
            .keys_of_an_error(object, layout, enumerable)
            .map_err(Why::Refused)?;
        self.keys_in_layout_order(object, layout, &enumerable)?;
        let mut members = Vec::new();
        for (index, _) in lower::property_order(enumerable.iter().map(|(_, name)| name.as_str())) {
            let (enumerated, name) = &enumerable[index];
            let slot = match enumerated {
                Enumerated::Slot(slot) => *slot,
                // A function, which JSON omits.
                Enumerated::Method => continue,
                Enumerated::Getter => {
                    return Err(Why::Refused(format!(
                        "an object with a getter `{name}`, which `JSON.stringify` calls"
                    )));
                }
            };
            let Some(property) = lower::interfaces::property(
                self.snapshot,
                object,
                &nts_semantic_schema::PropertyKey::Name(name.clone()),
            ) else {
                return Err(Why::Refused(format!(
                    "the member `{name}`, which has no property type"
                )));
            };
            if property.kind != MemberKind::Field {
                return Err(Why::Refused(format!(
                    "the member `{name}`, which is not a field"
                )));
            }
            let property_ty = property.ty;
            let is_function = matches!(
                self.snapshot
                    .types
                    .get(property_ty.0 as usize)
                    .map(|r| &r.kind),
                Some(TypeKind::Function(_))
            );
            if is_function {
                continue;
            }
            let field = &layout.fields[slot];
            let ty = field.ty.clone();
            let unset = self.starts_unset(property);
            let answer = self.kept_field(object, property);
            let mut plan = self
                .json_value_holding(planning, &ty, Some(property_ty), answer.as_ref())
                .map_err(|why| why.within(&format!("in the member `{name}`")))?;
            if unset && plan.held == Held::Present && ty.is_managed() {
                plan.held = Held::OrUndefined;
            }
            members.push(Member {
                key: format!("{}:", quoted(name)),
                name: name.clone(),
                field: u32::try_from(slot).unwrap_or(u32::MAX),
                ty,
                plan,
            });
        }
        Ok(members)
    }
}
