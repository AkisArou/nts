//! Value origins for effects that depend on the source's runtime value.

mod placed;
pub(super) use placed::{PlacedBody, PlacedSources};

use nts_semantic_schema::{DeclarationModifiers, Library, SymbolId, VariableKind, walk};
use rustc_hash::{FxHashMap, FxHashSet};

use crate::hir::{HirType, ManagedType, Op, OpKind, tags};

use super::super::{
    FuncBuilder, MemberKey, NodeId, PropertyKey, TypeId, class_members::InlinedConstruction,
    is_static_member, reassigned_anywhere, syntax, the_inlined_chain,
};

#[derive(Clone, Copy)]
pub(in crate::hir::lower) enum ReferenceUse {
    Read,
    Store(NodeId),
    OtherWrite,
    Escape,
}

/// A value instantiation erases its type arguments, but evaluates its operand.
pub(in crate::hir::lower) fn replay_type_only(kind: u16) -> bool {
    kind != syntax::EXPRESSION_WITH_TYPE_ARGUMENTS && syntax::is_type_node(kind)
}

impl FuncBuilder<'_> {
    pub(in crate::hir::lower) fn replay_instantiation_operand(&self, at: NodeId) -> Option<NodeId> {
        walk::child(self.snapshot, at, "expression")
    }

    /// Find what uses the value after all transparent wrappers.
    pub(in crate::hir::lower) fn replay_outer_value(&self, mut at: NodeId) -> NodeId {
        while let Some(parent) = self.syntactic_parent(at) {
            let operand = match self.kind_of(parent) {
                Some(syntax::EXPRESSION_WITH_TYPE_ARGUMENTS) => {
                    self.replay_instantiation_operand(parent)
                }
                Some(
                    syntax::PARENTHESIZED_EXPRESSION
                    | syntax::AS_EXPRESSION
                    | syntax::TYPE_ASSERTION_EXPRESSION
                    | syntax::NON_NULL_EXPRESSION
                    | syntax::SATISFIES_EXPRESSION,
                ) => walk::child(self.snapshot, parent, "expression"),
                _ => None,
            };
            if operand != Some(at) {
                break;
            }
            at = parent;
        }
        at
    }

    /// Classify storage uses before a supplier proof interprets their values.
    /// An owner can prove a specific transfer closed. An unlisted parent has
    /// no such proof, even when the assignment census finds no write there.
    pub(in crate::hir::lower) fn replay_reference_use(&self, at: NodeId) -> ReferenceUse {
        use ReferenceUse::{Escape, OtherWrite, Read, Store};
        let at = self.replay_outer_value(at);
        let Some(parent) = self.syntactic_parent(at) else {
            return Escape;
        };
        if let Some(value) = self.assigned_value(at) {
            return Store(value);
        }
        if self.writes_value_at(at) || self.kind_of(parent) == Some(syntax::DELETE_EXPRESSION) {
            return OtherWrite;
        }
        match self.kind_of(parent) {
            Some(
                syntax::VARIABLE_DECLARATION | syntax::PARAMETER | syntax::PROPERTY_ASSIGNMENT,
            ) if walk::child(self.snapshot, parent, "initializer") == Some(at) => Read,
            Some(
                syntax::BINARY_EXPRESSION
                | syntax::PREFIX_UNARY_EXPRESSION
                | syntax::POSTFIX_UNARY_EXPRESSION
                | syntax::PROPERTY_ACCESS_EXPRESSION
                | syntax::ELEMENT_ACCESS_EXPRESSION
                | syntax::EXPRESSION_STATEMENT
                | syntax::VOID_EXPRESSION
                | syntax::TYPE_OF_EXPRESSION
                | syntax::COMPUTED_PROPERTY_NAME
                | syntax::SWITCH_STATEMENT
                | syntax::CASE_CLAUSE
                | syntax::RETURN_STATEMENT
                | syntax::IF_STATEMENT
                | syntax::WHILE_STATEMENT
                | syntax::DO_STATEMENT
                | syntax::FOR_STATEMENT
                | syntax::CONDITIONAL_EXPRESSION,
            ) => Read,
            Some(syntax::FOR_IN_STATEMENT | syntax::FOR_OF_STATEMENT)
                if crate::hir::lower::for_each_parts(self, parent)
                    .is_some_and(|(_, [_, source, _])| source == at) =>
            {
                Read
            }
            Some(
                syntax::CALL_EXPRESSION
                | syntax::NEW_EXPRESSION
                | syntax::TAGGED_TEMPLATE_EXPRESSION,
            ) if self
                .invocation(parent)
                .is_some_and(|site| site.callee == at) =>
            {
                Read
            }
            // A private call can transfer a value within the authored class.
            // A lifetime proof still has to follow that argument's consumers.
            Some(syntax::CALL_EXPRESSION)
                if self
                    .invocation(parent)
                    .and_then(|site| site.member(self))
                    .is_some_and(|member| {
                        self.kind_of(member.key) == Some(syntax::PRIVATE_IDENTIFIER)
                    }) =>
            {
                Read
            }
            _ => Escape,
        }
    }

    /// Follow erased assertions and stable bindings. A parameter or a mutable
    /// binding is still a reference when its value has no single source.
    pub(in crate::hir::lower) fn region_value_source(&self, mut at: NodeId) -> Option<NodeId> {
        let mut aliases = FxHashSet::default();
        loop {
            at = self.through_assertions(at);
            if self.kind_of(at) == Some(syntax::EXPRESSION_WITH_TYPE_ARGUMENTS) {
                at = self.replay_instantiation_operand(at)?;
                continue;
            }
            let Some(initializer) = self.cut_const_initializer(at) else {
                return Some(at);
            };
            if !aliases.insert(at) {
                return None;
            }
            at = initializer;
        }
    }
}

pub(super) fn conditional_parts(probe: &FuncBuilder, at: NodeId) -> Option<[NodeId; 3]> {
    let [Some(condition), _, Some(yes), _, Some(no)] = probe.child_slots::<5>(at)? else {
        return None;
    };
    Some([condition, yes, no])
}

pub(super) fn is_async(probe: &FuncBuilder, declaration: NodeId) -> bool {
    probe
        .node(declaration)
        .modifiers
        .contains(DeclarationModifiers::ASYNC)
}

pub(super) fn is_generator(probe: &FuncBuilder, declaration: NodeId) -> bool {
    probe
        .node(declaration)
        .modifiers
        .contains(DeclarationModifiers::GENERATOR)
}

/// A module executes distinct statements in a shared statement list in order.
/// A later statement in a loop can precede an earlier one on its next
/// iteration. A callable body or instance initializer has its own timing.
pub(super) fn module_evaluates_before(probe: &FuncBuilder, first: NodeId, second: NodeId) -> bool {
    use super::super::initialization::execution_owner;

    if execution_owner(probe, first).is_some() || execution_owner(probe, second).is_some() {
        return false;
    }

    let enclosing = |at| {
        std::iter::successors(Some(at), |&at| probe.syntactic_parent(at))
            .filter_map(|child| probe.syntactic_parent(child).map(|parent| (parent, child)))
    };
    let mut statements = FxHashMap::default();
    for (parent, child) in enclosing(first) {
        match probe.kind_of(parent) {
            Some(syntax::SOURCE_FILE | syntax::BLOCK) => {
                statements.insert(parent, child);
            }
            Some(
                syntax::FOR_STATEMENT
                | syntax::FOR_IN_STATEMENT
                | syntax::FOR_OF_STATEMENT
                | syntax::WHILE_STATEMENT
                | syntax::DO_STATEMENT,
            ) => statements.clear(),
            _ => {}
        }
    }
    enclosing(second).any(|(parent, second)| {
        statements.get(&parent).is_some_and(|&first| {
            first != second && probe.location(first).span.end <= probe.location(second).span.start
        })
    })
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Literal {
    Null,
    Undefined,
    Boolean(bool),
    TypeofName(tags::TagTest),
    Truthiness(bool),
}

impl Literal {
    pub(super) fn of(op: &Op) -> Option<Self> {
        Some(match &op.kind {
            OpKind::ConstNull => Self::Null,
            OpKind::ConstUndefined => Self::Undefined,
            OpKind::ConstBool(value) => Self::Boolean(*value),
            OpKind::ConstInt(value) => match op.ty {
                HirType::Int { bits, .. } => {
                    Self::Truthiness(value.trailing_zeros() < u32::from(bits))
                }
                HirType::BigInt => Self::Truthiness(*value != 0),
                _ => return None,
            },
            OpKind::ConstFloat(value) => match op.ty {
                HirType::Float { bits: 64 } => Self::Truthiness(*value != 0.0 && !value.is_nan()),
                _ => return None,
            },
            OpKind::ConstString(value) => value
                .as_utf8()
                .and_then(tags::of_spelling)
                .map_or_else(|| Self::Truthiness(!value.is_empty()), Self::TypeofName),
            _ => return None,
        })
    }

    pub(super) fn truthy(self) -> bool {
        match self {
            Self::Null | Self::Undefined => false,
            Self::Boolean(value) | Self::Truthiness(value) => value,
            Self::TypeofName(_) => true,
        }
    }

    pub(super) fn equal(self, other: Self, ty: &HirType) -> Option<bool> {
        if matches!(self, Self::Truthiness(_)) || matches!(other, Self::Truthiness(_)) {
            return None;
        }
        Some(
            self == other
                || matches!(ty, HirType::Managed(_))
                    && matches!(self, Self::Null | Self::Undefined)
                    && matches!(other, Self::Null | Self::Undefined),
        )
    }
}

/// These representations cannot carry a thenable, even through a nullable
/// reference. An erased value needs a proof from its producer.
pub(super) fn primitive_representation(ty: &HirType) -> bool {
    matches!(
        ty,
        HirType::Bool
            | HirType::Int { .. }
            | HirType::Float { .. }
            | HirType::BigInt
            | HirType::Void
            | HirType::Managed(ManagedType::String)
    )
}

pub(super) fn literal_supplier(probe: &FuncBuilder, at: NodeId) -> Option<NodeId> {
    // At a fresh literal the observed fields or elements are the ones just
    // evaluated. Following a binding would need a separate mutation proof.
    let source = probe.through_assertions(at);
    matches!(
        probe.kind_of(source),
        Some(syntax::ARRAY_LITERAL_EXPRESSION | syntax::OBJECT_LITERAL_EXPRESSION)
    )
    .then_some(source)
}

pub(super) fn nullish(probe: &FuncBuilder, at: NodeId) -> bool {
    probe.region_value_source(at).is_some_and(|source| {
        matches!(
            probe.kind_of(source),
            Some(syntax::NULL_KEYWORD | syntax::VOID_EXPRESSION)
        ) || probe.is_the_undefined_literal(source)
    })
}

/// A declaration with no written initializer has an absence supply only if
/// its declaration statement creates the binding that way. Iteration and
/// catch initialize their bindings from the protocol or from the throw.
pub(super) fn lexical_supplier(
    probe: &FuncBuilder,
    declaration: NodeId,
) -> Option<(NodeId, Option<NodeId>)> {
    if probe.kind_of(declaration) != Some(syntax::VARIABLE_DECLARATION) {
        return None;
    }
    let [Some(name), _, _, initializer] = probe.child_slots::<4>(declaration)? else {
        return None;
    };
    if probe.kind_of(name) != Some(syntax::IDENTIFIER) {
        return None;
    }
    let list = probe.syntactic_parent(declaration)?;
    (probe.kind_of(list) == Some(syntax::VARIABLE_DECLARATION_LIST)
        && (initializer.is_some()
            || (matches!(
                probe.variable_kind(declaration),
                Some(VariableKind::Let | VariableKind::Var)
            ) && probe.kind_of(probe.syntactic_parent(list)?)
                == Some(syntax::VARIABLE_STATEMENT))))
    .then_some((name, initializer))
}

pub(super) fn iteration_suppliers(probe: &FuncBuilder, declaration: NodeId) -> Option<Vec<NodeId>> {
    let list = probe.syntactic_parent(declaration)?;
    let loop_node = probe.syntactic_parent(list)?;
    let (awaiting, [head, source, _]) = crate::hir::lower::for_each_parts(probe, loop_node)?;
    if awaiting || head != list || probe.kind_of(loop_node) != Some(syntax::FOR_OF_STATEMENT) {
        return None;
    }
    array_items(probe, source)
}

/// An implicit constructor whose source class cannot have been rebound and
/// whose constructor chain cannot substitute another object.
pub(super) fn actual_construction(probe: &FuncBuilder, at: NodeId) -> Option<InlinedConstruction> {
    let site = probe.invocation(at).filter(|site| site.construct)?;
    let constructor = probe.region_value_source(site.callee)?;
    let declaration = probe.referenced_declaration(probe.referenced_value(constructor)?.symbol)?;
    if probe
        .name_node(declaration)
        .is_some_and(|name| reassigned_anywhere(probe, name))
    {
        return None;
    }
    let construction = the_inlined_chain(probe, declaration)?;
    construction.constructor.is_none().then_some(construction)
}

/// All producers of a mutable lexical value must preserve its primitive
/// representation. An update always writes a numeric value if it returns.
fn lexical_values(
    probe: &FuncBuilder,
    at: NodeId,
    expected: ResultKind,
    pending: &mut Vec<NodeId>,
) -> Option<()> {
    let symbol = probe.referenced_value(at)?.symbol;
    let [declaration] = probe.snapshot.symbols[symbol.0 as usize].declarations[..] else {
        return None;
    };
    let (name, initializer) = lexical_supplier(probe, declaration)?;
    pending.push(initializer?);
    let enclosing = super::super::closed_calls::enclosing_function(probe, declaration);
    let mut passed_by_value = false;
    let mut written_by_capture = false;
    for &mention in probe.snapshot.mentions_of(symbol) {
        if mention == name {
            continue;
        }
        match probe.replay_reference_use(mention) {
            ReferenceUse::Escape
                if expected != ResultKind::Array && primitive_argument_read(probe, mention) =>
            {
                passed_by_value = true;
            }
            usage => {
                written_by_capture |= captured_write(probe, enclosing, mention, usage);
                note_stored_value(probe, mention, usage, expected, pending)?;
            }
        }
    }
    (!passed_by_value || !written_by_capture).then_some(())
}

/// A call argument reads a lexical value. Its suppliers still have to prove
/// the primitive representation, and a closure must not write the binding.
fn primitive_argument_read(probe: &FuncBuilder, at: NodeId) -> bool {
    let argument = probe.replay_outer_value(at);
    probe
        .syntactic_parent(argument)
        .and_then(|call| probe.invocation(call))
        .is_some_and(|call| call.arguments(probe).contains(&argument))
        && probe
            .type_of(at)
            .as_ref()
            .is_some_and(primitive_representation)
}

fn captured_write(
    probe: &FuncBuilder,
    enclosing: Option<NodeId>,
    at: NodeId,
    usage: ReferenceUse,
) -> bool {
    matches!(usage, ReferenceUse::Store(_) | ReferenceUse::OtherWrite)
        && super::super::closed_calls::enclosing_function(probe, at) != enclosing
}

/// Re-entry can replace a captured argument between its ordinary placed
/// definitions and this conversion. The placed graph does not model writes
/// through a captured binding as SSA inputs.
pub(super) fn written_capture_argument(probe: &FuncBuilder, at: NodeId) -> bool {
    if !primitive_argument_read(probe, at) {
        return false;
    }
    let Some(symbol) = probe.referenced_value(at).map(|reference| reference.symbol) else {
        return false;
    };
    let [declaration] = probe.snapshot.symbols[symbol.0 as usize].declarations[..] else {
        return false;
    };
    if lexical_supplier(probe, declaration).is_none() {
        return false;
    }
    let enclosing = super::super::closed_calls::enclosing_function(probe, declaration);
    probe
        .snapshot
        .mentions_of(symbol)
        .iter()
        .copied()
        .any(|at| captured_write(probe, enclosing, at, probe.replay_reference_use(at)))
}

pub(super) fn primitive_native_result(target: &crate::hir::native::Function, ty: &HirType) -> bool {
    *ty != HirType::Void && primitive_representation(ty) && target.result.representation() == *ty
}

/// An arithmetic update supplies a primitive after converting both operands.
/// For a number proof the other suppliers establish the old value and the
/// right operand must also be a number.
fn note_stored_value(
    probe: &FuncBuilder,
    at: NodeId,
    usage: ReferenceUse,
    expected: ResultKind,
    pending: &mut Vec<NodeId>,
) -> Option<()> {
    match usage {
        ReferenceUse::Read => Some(()),
        ReferenceUse::Store(value) => {
            pending.push(value);
            Some(())
        }
        ReferenceUse::OtherWrite => {
            let at = probe.replay_outer_value(at);
            let update = probe.syntactic_parent(at)?;
            if probe.written_target(update) != Some(at) {
                return None;
            }
            match probe.kind_of(update)? {
                syntax::PREFIX_UNARY_EXPRESSION | syntax::POSTFIX_UNARY_EXPRESSION
                    if matches!(expected, ResultKind::Primitive | ResultKind::Number) =>
                {
                    Some(())
                }
                syntax::BINARY_EXPRESSION => {
                    let [_, token, right] = probe.children(update)[..] else {
                        return None;
                    };
                    let token = probe.kind_of(token)?;
                    super::super::assignments::compound_operator(token)?;
                    match expected {
                        ResultKind::Number => pending.push(right),
                        ResultKind::Primitive => {}
                        ResultKind::String if token == syntax::PLUS_EQUALS_TOKEN => {}
                        ResultKind::String | ResultKind::Array => return None,
                    }
                    Some(())
                }
                _ => None,
            }
        }
        ReferenceUse::Escape => None,
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ResultKind {
    Primitive,
    Number,
    String,
    Array,
}

/// Prove the result's representation independently of the effects of producing
/// it. The walk at the operation still has to account for those effects.
fn result_kind(
    probe: &FuncBuilder,
    at: NodeId,
    expected: ResultKind,
    inspecting_array: Option<SymbolId>,
) -> bool {
    let mut pending = vec![at];
    let mut seen = FxHashSet::default();
    while let Some(at) = pending.pop() {
        let Some(at) = probe.region_value_source(at) else {
            return false;
        };
        if seen.insert(at)
            && result_source(probe, at, expected, inspecting_array, &mut pending).is_none()
        {
            return false;
        }
    }
    true
}

fn result_source(
    probe: &FuncBuilder,
    at: NodeId,
    expected: ResultKind,
    inspecting_array: Option<SymbolId>,
    pending: &mut Vec<NodeId>,
) -> Option<()> {
    match probe.kind_of(at)? {
        syntax::NUMERIC_LITERAL
            if matches!(expected, ResultKind::Primitive | ResultKind::Number) =>
        {
            Some(())
        }
        kind if matches!(expected, ResultKind::Primitive | ResultKind::String)
            && string_producer(kind) =>
        {
            Some(())
        }
        syntax::ARRAY_LITERAL_EXPRESSION if expected == ResultKind::Array => Some(()),
        syntax::CALL_EXPRESSION | syntax::NEW_EXPRESSION if expected == ResultKind::Array => {
            array_identity_call(probe, at, pending)
        }
        syntax::BIGINT_LITERAL
        | syntax::TRUE_KEYWORD
        | syntax::FALSE_KEYWORD
        | syntax::NULL_KEYWORD
        | syntax::VOID_EXPRESSION
            if expected == ResultKind::Primitive =>
        {
            Some(())
        }
        syntax::PREFIX_UNARY_EXPRESSION | syntax::POSTFIX_UNARY_EXPRESSION
            if matches!(expected, ResultKind::Primitive | ResultKind::Number) =>
        {
            if expected == ResultKind::Number {
                if matches!(probe.node(at).data,
                    nts_semantic_schema::NodeData::Children { small, .. }
                    if small & syntax::prefix_operator::MASK == syntax::prefix_operator::EXCLAMATION)
                {
                    return None;
                }
                pending.push(*probe.children(at).first()?);
            }
            Some(())
        }
        syntax::IDENTIFIER
            if expected == ResultKind::Primitive && probe.is_the_undefined_literal(at) =>
        {
            Some(())
        }
        syntax::IDENTIFIER => lexical_values(probe, at, expected, pending),
        syntax::CONDITIONAL_EXPRESSION => {
            let [_, yes, no] = conditional_parts(probe, at)?;
            pending.extend([yes, no]);
            Some(())
        }
        syntax::BINARY_EXPRESSION => {
            let [left, token, right] = probe.children(at)[..] else {
                return None;
            };
            match probe.kind_of(token)? {
                syntax::COMMA_TOKEN | syntax::EQUALS_TOKEN => pending.push(right),
                syntax::AMPERSAND_AMPERSAND_TOKEN
                | syntax::BAR_BAR_TOKEN
                | syntax::QUESTION_QUESTION_TOKEN => pending.extend([left, right]),
                kind if crate::hir::lower::assignments::logical_assignment(kind).is_some() => {
                    pending.extend([left, right]);
                }
                kind if expected == ResultKind::Number => {
                    if !matches!(
                        kind,
                        syntax::PLUS_TOKEN
                            | syntax::MINUS_TOKEN
                            | syntax::ASTERISK_TOKEN
                            | syntax::SLASH_TOKEN
                            | syntax::PERCENT_TOKEN
                            | syntax::ASTERISK_ASTERISK_TOKEN
                            | syntax::LESS_THAN_LESS_THAN_TOKEN
                            | syntax::GREATER_THAN_GREATER_THAN_TOKEN
                            | syntax::GREATER_THAN_GREATER_THAN_GREATER_THAN_TOKEN
                            | syntax::AMPERSAND_TOKEN
                            | syntax::BAR_TOKEN
                            | syntax::CARET_TOKEN
                    ) {
                        return None;
                    }
                    pending.extend([left, right]);
                }
                syntax::PLUS_TOKEN if expected == ResultKind::String => {
                    if ![left, right].into_iter().any(|operand| {
                        probe
                            .region_value_source(operand)
                            .and_then(|source| probe.kind_of(source))
                            .is_some_and(string_producer)
                    }) {
                        pending.extend([left, right]);
                    }
                }
                _ if expected == ResultKind::Primitive => {}
                _ => return None,
            }
            Some(())
        }
        _ => member_result(probe, at, expected, inspecting_array, pending),
    }
}

fn string_producer(kind: u16) -> bool {
    matches!(
        kind,
        syntax::STRING_LITERAL
            | syntax::NO_SUBSTITUTION_TEMPLATE_LITERAL
            | syntax::TEMPLATE_EXPRESSION
            | syntax::TYPE_OF_EXPRESSION
    )
}

/// A genuine Array owns a nonconfigurable numeric `length`. Its elements,
/// aliases, and prototype do not participate in the read.
fn array_exotic(probe: &FuncBuilder, at: NodeId) -> bool {
    result_kind(probe, at, ResultKind::Array, None)
}

fn array_identity_call(probe: &FuncBuilder, at: NodeId, pending: &mut Vec<NodeId>) -> Option<()> {
    let site = probe.invocation(at)?;
    if site.optional || !array_intrinsics_closed(probe) || !ordinary_object_prototype(probe) {
        return None;
    }
    if probe.is_array_construction(at) {
        return Some(());
    }
    let member = site.member(probe)?;
    if site.construct || member.optional {
        return None;
    }
    let (_, key) = probe.member_access_key(member.access)?;
    if probe.is_standard_array_constructor(member.receiver)
        && matches!(key.public_name(), Some("from" | "of"))
    {
        return Some(());
    }
    if !matches!(
        key.public_name(),
        Some(
            "concat"
                | "filter"
                | "flat"
                | "flatMap"
                | "map"
                | "slice"
                | "splice"
                | "toReversed"
                | "toSorted"
                | "toSpliced"
                | "with"
        )
    ) || member_may_be_replaced(probe, &key)
    {
        return None;
    }
    pending.push(member.receiver);
    Some(())
}

fn member_may_be_replaced(probe: &FuncBuilder, key: &PropertyKey) -> bool {
    (0..=u32::MAX).zip(&probe.snapshot.nodes).any(|(index, _)| {
        let at = NodeId(index);
        probe.declared_in_program_source(at)
            && probe
                .member_access_keys(at)
                .is_some_and(|(_, members)| members.contains(key))
            && !matches!(probe.replay_reference_use(at), ReferenceUse::Read)
    })
}

pub(super) fn numeric_key(probe: &FuncBuilder, key: NodeId) -> bool {
    result_kind(probe, key, ResultKind::Number, None)
}

pub(super) fn literal_index(probe: &FuncBuilder, at: NodeId) -> bool {
    let Some(source) = probe.region_value_source(at) else {
        return false;
    };
    matches!(
        probe.kind_of(source),
        Some(syntax::STRING_LITERAL | syntax::NUMERIC_LITERAL)
    ) && probe
        .checked_expression_key(source)
        .is_some_and(|key| probe.checked_expression_key(at) == Some(key))
}

pub(super) fn region_primitive(probe: &FuncBuilder, at: NodeId) -> bool {
    result_kind(probe, at, ResultKind::Primitive, None)
}

fn primitive_suppliers(probe: &FuncBuilder, at: NodeId) -> Option<Vec<NodeId>> {
    let mut pending = Vec::new();
    result_source(
        probe,
        probe.region_value_source(at)?,
        ResultKind::Primitive,
        None,
        &mut pending,
    )?;
    Some(pending)
}

fn source_direct_call(
    probe: &FuncBuilder,
    at: NodeId,
) -> Option<(crate::hir::lower::CallSite, NodeId, String)> {
    let site = probe.invocation(at)?;
    let declaration = probe.implementation_of(probe.snapshot.call_targets.get(&at)?.callee?);
    if site.construct
        || site.optional
        || probe.kind_of(declaration) != Some(syntax::FUNCTION_DECLARATION)
    {
        return None;
    }
    let name = probe
        .emitted_callee_name(Some(declaration), site.callee)
        .ok()?;
    Some((site, declaration, name))
}

fn stable_direct_call(
    probe: &FuncBuilder,
    at: NodeId,
) -> Option<(crate::hir::lower::CallSite, NodeId, String)> {
    let (site, declaration, name) = source_direct_call(probe, at)?;
    let reference = probe.referenced_value(site.callee)?;
    let referenced = probe.referenced_declaration(reference.symbol)?;
    (probe.implementation_of(referenced) == declaration
        && !reassigned_anywhere(probe, probe.name_node(declaration)?))
    .then_some((site, declaration, name))
}

fn source_zero_argument_call(probe: &FuncBuilder, at: NodeId) -> Option<String> {
    let (site, declaration, name) = stable_direct_call(probe, probe.region_value_source(at)?)?;
    (super::super::parameters_of(probe, declaration).is_empty() && site.arguments(probe).is_empty())
        .then_some(name)
}

/// An earlier module initializer can be placed with its own call operands,
/// independently of the calls reached by the cut.
pub(super) fn module_call_initializer(probe: &FuncBuilder, at: NodeId) -> Option<NodeId> {
    probe.cut_const_initializer(probe.through_assertions(at))?;
    let call = probe.region_value_source(at)?;
    if !probe.is_module_scope(call) {
        return None;
    }
    stable_direct_call(probe, call)?;
    Some(call)
}

/// A selected ordinary function call from an opaque region has no SSA
/// operands. Keep its explicit source arguments when they match its ABI.
pub(super) fn source_call_arguments(
    probe: &FuncBuilder,
    at: NodeId,
    name: &str,
    arity: usize,
) -> Option<Vec<NodeId>> {
    let (site, target, emitted) = source_direct_call(probe, at)?;
    if emitted != name {
        return None;
    }
    let parameters = super::super::parameters_of(probe, target);
    if parameters.len() != arity
        || parameters.into_iter().any(|parameter| {
            probe.default_of(parameter).is_some()
                || probe
                    .children(parameter)
                    .into_iter()
                    .any(|child| probe.kind_of(child) == Some(syntax::DOT_DOT_DOT_TOKEN))
        })
    {
        return None;
    }
    let args = site.arguments(probe);
    (args.len() == arity
        && args
            .iter()
            .all(|&arg| probe.kind_of(arg) != Some(syntax::SPREAD_ELEMENT)))
    .then_some(args)
}

/// Authored hooks reached when a coercing operator sees the source value.
/// A const fixes the binding's value. Prove the literal's hooks separately,
/// since the value may have escaped or had its properties replaced.
pub(super) fn primitive_conversion(probe: &FuncBuilder, at: NodeId) -> Option<Vec<NodeId>> {
    if region_primitive(probe, at) {
        return Some(Vec::new());
    }
    let literal = probe.region_value_source(at)?;
    if probe.kind_of(literal) != Some(syntax::OBJECT_LITERAL_EXPRESSION)
        || !coercion_alias_is_closed(probe, at, literal)
        || !ordinary_object_prototype(probe)
    {
        return None;
    }

    let [mut value_of, mut to_string] = [None, None];
    for member in probe.children(literal) {
        let name = probe.name_node(member)?;
        if probe.kind_of(name) == Some(syntax::COMPUTED_PROPERTY_NAME) {
            return None;
        }
        let key = probe.property_key(name)?;
        let hook = match key.public_name()? {
            "__proto__" => return None,
            "valueOf" => &mut value_of,
            "toString" => &mut to_string,
            _ => continue,
        };
        if probe.kind_of(member) != Some(syntax::METHOD_DECLARATION)
            || hook.replace(member).is_some()
        {
            return None;
        }
        // A hook that uses its receiver can expose or alter it before the
        // next lookup. This proof supplies only closed method identities.
        let mut pending = vec![member];
        while let Some(at) = pending.pop() {
            if matches!(
                probe.kind_of(at),
                Some(syntax::THIS_KEYWORD | syntax::SUPER_KEYWORD)
            ) {
                return None;
            }
            pending.extend(probe.children(at));
        }
    }
    Some([value_of, to_string].into_iter().flatten().collect())
}

fn coercion_alias_is_closed(probe: &FuncBuilder, at: NodeId, literal: NodeId) -> bool {
    if probe.through_assertions(at) == literal {
        return true;
    }
    let Some(reference) = probe.referenced_value(at) else {
        return false;
    };
    let conversion = probe.replay_outer_value(at);
    reference
        .bindings
        .into_iter()
        .map(SymbolId)
        .chain([reference.symbol])
        .all(|symbol| single_coercion_alias_use(probe, symbol, conversion))
}

fn single_coercion_alias_use(probe: &FuncBuilder, symbol: SymbolId, conversion: NodeId) -> bool {
    let [declaration] = probe.snapshot.symbols[symbol.0 as usize].declarations[..] else {
        return false;
    };
    let Some((name, Some(_))) = lexical_supplier(probe, declaration) else {
        return false;
    };
    if probe.declaration_kind(declaration) != VariableKind::Const
        || probe.snapshot.modules.iter().any(|module| {
            module
                .exports
                .iter()
                .any(|(_, id)| probe.denoted_symbol(*id) == symbol)
        })
    {
        return false;
    }
    let mut uses = probe
        .snapshot
        .mentions_of(symbol)
        .iter()
        .copied()
        .filter(|&at| {
            at != name
                && at != declaration
                && super::super::reads_a_name(probe, at)
                && !strict_comparison_operand(probe, at)
        });
    uses.next().is_some_and(|at| {
        // The conversion owner identified this particular argument as a
        // coercion. Unrelated call arguments can still publish the object.
        (probe.replay_outer_value(at) == conversion
            || matches!(probe.replay_reference_use(at), ReferenceUse::Read))
            && uses.next().is_none()
    })
}

fn strict_comparison_operand(probe: &FuncBuilder, at: NodeId) -> bool {
    let at = probe.replay_outer_value(at);
    let Some(parent) = probe.syntactic_parent(at) else {
        return false;
    };
    probe.kind_of(parent) == Some(syntax::BINARY_EXPRESSION)
        && matches!(probe.children(parent).as_slice(), [left, token, right]
            if (*left == at || *right == at) && matches!(probe.kind_of(*token),
                Some(syntax::EQUALS_EQUALS_EQUALS_TOKEN | syntax::EXCLAMATION_EQUALS_EQUALS_TOKEN)))
}

/// A literal's inherited conversion hooks are the ordinary ones only when
/// the program has no way to acquire or replace its prototype.
fn ordinary_object_prototype(probe: &FuncBuilder) -> bool {
    (0..=u32::MAX).zip(&probe.snapshot.nodes).all(|(index, _)| {
        let at = NodeId(index);
        if !probe.declared_in_program_source(at) {
            return true;
        }
        match probe.kind_of(at) {
            Some(syntax::BINDING_ELEMENT | syntax::PROPERTY_ASSIGNMENT) => {
                // Destructuring and literal names can extract or install a
                // prototype without spelling a member access.
                walk::child(probe.snapshot, at, "propertyName")
                    .or_else(|| probe.name_node(at))
                    .and_then(|name| probe.property_key(name))
                    .is_some_and(|key| {
                        !matches!(
                            key.public_name(),
                            Some("constructor" | "prototype" | "__proto__")
                        )
                    })
            }
            Some(syntax::IDENTIFIER) if super::super::reads_a_name(probe, at) => {
                probe.checked_global_reference(at).is_none_or(|global| {
                    !matches!(
                        global.name.as_str(),
                        "Object"
                            | "Reflect"
                            | "Function"
                            | "eval"
                            | "globalThis"
                            | "global"
                            | "window"
                            | "self"
                    )
                })
            }
            Some(syntax::PROPERTY_ACCESS_EXPRESSION | syntax::ELEMENT_ACCESS_EXPRESSION) => {
                probe.member_access_key(at).is_some_and(|(_, key)| {
                    !matches!(
                        key.public_name(),
                        Some("constructor" | "prototype" | "__proto__")
                    )
                })
            }
            _ => true,
        }
    })
}

pub(super) fn pattern_key(probe: &FuncBuilder, at: NodeId) -> Option<PropertyKey> {
    let literal = probe.region_value_source(at)?;
    // The source walk already checked the lexical suppliers. The key owner
    // now needs only the spelling of the actual literal, with JS conversion.
    super::super::property_keys::proven_member_name(probe.snapshot, literal, |_, _| false)
        .map(PropertyKey::Name)
}

fn array_supplier(probe: &FuncBuilder, at: NodeId) -> Option<SymbolId> {
    private_field(probe, at)
        .map(|(symbol, _)| symbol)
        .or_else(|| probe.referenced_value(at).map(|reference| reference.symbol))
}

/// While checking whether an array escapes, its own length and search
/// result can supply numeric indices used on that same array. The enclosing
/// array proof still checks all references before accepting this fact.
fn known_array(probe: &FuncBuilder, receiver: NodeId, inspecting_array: Option<SymbolId>) -> bool {
    match inspecting_array {
        Some(symbol) => array_supplier(probe, receiver) == Some(symbol),
        None => ordinary_array(probe, receiver),
    }
}

fn member_result(
    probe: &FuncBuilder,
    value: NodeId,
    expected: ResultKind,
    inspecting_array: Option<SymbolId>,
    pending: &mut Vec<NodeId>,
) -> Option<()> {
    if let Some((symbol, declaration)) = private_field(probe, value) {
        pending.push(crate::hir::lower::instance_initializer(probe, declaration)?);
        for write in field_references(probe, symbol, declaration)? {
            note_stored_value(
                probe,
                write,
                probe.replay_reference_use(write),
                expected,
                pending,
            )?;
        }
        return Some(());
    }
    if let Some(reference) = probe.member_reference(value) {
        let (_, key) = probe.member_access_key(value)?;
        if key.is_name("length")
            && matches!(expected, ResultKind::Primitive | ResultKind::Number)
            && (inspecting_array
                .is_some_and(|symbol| array_supplier(probe, reference.receiver) == Some(symbol))
                || array_exotic(probe, reference.receiver)
                || result_kind(probe, reference.receiver, ResultKind::String, None))
        {
            return Some(());
        }
        if matches!(key, PropertyKey::Private(_)) {
            let owner = private_brand(probe, value, reference.key)?;
            let accessor = probe.member_declaration(owner, &key)?;
            if probe.kind_of(accessor) == Some(syntax::GET_ACCESSOR)
                && let Some(&body) = probe.children(accessor).last()
                && let [statement] = probe.children(body).as_slice()
                && probe.kind_of(*statement) == Some(syntax::RETURN_STATEMENT)
            {
                pending.push(*probe.children(*statement).first()?);
                return Some(());
            }
        }
    }
    let call = probe.invocation(value)?;
    let member = call.member(probe)?;
    let name = probe.called_member_name(member.key)?;
    ((matches!(expected, ResultKind::Primitive | ResultKind::Number) && name == "indexOf"
        || (expected == ResultKind::Primitive && name == "includes"))
        && known_array(probe, member.receiver, inspecting_array))
    .then_some(())
}

pub(super) fn private_brand(probe: &FuncBuilder, access: NodeId, key: NodeId) -> Option<TypeId> {
    let symbol = probe
        .access_member_symbol(access, key)
        .or(probe.node(access).symbol)?;
    let declaration = *probe.snapshot.symbols[symbol.0 as usize]
        .declarations
        .first()?;
    if is_static_member(probe.snapshot, declaration) {
        return None;
    }
    crate::hir::lower::instance_type_of(probe.snapshot, probe.enclosing_class(declaration)?)
}

pub(super) fn source_receivers(probe: &FuncBuilder, at: NodeId) -> Option<Vec<TypeId>> {
    let mut pending = vec![at];
    let mut seen = FxHashSet::default();
    let mut types = Vec::new();
    while let Some(at) = pending.pop() {
        let at = probe.region_value_source(at)?;
        if !seen.insert(at) {
            continue;
        }
        match probe.kind_of(at)? {
            syntax::NEW_EXPRESSION => {
                let construction = actual_construction(probe, at)?;
                types.push(crate::hir::lower::instance_type_of(
                    probe.snapshot,
                    *construction.chain.first()?,
                )?);
            }
            syntax::THIS_KEYWORD => {
                let mut owner = crate::hir::lower::closed_calls::enclosing_function(probe, at)?;
                while probe.kind_of(owner) == Some(syntax::ARROW_FUNCTION) {
                    owner = crate::hir::lower::closed_calls::enclosing_function(probe, owner)?;
                }
                if !matches!(
                    probe.kind_of(owner),
                    Some(
                        syntax::METHOD_DECLARATION
                            | syntax::CONSTRUCTOR
                            | syntax::GET_ACCESSOR
                            | syntax::SET_ACCESSOR
                    )
                ) || is_static_member(probe.snapshot, owner)
                {
                    return None;
                }
                let class = probe.enclosing_class(owner)?;
                let ty = crate::hir::lower::instance_type_of(probe.snapshot, class)?;
                types.extend(probe.with_subclasses(vec![ty]));
            }
            syntax::CONDITIONAL_EXPRESSION => {
                let [_, yes, no] = conditional_parts(probe, at)?;
                pending.extend([yes, no]);
            }
            _ => return None,
        }
    }
    types.sort_unstable_by_key(|ty| ty.0);
    types.dedup();
    Some(types)
}

fn private_field(probe: &FuncBuilder, at: NodeId) -> Option<(SymbolId, NodeId)> {
    let member = probe.member_reference(probe.through_assertions(at))?;
    probe.cut_private_field_type(
        member.access,
        private_brand(probe, member.access, member.key)?,
    )?;
    let symbol = probe
        .access_member_symbol(member.access, member.key)
        .or(probe.node(member.access).symbol)?;
    let [field] = probe.snapshot.symbols[symbol.0 as usize].declarations[..] else {
        return None;
    };
    Some((symbol, field))
}

fn field_references(probe: &FuncBuilder, symbol: SymbolId, field: NodeId) -> Option<Vec<NodeId>> {
    let name = probe.name_node(field)?;
    let mut references = Vec::new();
    for &mention in probe.snapshot.mentions_of(symbol) {
        if mention == name || mention == field {
            continue;
        }
        if let Some(parent) = probe.syntactic_parent(mention)
            && probe.kind_of(parent) == Some(syntax::BINARY_EXPRESSION)
            && matches!(probe.children(parent).as_slice(), [name, token, _]
                if *name == mention && probe.kind_of(*token) == Some(syntax::IN_KEYWORD))
        {
            // A private brand test refers to the declaration without
            // reading or writing its per-instance storage.
            continue;
        }
        let access = probe
            .member_reference(mention)
            .or_else(|| probe.member_reference(probe.syntactic_parent(mention)?))?;
        if access.key != mention && access.access != mention {
            return None;
        }
        if !references.contains(&access.access) {
            references.push(access.access);
        }
    }
    Some(references)
}

pub(super) fn array_items(probe: &FuncBuilder, at: NodeId) -> Option<Vec<NodeId>> {
    if !array_intrinsics_closed(probe) {
        return None;
    }
    let at = probe.through_assertions(at);
    if probe.kind_of(at) == Some(syntax::ARRAY_LITERAL_EXPRESSION) {
        let items = probe.children(at);
        return items
            .iter()
            .all(|&item| probe.kind_of(item) != Some(syntax::SPREAD_ELEMENT))
            .then_some(items);
    }
    let (symbol, initializer, references) =
        if let Some((symbol, declaration)) = private_field(probe, at) {
            (
                symbol,
                crate::hir::lower::instance_initializer(probe, declaration)?,
                field_references(probe, symbol, declaration)?,
            )
        } else {
            let initializer = probe.cut_const_initializer(at)?;
            let symbol = probe.referenced_value(at)?.symbol;
            if probe.snapshot.modules.iter().any(|module| {
                module
                    .exports
                    .iter()
                    .any(|(_, exported)| probe.denoted_symbol(*exported) == symbol)
            }) {
                return None;
            }
            let [declaration] = probe.snapshot.symbols[symbol.0 as usize].declarations[..] else {
                return None;
            };
            let name = probe.name_node(declaration)?;
            let references = probe
                .snapshot
                .mentions_of(symbol)
                .iter()
                .copied()
                .filter(|&mention| mention != name && mention != declaration)
                .collect();
            (symbol, initializer, references)
        };
    if probe.kind_of(initializer) != Some(syntax::ARRAY_LITERAL_EXPRESSION) {
        return None;
    }
    let mut items = array_items(probe, initializer)?;
    for reference in references {
        if !matches!(probe.replay_reference_use(reference), ReferenceUse::Read) {
            return None;
        }
        let parent = probe.syntactic_parent(reference)?;
        if crate::hir::lower::for_each_parts(probe, parent)
            .is_some_and(|(awaiting, [_, source, _])| !awaiting && source == reference)
        {
            continue;
        }
        let member = probe.member_reference(parent)?;
        if member.receiver != reference {
            return None;
        }
        if member.indexed {
            if !result_kind(probe, member.key, ResultKind::Number, Some(symbol)) {
                return None;
            }
            match probe.replay_reference_use(parent) {
                ReferenceUse::Read => {}
                ReferenceUse::Store(value) => items.push(value),
                ReferenceUse::OtherWrite | ReferenceUse::Escape => return None,
            }
            continue;
        }
        let method = probe.called_member_name(member.key)?;
        if method == "length" {
            continue;
        }
        let call = probe.invocation(probe.syntactic_parent(parent)?)?;
        if call.callee != parent {
            return None;
        }
        match method.as_str() {
            "push" | "unshift" => items.extend(call.arguments(probe)),
            "includes" | "indexOf" | "pop" | "shift" => {}
            _ => return None,
        }
    }
    items
        .iter()
        .all(|&item| probe.kind_of(item) != Some(syntax::SPREAD_ELEMENT))
        .then_some(items)
}

pub(super) fn ordinary_array(probe: &FuncBuilder, at: NodeId) -> bool {
    array_items(probe, at).is_some()
}

fn array_intrinsics_closed(probe: &FuncBuilder) -> bool {
    *probe
        .module
        .cut_array_intrinsics
        .get_or_init(|| array_intrinsics_are_closed(probe))
}

/// A fresh array cannot acquire an observable iterator through an escaped
/// constructor. Uses of Array's own static operations do not publish it.
fn array_intrinsics_are_closed(probe: &FuncBuilder) -> bool {
    probe
        .snapshot
        .symbols
        .iter()
        .enumerate()
        .all(|(index, symbol)| {
            if !symbol.name.is_name("Array") || symbol.value_library() != Some(&Library::Es) {
                return true;
            }
            let Ok(index) = u32::try_from(index) else {
                return false;
            };
            probe
                .snapshot
                .mentions_of(SymbolId(index))
                .iter()
                .all(|&use_site| {
                    let Some(parent) = probe.syntactic_parent(use_site) else {
                        return false;
                    };
                    if !crate::hir::lower::reads_a_name(probe, use_site)
                        || probe.kind_of(parent).is_some_and(replay_type_only)
                    {
                        return true;
                    }
                    if !matches!(probe.replay_reference_use(use_site), ReferenceUse::Read) {
                        return false;
                    }
                    if probe
                        .invocation(parent)
                        .is_some_and(|call| call.callee == use_site)
                    {
                        return true;
                    }
                    matches!(probe.replay_reference_use(parent), ReferenceUse::Read)
                        && probe
                            .member_access_key(parent)
                            .is_some_and(|(receiver, key)| {
                                receiver == use_site
                                    && matches!(
                                        key.public_name(),
                                        Some("isArray" | "from" | "fromAsync" | "of")
                                    )
                            })
                })
        })
}

pub(super) fn weak_ref_value(
    probe: &FuncBuilder,
    at: NodeId,
    seen: &mut FxHashSet<NodeId>,
) -> bool {
    if !seen.insert(at) {
        return false;
    }
    let answer = weak_ref_source(probe, at, seen).is_some();
    seen.remove(&at);
    answer
}

fn weak_ref_source(probe: &FuncBuilder, at: NodeId, seen: &mut FxHashSet<NodeId>) -> Option<()> {
    let at = probe.through_assertions(at);
    if probe.cut_weak_ref_allocation(at) {
        return Some(());
    }
    if let Some(initializer) = probe.cut_const_initializer(at) {
        return weak_ref_value(probe, initializer, seen).then_some(());
    }
    if let Some((symbol, field)) = private_field(probe, at) {
        let initial = crate::hir::lower::instance_initializer(probe, field)?;
        if !matches!(probe.kind_of(initial), Some(syntax::NULL_KEYWORD))
            && !weak_ref_value(probe, initial, seen)
        {
            return None;
        }
        for write in field_references(probe, symbol, field)? {
            match probe.replay_reference_use(write) {
                ReferenceUse::Read => {}
                ReferenceUse::Store(value) if weak_ref_value(probe, value, seen) => {}
                ReferenceUse::Store(_) | ReferenceUse::OtherWrite | ReferenceUse::Escape => {
                    return None;
                }
            }
        }
        // The only non-null values in the private storage are genuine weak
        // references. An absent value can throw before dispatch.
        return Some(());
    }
    if let Some(site) = probe.invocation(at) {
        let member = site.member(probe)?;
        let ty = private_brand(probe, member.access, member.key)?;
        let (_, key) = probe.member_access_key(member.access)?;
        let key = MemberKey::method(key);
        if !matches!(key.key, PropertyKey::Private(_)) || probe.hierarchy.overridden(ty, &key) {
            return None;
        }
        let declaration = probe.member_declaration(ty, &key.key)?;
        let selected = probe.snapshot.call_targets.get(&at)?.callee?;
        if probe.implementation_of(selected) != declaration {
            return None;
        }
        let mut pending = vec![*probe.children(declaration).last()?];
        let mut returned = false;
        while let Some(node) = pending.pop() {
            if probe.kind_of(node) == Some(syntax::RETURN_STATEMENT) {
                let value = *probe.children(node).first()?;
                if !weak_ref_value(probe, value, seen) {
                    return None;
                }
                returned = true;
            } else if !matches!(
                probe.kind_of(node),
                Some(
                    syntax::ARROW_FUNCTION
                        | syntax::FUNCTION_EXPRESSION
                        | syntax::FUNCTION_DECLARATION
                )
            ) {
                pending.extend(probe.children(node));
            }
        }
        return returned.then_some(());
    }
    let symbol = probe.node(at).symbol?;
    let [declaration] = probe.snapshot.symbols[symbol.0 as usize].declarations[..] else {
        return None;
    };
    let name = probe.name_node(declaration)?;
    if probe
        .snapshot
        .mentions_of(symbol)
        .iter()
        .copied()
        .any(|usage| {
            usage != name && !matches!(probe.replay_reference_use(usage), ReferenceUse::Read)
        })
    {
        return None;
    }
    iteration_suppliers(probe, declaration)?
        .into_iter()
        .all(|item| weak_ref_value(probe, item, seen))
        .then_some(())
}
