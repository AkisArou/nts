//! Effect proofs at the fixed-layout reflection boundary.

use nts_semantic_schema::{DeclarationModifiers, Library, PropertyKey, SymbolId, VariableKind};

use super::call_site::CallSite;
use super::construction::{CheckedGlobalReference, ReferencedValue};
use super::module_cut_writes::CutEffect;
use super::{Diagnostic, FuncBuilder, HirType, ManagedType, NodeId, ValueId, syntax};

#[derive(Clone, Copy, PartialEq, Eq)]
enum OrdinaryReflection {
    OwnNames,
    OwnDescriptor,
    Define,
    SetPrototype,
}

impl OrdinaryReflection {
    /// These operations use ordinary internal methods, which do not dispatch
    /// to a getter or setter on the target. A Proxy would dispatch to its trap.
    /// The key conversion and `ToPropertyDescriptor` are separate obligations.
    fn for_member(member: &str) -> Option<Self> {
        Some(match member {
            "getOwnPropertyNames" => Self::OwnNames,
            "getOwnPropertyDescriptor" => Self::OwnDescriptor,
            "defineProperty" => Self::Define,
            "setPrototypeOf" => Self::SetPrototype,
            _ => return None,
        })
    }
}

fn descriptor_has_conflicting_keys(properties: &[(String, NodeId)]) -> bool {
    let has = |names: &[&str]| {
        properties
            .iter()
            .any(|(key, _)| names.contains(&key.as_str()))
    };
    has(&["get", "set"]) && has(&["value", "writable"])
}

impl FuncBuilder<'_> {
    /// A source function with its ordinary prototype chain takes a plain
    /// property write without dispatch. Check changes that could give that
    /// particular key a setter, or add an exotic object to its chain.
    pub(super) fn probe_function_data_store(
        &mut self,
        target: NodeId,
        receiver: NodeId,
        key: &PropertyKey,
        source: NodeId,
    ) -> Option<Result<ValueId, Diagnostic>> {
        let name = key.public_name()?;
        let reference = self.ordinary_function_reference(receiver)?;
        if !self.is_module_scope(target)
            || name == "__proto__"
            || self.added_keys.assigned.contains("__proto__")
            || self.function_store_may_dispatch(reference.symbol, name)
        {
            return None;
        }
        Some((|| {
            self.read_constructor_binding(receiver, &reference)?;
            self.evaluate_selected_member_key(target)?;
            let value = self.lower_expression(source)?;
            if self.a_handler_in_this_function_would_catch() {
                self.emit_the_raise_test(&self.origin(target));
            }
            Ok(value)
        })())
    }

    /// Replacing or deleting the selected own field can invalidate the
    /// source supplier even when ordinary layout could use a slot.
    pub(super) fn cut_data_can_dispatch(&self, face: super::TypeId, key: &PropertyKey) -> bool {
        let Some(name) = key.public_name() else {
            return true;
        };
        self.added_keys.deleted.contains(name)
            || (0..=u32::MAX).zip(&self.snapshot.nodes).any(|(index, _)| {
                let at = NodeId(index);
                let Some(site) = self.invocation(at) else {
                    return false;
                };
                if self.member_access(site.callee).is_some_and(|(_, key)| {
                    matches!(key.as_str(), "__defineGetter__" | "__defineSetter__")
                }) {
                    return site.arguments(self).first().is_none_or(|key| {
                        self.proven_member_name(*key).is_none_or(|key| key == name)
                    });
                }
                let Some((global, operation)) = self.builtin_global_member(site.callee) else {
                    return false;
                };
                if global.library != Library::Es {
                    return false;
                }
                let arguments = site.arguments(self);
                if arguments.first().is_some_and(|&target| {
                    let source = self
                        .cut_const_initializer(target)
                        .unwrap_or_else(|| self.through_assertions(target));
                    self.ordinary_class_prototype(target).is_some()
                        || self.ordinary_constructor(target).is_some()
                        || self.ordinary_function_reference(target).is_some()
                        // The dictionary storage used by literal supplies
                        // cannot designate one of the fixed-record owners.
                        || matches!(
                            self.type_of(source),
                            Some(HirType::Managed(ManagedType::Table(_, _)))
                        )
                        || self
                            .cut_const_initializer(target)
                            .or_else(|| {
                                let target = self.through_assertions(target);
                                (self.kind_of(target) == Some(syntax::OBJECT_LITERAL_EXPRESSION))
                                    .then_some(target)
                            })
                            .filter(|&literal| {
                                self.kind_of(literal) == Some(syntax::OBJECT_LITERAL_EXPRESSION)
                            })
                            .and_then(|literal| self.hierarchy.literal_methods.allocation(literal))
                            .is_some_and(|owner| {
                                self.hierarchy
                                    .access_families
                                    .reaching(face)
                                    .all(|supply| supply != owner)
                            })
                }) {
                    return false;
                }
                match (
                    global.name.as_str(),
                    operation.as_str(),
                    arguments.as_slice(),
                ) {
                    ("Object" | "Reflect", "defineProperty", [_, key, descriptor]) => {
                        self.proven_member_name(*key).is_none_or(|key| key == name)
                            && self.well_known_reflection_key(*key).is_none()
                            && !self.defines_data_property(*descriptor)
                    }
                    ("Object", "defineProperties", [_, descriptors]) => self
                        .ordinary_descriptor_properties(self.through_assertions(*descriptors))
                        .is_none_or(|properties| properties.iter().any(|(key, _)| key == name)),
                    _ => false,
                }
            })
    }

    fn function_store_may_dispatch(&self, function: SymbolId, name: &str) -> bool {
        (0..=u32::MAX).zip(&self.snapshot.nodes).any(|(index, _)| {
            let at = NodeId(index);
            if self
                .member_access(at)
                .is_some_and(|(_, key)| key == "__defineSetter__")
            {
                return !self.call_only_published_after_init(at);
            }
            let Some(site) = self.invocation(at) else {
                return false;
            };
            if self.call_only_published_after_init(at) {
                return false;
            }
            if site.construct {
                return self
                    .checked_global_reference(site.callee)
                    .is_some_and(|global| {
                        global.library == Library::Es && global.name == "Function"
                    });
            }
            if self
                .checked_global_reference(site.callee)
                .is_some_and(|global| global.library == Library::Es && global.name == "eval")
            {
                return true;
            }
            let Some((global, operation)) = self.builtin_global_member(site.callee) else {
                return false;
            };
            let arguments = site.arguments(self);
            let [receiver, rest @ ..] = arguments.as_slice() else {
                return false;
            };
            if global.library != Library::Es {
                return false;
            }
            if global.name == "Reflect" && operation == "set" {
                return rest.first().is_none_or(|key| {
                    self.proven_member_name(*key)
                        .is_none_or(|key| key == "__proto__")
                        && self.well_known_reflection_key(*key).is_none()
                });
            }
            if self.ordinary_class_prototype(*receiver).is_some()
                || self.ordinary_constructor(*receiver).is_some()
                || self
                    .ordinary_function_reference(*receiver)
                    .is_some_and(|target| target.symbol != function)
                || self.kind_of(self.cut_const_initializer(*receiver).unwrap_or(*receiver))
                    == Some(syntax::OBJECT_LITERAL_EXPRESSION)
            {
                return false;
            }
            match (global.name.as_str(), operation.as_str(), rest) {
                ("Object" | "Reflect", "setPrototypeOf", [_]) => true,
                ("Object" | "Reflect", "defineProperty", [key, descriptor]) => {
                    self.proven_member_name(*key).is_none_or(|key| key == name)
                        && self.well_known_reflection_key(*key).is_none()
                        && !self.defines_data_property(*descriptor)
                }
                ("Object", "defineProperties", [descriptors]) => self
                    .ordinary_descriptor_properties(self.through_assertions(*descriptors))
                    .is_none_or(|properties| properties.iter().any(|(key, _)| key == name)),
                ("Object", "assign", sources) => sources.iter().any(|&source| {
                    self.ordinary_descriptor_properties(self.through_assertions(source))
                        .is_none_or(|properties| {
                            properties.iter().any(|(key, _)| key == "__proto__")
                        })
                }),
                _ => false,
            }
        })
    }

    /// A declaration or immutable binding of a function created by this
    /// program. Its own-property operations work on the function object,
    /// even when the callable has no layout or has an altered prototype.
    fn ordinary_function_reference(&self, at: NodeId) -> Option<ReferencedValue> {
        let at = self.through_assertions(at);
        let reference = self.referenced_value(at)?;
        let declared = self
            .referenced_declaration(reference.symbol)
            .is_some_and(|body| {
                self.kind_of(body) == Some(syntax::FUNCTION_DECLARATION)
                    && self.defines(body)
                    && self
                        .name_node(body)
                        .is_some_and(|name| !super::reassigned_anywhere(self, name))
            });
        let literal = self.cut_const_initializer(at).is_some_and(|initializer| {
            matches!(
                self.kind_of(initializer),
                Some(syntax::FUNCTION_EXPRESSION | syntax::ARROW_FUNCTION)
            )
        });
        (declared || literal).then_some(reference)
    }

    fn ordinary_constructor(&self, receiver: NodeId) -> Option<(NodeId, ReferencedValue)> {
        let (class, reference) = self.static_class_reference(receiver)?;
        let name = self.name_node(class)?;
        let symbol = self.source_constructor_class(&reference)?;
        if super::reassigned_anywhere(self, name)
            || !self.an_implemented_class(symbol)
            || self
                .children(class)
                .iter()
                .any(|&at| self.kind_of(at) == Some(syntax::DECORATOR))
        {
            return None;
        }
        Some((class, reference))
    }

    fn ordinary_class_prototype(&self, at: NodeId) -> Option<(NodeId, NodeId, ReferencedValue)> {
        let at = self.through_assertions(at);
        let (receiver, key) = self.member_access(at)?;
        if key != "prototype" {
            return None;
        }
        let (class, reference) = self.ordinary_constructor(receiver)?;
        Some((class, receiver, reference))
    }

    fn ordinary_class_prototype_effects(&mut self, at: NodeId) -> Option<Result<(), Diagnostic>> {
        let (_, receiver, reference) = self.ordinary_class_prototype(at)?;
        Some(
            self.read_constructor_binding(receiver, &reference)
                .and_then(|()| self.evaluate_selected_member_key(self.through_assertions(at))),
        )
    }

    pub(super) fn ordinary_prototype_member_effects(
        &mut self,
        at: NodeId,
    ) -> Option<Result<(), Diagnostic>> {
        self.ordinary_prototype_member_read(at, false)
    }

    fn ordinary_prototype_member_read(
        &mut self,
        at: NodeId,
        require_function_identity: bool,
    ) -> Option<Result<(), Diagnostic>> {
        let (prototype, method) = self.member_access(self.through_assertions(at))?;
        let (class, _, _) = self.ordinary_class_prototype(prototype)?;
        if !self.stable_prototype_method(at, class, &method, require_function_identity) {
            return None;
        }
        Some((|| {
            self.ordinary_reflection_receiver(prototype)?;
            self.evaluate_selected_member_key(self.through_assertions(at))
        })())
    }

    fn ordinary_reflection_receiver(&mut self, at: NodeId) -> Result<Option<NodeId>, Diagnostic> {
        if let Some(result) = self.ordinary_class_prototype_effects(at) {
            return result.map(|()| None);
        }
        if let Some((class, reference)) = self.ordinary_constructor(at) {
            self.read_constructor_binding(at, &reference)?;
            return Ok(Some(class));
        }
        if let Some(reference) = self.ordinary_function_reference(at) {
            self.read_constructor_binding(at, &reference)?;
            return Ok(None);
        }
        if self.kind_of(self.through_assertions(at)) == Some(syntax::OBJECT_LITERAL_EXPRESSION) {
            return self.lower_for_its_effects(at).map(|()| None);
        }
        if let Some(result) = self.ordinary_prototype_member_read(at, true) {
            return result.map(|()| None);
        }
        self.lower_for_its_effects(at)?;
        if self.is_terminated() {
            Ok(None)
        } else {
            Err(self.unsupported(at, "reflection on a receiver of unresolved identity"))
        }
    }

    fn well_known_reflection_key(
        &self,
        at: NodeId,
    ) -> Option<super::construction::CheckedGlobalReference> {
        let (global, _) = self.builtin_global_member(at)?;
        let ty = self.snapshot.node_types.get(&at)?;
        (global.library == Library::Es
            && global.name == "Symbol"
            && self
                .snapshot
                .well_known_symbols
                .values()
                .any(|symbol| symbol == ty))
        .then_some(global)
    }

    fn ordinary_reflection_key(&mut self, at: NodeId) -> Result<(), Diagnostic> {
        // A well-known symbol is an immutable data property of the supplied
        // Symbol constructor, even when it cannot be materialized as a value.
        if let Some(global) = self.well_known_reflection_key(at) {
            self.check_global_reference_initialized(at, &global)?;
            return self.evaluate_selected_member_key(at);
        }
        let value = self.lower_expression(at)?;
        // A throwing key expression transfers control before ToPropertyKey.
        if self.is_terminated() {
            return Ok(());
        }
        match self.values[value.0 as usize].ty {
            HirType::Managed(ManagedType::String | ManagedType::Symbol)
            | HirType::Bool
            | HirType::BigInt
            | HirType::Int { .. }
            | HirType::Float { .. } => Ok(()),
            _ => Err(self.unsupported(at, "a reflection key that might run a conversion")),
        }
    }

    fn ordinary_descriptor(&mut self, at: NodeId) -> Result<Option<Vec<CutEffect>>, Diagnostic> {
        let literal = self.through_assertions(at);
        let mut effects = Vec::new();
        if self.is_terminated() {
            return Ok(Some(effects));
        }
        if let Some(properties) = self.ordinary_descriptor_properties(literal) {
            let conflicts = descriptor_has_conflicting_keys(&properties);
            for (key, property) in properties {
                if self.is_terminated() {
                    break;
                }
                match self.children(property).as_slice() {
                    [_, value] if self.kind_of(property) == Some(syntax::PROPERTY_ASSIGNMENT) => {
                        if !conflicts
                            && matches!(key.as_str(), "get" | "set")
                            && !self.is_the_undefined_literal(*value)
                        {
                            effects.push(CutEffect::Register(self.cut_callback(*value, None)?));
                        } else {
                            self.lower_for_its_effects(*value)?;
                        }
                    }
                    [_] if self.kind_of(property)
                        == Some(syntax::SHORTHAND_PROPERTY_ASSIGNMENT)
                        && (conflicts || !matches!(key.as_str(), "get" | "set")) =>
                    {
                        self.property_parts(property, None)?;
                    }
                    _ => {
                        return Err(self.unsupported(
                            property,
                            "a descriptor property without an initializer",
                        ));
                    }
                }
            }
            if conflicts {
                return Ok(None);
            }
        } else if self.probed_descriptor_reference(at) {
            self.lower_for_its_effects(at)?;
        } else if let Some(reference) = self.unchanged_data_descriptor(at) {
            self.read_constructor_binding(at, &reference)?;
        } else {
            return Err(self.unsupported(at, "a property descriptor with unresolved reads"));
        }
        Ok(Some(effects))
    }

    fn ordinary_descriptor_properties(&self, literal: NodeId) -> Option<Vec<(String, NodeId)>> {
        if self.kind_of(literal) != Some(syntax::OBJECT_LITERAL_EXPRESSION) {
            return None;
        }
        self.children(literal)
            .into_iter()
            .map(|property| {
                if !matches!(
                    self.kind_of(property),
                    Some(syntax::PROPERTY_ASSIGNMENT | syntax::SHORTHAND_PROPERTY_ASSIGNMENT)
                ) {
                    return None;
                }
                let name = self.name_node(property)?;
                if self.kind_of(name) == Some(syntax::COMPUTED_PROPERTY_NAME) {
                    return None;
                }
                let key = self.literal_name(name)?;
                if key == "__proto__" {
                    let parts = self.children(property);
                    let [_, value] = parts.as_slice() else {
                        return None;
                    };
                    if self.kind_of(self.through_assertions(*value)) != Some(syntax::NULL_KEYWORD) {
                        return None;
                    }
                }
                Some((key, property))
            })
            .collect()
    }

    /// Dropping an ordinary literal retains the operand effects of its data
    /// properties. An explicit null prototype needs no layout or setter.
    pub(super) fn discard_proven_data_literal(
        &mut self,
        at: NodeId,
    ) -> Option<Result<(), Diagnostic>> {
        let properties = self.ordinary_descriptor_properties(at)?;
        Some((|| {
            for (_, property) in properties {
                if self.is_terminated() {
                    break;
                }
                match self.children(property).as_slice() {
                    [_, value] if self.kind_of(property) == Some(syntax::PROPERTY_ASSIGNMENT) => {
                        self.lower_for_its_effects(*value)?;
                    }
                    [_] => {
                        self.property_parts(property, None)?;
                    }
                    _ => return Err(self.unsupported(property, "a data property without a value")),
                }
            }
            Ok(())
        })())
    }

    fn unchanged_data_descriptor(&self, at: NodeId) -> Option<ReferencedValue> {
        let literal = self.cut_const_initializer(at)?;
        let properties = self.ordinary_descriptor_properties(literal)?;
        if properties
            .iter()
            .any(|(key, _)| matches!(key.as_str(), "get" | "set"))
        {
            return None;
        }
        let reference = self.referenced_value(at)?;
        if self.reference_start(at) != Some(reference.symbol) {
            return None;
        }
        let (symbol, _) = self.const_initializer(at)?;
        let &[declaration] = self.snapshot.symbols[symbol.0 as usize]
            .declarations
            .as_slice()
        else {
            return None;
        };
        let name = self.name_node(declaration)?;
        if super::module_bindings::published_binding(self, &mut None, declaration, symbol) {
            return None;
        }
        for (index, node) in (0..=u32::MAX).zip(&self.snapshot.nodes) {
            let use_site = NodeId(index);
            if node.symbol != Some(symbol) || use_site == name {
                continue;
            }
            let call = self
                .syntactic_parent(use_site)
                .and_then(|parent| self.call_site(parent))?;
            let (global, member) = self.builtin_global_member(call.callee)?;
            let args = call.arguments(self);
            if global.library != Library::Es
                || global.name != "Object"
                || member != "defineProperty"
                || args.as_slice().get(2) != Some(&use_site)
            {
                return None;
            }
        }
        Some(reference)
    }

    /// An own data property of a private const literal. Every use of its
    /// receiver must leave the object private and its properties unchanged.
    pub(super) fn unchanged_const_data_member(&self, access: NodeId) -> Option<NodeId> {
        let (receiver, key) = self.member_access(access)?;
        let receiver = self.through_assertions(receiver);
        let (symbol, literal) = self.const_initializer(receiver)?;
        let properties = self.ordinary_descriptor_properties(self.through_assertions(literal))?;
        let mut selected = properties.iter().filter(|(name, _)| *name == key);
        let (_, property) = selected.next()?;
        if selected.next().is_some() || key == "__proto__" {
            return None;
        }
        let [_, value] = self.children(*property)[..] else {
            return None;
        };
        let [declaration] = self.snapshot.symbols[symbol.0 as usize]
            .declarations
            .as_slice()
        else {
            return None;
        };
        if super::module_exports::declaration_is_exported(self, *declaration)
            || self.snapshot.modules.iter().any(|module| {
                module
                    .exports
                    .iter()
                    .any(|(_, export)| self.denoted_symbol(*export) == symbol)
            })
        {
            return None;
        }
        let name = self.name_node(*declaration)?;
        (0..=u32::MAX)
            .map(NodeId)
            .zip(&self.snapshot.nodes)
            .all(|(at, node)| {
                node.symbol != Some(symbol)
                    || at == name
                    || self.reads_private_data_member(at, &properties)
            })
            .then_some(value)
    }

    fn reads_private_data_member(&self, at: NodeId, properties: &[(String, NodeId)]) -> bool {
        let Some(access) = self.syntactic_parent(at) else {
            return false;
        };
        let Some((receiver, key)) = self.member_access(access) else {
            return false;
        };
        if receiver != at
            || key == "__proto__"
            || !properties.iter().any(|(own, _)| own == &key)
            || self.stands_on_the_target_side(access)
            || self.ancestor(access, syntax::DELETE_EXPRESSION).is_some()
        {
            return false;
        }
        // A method call supplies the receiver as `this`, which would
        // let the object escape even though the syntax only reads a member.
        let mut value = access;
        while let Some(parent) = self.syntactic_parent(value) {
            if self.through_assertions(parent) != access {
                return self
                    .call_site(parent)
                    .is_none_or(|call| self.through_assertions(call.callee) != access);
            }
            value = parent;
        }
        true
    }

    pub(super) fn const_initializer(&self, at: NodeId) -> Option<(SymbolId, NodeId)> {
        let symbol = self.reference_start(at)?;
        Some((symbol, self.const_initializer_of(symbol)?))
    }

    pub(super) fn const_initializer_of(&self, symbol: SymbolId) -> Option<NodeId> {
        let [declaration] = self.snapshot.symbols[symbol.0 as usize]
            .declarations
            .as_slice()
        else {
            return None;
        };
        let [_, _, _, Some(source)] = self.child_slots::<4>(*declaration)? else {
            return None;
        };
        (self.declaration_kind(*declaration) == VariableKind::Const).then_some(source)
    }

    fn probed_descriptor_reference(&self, at: NodeId) -> bool {
        self.const_initializer(at).is_some_and(|(symbol, source)| {
            self.bindings.contains_key(&symbol.0) && self.probed_descriptors.contains(&source)
        })
    }

    fn stable_prototype_method(
        &self,
        read: NodeId,
        class: NodeId,
        name: &str,
        require_function_identity: bool,
    ) -> bool {
        let key = PropertyKey::Name(name.to_owned());
        let mut members = self.children(class).into_iter().filter(|&member| {
            !super::is_static_member(self.snapshot, member)
                && self.member_key(member).as_ref() == Some(&key)
        });
        let method = |at| self.kind_of(at) == Some(syntax::METHOD_DECLARATION);
        members.next().is_some_and(method)
            && members.all(method)
            // Assignment can replace the value of an own data property, but
            // cannot change the property's read into an accessor invocation.
            && !(require_function_identity && self.added_keys.assigned.contains(name))
            && !self.added_keys.deleted.contains(name)
            && !self.prototype_method_can_be_redefined(
                read,
                class,
                name,
                require_function_identity,
            )
    }

    fn prototype_method_can_be_redefined(
        &self,
        read: NodeId,
        class: NodeId,
        name: &str,
        require_function_identity: bool,
    ) -> bool {
        (0..=u32::MAX).zip(&self.snapshot.nodes).any(|(index, _)| {
            let Some(site) = self.call_site(NodeId(index)) else {
                return false;
            };
            let Some((global, member)) = self.builtin_global_member(site.callee) else {
                return false;
            };
            if !matches!(
                (global.name.as_str(), member.as_str()),
                ("Object" | "Reflect", "defineProperty")
                    | ("Object", "defineProperties")
                    | ("Reflect", "set")
            ) {
                return false;
            }
            if self.is_module_scope(read) && self.call_only_published_after_init(site.id) {
                return false;
            }
            let arguments = site.arguments(self);
            let [receiver, rest @ ..] = arguments.as_slice() else {
                return false;
            };
            if self
                .ordinary_class_prototype(*receiver)
                .is_some_and(|(owner, ..)| owner != class)
                || self.ordinary_constructor(*receiver).is_some()
                || self.ordinary_function_reference(*receiver).is_some()
                || self.kind_of(self.through_assertions(*receiver))
                    == Some(syntax::OBJECT_LITERAL_EXPRESSION)
            {
                return false;
            }
            match (member.as_str(), rest) {
                ("defineProperty", [key, descriptor]) => {
                    !(self
                        .proven_member_name(*key)
                        .or_else(|| self.guarded_reflection_key(site, *receiver, *key))
                        .is_some_and(|key| key != name)
                        || self.well_known_reflection_key(*key).is_some()
                        || self.restores_prototype_descriptor(class, *key, *descriptor)
                        || (!require_function_identity && self.defines_data_property(*descriptor)))
                }
                _ => true,
            }
        })
    }

    fn call_only_published_after_init(&self, at: NodeId) -> bool {
        self.enclosing_callable(at).is_some_and(|owner| {
            self.hierarchy
                .literal_methods
                .closed_functions()
                .is_some_and(|functions| functions.only_published(self, owner))
        })
    }

    fn defines_data_property(&self, descriptor: NodeId) -> bool {
        let Some(properties) =
            self.ordinary_descriptor_properties(self.through_assertions(descriptor))
        else {
            return false;
        };
        properties
            .iter()
            .any(|(name, _)| matches!(name.as_str(), "value" | "writable"))
            && !properties
                .iter()
                .any(|(name, _)| matches!(name.as_str(), "get" | "set"))
    }

    /// An immediate call in the true arm of a strict comparison takes the
    /// tested key. Require lexical reads of the arguments before the key and
    /// no intervening statement. A receiver call or lookup could change it.
    fn guarded_reflection_key(
        &self,
        site: super::CallSite,
        receiver: NodeId,
        key: NodeId,
    ) -> Option<String> {
        let lexical_binding = |at| {
            let symbol = self.reference_start(at)?;
            let [declaration] = self.snapshot.symbols[symbol.0 as usize]
                .declarations
                .as_slice()
            else {
                return None;
            };
            (matches!(
                self.kind_of(*declaration),
                Some(syntax::PARAMETER | syntax::VARIABLE_DECLARATION | syntax::BINDING_ELEMENT)
            ) && self.node(*declaration).flags & syntax::NODE_FLAGS_AMBIENT == 0
                && !self.is_module_scope(*declaration))
            .then_some(symbol)
        };
        lexical_binding(receiver)?;
        let symbol = lexical_binding(key)?;
        if self.kind_of(site.callee) != Some(syntax::PROPERTY_ACCESS_EXPRESSION) {
            return None;
        }
        let statement = self.syntactic_parent(site.id)?;
        if self.kind_of(statement) != Some(syntax::EXPRESSION_STATEMENT) {
            return None;
        }
        let parent = self.syntactic_parent(statement)?;
        let (guard, arm) = if self.kind_of(parent) == Some(syntax::BLOCK) {
            if self.children(parent).first() != Some(&statement) {
                return None;
            }
            (self.syntactic_parent(parent)?, parent)
        } else {
            (parent, statement)
        };
        let children = self.children(guard);
        let [condition, then_arm, ..] = children.as_slice() else {
            return None;
        };
        if self.kind_of(guard) != Some(syntax::IF_STATEMENT) || *then_arm != arm {
            return None;
        }
        let condition = self.through_parentheses(*condition);
        let parts = self.children(condition);
        let [left, operator, right] = parts.as_slice() else {
            return None;
        };
        if self.kind_of(condition) != Some(syntax::BINARY_EXPRESSION)
            || self.kind_of(*operator) != Some(syntax::EQUALS_EQUALS_EQUALS_TOKEN)
        {
            return None;
        }
        if self.reference_start(*left) == Some(symbol) {
            self.proven_member_name(*right)
        } else if self.reference_start(*right) == Some(symbol) {
            self.proven_member_name(*left)
        } else {
            None
        }
    }

    /// Applying the descriptor of the same own data property preserves its
    /// method when the descriptor has only been inspected or had its flags set.
    fn restores_prototype_descriptor(
        &self,
        class: NodeId,
        key: NodeId,
        descriptor: NodeId,
    ) -> bool {
        let Some((symbol, source)) = self.const_initializer(descriptor) else {
            return false;
        };
        let Some(site) = self.call_site(source) else {
            return false;
        };
        if !self
            .builtin_global_member(site.callee)
            .is_some_and(|(global, member)| {
                global.library == Library::Es
                    && global.name == "Object"
                    && OrdinaryReflection::for_member(&member)
                        == Some(OrdinaryReflection::OwnDescriptor)
            })
        {
            return false;
        }
        let args = site.arguments(self);
        let [receiver, original_key] = args.as_slice() else {
            return false;
        };
        let stable_key = self.reference_start(key).is_some_and(|key| {
            self.reference_start(*original_key) == Some(key)
                && self.snapshot.symbols[key.0 as usize]
                    .declarations
                    .iter()
                    .all(|&declaration| self.declaration_kind(declaration) == VariableKind::Const)
        });
        stable_key
            && self
                .ordinary_class_prototype(*receiver)
                .is_some_and(|(owner, ..)| owner == class)
            && self.snapshot.mentions_of(symbol).iter().all(|&mention| {
                mention == descriptor
                    || self.node(mention).parent.is_some_and(|parent| {
                        self.member_access(parent).is_some_and(|(object, field)| {
                            object == mention && field == "enumerable"
                        }) || self.kind_of(parent) == Some(syntax::VARIABLE_DECLARATION)
                            && self.name_node(parent) == Some(mention)
                            || self.kind_of(parent) == Some(syntax::BINARY_EXPRESSION)
                                && self.children(parent).get(1).is_some_and(|&operator| {
                                    self.kind_of(operator)
                                        == Some(syntax::EQUALS_EQUALS_EQUALS_TOKEN)
                                })
                    })
            })
    }

    pub(super) fn probe_descriptor_read(
        &mut self,
        at: NodeId,
    ) -> Option<Result<ValueId, Diagnostic>> {
        if !self.probing_cut_writes() {
            return None;
        }
        let (receiver, key) = self.member_access(at)?;
        if !self.probed_descriptor_reference(receiver) {
            return None;
        }
        let ty = match key.as_str() {
            "enumerable" | "configurable" => HirType::Bool,
            "value" => HirType::Erased,
            _ => return None,
        };
        Some((|| {
            self.lower_expression(receiver)?;
            self.evaluate_selected_member_key(at)?;
            let origin = self.origin(at);
            if self.a_handler_in_this_function_would_catch() {
                self.emit_the_raise_test(&origin);
            }
            Ok(self.unknown_cut_value(at, ty))
        })())
    }

    pub(super) fn discard_descriptor_flag_assignment(
        &mut self,
        at: NodeId,
    ) -> Option<Result<(), Diagnostic>> {
        if self.kind_of(at) != Some(syntax::BINARY_EXPRESSION) {
            return None;
        }
        let [left, operator, right] = self.children(at).as_slice().try_into().ok()?;
        if self.kind_of(operator) != Some(syntax::EQUALS_TOKEN) {
            return None;
        }
        let (receiver, key) = self.member_access(left)?;
        if key != "enumerable" || !self.probed_descriptor_reference(receiver) {
            return None;
        }
        Some((|| {
            self.lower_expression(receiver)?;
            self.evaluate_selected_member_key(left)?;
            self.lower_for_its_effects(right)?;
            if self.a_handler_in_this_function_would_catch() {
                self.emit_the_raise_test(&self.origin(at));
            }
            Ok(())
        })())
    }

    fn reflection_prototype_operand(&mut self, at: NodeId) -> Result<(), Diagnostic> {
        // Reading a lexical binding for SetPrototypeOf does not require the
        // prototype object to have a representation. The ordinary internal
        // operation does not call through its proposed prototype, either.
        if let Some(symbol) = self.reference_start(at) {
            let symbol = self.denoted_symbol(symbol);
            if let [declaration] = self.snapshot.symbols[symbol.0 as usize]
                .declarations
                .as_slice()
                && self.is_module_scope(*declaration)
                && self.kind_of(*declaration) == Some(syntax::VARIABLE_DECLARATION)
                && !self
                    .node(*declaration)
                    .modifiers
                    .contains(DeclarationModifiers::DECLARE)
                && self.node(*declaration).flags & syntax::NODE_FLAGS_AMBIENT == 0
            {
                return self.check_initialized(at, symbol.0);
            }
        }
        self.lower_for_its_effects(at)
    }

    fn prove_ordinary_reflection(
        &mut self,
        at: NodeId,
        op: OrdinaryReflection,
        arguments: &[NodeId],
    ) -> Result<(), Diagnostic> {
        match (op, arguments) {
            (OrdinaryReflection::OwnNames, [receiver]) => {
                self.ordinary_reflection_receiver(*receiver).map(drop)
            }
            (OrdinaryReflection::OwnDescriptor, [receiver, key]) => {
                self.ordinary_reflection_receiver(*receiver)?;
                if !self.is_terminated() {
                    self.ordinary_reflection_key(*key)?;
                }
                Ok(())
            }
            (OrdinaryReflection::Define, [receiver, key, descriptor]) => {
                let constructor = self.ordinary_reflection_receiver(*receiver)?;
                if self.is_terminated() {
                    return Ok(());
                }
                self.ordinary_reflection_key(*key)?;
                let effects = self.ordinary_descriptor(*descriptor)?;
                if self.is_terminated() {
                    return Ok(());
                }
                let Some(mut effects) = effects else {
                    // ToPropertyDescriptor rejects an accessor/data conflict
                    // after evaluating the arguments and before defining anything.
                    let error = self.unknown_cut_value(at, HirType::Erased);
                    return self.throw_erased(at, error);
                };
                if let Some(class) = constructor {
                    self.reflected_static_field_writes(class, *key, |global| {
                        effects.push(CutEffect::Write(global));
                    });
                }
                self.place_cut_effects(at, effects);
                Ok(())
            }
            (OrdinaryReflection::SetPrototype, [receiver, prototype]) => {
                if self.ordinary_reflection_receiver(*receiver)?.is_some() {
                    return Err(self.unsupported(at, "reflection changing the class inheritance"));
                }
                if !self.is_terminated() {
                    self.reflection_prototype_operand(*prototype)?;
                }
                Ok(())
            }
            _ => Err(self.unsupported(at, "reflection with unresolved operands")),
        }
    }

    fn reflected_static_field_writes(
        &self,
        class: NodeId,
        key: NodeId,
        mut write: impl FnMut(u32),
    ) {
        let key = (self.kind_of(key) == Some(syntax::STRING_LITERAL))
            .then(|| self.literal_name(key).map(PropertyKey::Name))
            .flatten();
        // A definition on a constructor can replace the property that backs a
        // static slot, including by shadowing an inherited slot. This is a
        // direct write even when neither operand can run authored code.
        let mut classes = rustc_hash::FxHashSet::default();
        let mut current = Some(class);
        while let Some(class) = current.filter(|class| classes.insert(*class)) {
            current = crate::hir::native::superclass(self.snapshot, class);
        }
        for (&symbol, &global) in &self.module.variables {
            if self.snapshot.symbols[symbol as usize]
                .declarations
                .iter()
                .any(|&declaration| {
                    super::is_static_member(self.snapshot, declaration)
                        && self
                            .enclosing_class(declaration)
                            .is_some_and(|owner| classes.contains(&owner))
                        && key
                            .as_ref()
                            .is_none_or(|key| self.member_key(declaration).as_ref() == Some(key))
                })
            {
                write(global);
            }
        }
    }

    fn object_reflection(
        &self,
        at: NodeId,
    ) -> Option<(CallSite, CheckedGlobalReference, OrdinaryReflection)> {
        let site = self.call_site(at).filter(|site| !site.optional)?;
        let (global, member) = self.builtin_global_member(site.callee)?;
        if global.library != Library::Es || global.name != "Object" {
            return None;
        }
        Some((site, global, OrdinaryReflection::for_member(&member)?))
    }

    /// Once the replay is unresolved, a recognized property definition can
    /// still write the same static slots. The whole-program scan already
    /// visits the bodies of callbacks it might install, including any
    /// definitions inside those bodies.
    pub(super) fn census_reflection_writes(&self, at: NodeId, write: impl FnMut(u32)) {
        let Some((site, _, OrdinaryReflection::Define)) = self.object_reflection(at) else {
            return;
        };
        let arguments = site.arguments(self);
        if let [receiver, key, _] = arguments.as_slice()
            && let Some((class, _)) = self.ordinary_constructor(*receiver)
        {
            self.reflected_static_field_writes(class, *key, write);
        }
    }

    /// The result is unused, so only the checked builtin and its operands
    /// need a proof. In particular, a descriptor getter is a value here.
    pub(super) fn discard_ordinary_reflection(
        &mut self,
        at: NodeId,
    ) -> Option<Result<(), Diagnostic>> {
        let (site, global, op) = self.object_reflection(at)?;
        Some(self.replay_ordinary_reflection(site, &global, op))
    }

    fn replay_ordinary_reflection(
        &mut self,
        site: CallSite,
        global: &CheckedGlobalReference,
        op: OrdinaryReflection,
    ) -> Result<(), Diagnostic> {
        self.check_global_reference_initialized(site.callee, global)?;
        self.prove_ordinary_reflection(site.id, op, &site.arguments(self))?;
        // Even a valid descriptor may raise on an ordinary receiver. Keep
        // the handler edge if the operation could complete normally.
        if !self.is_terminated() && self.a_handler_in_this_function_would_catch() {
            self.emit_the_raise_test(&self.origin(site.id));
        }
        Ok(())
    }

    /// Only the isolated probe sees these unknown values. Their types describe
    /// the builtin result, with no constant facts. Ordinary lowering places
    /// the control flow and all consumers, including the body of a names loop.
    pub(super) fn probe_reflection_result(
        &mut self,
        at: NodeId,
    ) -> Option<Result<ValueId, Diagnostic>> {
        if !self.probing_cut_writes() {
            return None;
        }
        let (site, global, op) = self.object_reflection(at)?;
        let ty = match op {
            OrdinaryReflection::OwnNames => HirType::Managed(ManagedType::Array(Box::new(
                HirType::Managed(ManagedType::String),
            ))),
            OrdinaryReflection::OwnDescriptor => HirType::Erased,
            OrdinaryReflection::Define => {
                // A successful definition returns the receiver itself. Only
                // replay the value use when the ordinary descriptor proves
                // that there can be no result carrying that identity.
                let [_, _, descriptor] = site.arguments(self).as_slice().try_into().ok()?;
                let properties =
                    self.ordinary_descriptor_properties(self.through_assertions(descriptor))?;
                if !descriptor_has_conflicting_keys(&properties) {
                    return None;
                }
                self.type_of(at).unwrap_or(HirType::Erased)
            }
            OrdinaryReflection::SetPrototype => return None,
        };
        Some((|| {
            self.replay_ordinary_reflection(site, &global, op)?;
            if op == OrdinaryReflection::OwnDescriptor && !self.is_terminated() {
                self.probed_descriptors.insert(at);
            }
            Ok(self.unknown_cut_value(at, ty))
        })())
    }

    pub(super) fn probe_class_prototype_delete(
        &mut self,
        target: NodeId,
    ) -> Option<Result<(), Diagnostic>> {
        if !self.probing_cut_writes() {
            return None;
        }
        let (receiver, _) = self.member_access(target)?;
        let result = self.ordinary_class_prototype_effects(receiver)?;
        Some((|| {
            result?;
            if let Some(key) = self.computed_member_key(target) {
                self.ordinary_reflection_key(key)?;
            }
            if self.a_handler_in_this_function_would_catch() {
                self.emit_the_raise_test(&self.origin(target));
            }
            Ok(())
        })())
    }
}
