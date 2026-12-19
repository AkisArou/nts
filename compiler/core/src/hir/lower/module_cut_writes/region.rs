//! Authored effects when a region has no executable HIR.

use nts_semantic_schema::VariableKind;
use rustc_hash::{FxHashMap, FxHashSet};

use super::source_facts::{
    actual_construction, array_items, conditional_parts, is_async, is_generator,
    iteration_suppliers, lexical_supplier, literal_index, literal_supplier, nullish, numeric_key,
    ordinary_array, pattern_key, private_brand, region_primitive, source_receivers, weak_ref_value,
};
use super::{ClosureSource, CutProbe, Effects, ReferenceUse, RegisteredCallback, replay_type_only};
use crate::hir::lower::{
    Callee, Copy, FuncBuilder, MethodAccessor, NodeId, PropertyKey, TypeId, is_static_member,
    reassigned_anywhere, syntax,
};

#[derive(Clone, Copy)]
enum WrittenValue {
    Primitive,
    Source(NodeId),
    Unknown,
}

#[derive(Clone, Copy)]
enum MemberOperation {
    Read,
    Write(WrittenValue),
}

impl MemberOperation {
    fn accessor(self) -> MethodAccessor {
        match self {
            Self::Read => MethodAccessor::Get,
            Self::Write(_) => MethodAccessor::Set,
        }
    }
}

impl<'shared> Effects<'shared> {
    fn region_context<'a>(&self, caller: &FuncBuilder<'a>) -> FuncBuilder<'a>
    where
        'shared: 'a,
    {
        let copy = Copy {
            substitution: caller.substitution.clone(),
            sources: caller.sources.clone(),
            suffix: caller.suffix.clone(),
            ..Copy::default()
        };
        let mut probe = self.shared.builder(caller.snapshot, caller.foreign, copy);
        probe.cut_probe = CutProbe::Collect;
        probe
    }

    pub(super) fn visit_opaque(&mut self, caller: &FuncBuilder, root: NodeId) -> Option<()> {
        let mut probe = self.region_context(caller);
        self.walk_region(&mut probe, vec![root])
    }

    pub(super) fn visit_authored_region(
        &mut self,
        probe: &FuncBuilder,
        declaration: NodeId,
    ) -> Option<()> {
        if !self.regions.insert((declaration, probe.suffix.clone())) {
            return Some(());
        }
        let body = *probe.children(declaration).last()?;
        if probe.kind_of(body) != Some(syntax::BLOCK) && is_async(probe, declaration) {
            self.async_completion(probe, body)?;
        }
        let mut roots = vec![body];
        for parameter in crate::hir::lower::parameters_of(probe, declaration) {
            roots.push(parameter);
        }
        let mut context = self.region_context(probe);
        self.walk_region(&mut context, roots)
    }

    pub(super) fn visit_generator_entry(
        &mut self,
        probe: &FuncBuilder,
        declaration: NodeId,
    ) -> Option<()> {
        if !self
            .generator_entries
            .insert((declaration, probe.suffix.clone()))
        {
            return Some(());
        }
        let mut context = self.region_context(probe);
        self.walk_region(
            &mut context,
            crate::hir::lower::parameters_of(probe, declaration),
        )
    }

    fn visit_suspending_entry(&mut self, probe: &FuncBuilder, declaration: NodeId) -> Option<()> {
        if is_generator(probe, declaration) {
            self.visit_generator_entry(probe, declaration)
        } else {
            self.visit_authored_region(probe, declaration)
        }
    }

    fn unknown_region(
        &mut self,
        probe: &FuncBuilder,
        at: NodeId,
        reason: impl std::fmt::Display,
    ) -> Option<()> {
        self.unresolved(probe.location(at), reason)
    }

    fn walk_region(&mut self, probe: &mut FuncBuilder, mut pending: Vec<NodeId>) -> Option<()> {
        while let Some(at) = pending.pop() {
            if self.region_node(probe, at, &mut pending).is_none() {
                let kind = probe
                    .kind_of(at)
                    .and_then(syntax::name_of)
                    .unwrap_or("source node");
                return self.unknown_region(probe, at, format_args!("unclassified opaque {kind}"));
            }
        }
        Some(())
    }

    fn async_completion(&mut self, probe: &FuncBuilder, value: NodeId) -> Option<()> {
        if region_primitive(probe, value) {
            Some(())
        } else {
            self.unknown_region(
                probe,
                value,
                "an unresolved thenable adoption at async completion",
            )
        }
    }

    #[expect(
        clippy::too_many_lines,
        reason = "classify the source's explicit and implicit effects together"
    )]
    fn region_node(
        &mut self,
        probe: &mut FuncBuilder,
        at: NodeId,
        pending: &mut Vec<NodeId>,
    ) -> Option<()> {
        let kind = probe.kind_of(at)?;
        if replay_type_only(kind) {
            return Some(());
        }
        match kind {
            syntax::EXPRESSION_WITH_TYPE_ARGUMENTS => {
                pending.push(probe.replay_instantiation_operand(at)?);
            }
            syntax::FUNCTION_DECLARATION
            | syntax::ARROW_FUNCTION
            | syntax::FUNCTION_EXPRESSION
            | syntax::METHOD_DECLARATION
            | syntax::GET_ACCESSOR
            | syntax::SET_ACCESSOR => {
                self.created_callable(probe, at)?;
                // A method's computed key is evaluated while making the
                // object, outside the body that receives the call.
                if let Some(key) = computed_key(probe, at) {
                    if !region_primitive(probe, key) {
                        return self.unknown_region(
                            probe,
                            key,
                            "an unresolved property key conversion",
                        );
                    }
                    pending.push(key);
                }
            }
            syntax::FOR_OF_STATEMENT | syntax::FOR_IN_STATEMENT => {
                let (awaiting, [head, source, body]) =
                    crate::hir::lower::for_each_parts(probe, at)?;
                if awaiting || !ordinary_array(probe, source) {
                    return self.unknown_region(probe, source, "an unresolved iteration protocol");
                }
                if probe.kind_of(head) == Some(syntax::VARIABLE_DECLARATION_LIST) {
                    pending.push(head);
                } else {
                    if assignment_pattern(probe, head) {
                        self.check_iteration_pattern(probe, head, source, pending)?;
                    }
                    self.region_assignment(probe, head, false, WrittenValue::Unknown, pending)?;
                }
                pending.extend([body, source]);
            }
            syntax::CALL_EXPRESSION
            | syntax::NEW_EXPRESSION
            | syntax::TAGGED_TEMPLATE_EXPRESSION => {
                let site = probe.invocation(at)?;
                let arguments = site.arguments(probe);
                self.region_call(probe, site, &arguments, pending)?;
                pending.extend(arguments.into_iter().rev());
            }
            syntax::PROPERTY_ACCESS_EXPRESSION | syntax::ELEMENT_ACCESS_EXPRESSION => {
                self.region_member(probe, at, MemberOperation::Read, pending)?;
            }
            syntax::CONDITIONAL_EXPRESSION => {
                let [condition, yes, no] = conditional_parts(probe, at)?;
                pending.extend([no, yes, condition]);
            }
            syntax::BINARY_EXPRESSION => {
                let [left, operator, right] = probe.children(at)[..] else {
                    return None;
                };
                let token = probe.kind_of(operator)?;
                if let Some(target) = probe.written_target(at) {
                    let logical =
                        crate::hir::lower::assignments::logical_assignment(token).is_some();
                    let read = token != syntax::EQUALS_TOKEN;
                    if read
                        && !logical
                        && !(region_primitive(probe, left) && region_primitive(probe, right))
                    {
                        return self.unknown_region(
                            probe,
                            at,
                            "an unresolved assignment conversion",
                        );
                    }
                    if assignment_pattern(probe, target) {
                        self.check_pattern(probe, target, Some(right), pending)?;
                    }
                    let written = if read && !logical {
                        WrittenValue::Primitive
                    } else {
                        WrittenValue::Source(right)
                    };
                    self.region_assignment(probe, target, read, written, pending)?;
                    pending.push(right);
                } else {
                    if !matches!(
                        token,
                        syntax::COMMA_TOKEN
                            | syntax::EQUALS_EQUALS_EQUALS_TOKEN
                            | syntax::EXCLAMATION_EQUALS_EQUALS_TOKEN
                            | syntax::AMPERSAND_AMPERSAND_TOKEN
                            | syntax::BAR_BAR_TOKEN
                            | syntax::QUESTION_QUESTION_TOKEN
                    ) && (!(region_primitive(probe, left) && region_primitive(probe, right))
                        || matches!(token, syntax::IN_KEYWORD | syntax::INSTANCEOF_KEYWORD))
                    {
                        return self.unknown_region(
                            probe,
                            at,
                            "an unresolved binary operator dispatch",
                        );
                    }
                    pending.extend([right, left]);
                }
            }
            syntax::PREFIX_UNARY_EXPRESSION | syntax::POSTFIX_UNARY_EXPRESSION => {
                let operand = *probe.children(at).first()?;
                if !region_primitive(probe, operand) {
                    let boolean = matches!(probe.node(at).data,
                        nts_semantic_schema::NodeData::Children { small, .. }
                        if small & syntax::prefix_operator::MASK == syntax::prefix_operator::EXCLAMATION);
                    if !boolean {
                        return self.unknown_region(probe, at, "an unresolved unary conversion");
                    }
                }
                if let Some(target) = probe.written_target(at) {
                    self.region_assignment(probe, target, true, WrittenValue::Primitive, pending)?;
                } else {
                    pending.push(operand);
                }
            }
            syntax::VARIABLE_DECLARATION | syntax::PARAMETER => {
                let (name, initializer) = if kind == syntax::PARAMETER {
                    let [_, _, Some(name), _, _, initializer] = probe.child_slots::<6>(at)? else {
                        return None;
                    };
                    (name, initializer)
                } else {
                    let [Some(name), _, _, initializer] = probe.child_slots::<4>(at)? else {
                        return None;
                    };
                    (name, initializer)
                };
                let mut names = Vec::new();
                if assignment_pattern(probe, name) {
                    // A default is only one possible supply for a parameter.
                    self.check_pattern(
                        probe,
                        name,
                        (kind != syntax::PARAMETER).then_some(initializer).flatten(),
                        pending,
                    )?;
                    probe.pattern_names(name, &mut names);
                } else if probe.kind_of(name) == Some(syntax::IDENTIFIER) {
                    names.push(name);
                } else {
                    return self.unknown_region(probe, name, "an unresolved binding pattern");
                }
                for name in names {
                    if let Some(global) = probe.cut_destination(name) {
                        self.write(global, probe.location(name));
                    }
                }
                if let Some(initializer) = initializer {
                    pending.push(initializer);
                }
            }
            syntax::PROPERTY_ASSIGNMENT | syntax::SHORTHAND_PROPERTY_ASSIGNMENT => {
                if let Some(key) = computed_key(probe, at) {
                    if !region_primitive(probe, key) {
                        return self.unknown_region(
                            probe,
                            key,
                            "an unresolved property key conversion",
                        );
                    }
                    pending.push(key);
                }
                if kind == syntax::PROPERTY_ASSIGNMENT {
                    pending.push(*probe.children(at).last()?);
                }
            }
            syntax::VARIABLE_DECLARATION_LIST => {
                if VariableKind::from_flags(probe.node(at).flags).disposes() {
                    return self.unknown_region(probe, at, "unresolved scope-exit disposal");
                }
                pending.extend(probe.children(at).into_iter().rev());
            }
            syntax::RETURN_STATEMENT => {
                if let Some(value) = probe.children(at).first().copied() {
                    if crate::hir::lower::closed_calls::enclosing_function(probe, at)
                        .is_some_and(|owner| is_async(probe, owner))
                    {
                        self.async_completion(probe, value)?;
                    }
                    pending.push(value);
                }
            }
            syntax::BLOCK
            | syntax::EXPRESSION_STATEMENT
            | syntax::IF_STATEMENT
            | syntax::WHILE_STATEMENT
            | syntax::DO_STATEMENT
            | syntax::FOR_STATEMENT
            | syntax::THROW_STATEMENT
            | syntax::TRY_STATEMENT
            | syntax::CATCH_CLAUSE
            | syntax::SWITCH_STATEMENT
            | syntax::CASE_BLOCK
            | syntax::CASE_CLAUSE
            | syntax::DEFAULT_CLAUSE
            | syntax::LABELED_STATEMENT
            | syntax::VARIABLE_STATEMENT
            | syntax::PARENTHESIZED_EXPRESSION
            | syntax::NON_NULL_EXPRESSION
            | syntax::AS_EXPRESSION
            | syntax::TYPE_ASSERTION_EXPRESSION
            | syntax::SATISFIES_EXPRESSION
            | syntax::VOID_EXPRESSION
            | syntax::TYPE_OF_EXPRESSION
            | syntax::ARRAY_LITERAL_EXPRESSION
            | syntax::OBJECT_LITERAL_EXPRESSION => {
                pending.extend(probe.children(at).into_iter().rev());
            }
            syntax::IDENTIFIER
            | syntax::PRIVATE_IDENTIFIER
            | syntax::STRING_LITERAL
            | syntax::NUMERIC_LITERAL
            | syntax::BIGINT_LITERAL
            | syntax::TRUE_KEYWORD
            | syntax::FALSE_KEYWORD
            | syntax::NULL_KEYWORD
            | syntax::THIS_KEYWORD
            | syntax::BREAK_STATEMENT
            | syntax::CONTINUE_STATEMENT
            | syntax::EMPTY_STATEMENT
            | syntax::OMITTED_EXPRESSION
            | syntax::QUESTION_TOKEN
            | syntax::EXCLAMATION_TOKEN
            | syntax::QUESTION_DOT_TOKEN => {}
            _ => return None,
        }
        Some(())
    }

    fn region_assignment(
        &mut self,
        probe: &mut FuncBuilder,
        target: NodeId,
        read: bool,
        written: WrittenValue,
        pending: &mut Vec<NodeId>,
    ) -> Option<()> {
        let mut leaves = Vec::new();
        probe.visit_assignment_targets(target, &mut |leaf| leaves.push(leaf));
        if leaves.is_empty() {
            return None;
        }
        for leaf in leaves {
            if let Some(global) = probe.cut_destination(leaf) {
                self.write(global, probe.location(leaf));
            } else if probe.member_reference(leaf).is_some() {
                if read {
                    self.region_member(probe, leaf, MemberOperation::Read, pending)?;
                }
                let written = if leaf == probe.through_parentheses(target) {
                    written
                } else {
                    WrittenValue::Unknown
                };
                self.region_member(probe, leaf, MemberOperation::Write(written), pending)?;
            } else if probe.assignment_target_binding(leaf).is_none() {
                return self.unknown_region(probe, leaf, "an unresolved assignment destination");
            }
        }
        Some(())
    }

    fn region_member(
        &mut self,
        probe: &mut FuncBuilder,
        site: NodeId,
        operation: MemberOperation,
        pending: &mut Vec<NodeId>,
    ) -> Option<()> {
        let access = probe.member_reference(site)?;
        pending.push(access.receiver);
        if access.indexed {
            pending.push(access.key);
            if numeric_key(probe, access.key) && ordinary_array(probe, access.receiver) {
                return Some(());
            }
            if !literal_index(probe, access.key) {
                return self.unknown_region(probe, access.key, "an unresolved property key");
            }
        }
        let (_, key) = probe.member_access_key(site)?;
        if matches!(key, PropertyKey::Private(_)) {
            let ty = private_brand(probe, site, access.key)?;
            if probe.cut_private_field_type(site, ty).is_some() {
                return Some(());
            }
            return self.region_accessor(probe, site, ty, &key, operation.accessor());
        }
        if key.is_name("length") && ordinary_array(probe, access.receiver) {
            let safe = match operation {
                MemberOperation::Read | MemberOperation::Write(WrittenValue::Primitive) => true,
                MemberOperation::Write(WrittenValue::Source(value)) => {
                    region_primitive(probe, value)
                }
                MemberOperation::Write(WrittenValue::Unknown) => false,
            };
            if safe {
                return Some(());
            }
            return self.unknown_region(probe, site, "an unresolved array length conversion");
        }
        if probe.region_own_data(access.receiver, &key) {
            return Some(());
        }
        let Some(types) = source_receivers(probe, access.receiver) else {
            return self.unknown_region(
                probe,
                site,
                format_args!("an unresolved receiver for property {key}"),
            );
        };
        if key.public_name().is_some_and(|name| {
            probe.added_keys.unknown
                || probe.added_keys.deleted.contains(name)
                || probe.added_keys.assigned.contains("__proto__")
                || probe.added_keys.assigned.contains("prototype")
        }) {
            return self.unknown_region(
                probe,
                site,
                format_args!("unresolved property mutation for {key}"),
            );
        }
        for ty in types {
            self.region_accessor(probe, site, ty, &key, operation.accessor())?;
        }
        Some(())
    }

    fn region_accessor(
        &mut self,
        probe: &mut FuncBuilder,
        site: NodeId,
        ty: TypeId,
        key: &PropertyKey,
        accessor: MethodAccessor,
    ) -> Option<()> {
        if let Some(family) = probe.hierarchy.access_families.get(ty, key) {
            let writes = accessor == MethodAccessor::Set;
            if writes && family.writes.is_none() {
                return self.unknown_region(
                    probe,
                    site,
                    format_args!("unresolved write through {key}"),
                );
            }
            // The same family supplies the placed getter/setter slot. Its
            // stored arms have no authored calls, and its accessor arms are
            // already selected by declaration before building that slot.
            for declaration in family.accessors_for(writes) {
                self.visit_authored_region(probe, declaration)?;
            }
            return Some(());
        }
        if let Ok(Some(callee)) = probe.accessor_callee(site, ty, key, accessor) {
            let callee = match callee {
                Callee::Virtual { declared, .. } => Callee::Direct(declared),
                callee => callee,
            };
            return self.call_from_region(probe, site, &callee);
        }
        self.unknown_region(
            probe,
            site,
            format_args!("unresolved property access {key}"),
        )
    }

    fn created_callable(&mut self, probe: &FuncBuilder, declaration: NodeId) -> Option<()> {
        self.visit_authored_region(probe, declaration)
    }

    fn region_closure(&mut self, probe: &FuncBuilder, index: usize) -> Option<()> {
        let declaration = self.shared.closures.get(index)?.node;
        if is_generator(probe, declaration) || is_async(probe, declaration) {
            return self.visit_suspending_entry(probe, declaration);
        }
        self.closure(
            probe,
            RegisteredCallback {
                index,
                registry: None,
            },
            false,
            None,
        )
    }

    fn region_construct(
        &mut self,
        probe: &FuncBuilder,
        at: NodeId,
        pending: &mut Vec<NodeId>,
    ) -> Option<()> {
        if probe.cut_weak_ref_allocation(at) {
            return Some(());
        }
        let Some(construction) = actual_construction(probe, at) else {
            return self.unknown_region(probe, at, "an unresolved constructor");
        };
        for owner in construction.chain {
            pending.extend(
                probe
                    .children(owner)
                    .into_iter()
                    .filter_map(|field| crate::hir::lower::instance_initializer(probe, field)),
            );
        }
        Some(())
    }

    fn region_call(
        &mut self,
        probe: &mut FuncBuilder,
        site: crate::hir::lower::CallSite,
        arguments: &[NodeId],
        pending: &mut Vec<NodeId>,
    ) -> Option<()> {
        let at = site.id;
        if site.construct {
            return self.region_construct(probe, at, pending);
        }
        let expression = probe.through_assertions(site.callee);
        if let Some(index) = probe.capture_index(expression, ClosureSource::has_authored_captures) {
            return self.region_closure(probe, index);
        }
        if let Some(member) = site.member(probe)
            && !probe.denotes_a_module(member.receiver)
            && probe.static_class_reference(member.receiver).is_none()
        {
            pending.push(member.receiver);
            if member.indexed {
                if !literal_index(probe, member.key) {
                    return self.unknown_region(probe, member.key, "an unresolved method key");
                }
                pending.push(member.key);
            }
            let name = probe.called_member_name(member.key)?;
            if arguments.is_empty()
                && name == "deref"
                && !probe.added_keys.assigned.contains("deref")
                && !probe.added_keys.deleted.contains("deref")
                && weak_ref_value(probe, member.receiver, &mut FxHashSet::default())
            {
                return Some(());
            }
            if matches!(name.as_str(), "push" | "pop" | "includes" | "indexOf")
                && ordinary_array(probe, member.receiver)
            {
                if matches!(name.as_str(), "includes" | "indexOf")
                    && let Some(&offset) = arguments.get(1)
                    && !region_primitive(probe, offset)
                {
                    return self.unknown_region(
                        probe,
                        offset,
                        format_args!("an unresolved array {name} fromIndex conversion"),
                    );
                }
                return Some(());
            }
            return self.region_method_call(
                probe,
                at,
                member.access,
                member.receiver,
                member.key,
                &name,
            );
        }
        if let Some(callables) = lexical_callables(probe, expression, site.optional) {
            for index in callables {
                self.region_closure(probe, index)?;
            }
            return Some(());
        }
        let target = probe.snapshot.call_targets.get(&at)?.callee?;
        let target = probe.implementation_of(target);
        if probe.kind_of(target) == Some(syntax::FUNCTION_DECLARATION)
            && let Some(reference) = probe.referenced_value(expression)
            && probe.referenced_declaration(reference.symbol) == Some(target)
            && let Some(name) = probe.name_node(target)
            && !reassigned_anywhere(probe, name)
        {
            if is_generator(probe, target) || is_async(probe, target) {
                return self.visit_suspending_entry(probe, target);
            }
            let emitted = probe.emitted_callee_name(Some(target), expression).ok()?;
            let callee = Callee::Direct(emitted);
            return self.call_from_region(probe, at, &callee);
        }
        if probe.kind_of(target) == Some(syntax::METHOD_DECLARATION)
            && is_static_member(probe.snapshot, target)
            && let Some(owner) = probe.enclosing_class(target)
            && let Some(member) = site.member(probe)
            && let Some(symbol) = probe
                .name_node(target)
                .and_then(|name| probe.node(name).symbol)
            && probe
                .ambient_static_reference(member.access, symbol)
                .is_some()
            && let Some(name) = probe.called_member_name(member.key)
            && !probe.added_keys.assigned.contains(&name)
            && !probe.added_keys.deleted.contains(&name)
        {
            if is_generator(probe, target) || is_async(probe, target) {
                return self.visit_suspending_entry(probe, target);
            }
            let (_, emitted) = probe.emitted_member_name(owner, target, None).ok()?;
            return self.call_from_region(probe, at, &Callee::Direct(emitted));
        }
        self.unknown_region(
            probe,
            at,
            "an unresolved callable supplier in an opaque region",
        )
    }

    fn region_method_call(
        &mut self,
        probe: &mut FuncBuilder,
        site: NodeId,
        access: NodeId,
        receiver: NodeId,
        member: NodeId,
        name: &str,
    ) -> Option<()> {
        let types = if probe.kind_of(member) == Some(syntax::PRIVATE_IDENTIFIER) {
            // A private invocation can only call its lexical method. Another
            // receiver throws at the brand check before it can dispatch.
            private_brand(probe, access, member).map(|owner| vec![owner])
        } else if probe.added_keys.assigned.contains(name)
            || probe.added_keys.deleted.contains(name)
        {
            None
        } else {
            source_receivers(probe, receiver)
        };
        let Some(types) = types else {
            return self.unknown_region(
                probe,
                site,
                format_args!("an unresolved receiver for method `{name}`"),
            );
        };
        for ty in types {
            if let Some((_, key)) = probe.member_access_key(access)
                && let Some(declaration) = probe.member_declaration(ty, &key)
                && (is_generator(probe, declaration) || is_async(probe, declaration))
            {
                self.visit_suspending_entry(probe, declaration)?;
                continue;
            }
            let callee = match probe.callee_for(site, ty, name) {
                Ok(Callee::Virtual { declared, .. }) => Callee::Direct(declared),
                Ok(callee) => callee,
                Err(error) => return self.unknown_region(probe, site, error.message),
            };
            self.call_from_region(probe, site, &callee)?;
        }
        Some(())
    }
}

fn assignment_pattern(probe: &FuncBuilder, at: NodeId) -> bool {
    matches!(
        probe.kind_of(probe.through_parentheses(at)),
        Some(
            syntax::ARRAY_LITERAL_EXPRESSION
                | syntax::OBJECT_LITERAL_EXPRESSION
                | syntax::ARRAY_BINDING_PATTERN
                | syntax::OBJECT_BINDING_PATTERN
        )
    )
}

fn computed_key(probe: &FuncBuilder, member: NodeId) -> Option<NodeId> {
    let name = probe.name_node(member)?;
    (probe.kind_of(name) == Some(syntax::COMPUTED_PROPERTY_NAME))
        .then(|| probe.children(name).first().copied())
        .flatten()
}

impl Effects<'_> {
    /// A literal supplier has no callable iteration or property access to
    /// account for. Require that proof at each nested pattern and still visit
    /// every default, including defaults a literal would never take.
    fn check_pattern(
        &mut self,
        probe: &FuncBuilder,
        pattern: NodeId,
        source: Option<NodeId>,
        pending: &mut Vec<NodeId>,
    ) -> Option<()> {
        let pattern = probe.through_parentheses(pattern);
        let source = source.and_then(|source| literal_supplier(probe, source));
        match probe.kind_of(pattern)? {
            syntax::ARRAY_LITERAL_EXPRESSION | syntax::ARRAY_BINDING_PATTERN => {
                let source = source?;
                if probe.kind_of(source) != Some(syntax::ARRAY_LITERAL_EXPRESSION) {
                    return None;
                }
                let values = array_items(probe, source)?;
                for (index, item) in probe.children(pattern).into_iter().enumerate() {
                    self.check_pattern(probe, item, values.get(index).copied(), pending)?;
                }
            }
            syntax::OBJECT_LITERAL_EXPRESSION | syntax::OBJECT_BINDING_PATTERN => {
                self.check_object_pattern(probe, pattern, source?, pending)?;
            }
            syntax::BINDING_ELEMENT => {
                let [rest, _, Some(name), default] = probe.child_slots::<4>(pattern)? else {
                    return None;
                };
                if rest.is_some() && assignment_pattern(probe, name) {
                    return None;
                }
                if let Some(default) = default {
                    pending.push(default);
                    self.check_pattern(probe, name, Some(default), pending)?;
                }
                self.check_pattern(probe, name, source, pending)?;
            }
            syntax::PROPERTY_ASSIGNMENT => {
                let children = probe.children(pattern);
                self.check_pattern(probe, *children.last()?, source, pending)?;
            }
            syntax::BINARY_EXPRESSION => {
                let [target, op, default] = probe.children(pattern)[..] else {
                    return None;
                };
                if probe.kind_of(op) != Some(syntax::EQUALS_TOKEN) {
                    return None;
                }
                pending.push(default);
                self.check_pattern(probe, target, Some(default), pending)?;
                self.check_pattern(probe, target, source, pending)?;
            }
            syntax::SHORTHAND_PROPERTY_ASSIGNMENT => {
                pending.extend(probe.children(pattern).into_iter().skip(1));
            }
            syntax::SPREAD_ELEMENT => {
                let target = *probe.children(pattern).first()?;
                if assignment_pattern(probe, target) {
                    return None;
                }
            }
            syntax::IDENTIFIER
            | syntax::OMITTED_EXPRESSION
            | syntax::PROPERTY_ACCESS_EXPRESSION
            | syntax::ELEMENT_ACCESS_EXPRESSION => {}
            _ => return None,
        }
        Some(())
    }

    fn check_iteration_pattern(
        &mut self,
        probe: &FuncBuilder,
        head: NodeId,
        source: NodeId,
        pending: &mut Vec<NodeId>,
    ) -> Option<()> {
        // A stored array can supply iteration values, but references to
        // those values can have changed their properties since construction.
        let Some(literal) = literal_supplier(probe, source)
            .filter(|&literal| probe.kind_of(literal) == Some(syntax::ARRAY_LITERAL_EXPRESSION))
        else {
            return self.unknown_region(probe, source, "an unresolved iteration pattern supplier");
        };
        for item in array_items(probe, literal)? {
            self.check_pattern(probe, head, Some(item), pending)?;
        }
        Some(())
    }

    fn check_object_pattern(
        &mut self,
        probe: &FuncBuilder,
        pattern: NodeId,
        source: NodeId,
        pending: &mut Vec<NodeId>,
    ) -> Option<()> {
        if probe.kind_of(source) != Some(syntax::OBJECT_LITERAL_EXPRESSION) {
            return None;
        }
        let mut fields = FxHashMap::default();
        for field in probe.children(source) {
            // The initializer expression is visited separately by the region.
            let (key, _) = self.pattern_property_key(probe, probe.name_node(field)?)?;
            if key.is_name("__proto__") {
                return None;
            }
            let initializer = match probe.kind_of(field)? {
                syntax::PROPERTY_ASSIGNMENT => *probe.children(field).last()?,
                syntax::SHORTHAND_PROPERTY_ASSIGNMENT => probe.name_node(field)?,
                _ => return None,
            };
            fields.insert(key, initializer);
        }
        for item in probe.children(pattern) {
            if probe.kind_of(item) == Some(syntax::SPREAD_ASSIGNMENT) {
                let target = *probe.children(item).first()?;
                if assignment_pattern(probe, target) {
                    return None;
                }
                continue;
            }
            let name = match probe.kind_of(item)? {
                syntax::BINDING_ELEMENT => {
                    let [None, property, Some(name), _] = probe.child_slots::<4>(item)? else {
                        return None;
                    };
                    property.unwrap_or(name)
                }
                _ => probe.name_node(item)?,
            };
            let (key, computed) = self.pattern_property_key(probe, name)?;
            pending.extend(computed);
            self.check_pattern(probe, item, Some(*fields.get(&key)?), pending)?;
        }
        Some(())
    }

    fn pattern_property_key(
        &mut self,
        probe: &FuncBuilder,
        name: NodeId,
    ) -> Option<(PropertyKey, Option<NodeId>)> {
        if probe.kind_of(name) != Some(syntax::COMPUTED_PROPERTY_NAME) {
            return Some((probe.property_key(name)?, None));
        }
        let expression = *probe.children(name).first()?;
        let Some(key) = pattern_key(probe, expression) else {
            let _ = self.unknown_region(probe, expression, "an unresolved property key conversion");
            return None;
        };
        Some((key, Some(expression)))
    }
}

/// An opaque statement may have written a local used by a later call. A
/// finite set of literal suppliers remains exact without choosing one of them
/// by control flow. Every write must supply a callable or an absent arm.
fn lexical_callables(probe: &FuncBuilder, at: NodeId, optional: bool) -> Option<FxHashSet<usize>> {
    if probe.kind_of(at) != Some(syntax::IDENTIFIER) {
        return None;
    }
    let symbol = probe.denoted_symbol(probe.node(at).symbol?);
    let [declaration] = probe.snapshot.symbols[symbol.0 as usize].declarations[..] else {
        return None;
    };
    if probe.kind_of(declaration) != Some(syntax::VARIABLE_DECLARATION) {
        return None;
    }
    let name = probe.name_node(declaration)?;
    let mut suppliers = match lexical_supplier(probe, declaration) {
        Some((_, Some(initializer))) => vec![initializer],
        Some((_, None)) if optional => Vec::new(),
        Some((_, None)) => return None,
        None => iteration_suppliers(probe, declaration)?,
    };
    for &usage in probe.snapshot.mentions_of(symbol) {
        if usage == name {
            continue;
        }
        match probe.replay_reference_use(usage) {
            ReferenceUse::Read => {}
            ReferenceUse::Store(value) => suppliers.push(value),
            ReferenceUse::OtherWrite | ReferenceUse::Escape => return None,
        }
    }
    let mut callables = FxHashSet::default();
    for supplier in suppliers {
        if optional && nullish(probe, supplier) {
            continue;
        }
        let supplier = probe.region_value_source(supplier)?;
        callables.insert(probe.capture_index(supplier, ClosureSource::has_authored_captures)?);
    }
    Some(callables)
}
