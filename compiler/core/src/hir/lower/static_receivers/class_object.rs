//! A class held as an object.
//!
//! A class value is an identity alone: its statics are storage and functions
//! of the module, reached by the member a site names, and none of them is a
//! field of the value. So nothing may read the value's own layout for one.

use nts_semantic_schema::{DeclarationModifiers, MemberKind, PropertyKey, TypeId, TypeKind};

use super::super::{
    Diagnostic, FuncBuilder, HirType, ManagedType, NodeId, OpKind, ValueId, declares_a_class,
    is_static_member, syntax,
};

/// What every class has of its own, whatever its body declares.
const EVERY_CLASS_HAS: [&str; 3] = ["length", "name", "prototype"];

/// Whether a class has a property of its own under some name.
enum Own {
    Always,
    Never,
    /// Once this flag of the module is set.
    Once(u32),
}

impl FuncBuilder<'_> {
    /// Whether a value of type `ty` is a class this program declares.
    pub(in super::super) fn is_a_declared_class(&self, ty: TypeId) -> bool {
        crate::hir::is_class_token(ty)
            || self
                .snapshot
                .types
                .get(ty.0 as usize)
                .is_some_and(|record| {
                    matches!(record.kind, TypeKind::Function(_))
                        && record.symbol.is_some_and(|symbol| {
                            self.snapshot.symbols[symbol.0 as usize]
                                .declarations
                                .iter()
                                .any(|&at| self.kind_of(at).is_some_and(declares_a_class))
                        })
                })
    }

    /// Why a class cannot stand where `to` is wanted: the first member `to`
    /// would read as a field of it, where the program reads one.
    pub(in super::super) fn field_no_class_holds(
        &self,
        from: TypeId,
        to: TypeId,
    ) -> Option<String> {
        if !self.is_a_declared_class(from) {
            return None;
        }
        let TypeKind::Object { properties } = &self.snapshot.types.get(to.0 as usize)?.kind else {
            return None;
        };
        let field = properties
            .iter()
            .find(|property| property.kind != MemberKind::Method)?;
        self.field_reads()
            .any_of(&FuncBuilder::probe(self.snapshot), to)
            .then(|| field.name.to_string())
    }

    fn some_class_declares(&self, key: &PropertyKey) -> bool {
        (0..=u32::MAX)
            .zip(&self.snapshot.nodes)
            .filter(|(_, node)| node.modifiers.contains(DeclarationModifiers::STATIC))
            .any(|(at, _)| {
                self.member_key(NodeId(at))
                    .is_none_or(|found| found == *key)
            })
    }

    /// `Object.hasOwn(C, "x")` where the first argument's value is a class:
    /// answered by the class's own body, or by whether a write has given it a
    /// field of its own where it only inherits one.
    pub(in super::super) fn class_has_own(
        &mut self,
        id: NodeId,
        class: NodeId,
        value: ValueId,
        wanted: &str,
    ) -> Option<Result<ValueId, Diagnostic>> {
        let HirType::Managed(ManagedType::Object(ty)) = self.values[value.0 as usize].ty else {
            return None;
        };
        if !self.is_a_declared_class(ty) {
            return None;
        }
        Some(self.own_member_of_a_class(id, class, wanted).map(|own| {
            let origin = self.origin(id);
            let answer = match own {
                Own::Always => OpKind::ConstBool(true),
                Own::Never => OpKind::ConstBool(false),
                Own::Once(flag) => OpKind::GlobalGet(flag),
            };
            self.push(answer, HirType::Bool, origin)
        }))
    }

    fn own_member_of_a_class(
        &self,
        id: NodeId,
        named: NodeId,
        wanted: &str,
    ) -> Result<Own, Diagnostic> {
        if EVERY_CLASS_HAS.contains(&wanted) {
            return Ok(Own::Always);
        }
        let key = PropertyKey::Name(wanted.to_owned());
        let Some(class) = self.exact_class(named) else {
            return if self.some_class_declares(&key) {
                Err(self.unsupported(
                    id,
                    &format!(
                        "asking for an own `{wanted}` of a class held in a value, which may \
                         be a class that only inherits it"
                    ),
                ))
            } else {
                Ok(Own::Never)
            };
        };
        if let Some(slot) = self
            .snapshot
            .static_receivers
            .slots
            .iter()
            .find(|slot| slot.class == class && slot.key == key)
        {
            return match self
                .module
                .variables
                .get(&slot.own.0)
                .and_then(|own| self.module.inherited.get(own))
            {
                Some(inherited) => Ok(Own::Once(inherited.flag)),
                None => Err(self.unsupported(
                    id,
                    &format!(
                        "`{wanted}`, a static field with no storage here, asked about by name"
                    ),
                )),
            };
        }
        for member in self.children(class) {
            if !is_static_member(self.snapshot, member)
                || self.node(member).flags & syntax::NODE_FLAGS_AMBIENT != 0
                || self.kind_of(member) == Some(syntax::CLASS_STATIC_BLOCK)
            {
                continue;
            }
            let Some(found) = self.member_key(member) else {
                return Err(self.unsupported(
                    id,
                    "`Object.hasOwn` of a class with a static member whose key the program computes",
                ));
            };
            if found != key {
                continue;
            }
            if self.kind_of(member) == Some(syntax::PROPERTY_DECLARATION)
                && self.evaluates_within(id, class)
            {
                return Err(self.unsupported(
                    id,
                    "`Object.hasOwn` of a static field while its class is being evaluated",
                ));
            }
            return Ok(Own::Always);
        }
        Ok(Own::Never)
    }

    /// The class an expression names, where nothing can have put another there.
    fn exact_class(&self, named: NodeId) -> Option<NodeId> {
        let (class, _) = self.static_class_reference(named)?;
        let replaced = self
            .name_node(class)
            .is_some_and(|name| super::super::reassigned_anywhere(self, name));
        (!replaced).then_some(class)
    }

    /// Whether `id` is written in a static field or block of `class`, which run
    /// before the fields after them exist.
    fn evaluates_within(&self, id: NodeId, class: NodeId) -> bool {
        let mut at = id;
        while let Some(parent) = self.syntactic_parent(at) {
            if parent == class {
                return is_static_member(self.snapshot, at)
                    && self.kind_of(at) == Some(syntax::PROPERTY_DECLARATION)
                    || self.kind_of(at) == Some(syntax::CLASS_STATIC_BLOCK);
            }
            at = parent;
        }
        false
    }
}
