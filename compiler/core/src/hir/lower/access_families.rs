//! One source contract for every interface field's concrete supplies.
//!
//! A family is licensed only after every structural candidate can answer its
//! read and, where writable, its write. A stored value must be initialized or
//! have undefined-capable storage. Getter results retain their actual absence;
//! the narrower type an assertion names cannot remove null or undefined.

use std::{borrow::Cow, collections::BTreeMap};

use nts_semantic_schema::{SymbolId, VariableKind};
use rustc_hash::{FxHashMap, FxHashSet};

use super::{
    Absent, FuncBuilder, Hierarchy, HirType, MemberKind, NodeId, PropertyKey, PropertyRecord,
    Representation, Substitution, TypeId, TypeKind, absent_of_result, field_initialization,
    interfaces, result_crosses, slot_for, syntax,
};

#[derive(Debug, Clone, Copy)]
pub(super) struct Accessor {
    pub declaration: NodeId,
    pub owner: TypeId,
    pub symbol: u32,
}

struct Sources {
    ready: field_initialization::Ready,
    literals: BTreeMap<TypeId, Vec<NodeId>>,
    symbols: FxHashMap<NodeId, u32>,
}

impl Sources {
    fn collect(probe: &FuncBuilder<'_>, literals: BTreeMap<TypeId, Vec<NodeId>>) -> Self {
        Self {
            ready: field_initialization::Ready::collect(probe),
            literals,
            symbols: probe
                .snapshot
                .symbols
                .iter()
                .enumerate()
                .flat_map(|(at, symbol)| {
                    let at = u32::try_from(at).unwrap_or(u32::MAX);
                    symbol
                        .declarations
                        .iter()
                        .map(move |declaration| (*declaration, at))
                })
                .collect(),
        }
    }
}

#[derive(Debug, Clone)]
pub(super) enum Reader {
    Stored,
    Getter(Accessor),
    Undefined,
}

#[derive(Debug, Clone)]
pub(super) struct Supply {
    pub owner: TypeId,
    pub ty: HirType,
    pub absent: Absent,
    pub reader: Reader,
    pub setter: Option<Accessor>,
    pub write_ty: HirType,
}

#[derive(Debug, Clone)]
pub(super) struct Family {
    pub face: TypeId,
    pub member: super::PropertyKey,
    pub returns: HirType,
    pub writes: Option<HirType>,
    pub written_input: Option<crate::hir::native::Scalar>,
    /// None means an open erased value; Some carries the actual absence tags.
    pub absences: Option<Vec<u32>>,
    /// A schema type is reusable only when all concrete suppliers agree.
    pub read_type: Option<TypeId>,
    pub supplies: Vec<Supply>,
    /// User code and changed read representations must be visible to source
    /// lowering, before handlers and static typeof/absence answers are chosen.
    pub eager: bool,
    /// Whether `returns` is erased for nothing but the `undefined` an unset
    /// field of a supplier starts as, so that a read is of the face's type as
    /// that field's own is ([`unset_fields`](super::unset_fields)).
    pub claimed: bool,
}

impl Family {
    pub(super) fn symbols(&self) -> impl Iterator<Item = u32> + '_ {
        self.supplies.iter().flat_map(|supply| {
            let getter = if let Reader::Getter(accessor) = supply.reader {
                Some(accessor.symbol)
            } else {
                None
            };
            getter
                .into_iter()
                .chain(supply.setter.map(|accessor| accessor.symbol))
        })
    }

    pub(super) fn key(&self, writes: bool) -> super::MemberKey {
        if writes {
            super::MemberKey::set(self.member.clone())
        } else {
            super::MemberKey::get(self.member.clone())
        }
    }

    pub(super) fn accessors_for(&self, writes: bool) -> Vec<NodeId> {
        self.supplies
            .iter()
            .filter_map(|supply| {
                if writes {
                    supply.setter.map(|accessor| accessor.declaration)
                } else if let Reader::Getter(accessor) = supply.reader {
                    Some(accessor.declaration)
                } else {
                    None
                }
            })
            .collect()
    }
    /// Every accessor a read or write through this family may run, with the symbol
    /// [`Throwing`](super::Throwing) answers for it -- for asking which of them a
    /// raising body needs a copy of: only those that can raise.
    pub(super) fn accessor_records(&self) -> impl Iterator<Item = Accessor> + '_ {
        self.supplies.iter().flat_map(|supply| {
            let getter = if let Reader::Getter(accessor) = supply.reader {
                Some(accessor)
            } else {
                None
            };
            getter.into_iter().chain(supply.setter)
        })
    }

    /// Naming and lowering consult the same concrete accessor declarations.
    /// Stored-field helpers cannot raise into a TypeScript handler.
    pub(super) fn accessors(&self) -> Vec<NodeId> {
        let mut declarations = Vec::new();
        for supply in &self.supplies {
            if let Reader::Getter(accessor) = supply.reader {
                declarations.push(accessor.declaration);
            }
            declarations.extend(supply.setter.map(|accessor| accessor.declaration));
        }
        declarations.sort_unstable();
        declarations.dedup();
        declarations
    }
}

/// Source copies use the recovered concrete receiver's property contract;
/// an unresolved face uses the complete family, never its narrower assertion.
pub(super) enum Read<'a> {
    Family(&'a Family),
    Property(&'a PropertyRecord),
}

impl Read<'_> {
    pub(super) fn representation(&self, probe: &FuncBuilder<'_>) -> Option<HirType> {
        match self {
            Self::Family(family) => Some(family.returns.clone()),
            Self::Property(property) => probe.represent(property.ty),
        }
    }
    pub(super) fn schema(&self) -> Option<TypeId> {
        match self {
            Self::Family(family) => family.read_type,
            Self::Property(property) => Some(property.ty),
        }
    }
    pub(super) fn absences(&self, probe: &FuncBuilder<'_>) -> Option<Vec<u32>> {
        match self {
            Self::Family(family) => family.absences.clone(),
            Self::Property(property) => type_absences(probe, property.ty),
        }
    }
}

/// One spelling for the selector's fallback and a backend's failed view cast.
pub(super) fn cast_field_failure(
    hierarchy: &Hierarchy,
    face: TypeId,
    member: &super::PropertyKey,
) -> String {
    let face = &hierarchy.cast_descriptions[&face];
    format!(
        "the field `{member}` read through structural cast {face} on an object whose layout supplies no accessor for it"
    )
}

impl FuncBuilder<'_> {
    /// A storage refusal does not turn a resolved own-data access into an
    /// accessor call. This is consulted only by the isolated cut replay.
    pub(super) fn cut_data_property(&self, face: TypeId, key: &super::PropertyKey) -> bool {
        self.hierarchy
            .access_families
            .data_before_layout
            .contains(&(face, key.clone()))
            && !self.cut_data_can_dispatch(face, key)
    }

    /// Opaque effects need the actual receiver's own data, irrespective of
    /// whether that data can be laid out by a backend.
    pub(super) fn region_own_data(&self, receiver: NodeId, key: &PropertyKey) -> bool {
        let receiver = self.through_assertions(receiver);
        if self.kind_of(receiver) == Some(syntax::OBJECT_LITERAL_EXPRESSION) {
            return closed_data_literal(self, receiver) && own_literal_data(self, receiver, key);
        }
        let Some(class) = self.enclosing_class(receiver) else {
            return false;
        };
        *self
            .module
            .cut_data_storage
            .borrow_mut()
            .entry((receiver, key.clone()))
            .or_insert_with(|| {
                OwnDataSuppliers::new(self, class, key)
                    .prove(receiver)
                    .is_some()
            })
    }

    /// A const alias still holds the family's complete tagged result. Its
    /// consumer decides whether to keep the tag or read a checked payload.
    /// Actual checker narrowing keeps `narrowed`'s existing proof path.
    pub(super) fn cast_family_alias_result(
        &mut self,
        at: NodeId,
        value: super::ValueId,
    ) -> Result<super::ValueId, nts_diagnostics::Diagnostic> {
        if self.hierarchy.cast_faces.is_empty()
            || self.kind_of(at) != Some(syntax::IDENTIFIER)
            || self.values[value.0 as usize].ty != HirType::Erased
        {
            return Ok(value);
        }
        let Some(Read::Family(family)) = self.actual_field_read(at) else {
            return Ok(value);
        };
        let face = family.face;
        if !self.hierarchy.cast_faces.contains(&face) {
            return Ok(value);
        }
        let member = family.member.clone();
        self.cast_family_result(at, value, face, &member)
    }

    /// A cast supplies no object proof for membership. Reject other tags by
    /// name until `in` has a catchable `TypeError` path of its own.
    pub(super) fn require_cast_membership_object(
        &mut self,
        at: NodeId,
        value: super::ValueId,
        face: TypeId,
        key: &str,
    ) {
        use super::{BinOp, ManagedType, OpKind, Terminator};
        let origin = self.origin(at);
        // An assertion provides no object proof. Keep the tag until this
        // branch; JavaScript throws for non-objects, which remains a named
        // stop until membership has a catchable TypeError path.
        let integer = HirType::Int {
            bits: 32,
            signed: false,
        };
        let tag = self.push(OpKind::TagOf { value }, integer.clone(), origin.clone());
        let object_tag = self.push(
            OpKind::ConstInt(i128::from(super::super::tags::OBJECT)),
            integer,
            origin.clone(),
        );
        let managed = self.push(
            OpKind::Binary {
                op: BinOp::Eq,
                lhs: tag,
                rhs: object_tag,
            },
            HirType::Bool,
            origin.clone(),
        );
        let present = self.new_block();
        let absent = self.new_block();
        self.terminate(Terminator::Branch {
            cond: managed,
            then_target: present,
            then_args: Vec::new(),
            else_target: absent,
            else_args: Vec::new(),
        });
        self.switch_to(absent);
        let name = &self.hierarchy.cast_descriptions[&face];
        let message = self.push(
            OpKind::ConstString(format!("property membership for `{key}` through structural cast {name} on a non-object, whose TypeError this compiler does not yet lower").into()),
            HirType::Managed(ManagedType::String),
            origin.clone(),
        );
        self.runtime_call("nts_refused", vec![message], HirType::Void, origin.clone());
        self.terminate(Terminator::Unreachable);
        self.switch_to(present);
    }

    /// A record supplies membership through its own key lookup. Other kinds
    /// continue only when core planned a structural owner or a native answer.
    pub(super) fn begin_cast_record_membership(
        &mut self,
        at: NodeId,
        value: super::ValueId,
        face: TypeId,
        key: &str,
        brand: bool,
    ) -> (super::BlockId, super::ValueId) {
        use super::{Absent, BinOp, ManagedType, OpKind, Terminator};
        let origin = self.origin(at);
        let integer = HirType::Int {
            bits: 32,
            signed: true,
        };
        let text = self.push(
            OpKind::ConstString(key.into()),
            HirType::Managed(ManagedType::String),
            origin.clone(),
        );
        let key_value = self.erased(text, Absent::Impossible, &origin);
        let membership = self.call_runtime(
            "nts_table_membership",
            vec![value, key_value],
            integer.clone(),
            &origin,
        );
        let zero = self.push(OpKind::ConstInt(0), integer, origin.clone());
        let is_record = self.push(
            OpKind::Binary {
                op: BinOp::Ge,
                lhs: membership,
                rhs: zero,
            },
            HirType::Bool,
            origin.clone(),
        );
        let record = self.new_block();
        let structural = self.new_block();
        let merge = self.new_block();
        let result = self.push_block_param(merge, HirType::Bool, origin.clone());
        self.terminate(Terminator::Branch {
            cond: is_record,
            then_target: record,
            then_args: Vec::new(),
            else_target: structural,
            else_args: Vec::new(),
        });
        self.switch_to(record);
        let present = if brand {
            self.push(OpKind::ConstBool(false), HirType::Bool, origin.clone())
        } else {
            self.push(
                OpKind::Binary {
                    op: BinOp::Ne,
                    lhs: membership,
                    rhs: zero,
                },
                HirType::Bool,
                origin.clone(),
            )
        };
        self.terminate(Terminator::Jump {
            target: merge,
            args: vec![present],
        });
        self.switch_to(structural);
        self.require_planned_cast_membership(at, value, face, key);
        (merge, result)
    }

    fn require_planned_cast_membership(
        &mut self,
        at: NodeId,
        value: super::ValueId,
        face: TypeId,
        key: &str,
    ) {
        use super::{ClassTest, ManagedType, OpKind, Terminator};
        let origin = self.origin(at);
        let mut owners = self.hierarchy.access_families.structural_owners(self, face);
        owners.sort_unstable();
        owners.dedup();
        let mut planned = if owners.is_empty() {
            self.push(OpKind::ConstBool(false), HirType::Bool, origin.clone())
        } else {
            self.push(
                OpKind::InstanceOf {
                    value,
                    classes: owners,
                    test: ClassTest::Class,
                },
                HirType::Bool,
                origin.clone(),
            )
        };
        for native in Self::natives_declaring(key) {
            let test = self.native_test(*native, value, &origin);
            planned = self.bool_join(test, planned, true, &origin);
        }
        let known = self.new_block();
        let unknown = self.new_block();
        self.terminate(Terminator::Branch {
            cond: planned,
            then_target: known,
            then_args: Vec::new(),
            else_target: unknown,
            else_args: Vec::new(),
        });
        self.switch_to(unknown);
        let name = &self.hierarchy.cast_descriptions[&face];
        let message = self.push(OpKind::ConstString(format!("property membership for `{key}` through structural cast {name} on an object whose layout supplies no membership plan").into()), HirType::Managed(ManagedType::String), origin.clone());
        self.runtime_call("nts_refused", vec![message], HirType::Void, origin);
        self.terminate(Terminator::Unreachable);
        self.switch_to(known);
    }

    /// Recover the semantic face independently of its erased value storage.
    pub(super) fn erased_cast_face(&self, at: NodeId, value: super::ValueId) -> Option<TypeId> {
        if self.values[value.0 as usize].ty != HirType::Erased {
            return None;
        }
        let face = self
            .member_access_key(at)
            .and_then(|(receiver, _)| self.read_type(receiver))
            .or_else(|| self.field_access_family(at).map(|family| family.face))?;
        self.hierarchy.cast_faces.contains(&face).then_some(face)
    }

    pub(super) fn erased_cast_field_read(
        &mut self,
        at: NodeId,
        value: super::ValueId,
        member: &super::PropertyKey,
    ) -> Result<Option<super::ValueId>, nts_diagnostics::Diagnostic> {
        let Some(face) = self.erased_cast_face(at, value) else {
            return Ok(None);
        };
        self.interface_field_read(at, value, face, member)
    }

    /// A known allocation has its own concrete layout. Other receivers need
    /// the whole-program own-shape proof, independently of field dispatch.
    pub(super) fn known_allocation(&self, mut value: super::ValueId) -> Option<TypeId> {
        for _ in 0..32 {
            match &self.values[value.0 as usize].kind {
                super::OpKind::ObjectNew { .. } => {
                    let HirType::Managed(super::ManagedType::Object(owner)) =
                        self.values[value.0 as usize].ty
                    else {
                        return None;
                    };
                    return Some(owner);
                }
                super::OpKind::Convert(source) => value = *source,
                _ => return None,
            }
        }
        None
    }

    pub(super) fn interface_field_read(
        &mut self,
        at: NodeId,
        object: super::ValueId,
        face: TypeId,
        member: &super::PropertyKey,
    ) -> Result<Option<super::ValueId>, nts_diagnostics::Diagnostic> {
        // This object was allocated with exactly this storage. A wider
        // family's erased ABI says nothing about the value in its own slot.
        // Other owners still need dispatch: a conversion alone proves no
        // relationship between their field positions.
        if self.known_allocation(object) == Some(face) {
            return Ok(None);
        }
        if self.projected_callable(face, member).is_some() {
            return Err(self.unsupported(at, "reading a method-backed callable property as a function value; its identity and unbound receiver are not represented"));
        }
        if self.hierarchy.cast_faces.contains(&face)
            && self.hierarchy.access_families.get(face, member).is_none()
        {
            return Err(self.unsupported(at, &format!(
                "an unlicensed field `{member}` read through a structural cast of an erased value as {}",
                self.hierarchy.cast_descriptions[&face]
            )));
        }
        let Some(family) = self
            .hierarchy
            .access_families
            .get(face, member)
            .filter(|family| family.eager)
        else {
            return Ok(None);
        };
        let ty = family.returns.clone();
        let callee = self
            .accessor_callee(at, face, member, super::MethodAccessor::Get)?
            .ok_or_else(|| self.unsupported(at, "an unlicensed interface field read"))?;
        if self.values[object.0 as usize].ty == HirType::Erased {
            self.layout_of(at, face)?;
            let read = self.read_erased_cast_field(at, object, face, member, callee);
            return self.cast_family_result(at, read, face, member).map(Some);
        }
        let read = self.push_an_accessor_call(at, callee, vec![object], ty, self.origin(at));
        // Dispatch chooses the concrete supplier, while the source node's
        // checked narrowing chooses the payload to read. actual_field_read
        // keeps this erased when a supplier's real absence contradicts it.
        if self.hierarchy.cast_faces.contains(&face) {
            self.cast_family_result(at, read, face, member).map(Some)
        } else {
            self.narrowed_field(at, read).map(Some)
        }
    }

    fn cast_family_result(
        &mut self,
        at: NodeId,
        read: super::ValueId,
        face: TypeId,
        member: &super::PropertyKey,
    ) -> Result<super::ValueId, nts_diagnostics::Diagnostic> {
        // A const alias stores the complete result. Each later use chooses
        // its own consumer, including aliases of that alias.
        if self.cast_family_alias_initializer(at) {
            return Ok(read);
        }
        // A pattern's node has the binding's post-default type. Its property
        // keeps undefined until defaulted_when has made that decision.
        if !matches!(
            self.kind_of(at),
            Some(
                syntax::PROPERTY_ACCESS_EXPRESSION
                    | syntax::ELEMENT_ACCESS_EXPRESSION
                    | syntax::IDENTIFIER
            )
        ) {
            return Ok(read);
        }
        super::claimed_reads::family_read(self, at, read, face, member)
    }

    fn cast_family_alias_initializer(&self, mut at: NodeId) -> bool {
        for _ in 0..32 {
            let Some(parent) = self.syntactic_parent(at) else {
                return false;
            };
            match self.kind_of(parent) {
                Some(
                    syntax::PARENTHESIZED_EXPRESSION
                    | syntax::AS_EXPRESSION
                    | syntax::TYPE_ASSERTION_EXPRESSION
                    | syntax::NON_NULL_EXPRESSION
                    | syntax::SATISFIES_EXPRESSION,
                ) => at = parent,
                Some(syntax::VARIABLE_DECLARATION) => {
                    return self.declaration_kind(parent)
                        == nts_semantic_schema::VariableKind::Const
                        && self.child_slots::<4>(parent).is_some_and(|parts| {
                            parts[3] == Some(at)
                                && parts[0].is_some_and(|name| {
                                    self.kind_of(name) == Some(syntax::IDENTIFIER)
                                })
                        });
                }
                _ => return false,
            }
        }
        false
    }

    /// A transient selector view is licensed only by the managed object tag.
    /// No source-level cast-face slot, argument or return loses its tag.
    fn read_erased_cast_field(
        &mut self,
        at: NodeId,
        object: super::ValueId,
        face: TypeId,
        member: &super::PropertyKey,
        callee: super::Callee,
    ) -> super::ValueId {
        use super::{BinOp, ManagedType, OpKind, Terminator};
        let origin = self.origin(at);
        let integer = HirType::Int {
            bits: 32,
            signed: false,
        };
        let tag = self.push(
            OpKind::TagOf { value: object },
            integer.clone(),
            origin.clone(),
        );
        let object_tag = self.push(
            OpKind::ConstInt(i128::from(super::super::tags::OBJECT)),
            integer,
            origin.clone(),
        );
        let managed = self.push(
            OpKind::Binary {
                op: BinOp::Eq,
                lhs: tag,
                rhs: object_tag,
            },
            HirType::Bool,
            origin.clone(),
        );
        let present = self.new_block();
        let other = self.new_block();
        let merge = self.new_block();
        let result = self.push_block_param(merge, HirType::Erased, origin.clone());
        self.terminate(Terminator::Branch {
            cond: managed,
            then_target: present,
            then_args: Vec::new(),
            else_target: other,
            else_args: Vec::new(),
        });
        self.switch_to(present);
        let receiver = self.push(
            OpKind::Unerase {
                value: object,
                failure: Some(cast_field_failure(self.hierarchy, face, member)),
                licence: crate::hir::Licence::Proved,
                slots: crate::hir::Absent::Impossible,
            },
            HirType::Managed(ManagedType::Object(face)),
            origin.clone(),
        );
        let read =
            self.push_an_accessor_call(at, callee, vec![receiver], HirType::Erased, origin.clone());
        self.terminate(Terminator::Jump {
            target: merge,
            args: vec![read],
        });
        self.switch_to(other);
        self.read_primitive_cast_field(at, face, tag, member, merge);
        self.switch_to(merge);
        result
    }

    /// Primitive values with no property of this name answer undefined. Other
    /// kinds keep the named stop until their native property contract is known.
    fn read_primitive_cast_field(
        &mut self,
        at: NodeId,
        face: TypeId,
        tag: super::ValueId,
        member: &super::PropertyKey,
        merge: super::BlockId,
    ) {
        use super::{BinOp, OpKind, Terminator};
        let origin = self.origin(at);
        let missing = self.new_block();
        if !member.public_name().is_some_and(|name| {
            super::property_keys::OBJECT_PROTOTYPE_MEMBERS.contains(&name)
                || matches!(name, "toFixed" | "toExponential" | "toPrecision")
        }) {
            for allowed in [
                super::super::tags::NUMBER,
                super::super::tags::BOOLEAN,
                super::super::tags::BIGINT,
            ] {
                let next = self.new_block();
                let wanted = self.push(
                    OpKind::ConstInt(i128::from(allowed)),
                    self.values[tag.0 as usize].ty.clone(),
                    origin.clone(),
                );
                let matches = self.push(
                    OpKind::Binary {
                        op: BinOp::Eq,
                        lhs: tag,
                        rhs: wanted,
                    },
                    HirType::Bool,
                    origin.clone(),
                );
                self.terminate(Terminator::Branch {
                    cond: matches,
                    then_target: missing,
                    then_args: Vec::new(),
                    else_target: next,
                    else_args: Vec::new(),
                });
                self.switch_to(next);
            }
        }
        let name = &self.hierarchy.cast_descriptions[&face];
        let message = self.push(OpKind::ConstString(format!("the field `{member}` read through structural cast {name} on a value whose kind supplies no accessor for it").into()), HirType::Managed(super::ManagedType::String), origin.clone());
        self.runtime_call("nts_refused", vec![message], HirType::Void, origin.clone());
        self.terminate(Terminator::Unreachable);
        self.switch_to(missing);
        let undefined = self.push(OpKind::ConstUndefined, HirType::Erased, origin);
        self.terminate(Terminator::Jump {
            target: merge,
            args: vec![undefined],
        });
    }

    pub(super) fn interface_field_place(
        &mut self,
        at: NodeId,
        object: super::ValueId,
        face: TypeId,
        member: &super::PropertyKey,
    ) -> Result<Option<super::Place>, nts_diagnostics::Diagnostic> {
        if self.projected_callable(face, member).is_some()
            && self.known_allocation(object) != Some(face)
        {
            return Err(self.unsupported(
                at,
                "writing a method-backed callable property without concrete storage",
            ));
        }
        // A cast is no evidence that the object has storage for this field.
        // Refuse before even an unlicensed family can fall back to FieldSet.
        if self.hierarchy.cast_faces.contains(&face) {
            return Err(self.unsupported(
                at,
                &format!(
                    "a field `{member}` write through a structural cast of an erased value as {}",
                    self.hierarchy.cast_descriptions[&face]
                ),
            ));
        }
        let Some(family) = self
            .hierarchy
            .access_families
            .get(face, member)
            .filter(|family| family.eager)
        else {
            return Ok(None);
        };
        let wants = family
            .writes
            .clone()
            .ok_or_else(|| self.unsupported(at, "assigning to a readonly interface field"))?;
        let callee = self
            .accessor_callee(at, face, member, super::MethodAccessor::Set)?
            .ok_or_else(|| self.unsupported(at, "an unlicensed interface field write"))?;
        let getter = self.accessor_callee(at, face, member, super::MethodAccessor::Get)?;
        Ok(Some(super::Place::Setter {
            object: Some(object),
            callee,
            getter,
            wants: Some(wants),
            at,
        }))
    }

    pub(super) fn field_access_family(&self, at: NodeId) -> Option<&Family> {
        self.hierarchy
            .access_families
            .at(at)
            .find(|family| {
                self.substitution
                    .instances()
                    .any(|(_, instance)| instance == family.face)
            })
            .or_else(|| self.hierarchy.access_families.at(at).next())
    }

    pub(super) fn actual_field_read(&self, at: NodeId) -> Option<Read<'_>> {
        if self.hierarchy.access_families.licensed.is_empty() {
            return None;
        }
        let at = self.field_read_site(at)?;
        if self.kind_of(at) == Some(syntax::BINDING_ELEMENT) {
            return self
                .field_access_family(at)
                .filter(|family| family.eager)
                .map(Read::Family);
        }
        let (receiver, member) = self.member_access_key(at)?;
        let face = self.snapshot.node_types.get(&receiver).copied()?;
        let face = self.substitution.instance_of(face).unwrap_or(face);
        if let Some(HirType::Managed(super::ManagedType::Object(actual))) =
            self.bound_type(receiver)
            && actual != face
            // An interface binding is its storage contract, not evidence of
            // a concrete supplier. Keep the checker's narrowed face instead.
            && !self.hierarchy.is_field_face(actual)
        {
            // A source copy reads this concrete storage directly. Its declared
            // field type describes the stored ABI; the source node still
            // licenses checked narrowing of the payload, just as on a class
            // read without a family. Getters keep their actual result contract:
            // assignment or assertion cannot remove an absence they return.
            return interfaces::property(self.snapshot, actual, &member)
                .filter(|property| property.kind != MemberKind::Field)
                .map(Read::Property);
        }
        self.hierarchy
            .access_families
            .get(face, &member)
            .filter(|family| family.eager)
            .map(Read::Family)
    }

    /// Whether the checker's narrowing of a read the family keeps erased is a
    /// fact about the value it reads.
    ///
    /// A family is erased when its suppliers disagree, and keeping the read
    /// erased is right where the node's type is the face's *declaration*: a
    /// cast can put a supplier behind a face whose type it does not keep
    /// (`assertedRead`, a getter returning `null` behind `boolean`). It is
    /// wrong where the checker narrowed the read past the declaration by a
    /// test this program ran: `typeof named.displayName === "string"` made the
    /// read a `string`, and holding it erased refused `return
    /// named.displayName` once a class held the field as a `string`
    /// (`tests/refusals/a-narrowed-read-of-an-unknown-field-a-class-holds-as-a-string`).
    ///
    /// **Stored suppliers only.** A stored field reads back what the test read,
    /// which is the trust a class field's narrowed read already takes; a getter
    /// runs again and answers what it answers (see `read_type`). And the read
    /// itself, not an assertion around it: `x as string` is the program's
    /// claim, not its check.
    ///
    /// And where only an unset field's `undefined` erased the read, the
    /// declaration is the claim to keep.
    pub(super) fn narrowing_holds(&self, at: NodeId, read: &Read<'_>) -> bool {
        let Read::Family(family) = read else {
            return false;
        };
        if family.claimed {
            return true;
        }
        // An arm of a keyed read is one member; the checker's type is every
        // member's together, which narrows none of them.
        if self.selected_at(at).is_some() {
            return false;
        }
        if !matches!(
            self.kind_of(at),
            Some(
                syntax::PROPERTY_ACCESS_EXPRESSION
                    | syntax::ELEMENT_ACCESS_EXPRESSION
                    | syntax::IDENTIFIER
            )
        ) || !family
            .supplies
            .iter()
            .all(|supply| matches!(supply.reader, Reader::Stored | Reader::Undefined))
        {
            return false;
        }
        let (Some(narrowed), Some(declared)) = (
            self.snapshot.node_types.get(&at).copied(),
            interfaces::property(self.snapshot, family.face, &family.member),
        ) else {
            return false;
        };
        read_members(self, narrowed, false) != read_members(self, declared.ty, declared.optional)
    }

    fn field_read_site(&self, mut at: NodeId) -> Option<NodeId> {
        for _ in 0..32 {
            if self.member_access_key(at).is_some() {
                return Some(at);
            }
            if matches!(
                self.kind_of(at),
                Some(
                    syntax::PARENTHESIZED_EXPRESSION
                        | syntax::AS_EXPRESSION
                        | syntax::TYPE_ASSERTION_EXPRESSION
                        | syntax::NON_NULL_EXPRESSION
                        | syntax::SATISFIES_EXPRESSION
                )
            ) {
                at = self
                    .children(at)
                    .into_iter()
                    .find(|child| !syntax::is_type_node(self.kind_of(*child).unwrap_or(0)))?;
                continue;
            }
            if self.kind_of(at) != Some(syntax::IDENTIFIER) {
                return None;
            }
            let symbol = self.node(at).symbol?;
            let declaration = *self
                .snapshot
                .symbols
                .get(symbol.0 as usize)?
                .declarations
                .first()?;
            if !matches!(
                self.kind_of(declaration),
                Some(syntax::VARIABLE_DECLARATION | syntax::BINDING_ELEMENT)
            ) {
                return None;
            }
            let list = self.ancestor(declaration, syntax::VARIABLE_DECLARATION_LIST)?;
            if nts_semantic_schema::VariableKind::from_flags(self.node(list).flags)
                != nts_semantic_schema::VariableKind::Const
            {
                return None;
            }
            if self.kind_of(declaration) == Some(syntax::BINDING_ELEMENT) {
                if self.child_slots::<4>(declaration)?[3].is_some() {
                    return None; // A default changes the read's possible values.
                }
                return Some(declaration);
            }
            at = self.child_slots::<4>(declaration)?[3]?;
        }
        None
    }
}

#[derive(Debug, Clone, Default)]
pub(super) struct Families {
    pub licensed: Vec<Family>,
    pub callable:
        BTreeMap<(TypeId, super::PropertyKey), std::sync::Arc<super::callable_fields::Contract>>,
    data_before_layout: FxHashSet<(TypeId, super::PropertyKey)>,
    pub declined: BTreeMap<(TypeId, super::PropertyKey), &'static str>,
    by_member: FxHashMap<TypeId, BTreeMap<super::PropertyKey, usize>>,
    by_site: FxHashMap<NodeId, Vec<usize>>,
    transports: FxHashSet<(TypeId, TypeId)>,
    transport_faces: FxHashSet<TypeId>,
    spread_safe: FxHashSet<TypeId>,
    flow: super::access_family_flow::Bound,
    owners: Owners,
    behind: AccessorsBehind,
}

/// The accessors a member of a type may run in an object the type only
/// describes: an interface's property is one class's field and another's getter.
/// Kept where some class or literal of the program has an accessor.
#[derive(Debug, Clone, Default)]
struct AccessorsBehind(FxHashMap<(TypeId, super::PropertyKey), Vec<u32>>);

impl AccessorsBehind {
    fn collect(
        probe: &FuncBuilder<'_>,
        hierarchy: &Hierarchy,
        flow: &super::access_family_flow::Bound,
        owners: &Owners,
    ) -> Self {
        let symbol_of = |property: &PropertyRecord| {
            hierarchy
                .accessor_symbols
                .get(&property.declaration?)
                .copied()
        };
        let supplies: Vec<(TypeId, Vec<(&PropertyRecord, u32)>)> = owners
            .all
            .iter()
            .filter_map(|owner| {
                let accessors: Vec<_> = properties(probe, *owner)?
                    .iter()
                    .filter_map(|property| Some((property, symbol_of(property)?)))
                    .collect();
                (!accessors.is_empty()).then_some((*owner, accessors))
            })
            .collect();
        let mut behind: FxHashMap<_, Vec<u32>> = FxHashMap::default();
        for (owner, accessors) in &supplies {
            for face in flow.reached_by(*owner).filter(|face| face != owner) {
                let Some(wanted) = properties(probe, face) else {
                    continue;
                };
                if !fits_the_face(probe, hierarchy, face, *owner, wanted) {
                    continue;
                }
                for (property, symbol) in accessors {
                    // A subclass's override joins its base's accessor in the
                    // throw analysis (`overriding_methods`).
                    let Some(declared) = wanted.iter().find(|it| it.name == property.name) else {
                        continue;
                    };
                    if symbol_of(declared).is_some() && hierarchy.descends_from(*owner, face) {
                        continue;
                    }
                    let symbols = behind.entry((face, property.name.clone())).or_default();
                    if !symbols.contains(symbol) {
                        symbols.push(*symbol);
                    }
                }
            }
        }
        Self(behind)
    }
}

impl Families {
    /// The accessors `member` of `face` may run in the objects held there.
    pub(super) fn accessors_behind(&self, face: TypeId, member: &super::PropertyKey) -> &[u32] {
        if self.behind.0.is_empty() {
            return &[];
        }
        self.behind
            .0
            .get(&(face, member.clone()))
            .map_or(&[], Vec::as_slice)
    }

    /// The owners the source flow proves reach `face`, in no particular order.
    pub(super) fn reaching(&self, face: TypeId) -> impl Iterator<Item = TypeId> + '_ {
        self.flow.reaching(face)
    }

    pub(super) fn changes_transport(&self, face: TypeId) -> bool {
        self.transport_faces.contains(&face)
    }
    /// Licensing a layout's own fields does not change how its existing
    /// objects reach that layout. Keep the original record-copy path when
    /// the complete family contains only that exact source storage.
    fn changed_transport_faces(&self) -> FxHashSet<TypeId> {
        self.transports
            .iter()
            .filter_map(|(owner, face)| (owner != face).then_some(*face))
            .collect()
    }
    pub(super) fn permits_spread(&self, face: TypeId) -> bool {
        self.spread_safe.contains(&face)
    }
    pub(super) fn at(&self, site: NodeId) -> impl Iterator<Item = &Family> {
        self.by_site
            .get(&site)
            .into_iter()
            .flatten()
            .filter_map(|index| self.licensed.get(*index))
    }
    /// The object types whose shape fits `face` and that the source flow
    /// proves reach it -- what a value of a structural type can hold once it
    /// has been erased into a union, where no conversion asked for a prefix.
    ///
    /// **Flowing, not merely fitting.** Every `{ done, value }` in a program
    /// fits `ReadableStreamReadResult`'s arms, and an iterator result laid
    /// out `{ value, done }` elsewhere made `done` look mixed and refused a
    /// read nothing unrelated reaches. A conversion into a union reaches each
    /// arm in the flow, so the owner a union really holds is here.
    pub(super) fn structural_owners(&self, probe: &FuncBuilder<'_>, face: TypeId) -> Vec<TypeId> {
        let Some(wanted) = properties(probe, face) else {
            return Vec::new();
        };
        let wanted = planning_properties(probe.hierarchy, face, wanted);
        self.owners
            .candidates(&wanted)
            .into_iter()
            .filter(|owner| {
                self.flow.reaches(*owner, face)
                    && fits_the_face(probe, probe.hierarchy, face, *owner, &wanted)
            })
            .collect()
    }
    pub(super) fn carries(&self, owner: TypeId, face: TypeId) -> bool {
        self.transports.contains(&(owner, face))
    }

    pub(super) fn projects_method(&self, owner: TypeId, member: &super::MemberKey) -> bool {
        self.callable.values().any(|contract| {
            contract
                .methods
                .iter()
                .any(|(root, key)| *root == owner && key == member)
        })
    }
    /// The owners other than itself that a value of `face` may hold through a
    /// licensed view, in type order so a refusal naming one is deterministic.
    pub(super) fn carried_by(&self, face: TypeId) -> Vec<TypeId> {
        let mut owners: Vec<_> = self
            .transports
            .iter()
            .filter(|(owner, at)| *at == face && *owner != face)
            .map(|(owner, _)| *owner)
            .collect();
        owners.sort_unstable();
        owners
    }
    pub(super) fn for_key(&self, face: TypeId, key: &super::MemberKey) -> Option<(&Family, bool)> {
        let writes = match key.accessor {
            super::MethodAccessor::Method => return None,
            super::MethodAccessor::Get => false,
            super::MethodAccessor::Set => true,
        };
        self.get(face, &key.key).map(|family| (family, writes))
    }

    pub(super) fn number_slots(&self, hierarchy: &mut Hierarchy) {
        for family in &self.licensed {
            for writes in [false, true] {
                if writes && family.writes.is_none() {
                    continue;
                }
                // A key `number_slots` already gave the face keeps that slot:
                // every reader resolves a family's entry by this key.
                hierarchy.slot((family.face, family.key(writes), false));
            }
        }
    }

    #[expect(
        clippy::too_many_lines,
        reason = "constructs the family plans and their transport and site indexes together"
    )]
    pub(super) fn collect(probe: &mut FuncBuilder<'_>, hierarchy: &Hierarchy) -> Self {
        let sites = super::access_family_sites::collect(probe, hierarchy);
        let mut used = used_members(&sites);
        // Every program's objects, whether or not it reads a field through an
        // interface: a union of interfaces is read without one, and its arms
        // can hold any of them (`Self::structural_owners`).
        let literals = literal_owners(probe);
        let owners = Owners::collect(probe, hierarchy, &literals);
        // Asked of an interface whose field is read, of a union's arm, and of
        // whatever storage a backend gives a face: every type is answered.
        let flow =
            super::access_family_flow::Bound::collect(probe, hierarchy, &owners.all, &literals);
        let behind = AccessorsBehind::collect(probe, hierarchy, &flow, &owners);
        let before_read = add_supplied_callables(probe, hierarchy, &flow, &mut used);
        if used.is_empty() {
            return Self {
                flow,
                owners,
                behind,
                ..Self::default()
            };
        }
        let sources = Sources::collect(probe, literals);
        let mut result = Self {
            flow,
            behind,
            ..Self::default()
        };
        for (face, members) in used {
            let Some(properties) = properties(probe, face) else {
                continue;
            };
            let properties = planning_properties(hierarchy, face, properties);
            let missing_layout = properties
                .iter()
                .any(|field| field.kind.is_stored() && property_storage(probe, field).is_none());
            // A spread copies the own properties of whatever object is there,
            // and any object of the face's shape can be: the proof decides
            // which owners license the family, not which shapes a spread sees.
            let structural: Vec<_> = owners
                .candidates(&properties)
                .into_iter()
                .filter(|owner| fits_the_face(probe, hierarchy, face, *owner, &properties))
                .collect();
            let candidates: Vec<_> = structural
                .iter()
                .copied()
                .filter(|owner| result.flow.permits(*owner, face))
                .collect();
            if !structural.is_empty()
                && structural.iter().all(|owner| {
                    owns_the_same_shape(probe, *owner, face, &properties, &sources.literals)
                })
            {
                result.spread_safe.insert(face);
            }
            for member in members {
                let Some(wanted) = properties.iter().find(|property| property.name == member)
                else {
                    continue;
                };
                // Both the field a layout cannot hold and its siblings can
                // still resolve to their own literal data. Check each supplier's
                // actual member syntax: a contextual field type can hide a
                // getter in the object literal.
                if missing_layout
                    && wanted.kind.is_stored()
                    && !hierarchy.cast_faces.contains(&face)
                    && !candidates.is_empty()
                    && candidates.iter().all(|owner| {
                        sources.literals.get(owner).is_some_and(|literals| {
                            !literals.is_empty()
                                && literals
                                    .iter()
                                    .all(|&literal| own_literal_data(probe, literal, &member))
                        }) && interfaces::property(probe.snapshot, *owner, &member)
                            .is_some_and(|property| property.kind.is_stored())
                    })
                {
                    result.data_before_layout.insert((face, member.clone()));
                }
                if before_read.contains(&(face, member.clone())) {
                    if let Some(contract) =
                        callable_contract(probe, hierarchy, &sources, face, wanted, &candidates)
                    {
                        result
                            .callable
                            .insert((face, member), std::sync::Arc::new(contract));
                    }
                    continue;
                }
                match family(probe, hierarchy, &sources, face, wanted, &candidates) {
                    Ok(family) => {
                        result
                            .by_member
                            .entry(face)
                            .or_default()
                            .insert(member, result.licensed.len());
                        result.licensed.push(family);
                    }
                    Err(reason) => {
                        if let Some(contract) =
                            callable_contract(probe, hierarchy, &sources, face, wanted, &candidates)
                        {
                            result
                                .callable
                                .insert((face, member), std::sync::Arc::new(contract));
                        } else {
                            result.declined.insert((face, member), reason);
                        }
                    }
                }
            }
        }
        // A declined data member still blocks the entire view. Do not change
        // dispatch for methods belonging only to such an unavailable view.
        result
            .callable
            .retain(|(face, _), _| !result.declined.keys().any(|(declined, _)| declined == face));
        result.record_transports(hierarchy);
        for (site, reads) in sites {
            let families: Vec<_> = reads
                .iter()
                .filter_map(|(face, member)| result.by_member.get(face)?.get(member).copied())
                .collect();
            if !families.is_empty() {
                result.by_site.insert(site, families);
            }
        }
        result.transport_faces = result.changed_transport_faces();
        result.owners = owners;
        result
    }

    /// The coercions the licensed families authorize: each supply into its
    /// face, unless some member of that face was declined.
    fn record_transports(&mut self, hierarchy: &Hierarchy) {
        let mut transports = Vec::new();
        for family in &self.licensed {
            if self.declined.keys().any(|(face, _)| *face == family.face) {
                continue;
            }
            transports.extend(
                family
                    .supplies
                    .iter()
                    .filter(|supply| {
                        // Field licensing cannot authorize transport into an
                        // incomplete method table. Method-value faces retain
                        // their independent legacy classification until D.
                        hierarchy
                            .declares
                            .get(&hierarchy.declared_face(family.face))
                            .is_none_or(Vec::is_empty)
                            || hierarchy.descends_from(supply.owner, family.face)
                    })
                    .map(|supply| (supply.owner, family.face)),
            );
        }
        for contract in self.callable.values() {
            if self.declined.keys().any(|(face, _)| *face == contract.face) {
                continue;
            }
            transports.extend(
                contract
                    .suppliers
                    .iter()
                    .filter(|supply| {
                        hierarchy
                            .declares
                            .get(&hierarchy.declared_face(contract.face))
                            .is_none_or(Vec::is_empty)
                            || hierarchy.descends_from(supply.owner, contract.face)
                    })
                    .map(|supply| (supply.owner, contract.face)),
            );
        }
        self.transports.extend(transports);
    }

    pub(super) fn get(&self, face: TypeId, member: &super::PropertyKey) -> Option<&Family> {
        self.by_member
            .get(&face)
            .and_then(|members| members.get(member))
            .and_then(|at| self.licensed.get(*at))
    }
}

/// Transport can precede any read of an optional callback. Only a member an
/// actual source supplies as a method needs this additional calls-only plan.
fn add_supplied_callables(
    probe: &FuncBuilder<'_>,
    hierarchy: &Hierarchy,
    flow: &super::access_family_flow::Bound,
    used: &mut BTreeMap<TypeId, Vec<super::PropertyKey>>,
) -> FxHashSet<(TypeId, super::PropertyKey)> {
    let mut before_read = FxHashSet::default();
    for face in hierarchy
        .faces
        .iter()
        .chain(hierarchy.face_instances.keys())
    {
        if flow.reaching(*face).next().is_none() {
            continue;
        }
        let Some(properties) = properties(probe, *face) else {
            continue;
        };
        for property in properties {
            if property.optional
                && property.kind == MemberKind::Field
                && super::callable_fields::signature(probe.snapshot, property.ty).is_some()
                && flow.reaching(*face).any(|owner| {
                    interfaces::property(probe.snapshot, owner, &property.name)
                        .is_some_and(|provided| provided.kind == MemberKind::Method)
                })
            {
                let members = used.entry(*face).or_default();
                if !members.contains(&property.name) {
                    members.push(property.name.clone());
                    before_read.insert((*face, property.name.clone()));
                }
            }
        }
    }
    before_read
}

fn callable_contract(
    probe: &FuncBuilder<'_>,
    hierarchy: &Hierarchy,
    sources: &Sources,
    face: TypeId,
    wanted: &PropertyRecord,
    candidates: &[TypeId],
) -> Option<super::callable_fields::Contract> {
    use super::callable_fields::{Contract, Kind, SUPPLIER_BUDGET, Supplier, signature};
    if !wanted.optional
        || wanted.kind != MemberKind::Field
        || signature(probe.snapshot, wanted.ty).is_none()
        || candidates.is_empty()
        || candidates.len() > SUPPLIER_BUDGET
        || hierarchy.cast_faces.contains(&face)
    {
        return None;
    }
    let mut supplies = Vec::new();
    let mut methods = Vec::new();
    let mut read_only = wanted.clone();
    read_only.readonly = true;
    for owner in candidates {
        let kind = match interfaces::property(probe.snapshot, *owner, &wanted.name) {
            None => Kind::Missing,
            Some(found) => {
                if signature(probe.snapshot, found.ty).is_none()
                    || !interfaces::candidate(probe, found, wanted)
                {
                    return None;
                }
                match found.kind {
                    MemberKind::Method => {
                        let declaration = found.declaration?;
                        // A single source body supplies this signature. An
                        // overload's first callable type is not necessarily
                        // its implementation ABI, and foreign declarations
                        // supply no body here.
                        if !probe
                            .children(declaration)
                            .iter()
                            .any(|node| probe.kind_of(*node) == Some(syntax::BLOCK))
                            || probe
                                .snapshot
                                .symbols
                                .get(*sources.symbols.get(&declaration)? as usize)?
                                .declarations
                                .len()
                                != 1
                        {
                            return None;
                        }
                        let key = super::MemberKey::method(wanted.name.clone());
                        let root = hierarchy.root_declaring(*owner, &key)?;
                        methods.push((root, key));
                        Kind::Method(signature(probe.snapshot, found.ty)?)
                    }
                    MemberKind::Field => {
                        if !matches!(
                            supply(probe, hierarchy, sources, *owner, &read_only)
                                .ok()?
                                .reader,
                            Reader::Stored
                        ) {
                            return None;
                        }
                        Kind::Stored
                    }
                    MemberKind::Accessor(_) => return None,
                }
            }
        };
        supplies.push(Supplier {
            owner: *owner,
            kind,
        });
    }
    if methods.is_empty() {
        return None;
    }
    // A subclass's own callback can shadow its base's prototype method.
    // Test the most derived concrete suppliers first.
    let depth = |owner: TypeId| {
        let mut at = owner;
        for depth in 0..super::callable_fields::SUPPLIER_BUDGET {
            let Some(parent) = hierarchy.base.get(&at) else {
                return Some(depth);
            };
            at = *parent;
        }
        None
    };
    // An exhausted or cyclic ancestry cannot establish the dispatch order.
    // Decline the contract rather than treating a partial depth as exact.
    let depths: FxHashMap<_, _> = supplies
        .iter()
        .map(|supply| Some((supply.owner, depth(supply.owner)?)))
        .collect::<Option<_>>()?;
    supplies.sort_by_key(|supply| (std::cmp::Reverse(depths[&supply.owner]), supply.owner.0));
    methods.sort_unstable();
    methods.dedup();
    Some(Contract {
        face,
        member: wanted.name.clone(),
        suppliers: supplies,
        methods,
    })
}

/// Declaration-only layouts reserve rows under the same candidate contract
/// as concrete owners. A missing optional member does not authorize rows for
/// a face whose required members the declaration cannot supply.
pub(super) fn reserves(probe: &FuncBuilder<'_>, owner: TypeId, face: TypeId) -> bool {
    properties(probe, face).is_some_and(|properties| {
        let properties = planning_properties(probe.hierarchy, face, properties);
        candidate_satisfies(
            probe,
            probe.hierarchy,
            &probe.hierarchy.access_families.flow,
            face,
            owner,
            &properties,
        )
    })
}

/// An assertion proves neither presence nor writable storage. Normalize its
/// contract before owner selection as well as supply and reservation checks;
/// declared interfaces retain every required member and write contract.
fn planning_properties<'a>(
    hierarchy: &Hierarchy,
    face: TypeId,
    properties: &'a [PropertyRecord],
) -> Cow<'a, [PropertyRecord]> {
    if !hierarchy.cast_faces.contains(&face) {
        return Cow::Borrowed(properties);
    }
    Cow::Owned(
        properties
            .iter()
            .cloned()
            .map(|mut property| {
                property.readonly = true;
                property.optional = true;
                property
            })
            .collect(),
    )
}

fn candidate_satisfies(
    probe: &FuncBuilder<'_>,
    hierarchy: &Hierarchy,
    flow: &super::access_family_flow::Bound,
    face: TypeId,
    owner: TypeId,
    properties: &[PropertyRecord],
) -> bool {
    flow.permits(owner, face) && fits_the_face(probe, hierarchy, face, owner, properties)
}

/// Whether an owner's members can stand where the face's are read: its shape
/// alone, independent of whether the supplier bound saw it arrive.
fn fits_the_face(
    probe: &FuncBuilder<'_>,
    hierarchy: &Hierarchy,
    face: TypeId,
    owner: TypeId,
    properties: &[PropertyRecord],
) -> bool {
    // Owners::candidates intersects these required names for concrete owners;
    // declaration-only reservations must observe the same membership rule.
    // An optional member cannot satisfy a required one either.
    if properties.iter().any(|wanted| {
        !wanted.optional
            && interfaces::property(probe.snapshot, owner, &wanted.name)
                .is_none_or(|found| found.optional)
    }) {
        return false;
    }
    // The method planner excludes provably disjoint signatures too. Unknown
    // or bivariant supplies remain candidates.
    properties.iter().all(|wanted| {
        !hierarchy
            .declares
            .get(&hierarchy.declared_face(face))
            .is_some_and(|methods| methods.contains(&super::MemberKey::method(wanted.name.clone())))
            || interfaces::property(probe.snapshot, owner, &wanted.name)
                .is_none_or(|found| interfaces::candidate(probe, found, wanted))
    })
}

/// Intersect required members, starting with the rarest. Optional-only faces
/// still admit every owner; their missing properties need undefined readers.
#[derive(Debug, Clone, Default)]
struct Owners {
    all: Vec<TypeId>,
    by_member: FxHashMap<super::PropertyKey, FxHashSet<TypeId>>,
}

impl Owners {
    fn collect(
        probe: &FuncBuilder<'_>,
        hierarchy: &Hierarchy,
        literals: &BTreeMap<TypeId, Vec<NodeId>>,
    ) -> Self {
        let mut all: Vec<_> = hierarchy
            .declares
            .keys()
            .copied()
            .filter(|owner| !hierarchy.faces.contains(owner))
            .collect();
        all.extend(literals.keys().copied());
        all.sort_unstable();
        all.dedup();
        let mut by_member: FxHashMap<super::PropertyKey, FxHashSet<TypeId>> = FxHashMap::default();
        for owner in &all {
            for property in properties(probe, *owner).into_iter().flatten() {
                by_member
                    .entry(property.name.clone())
                    .or_default()
                    .insert(*owner);
            }
        }
        Self { all, by_member }
    }

    fn candidates(&self, wanted: &[PropertyRecord]) -> Vec<TypeId> {
        let required: Vec<_> = wanted
            .iter()
            .filter(|property| !property.optional)
            .map(|property| self.by_member.get(&property.name))
            .collect();
        if required.iter().any(Option::is_none) {
            return Vec::new();
        }
        let mut sets: Vec<_> = required.into_iter().flatten().collect();
        sets.sort_unstable_by_key(|set| set.len());
        let Some(first) = sets.first() else {
            return self.all.clone();
        };
        let mut candidates: Vec<_> = first
            .iter()
            .copied()
            .filter(|owner| sets.iter().skip(1).all(|set| set.contains(owner)))
            .collect();
        candidates.sort_unstable();
        candidates
    }
}

fn properties<'a>(probe: &'a FuncBuilder<'_>, owner: TypeId) -> Option<&'a [PropertyRecord]> {
    match &probe.snapshot.types.get(owner.0 as usize)?.kind {
        TypeKind::Object { properties } => Some(properties),
        #[expect(
            clippy::match_same_arms,
            reason = "keep audited semantic type variants explicit"
        )]
        TypeKind::NonPrimitive | TypeKind::UniqueSymbol => None,
        _ => None,
    }
}

/// A static spread is legal only where every concrete supply has exactly the
/// same own fields in the same order and representation. In particular a
/// prototype getter is not read by object spread. Dynamic own-property
/// reflection is independent of field-access dispatch and stays a named stop.
fn owns_the_same_shape(
    probe: &FuncBuilder<'_>,
    owner: TypeId,
    face: TypeId,
    wanted: &[PropertyRecord],
    literals: &BTreeMap<TypeId, Vec<NodeId>>,
) -> bool {
    if literals.get(&owner).is_some_and(|allocations| {
        allocations
            .iter()
            .any(|literal| !literal_own_shape(probe, *literal, face, wanted))
    }) {
        return false;
    }
    if probe
        .snapshot
        .base_types
        .get(&owner)
        .is_some_and(|bases| !bases.is_empty())
    {
        return false;
    }
    let Some(found) = properties(probe, owner) else {
        return false;
    };
    let stored: Vec<_> = found
        .iter()
        .filter(|property| property.kind == MemberKind::Field)
        .collect();
    let wanted: Vec<_> = wanted
        .iter()
        .filter(|property| property.kind != MemberKind::Method)
        .collect();
    stored.len() == wanted.len()
        && stored.iter().zip(wanted).all(|(mine, wanted)| {
            mine.name == wanted.name
                && mine
                    .declaration
                    .is_none_or(|at| probe.kind_of(at) != Some(syntax::PARAMETER))
                && !mine.optional
                && !wanted.optional
                && property_storage(probe, mine) == property_storage(probe, wanted)
                && property_absences(probe, mine) == property_absences(probe, wanted)
        })
}

/// A contextual type can omit an extra own method or conceal differing literal
/// insertion orders. Check every allocation, rather than trusting that type.
fn literal_own_shape(
    probe: &FuncBuilder<'_>,
    literal: NodeId,
    face: TypeId,
    wanted: &[PropertyRecord],
) -> bool {
    let names: Option<Vec<Vec<super::PropertyKey>>> = probe
        .children(literal)
        .into_iter()
        .map(|property| {
            if probe.kind_of(property) == Some(syntax::SPREAD_ASSIGNMENT) {
                let source = *probe.children(property).first()?;
                // A same-shape copy preserves this permission. Its source is
                // checked by spread_into against the same complete supply set.
                return (probe.snapshot.node_types.get(&source) == Some(&face)).then(|| {
                    wanted
                        .iter()
                        .filter(|field| field.kind == MemberKind::Field)
                        .map(|field| field.name.clone())
                        .collect()
                });
            }
            if !matches!(
                probe.kind_of(property),
                Some(syntax::PROPERTY_ASSIGNMENT | syntax::SHORTHAND_PROPERTY_ASSIGNMENT)
            ) {
                return None;
            }
            probe
                .children(property)
                .first()
                .and_then(|name| probe.property_key(*name))
                .map(|name| vec![name])
        })
        .collect();
    let Some(names) = names else {
        return false;
    };
    let names: Vec<_> = names.into_iter().flatten().collect();
    let fields: Vec<_> = wanted
        .iter()
        .filter(|property| property.kind == MemberKind::Field)
        .collect();
    names.len() == fields.len()
        && names
            .iter()
            .zip(fields)
            .all(|(name, field)| *name == field.name)
}

fn used_members(
    sites: &BTreeMap<NodeId, Vec<(TypeId, super::PropertyKey)>>,
) -> BTreeMap<TypeId, Vec<super::PropertyKey>> {
    let mut used: BTreeMap<TypeId, Vec<super::PropertyKey>> = BTreeMap::new();
    for reads in sites.values() {
        for (face, member) in reads {
            used.entry(*face).or_default().push(member.clone());
        }
    }
    for members in used.values_mut() {
        members.sort();
        members.dedup();
    }
    used
}

fn literal_owners(probe: &mut FuncBuilder<'_>) -> BTreeMap<TypeId, Vec<NodeId>> {
    let mut owners: BTreeMap<TypeId, Vec<NodeId>> = BTreeMap::new();
    for index in 0..probe.snapshot.nodes.len() {
        if probe.snapshot.nodes[index].kind
            != super::NodeKind::Syntax(syntax::OBJECT_LITERAL_EXPRESSION)
        {
            continue;
        }
        let Ok(index) = u32::try_from(index) else {
            continue;
        };
        let literal = NodeId(index);
        if let Some(owner) = probe.literal_member_owner(literal) {
            owners.entry(owner).or_default().push(literal);
        }
    }
    owners
}

/// Require the selected key to be supplied by a literal's own data, for
/// every reaching allocation. A computed key, spread or prototype can
/// replace that supply, so leave those on the ordinary route.
fn own_literal_data(probe: &FuncBuilder<'_>, literal: NodeId, key: &super::PropertyKey) -> bool {
    let mut supplied = false;
    for member in probe.children(literal) {
        let Some(member_key) = probe.member_key(member) else {
            return false;
        };
        if member_key.is_name("__proto__") {
            return false;
        }
        if member_key == *key {
            supplied = matches!(
                probe.kind_of(member),
                Some(syntax::PROPERTY_ASSIGNMENT | syntax::SHORTHAND_PROPERTY_ASSIGNMENT)
            );
        }
    }
    supplied
}

fn closed_data_literal(probe: &FuncBuilder<'_>, literal: NodeId) -> bool {
    probe.children(literal).into_iter().all(|member| {
        matches!(
            probe.kind_of(member),
            Some(syntax::PROPERTY_ASSIGNMENT | syntax::SHORTHAND_PROPERTY_ASSIGNMENT)
        ) && probe
            .name_node(member)
            .is_some_and(|name| probe.kind_of(name) != Some(syntax::COMPUTED_PROPERTY_NAME))
    })
}

fn decorated(probe: &FuncBuilder<'_>, node: NodeId) -> bool {
    probe
        .children(node)
        .into_iter()
        .any(|child| probe.kind_of(child) == Some(syntax::DECORATOR))
}

/// Follow producers back to literal allocations and all their uses forward.
/// Private fields and locals can transport these objects. Following an own
/// property joins its payload to the same group, so even cyclic chains must
/// prove every producer, every receiver use and every accessed key.
struct OwnDataSuppliers<'a, 's> {
    probe: &'a FuncBuilder<'s>,
    class: NodeId,
    sources: Vec<NodeId>,
    uses: Vec<NodeId>,
    seen_sources: FxHashSet<NodeId>,
    seen_uses: FxHashSet<NodeId>,
    bindings: FxHashSet<SymbolId>,
    private_methods: FxHashSet<NodeId>,
    private_fields: FxHashSet<NodeId>,
    literals: FxHashSet<NodeId>,
    accesses: FxHashMap<NodeId, PropertyKey>,
    keys: FxHashSet<PropertyKey>,
    links: FxHashSet<PropertyKey>,
}

impl<'a, 's> OwnDataSuppliers<'a, 's> {
    fn new(probe: &'a FuncBuilder<'s>, class: NodeId, key: &PropertyKey) -> Self {
        Self {
            probe,
            class,
            sources: Vec::new(),
            uses: Vec::new(),
            seen_sources: FxHashSet::default(),
            seen_uses: FxHashSet::default(),
            bindings: FxHashSet::default(),
            private_methods: FxHashSet::default(),
            private_fields: FxHashSet::default(),
            literals: FxHashSet::default(),
            accesses: FxHashMap::default(),
            keys: [key.clone()].into_iter().collect(),
            links: FxHashSet::default(),
        }
    }

    fn prove(mut self, receiver: NodeId) -> Option<()> {
        self.sources.push(receiver);
        loop {
            if let Some(at) = self.sources.pop() {
                if self.seen_sources.insert(at) {
                    self.source(at)?;
                }
            } else if let Some(at) = self.uses.pop() {
                if self.seen_uses.insert(at) {
                    self.usage(at)?;
                }
            } else {
                break;
            }
        }
        if self.literals.is_empty()
            || self.literals.iter().any(|&literal| {
                self.keys
                    .iter()
                    .any(|key| !own_literal_data(self.probe, literal, key))
            })
        {
            return None;
        }
        self.no_hidden_uses()
    }

    fn source(&mut self, at: NodeId) -> Option<()> {
        let probe = self.probe;
        let source = probe.through_assertions(at);
        if probe.kind_of(source) == Some(syntax::NULL_KEYWORD)
            || probe.is_the_undefined_literal(source)
        {
            return Some(());
        }
        self.uses.push(source);
        match probe.kind_of(source)? {
            syntax::OBJECT_LITERAL_EXPRESSION => {
                if !closed_data_literal(probe, source) {
                    return None;
                }
                self.literals.insert(source);
                for key in &self.links {
                    self.sources.push(literal_link(probe, source, key)?);
                }
            }
            syntax::IDENTIFIER => self.binding(probe.node(source).symbol?)?,
            syntax::PROPERTY_ACCESS_EXPRESSION | syntax::ELEMENT_ACCESS_EXPRESSION => {
                self.storage(source)?;
            }
            _ => return None,
        }
        Some(())
    }

    fn binding(&mut self, symbol: SymbolId) -> Option<()> {
        if !self.bindings.insert(symbol) {
            return Some(());
        }
        let probe = self.probe;
        let [declaration] = probe.snapshot.symbols.get(symbol.0 as usize)?.declarations[..] else {
            return None;
        };
        let name = probe.name_node(declaration)?;
        if probe.node(name).symbol != Some(symbol)
            || probe.kind_of(name) != Some(syntax::IDENTIFIER)
            || probe.enclosing_class(declaration) != Some(self.class)
        {
            return None;
        }
        let parameter = probe.kind_of(declaration) == Some(syntax::PARAMETER);
        if parameter {
            self.private_arguments(declaration)?;
        } else {
            let list = probe.syntactic_parent(declaration)?;
            if probe.kind_of(declaration) != Some(syntax::VARIABLE_DECLARATION)
                || probe.kind_of(probe.syntactic_parent(list)?) != Some(syntax::VARIABLE_STATEMENT)
                || !matches!(
                    probe.variable_kind(declaration),
                    Some(VariableKind::Const | VariableKind::Let | VariableKind::Var)
                )
                || super::closed_calls::enclosing_function(probe, declaration).is_none()
            {
                return None;
            }
            self.sources.extend(probe.child_slots::<4>(declaration)?[3]);
        }
        for &reference in probe.snapshot.mentions_of(symbol) {
            if reference == name {
                continue;
            }
            track_supplier_use(
                probe,
                reference,
                !parameter,
                &mut self.sources,
                &mut self.uses,
            )?;
        }
        Some(())
    }

    fn private_arguments(&mut self, parameter: NodeId) -> Option<()> {
        let probe = self.probe;
        let method = probe.syntactic_parent(parameter)?;
        let name = probe.name_node(method)?;
        let params = private_value_parameters(probe, method)?;
        let position = params.iter().position(|&at| at == parameter)?;
        if probe.kind_of(method) != Some(syntax::METHOD_DECLARATION)
            || probe.kind_of(name) != Some(syntax::PRIVATE_IDENTIFIER)
            || decorated(probe, method)
            || probe.default_of(parameter).is_some()
            || probe.children(parameter).into_iter().any(|child| {
                matches!(
                    probe.kind_of(child),
                    Some(syntax::DOT_DOT_DOT_TOKEN | syntax::QUESTION_TOKEN)
                )
            })
        {
            return None;
        }
        let symbol = probe.node(name).symbol?;
        if probe
            .snapshot
            .symbols
            .get(symbol.0 as usize)?
            .declarations
            .as_slice()
            != [method]
        {
            return None;
        }
        let mut found = false;
        for &reference in probe.snapshot.mentions_of(symbol) {
            if reference == name || reference == method {
                continue;
            }
            let member = private_reference(probe, reference)?;
            if probe.enclosing_class(member.access) != Some(self.class) {
                return None;
            }
            let call = probe.invocation(probe.syntactic_parent(member.access)?)?;
            if call.callee != member.access
                || probe.kind_of(call.id) != Some(syntax::CALL_EXPRESSION)
                || call.optional
                || member.optional
            {
                return None;
            }
            let arguments = call.arguments(probe);
            if arguments
                .iter()
                .any(|&at| probe.kind_of(at) == Some(syntax::SPREAD_ELEMENT))
            {
                return None;
            }
            let argument = *arguments.get(position)?;
            // A closed caller can pass a literal, or a const whose origin is
            // a literal. The forward walk checks every use of that allocation.
            if probe.kind_of(probe.region_value_source(argument)?)
                != Some(syntax::OBJECT_LITERAL_EXPRESSION)
            {
                return None;
            }
            found = true;
            self.sources.push(argument);
        }
        if found {
            self.private_methods.insert(method);
        }
        found.then_some(())
    }

    fn storage(&mut self, at: NodeId) -> Option<()> {
        let probe = self.probe;
        let member = probe.member_reference(at)?;
        if probe.kind_of(member.key) == Some(syntax::PRIVATE_IDENTIFIER) {
            let symbol = probe.access_member_symbol(at, member.key)?;
            let [field] = probe.snapshot.symbols.get(symbol.0 as usize)?.declarations[..] else {
                return None;
            };
            if probe.kind_of(field) != Some(syntax::PROPERTY_DECLARATION)
                || probe.enclosing_class(field) != Some(self.class)
                || super::is_static_member(probe.snapshot, field)
                || decorated(probe, field)
            {
                return None;
            }
            if self.private_fields.insert(field) {
                let name = probe.name_node(field)?;
                self.sources
                    .extend(super::class_members::instance_initializer(probe, field));
                for &reference in probe.snapshot.mentions_of(symbol) {
                    if reference == name || reference == field {
                        continue;
                    }
                    let access = private_reference(probe, reference)?.access;
                    track_supplier_use(probe, access, true, &mut self.sources, &mut self.uses)?;
                }
            }
        } else {
            let key = self.data_access(member)?;
            self.sources.push(member.receiver);
            self.link(key)?;
        }
        Some(())
    }

    fn link(&mut self, key: PropertyKey) -> Option<()> {
        if self.links.insert(key.clone()) {
            for &literal in &self.literals {
                self.sources.push(literal_link(self.probe, literal, &key)?);
            }
            for (&access, _) in self
                .accesses
                .iter()
                .filter(|(_, access_key)| **access_key == key)
            {
                track_supplier_use(self.probe, access, true, &mut self.sources, &mut self.uses)?;
            }
            self.keys.insert(key);
        }
        Some(())
    }

    fn data_access(&mut self, member: super::call_site::MemberReference) -> Option<PropertyKey> {
        let probe = self.probe;
        if member.indexed
            && !matches!(
                probe.kind_of(member.key),
                Some(syntax::STRING_LITERAL | syntax::NUMERIC_LITERAL)
            )
        {
            return None;
        }
        let key = PropertyKey::Name(probe.literal_name(member.key)?);
        if key.is_name("__proto__") {
            return None;
        }
        // A call through the property passes the actual record as JavaScript
        // this. A deletion can remove the storage the literal established.
        let use_site = probe.replay_outer_value(member.access);
        let parent = probe.syntactic_parent(use_site)?;
        if probe.kind_of(parent) == Some(syntax::DELETE_EXPRESSION)
            || probe
                .invocation(parent)
                .is_some_and(|call| call.callee == use_site)
        {
            return None;
        }
        self.keys.insert(key.clone());
        if self.accesses.insert(member.access, key.clone()).is_none() && self.links.contains(&key) {
            track_supplier_use(
                probe,
                member.access,
                true,
                &mut self.sources,
                &mut self.uses,
            )?;
        }
        Some(key)
    }

    fn usage(&mut self, at: NodeId) -> Option<()> {
        let probe = self.probe;
        let at = probe.replay_outer_value(at);
        let parent = probe.syntactic_parent(at)?;
        if let Some(member) = probe
            .member_reference(parent)
            .filter(|member| member.receiver == at)
        {
            self.data_access(member)?;
            return Some(());
        }
        match probe.kind_of(parent)? {
            syntax::VARIABLE_DECLARATION if probe.child_slots::<4>(parent)?[3] == Some(at) => {
                self.binding(probe.node(probe.name_node(parent)?).symbol?)?;
            }
            syntax::BINARY_EXPRESSION => {
                let [left, operator, right] = probe.syntax_children_of(parent)[..] else {
                    return None;
                };
                match probe.kind_of(operator)? {
                    syntax::EQUALS_EQUALS_EQUALS_TOKEN
                    | syntax::EXCLAMATION_EQUALS_EQUALS_TOKEN => {}
                    syntax::EQUALS_TOKEN if right == at => {
                        if let Some(symbol) = probe.reference_start(left) {
                            self.binding(symbol)?;
                        } else {
                            self.storage(left)?;
                        }
                        self.uses.push(parent);
                    }
                    _ => return None,
                }
            }
            syntax::PROPERTY_ASSIGNMENT => {
                let literal = probe.syntactic_parent(parent)?;
                if probe.kind_of(literal) != Some(syntax::OBJECT_LITERAL_EXPRESSION)
                    || probe.children(parent).last() != Some(&at)
                {
                    return None;
                }
                let key = probe.member_key(parent)?;
                self.sources.push(literal);
                self.link(key)?;
            }
            syntax::CALL_EXPRESSION => {
                let call = probe.invocation(parent)?;
                let member = call.member(probe)?;
                if probe.kind_of(member.key) != Some(syntax::PRIVATE_IDENTIFIER) {
                    return None;
                }
                let symbol = probe.access_member_symbol(member.access, member.key)?;
                let [method] = probe.snapshot.symbols.get(symbol.0 as usize)?.declarations[..]
                else {
                    return None;
                };
                let position = call
                    .arguments(probe)
                    .iter()
                    .position(|&argument| argument == at)?;
                let parameter = *private_value_parameters(probe, method)?.get(position)?;
                self.binding(probe.node(probe.name_node(parameter)?).symbol?)?;
            }
            syntax::EXPRESSION_STATEMENT | syntax::VOID_EXPRESSION | syntax::TYPE_OF_EXPRESSION => {
            }
            _ => return None,
        }
        Some(())
    }

    /// Exclude shorthand fields this flow does not project, and hidden uses
    /// through direct eval or a private method's arguments object.
    fn no_hidden_uses(&self) -> Option<()> {
        let probe = self.probe;
        let mut pending = vec![self.class];
        while let Some(at) = pending.pop() {
            match probe.kind_of(at) {
                Some(syntax::EXPRESSION_WITH_TYPE_ARGUMENTS) => {
                    pending.push(probe.replay_instantiation_operand(at)?);
                    continue;
                }
                Some(syntax::IDENTIFIER)
                    if probe.literal_name(at).as_deref() == Some("arguments")
                        && std::iter::successors(
                            super::closed_calls::enclosing_function(probe, at),
                            |&function| super::closed_calls::enclosing_function(probe, function),
                        )
                        .find(|&function| probe.kind_of(function) != Some(syntax::ARROW_FUNCTION))
                        .is_some_and(|function| self.private_methods.contains(&function)) =>
                {
                    return None;
                }
                Some(syntax::CALL_EXPRESSION)
                    if probe.invocation(at).is_some_and(|call| {
                        probe
                            .region_value_source(call.callee)
                            .and_then(|value| probe.literal_name(value))
                            .as_deref()
                            == Some("eval")
                    }) =>
                {
                    return None;
                }
                Some(syntax::SHORTHAND_PROPERTY_ASSIGNMENT)
                    if probe
                        .name_node(at)
                        .and_then(|name| probe.node(name).symbol)
                        .is_some_and(|symbol| self.bindings.contains(&symbol)) =>
                {
                    return None;
                }
                _ => {}
            }
            pending.extend(probe.children(at).into_iter().filter(|&node| {
                probe
                    .kind_of(node)
                    .is_some_and(|kind| !super::module_cut_writes::replay_type_only(kind))
            }));
        }
        Some(())
    }
}

/// TypeScript's receiver annotation occupies a syntax parameter but never a
/// JavaScript argument. Both directions of the supplier walk use value slots.
fn private_value_parameters(probe: &FuncBuilder<'_>, method: NodeId) -> Option<Vec<NodeId>> {
    let mut value_parameters = Vec::new();
    for parameter in super::parameters_of(probe, method) {
        let [_, _, Some(name), _, _, _] = probe.child_slots::<6>(parameter)? else {
            return None;
        };
        if probe.kind_of(name) != Some(syntax::THIS_KEYWORD)
            && probe.literal_name(name).as_deref() != Some("this")
        {
            value_parameters.push(parameter);
        }
    }
    Some(value_parameters)
}

fn private_reference(
    probe: &FuncBuilder<'_>,
    at: NodeId,
) -> Option<super::call_site::MemberReference> {
    let member = probe.member_reference(at).or_else(|| {
        probe
            .member_reference(probe.syntactic_parent(at)?)
            .filter(|member| member.key == at)
    })?;
    (probe.kind_of(member.key) == Some(syntax::PRIVATE_IDENTIFIER)).then_some(member)
}

fn literal_link(probe: &FuncBuilder<'_>, literal: NodeId, key: &PropertyKey) -> Option<NodeId> {
    let property = probe
        .children(literal)
        .into_iter()
        .rev()
        .find(|&at| probe.member_key(at).as_ref() == Some(key))?;
    (probe.kind_of(property) == Some(syntax::PROPERTY_ASSIGNMENT))
        .then(|| probe.children(property).last().copied())
        .flatten()
}

fn track_supplier_use(
    probe: &FuncBuilder<'_>,
    access: NodeId,
    allows_store: bool,
    sources: &mut Vec<NodeId>,
    uses: &mut Vec<NodeId>,
) -> Option<()> {
    use super::module_cut_writes::ReferenceUse;
    match probe.replay_reference_use(access) {
        ReferenceUse::Store(value) if allows_store => sources.push(value),
        // The lifetime walk must authenticate the consumer of a listed read.
        ReferenceUse::Read => uses.push(access),
        ReferenceUse::Store(_) | ReferenceUse::OtherWrite | ReferenceUse::Escape => return None,
    }
    Some(())
}

fn family(
    probe: &FuncBuilder<'_>,
    hierarchy: &Hierarchy,
    sources: &Sources,
    face: TypeId,
    wanted: &PropertyRecord,
    candidates: &[TypeId],
) -> Result<Family, &'static str> {
    if candidates.is_empty() {
        return Err("no concrete supplier");
    }
    let declared = property_storage(probe, wanted).ok_or("an unrepresentable field contract")?;
    let mut supplies = Vec::new();
    let mut read_type = None;
    let mut actual_absences = Some(Vec::new());
    for owner in candidates {
        let supply = supply(probe, hierarchy, sources, *owner, wanted)?;
        let source = interfaces::property(probe.snapshot, *owner, &wanted.name)
            .filter(|property| !property.optional)
            .map(|property| property.ty);
        if supplies.is_empty() {
            read_type = source;
        } else if read_type != source {
            read_type = None;
        }
        join_absences(&mut actual_absences, absence_tags(probe, *owner, wanted));
        supplies.push(supply);
    }
    let declared_absences = property_absences(probe, wanted);
    let uniform = supplies.iter().all(|supply| {
        supply.ty == declared
            || interfaces::property(probe.snapshot, supply.owner, &wanted.name).is_some_and(
                |found| {
                    // Exact source signatures are related by
                    // relate_closures_to_signatures and share a published
                    // signature layout. This is callable identity transport,
                    // never a reinterpretation of unrelated record storage.
                    super::signature_key(probe.snapshot, wanted.ty).is_some_and(|key| {
                        super::signature_key(probe.snapshot, found.ty) == Some(key)
                    })
                },
            )
    });
    let same_absences = actual_absences == declared_absences;
    // A typed stored record still needs its source result layout. Distinct
    // schema ids may later merge, but no such proof exists here. Widening this
    // read to NtsValue would discard main's positional result path before it
    // can be shaped. Leave the family unlicensed and keep that existing path.
    if !uniform
        && matches!(declared, HirType::Managed(super::ManagedType::Object(_)))
        && supplies
            .iter()
            .all(|supply| matches!(supply.reader, Reader::Stored))
    {
        return Err("stored record results without one proven source storage contract");
    }
    let returns = if uniform && same_absences && !hierarchy.cast_faces.contains(&face) {
        declared.clone()
    } else {
        HirType::Erased
    };
    if returns == HirType::Erased && supplies.iter().any(|supply| !result_crosses(&supply.ty)) {
        return Err("a supplier has no erased representation");
    }
    let claimed = returns == HirType::Erased
        && !hierarchy.cast_faces.contains(&face)
        && candidates.iter().zip(&supplies).all(|(owner, supply)| {
            matches!(supply.reader, Reader::Stored)
                && interfaces::property(probe.snapshot, *owner, &wanted.name).is_some_and(|found| {
                    type_absences(probe, found.ty) == declared_absences
                        && (supply.ty == declared
                            || probe.starts_unset(found)
                                && storage(probe, found.ty).as_ref() == Some(&declared))
                })
        });
    let eager = hierarchy.cast_faces.contains(&face)
        || supplies.iter().any(|supply| supply.ty != declared)
        || !same_absences
        || supplies
            .iter()
            .any(|supply| matches!(supply.reader, Reader::Getter(_)));
    let writes = writable(wanted).then_some(declared);
    if writes.is_some()
        && supplies
            .iter()
            .any(|supply| matches!(supply.reader, Reader::Undefined))
    {
        return Err("a writable field missing from a concrete supplier");
    }
    if hierarchy.cast_faces.contains(&face)
        && let Some(absences) = &mut actual_absences
    {
        absences.push(super::super::tags::UNDEFINED);
        absences.sort_unstable();
        absences.dedup();
    }
    Ok(Family {
        face,
        member: wanted.name.clone(),
        returns,
        writes,
        written_input: crate::hir::native::scalar(probe.snapshot, wanted.ty),
        absences: actual_absences,
        read_type,
        supplies,
        eager,
        claimed,
    })
}

#[expect(
    clippy::too_many_lines,
    reason = "keep semantic text and key projection beside its existing dispatch"
)]
fn supply(
    probe: &FuncBuilder<'_>,
    hierarchy: &Hierarchy,
    sources: &Sources,
    owner: TypeId,
    wanted: &PropertyRecord,
) -> Result<Supply, &'static str> {
    let Some(found) = interfaces::property(probe.snapshot, owner, &wanted.name) else {
        return wanted
            .optional
            .then_some(Supply {
                owner,
                ty: HirType::Erased,
                absent: Absent::Undefined,
                reader: Reader::Undefined,
                setter: None,
                write_ty: HirType::Erased,
            })
            .ok_or("a required field missing from a concrete supplier");
    };
    let ty = property_storage(probe, found).ok_or("an unrepresentable concrete field")?;
    let absent = absent_of_result(probe.snapshot, found.ty);
    let getter = accessor(
        probe,
        hierarchy,
        sources,
        owner,
        &wanted.name,
        super::MethodAccessor::Get,
    );
    let setter = accessor(
        probe,
        hierarchy,
        sources,
        owner,
        &wanted.name,
        super::MethodAccessor::Set,
    );
    let reader = match found.kind {
        MemberKind::Accessor(_) => {
            let accessor = getter.ok_or("an accessor without a getter")?;
            if writable(wanted) && setter.is_none() {
                return Err("an accessor without a setter");
            }
            Reader::Getter(accessor)
        }
        MemberKind::Method => {
            return Err("a class method value requires its identity-preserving getter");
        }
        MemberKind::Field => {
            let literal_ready = sources.literals.get(&owner).is_some_and(|allocations| {
                allocations.iter().all(|literal| {
                    probe
                        .children(*literal)
                        .iter()
                        .any(|member| probe.member_key(*member).as_ref() == Some(&found.name))
                })
            });
            let admits_undefined = property_absences(probe, found)
                .is_none_or(|absences| absences.contains(&super::super::tags::UNDEFINED));
            let class_field = found.declaration.is_some_and(|at| {
                matches!(
                    probe.kind_of(at),
                    Some(syntax::PROPERTY_DECLARATION | syntax::PARAMETER)
                )
            });
            // `n ? new T() : { v: 7 }` has a type of its own, a copy of the
            // literal's at which no literal is built. The literal it is copied
            // from writes the field.
            let written_by_a_literal = !sources.literals.contains_key(&owner)
                && found.declaration.is_some_and(|at| {
                    matches!(
                        probe.kind_of(at),
                        Some(syntax::PROPERTY_ASSIGNMENT | syntax::SHORTHAND_PROPERTY_ASSIGNMENT)
                    )
                });
            let all_ready = (!sources.literals.contains_key(&owner) || literal_ready)
                && if class_field {
                    sources.ready.contains(found) || probe.promises_a_write(found)
                } else {
                    literal_ready || written_by_a_literal
                };
            if ty != HirType::Erased && !admits_undefined && !all_ready {
                return Err("a narrow stored field without initialization before publication");
            }
            Reader::Stored
        }
    };
    let written = setter
        .and_then(|accessor| {
            let parameter = super::parameters_of(probe, accessor.declaration)
                .first()
                .copied()?;
            let name = probe
                .children(parameter)
                .into_iter()
                .find(|at| probe.kind_of(*at) == Some(syntax::IDENTIFIER))?;
            probe.snapshot.node_types.get(&name).copied()
        })
        .unwrap_or(found.ty);
    let write_ty = if setter.is_none() {
        ty.clone()
    } else {
        storage(probe, written).ok_or("an unrepresentable setter input")?
    };
    if writable(wanted) {
        let declared =
            property_storage(probe, wanted).ok_or("an unrepresentable field contract")?;
        if found.readonly
            || !interfaces::stores(
                probe.snapshot,
                hierarchy,
                wanted.ty,
                written,
                &declared,
                &write_ty,
            )
        {
            return Err("a field write requiring narrowing or a structural storage conversion");
        }
    }
    Ok(Supply {
        owner,
        ty,
        absent,
        reader,
        setter,
        write_ty,
    })
}

fn storage(probe: &FuncBuilder<'_>, ty: TypeId) -> Option<HirType> {
    slot_for(
        probe.snapshot,
        ty,
        &mut Vec::new(),
        &Representation {
            substitution: &Substitution::default(),
            sources: &crate::hir::generics::Sources::default(),
            cast_faces: &probe.hierarchy.cast_faces,
            kept: None,
        },
    )
}

/// Optionality is beside the schema type. The physical field carries its
/// undefined value as a tag, including when the non-absent value is a pointer.
fn property_storage(probe: &FuncBuilder<'_>, property: &PropertyRecord) -> Option<HirType> {
    if property.optional {
        return Some(HirType::Erased);
    }
    let held = storage(probe, property.ty)?;
    if probe.holds_its_unset_state(property, &held) {
        Some(HirType::Erased)
    } else {
        Some(held)
    }
}

fn writable(property: &PropertyRecord) -> bool {
    !property.readonly
        && !matches!(
            property.kind,
            MemberKind::Accessor(nts_semantic_schema::Accessor::Get)
        )
}

fn accessor(
    probe: &FuncBuilder<'_>,
    hierarchy: &Hierarchy,
    sources: &Sources,
    owner: TypeId,
    name: &super::PropertyKey,
    accessor: super::MethodAccessor,
) -> Option<Accessor> {
    let owner = hierarchy.declaring(
        owner,
        &super::MemberKey {
            key: name.clone(),
            accessor,
        },
    )?;
    let declaration = interfaces::property(probe.snapshot, owner, name)?.declaration?;
    let expected = if accessor == super::MethodAccessor::Get {
        syntax::GET_ACCESSOR
    } else {
        syntax::SET_ACCESSOR
    };
    let declaration = (probe.kind_of(declaration) == Some(expected))
        .then_some(declaration)
        .or_else(|| {
            let parent = probe.node(declaration).parent?;
            probe.children(parent).into_iter().find(|at| {
                probe.kind_of(*at) == Some(expected) && probe.member_key(*at).as_ref() == Some(name)
            })
        })?;
    Some(Accessor {
        declaration: probe.implementation_of(declaration),
        owner,
        symbol: *sources.symbols.get(&declaration)?,
    })
}

fn absence_tags(
    probe: &FuncBuilder<'_>,
    owner: TypeId,
    wanted: &PropertyRecord,
) -> Option<Vec<u32>> {
    interfaces::property(probe.snapshot, owner, &wanted.name).map_or_else(
        || Some(vec![super::super::tags::UNDEFINED]),
        |property| property_absences(probe, property),
    )
}

fn type_absences(probe: &FuncBuilder<'_>, ty: TypeId) -> Option<Vec<u32>> {
    type_absences_at(probe, ty, 0)
}

/// A read type's members, with every absence as one `undefined`, sorted: what
/// [`FuncBuilder::narrowing_holds`] compares to tell a narrowed read from the
/// declaration, which may or may not spell an optional's `undefined`.
fn read_members(probe: &FuncBuilder<'_>, ty: TypeId, optional: bool) -> Vec<Option<TypeId>> {
    let undefined = |member: TypeId| {
        matches!(
            probe.snapshot.types.get(member.0 as usize).map(|r| &r.kind),
            Some(TypeKind::Undefined | TypeKind::Void)
        )
    };
    let mut members: Vec<Option<TypeId>> =
        match probe.snapshot.types.get(ty.0 as usize).map(|r| &r.kind) {
            Some(TypeKind::Union(members)) => members.clone(),
            #[expect(
                clippy::match_same_arms,
                reason = "keep audited semantic type variants explicit"
            )]
            Some(TypeKind::NonPrimitive | TypeKind::UniqueSymbol) => vec![ty],
            _ => vec![ty],
        }
        .into_iter()
        .map(|member| (!undefined(member)).then_some(member))
        .collect();
    if optional {
        members.push(None);
    }
    members.sort_unstable();
    members.dedup();
    members
}

fn property_absences(probe: &FuncBuilder<'_>, property: &PropertyRecord) -> Option<Vec<u32>> {
    let mut absences = type_absences(probe, property.ty);
    let unset = || {
        storage(probe, property.ty).is_some_and(|held| probe.holds_its_unset_state(property, &held))
    };
    if property.optional || unset() {
        join_absences(&mut absences, Some(vec![super::super::tags::UNDEFINED]));
    }
    absences
}

fn type_absences_at(probe: &FuncBuilder<'_>, ty: TypeId, depth: u32) -> Option<Vec<u32>> {
    if depth >= 32 {
        return None;
    }
    let ty = probe.stated(ty);
    let record = probe.snapshot.types.get(ty.0 as usize)?;
    match &record.kind {
        TypeKind::Any | TypeKind::Unknown | TypeKind::TypeParameter { .. } => None,
        TypeKind::Null => Some(vec![super::super::tags::NULL]),
        TypeKind::Undefined | TypeKind::Void => Some(vec![super::super::tags::UNDEFINED]),
        TypeKind::Union(members) => {
            let mut absences = Some(Vec::new());
            for member in members {
                join_absences(&mut absences, type_absences_at(probe, *member, depth + 1));
            }
            absences
        }
        _ => Some(Vec::new()),
    }
}

fn join_absences(joined: &mut Option<Vec<u32>>, other: Option<Vec<u32>>) {
    match (joined.as_mut(), other) {
        (Some(joined), Some(other)) => {
            joined.extend(other);
            joined.sort_unstable();
            joined.dedup();
        }
        _ => *joined = None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use nts_frontend_ts::Frontend;

    #[test]
    fn stdio_has_a_complete_structural_source_contract() {
        let root = camino::Utf8Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let config = root.join("runtime/node/process/tsconfig.json");
        let captured = Frontend::new(root.as_str())
            .with_checkers(std::num::NonZeroU16::MIN)
            .snapshot(&config)
            .unwrap_or_else(|error| panic!("snapshot failed: {error:?}"));
        let materialised = super::super::super::instantiate::materialise(&captured);
        let snapshot =
            super::super::LoweringSnapshot::new(materialised.as_ref().unwrap_or(&captured));
        let probe = FuncBuilder::probe(&snapshot);
        let readers = super::super::initialization::PrivateReaders::new(&probe);
        let closures = super::super::collect_closures(&snapshot, &readers);
        let super::super::ProgramPlan { hierarchy, .. } = super::super::hierarchy_and_naming(
            &snapshot,
            &FxHashMap::default(),
            &closures,
            &readers,
        );
        let named = |name: &str| {
            let found: Vec<_> = hierarchy
                .name
                .iter()
                .filter(|(ty, _)| {
                    snapshot.types[ty.0 as usize].symbol.is_some_and(|symbol| {
                        let symbol = &snapshot.symbols[symbol.0 as usize];
                        symbol.name.is_name(name)
                            && symbol.declarations.iter().any(|node| {
                                let file = probe.location(*node).file;
                                snapshot.sources[file.0 as usize]
                                    .display_path
                                    .as_str()
                                    .ends_with("runtime/node/internal/stdio.ts")
                            })
                    })
                })
                .map(|(ty, _)| *ty)
                .collect();
            let candidates: Vec<_> = hierarchy
                .name
                .keys()
                .filter_map(|ty| {
                    let symbol = snapshot.types[ty.0 as usize].symbol?;
                    let symbol = &snapshot.symbols[symbol.0 as usize];
                    symbol.name.is_name(name).then(|| {
                        (
                            ty,
                            symbol
                                .declarations
                                .iter()
                                .map(|node| {
                                    let file = probe.location(*node).file;
                                    &snapshot.sources[file.0 as usize]
                                })
                                .collect::<Vec<_>>(),
                        )
                    })
                })
                .collect();
            assert_eq!(
                found.len(),
                1,
                "expected one source {name}, got {found:?}; candidates={candidates:?}"
            );
            found[0]
        };
        let face = named("WritableLike");
        let owner = named("StandardStream");
        for ty in [face, owner] {
            let member = interfaces::property(&snapshot, ty, &"end".into())
                .and_then(|member| member.declaration)
                .unwrap_or_else(|| panic!("missing source end"));
            let file = probe.location(member).file;
            assert!(
                snapshot.sources[file.0 as usize]
                    .display_path
                    .as_str()
                    .ends_with("runtime/node/internal/stdio.ts"),
                "{ty:?} end declaration source: {:?}",
                snapshot.sources[file.0 as usize]
            );
        }
        assert!(
            hierarchy.access_families.carries(owner, face),
            "stdio source transport declined: fields={:?}; callable={:?}",
            hierarchy
                .access_families
                .declined
                .iter()
                .filter(|((ty, _), _)| *ty == face)
                .collect::<Vec<_>>(),
            hierarchy
                .access_families
                .callable
                .keys()
                .filter(|(ty, _)| *ty == face)
                .collect::<Vec<_>>(),
        );
    }

    #[test]
    fn field_supplies_include_both_halves_of_a_user_accessor() {
        let config = camino::Utf8Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/programs/accessor-families/tsconfig.json");
        let snapshot = Frontend::new(env!("CARGO_MANIFEST_DIR"))
            .with_checkers(std::num::NonZeroU16::MIN)
            .snapshot(&config)
            .unwrap_or_else(|error| panic!("snapshot failed: {error:?}"));
        let snapshot = super::super::LoweringSnapshot::new(&snapshot);
        let hierarchy = super::super::collect_hierarchy(
            &snapshot,
            &FxHashMap::default(),
            &[],
            &super::super::qualified_names(&snapshot).0,
        );
        let face = hierarchy
            .name
            .iter()
            .find(|(_, name)| name.as_str() == "Counter")
            .map_or_else(|| panic!("missing Counter"), |(face, _)| *face);
        let family = hierarchy
            .access_families
            .get(face, &"value".into())
            .unwrap_or_else(|| {
                panic!(
                    "Counter.value was declined: {:?}",
                    hierarchy
                        .access_families
                        .declined
                        .get(&(face, "value".to_owned().into()))
                )
            });
        assert_eq!(family.accessors_for(false).len(), 1);
        assert_eq!(family.accessors_for(true).len(), 1);
        let binding = snapshot
            .nodes
            .iter()
            .enumerate()
            .find(|(_, node)| node.kind == super::super::NodeKind::Syntax(syntax::BINDING_ELEMENT))
            .and_then(|(index, _)| u32::try_from(index).ok())
            .map_or_else(|| panic!("the fixture has a destructured value"), NodeId);
        assert!(
            hierarchy
                .access_families
                .at(binding)
                .any(|family| family.face == face && family.member.is_name("value"))
        );
    }

    /// A class merged with an interface of its own name is a hierarchy root and an
    /// access-family face at once, so `number_slots` and the families both number
    /// `Shape#get a`. Every key keeps one index of its own, and the indices fill
    /// the table exactly. Before [`Hierarchy::slot`], the families re-inserted the
    /// key at the map's length, so `get a`, `get b` and `get c` shared one index.
    #[test]
    fn a_face_numbered_by_both_passes_keeps_one_slot_per_key() {
        let project = camino::Utf8PathBuf::try_from(crate::repo_input::project(
            "tests/programs/a-merged-face-getter-keeps-its-own-slot",
        ))
        .unwrap_or_else(|error| panic!("a UTF-8 fixture path: {error}"));
        let config = project.join("tsconfig.json");
        let snapshot = Frontend::new(project)
            .with_checkers(std::num::NonZeroU16::MIN)
            .snapshot(&config)
            .unwrap_or_else(|error| panic!("snapshot failed: {error:?}"));
        let snapshot = super::super::LoweringSnapshot::new(&snapshot);
        let hierarchy = super::super::collect_hierarchy(
            &snapshot,
            &FxHashMap::default(),
            &[],
            &super::super::qualified_names(&snapshot).0,
        );
        let face = hierarchy
            .name
            .iter()
            .find(|(_, name)| name.as_str() == "Shape")
            .map_or_else(|| panic!("missing Shape"), |(face, _)| *face);
        let mut getters = Vec::new();
        for member in ["a", "b", "c"] {
            assert!(
                hierarchy
                    .access_families
                    .get(face, &member.into())
                    .is_some(),
                "Shape.{member} has no family: {:?}",
                hierarchy.access_families.declined
            );
            let key = super::super::MemberKey::get(member.into());
            let slot = hierarchy
                .slots
                .get(&(face, key, false))
                .copied()
                .unwrap_or_else(|| panic!("Shape#get {member} has no slot"));
            getters.push(slot);
        }
        let mut distinct = getters.clone();
        distinct.sort_unstable();
        distinct.dedup();
        assert_eq!(
            distinct.len(),
            getters.len(),
            "shared getter slots: {getters:?}"
        );
        let mut every: Vec<u32> = hierarchy.slots.values().copied().collect();
        every.sort_unstable();
        assert_eq!(
            every,
            (0..u32::try_from(hierarchy.slots.len()).unwrap_or(u32::MAX)).collect::<Vec<_>>(),
            "member slots are not one index each from 0"
        );
        hierarchy.check_slots();
    }
}
