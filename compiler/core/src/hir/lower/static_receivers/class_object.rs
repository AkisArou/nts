//! A class held as an object.
//!
//! A class value is an identity alone: its statics are storage and functions
//! of the module, reached by the member a site names, and none of them is a
//! field of the value. So nothing may read the value's own layout for one.

use std::collections::BTreeSet;

use nts_semantic_schema::{DeclarationModifiers, MemberKind, PropertyKey, TypeId, TypeKind};

use super::super::key_membership::FUNCTION_PROTOTYPE_MEMBERS;
use super::super::own_key_calls::Question;
use super::super::property_keys::OBJECT_PROTOTYPE_MEMBERS;
use super::super::{
    BinOp, Diagnostic, FuncBuilder, HirType, NodeId, OpKind, ValueId, declares_a_class,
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

enum ClassPresence {
    Always,
    Flags(Vec<u32>),
}

fn inherited_function_names() -> impl Iterator<Item = &'static str> {
    FUNCTION_PROTOTYPE_MEMBERS
        .into_iter()
        .chain(OBJECT_PROTOTYPE_MEMBERS.iter().copied())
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

    pub(in super::super) fn class_has_name(
        &mut self,
        id: NodeId,
        receiver: NodeId,
        name: &str,
        question: Question,
    ) -> Result<ValueId, Diagnostic> {
        let presence = self.class_presence(id, receiver, name, question)?;
        Ok(self.test_class_presence(id, presence))
    }

    pub(in super::super) fn class_has_text(
        &mut self,
        id: NodeId,
        receiver: NodeId,
        text: ValueId,
        question: Question,
    ) -> Result<ValueId, Diagnostic> {
        let Some(class) = self.exact_class(receiver) else {
            return Err(self.unsupported(id, "a computed key asked of a class held in a value"));
        };
        let names = self.class_key_names(id, class, question)?;
        let mut constants = Vec::new();
        let mut conditional = Vec::new();
        for name in &names {
            match self.class_presence(id, receiver, name, question)? {
                ClassPresence::Always => constants.push(name.as_str()),
                ClassPresence::Flags(flags) if !flags.is_empty() => {
                    conditional.push((name.as_str(), flags));
                }
                ClassPresence::Flags(_) => {}
            }
        }
        let count = constants.len() as i128;
        constants.extend(conditional.iter().map(|(name, _)| *name));
        let position = self.place_among(id, text, constants);
        if conditional.is_empty() {
            return Ok(self.compare_position(id, BinOp::Ge, position, 0));
        }
        let join = self.new_block();
        let origin = self.origin(id);
        for (index, (_, flags)) in (count..).zip(conditional) {
            let there = self.compare_position(id, BinOp::Eq, position, index);
            let (matches, next) = (self.new_block(), self.new_block());
            self.branch_empty(there, matches, next);
            self.switch_to(matches);
            let has = self.test_class_presence(id, ClassPresence::Flags(flags));
            self.answer_with(join, has);
            self.switch_to(next);
        }
        let listed = self.compare_position(id, BinOp::Ge, position, 0);
        self.answer_with(join, listed);
        let answer = self.push_block_param(join, HirType::Bool, origin);
        self.switch_to(join);
        Ok(answer)
    }

    fn class_key_names(
        &self,
        id: NodeId,
        class: NodeId,
        question: Question,
    ) -> Result<BTreeSet<String>, Diagnostic> {
        let mut names = EVERY_CLASS_HAS
            .into_iter()
            .map(str::to_owned)
            .collect::<BTreeSet<_>>();
        let mut at = Some(class);
        while let Some(class) = at {
            for member in self.static_key_members(class) {
                let key = self.member_key(member).ok_or_else(|| {
                    self.unsupported(
                        id,
                        "asking a class with a computed static declaration for its keys",
                    )
                })?;
                names.extend(key.public_name().map(str::to_owned));
            }
            names.extend(
                self.snapshot
                    .static_receivers
                    .slots
                    .iter()
                    .filter(|slot| slot.class == class)
                    .filter_map(|slot| slot.key.public_name())
                    .map(str::to_owned),
            );
            at = self.key_base(id, class, question)?;
        }
        if question == Question::Member {
            names.extend(inherited_function_names().map(str::to_owned));
        }
        Ok(names)
    }

    fn class_presence(
        &self,
        id: NodeId,
        receiver: NodeId,
        name: &str,
        question: Question,
    ) -> Result<ClassPresence, Diagnostic> {
        if EVERY_CLASS_HAS.contains(&name)
            || question == Question::Member && inherited_function_names().any(|key| key == name)
        {
            return Ok(ClassPresence::Always);
        }
        let key = PropertyKey::Name(name.to_owned());
        let Some(class) = self.exact_class(receiver) else {
            if question == Question::Member || self.some_class_declares(&key) {
                return Err(self.unsupported(
                    id,
                    &format!(
                        "asking for an own `{name}` of a class held in a value, which may \
                         be a class that only inherits it"
                    ),
                ));
            }
            return Ok(ClassPresence::Flags(Vec::new()));
        };
        let mut flags = Vec::new();
        let mut at = Some(class);
        while let Some(class) = at {
            match self.own_member_of_a_class(id, class, &key, name)? {
                Own::Always => return Ok(ClassPresence::Always),
                Own::Once(flag) => flags.push(flag),
                Own::Never => {}
            }
            at = self.key_base(id, class, question)?;
        }
        Ok(ClassPresence::Flags(flags))
    }

    fn test_class_presence(&mut self, id: NodeId, presence: ClassPresence) -> ValueId {
        let origin = self.origin(id);
        match presence {
            ClassPresence::Always => self.push(OpKind::ConstBool(true), HirType::Bool, origin),
            ClassPresence::Flags(flags) => {
                let mut tests = flags.into_iter().map(OpKind::GlobalGet);
                let first = tests.next().unwrap_or(OpKind::ConstBool(false));
                let mut answer = self.push(first, HirType::Bool, origin.clone());
                for test in tests {
                    let flag = self.push(test, HirType::Bool, origin.clone());
                    answer = self.bool_join(answer, flag, true, &origin);
                }
                answer
            }
        }
    }

    fn key_base(
        &self,
        id: NodeId,
        class: NodeId,
        question: Question,
    ) -> Result<Option<NodeId>, Diagnostic> {
        if question != Question::Member || self.extends_operand(class).is_none() {
            return Ok(None);
        }
        self.proven_static_base_class(class)
            .filter(|&base| {
                self.extends_operand(class)
                    .and_then(|at| self.exact_class(at))
                    == Some(base)
            })
            .map(Some)
            .ok_or_else(|| {
                self.unsupported(id, "an inherited key of a class whose base is not known")
            })
    }

    fn static_key_members(&self, class: NodeId) -> impl Iterator<Item = NodeId> + '_ {
        let source_nodes = self.snapshot.static_receivers.source_nodes;
        self.children(class).into_iter().filter(move |&member| {
            source_nodes.is_none_or(|count| (member.0 as usize) < count)
                && is_static_member(self.snapshot, member)
                && self.node(member).flags & syntax::NODE_FLAGS_AMBIENT == 0
                && self.kind_of(member) != Some(syntax::CLASS_STATIC_BLOCK)
        })
    }

    fn own_member_of_a_class(
        &self,
        id: NodeId,
        class: NodeId,
        key: &PropertyKey,
        wanted: &str,
    ) -> Result<Own, Diagnostic> {
        if let Some(slot) = self
            .snapshot
            .static_receivers
            .slots
            .iter()
            .find(|slot| slot.class == class && slot.key == *key)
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
        for member in self.static_key_members(class) {
            let Some(found) = self.member_key(member) else {
                return Err(self.unsupported(
                    id,
                    "`Object.hasOwn` of a class with a static member whose key the program computes",
                ));
            };
            if found != *key {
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
        let named = self.through_assertions(named);
        if self.kind_of(named).is_some_and(declares_a_class) {
            return Some(named);
        }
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
