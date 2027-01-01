//! The calls that ask whether an object has a key, in every spelling, and the
//! optional properties whose presence the ones with a computed key read.
//!
//! `Object.hasOwn(o, k)`, `Object.prototype.hasOwnProperty.call(o, k)` and
//! `o.hasOwnProperty(k)` are one question, and `propertyIsEnumerable` is the
//! same one but for the keys no loop lists. What scans a program for the
//! question and what lowers it both read [`FuncBuilder::key_call`], so a
//! spelling is known to all of them or to none.

use rustc_hash::FxHashSet;

use super::held_members::HeldMembers;
use super::{
    FuncBuilder, HirType, ManagedType, NodeId, SemanticSnapshot, TypeId, TypeKind, syntax,
};
use crate::hir::{builtin::CAUSE_FIELD, presence::BITS};

/// What is asked of a key.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum Question {
    /// `Object.hasOwn`, `hasOwnProperty`: a property of the object itself.
    Own,
    /// `propertyIsEnumerable`: one of those a loop lists.
    Enumerable,
    /// `in`: a property of the object or of what it inherits from.
    Member,
}

/// A call that asks [`Question::Own`] or [`Question::Enumerable`].
#[derive(Debug, Clone, Copy)]
pub(super) struct OwnKeyCall {
    pub(super) receiver: NodeId,
    pub(super) key: NodeId,
    pub(super) question: Question,
    /// `f.call(o, k)`: the receiver is an argument, and may be anything.
    pub(super) borrowed: bool,
}

/// The question a method of `Object.prototype` asks.
fn asked_by(method: &str) -> Option<Question> {
    match method {
        "hasOwnProperty" => Some(Question::Own),
        "propertyIsEnumerable" => Some(Question::Enumerable),
        _ => None,
    }
}

impl FuncBuilder<'_> {
    /// Whether a call may ask an error about this name. The constructor need
    /// only retain the presence of a non-enumerable key where it is observed.
    pub(super) fn an_error_is_asked_for(&self, name: &str) -> bool {
        let probe = self.in_no_copy();
        (0..=u32::MAX).zip(&probe.snapshot.nodes).any(|(at, _)| {
            let id = NodeId(at);
            let question = probe
                .observed_key_call(id)
                .filter(|call| call.question == Question::Own)
                .map(|call| (call.receiver, call.key))
                .or_else(|| {
                    (name == CAUSE_FIELD)
                        .then(|| probe.in_question(id))
                        .flatten()
                });
            let Some((receiver, key)) = question else {
                return false;
            };
            if probe.in_on_a_function(receiver)
                || probe
                    .checked_expression_key(key)
                    .is_some_and(|key| !key.is_name(name))
            {
                return false;
            }
            match probe.type_of(receiver) {
                Some(HirType::Managed(ManagedType::Object(ty))) => probe.can_ask_an_error(ty),
                Some(HirType::Erased) | None => true,
                _ => false,
            }
        })
    }

    /// Only the written generic declaration may carry a base edge in the
    /// snapshot. Recover it at each level, including the base of a base.
    fn can_ask_an_error(&self, ty: TypeId) -> bool {
        // The layout dispatch also admits Errors through structural faces.
        if self
            .snapshot
            .types
            .get(ty.0 as usize)
            .is_some_and(|record| matches!(record.kind, TypeKind::Object { .. }))
            && self.an_error_has_what(ty)
        {
            return true;
        }
        let mut pending = vec![ty];
        let mut seen = FxHashSet::default();
        while let Some(ty) = pending.pop() {
            if !seen.insert(ty) {
                continue;
            }
            if self.hierarchy.names_an_error(ty)
                || self.hierarchy.cast_faces.contains(&ty)
                || super::provided(self.snapshot, ty).is_some_and(crate::hir::builtin::is_error)
            {
                return true;
            }
            pending.extend(self.snapshot.base_types.get(&ty).into_iter().flatten());
            pending.extend(self.hierarchy.made_at(ty));
            pending.extend(self.snapshot.polymorphic_this_constraint(ty));
            let written = self
                .class_declaration_at(ty)
                .and_then(|declaration| super::instance_type_of(self.snapshot, declaration))
                .filter(|written| *written != ty);
            pending.extend(written);
        }
        false
    }

    /// A known stored intrinsic still calls through its value. Its question
    /// must be visible to the presence census before that callable is emitted.
    fn observed_key_call(&self, id: NodeId) -> Option<OwnKeyCall> {
        self.key_call(id).or_else(|| {
            let site = self.call_site(id)?;
            let (method, member) = self.member_access(self.through_parentheses(site.callee))?;
            if member != "call"
                || self.intrinsic_binding(method) != Some(super::realm_functions::HAS_OWN_PROPERTY)
            {
                return None;
            }
            let [receiver, key] = *site.arguments(self).as_slice() else {
                return None;
            };
            (!matches!(self.kind_of(receiver), Some(syntax::SPREAD_ELEMENT))
                && !matches!(self.kind_of(key), Some(syntax::SPREAD_ELEMENT)))
            .then_some(OwnKeyCall {
                receiver,
                key,
                question: Question::Own,
                borrowed: true,
            })
        })
    }

    pub(super) fn key_call(&self, id: NodeId) -> Option<OwnKeyCall> {
        let site = self.call_site(id)?;
        let arguments = site.arguments(self);
        if arguments
            .iter()
            .any(|argument| self.kind_of(*argument) == Some(syntax::SPREAD_ELEMENT))
        {
            return None;
        }
        let callee = self.through_parentheses(site.callee);
        if let [receiver, key] = *arguments.as_slice() {
            if self
                .builtin_global_member(callee)
                .is_some_and(|(global, member)| global.name == "Object" && member == "hasOwn")
            {
                return Some(OwnKeyCall {
                    receiver,
                    key,
                    question: Question::Own,
                    borrowed: false,
                });
            }
            let (method, call) = self.member_access(callee)?;
            let (holder, method) = self.member_access(self.through_parentheses(method))?;
            return (call == "call" && self.has_the_first_prototype(holder))
                .then(|| asked_by(&method))
                .flatten()
                .map(|question| OwnKeyCall {
                    receiver,
                    key,
                    question,
                    borrowed: true,
                });
        }
        let [key] = *arguments.as_slice() else {
            return None;
        };
        let (receiver, method) = self.member_access(callee)?;
        let question = asked_by(&method)?;
        // A method of that name that the program declares is called.
        let declared = self
            .snapshot
            .call_targets
            .get(&id)
            .is_some_and(|target| target.callee.is_some());
        (!declared).then_some(OwnKeyCall {
            receiver,
            key,
            question,
            borrowed: false,
        })
    }

    /// The standard method read as a value from a receiver that has no
    /// override. The empty literal needs no object when only its method is read.
    pub(super) fn own_key_function_read(&self, at: NodeId) -> Option<NodeId> {
        let (holder, method) = self.member_access(self.through_assertions(at))?;
        (method == "hasOwnProperty" && self.has_the_first_prototype(holder)).then_some(holder)
    }

    /// Whether `Object.prototype`'s methods are read off `holder` whatever the
    /// program does: `Object.prototype`, `Object` and `{}`.
    fn has_the_first_prototype(&self, holder: NodeId) -> bool {
        let holder = self.through_parentheses(holder);
        if self.kind_of(holder) == Some(syntax::OBJECT_LITERAL_EXPRESSION) {
            return self.children(holder).is_empty();
        }
        self.builtin_global_reference(holder)
            .is_some_and(|global| global.name == "Object")
            || self
                .builtin_global_member(holder)
                .is_some_and(|(global, member)| global.name == "Object" && member == "prototype")
    }

    /// Whether only the run knows the key `node` is.
    pub(super) fn key_is_computed(&self, node: NodeId) -> bool {
        self.private_name_key(node).is_none() && self.checked_expression_key(node).is_none()
    }

    /// The receiver and the key of a question at `id`, `in` among them.
    fn key_question(&self, id: NodeId) -> Option<(NodeId, NodeId)> {
        self.in_question(id).or_else(|| {
            self.observed_key_call(id)
                .map(|call| (call.receiver, call.key))
        })
    }

    fn in_question(&self, id: NodeId) -> Option<(NodeId, NodeId)> {
        if self.kind_of(id) != Some(syntax::BINARY_EXPRESSION) {
            return None;
        }
        let [key, operator, object] = *self.children(id).as_slice() else {
            return None;
        };
        (self.kind_of(operator) == Some(syntax::IN_KEYWORD)).then_some((object, key))
    }

    /// Whether a question at `at` may throw because what it asks is no object:
    /// a receiver whose type the run settles.
    pub(super) fn key_question_can_raise(&self, at: NodeId) -> bool {
        self.key_question(at).is_some_and(|(receiver, key)| {
            let nullable = (self.key_call(at).is_some_and(|call| call.borrowed)
                || self.in_on_a_function(receiver))
                && self
                    .absences_of(receiver)
                    .is_none_or(|absent| !absent.is_empty());
            nullable || self.key_is_computed(key) && self.type_of(receiver) == Some(HirType::Erased)
        })
    }
}

/// Add to `keys` every name a question of the program asks for, but for those
/// an `in` or an `Object.hasOwn` writes out, which are there already: the ones
/// other spellings write, and for a computed key every optional property of
/// what it may be asked of. Each one's presence is then recorded as it is
/// written ([`crate::hir::presence`]).
///
/// An object header has room for [`BITS`] of them. A type a computed key alone
/// would fill past that keeps the names it had, and asking it for one of the
/// others stops by name.
pub(super) fn questioned_keys(probe: &FuncBuilder, keys: &mut FxHashSet<String>) {
    if !keys.contains("cause") && probe.an_error_is_asked_for("cause") {
        keys.insert("cause".to_owned());
    }
    let snapshot = probe.snapshot;
    let mut asked: Vec<NodeId> = Vec::new();
    for id in (0..snapshot.nodes.len()).filter_map(|at| u32::try_from(at).ok().map(NodeId)) {
        if let Some((receiver, _)) = probe.open_key_nodes(id) {
            asked.push(receiver);
            continue;
        }
        let Some((receiver, key)) = probe.key_question(id) else {
            continue;
        };
        if probe.key_is_computed(key) {
            // A dictionary, an array or a string is asked itself, and reads no bit.
            if matches!(
                probe.type_of(receiver),
                None | Some(HirType::Erased | HirType::Managed(ManagedType::Object(_)))
            ) {
                asked.push(receiver);
            }
        } else if let Some(super::PropertyKey::Name(name)) = probe.checked_expression_key(key) {
            keys.insert(name);
        }
    }
    if asked.is_empty() {
        return;
    }
    let held = HeldMembers::collect(probe);
    let mut reached: FxHashSet<TypeId> = FxHashSet::default();
    for receiver in asked {
        match snapshot
            .node_types
            .get(&receiver)
            .and_then(|ty| settled_objects(snapshot, *ty))
        {
            Some(faces) => {
                reached.extend(faces.iter().flat_map(|face| held.held_as(snapshot, *face)));
            }
            None => reached.extend(held.objects()),
        }
    }
    let mut computed: FxHashSet<String> = reached
        .iter()
        .flat_map(|ty| optional_names(snapshot, *ty))
        .map(str::to_owned)
        .collect();
    let mut crowded: FxHashSet<String> = FxHashSet::default();
    for ty in held.objects() {
        let Some(TypeKind::Object { properties }) =
            snapshot.types.get(ty.0 as usize).map(|record| &record.kind)
        else {
            continue;
        };
        let kept = || {
            properties
                .iter()
                .filter_map(|property| property.name.public_name())
                .filter(|name| keys.contains(*name) || computed.contains(*name))
        };
        if kept().count() > BITS as usize {
            crowded.extend(kept().map(str::to_owned));
        }
    }
    computed.retain(|name| !crowded.contains(name));
    keys.extend(computed);
}

fn optional_names(snapshot: &SemanticSnapshot, ty: TypeId) -> impl Iterator<Item = &str> {
    let properties = match snapshot.types.get(ty.0 as usize).map(|record| &record.kind) {
        Some(TypeKind::Object { properties }) => properties.as_slice(),
        _ => &[],
    };
    properties
        .iter()
        .filter(|property| property.optional)
        .filter_map(|property| property.name.public_name())
}

/// The object types a value of type `ty` is one of, where its type says: `None`
/// for `any`, `object`, a type parameter and what else any object may be.
pub(super) fn settled_objects(snapshot: &SemanticSnapshot, ty: TypeId) -> Option<Vec<TypeId>> {
    let mut objects = Vec::new();
    let mut pending = vec![ty];
    while let Some(at) = pending.pop() {
        match &snapshot.types.get(at.0 as usize)?.kind {
            TypeKind::Object { properties } if properties.is_empty() => return None,
            TypeKind::Object { .. } => objects.push(at),
            TypeKind::Union(members) => pending.extend(members.iter().rev()),
            TypeKind::TypeParameter {
                constraint: Some(constraint),
                is_this: true,
                ..
            } => pending.push(*constraint),
            TypeKind::Undefined
            | TypeKind::Null
            | TypeKind::Boolean
            | TypeKind::Number
            | TypeKind::String
            | TypeKind::BigInt
            | TypeKind::Symbol
            | TypeKind::UniqueSymbol
            | TypeKind::Literal(_)
            | TypeKind::Array(_) => {}
            _ => return None,
        }
    }
    Some(objects)
}
