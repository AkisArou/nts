//! Whether an object has a key: `Object.hasOwn(o, k)`, `o.hasOwnProperty(k)`,
//! `Object.prototype.hasOwnProperty.call(o, k)`, `propertyIsEnumerable` in the
//! same spellings, and `k in o`, for a key only the run knows.
//!
//! **The object's own layout answers, not the type it is held at.** What the
//! object may be is a closed set ([`super::layout_keys`]): its descriptor says
//! which of them it is, the key becomes a position among that one's names
//! ([`OpKind::KeyIndex`]), and an optional property's presence bit says whether
//! it is there. An object that is none of them stops by name. A key and an
//! object both known while compiling are a constant.
//!
//! A key written in the source asks the same question of the same set, and only
//! where the kinds of object differ is anything tested: elsewhere it is the
//! constant or the presence bit its type always gave it.

use std::sync::Arc;

use super::key_answers::{Asked, Inquiry};
use super::keyed_fields::POSITION;
use super::layout_keys::{Has, Keys, Kind, Reach};
use super::own_key_calls::{OwnKeyCall, Question};
use super::property_keys::{self, OBJECT_PROTOTYPE_MEMBERS};
use super::property_presence::PRESENCE_INDEX;
use super::{
    BinOp, BlockId, ClassTest, Declares, Diagnostic, FuncBuilder, HirType, ManagedType, NodeId,
    OpKind, PropertyKey, Terminator, TypeId, TypeKind, UnOp, ValueId,
};
use crate::hir::builtin::ElementKind;
use crate::hir::features::{RealmKey, RealmObject, compiler_realm_object};
use crate::hir::key_names::KeyNames;
use crate::hir::tags;
use nts_semantic_schema::WellKnownSymbol;

mod function_keys;

pub(super) const FUNCTION_PROTOTYPE_MEMBERS: [&str; 5] =
    ["apply", "arguments", "bind", "call", "caller"];

/// A key, evaluated and not yet converted to a property key.
#[derive(Debug, Clone)]
enum Key {
    /// The name the source writes.
    Name(String),
    /// The one symbol the source names.
    Symbol(TypeId),
    /// A symbol only the run knows.
    AnySymbol,
    /// A string.
    Text(ValueId),
    /// A tagged value, which its conversion may make a string or a symbol.
    Any(ValueId),
}

/// What a question is asked of: the expression, and its value.
#[derive(Debug, Clone, Copy)]
struct Subject {
    node: NodeId,
    value: ValueId,
}

/// The kinds of object an answer tells apart.
enum Kinds {
    /// Each with its names, one of which the run asks for.
    Listed(Vec<Kind<Keys>>),
    /// Each with whether it has the key the source writes.
    Settled(Vec<Kind<Has>>),
}

impl Kinds {
    fn is_empty(&self) -> bool {
        match self {
            Self::Listed(kinds) => kinds.is_empty(),
            Self::Settled(kinds) => kinds.is_empty(),
        }
    }
}

impl FuncBuilder<'_> {
    /// `Object.hasOwn(o, k)` and `f.call(o, k)`.
    pub(super) fn lower_own_key_call(
        &mut self,
        id: NodeId,
        call: OwnKeyCall,
    ) -> Result<ValueId, Diagnostic> {
        let value = self.lower_expression(call.receiver)?;
        let subject = Subject {
            node: call.receiver,
            value,
        };
        self.ask_of(id, subject, call)
    }

    /// Uniform callable entry for a borrowed hasOwnProperty held as a value.
    pub(super) fn lower_extracted_has_own_property(
        &mut self,
        id: NodeId,
        receiver: ValueId,
        key: ValueId,
    ) -> Result<ValueId, Diagnostic> {
        self.answer_question(
            id,
            Subject {
                node: id,
                value: receiver,
            },
            id,
            Key::Any(key),
            Question::Own,
        )
    }

    /// `o.hasOwnProperty(k)` and `o.propertyIsEnumerable(k)` on `receiver`,
    /// which is there. `None` for a receiver that has no answer here, and for
    /// one whose class may declare a method of that name.
    pub(super) fn own_key_method(
        &mut self,
        id: NodeId,
        receiver: ValueId,
        receiver_node: NodeId,
    ) -> Option<Result<ValueId, Diagnostic>> {
        let call = self.key_call(id).filter(|call| !call.borrowed)?;
        let subject = Subject {
            node: receiver_node,
            value: receiver,
        };
        if self.function_keys(subject).is_some() {
            return Some(self.ask_of(id, subject, call));
        }
        let asked = match &self.values[receiver.0 as usize].ty {
            HirType::Managed(ManagedType::Object(ty)) => self.lists_its_keys(*ty),
            HirType::Managed(
                ManagedType::Table(_, _)
                | ManagedType::Array(_)
                | ManagedType::View(_)
                | ManagedType::String,
            )
            | HirType::Erased => true,
            _ => false,
        };
        let method = match call.question {
            Question::Enumerable => "propertyIsEnumerable",
            _ => "hasOwnProperty",
        };
        if !asked || self.may_declare_itself(receiver_node, receiver, method) {
            return None;
        }
        Some(self.ask_of(id, subject, call))
    }

    /// Whether an object `object` may be has a `method` of its own or of its
    /// class.
    fn may_declare_itself(&self, node: NodeId, object: ValueId, method: &str) -> bool {
        if !matches!(
            self.values[object.0 as usize].ty,
            HirType::Erased | HirType::Managed(ManagedType::Object(_))
        ) {
            return false;
        }
        let held = self.held_members();
        let Some(held) = held.get() else {
            return true;
        };
        let has = |ty: &TypeId| held.some_has(*ty, method);
        match self.reach_of(node, object) {
            Reach::Any => held.objects().iter().any(has),
            Reach::Held(faces) => faces
                .iter()
                .any(|face| held.held_as(self.snapshot, *face).iter().any(has)),
        }
    }

    /// Whether the keys of an object of type `ty` are its layout's names: not a
    /// function, a boxed primitive, a tuple, or a module.
    fn lists_its_keys(&self, ty: TypeId) -> bool {
        self.hierarchy.names_an_error(ty)
            || super::primitive_wrapper::Wrapper::of(ty).is_none()
                && !crate::hir::is_closure_type(ty)
                && super::module_of_namespace(self.snapshot, ty).is_none()
                && matches!(
                    self.snapshot
                        .types
                        .get(ty.0 as usize)
                        .map(|record| &record.kind),
                    Some(TypeKind::Object { .. })
                )
    }

    fn ask_of(
        &mut self,
        id: NodeId,
        subject: Subject,
        call: OwnKeyCall,
    ) -> Result<ValueId, Diagnostic> {
        if let HirType::Managed(ManagedType::Table(_, _)) = self.values[subject.value.0 as usize].ty
            && !call.borrowed
        {
            let key = self.lower_expecting(call.key, &HirType::Erased)?;
            let key = property_keys::capture(self, call.key, key)?;
            return property_keys::apply(self, id, subject.value, key, property_keys::Action::Has);
        }
        if call.borrowed
            && matches!(self.values[subject.value.0 as usize].ty,
                HirType::Managed(ManagedType::Object(ty)) if crate::hir::is_closure_type(ty))
            && self.function_keys(subject).is_none()
        {
            return Err(self.no_list_of_keys(id, subject));
        }
        let key = self.evaluated_key(call.key)?;
        if (call.borrowed || self.function_keys(subject).is_some())
            && self.values[subject.value.0 as usize].ty != HirType::Erased
        {
            self.require_there(id, subject)?;
        }
        self.answer_question(id, subject, call.key, key, call.question)
    }

    /// `key in object` for a key only the run knows, or a symbol.
    pub(super) fn lower_in_by_a_computed_key(
        &mut self,
        id: NodeId,
        (key_node, object): (NodeId, NodeId),
    ) -> Result<ValueId, Diagnostic> {
        let key = self.evaluated_key(key_node)?;
        let value = self.lower_expression(object)?;
        let subject = Subject {
            node: object,
            value,
        };
        self.answer_question(id, subject, key_node, key, Question::Member)
    }

    /// Evaluate a key. Its conversion to a property key comes after the object
    /// it is asked of is known to be one.
    fn evaluated_key(&mut self, node: NodeId) -> Result<Key, Diagnostic> {
        match self.checked_expression_key(node) {
            Some(PropertyKey::Name(name)) => {
                self.lower_selected_public_key(node, &name)?;
                return Ok(Key::Name(name));
            }
            Some(PropertyKey::Symbol(symbol)) => {
                self.lower_expression(node)?;
                return Ok(Key::Symbol(symbol));
            }
            _ => {}
        }
        let value = self.lower_expression(node)?;
        Ok(match self.values[value.0 as usize].ty {
            HirType::Managed(ManagedType::Symbol) => Key::AnySymbol,
            HirType::Managed(ManagedType::String)
            | HirType::Float { .. }
            | HirType::Int { .. }
            | HirType::Bool
            | HirType::BigInt => Key::Text(self.as_string(node, value)?),
            _ => Key::Any(property_keys::capture(self, node, value)?),
        })
    }

    fn answer_question(
        &mut self,
        id: NodeId,
        subject: Subject,
        key_node: NodeId,
        key: Key,
        question: Question,
    ) -> Result<ValueId, Diagnostic> {
        if question != Question::Enumerable
            && let HirType::Managed(ManagedType::Object(ty)) =
                self.values[subject.value.0 as usize].ty
            && self.is_a_declared_class(ty)
        {
            return self.answer_class_key(id, subject, key, question);
        }
        if !matches!(key, Key::Symbol(_) | Key::AnySymbol) {
            let cases = self.json_record_cases(id, subject.value, subject.node);
            if !cases.is_empty() {
                let origin = self.origin(id);
                return self.over_json_records(
                    subject.value,
                    cases,
                    &HirType::Bool,
                    &origin,
                    |lower, record, _, _, _| {
                        lower.json_key_question(id, key_node, &key, record, question)
                    },
                    |lower| {
                        lower.answer_layout_question(id, subject, key_node, key.clone(), question)
                    },
                );
            }
        }
        self.answer_layout_question(id, subject, key_node, key, question)
    }

    fn answer_class_key(
        &mut self,
        id: NodeId,
        subject: Subject,
        key: Key,
        question: Question,
    ) -> Result<ValueId, Diagnostic> {
        if !matches!(&key, Key::Name(_))
            && let Some(function) = self.function_keys(subject)
        {
            return self.answer_function_key(id, subject, key, question, function);
        }
        if question == Question::Member {
            self.require_member_receiver(id, subject, &key)?;
        }
        if let Key::Name(name) = key {
            return self.class_has_name(id, subject.node, &name, question);
        }
        self.by_key(
            id,
            key,
            |lower, text| lower.class_has_text(id, subject.node, text, question),
            |lower, _| {
                let always = lower.truth(id, true);
                lower.stop_when(id, always, "a symbol key asked of a class");
                Ok(lower.truth(id, false))
            },
        )
    }

    fn json_key_question(
        &mut self,
        id: NodeId,
        key_node: NodeId,
        key: &Key,
        record: ValueId,
        question: Question,
    ) -> Result<ValueId, Diagnostic> {
        if question != Question::Member {
            let key = self.key_value(key_node, key.clone())?;
            return property_keys::apply(self, id, record, key, property_keys::Action::Has);
        }
        let origin = self.origin(id);
        match key {
            Key::Name(name) => {
                if OBJECT_PROTOTYPE_MEMBERS.contains(&name.as_str()) {
                    return Ok(self.truth(id, true));
                }
                let key = self.key_value(key_node, key.clone())?;
                Ok(self.json_record_has(record, key, &origin))
            }
            Key::Text(text) => {
                let key = self.erased(*text, super::Absent::Impossible, &origin);
                Ok(self.in_json_record(id, (record, *text, key)))
            }
            Key::Any(key) => property_keys::by_property_key(
                self,
                id,
                *key,
                HirType::Bool,
                |lower, key| {
                    let text = lower.push(
                        OpKind::unerase(key),
                        HirType::Managed(ManagedType::String),
                        origin.clone(),
                    );
                    Ok(lower.in_json_record(id, (record, text, key)))
                },
                |lower| Ok(Some(lower.truth(id, false))),
            ),
            Key::Symbol(_) | Key::AnySymbol => Ok(self.truth(id, false)),
        }
    }

    fn in_json_record(
        &mut self,
        id: NodeId,
        (record, text, key): (ValueId, ValueId, ValueId),
    ) -> ValueId {
        let origin = self.origin(id);
        let own = self.json_record_has(record, key, &origin);
        let position = self.place_among(id, text, OBJECT_PROTOTYPE_MEMBERS.to_vec());
        let inherited = self.compare_position(id, BinOp::Ge, position, 0);
        self.bool_join(own, inherited, true, &origin)
    }

    pub(super) fn in_by_name(
        &mut self,
        id: NodeId,
        (key_node, node): (NodeId, NodeId),
        key: &str,
    ) -> Result<ValueId, Diagnostic> {
        let value = self.lower_expression(node)?;
        self.answer_question(
            id,
            Subject { node, value },
            key_node,
            Key::Name(key.to_owned()),
            Question::Member,
        )
    }

    fn answer_layout_question(
        &mut self,
        id: NodeId,
        subject: Subject,
        key_node: NodeId,
        key: Key,
        question: Question,
    ) -> Result<ValueId, Diagnostic> {
        if let Some(function) = self.function_keys(subject) {
            return self.answer_function_key(id, subject, key, question, function);
        }
        match self.values[subject.value.0 as usize].ty.clone() {
            HirType::Managed(ManagedType::Object(ty)) if self.lists_its_keys(ty) => match key {
                Key::Name(name) if question != Question::Member => {
                    self.own_by_name(id, subject, ty, &name, question)
                }
                key => self.object_has(id, subject, key, question),
            },
            HirType::Managed(ManagedType::Object(ty)) => match key {
                Key::Name(name) if question == Question::Own => {
                    self.own_as_held(id, subject.value, ty, &name)
                }
                _ => Err(self.no_list_of_keys(id, subject)),
            },
            HirType::Erased => {
                if question == Question::Member {
                    self.require_an_object(
                        id,
                        subject.value,
                        "Cannot use 'in' operator to search for a key in a value that is not an \
                         object",
                    )?;
                }
                self.object_has(id, subject, key, question)
            }
            HirType::Managed(ManagedType::Table(_, _)) => {
                let key = self.key_value(key_node, key)?;
                let action = if question == Question::Member {
                    property_keys::Action::In
                } else {
                    property_keys::Action::Has
                };
                property_keys::apply(self, id, subject.value, key, action)
            }
            HirType::Managed(ManagedType::Array(_) | ManagedType::View(_)) => {
                self.element_or_member(id, subject, key, question)
            }
            HirType::Managed(ManagedType::String) if question != Question::Member => {
                self.element_or_member(id, subject, key, question)
            }
            _ => Err(self.no_list_of_keys(id, subject)),
        }
    }

    fn no_list_of_keys(&self, id: NodeId, subject: Subject) -> Diagnostic {
        let held = self.snapshot.node_types.get(&subject.node).map_or_else(
            || "a value".to_owned(),
            |ty| super::describe(self.snapshot, *ty),
        );
        self.unsupported(
            id,
            &format!("whether {held} has a key: what it holds is not a list of names here"),
        )
    }

    /// The key as the tagged value a table is asked with.
    fn key_value(&mut self, node: NodeId, key: Key) -> Result<ValueId, Diagnostic> {
        match key {
            Key::Any(value) => Ok(value),
            Key::Symbol(_) | Key::AnySymbol => {
                Err(self.unsupported(node, "a symbol asked of a string-keyed record"))
            }
            Key::Name(name) => {
                let text = self.text(node, &name);
                Ok(self.erased(text, super::Absent::Impossible, &self.origin(node)))
            }
            Key::Text(text) => Ok(self.erased(text, super::Absent::Impossible, &self.origin(node))),
        }
    }

    fn text(&mut self, at: NodeId, text: &str) -> ValueId {
        self.push(
            OpKind::ConstString(text.to_owned().into()),
            HirType::Managed(ManagedType::String),
            self.origin(at),
        )
    }

    fn truth(&mut self, at: NodeId, value: bool) -> ValueId {
        self.push(OpKind::ConstBool(value), HirType::Bool, self.origin(at))
    }

    /// `f.call(o, k)` on an `o` that may be missing.
    fn require_there(&mut self, id: NodeId, subject: Subject) -> Result<(), Diagnostic> {
        if matches!(
            self.values[subject.value.0 as usize].kind,
            OpKind::ClosureStatic
        ) {
            return Ok(());
        }
        let Some(absent) = self.absence_of(subject.node, subject.value) else {
            return Ok(());
        };
        let (missing, there) = (self.new_block(), self.new_block());
        self.branch_empty(absent, missing, there);
        self.switch_to(missing);
        self.throw_missing(id)?;
        self.switch_to(there);
        Ok(())
    }

    /// The same, of a value only the run knows.
    fn require_a_value(&mut self, id: NodeId, value: ValueId) -> Result<(), Diagnostic> {
        let origin = self.origin(id);
        let tag = self.primitive_tag(id, value);
        let missing = self.new_block();
        for absent in [tags::UNDEFINED, tags::NULL] {
            let is = self.compare_tag(tag, BinOp::Eq, absent, &origin);
            let next = self.new_block();
            self.branch_empty(is, missing, next);
            self.switch_to(next);
        }
        let there = self.current;
        self.switch_to(missing);
        self.throw_missing(id)?;
        self.switch_to(there);
        Ok(())
    }

    fn throw_missing(&mut self, id: NodeId) -> Result<(), Diagnostic> {
        self.throw_provided_error(
            id,
            "TypeError",
            "Cannot convert undefined or null to object",
        )?;
        if !self.is_terminated() {
            self.terminate(Terminator::Unreachable);
        }
        Ok(())
    }

    /// Answer by what the key is once it is a property key: `named` for a
    /// string, `of_symbol` for a symbol, which one where the source says.
    fn by_key(
        &mut self,
        id: NodeId,
        key: Key,
        named: impl FnOnce(&mut Self, ValueId) -> Result<ValueId, Diagnostic>,
        of_symbol: impl FnOnce(&mut Self, Option<TypeId>) -> Result<ValueId, Diagnostic>,
    ) -> Result<ValueId, Diagnostic> {
        match key {
            Key::Name(name) => {
                let text = self.text(id, &name);
                named(self, text)
            }
            Key::Text(text) => named(self, text),
            Key::Symbol(symbol) => of_symbol(self, Some(symbol)),
            Key::AnySymbol => of_symbol(self, None),
            Key::Any(key) => property_keys::by_property_key(
                self,
                id,
                key,
                HirType::Bool,
                |builder, key| {
                    let text = builder.push(
                        OpKind::unerase(key),
                        HirType::Managed(ManagedType::String),
                        builder.origin(id),
                    );
                    named(builder, text)
                },
                |builder| of_symbol(builder, None).map(Some),
            ),
        }
    }

    /// The question of an object with a fixed layout, or of a value only the
    /// run knows.
    fn object_has(
        &mut self,
        id: NodeId,
        subject: Subject,
        key: Key,
        question: Question,
    ) -> Result<ValueId, Diagnostic> {
        let reach = self.reach_of(subject.node, subject.value);
        let of = |asked| Inquiry {
            question,
            asked,
            reach: reach.clone(),
        };
        if let Key::Name(name) = key {
            return self.answer_inquiry(id, subject, &of(Asked::Name(name)), None);
        }
        self.by_key(
            id,
            key,
            |builder, text| builder.answer_inquiry(id, subject, &of(Asked::Text), Some(text)),
            |builder, symbol| builder.answer_inquiry(id, subject, &of(Asked::Symbol(symbol)), None),
        )
    }

    /// Answer `inquiry` by the function its sites share
    /// ([`super::key_answers`]), but where nothing is tested to answer it: of an
    /// object just made here, and of a name the type `subject` is held at
    /// answers for every kind of object it may be.
    fn answer_inquiry(
        &mut self,
        id: NodeId,
        subject: Subject,
        inquiry: &Inquiry,
        text: Option<ValueId>,
    ) -> Result<ValueId, Diagnostic> {
        let object = subject.value;
        if self.values[object.0 as usize].ty == HirType::Erased
            && inquiry.question != Question::Member
        {
            self.require_a_value(id, object)?;
        }
        if self.known_allocation(object).is_some() {
            return self.answer_here(id, object, inquiry, text);
        }
        if inquiry.question == Question::Member
            && let Asked::Name(name) = &inquiry.asked
            && matches!(inquiry.reach, Reach::Held(_))
            && matches!(
                self.values[object.0 as usize].ty,
                HirType::Managed(ManagedType::Object(_))
            )
            && self
                .absences_of(subject.node)
                .is_some_and(|absent| absent.is_empty())
            && let Some(has) = self.uniform_membership(id, object, &inquiry.reach, name)
        {
            return Ok(self.said(id, object, has));
        }
        if let Asked::Name(name) = &inquiry.asked
            && let Some(ty) = self.says_of_names(object, inquiry)
            && !self.is_answered(inquiry, object)
            && self.kinds_asked(id, object, inquiry)?.is_empty()
        {
            return self.own_as_held(id, object, ty, name);
        }
        Ok(self.call_an_answer(id, inquiry, object, text))
    }

    /// A named question needs no dispatch if all receiver layouts answer
    /// with the same constant or with the same bit of their header.
    fn uniform_membership(
        &mut self,
        id: NodeId,
        object: ValueId,
        reach: &Reach,
        name: &str,
    ) -> Option<Has> {
        let kinds = self.kinds_by_name(id, object, reach, name, Question::Member);
        let has = kinds.first()?.keys;
        (matches!(has, Has::Constant(_) | Has::Bit(_)) && kinds.iter().all(|kind| kind.keys == has))
            .then_some(has)
    }

    /// Write the whole of an answer.
    pub(super) fn answer_here(
        &mut self,
        id: NodeId,
        object: ValueId,
        inquiry: &Inquiry,
        text: Option<ValueId>,
    ) -> Result<ValueId, Diagnostic> {
        let kinds = self.kinds_asked(id, object, inquiry)?;
        self.answer_by_kinds(id, object, inquiry, kinds, text)
    }

    /// The type `object` is held at, where the type says most of whether an
    /// object has the name asked for.
    fn says_of_names(&self, object: ValueId, inquiry: &Inquiry) -> Option<TypeId> {
        match self.values[object.0 as usize].ty {
            HirType::Managed(ManagedType::Object(ty)) if inquiry.question != Question::Member => {
                Some(ty)
            }
            _ => None,
        }
    }

    /// The kinds of object that have to be told apart to answer `inquiry`.
    fn kinds_asked(
        &mut self,
        id: NodeId,
        object: ValueId,
        inquiry: &Inquiry,
    ) -> Result<Kinds, Diagnostic> {
        let Inquiry {
            question,
            asked,
            reach,
        } = inquiry;
        Ok(match asked {
            Asked::Text => Kinds::Listed(self.kinds_of_object(id, object, reach, *question)),
            Asked::Read | Asked::ReadFixed(_) | Asked::Write(_) => {
                unreachable!("a field access is lowered by the answer registry")
            }
            Asked::Symbol(symbol) => {
                Kinds::Settled(self.kinds_by_symbol(id, object, reach, *question, *symbol))
            }
            Asked::Name(name) => {
                let says = self.says_of_names(object, inquiry);
                if let Some(ty) = says {
                    self.require_layout_property_names(id, ty)?;
                }
                let mut kinds = self.kinds_by_name(id, object, reach, name, *question);
                if let Some(ty) = says {
                    let held = self.held_as_says(ty, name, *question);
                    for at in (0..kinds.len()).rev() {
                        if Some(kinds[at].keys) == held && !self.told_from_a_later(&kinds, at) {
                            kinds.remove(at);
                        }
                    }
                }
                Kinds::Settled(kinds)
            }
        })
    }

    fn answer_by_kinds(
        &mut self,
        id: NodeId,
        object: ValueId,
        inquiry: &Inquiry,
        kinds: Kinds,
        text: Option<ValueId>,
    ) -> Result<ValueId, Diagnostic> {
        let question = inquiry.question;
        if let (Asked::Name(name), Kinds::Settled(kinds)) = (&inquiry.asked, &kinds)
            && let Some(ty) = self.says_of_names(object, inquiry)
        {
            return self.answer_as_held(id, (object, ty), name, question, kinds.clone());
        }
        let text = match &inquiry.asked {
            Asked::Name(name) => Some(self.text(id, name)),
            Asked::Text
            | Asked::Read
            | Asked::ReadFixed(_)
            | Asked::Write(_)
            | Asked::Symbol(_) => text,
        };
        let otherwise = |builder: &mut Self| builder.of_no_known_kind(id, object, text, question);
        match kinds {
            Kinds::Listed(kinds) => {
                let text = text.expect("a key only the run knows is given");
                let each =
                    |builder: &mut Self, keys: &Keys| builder.look_up(id, object, text, keys);
                self.over_kinds(id, object, HirType::Bool, kinds, each, otherwise)
            }
            Kinds::Settled(kinds) => {
                let each = |builder: &mut Self, has: &Has| Ok(builder.said(id, object, *has));
                self.over_kinds(id, object, HirType::Bool, kinds, each, otherwise)
            }
        }
    }

    /// Answer as the type `object` is held at says, but for `kinds`, of which it
    /// is wrong.
    fn answer_as_held(
        &mut self,
        id: NodeId,
        (object, ty): (ValueId, TypeId),
        name: &str,
        question: Question,
        kinds: Vec<Kind<Has>>,
    ) -> Result<ValueId, Diagnostic> {
        if kinds.is_empty() {
            return self.own_as_held(id, object, ty, name);
        }
        let held = self.held_as_says(ty, name, question);
        self.over_kinds(
            id,
            object,
            HirType::Bool,
            kinds,
            |builder, has| Ok(builder.said(id, object, *has)),
            |builder| {
                if held.is_none() {
                    builder.stop_at_an_unknown_kind(id);
                    return Ok(None);
                }
                builder.own_as_held(id, object, ty, name).map(Some)
            },
        )
    }

    /// The kinds of object `object` may be, each with whether it has `name`.
    fn kinds_by_name(
        &mut self,
        id: NodeId,
        object: ValueId,
        reach: &Reach,
        name: &str,
        question: Question,
    ) -> Vec<Kind<Has>> {
        let required = self.required_by(reach, name);
        let mut found: Vec<Kind<Has>> = Vec::new();
        for kind in self.kinds_of_object(id, object, reach, question) {
            let mut has = kind.keys.has(name);
            let special = kind.keys.special.iter().any(|(key, _)| key == name);
            // Its type says that it is there, whatever its bit is kept for.
            if !special && required && matches!(has, Has::Bit(_)) {
                has = Has::Constant(true);
            }
            // A field that some statement writes after the object was made, or
            // an error's `message`: its type says it is there.
            if !special
                && has == Has::Unsure
                && kind.classes.iter().any(|ty| self.has_a_field(*ty, name))
            {
                has = Has::Constant(true);
            }
            match found
                .last_mut()
                .filter(|last| last.keys == has && last.test == kind.test)
            {
                Some(last) => last.classes.extend(kind.classes),
                None => found.push(Kind {
                    classes: kind.classes,
                    test: kind.test,
                    keys: has,
                }),
            }
        }
        found
    }

    fn has_a_field(&self, ty: TypeId, name: &str) -> bool {
        self.layouts
            .iter()
            .find(|layout| layout.types.contains(&ty))
            .is_some_and(|layout| layout.fields.iter().any(|field| field.name.is_name(name)))
    }

    /// `Object.hasOwn(o, "k")` and its other spellings, on an object held at
    /// `ty`. What the type says is the answer, but for the kinds of object it
    /// is wrong of.
    fn own_by_name(
        &mut self,
        id: NodeId,
        subject: Subject,
        ty: TypeId,
        name: &str,
        question: Question,
    ) -> Result<ValueId, Diagnostic> {
        if question == Question::Own && name == "name" && self.hierarchy.names_an_error(ty) {
            return self.an_error_has_its_own_name(id, subject.value, ty);
        }
        let inquiry = Inquiry {
            question,
            asked: Asked::Name(name.to_owned()),
            reach: self.reach_of(subject.node, subject.value),
        };
        self.answer_inquiry(id, subject, &inquiry, None)
    }

    /// Whether the test of a kind after the one at `at` may pass its objects.
    fn told_from_a_later(&self, kinds: &[Kind<Has>], at: usize) -> bool {
        kinds[at + 1..].iter().any(|later| {
            self.extends_one_of(&kinds[at].classes, &later.classes)
                || later.test == ClassTest::Layout
                    && kinds[at].classes.iter().any(|mine| {
                        later
                            .classes
                            .iter()
                            .any(|theirs| self.laid_out_alike(*mine, *theirs))
                    })
        })
    }

    /// What the type an object is held at says of `name`: nothing for a method
    /// it declares as a signature, which a literal has and an instance inherits.
    fn held_as_says(&self, ty: TypeId, name: &str, question: Question) -> Option<Has> {
        let key = PropertyKey::Name(name.to_owned());
        if question == Question::Enumerable && self.hierarchy.names_an_error(ty) {
            return None;
        }
        if self.declares(ty, &key) == Declares::Optionally {
            return match self.presence_of_key(ty, &key) {
                Some(crate::hir::presence::Presence::Bit(bit)) => Some(Has::Bit(bit)),
                _ => None,
            };
        }
        if self.has_a_field(ty, name) || self.own_accessor(ty, name) {
            return Some(Has::Constant(true));
        }
        let signature = match self
            .snapshot
            .types
            .get(ty.0 as usize)
            .map(|record| &record.kind)
        {
            Some(TypeKind::Object { properties }) => properties.iter().any(|property| {
                property.name.is_name(name)
                    && !self.declared_with_a_private_name(property)
                    && !self.declared_in_a_class(property)
            }),
            _ => false,
        };
        (!signature).then_some(Has::Constant(false))
    }

    /// Test which kind of object `object` is, and answer `each` for it.
    /// `otherwise` answers for an object that is none of them, or stops.
    pub(super) fn over_kinds<T>(
        &mut self,
        id: NodeId,
        object: ValueId,
        result: HirType,
        kinds: Vec<Kind<T>>,
        mut each: impl FnMut(&mut Self, &T) -> Result<ValueId, Diagnostic>,
        otherwise: impl FnOnce(&mut Self) -> Result<Option<ValueId>, Diagnostic>,
    ) -> Result<ValueId, Diagnostic> {
        if self.known_allocation(object).is_some()
            && let [only] = kinds.as_slice()
        {
            return each(self, &only.keys);
        }
        let origin = self.origin(id);
        let join = self.new_block();
        for kind in kinds {
            let is = self.push(
                OpKind::InstanceOf {
                    value: object,
                    classes: kind.classes,
                    test: kind.test,
                },
                HirType::Bool,
                origin.clone(),
            );
            let (arm, next) = (self.new_block(), self.new_block());
            self.branch_empty(is, arm, next);
            self.switch_to(arm);
            let answer = each(self, &kind.keys)?;
            self.answer_with(join, answer);
            self.switch_to(next);
        }
        if let Some(answer) = otherwise(self)? {
            self.answer_with(join, answer);
        }
        let answer = self.push_block_param(join, result, origin);
        self.switch_to(join);
        Ok(answer)
    }

    pub(super) fn answer_with(&mut self, join: BlockId, answer: ValueId) {
        if !self.is_terminated() {
            self.terminate(Terminator::Jump {
                target: join,
                args: vec![answer],
            });
        }
    }

    fn said(&mut self, id: NodeId, object: ValueId, has: Has) -> ValueId {
        match has {
            Has::Constant(value) => self.truth(id, value),
            Has::Bit(bit) => {
                let index = self.push(
                    OpKind::ConstInt(i128::from(bit)),
                    PRESENCE_INDEX,
                    self.origin(id),
                );
                self.presence_bit(id, object, index)
            }
            Has::ErrorMessage(owner) => {
                let origin = self.origin(id);
                let object = if self.values[object.0 as usize].ty == HirType::Erased {
                    self.push(
                        OpKind::unerase(object),
                        HirType::Managed(ManagedType::Object(owner)),
                        origin.clone(),
                    )
                } else {
                    object
                };
                self.call_runtime(
                    "nts_presence_has_error_message",
                    vec![object],
                    HirType::Bool,
                    &origin,
                )
            }
            Has::Unsure => {
                let always = self.truth(id, true);
                self.stop_when(id, always, NOT_RECORDED);
                self.truth(id, false)
            }
        }
    }

    pub(super) fn presence_bit(&mut self, id: NodeId, object: ValueId, index: ValueId) -> ValueId {
        let helper = if self.values[object.0 as usize].ty == HirType::Erased {
            "nts_presence_has_value"
        } else {
            "nts_presence_has"
        };
        self.call_runtime(helper, vec![object, index], HirType::Bool, &self.origin(id))
    }

    pub(super) fn place_among(&mut self, id: NodeId, text: ValueId, names: Vec<&str>) -> ValueId {
        self.place_among_names(id, text, KeyNames::new(names.into_iter().map(Into::into)))
    }

    pub(super) fn place_among_names(
        &mut self,
        id: NodeId,
        text: ValueId,
        names: KeyNames,
    ) -> ValueId {
        self.push(
            OpKind::KeyIndex {
                key: text,
                names: Arc::new(names),
            },
            POSITION,
            self.origin(id),
        )
    }

    /// Whether `object`, one of those `keys` lists the names of, has `text`.
    fn look_up(
        &mut self,
        id: NodeId,
        object: ValueId,
        text: ValueId,
        keys: &Keys,
    ) -> Result<ValueId, Diagnostic> {
        let names: Vec<&str> = keys
            .recorded
            .iter()
            .chain(&keys.always)
            .chain(&keys.unsure)
            .chain(keys.special.iter().map(|(name, _)| name))
            .map(String::as_str)
            .collect();
        if names.is_empty() && !keys.open {
            return Ok(self.truth(id, false));
        }
        let count = |names: usize| i128::try_from(names).unwrap_or(i128::MAX);
        let recorded = count(keys.recorded.len());
        let sure = recorded + count(keys.always.len());
        let position = self.place_among(id, text, names);
        if keys.special.is_empty() {
            return self.look_up_position(id, object, keys, position, (recorded, sure));
        }
        let join = self.new_block();
        let answer = self.push_block_param(join, HirType::Bool, self.origin(id));
        let first = sure + count(keys.unsure.len());
        for (index, (_, special)) in (first..).zip(&keys.special) {
            let is_key = self.compare_position(id, BinOp::Eq, position, index);
            let (there, other) = (self.new_block(), self.new_block());
            self.branch_empty(is_key, there, other);
            self.switch_to(there);
            let result = self.said(id, object, *special);
            self.answer_with(join, result);
            self.switch_to(other);
        }
        let result = self.look_up_position(id, object, keys, position, (recorded, sure))?;
        self.answer_with(join, result);
        self.switch_to(join);
        Ok(answer)
    }

    fn look_up_position(
        &mut self,
        id: NodeId,
        object: ValueId,
        keys: &Keys,
        position: ValueId,
        (recorded, sure): (i128, i128),
    ) -> Result<ValueId, Diagnostic> {
        if keys.open {
            let other = self.compare_position(id, BinOp::Lt, position, 0);
            self.stop_when(id, other, NOT_RECORDED);
        }
        if !keys.unsure.is_empty() {
            let unsure = self.compare_position(id, BinOp::Ge, position, sure);
            self.stop_when(id, unsure, NOT_RECORDED);
        }
        let listed = self.compare_position(id, BinOp::Ge, position, 0);
        if recorded == 0 {
            return Ok(listed);
        }
        let join = self.new_block();
        let (there, missing) = (self.new_block(), self.new_block());
        self.branch_empty(listed, there, missing);
        self.switch_to(missing);
        let no = self.truth(id, false);
        self.answer_with(join, no);
        self.switch_to(there);
        if sure > recorded {
            let always = self.compare_position(id, BinOp::Ge, position, recorded);
            let (there, asked) = (self.new_block(), self.new_block());
            self.branch_empty(always, there, asked);
            self.switch_to(there);
            let yes = self.truth(id, true);
            self.answer_with(join, yes);
            self.switch_to(asked);
        }
        let mut index = self.coerce(position, &PRESENCE_INDEX, id)?;
        if keys.first_bit > 0 {
            let first = self.push(
                OpKind::ConstInt(i128::from(keys.first_bit)),
                PRESENCE_INDEX,
                self.origin(id),
            );
            index = self.push(
                OpKind::Binary {
                    op: BinOp::Add,
                    lhs: index,
                    rhs: first,
                },
                PRESENCE_INDEX,
                self.origin(id),
            );
        }
        let there = self.presence_bit(id, object, index);
        self.answer_with(join, there);
        let answer = self.push_block_param(join, HirType::Bool, self.origin(id));
        self.switch_to(join);
        Ok(answer)
    }

    fn stop_at_an_unknown_kind(&mut self, id: NodeId) {
        let origin = self.origin(id);
        self.stop_by_name(
            "whether an object has a key, asked of one whose keys this program does not list",
            &origin,
        );
    }

    /// The question of what is none of the objects a layout describes: a table,
    /// a value that is no object, and what only stops.
    fn of_no_known_kind(
        &mut self,
        id: NodeId,
        object: ValueId,
        text: Option<ValueId>,
        question: Question,
    ) -> Result<Option<ValueId>, Diagnostic> {
        if self.values[object.0 as usize].ty != HirType::Erased {
            self.stop_at_an_unknown_kind(id);
            return Ok(None);
        }
        let join = self.new_block();
        let answer = self.push_block_param(join, HirType::Bool, self.origin(id));
        if let Some(text) = text {
            self.of_a_table(id, object, text, question, join);
        }
        if question != Question::Member {
            self.of_a_primitive(id, object, text, question, join)?;
        }
        self.stop_at_an_unknown_kind(id);
        self.switch_to(join);
        Ok(Some(answer))
    }

    fn of_a_table(
        &mut self,
        id: NodeId,
        value: ValueId,
        text: ValueId,
        question: Question,
        join: BlockId,
    ) {
        let origin = self.origin(id);
        let key = self.erased(text, super::Absent::Impossible, &origin);
        let held = self.call_runtime("nts_table_membership", vec![value, key], POSITION, &origin);
        let is_table = self.compare_position(id, BinOp::Ge, held, 0);
        let (table, other) = (self.new_block(), self.new_block());
        self.branch_empty(is_table, table, other);
        self.switch_to(table);
        let has = self.compare_position(id, BinOp::Gt, held, 0);
        if question == Question::Member {
            // What a table inherits is not recorded: `Object.create(null)` has
            // none of it.
            let (missing, there) = (self.new_block(), self.new_block());
            self.branch_empty(has, there, missing);
            self.switch_to(missing);
            let inherited = self.place_among(id, text, OBJECT_PROTOTYPE_MEMBERS.to_vec());
            let inherited = self.compare_position(id, BinOp::Ge, inherited, 0);
            self.stop_when(id, inherited, NOT_RECORDED);
            self.terminate(Terminator::Jump {
                target: there,
                args: Vec::new(),
            });
            self.switch_to(there);
        }
        self.answer_with(join, has);
        self.switch_to(other);
    }

    /// `Object.hasOwn` of a string or a number.
    fn of_a_primitive(
        &mut self,
        id: NodeId,
        object: ValueId,
        text: Option<ValueId>,
        question: Question,
        join: BlockId,
    ) -> Result<(), Diagnostic> {
        let origin = self.origin(id);
        let tag = self.primitive_tag(id, object);
        for primitive in [tags::NUMBER, tags::BOOLEAN, tags::BIGINT, tags::SYMBOL] {
            let is = self.compare_tag(tag, BinOp::Eq, primitive, &origin);
            let (here, next) = (self.new_block(), self.new_block());
            self.branch_empty(is, here, next);
            self.switch_to(here);
            let no = self.truth(id, false);
            self.answer_with(join, no);
            self.switch_to(next);
        }
        let is = self.compare_tag(tag, BinOp::Eq, tags::STRING, &origin);
        let (here, next) = (self.new_block(), self.new_block());
        self.branch_empty(is, here, next);
        self.switch_to(here);
        let has = if let Some(text) = text {
            let string = self.push(
                OpKind::unerase(object),
                HirType::Managed(ManagedType::String),
                origin,
            );
            let string = Subject {
                node: id,
                value: string,
            };
            self.sequence_has(id, string, text, question)?
        } else {
            self.truth(id, false)
        };
        self.answer_with(join, has);
        self.switch_to(next);
        Ok(())
    }

    /// The question of an array, a typed array or a string: an index, `length`,
    /// or a member of its prototype.
    fn element_or_member(
        &mut self,
        id: NodeId,
        subject: Subject,
        key: Key,
        question: Question,
    ) -> Result<ValueId, Diagnostic> {
        if let Key::Name(name) = &key {
            // An index's name is the number it is written from.
            let index = name
                .parse::<f64>()
                .ok()
                .filter(|index| crate::number::to_js_string(*index) == *name);
            if let Some(index) = index {
                let index = self.push(OpKind::ConstFloat(index), HirType::NUMBER, self.origin(id));
                return self.has_element(id, subject.node, subject.value, index);
            }
            let text = self.text(id, name);
            return self.sequence_has_name(id, subject.value, text, question);
        }
        self.by_key(
            id,
            key,
            |builder, text| builder.sequence_has(id, subject, text, question),
            |builder, symbol| Ok(builder.sequence_has_symbol(id, subject, symbol, question)),
        )
    }

    fn sequence_has(
        &mut self,
        id: NodeId,
        subject: Subject,
        text: ValueId,
        question: Question,
    ) -> Result<ValueId, Diagnostic> {
        let origin = self.origin(id);
        let number = self.call_runtime("nts_str_to_number", vec![text], HirType::NUMBER, &origin);
        let written = self.call_runtime(
            "nts_number_to_string",
            vec![number],
            HirType::Managed(ManagedType::String),
            &origin,
        );
        let is_index = self.push(
            OpKind::Binary {
                op: BinOp::Eq,
                lhs: written,
                rhs: text,
            },
            HirType::Bool,
            origin.clone(),
        );
        let join = self.new_block();
        let (index, member) = (self.new_block(), self.new_block());
        self.branch_empty(is_index, index, member);
        self.switch_to(index);
        let has = self.has_element(id, subject.node, subject.value, number)?;
        self.answer_with(join, has);
        self.switch_to(member);
        let has = self.sequence_has_name(id, subject.value, text, question)?;
        self.answer_with(join, has);
        let answer = self.push_block_param(join, HirType::Bool, origin);
        self.switch_to(join);
        Ok(answer)
    }

    /// Whether an array, a typed array or a string has a member that is no
    /// index.
    fn sequence_has_name(
        &mut self,
        id: NodeId,
        value: ValueId,
        text: ValueId,
        question: Question,
    ) -> Result<ValueId, Diagnostic> {
        let view = match &self.values[value.0 as usize].ty {
            HirType::Managed(ManagedType::View(element)) => Some(*element),
            _ => None,
        };
        let mut names: Vec<&str> = match (question, &view) {
            (Question::Own, None) => vec!["length"],
            (Question::Enumerable, _) | (Question::Own, Some(_)) => Vec::new(),
            (Question::Member, None) => array_prototype_keys()
                .filter_map(|key| match key {
                    RealmKey::String(name) => Some(name),
                    RealmKey::WellKnownSymbol(_) => None,
                })
                .collect(),
            (Question::Member, Some(_)) => VIEW_MEMBERS.to_vec(),
        };
        if names.is_empty() {
            return Ok(self.truth(id, false));
        }
        match view {
            Some(ElementKind::Uint8) => names.extend(BYTE_VIEW_MEMBERS),
            Some(kind @ ElementKind::Uint8Clamped) => {
                for &name in BYTE_VIEW_MEMBERS {
                    if self.view_has_byte_member(id, value, kind, name)? {
                        names.push(name);
                    }
                }
            }
            _ => {}
        }
        let inherited = OBJECT_PROTOTYPE_MEMBERS
            .iter()
            .copied()
            .filter(|name| question == Question::Member && !names.contains(name));
        let names = names.iter().copied().chain(inherited).collect();
        let position = self.place_among(id, text, names);
        Ok(self.compare_position(id, BinOp::Ge, position, 0))
    }

    fn sequence_has_symbol(
        &mut self,
        id: NodeId,
        subject: Subject,
        symbol: Option<TypeId>,
        question: Question,
    ) -> ValueId {
        if question != Question::Member {
            return self.truth(id, false);
        }
        let Some(symbol) = symbol else {
            let always = self.truth(id, true);
            self.stop_when(
                id,
                always,
                "an `in` of an array by a symbol only the run knows",
            );
            return self.truth(id, false);
        };
        let known = self
            .snapshot
            .well_known_symbols
            .iter()
            .find(|(_, key)| **key == symbol)
            .map(|(known, _)| *known);
        let view = matches!(
            self.values[subject.value.0 as usize].ty,
            HirType::Managed(ManagedType::View(_))
        );
        let has = known.is_some_and(|known| {
            if view {
                matches!(
                    known,
                    WellKnownSymbol::Iterator | WellKnownSymbol::ToStringTag
                )
            } else {
                array_prototype_keys().any(|key| key == RealmKey::WellKnownSymbol(known))
            }
        });
        self.truth(id, has)
    }

    /// Whether an array, a typed array or a string has an element at `index`:
    /// one inside it, and in an array no hole.
    pub(super) fn has_element(
        &mut self,
        id: NodeId,
        node: NodeId,
        value: ValueId,
        index: ValueId,
    ) -> Result<ValueId, Diagnostic> {
        let origin = self.origin(id);
        let index = self.coerce(index, &HirType::NUMBER, id)?;
        let element = match &self.values[value.0 as usize].ty {
            HirType::Managed(ManagedType::Array(element)) => Some((**element).clone()),
            _ => None,
        };
        if element
            .as_ref()
            .is_some_and(crate::hir::widened_arrays::may_hold_values)
        {
            return Ok(self.runtime_call(
                crate::hir::holes::values::HAS_INDEX,
                vec![value, index],
                HirType::Bool,
                origin,
            ));
        }
        let zero = self.push(OpKind::ConstFloat(0.0), HirType::NUMBER, origin.clone());
        let length = self.push(OpKind::Length(value), HirType::NUMBER, origin.clone());
        let whole = self.push(
            OpKind::Unary {
                op: UnOp::Floor,
                operand: index,
            },
            HirType::NUMBER,
            origin.clone(),
        );
        let (join, missing) = (self.new_block(), self.new_block());
        for (op, lhs, rhs) in [
            (BinOp::Ge, index, zero),
            (BinOp::Lt, index, length),
            (BinOp::Eq, whole, index),
        ] {
            let holds = self.push(
                OpKind::Binary { op, lhs, rhs },
                HirType::Bool,
                origin.clone(),
            );
            let next = self.new_block();
            self.branch_empty(holds, next, missing);
            self.switch_to(next);
        }
        let there = match element {
            Some(element) => self.holds_a_reference(id, node, value, index, &element)?,
            None => self.truth(id, true),
        };
        self.answer_with(join, there);
        self.switch_to(missing);
        let no = self.truth(id, false);
        self.answer_with(join, no);
        let answer = self.push_block_param(join, HirType::Bool, origin);
        self.switch_to(join);
        Ok(answer)
    }

    /// Whether the slot at `index`, inside an array of references, is no hole.
    /// One that holds nothing may be a hole or a stored `undefined`: refused where
    /// the array's type says its elements may be that, and a stop by name where
    /// only the run knows.
    fn holds_a_reference(
        &mut self,
        id: NodeId,
        node: NodeId,
        array: ValueId,
        index: ValueId,
        element: &HirType,
    ) -> Result<ValueId, Diagnostic> {
        let held = self
            .snapshot
            .node_types
            .get(&node)
            .and_then(|ty| self.snapshot.types.get(ty.0 as usize));
        let always_there = match held.map(|record| &record.kind) {
            Some(TypeKind::Array(element)) if self.parts_of(*element).undefined => {
                return Err(self.unsupported(
                    id,
                    "whether an array has an index, over elements with no room for a hole",
                ));
            }
            Some(TypeKind::Array(_)) => true,
            _ => false,
        };
        let origin = self.origin(id);
        let value = self.push(
            OpKind::ArrayGet {
                array,
                index,
                checked: true,
            },
            element.clone(),
            origin.clone(),
        );
        let hole = if tags::payload_is_a_reference(element) && element.counting().is_none() {
            self.runtime_call(
                crate::hir::holes::HOLE_IS,
                vec![value],
                HirType::Bool,
                origin.clone(),
            )
        } else {
            self.truth(id, false)
        };
        if !always_there {
            let (settled, slot) = (self.new_block(), self.new_block());
            self.branch_empty(hole, settled, slot);
            self.switch_to(slot);
            let tagged = self.erased(value, super::Absent::Undefined, &origin);
            let tag = self.primitive_tag(id, tagged);
            let nothing = self.compare_tag(tag, BinOp::Eq, tags::UNDEFINED, &origin);
            self.stop_when(
                id,
                nothing,
                "whether an array has an index whose element is `undefined` or a hole",
            );
            self.terminate(Terminator::Jump {
                target: settled,
                args: Vec::new(),
            });
            self.switch_to(settled);
        }
        Ok(self.push(
            OpKind::Unary {
                op: UnOp::Not,
                operand: hole,
            },
            HirType::Bool,
            origin,
        ))
    }
}

const NOT_RECORDED: &str =
    "whether an object has a key that only some of the objects made like it have";

fn array_prototype_keys() -> impl Iterator<Item = RealmKey<'static>> {
    compiler_realm_object("Array.prototype")
        .into_iter()
        .flat_map(RealmObject::own_properties)
        .map(|property| property.key)
}

/// What every typed array inherits from `%TypedArray%.prototype` and its own
/// prototype, but for the symbols.
const VIEW_MEMBERS: &[&str] = &[
    "BYTES_PER_ELEMENT",
    "at",
    "buffer",
    "byteLength",
    "byteOffset",
    "constructor",
    "copyWithin",
    "entries",
    "every",
    "fill",
    "filter",
    "find",
    "findIndex",
    "findLast",
    "findLastIndex",
    "forEach",
    "includes",
    "indexOf",
    "join",
    "keys",
    "lastIndexOf",
    "length",
    "map",
    "reduce",
    "reduceRight",
    "reverse",
    "set",
    "slice",
    "some",
    "sort",
    "subarray",
    "toLocaleString",
    "toReversed",
    "toSorted",
    "toString",
    "values",
    "with",
];

/// The conversion methods specific to `Uint8Array.prototype`.
const BYTE_VIEW_MEMBERS: &[&str] = &["setFromBase64", "setFromHex", "toBase64", "toHex"];

pub(super) fn byte_view_member(name: &str) -> bool {
    BYTE_VIEW_MEMBERS.contains(&name)
}
