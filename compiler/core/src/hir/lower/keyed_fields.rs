//! A field named by a key only the run knows, where the key's type lists the
//! names it may be: `table[key]` with `key: "a" | "b"`, `o[k]` with
//! `k: keyof T`, a record keyed by an enum.
//!
//! **The key becomes a position in that list, and each position has its own
//! ordinary access.** [`OpKind::KeyIndex`] is the one new operation: it touches
//! no field, so what reads and writes what is still said by the field, getter
//! and setter operations every other access lowers to, one per name. An arm is
//! `o.name` with this access's node, which [`Selected`] tells every question
//! about the node's key and type.
//!
//! A key outside the list arrives through an assertion. On an object it names
//! nothing, and reading it is `undefined`, which is what the read answers where
//! its use can hold or ask about one. It may instead name a member the key's
//! type leaves out: a method, a private field, a field of a wider object behind
//! this type, or what `Object.prototype` supplies. Reading that is another
//! value, so the program stops by name ([`FuncBuilder::other_members`]).

use std::sync::Arc;

use nts_semantic_schema::{JsText, LiteralValue};

use super::absence::parts_within;
use super::assertions::{PayloadUse, read_payload};
use super::property_keys::OBJECT_PROTOTYPE_MEMBERS;
use super::representations::{Representation, representation_within, union_representation};
use super::{
    Absent, BinOp, BlockId, Diagnostic, FuncBuilder, HirType, ManagedType, NodeId, OpKind, Place,
    PropertyKey, SemanticSnapshot, Terminator, TypeId, TypeKind, UnOp, ValueId, access, erasable,
    interfaces, is_static_member,
};
use crate::hir::key_names::KeyNames;
use crate::hir::tags;

pub(super) const POSITION: HirType = HirType::Int {
    bits: 32,
    signed: true,
};

/// One name a key's type lists, and the integer it is where it is written as a
/// number that is one.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct ClosedKey {
    pub(super) name: String,
    number: Option<i32>,
}

/// The names the keys of type `ty` are, where the type lists them.
///
/// `keyof T` of a type parameter lists nothing by itself: `objects` answers the
/// object types it stands for.
pub(super) fn closed_keys(
    snapshot: &SemanticSnapshot,
    ty: TypeId,
    objects: &mut dyn FnMut(TypeId) -> Vec<TypeId>,
) -> Option<Vec<ClosedKey>> {
    let mut keys: Vec<ClosedKey> = Vec::new();
    let mut seen = rustc_hash::FxHashSet::default();
    let mut pending = vec![ty];
    while let Some(at) = pending.pop() {
        if !seen.insert(at) {
            continue;
        }
        match &snapshot.types.get(at.0 as usize)?.kind {
            TypeKind::Literal(LiteralValue::String(text)) => keys.push(ClosedKey {
                name: text.as_utf8()?.to_owned(),
                number: None,
            }),
            TypeKind::Literal(LiteralValue::Number(value)) => {
                let name = crate::number::to_js_string(*value);
                let number = name.parse().ok();
                keys.push(ClosedKey { name, number });
            }
            TypeKind::Union(members) => pending.extend(members.iter().rev()),
            TypeKind::TypeParameter {
                constraint: Some(constraint),
                is_this: false,
                ..
            } => pending.push(*constraint),
            _ => {
                for object in objects(keys_of(snapshot, at)?) {
                    keys.extend(names_of(snapshot, object).map(|name| ClosedKey {
                        name: name.to_owned(),
                        number: None,
                    }));
                }
            }
        }
    }
    let mut named = rustc_hash::FxHashSet::default();
    keys.retain(|key| named.insert(key.name.clone()));
    (!keys.is_empty()).then_some(keys)
}

/// The type whose keys `ty` is: `keyof T`, or its string keys alone as programs
/// write them, `keyof T & string` and `Extract<keyof T, string>`.
pub(super) fn keys_of(snapshot: &SemanticSnapshot, ty: TypeId) -> Option<TypeId> {
    let kind = |ty: TypeId| snapshot.types.get(ty.0 as usize).map(|record| &record.kind);
    let of = |ty: TypeId| match kind(ty) {
        Some(TypeKind::KeyOf(of)) => Some(*of),
        _ => None,
    };
    match kind(ty)? {
        TypeKind::Intersection(members) => {
            let keys = members.iter().find_map(|member| of(*member))?;
            members
                .iter()
                .all(|member| {
                    of(*member).is_some() || matches!(kind(*member), Some(TypeKind::String))
                })
                .then_some(keys)
        }
        TypeKind::Conditional {
            check,
            extends,
            false_type: Some(otherwise),
            ..
        } => (matches!(kind(*extends), Some(TypeKind::String))
            && matches!(kind(*otherwise), Some(TypeKind::Never)))
        .then(|| of(*check))
        .flatten(),
        _ => of(ty),
    }
}

/// The names `keyof` lists of an object type, which leave out what the class
/// keeps to itself.
fn names_of(snapshot: &SemanticSnapshot, ty: TypeId) -> impl Iterator<Item = &str> {
    use nts_semantic_schema::DeclarationModifiers as Modifiers;
    properties_of(snapshot, ty)
        .iter()
        .filter(|property| {
            !property.declaration.is_some_and(|declaration| {
                snapshot
                    .nodes
                    .get(declaration.0 as usize)
                    .is_some_and(|node| {
                        node.modifiers.contains(Modifiers::PRIVATE)
                            || node.modifiers.contains(Modifiers::PROTECTED)
                    })
            })
        })
        .filter_map(|property| property.name.public_name())
}

fn properties_of(snapshot: &SemanticSnapshot, ty: TypeId) -> &[super::PropertyRecord] {
    match snapshot.types.get(ty.0 as usize).map(|record| &record.kind) {
        Some(TypeKind::Object { properties }) => properties,
        _ => &[],
    }
}

/// The types `T[K]` may be where the key's type lists its names, and whether a
/// field among them may be missing.
pub(super) fn indexed_types(
    snapshot: &SemanticSnapshot,
    object: TypeId,
    keys: &[ClosedKey],
) -> Option<(Vec<TypeId>, bool)> {
    let mut types = Vec::new();
    let mut missing = false;
    for key in keys {
        let property = interfaces::property(snapshot, object, &key.name.as_str().into())?;
        missing |= property.optional;
        if !types.contains(&property.ty) {
            types.push(property.ty);
        }
    }
    Some((types, missing))
}

/// The object a type is in a copy.
fn object_within(
    snapshot: &SemanticSnapshot,
    ty: TypeId,
    path: &mut Vec<TypeId>,
    copy: &Representation<'_>,
) -> Option<TypeId> {
    match representation_within(snapshot, ty, path, copy)? {
        HirType::Managed(ManagedType::Object(object)) => Some(object),
        _ => None,
    }
}

/// `keyof T` or `T[K]` in a copy, whose object is the one it put for `T`.
pub(super) fn representation_by_key(
    snapshot: &SemanticSnapshot,
    ty: TypeId,
    path: &mut Vec<TypeId>,
    copy: &Representation<'_>,
) -> Option<HirType> {
    if keys_of(snapshot, ty).is_some() {
        representation_of_keys(snapshot, ty, path, copy)
    } else {
        representation_of_indexed(snapshot, ty, path, copy)
    }
}

/// `keyof T` in a copy: a string, where every key of the object it put for `T`
/// is one.
fn representation_of_keys(
    snapshot: &SemanticSnapshot,
    ty: TypeId,
    path: &mut Vec<TypeId>,
    copy: &Representation<'_>,
) -> Option<HirType> {
    let object = object_within(snapshot, keys_of(snapshot, ty)?, path, copy)?;
    let properties = properties_of(snapshot, object);
    (!properties.is_empty()
        && !snapshot.index_signatures.contains_key(&object)
        && properties.iter().all(|property| match &property.name {
            PropertyKey::Symbol(_) => false,
            name => name.public_name().is_none_or(|name| !is_a_number(name)),
        }))
    .then_some(HirType::Managed(ManagedType::String))
}

/// The types `T[K]` may be in a copy, and whether a field among them may be
/// missing.
pub(super) fn indexed_within(
    snapshot: &SemanticSnapshot,
    ty: TypeId,
    path: &mut Vec<TypeId>,
    copy: &Representation<'_>,
) -> Option<(Vec<TypeId>, bool)> {
    let TypeKind::IndexedAccess { object, index } = snapshot.types.get(ty.0 as usize)?.kind else {
        return None;
    };
    let object = object_within(snapshot, object, path, copy)?;
    let keys = closed_keys(snapshot, index, &mut |of| {
        object_within(snapshot, of, &mut Vec::new(), copy)
            .into_iter()
            .collect()
    })?;
    indexed_types(snapshot, object, &keys)
}

/// What holds a `T[K]` in a copy: what every field it may be is held in, with
/// room for a missing one.
fn representation_of_indexed(
    snapshot: &SemanticSnapshot,
    ty: TypeId,
    path: &mut Vec<TypeId>,
    copy: &Representation<'_>,
) -> Option<HirType> {
    let (fields, missing) = indexed_within(snapshot, ty, path, copy)?;
    let held = union_representation(snapshot, &fields, path, copy)?;
    let null = || {
        fields
            .iter()
            .any(|field| parts_within(snapshot, *field, Some(copy)).null)
    };
    let held = if missing && (null() || !held.is_managed()) {
        HirType::Erased
    } else {
        held
    };
    // One field's value converts to what holds any of them; a container of it
    // does not. A caller that knows the key has a `string[]` where this copy
    // has an array of tagged values, and neither can be read as the other.
    let within_another = path.iter().any(|outer| {
        !matches!(
            snapshot
                .types
                .get(outer.0 as usize)
                .map(|record| &record.kind),
            Some(
                TypeKind::IndexedAccess { .. }
                    | TypeKind::Union(_)
                    | TypeKind::Intersection(_)
                    | TypeKind::TypeParameter { .. }
            )
        )
    });
    let mut each_as_held = || {
        fields.iter().all(|field| {
            representation_within(snapshot, *field, path, copy).is_some_and(|field| field == held)
        })
    };
    (!within_another || each_as_held()).then_some(held)
}

/// The member an arm of a keyed access is lowering, which is what its node
/// names and is typed as until the arm ends.
#[derive(Debug, Clone)]
pub(super) struct Selected {
    pub(super) access: NodeId,
    pub(super) key: NodeId,
    pub(super) name: String,
    pub(super) ty: Option<TypeId>,
    /// Whether the member may be missing where its type does not say so.
    pub(super) optional: bool,
}

/// A keyed access whose key lists its names.
#[derive(Debug, Clone)]
pub(super) struct ClosedAccess {
    pub(super) at: NodeId,
    pub(super) receiver: NodeId,
    pub(super) key: NodeId,
    /// The object type the names are members of.
    face: TypeId,
    keys: Vec<ClosedKey>,
    /// The key arrives as a number, and `keys` are each written as one.
    numeric: bool,
}

/// What an arm of a keyed read answered: the name's position, and the block and
/// value it ended with.
struct Answer {
    position: usize,
    block: BlockId,
    value: ValueId,
}

impl FuncBuilder<'_> {
    /// The members an access may name: the one its key is, or every name the
    /// type of its key lists. `None` where only the run knows.
    pub(super) fn member_access_keys(&self, access: NodeId) -> Option<(NodeId, Vec<PropertyKey>)> {
        if let Some((receiver, key)) = self.member_access_key(access) {
            return Some((receiver, vec![key]));
        }
        let member = self.member_reference(access)?;
        let keys = self.closed_keys_at(member.key)?;
        Some((
            member.receiver,
            keys.into_iter()
                .map(|key| PropertyKey::Name(key.name))
                .collect(),
        ))
    }

    /// The member `at` is an access of, while an arm of it is lowered.
    pub(super) fn selected_at(&self, at: NodeId) -> Option<&Selected> {
        self.selected
            .as_ref()
            .filter(|selected| selected.access == at)
    }

    /// Whether what `owner` holds in a member of type `ty` is read the same by
    /// every type that names one of the fields `T[K]` may be: see
    /// [`representation_of_indexed`].
    pub(super) fn holds_alone(&self, owner: TypeId, ty: TypeId) -> bool {
        let indexed = |ty: TypeId| {
            matches!(
                self.snapshot
                    .types
                    .get(ty.0 as usize)
                    .map(|record| &record.kind),
                Some(TypeKind::IndexedAccess { .. })
            )
        };
        let mentioned = indexed(ty)
            || matches!(
                self.snapshot.types.get(ty.0 as usize).map(|record| &record.kind),
                Some(TypeKind::Union(members)) if members.iter().any(|member| indexed(*member))
            );
        !mentioned
            || representation_within(self.snapshot, ty, &mut vec![owner], &self.representation())
                .is_some()
    }

    fn closed_keys_at(&self, key: NodeId) -> Option<Vec<ClosedKey>> {
        let ty = *self.snapshot.node_types.get(&key)?;
        closed_keys(self.snapshot, ty, &mut |of| {
            self.object_types_a_value_may_be(of)
        })
    }

    pub(super) fn has_closed_keys_at(&self, key: NodeId) -> bool {
        self.closed_keys_at(key).is_some()
    }

    /// The keyed access `at` is, where its receiver has a fixed layout and the
    /// key's type lists its names. A key with one name is that name's own access
    /// ([`Self::names_a_property`]).
    pub(super) fn closed_access(&self, at: NodeId) -> Option<ClosedAccess> {
        let member = self.member_reference(at).filter(|member| member.indexed)?;
        if self.checked_expression_key(member.key).is_some() || self.holds_an_array(member.receiver)
        {
            return None;
        }
        let numeric = match self.type_of(member.key)? {
            HirType::Managed(ManagedType::String) => false,
            HirType::NUMBER => true,
            _ => return None,
        };
        let face = match self.type_of(member.receiver)? {
            HirType::Managed(ManagedType::Object(ty)) => ty,
            HirType::Erased => self
                .read_type(member.receiver)
                .filter(|ty| self.hierarchy.cast_faces.contains(ty))?,
            _ => return None,
        };
        if properties_of(self.snapshot, face).is_empty()
            || self.snapshot.index_signatures.contains_key(&face)
            || self.hierarchy.is_an_error(face)
            || self.hierarchy.names_an_error(face)
        {
            return None;
        }
        let keys = self.closed_keys_at(member.key)?;
        let written_as_numbers = keys.iter().all(|key| key.number.is_some());
        (!numeric || written_as_numbers).then_some(ClosedAccess {
            at,
            receiver: member.receiver,
            key: member.key,
            face,
            keys,
            numeric,
        })
    }

    /// `o[k]`, read. `wanted` is what its destination holds, where that is more
    /// than the checker's type for the read.
    pub(super) fn lower_closed_read(
        &mut self,
        access: &ClosedAccess,
        wanted: Option<HirType>,
    ) -> Result<ValueId, Diagnostic> {
        let (object, position) = self.locate_closed(access)?;
        self.read_closed(access, object, position, false, wanted)
    }

    /// The receiver and the key's position, evaluated as every element read
    /// evaluates them: the receiver, the key, then whether the receiver is
    /// there.
    pub(super) fn locate_closed(
        &mut self,
        access: &ClosedAccess,
    ) -> Result<(ValueId, ValueId), Diagnostic> {
        let (object, guard) = access::receiver(self, access.receiver)?;
        let key = self.lower_expression(access.key)?;
        if let Some(guard) = guard {
            let key = access::index_key(self, access.at, key);
            access::require(self, access.at, &guard, &key, false)?;
        }
        let position = self.position_of_key(access, key)?;
        self.stop_at_other_members(access, object, key, position)?;
        Ok((object, position))
    }

    /// [`Self::locate_closed`] on a receiver an optional link found present.
    pub(super) fn locate_closed_on(
        &mut self,
        access: &ClosedAccess,
        object: ValueId,
    ) -> Result<ValueId, Diagnostic> {
        let key = self.lower_expression(access.key)?;
        let position = self.position_of_key(access, key)?;
        self.stop_at_other_members(access, object, key, position)?;
        Ok(position)
    }

    /// Where the key is among the names, or -1.
    fn position_of_key(
        &mut self,
        access: &ClosedAccess,
        key: ValueId,
    ) -> Result<ValueId, Diagnostic> {
        if access.numeric {
            return self.position_of_number(access, key);
        }
        let key = self.as_string(access.key, key)?;
        let names = Arc::new(KeyNames::new(
            access.keys.iter().map(|key| key.name.as_str().into()),
        ));
        Ok(self.push(
            OpKind::KeyIndex { key, names },
            POSITION,
            self.origin(access.at),
        ))
    }

    /// The position of a key that is a number: the integer it is, compared with
    /// each name's. A number that is no such integer names nothing listed.
    fn position_of_number(
        &mut self,
        access: &ClosedAccess,
        key: ValueId,
    ) -> Result<ValueId, Diagnostic> {
        let origin = self.origin(access.at);
        let key = self.coerce(key, &HirType::NUMBER, access.key)?;
        let whole = self.push(
            OpKind::Unary {
                op: UnOp::ToInt32,
                operand: key,
            },
            POSITION,
            origin.clone(),
        );
        let back = self.push(OpKind::Convert(whole), HirType::NUMBER, origin.clone());
        let exact = self.push(
            OpKind::Binary {
                op: BinOp::Eq,
                lhs: back,
                rhs: key,
            },
            HirType::Bool,
            origin.clone(),
        );
        let found = self.new_block();
        let position = self.push_block_param(found, POSITION, origin.clone());
        let (ask, missing) = (self.new_block(), self.new_block());
        self.branch_empty(exact, ask, missing);
        self.switch_to(ask);
        for (at, key) in access.keys.iter().enumerate() {
            let is = self.compare_position(
                access.at,
                BinOp::Eq,
                whole,
                key.number.map_or(-1, i128::from),
            );
            let at = self.position_constant(access.at, i128::try_from(at).unwrap_or(-1));
            let next = self.new_block();
            self.terminate(Terminator::Branch {
                cond: is,
                then_target: found,
                then_args: vec![at],
                else_target: next,
                else_args: Vec::new(),
            });
            self.switch_to(next);
        }
        self.terminate(Terminator::Jump {
            target: missing,
            args: Vec::new(),
        });
        self.switch_to(missing);
        let none = self.position_constant(access.at, -1);
        self.terminate(Terminator::Jump {
            target: found,
            args: vec![none],
        });
        self.switch_to(found);
        Ok(position)
    }

    pub(super) fn position_constant(&mut self, at: NodeId, value: i128) -> ValueId {
        self.push(OpKind::ConstInt(value), POSITION, self.origin(at))
    }

    pub(super) fn compare_position(
        &mut self,
        at: NodeId,
        op: BinOp,
        position: ValueId,
        with: i128,
    ) -> ValueId {
        let with = self.position_constant(at, with);
        self.push(
            OpKind::Binary {
                op,
                lhs: position,
                rhs: with,
            },
            HirType::Bool,
            self.origin(at),
        )
    }

    /// Whether the key is one of the names.
    pub(super) fn names_a_closed_key(&mut self, at: NodeId, position: ValueId) -> ValueId {
        self.compare_position(at, BinOp::Ge, position, 0)
    }

    /// Stop where a key outside the list names a member the list leaves out:
    /// the object has a value there, and it is not `undefined`.
    fn stop_at_other_members(
        &mut self,
        access: &ClosedAccess,
        object: ValueId,
        key: ValueId,
        position: ValueId,
    ) -> Result<(), Diagnostic> {
        let others = self.other_members(access, object);
        if others.as_ref().is_some_and(Vec::is_empty) {
            return Ok(());
        }
        let missing = self.compare_position(access.at, BinOp::Lt, position, 0);
        let what = format!(
            "a computed key outside the names of its type, which may be another member of {}",
            super::describe(self.snapshot, access.face)
        );
        let Some(others) = others else {
            self.stop_when(access.at, missing, &what);
            return Ok(());
        };
        let (cold, settled) = (self.new_block(), self.new_block());
        self.branch_empty(missing, cold, settled);
        self.switch_to(cold);
        let key = self.as_string(access.key, key)?;
        let other = self.push(
            OpKind::KeyIndex {
                key,
                names: Arc::new(KeyNames::new(others)),
            },
            POSITION,
            self.origin(access.at),
        );
        let is = self.compare_position(access.at, BinOp::Ge, other, 0);
        self.stop_when(access.at, is, &what);
        self.terminate(Terminator::Jump {
            target: settled,
            args: Vec::new(),
        });
        self.switch_to(settled);
        Ok(())
    }

    /// The names outside the key's list that `object` may have a value under:
    /// other members of its type, and of the type it was made at or, where that
    /// is not known, of every type an object held as this one may have
    /// ([`super::held_members`]), a class's statics, and what `Object.prototype`
    /// supplies. `None` where any object may be behind the type, or one that
    /// does not say which members it was made without.
    fn other_members(&self, access: &ClosedAccess, object: ValueId) -> Option<Vec<JsText>> {
        if self.hierarchy.cast_faces.contains(&access.face) {
            return None;
        }
        let snapshot = self.snapshot;
        let held = self.held_members();
        let members = held.get()?;
        if members.may_lack_some(snapshot, access.face) {
            return None;
        }
        let mut owners = vec![access.face];
        match self.known_allocation(object) {
            Some(made) => owners.push(made),
            None => owners.extend(members.held_as(snapshot, access.face)),
        }
        let statics = self.statics_of(&owners);
        let mut names: std::collections::BTreeSet<&str> =
            statics.iter().map(String::as_str).collect();
        names.extend(
            owners
                .iter()
                .flat_map(|owner| properties_of(snapshot, *owner))
                .filter_map(|property| property.name.public_name()),
        );
        for name in OBJECT_PROTOTYPE_MEMBERS {
            names.insert(name);
        }
        // An error's type names no member of its own among the program's types.
        let an_error_has_what_it_requires = properties_of(snapshot, access.face)
            .iter()
            .filter(|property| !property.optional)
            .filter_map(|property| property.name.public_name())
            .all(|name| {
                super::error_keys::an_error_has(name) || OBJECT_PROTOTYPE_MEMBERS.contains(&name)
            });
        if an_error_has_what_it_requires {
            for name in super::error_keys::members_of_an_error() {
                names.insert(name);
            }
        }
        names.retain(|name| {
            !access.keys.iter().any(|key| key.name == *name)
                && (!access.numeric || is_a_number(name))
        });
        Some(names.into_iter().map(Into::into).collect())
    }

    /// The names of what the classes of `owners` and their bases declare `static`.
    fn statics_of(&self, owners: &[TypeId]) -> Vec<String> {
        let mut classes = rustc_hash::FxHashSet::default();
        owners
            .iter()
            .flat_map(|owner| self.settled_ancestors(*owner))
            .filter_map(|ty| self.class_declaration_at(ty))
            .filter(|class| classes.insert(*class))
            .flat_map(|class| self.children(class))
            .filter(|member| is_static_member(self.snapshot, *member))
            .filter_map(|member| self.member_name(member))
            .collect()
    }

    /// Lower `arm` as an access of the member at `position`.
    fn in_closed_arm<T>(
        &mut self,
        access: &ClosedAccess,
        position: usize,
        arm: impl FnOnce(&mut Self, &str) -> Result<T, Diagnostic>,
    ) -> Result<T, Diagnostic> {
        let name = access.keys[position].name.clone();
        let property =
            interfaces::property(self.snapshot, access.face, &name.as_str().into()).cloned();
        let selected = Selected {
            access: access.at,
            key: access.key,
            name: name.clone(),
            ty: property.as_ref().map(|property| property.ty),
            optional: property.is_some_and(|property| property.optional),
        };
        let outer = self.selected.replace(selected);
        let made = arm(self, &name);
        self.selected = outer;
        made
    }

    /// One arm per name, each lowered by `arm` in a block of its own, for a key
    /// known to be one of them. An arm that cannot be lowered stops by name when
    /// the key is its name; where none can, the access is refused.
    fn over_closed_keys<T>(
        &mut self,
        access: &ClosedAccess,
        position: ValueId,
        mut arm: impl FnMut(&mut Self, usize) -> Result<T, Diagnostic>,
    ) -> Result<Vec<(BlockId, usize, T)>, Diagnostic> {
        let mut made = Vec::with_capacity(access.keys.len());
        let mut refused = None;
        for at in 0..access.keys.len() {
            let next = (at + 1 < access.keys.len()).then(|| {
                let is = self.compare_position(
                    access.at,
                    BinOp::Eq,
                    position,
                    i128::try_from(at).unwrap_or(-1),
                );
                let (here, next) = (self.new_block(), self.new_block());
                self.branch_empty(is, here, next);
                self.switch_to(here);
                next
            });
            match arm(self, at) {
                Ok(_) if self.is_terminated() => {}
                Ok(answer) => made.push((self.current, at, answer)),
                Err(why) => {
                    self.stop_at_a_name(access, at, &why);
                    refused.get_or_insert(why);
                }
            }
            if let Some(next) = next {
                self.switch_to(next);
            }
        }
        match refused {
            Some(why) if made.is_empty() => Err(why),
            _ => Ok(made),
        }
    }

    fn stop_at_a_name(&mut self, access: &ClosedAccess, at: usize, why: &Diagnostic) {
        if !self.is_terminated() {
            let origin = self.origin(access.at);
            let what = format!(
                "a computed key that is `{}`: {}",
                access.keys[at].name, why.message
            );
            self.stop_by_name(&what, &origin);
        }
    }

    /// Read the field at `position`. `present` is true where the key is already
    /// known to be one of the names.
    pub(super) fn read_closed(
        &mut self,
        access: &ClosedAccess,
        object: ValueId,
        position: ValueId,
        present: bool,
        wanted: Option<HirType>,
    ) -> Result<ValueId, Diagnostic> {
        let missing = (!present).then(|| self.split_off_a_miss(access, position));
        let answers = self.closed_answers(access, object, position)?;
        self.join_closed(access, answers, missing, wanted)
    }

    /// `o[k](...)`: the function to call. A call reads no signature off the
    /// value, only that it is a function, so fields of different function types
    /// are one callee.
    pub(super) fn lower_closed_callee(
        &mut self,
        access: &ClosedAccess,
    ) -> Result<ValueId, Diagnostic> {
        let (object, position) = self.locate_closed(access)?;
        let missing = self.split_off_a_miss(access, position);
        let answers = self.closed_answers(access, object, position)?;
        let mut functions = answers.iter().map(|answer| {
            let ty = &self.values[answer.value.0 as usize].ty;
            matches!(ty, HirType::Managed(ManagedType::Object(face)) if self.is_a_signature(*face))
                .then(|| ty.clone())
        });
        let shared = functions.next().flatten();
        let shared = shared.filter(|_| functions.all(|ty| ty.is_some()));
        self.join_closed(access, answers, Some(missing), shared)
    }

    /// Go on where the key is one of the names, and answer the block it goes to
    /// where it is none.
    fn split_off_a_miss(&mut self, access: &ClosedAccess, position: ValueId) -> BlockId {
        let there = self.names_a_closed_key(access.at, position);
        let (here, missing) = (self.new_block(), self.new_block());
        self.branch_empty(there, here, missing);
        self.switch_to(here);
        missing
    }

    /// What each arm of a keyed read answers, for a key known to be a name.
    fn closed_answers(
        &mut self,
        access: &ClosedAccess,
        object: ValueId,
        position: ValueId,
    ) -> Result<Vec<Answer>, Diagnostic> {
        // A function read here and called at once is given the object.
        self.read_from.insert(access.at, object);
        let answers = self.over_closed_keys(access, position, |builder, at| {
            builder.in_closed_arm(access, at, |builder, name| {
                builder.member_of(access.at, object, name)
            })
        })?;
        Ok(answers
            .into_iter()
            .map(|(block, position, value)| Answer {
                position,
                block,
                value,
            })
            .collect())
    }

    /// The one value a keyed read answers, from its arms and, where a key may
    /// name nothing, from `missing`.
    fn join_closed(
        &mut self,
        access: &ClosedAccess,
        answers: Vec<Answer>,
        missing: Option<BlockId>,
        wanted: Option<HirType>,
    ) -> Result<ValueId, Diagnostic> {
        let ty = wanted
            .or_else(|| self.type_of(access.at))
            .filter(|ty| !matches!(ty, HirType::Void | HirType::Never))
            .unwrap_or_else(|| {
                let mut types = answers
                    .iter()
                    .map(|answer| &self.values[answer.value.0 as usize].ty);
                let first = types.next().cloned();
                first
                    .filter(|first| types.all(|ty| ty == first))
                    .unwrap_or(HirType::Erased)
            });
        let origin = self.origin(access.at);
        let join = self.new_block();
        let mut refused = None;
        let mut joined = 0usize;
        for answer in answers {
            self.switch_to(answer.block);
            match self.answer_as(access, &answer, &ty) {
                Ok(value) => {
                    joined += 1;
                    self.terminate(Terminator::Jump {
                        target: join,
                        args: vec![value],
                    });
                }
                Err(why) => {
                    self.stop_at_a_name(access, answer.position, &why);
                    refused.get_or_insert(why);
                }
            }
        }
        if joined == 0
            && let Some(why) = refused
        {
            return Err(why);
        }
        if let Some(missing) = missing {
            self.switch_to(missing);
            if self.has_room_for_undefined(access.at, &ty) {
                let undefined = self.push(OpKind::ConstUndefined, ty.clone(), origin.clone());
                self.terminate(Terminator::Jump {
                    target: join,
                    args: vec![undefined],
                });
            } else {
                let what = format!(
                    "a computed key outside the names of its type, read from {} as a value that \
                     cannot be `undefined`",
                    super::describe(self.snapshot, access.face)
                );
                self.stop_by_name(&what, &origin);
            }
        }
        let answer = self.push_block_param(join, ty, origin);
        self.switch_to(join);
        Ok(answer)
    }

    /// Whether a value of `ty` read at `at` has room for `undefined`.
    fn has_room_for_undefined(&self, at: NodeId, ty: &HirType) -> bool {
        *ty == HirType::Erased
            || matches!(ty, HirType::Managed(_))
                && self
                    .absences_of(at)
                    .is_some_and(|absent| absent == [tags::UNDEFINED])
    }

    /// Whether the read itself answers `undefined` for a key outside the names,
    /// so that nothing around it has to ask first.
    pub(super) fn closed_read_holds_undefined(&self, access: &ClosedAccess) -> bool {
        self.type_of(access.at)
            .is_none_or(|ty| self.has_room_for_undefined(access.at, &ty))
    }

    /// What one arm read, as the type the whole read has.
    fn answer_as(
        &mut self,
        access: &ClosedAccess,
        answer: &Answer,
        ty: &HirType,
    ) -> Result<ValueId, Diagnostic> {
        let value = answer.value;
        let have = self.values[value.0 as usize].ty.clone();
        if have == *ty {
            return Ok(value);
        }
        let numeric = |ty: &HirType| matches!(ty, HirType::Int { .. } | HirType::Float { .. });
        let object = |ty: &HirType| matches!(ty, HirType::Managed(ManagedType::Object(_)));
        match (&have, ty) {
            (_, HirType::Erased) => self.erase_answer(access, answer, &have),
            (HirType::Erased, _) => self.narrowed(access.at, value),
            _ if numeric(&have) && numeric(ty) || object(&have) && object(ty) => {
                self.coerce(value, ty, access.at)
            }
            _ => Err(self.unsupported(
                access.at,
                "a field of another type than the one this read was narrowed to",
            )),
        }
    }

    /// A field's value as a tagged one. What a null pointer means is said by the
    /// field's own type: the read's is every field's together.
    fn erase_answer(
        &mut self,
        access: &ClosedAccess,
        answer: &Answer,
        have: &HirType,
    ) -> Result<ValueId, Diagnostic> {
        let origin = self.origin(access.at);
        if *have == HirType::Void {
            return Ok(self.push(OpKind::ConstUndefined, HirType::Erased, origin));
        }
        if !erasable(have) {
            return Err(self.unsupported(
                access.at,
                "a field whose value has no tagged form beside fields of other types",
            ));
        }
        let name = access.keys[answer.position].name.as_str();
        let property = interfaces::property(self.snapshot, access.face, &name.into()).cloned();
        let (absent, slots) = property.map_or((Absent::Impossible, Absent::Impossible), |field| {
            let mut absent = self.absence_of_type(field.ty, have, false);
            if absent == Absent::Impossible && field.optional && tags::payload_is_a_reference(have)
            {
                absent = Absent::Undefined;
            }
            let null_slots = matches!(
                have,
                HirType::Managed(ManagedType::Array(element))
                    if matches!(**element, HirType::Managed(_))
            ) && self.null_only_element(field.ty);
            let slots = if null_slots {
                Absent::Null
            } else {
                Absent::Impossible
            };
            (absent, slots)
        });
        Ok(self.push(
            OpKind::Erase {
                value: answer.value,
                absent,
                slots,
            },
            HirType::Erased,
            origin,
        ))
    }

    /// The place `o[k]` names. The receiver and the key are evaluated here,
    /// once; each name's own place, a field or a setter, is what a read and a
    /// write of this one choose between.
    pub(super) fn closed_place(&mut self, access: ClosedAccess) -> Result<Place, Diagnostic> {
        let (object, guard) = access::receiver(self, access.receiver)?;
        let key = self.lower_expression(access.key)?;
        let named = access::index_key(self, access.at, key);
        let position = self.position_of_key(&access, key)?;
        let mut places = Vec::with_capacity(access.keys.len());
        for at in 0..access.keys.len() {
            places.push(self.in_closed_arm(&access, at, |builder, _| {
                builder.property_place_on(access.at, object, access.key)
            }));
        }
        if places.iter().all(Result::is_err) {
            return Err(places
                .into_iter()
                .find_map(Result::err)
                .unwrap_or_else(|| self.not_an_array(access.at)));
        }
        let place = Place::Closed {
            access: Arc::new(access),
            position,
            places: places.into(),
        };
        Ok(access::protect(place, guard, named))
    }

    /// What the fields of a keyed place hold, where every one holds the same.
    pub(super) fn closed_slot_type(
        &mut self,
        id: NodeId,
        places: &[Result<Place, Diagnostic>],
    ) -> Result<Option<HirType>, Diagnostic> {
        let mut shared = None;
        for place in places.iter().flatten() {
            let Some(ty) = self.slot_type(id, place)? else {
                return Ok(None);
            };
            if shared.get_or_insert_with(|| ty.clone()) != &ty {
                return Ok(None);
            }
        }
        Ok(shared)
    }

    /// Read a keyed place before writing it.
    pub(super) fn read_closed_place(
        &mut self,
        access: &ClosedAccess,
        position: ValueId,
        places: &[Result<Place, Diagnostic>],
    ) -> Result<ValueId, Diagnostic> {
        self.stop_at_a_write_outside(access, position);
        let answers = self
            .over_closed_keys(access, position, |builder, at| {
                let place = places[at].clone()?;
                builder.in_closed_arm(access, at, |builder, _| {
                    builder.read_place(access.at, &place)
                })
            })?
            .into_iter()
            .map(|(block, position, value)| Answer {
                position,
                block,
                value,
            })
            .collect();
        self.join_closed(access, answers, None, None)
    }

    /// Store into the field the key names. A key that names none would add a
    /// property, which a fixed layout has no room for.
    pub(super) fn write_closed_place(
        &mut self,
        id: NodeId,
        access: &ClosedAccess,
        position: ValueId,
        places: &[Result<Place, Diagnostic>],
        value: ValueId,
    ) -> Result<(), Diagnostic> {
        self.stop_at_a_write_outside(access, position);
        let ends = self.over_closed_keys(access, position, |builder, at| {
            let place = places[at].clone()?;
            builder.in_closed_arm(access, at, |builder, _| {
                let value = builder.for_a_field(access, &place, value)?;
                builder.write_place(id, &place, value)
            })
        })?;
        let join = self.new_block();
        for (block, _, ()) in ends {
            self.switch_to(block);
            self.terminate(Terminator::Jump {
                target: join,
                args: Vec::new(),
            });
        }
        self.switch_to(join);
        Ok(())
    }

    /// A value held as any of the fields, as the one `place` is.
    fn for_a_field(
        &mut self,
        access: &ClosedAccess,
        place: &Place,
        value: ValueId,
    ) -> Result<ValueId, Diagnostic> {
        if self.values[value.0 as usize].ty != HirType::Erased {
            return Ok(value);
        }
        let ty = self.selected_at(access.at).and_then(|field| field.ty);
        match (self.slot_type(access.at, place)?, ty) {
            (Some(want), Some(ty)) if !matches!(want, HirType::Erased | HirType::Void) => {
                let parts = self.parts_of(ty);
                let usage = PayloadUse::Field {
                    null: parts.null,
                    undefined: parts.undefined
                        || self
                            .selected_at(access.at)
                            .is_some_and(|field| field.optional),
                };
                read_payload(self, access.at, value, want, usage)
            }
            _ => Ok(value),
        }
    }

    fn stop_at_a_write_outside(&mut self, access: &ClosedAccess, position: ValueId) {
        let missing = self.split_off_a_miss(access, position);
        let here = std::mem::replace(&mut self.current, missing);
        let origin = self.origin(access.at);
        let what = format!(
            "a write to {} by a computed key outside the names of its type",
            super::describe(self.snapshot, access.face)
        );
        self.stop_by_name(&what, &origin);
        self.switch_to(here);
    }
}

/// Whether a member's name is one a number key can be.
fn is_a_number(name: &str) -> bool {
    name.parse::<f64>()
        .is_ok_and(|value| crate::number::to_js_string(value) == name)
}
