//! Materialize observed realm functions through the ordinary callable object ABI.

mod indexed;

use super::numeric_arguments::{I32, Undefined, is_tag};
use super::numeric_builtins::NumberFormat;
use super::primitive_conversion::{NumberHint, PrimitiveHint};
use super::primitive_wrapper::Wrapper;
use super::{
    BinOp, ClassTest, ClosureInfo, ClosureSource, Diagnostic, Facts, Func, FuncBuilder, HirType,
    ManagedType, NodeId, OpKind, Param, ParamShape, Terminator, TypeId, UnOp, ValueId,
    closure_index, closure_type, syntax,
};
use crate::hir::features::{
    IntrinsicId, RealmEntry, RealmKey, RealmPropertyKind, RealmValue, StringIndex,
    compiler_realm_object,
};
use crate::hir::{UNIFORM_THIS, tags};

pub(super) const HAS_OWN_PROPERTY: IntrinsicId = IntrinsicId("Object.prototype.hasOwnProperty");
const STRING: HirType = HirType::Managed(ManagedType::String);

pub(super) fn number_constructor(closures: &[ClosureInfo]) -> Option<TypeId> {
    closure_index_of(closures, IntrinsicId("Number")).map(closure_type)
}

pub(super) fn closure_index_of(closures: &[ClosureInfo], intrinsic: IntrinsicId) -> Option<usize> {
    closures
        .iter()
        .position(|info| info.source == ClosureSource::Intrinsic(intrinsic))
}

fn property(intrinsic: IntrinsicId, key: &str) -> Option<RealmValue> {
    match compiler_realm_object(intrinsic.0)?
        .own_property(RealmKey::String(key))?
        .kind
    {
        RealmPropertyKind::Data { value, .. } => Some(value),
        RealmPropertyKind::Accessor { .. } => None,
    }
}

pub(super) fn name(intrinsic: IntrinsicId) -> &'static str {
    match property(intrinsic, "name") {
        Some(RealmValue::String(name)) => name,
        _ => unreachable!("every realm function has a name"),
    }
}

fn length(intrinsic: IntrinsicId) -> f64 {
    match property(intrinsic, "length") {
        Some(RealmValue::Number(length)) => length.value(),
        _ => unreachable!("every realm function has a length"),
    }
}

pub(super) fn arity(intrinsic: IntrinsicId) -> usize {
    match entry(intrinsic) {
        RealmEntry::Number => match intrinsic.0 {
            "parseInt" => 2,
            "Number.prototype.valueOf" => 0,
            _ => 1,
        },
        RealmEntry::OwnKey
        | RealmEntry::ArrayAt
        | RealmEntry::StringIndex(_)
        | RealmEntry::StringRepeat => 1,
        RealmEntry::StringSearch { .. } => 2,
        RealmEntry::StringHelper { numbers, .. } => usize::from(numbers),
        RealmEntry::StringIdentity | RealmEntry::Unsupported => 0,
    }
}

fn entry(intrinsic: IntrinsicId) -> RealmEntry {
    compiler_realm_object(intrinsic.0)
        .and_then(|object| object.function)
        .expect("realm callable in the catalogue")
        .entry
}

fn receiver_prototype(intrinsic: IntrinsicId) -> Option<&'static str> {
    intrinsic
        .0
        .rsplit_once('.')
        .and_then(|(parent, _)| parent.ends_with(".prototype").then_some(parent))
}

fn value_entry(intrinsic: IntrinsicId) -> bool {
    match entry(intrinsic) {
        RealmEntry::Number => intrinsic.0 != "Number.prototype.toLocaleString",
        _ => receiver_prototype(intrinsic).is_some(),
    }
}

fn cannot_construct(intrinsic: IntrinsicId) -> bool {
    compiler_realm_object(intrinsic.0)
        .and_then(|object| object.function)
        .is_some_and(|function| !function.constructible)
}

pub(super) fn result_type(intrinsic: IntrinsicId) -> HirType {
    match entry(intrinsic) {
        RealmEntry::Number => match intrinsic.0 {
            "Number" | "parseFloat" | "parseInt" | "Number.prototype.valueOf" => HirType::NUMBER,
            _ if receiver_prototype(intrinsic).is_some() => STRING,
            _ => HirType::Bool,
        },
        RealmEntry::ArrayAt
        | RealmEntry::StringIndex(StringIndex::CodePoint)
        | RealmEntry::Unsupported => HirType::Erased,
        RealmEntry::StringIndex(StringIndex::CodeUnit) | RealmEntry::StringSearch { .. } => {
            HirType::NUMBER
        }
        RealmEntry::OwnKey
        | RealmEntry::StringHelper {
            predicate: true, ..
        } => HirType::Bool,
        RealmEntry::StringIdentity
        | RealmEntry::StringIndex(StringIndex::Relative)
        | RealmEntry::StringHelper { .. }
        | RealmEntry::StringRepeat => STRING,
    }
}

pub(super) fn supported_string_entry(intrinsic: IntrinsicId) -> bool {
    receiver_prototype(intrinsic) == Some("String.prototype")
        && entry(intrinsic) != RealmEntry::Unsupported
}

pub(super) fn result_absent(intrinsic: IntrinsicId) -> Option<super::Absent> {
    (entry(intrinsic) == RealmEntry::StringIndex(StringIndex::Relative))
        .then_some(super::Absent::Undefined)
}

fn primitive_prototype(ty: &HirType) -> Option<&'static str> {
    match ty {
        HirType::Float { .. } | HirType::Int { .. } => Some("Number.prototype"),
        HirType::Managed(ManagedType::String) => Some("String.prototype"),
        HirType::Managed(ManagedType::Array(_)) => Some("Array.prototype"),
        _ => None,
    }
}

pub(super) fn collect(probe: &FuncBuilder<'_>, closures: &mut Vec<ClosureInfo>) {
    for (index, node) in probe.snapshot.nodes.iter().enumerate() {
        let at = NodeId(u32::try_from(index).expect("node index"));
        let candidate = match probe.kind_of(at) {
            Some(syntax::PROPERTY_ACCESS_EXPRESSION | syntax::ELEMENT_ACCESS_EXPRESSION) => true,
            Some(syntax::IDENTIFIER) => node
                .text
                .as_ref()
                .and_then(|text| text.as_utf8())
                .is_some_and(|text| matches!(text, "Number" | "parseInt" | "parseFloat")),
            _ => false,
        };
        if !candidate || !probe.observes_realm_function(at) {
            continue;
        }
        let Some(intrinsic) = probe.realm_function(at) else {
            continue;
        };
        if !probe.runtime_realm_reference(at)
            || closures
                .iter()
                .any(|info| info.source == ClosureSource::Intrinsic(intrinsic))
        {
            continue;
        }
        closures.push(ClosureInfo {
            source: ClosureSource::Intrinsic(intrinsic),
            reads_this: receiver_prototype(intrinsic).is_some(),
            ..ClosureInfo::as_written(at)
        });
    }
}

impl FuncBuilder<'_> {
    /// Merged type and value declarations can share the same checker symbol.
    /// Only a runtime read can require the realm function's layout.
    fn runtime_realm_reference(&self, at: NodeId) -> bool {
        if self.kind_of(at) == Some(syntax::IDENTIFIER) {
            if !super::reads_a_name(self, at) {
                return false;
            }
            if let Some(parent) = self.node(at).parent
                && let Some(symbol) = self.node(at).symbol
                && self.snapshot.symbols[symbol.0 as usize]
                    .declarations
                    .contains(&parent)
                && nts_semantic_schema::walk::child(self.snapshot, parent, "name") == Some(at)
            {
                return false;
            }
        }
        !std::iter::successors(self.node(at).parent, |&parent| self.node(parent).parent)
            .filter_map(|ancestor| self.kind_of(ancestor))
            .any(|kind| {
                syntax::is_jsdoc(kind)
                    || super::module_cut_writes::replay_type_only(kind)
                    || matches!(
                        kind,
                        syntax::INTERFACE_DECLARATION | syntax::TYPE_ALIAS_DECLARATION
                    )
            })
    }

    /// A property lookup or a direct call using the existing catalogue does not
    /// read out a function reference. Transparent syntax preserves that use.
    fn observes_realm_function(&self, mut at: NodeId) -> bool {
        while let Some(parent) = self.node(at).parent {
            if self.through_assertions(parent) == at {
                at = parent;
                continue;
            }
            if self
                .invocation(parent)
                .is_some_and(|site| site.callee == at)
            {
                return false;
            }
            if self.kind_of(parent) == Some(syntax::TYPE_OF_EXPRESSION) {
                return false;
            }
            if let Some(member) = self.member_reference(parent) {
                if member.receiver != at {
                    return false;
                }
                let method = self.realm_key(member);
                if method.as_deref() == Some("call")
                    && self
                        .node(parent)
                        .parent
                        .is_some_and(|call| self.key_call(call).is_some_and(|key| key.borrowed))
                {
                    return false;
                }
                return method
                    .is_some_and(|name| matches!(name.as_str(), "call" | "apply" | "bind"));
            }
            if let Some(site) = self.call_site(parent)
                && let Some((global, method)) = self.builtin_global_member(site.callee)
                && global.name == "Object"
                && matches!(method.as_str(), "keys" | "hasOwn" | "getOwnPropertyNames")
                && site.arguments(self).first() == Some(&at)
            {
                return false;
            }
            return true;
        }
        false
    }

    pub(super) fn realm_function(&self, at: NodeId) -> Option<IntrinsicId> {
        if self.own_key_function_read(at).is_some() {
            return Some(HAS_OWN_PROPERTY);
        }
        let object = if let Some(operand) = self.known_realm_object(at) {
            operand.object
        } else {
            let member = self.member_reference(self.through_assertions(at))?;
            let prototype = primitive_prototype(&self.checked_type_of(member.receiver)?)?;
            let key = self.realm_property_key(member)?;
            let RealmPropertyKind::Data {
                value: RealmValue::Intrinsic(id),
                ..
            } = compiler_realm_object(prototype)?
                .own_property(key.key())?
                .kind
            else {
                return None;
            };
            compiler_realm_object(id.0)?
        };
        object.function?;
        value_entry(object.id).then_some(object.id)
    }

    pub(super) fn realm_closure_index(&self, at: NodeId) -> Option<usize> {
        closure_index_of(&self.closures, self.realm_function(at)?)
    }

    pub(super) fn lower_realm_function(
        &mut self,
        at: NodeId,
    ) -> Option<Result<ValueId, Diagnostic>> {
        let intrinsic = self.realm_function(at)?;
        let index = closure_index_of(&self.closures, intrinsic)?;
        let operand = self.known_realm_object(at);
        // A direct call must still use its intrinsic route even if another
        // expression has made the same callable available.
        if self.is_callee(self.replay_outer_value(at))
            && operand
                .as_ref()
                .is_none_or(|operand| operand.global.bindings.is_empty())
        {
            return None;
        }
        Some((|| {
            if let Some(operand) = operand {
                self.check_global_reference_initialized(operand.at, &operand.global)?;
            } else if intrinsic == HAS_OWN_PROPERTY {
                self.read_own_key_holder(at)?;
            } else if let Some(member) = self.member_reference(self.through_assertions(at)) {
                let receiver = self.lower_expression(member.receiver)?;
                // Number's constructor is the value of its own constructor
                // property when read from a statically represented number.
                let expected = receiver_prototype(intrinsic).unwrap_or("Number.prototype");
                let actual = primitive_prototype(&self.values[receiver.0 as usize].ty);
                if actual != Some(expected) {
                    return Err(self.unsupported(
                        at,
                        match expected {
                            "Array.prototype" => "an Array method read from a receiver without an array representation",
                            "String.prototype" => "a String method read from a receiver without a string representation",
                            _ => "a Number method read from a receiver without a number representation",
                        },
                    ));
                }
                self.read_from.insert(at, receiver);
            }
            self.demand_intrinsic_layout(index);
            let ty = HirType::Managed(ManagedType::Object(closure_type(index)));
            Ok(self.push(OpKind::ClosureStatic, ty, self.origin(at)))
        })())
    }

    fn read_own_key_holder(&mut self, at: NodeId) -> Result<(), Diagnostic> {
        let Some(holder) = self.own_key_function_read(at) else {
            return Ok(());
        };
        let holder = self.through_parentheses(holder);
        if self.kind_of(holder) == Some(syntax::OBJECT_LITERAL_EXPRESSION) {
            self.lower_expression(holder)?;
            return Ok(());
        }
        let global_node = self
            .member_access(holder)
            .map_or(holder, |(object, _)| object);
        if let Some(global) = self.checked_global_reference(global_node) {
            self.check_global_reference_initialized(global_node, &global)?;
        }
        Ok(())
    }

    pub(super) fn demand_intrinsic_layout(&mut self, index: usize) {
        self.used_closures.push(index);
        self.layouts.push(self.closure_layout(index, Vec::new()));
    }

    pub(super) fn intrinsic_of_layout(&self, ty: TypeId) -> Option<IntrinsicId> {
        if !crate::hir::is_closure_type(ty) {
            return None;
        }
        match self.closures.get(closure_index(ty))?.source {
            ClosureSource::Intrinsic(intrinsic) => Some(intrinsic),
            _ => None,
        }
    }

    pub(super) fn intrinsic_of_value(&self, value: ValueId) -> Option<IntrinsicId> {
        let HirType::Managed(ManagedType::Object(class)) = self.values[value.0 as usize].ty else {
            return None;
        };
        self.intrinsic_of_layout(class)
    }

    pub(super) fn intrinsic_length(&mut self, at: NodeId, class: TypeId) -> Option<ValueId> {
        let length = length(self.intrinsic_of_layout(class)?);
        Some(self.push(OpKind::ConstFloat(length), HirType::NUMBER, self.origin(at)))
    }

    pub(super) fn refuse_realm_binding_write(
        &self,
        at: NodeId,
        symbol: nts_semantic_schema::SymbolId,
    ) -> Result<(), Diagnostic> {
        if let Some(global) = self.checked_global_identity(symbol)
            && global.library == nts_semantic_schema::Library::Es
            && let Some(object) = compiler_realm_object(&global.name)
        {
            return Err(self.realm_write_error(at, object.id));
        }
        Ok(())
    }

    fn realm_write_error(&self, at: NodeId, intrinsic: IntrinsicId) -> Diagnostic {
        self.unsupported(at, &format!("a write to builtin `{}`", intrinsic.0))
    }

    pub(super) fn refuse_realm_member_write(&self, at: NodeId) -> Result<(), Diagnostic> {
        let Some(member) = self.member_reference(self.through_assertions(at)) else {
            return Ok(());
        };
        self.refuse_realm_mutation(at, member.receiver)
    }

    pub(super) fn refuse_realm_mutation(
        &self,
        at: NodeId,
        receiver: NodeId,
    ) -> Result<(), Diagnostic> {
        let intrinsic = self
            .known_realm_object(receiver)
            .map(|operand| operand.object.id)
            .or_else(|| self.intrinsic_binding(receiver));
        if let Some(intrinsic) = intrinsic {
            return Err(self.realm_write_error(at, intrinsic));
        }
        Ok(())
    }

    pub(super) fn intrinsic_binding(&self, node: NodeId) -> Option<IntrinsicId> {
        let node = self.through_assertions(node);
        let symbol = self.node(node).symbol?;
        if let Some(value) = self.bindings.get(&symbol.0)
            && let HirType::Managed(ManagedType::Object(class)) = self.values[value.0 as usize].ty
        {
            return self.intrinsic_of_layout(class);
        }
        let declaration = self
            .snapshot
            .symbols
            .get(symbol.0 as usize)?
            .declarations
            .iter()
            .copied()
            .find(|at| self.kind_of(*at) == Some(syntax::VARIABLE_DECLARATION))?;
        let binding = self.name_node(declaration)?;
        if !self.holds_its_first_function(declaration, binding) {
            return None;
        }
        let initializer =
            super::declaration_initializer(&self.children(declaration), binding, |at| {
                self.kind_of(at)
            })?;
        self.realm_function(initializer)
    }

    pub(super) fn intrinsic_callback(&self, callback: NodeId) -> Option<IntrinsicId> {
        self.realm_function(callback)
            .or_else(|| self.intrinsic_binding(callback))
    }

    /// A property initialized with an extracted builtin has the checker's
    /// builtin signature but dispatches through the stored callable value.
    pub(super) fn raising_realm_property(&self, property: NodeId) -> bool {
        let source = match self.kind_of(property) {
            Some(syntax::PROPERTY_ASSIGNMENT) => {
                nts_semantic_schema::walk::child(self.snapshot, property, "initializer")
            }
            Some(syntax::SHORTHAND_PROPERTY_ASSIGNMENT) => self.name_node(property),
            _ => None,
        };
        source.is_some_and(|source| self.raising_realm_supply(source))
    }

    fn raising_realm_supply(&self, source: NodeId) -> bool {
        let mut pending = vec![source];
        let mut seen = rustc_hash::FxHashSet::default();
        while let Some(source) = pending.pop() {
            let source = self.through_assertions(source);
            if !seen.insert(source) {
                continue;
            }
            if self
                .intrinsic_callback(source)
                .or_else(|| self.bound_intrinsic(source))
                .is_some_and(|intrinsic| entry(intrinsic).indexed_call_can_raise())
            {
                return true;
            }
            // Only a value reaching the property contributes its call effect.
            let arm = self.decided_arm(source);
            if arm != source {
                pending.push(arm);
            } else if self.kind_of(source) == Some(syntax::CONDITIONAL_EXPRESSION)
                && let Some([_, _, left, _, right]) = self.child_slots::<5>(source)
            {
                pending.extend(left.into_iter().chain(right));
            } else if let Some(reference) = self.referenced_value(source) {
                pending.extend(self.const_initializer_of(reference.symbol));
            }
        }
        false
    }

    pub(super) fn is_intrinsic_receiver_argument(&self, call: NodeId, at: NodeId) -> bool {
        self.through_call_or_apply(call)
            .and_then(|callee| self.intrinsic_callback(callee))
            .and_then(receiver_prototype)
            .is_some()
            && self.arguments_of(call).first() == Some(&at)
    }

    /// An object parameter in a structural signature can carry any set of
    /// conversion hooks. The Number entry can only dispatch known conversions.
    pub(super) fn check_intrinsic_signature(
        &self,
        at: NodeId,
        class: TypeId,
        parameters: &[TypeId],
    ) -> Result<(), Diagnostic> {
        if self.intrinsic_of_layout(class) == Some(IntrinsicId("Number"))
            && parameters.first().is_some_and(|&parameter| {
                matches!(
                    self.snapshot.types[parameter.0 as usize].kind,
                    super::TypeKind::Object { .. } | super::TypeKind::NonPrimitive
                )
            })
        {
            return Err(self.unsupported(
                at,
                "the builtin `Number` in a callable slot requiring arbitrary object coercion (see #833)",
            ));
        }
        Ok(())
    }

    pub(super) fn calls_intrinsic_callback(&self, at: NodeId) -> bool {
        let Some(site) = self.call_site(at) else {
            return false;
        };
        let Some(member) = site.member(self) else {
            return false;
        };
        if !matches!(
            self.checked_type_of(member.receiver),
            Some(HirType::Managed(ManagedType::Array(_)))
        ) || self
            .realm_key(member)
            .as_deref()
            .and_then(super::iteration_callbacks::iteration_method)
            .is_none()
        {
            return false;
        }
        site.arguments(self)
            .first()
            .is_some_and(|&callback| self.intrinsic_callback(callback).is_some())
    }

    fn nonconstructor_intrinsic(&self, callee: NodeId) -> Option<IntrinsicId> {
        self.known_realm_object(callee)
            .map(|operand| operand.object.id)
            .or_else(|| self.intrinsic_binding(callee))
            .filter(|&intrinsic| cannot_construct(intrinsic))
    }

    pub(super) fn intrinsic_constructor_check(&self, at: NodeId) -> bool {
        let Some(site) = self.invocation(at) else {
            return false;
        };
        if site.construct {
            return self.nonconstructor_intrinsic(site.callee).is_some();
        }
        self.builtin_global_member(site.callee).is_some_and(|(global, member)| {
            global.library == nts_semantic_schema::Library::Es
                && global.name == "Reflect" && member == "construct"
                && site.arguments(self).len() == 3
                && self.closures.iter().any(|info| {
                    matches!(info.source, ClosureSource::Intrinsic(intrinsic) if cannot_construct(intrinsic))
                })
        })
    }

    pub(super) fn lower_nonconstructor(
        &mut self,
        at: NodeId,
        callee: NodeId,
    ) -> Option<Result<ValueId, Diagnostic>> {
        let direct = self.known_realm_object(callee);
        let intrinsic = self.nonconstructor_intrinsic(callee)?;
        let arguments = self.invocation(at)?.arguments(self);
        Some((|| {
            if let Some(operand) = direct {
                self.check_global_reference_initialized(operand.at, &operand.global)?;
            } else {
                self.lower_expression(callee)?;
            }
            for argument in arguments {
                self.lower_for_its_effects(argument)?;
            }
            let source = self
                .node(self.through_assertions(callee))
                .text
                .as_ref()
                .and_then(|text| text.as_utf8());
            let constructor = source.unwrap_or(intrinsic.0);
            self.throw_provided_error(
                at,
                "TypeError",
                &format!("{constructor} is not a constructor"),
            )?;
            let dead = self.new_block();
            self.switch_to(dead);
            Ok(self.push(OpKind::ConstUndefined, HirType::Erased, self.origin(at)))
        })())
    }

    /// `Reflect.construct` checks `IsConstructor` on its target and `newTarget`
    /// before inspecting the argument list. A known non-constructor makes
    /// construction impossible even if the other operand is constructible.
    pub(super) fn reflect_intrinsic_construct(
        &mut self,
        at: NodeId,
        arguments: &[NodeId],
    ) -> Option<Result<ValueId, Diagnostic>> {
        let [target, list, new_target] = arguments else {
            return None;
        };
        let classes: Vec<_> = self
            .closures
            .iter()
            .enumerate()
            .filter_map(|(index, closure)| match closure.source {
                ClosureSource::Intrinsic(intrinsic) if cannot_construct(intrinsic) => {
                    Some(closure_type(index))
                }
                _ => None,
            })
            .collect();
        if classes.is_empty() {
            return None;
        }
        Some((|| {
            self.lower_for_its_effects(*target)?;
            self.lower_for_its_effects(*list)?;
            let value = self.lower_expecting(*new_target, &HirType::Erased)?;
            let value = self.erase_uniform_argument(value, at, Some((*new_target, None)))?;
            let origin = self.origin(at);
            let not_constructor = self.push(
                OpKind::InstanceOf {
                    value,
                    classes,
                    test: ClassTest::Layout,
                },
                HirType::Bool,
                origin.clone(),
            );
            let throwing = self.new_block();
            let unsupported = self.new_block();
            self.terminate(Terminator::Branch {
                cond: not_constructor,
                then_target: throwing,
                then_args: Vec::new(),
                else_target: unsupported,
                else_args: Vec::new(),
            });
            self.switch_to(unsupported);
            let reason = self.push(
                OpKind::ConstString(
                    "Reflect.construct with a newTarget outside the provided builtin functions"
                        .into(),
                ),
                STRING,
                origin.clone(),
            );
            self.runtime_call("nts_refused", vec![reason], HirType::Void, origin.clone());
            self.terminate(Terminator::Unreachable);
            self.switch_to(throwing);
            self.throw_provided_error(at, "TypeError", "newTarget is not a constructor")?;
            let dead = self.new_block();
            self.switch_to(dead);
            Ok(self.push(OpKind::ConstUndefined, HirType::Erased, origin))
        })())
    }

    pub(super) fn lower_intrinsic_body(
        &mut self,
        index: usize,
        info: &ClosureInfo,
        intrinsic: IntrinsicId,
    ) -> Result<Func, Diagnostic> {
        let at = info.node;
        let origin = self.origin(at);
        self.returns = result_type(intrinsic);
        let receiver = HirType::Managed(ManagedType::Object(closure_type(index)));
        let first = 1 + usize::from(info.reads_this);
        let mut params = Vec::new();
        for position in 0..first + arity(intrinsic) {
            let ty = if position == 0 {
                receiver.clone()
            } else {
                HirType::Erased
            };
            let index = u32::try_from(position).expect("intrinsic parameter index");
            self.push(OpKind::Param(index), ty.clone(), origin.clone());
            params.push(Param {
                name: format!("arg{position}"),
                ty,
                origin: origin.clone(),
                shape: ParamShape::Ordinary,
                known: Facts::TOP,
                written: None,
            });
        }
        let first = ValueId(u32::try_from(first).expect("first argument index"));
        let this = ValueId(u32::try_from(UNIFORM_THIS).expect("receiver index"));
        let value = match entry(intrinsic) {
            RealmEntry::Number if info.reads_this => {
                let receiver =
                    self.require_wrapped_receiver(at, intrinsic, this, Wrapper::Number)?;
                Some(self.call_number_method(at, intrinsic, receiver, first)?)
            }
            RealmEntry::Number => Some(self.call_number_function(at, intrinsic, first)?),
            RealmEntry::OwnKey => Some(self.lower_extracted_has_own_property(at, this, first)?),
            entry => self.call_indexed_intrinsic(at, intrinsic, entry, this, first)?,
        };
        let ty = self.returns.clone();
        if let Some(value) = value {
            self.terminate(Terminator::Return(Some(value)));
        }
        let mut func = self.finish(
            super::closure_body_name(index, info.reads_this),
            params,
            ty,
            origin,
            false,
        );
        if let Some(absent) = result_absent(intrinsic) {
            func.result_absent = absent;
        }
        Ok(func)
    }

    fn require_wrapped_receiver(
        &mut self,
        at: NodeId,
        intrinsic: IntrinsicId,
        value: ValueId,
        wrapper: Wrapper,
    ) -> Result<ValueId, Diagnostic> {
        let origin = self.origin(at);
        let tag = self.push(OpKind::TagOf { value }, I32, origin.clone());
        let expected = match wrapper {
            Wrapper::Number => tags::NUMBER,
            Wrapper::String => tags::STRING,
            Wrapper::Boolean => tags::BOOLEAN,
        };
        let valid = is_tag(self, at, tag, expected);
        let primitive = self.new_block();
        let object = self.new_block();
        let done = self.new_block();
        let result = self.push_block_param(done, wrapper.payload(), origin.clone());
        self.branch_empty(valid, primitive, object);
        self.switch_to(primitive);
        let payload = self.push(OpKind::unerase(value), wrapper.payload(), origin.clone());
        self.terminate(Terminator::Jump {
            target: done,
            args: vec![payload],
        });

        self.switch_to(object);
        let class = wrapper.type_id();
        self.layout_of(at, class)?;
        let valid = self.push(
            OpKind::InstanceOf {
                value,
                classes: vec![class],
                test: ClassTest::Layout,
            },
            HirType::Bool,
            origin.clone(),
        );
        let boxed = self.new_block();
        let wrong = self.new_block();
        self.branch_empty(valid, boxed, wrong);
        self.switch_to(boxed);
        let object = self.push(
            OpKind::unerase(value),
            HirType::Managed(ManagedType::Object(class)),
            origin,
        );
        let payload = self.wrapper_primitive(at, object, wrapper, PrimitiveHint::Default)?;
        self.terminate(Terminator::Jump {
            target: done,
            args: vec![payload],
        });
        self.switch_to(wrong);
        self.throw_provided_error(
            at,
            "TypeError",
            &format!(
                "{} requires that 'this' be a {}",
                intrinsic.0,
                wrapper.name()
            ),
        )?;
        self.terminate(Terminator::Unreachable);
        self.switch_to(done);
        Ok(result)
    }

    fn call_number_method(
        &mut self,
        at: NodeId,
        intrinsic: IntrinsicId,
        receiver: ValueId,
        argument: ValueId,
    ) -> Result<ValueId, Diagnostic> {
        let origin = self.origin(at);
        let format = match name(intrinsic) {
            "valueOf" => return Ok(receiver),
            "toString" => {
                let radix =
                    self.intrinsic_number_argument(at, argument, Undefined::Constant(10.0))?;
                return self.lower_radix_to_string(at, receiver, radix, &origin);
            }
            "toFixed" => NumberFormat::Fixed,
            "toPrecision" => NumberFormat::Precision,
            "toExponential" => NumberFormat::Exponential,
            _ => unreachable!("unprovided Number method"),
        };
        if format == NumberFormat::Fixed {
            let digits = self.intrinsic_number_argument(at, argument, Undefined::Constant(0.0))?;
            return self.format_with_number_width(at, receiver, digits, format, origin);
        }
        let tag = self.push(OpKind::TagOf { value: argument }, I32, origin.clone());
        let absent = is_tag(self, at, tag, tags::UNDEFINED);
        let default = self.new_block();
        let explicit = self.new_block();
        let done = self.new_block();
        let result = self.push_block_param(done, STRING, origin.clone());
        self.terminate(Terminator::Branch {
            cond: absent,
            then_target: default,
            then_args: Vec::new(),
            else_target: explicit,
            else_args: Vec::new(),
        });
        self.switch_to(default);
        let formatted = self.number_format_default(receiver, format, &origin);
        self.terminate(Terminator::Jump {
            target: done,
            args: vec![formatted],
        });
        self.switch_to(explicit);
        let digits = self.intrinsic_number_argument(at, argument, Undefined::ToNumber)?;
        let formatted = self.format_with_number_width(at, receiver, digits, format, origin)?;
        self.terminate(Terminator::Jump {
            target: done,
            args: vec![formatted],
        });
        self.switch_to(done);
        Ok(result)
    }

    fn intrinsic_number_argument(
        &mut self,
        at: NodeId,
        argument: ValueId,
        undefined: Undefined,
    ) -> Result<ValueId, Diagnostic> {
        self.realm_number_argument(at, argument, undefined, NumberHint::Number)
    }

    fn call_number_function(
        &mut self,
        at: NodeId,
        intrinsic: IntrinsicId,
        argument: ValueId,
    ) -> Result<ValueId, Diagnostic> {
        let origin = self.origin(at);
        match intrinsic.0 {
            "parseFloat" | "parseInt" => {
                let text = self.as_implicit_string_at(at, at, argument)?;
                if intrinsic.0 == "parseFloat" {
                    return Ok(self.runtime_call(
                        "nts_parse_float",
                        vec![text],
                        HirType::NUMBER,
                        origin,
                    ));
                }
                let radix = self.intrinsic_number_argument(
                    at,
                    ValueId(argument.0 + 1),
                    Undefined::Constant(0.0),
                )?;
                let radix = self.push(
                    OpKind::Unary {
                        op: UnOp::ToInt32,
                        operand: radix,
                    },
                    HirType::NUMBER,
                    origin.clone(),
                );
                Ok(self.runtime_call("nts_parse_int", vec![text, radix], HirType::NUMBER, origin))
            }
            "Number" => {
                self.realm_number_argument(at, argument, Undefined::ToNumber, NumberHint::Explicit)
            }
            _ => Ok(self.call_number_predicate(at, intrinsic, argument)),
        }
    }

    fn call_number_predicate(
        &mut self,
        at: NodeId,
        intrinsic: IntrinsicId,
        argument: ValueId,
    ) -> ValueId {
        let origin = self.origin(at);
        let tag = self.push(OpKind::TagOf { value: argument }, I32, origin.clone());
        let valid = is_tag(self, at, tag, tags::NUMBER);
        let number = self.new_block();
        let other = self.new_block();
        let done = self.new_block();
        let result = self.push_block_param(done, HirType::Bool, origin.clone());
        self.terminate(Terminator::Branch {
            cond: valid,
            then_target: number,
            then_args: Vec::new(),
            else_target: other,
            else_args: Vec::new(),
        });
        self.switch_to(other);
        let no = self.push(OpKind::ConstBool(false), HirType::Bool, origin.clone());
        self.terminate(Terminator::Jump {
            target: done,
            args: vec![no],
        });
        self.switch_to(number);
        let value = self.push(OpKind::unerase(argument), HirType::NUMBER, origin.clone());
        let answer = match name(intrinsic) {
            "isNaN" => self.push(
                OpKind::Binary {
                    op: BinOp::Ne,
                    lhs: value,
                    rhs: value,
                },
                HirType::Bool,
                origin,
            ),
            method => {
                let helper = match method {
                    "isFinite" => "nts_is_finite",
                    "isInteger" => "nts_is_integer",
                    "isSafeInteger" => "nts_is_safe_integer",
                    _ => unreachable!("unprovided Number predicate"),
                };
                self.runtime_call(helper, vec![value], HirType::Bool, origin)
            }
        };
        self.terminate(Terminator::Jump {
            target: done,
            args: vec![answer],
        });
        self.switch_to(done);
        result
    }
}
