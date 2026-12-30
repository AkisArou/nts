//! Catalogue queries whose source operands prove the observed builtin identity.

use nts_semantic_schema::{Library, PropertyKey, WellKnownSymbol};

use super::call_site::MemberReference;
use super::construction::CheckedGlobalReference;
use super::{Diagnostic, FuncBuilder, HirType, ManagedType, NodeId, OpKind, ValueId};
use crate::hir::features::{
    RealmKey, RealmObject, RealmPropertyKind, RealmValue, compiler_realm_object,
};

const STRING: HirType = HirType::Managed(ManagedType::String);

pub(super) struct RealmOperand {
    pub(super) at: NodeId,
    pub(super) global: CheckedGlobalReference,
    pub(super) object: &'static RealmObject,
}

pub(super) enum RealmMemberKey {
    String(String),
    Symbol(WellKnownSymbol),
}

impl RealmMemberKey {
    pub(super) fn key(&self) -> RealmKey<'_> {
        match self {
            Self::String(name) => RealmKey::String(name),
            Self::Symbol(symbol) => RealmKey::WellKnownSymbol(*symbol),
        }
    }
}

impl FuncBuilder<'_> {
    pub(super) fn realm_key(&self, member: MemberReference) -> Option<String> {
        if member.optional {
            return None;
        }
        if member.indexed {
            return self.proven_member_name(member.key);
        }
        self.node(member.key)
            .text
            .as_ref()
            .and_then(|text| text.as_utf8())
            .map(str::to_owned)
    }

    pub(super) fn realm_property_key(&self, member: MemberReference) -> Option<RealmMemberKey> {
        if let Some(name) = self.realm_key(member) {
            return Some(RealmMemberKey::String(name));
        }
        if member.optional || !member.indexed {
            return None;
        }
        let (global, _) = self.builtin_global_member(member.key)?;
        if global.name != "Symbol" || global.library != Library::Es || !global.bindings.is_empty() {
            return None;
        }
        let PropertyKey::Symbol(key) = self.checked_expression_key(member.key)? else {
            return None;
        };
        let known = self
            .snapshot
            .well_known_symbols
            .iter()
            .find_map(|(&symbol, &ty)| (ty == key).then_some(symbol))?;
        Some(RealmMemberKey::Symbol(known))
    }

    /// Follow own data references only. The terminal must be the checker's
    /// ECMAScript global, and bracket keys must have a proven runtime value.
    /// No intermediate object escapes when the observation is a catalogue
    /// query. Bindings still owe the same initialization check as direct calls.
    pub(super) fn known_realm_object(&self, mut at: NodeId) -> Option<RealmOperand> {
        let mut path = Vec::new();
        loop {
            at = self.through_assertions(at);
            let Some(member) = self.member_reference(at) else {
                break;
            };
            path.push(self.realm_property_key(member)?);
            at = member.receiver;
        }
        let global = self.checked_global_reference(at)?;
        if global.library != Library::Es
            || global
                .bindings
                .iter()
                .any(|symbol| self.module.unsupported.contains_key(symbol))
        {
            return None;
        }
        let mut object = compiler_realm_object(&global.name)?;
        for key in path.iter().rev() {
            let RealmPropertyKind::Data {
                value: RealmValue::Intrinsic(identity),
                ..
            } = object.own_property(key.key())?.kind
            else {
                return None;
            };
            object = compiler_realm_object(identity.0)?;
        }
        Some(RealmOperand { at, global, object })
    }

    pub(super) fn lower_realm_function_metadata(
        &mut self,
        at: NodeId,
    ) -> Option<Result<ValueId, Diagnostic>> {
        let member = self.member_reference(at)?;
        let name = self.realm_key(member)?;
        if !matches!(name.as_str(), "name" | "length") {
            return None;
        }
        let operand = self.known_realm_object(member.receiver);
        let object = match &operand {
            Some(operand) => operand.object,
            None => compiler_realm_object(self.intrinsic_binding(member.receiver)?.0)?,
        };
        if object.function.is_none() && name == "name" {
            return None;
        }
        let RealmPropertyKind::Data { value, .. } =
            object.own_property(RealmKey::String(&name))?.kind
        else {
            return None;
        };
        let (operation, ty) = match value {
            RealmValue::String(value) => (OpKind::ConstString(value.into()), STRING),
            RealmValue::Number(value) => (OpKind::ConstFloat(value.value()), HirType::NUMBER),
            RealmValue::Boolean(value) => (OpKind::ConstBool(value), HirType::Bool),
            RealmValue::Intrinsic(_) => return None,
        };
        Some((|| {
            if let Some(operand) = operand {
                self.check_global_reference_initialized(operand.at, &operand.global)?;
            } else {
                self.lower_expression(member.receiver)?;
            }
            Ok(self.push(operation, ty, self.origin(at)))
        })())
    }

    pub(super) fn lower_realm_typeof(
        &mut self,
        at: NodeId,
        receiver: NodeId,
    ) -> Option<Result<ValueId, Diagnostic>> {
        let operand = self.known_realm_object(receiver)?;
        let spelling = if operand.object.function.is_some() {
            "function"
        } else {
            "object"
        };
        Some((|| {
            self.check_global_reference_initialized(operand.at, &operand.global)?;
            Ok(self.push(
                OpKind::ConstString(spelling.into()),
                STRING,
                self.origin(at),
            ))
        })())
    }

    pub(super) fn lower_realm_key_query(
        &mut self,
        id: NodeId,
        name: &str,
        arguments: &[NodeId],
    ) -> Option<Result<ValueId, Diagnostic>> {
        match (name, arguments) {
            ("getOwnPropertyNames" | "keys", [target]) => {
                let operand = self.known_realm_object(*target)?;
                Some((|| {
                    self.check_global_reference_initialized(operand.at, &operand.global)?;
                    self.realm_own_names(id, operand.object, name == "keys")
                })())
            }
            ("hasOwn", [target, key]) => {
                let operand = self.known_realm_object(*target)?;
                let key = self.proven_member_name(*key)?;
                let has = operand
                    .object
                    .own_property(RealmKey::String(&key))
                    .is_some();
                Some((|| {
                    self.check_global_reference_initialized(operand.at, &operand.global)?;
                    Ok(self.push(OpKind::ConstBool(has), HirType::Bool, self.origin(id)))
                })())
            }
            _ => None,
        }
    }

    fn realm_own_names(
        &mut self,
        at: NodeId,
        object: &RealmObject,
        enumerable_only: bool,
    ) -> Result<ValueId, Diagnostic> {
        let origin = self.origin(at);
        let strings = object
            .own_properties()
            .filter(|property| !enumerable_only || property.enumerable)
            .filter_map(|property| match property.key {
                RealmKey::String(name) => Some(name),
                RealmKey::WellKnownSymbol(_) => None,
            })
            .map(|name| {
                let value = self.push(OpKind::ConstString(name.into()), STRING, origin.clone());
                (at, value)
            })
            .collect();
        let array = HirType::Managed(ManagedType::Array(Box::new(STRING)));
        self.array_from_values(at, strings, &array)
    }
}
