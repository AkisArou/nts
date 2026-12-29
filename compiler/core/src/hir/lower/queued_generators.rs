//! Which async generators answer requests made by hand.
//!
//! An `async function*` walked by one `for await` at a time is stepped
//! directly: the walk makes a promise for the step, the frame settles it, and
//! nothing else can ask for an element meanwhile. The specification's
//! generator is more than that. Its `next()`, `return()` and `throw()` are
//! callable by anyone who holds it, any number of times before the first is
//! answered, and each answers a promise of its own. That needs a frame that
//! remembers what it was asked ([`crate::hir::suspend::queued_generator_prefix`]).
//!
//! Which of the two a frame is belongs to the **abstract generator** it
//! extends, the checker's `AsyncGenerator<T, …>`: a walk of one that arrived
//! from elsewhere knows only that class, and has to know how to step it. So the
//! answer is per class and is decided here, once, before any body is lowered.
//!
//! A class is stepped directly where *every* expression of it stands somewhere
//! that can only walk it, one walk after another: the head of a `for await`,
//! the operand of a `yield*`, a statement that drops it, a variable, a `return`
//! or a parameter **declared** as the class. A variable is moved out of --
//! returned, passed on, given to another variable -- only where that is its one
//! mention, so no two holders can walk one generator at once. Anything else,
//! `g.next()` first of all, makes the class a queued one.
//!
//! That counts holders by the class their expressions are typed as, so it holds
//! only while no generator is held as anything else. A parameter `x: T` holds
//! one whatever `T` was instantiated at, and its two mentions are typed `T`. The
//! same goes for one that never was an expression of its class: what a function
//! answers, where the function is called as a `() => T`, and what a host hands to
//! an exported function ([`super::answered_generators`]).

use rustc_hash::{FxHashMap, FxHashSet};

use super::answered_generators::{
    Members, Reach, Reached, functions_answering, handed_in, is_a_callee,
};
use super::generator_iteration::iterator_result_element;
use super::parameters::parameters_of;
use super::suspended_bodies::abstract_generators;
use super::{
    FuncBuilder, GeneratorKind, NodeId, TypeId, abstract_generator_kind,
    closed_calls::enclosing_function, provided, syntax,
};

/// What the program does with one queued class.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Answers {
    /// The one `IteratorResult` type its calls are typed as.
    Result(TypeId),
    /// None: it escapes, and nothing written here steps it.
    Unread,
    /// More than one, which the copies of a generic generator give.
    Several,
}

/// What is asked of one queued class.
#[derive(Clone, Copy, Debug)]
pub(super) struct Requests {
    pub(super) answers: Answers,
    /// Whether a `throw()` reaches it, called on it or handed down by a
    /// `yield*` of it.
    pub(super) throws: bool,
}

/// Every queued class, and what is asked of it.
pub(super) type Queued = FxHashMap<TypeId, Requests>;

/// Where an expression of a class stands.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Place {
    /// Somewhere that walks it, or drops it.
    Walked,
    /// Handed on to another holder of the same class.
    Moved,
    /// Anywhere else.
    Escapes,
}

struct Classes {
    /// The classes, each standing for itself until two are found to be one
    /// frame's.
    same: FxHashMap<TypeId, TypeId>,
    queued: FxHashSet<TypeId>,
    /// `(outer, inner)` for each `yield*`: every request `outer` is sent goes
    /// on to `inner`, so `inner` queues where `outer` does.
    delegates: Vec<(TypeId, TypeId)>,
}

impl Classes {
    fn root(&self, mut ty: TypeId) -> TypeId {
        while let Some(&next) = self.same.get(&ty)
            && next != ty
        {
            ty = next;
        }
        ty
    }

    /// Every frame among these, or one of them delegates to, by the class
    /// standing for each.
    fn reached_from(&self, classes: &FxHashSet<TypeId>) -> FxHashSet<TypeId> {
        let mut reached: FxHashSet<TypeId> = classes.iter().map(|ty| self.root(*ty)).collect();
        loop {
            let before = reached.len();
            for (outer, inner) in &self.delegates {
                if reached.contains(&self.root(*outer)) {
                    reached.insert(self.root(*inner));
                }
            }
            if reached.len() == before {
                return reached;
            }
        }
    }

    fn join(&mut self, one: TypeId, other: TypeId) {
        let (one, other) = (self.root(one), self.root(other));
        self.same.insert(one.max(other), one.min(other));
    }
}

/// See the module's own words.
pub(super) fn queued_generators(probe: &FuncBuilder<'_>) -> Queued {
    let classes: FxHashSet<TypeId> = abstract_generators(probe.snapshot)
        .into_iter()
        .filter(|ty| abstract_generator_kind(probe.snapshot, *ty) == Some(GeneratorKind::Async))
        .collect();
    if classes.is_empty() {
        return Queued::default();
    }
    let mut found = Classes {
        same: classes.iter().map(|ty| (*ty, *ty)).collect(),
        queued: FxHashSet::default(),
        delegates: Vec::new(),
    };
    let reached = Reached::of(probe.snapshot, &classes);
    let members = Members::of(probe, &reached);
    join_declarations(probe, &classes, &reached, &mut found);
    for (node, ty) in functions_answering(probe, &reached) {
        if place_of(probe, &reached, &members, &mut found, node, ty) == Place::Escapes {
            found.queued.extend(reached.classes(ty));
        }
    }
    found
        .queued
        .extend(members.seen_wider(probe, &classes, &reached));
    found.queued.extend(handed_in(probe, &classes));
    let mut expressions: Vec<(NodeId, TypeId)> = Vec::new();
    for (&node, &ty) in &probe.snapshot.node_types {
        let is_a_generator = reached.get(ty).is_some_and(|reach| !reach.is_called());
        if !is_a_generator || !is_an_expression(probe, node) {
            continue;
        }
        if classes.contains(&ty) {
            expressions.push((node, ty));
        } else {
            // `made?.()`, a generator or nothing: its holders are typed as
            // either, and are not counted here.
            found.queued.extend(reached.classes(ty));
        }
    }
    expressions.sort_unstable();
    let mut mentions: FxHashMap<u32, Vec<(NodeId, bool)>> = FxHashMap::default();
    let mut results: Vec<(TypeId, TypeId)> = Vec::new();
    let mut thrown: FxHashSet<TypeId> = FxHashSet::default();
    for &(node, ty) in &expressions {
        let place = place_of(probe, &reached, &members, &mut found, node, ty);
        if place == Place::Escapes {
            found.queued.insert(ty);
        }
        results.extend(result_of_a_request(probe, node).map(|result| (ty, result)));
        if is_thrown_into(probe, node) {
            thrown.insert(ty);
        }
        if probe.kind_of(node) == Some(syntax::IDENTIFIER) {
            match probe.node(node).symbol {
                Some(symbol) => mentions
                    .entry(symbol.0)
                    .or_default()
                    .push((node, place == Place::Moved)),
                None => {
                    found.queued.insert(ty);
                }
            }
        }
    }
    for (symbol, uses) in &mentions {
        if !held_by_one(probe, *symbol, uses) {
            let ty = probe.snapshot.node_types[&uses[0].0];
            found.queued.insert(ty);
        }
    }
    let queued = found.reached_from(&found.queued);
    let thrown = found.reached_from(&thrown);
    let mut answers = Queued::default();
    for ty in &classes {
        let root = found.root(*ty);
        if !queued.contains(&root) {
            continue;
        }
        let mut answer = Answers::Unread;
        for (class, result) in &results {
            if found.root(*class) != root {
                continue;
            }
            answer = match answer {
                Answers::Unread => Answers::Result(*result),
                Answers::Result(first) if first == *result => answer,
                Answers::Result(_) | Answers::Several => Answers::Several,
            };
        }
        answers.insert(
            *ty,
            Requests {
                answers: answer,
                throws: thrown.contains(&root),
            },
        );
    }
    answers
}

/// A generator's frame extends the class its declaration returns -- or its
/// context's -- while a call of it is typed as that class instantiated. Both
/// are one frame.
fn join_declarations(
    probe: &FuncBuilder<'_>,
    classes: &FxHashSet<TypeId>,
    reached: &Reached,
    found: &mut Classes,
) {
    let declared = |node: NodeId| {
        let modifiers = probe.node(node).modifiers;
        if !modifiers.contains(nts_semantic_schema::DeclarationModifiers::GENERATOR) {
            return None;
        }
        let own = probe.declared_result_type(node)?;
        Some((own, probe.generator_in_context(node, own)))
            .filter(|(own, context)| classes.contains(own) && classes.contains(context))
    };
    for index in 0..probe.snapshot.nodes.len() {
        let node = NodeId(u32::try_from(index).unwrap_or(u32::MAX));
        if let Some((own, context)) = declared(node) {
            found.join(own, context);
        }
    }
    let mut calls: Vec<(NodeId, NodeId)> = probe
        .snapshot
        .call_targets
        .iter()
        .filter_map(|(call, target)| Some((*call, target.callee?)))
        .collect();
    calls.sort_unstable();
    for (call, callee) in calls {
        let Some(ty) = probe.snapshot.node_types.get(&call) else {
            continue;
        };
        // An overload may promise something wider than the body answers.
        let body = probe.implementation_of(callee);
        if body != callee
            && let Some(own) = probe.declared_result_type(body)
            && own != *ty
        {
            found.queued.extend(reached.classes(own));
            found.queued.extend(reached.classes(*ty));
        }
        if classes.contains(ty)
            && let Some((own, _)) = declared(callee)
        {
            found.join(*ty, own);
        }
    }
}

/// Whether a node is a value the program computes, rather than a type or the
/// name a declaration gives.
pub(super) fn is_an_expression(probe: &FuncBuilder<'_>, node: NodeId) -> bool {
    match probe.kind_of(node) {
        Some(
            syntax::CALL_EXPRESSION
            | syntax::NEW_EXPRESSION
            | syntax::TAGGED_TEMPLATE_EXPRESSION
            | syntax::PROPERTY_ACCESS_EXPRESSION
            | syntax::ELEMENT_ACCESS_EXPRESSION
            | syntax::PARENTHESIZED_EXPRESSION
            | syntax::CONDITIONAL_EXPRESSION
            | syntax::BINARY_EXPRESSION
            | syntax::AS_EXPRESSION
            | syntax::TYPE_ASSERTION_EXPRESSION
            | syntax::SATISFIES_EXPRESSION
            | syntax::NON_NULL_EXPRESSION
            | syntax::AWAIT_EXPRESSION
            | syntax::YIELD_EXPRESSION
            | syntax::THIS_KEYWORD,
        ) => true,
        Some(syntax::IDENTIFIER) => !names_what_its_parent_declares(probe, node),
        _ => false,
    }
}

fn names_what_its_parent_declares(probe: &FuncBuilder<'_>, node: NodeId) -> bool {
    let Some(parent) = probe.syntactic_parent(node) else {
        return false;
    };
    match probe.kind_of(parent) {
        Some(
            syntax::VARIABLE_DECLARATION
            | syntax::PARAMETER
            | syntax::BINDING_ELEMENT
            | syntax::PROPERTY_DECLARATION
            | syntax::PROPERTY_SIGNATURE,
        ) => declaration_value(probe, parent) != Some(node),
        Some(
            syntax::FUNCTION_DECLARATION
            | syntax::FUNCTION_EXPRESSION
            | syntax::METHOD_DECLARATION
            | syntax::METHOD_SIGNATURE
            | syntax::GET_ACCESSOR
            | syntax::SET_ACCESSOR
            | syntax::PROPERTY_ASSIGNMENT,
        ) => probe.name_node(parent) == Some(node),
        Some(
            syntax::IMPORT_CLAUSE
            | syntax::IMPORT_SPECIFIER
            | syntax::EXPORT_SPECIFIER
            | syntax::NAMESPACE_IMPORT,
        ) => true,
        // `x.name`: the access is the expression.
        Some(syntax::PROPERTY_ACCESS_EXPRESSION) => {
            probe.children(parent).last().copied() == Some(node)
        }
        _ => false,
    }
}

/// What a declaration starts at: its last child, where that is a value.
fn declaration_value(probe: &FuncBuilder<'_>, declaration: NodeId) -> Option<NodeId> {
    let name = probe.name_node(declaration)?;
    super::declaration_initializer(&probe.children(declaration), name, |node| {
        probe.kind_of(node)
    })
}

fn place_of(
    probe: &FuncBuilder<'_>,
    reached: &Reached,
    members: &Members,
    found: &mut Classes,
    node: NodeId,
    ty: TypeId,
) -> Place {
    let Some(parent) = probe.syntactic_parent(node) else {
        return Place::Escapes;
    };
    let typed = |at: NodeId| probe.snapshot.node_types.get(&at).copied();
    // Handed to a holder of `to`: the same class keeps what this one is, and
    // another class is a frame of one answering for the other, which only the
    // queued shape is asked to do.
    let moved = |to: Option<TypeId>, found: &mut Classes| {
        if to == Some(ty) {
            return Place::Moved;
        }
        let Some(taken) = to.and_then(|to| reached.get(to)) else {
            return Place::Escapes;
        };
        // Two function types that answer one frame are one holder's.
        if reached
            .get(ty)
            .is_some_and(|own| own.answers_as(taken, |class| found.root(class)))
        {
            return Place::Moved;
        }
        found
            .queued
            .extend(taken.classes.iter().map(|(_, class)| *class));
        Place::Escapes
    };
    let is_a_function = reached.get(ty).is_some_and(Reach::is_called);
    match probe.kind_of(parent) {
        Some(syntax::EXPRESSION_STATEMENT) => Place::Walked,
        Some(syntax::CALL_EXPRESSION) if is_a_function && is_a_callee(probe, parent, node) => {
            Place::Walked
        }
        Some(_) if is_a_function && is_only_asked_after(probe, parent, node) => Place::Walked,
        // Read back out by its name, which `Members` follows.
        Some(syntax::PROPERTY_ASSIGNMENT | syntax::PROPERTY_DECLARATION)
            if is_a_function && probe.member_key(parent).is_some() =>
        {
            Place::Walked
        }
        Some(syntax::FOR_OF_STATEMENT) => match super::for_each_parts(probe, parent) {
            Some((true, [_, sequence, _])) if sequence == node => Place::Walked,
            _ => Place::Escapes,
        },
        Some(syntax::YIELD_EXPRESSION)
            if probe
                .children(parent)
                .iter()
                .any(|child| probe.kind_of(*child) == Some(syntax::ASTERISK_TOKEN)) =>
        {
            if let Some(outer) = enclosing_function(probe, parent)
                .and_then(|outer| probe.declared_result_type(outer))
            {
                found
                    .delegates
                    .extend(reached.classes(outer).map(|outer| (outer, ty)));
            }
            Place::Walked
        }
        // The parent is an expression of the class too, and answers for both.
        Some(
            syntax::PARENTHESIZED_EXPRESSION
            | syntax::NON_NULL_EXPRESSION
            | syntax::AS_EXPRESSION
            | syntax::SATISFIES_EXPRESSION,
        ) => moved(typed(parent), found),
        Some(syntax::VARIABLE_DECLARATION | syntax::PARAMETER)
            if declaration_value(probe, parent) == Some(node) =>
        {
            moved(probe.name_node(parent).and_then(typed), found)
        }
        Some(syntax::RETURN_STATEMENT) => moved(returned_from(probe, node), found),
        Some(syntax::ARROW_FUNCTION) if probe.children(parent).last() == Some(&node) => {
            moved(returned_from(probe, node), found)
        }
        Some(syntax::CALL_EXPRESSION | syntax::NEW_EXPRESSION) => {
            moved(parameter_for(probe, members, parent, node), found)
        }
        _ => Place::Escapes,
    }
}

/// Whether a function is asked whether it is there, or what it is, and not
/// handed on: the condition of a statement, or an operand no result keeps.
fn is_only_asked_after(probe: &FuncBuilder<'_>, parent: NodeId, node: NodeId) -> bool {
    let children = probe.children(parent);
    match probe.kind_of(parent) {
        Some(
            syntax::IF_STATEMENT
            | syntax::WHILE_STATEMENT
            | syntax::DO_STATEMENT
            | syntax::PREFIX_UNARY_EXPRESSION
            | syntax::TYPE_OF_EXPRESSION,
        ) => true,
        Some(syntax::CONDITIONAL_EXPRESSION) => children.first() == Some(&node),
        Some(syntax::BINARY_EXPRESSION) => match children[..] {
            [left, operator, _] => match probe.kind_of(operator) {
                Some(
                    syntax::EQUALS_EQUALS_TOKEN
                    | syntax::EQUALS_EQUALS_EQUALS_TOKEN
                    | syntax::EXCLAMATION_EQUALS_TOKEN
                    | syntax::EXCLAMATION_EQUALS_EQUALS_TOKEN,
                ) => true,
                // A function is never what `&&` stops at.
                Some(syntax::AMPERSAND_AMPERSAND_TOKEN) => left == node,
                _ => false,
            },
            _ => false,
        },
        _ => false,
    }
}

/// The class a `return` here answers, where the function hands back what it is
/// given: not an `async` one, whose promise a second holder may await, nor a
/// generator, which drops it.
fn returned_from(probe: &FuncBuilder<'_>, node: NodeId) -> Option<TypeId> {
    let function = enclosing_function(probe, node)?;
    let modifiers = probe.node(function).modifiers;
    if modifiers.contains(nts_semantic_schema::DeclarationModifiers::ASYNC)
        || modifiers.contains(nts_semantic_schema::DeclarationModifiers::GENERATOR)
    {
        return None;
    }
    probe.declared_result_type(function)
}

/// The type the parameter an argument is passed to is **declared** as, where
/// this program's own code receives it and only as a parameter.
///
/// Not the type the call instantiated it at: `x: T` holds a generator as a `T`,
/// and what the body does with it is said of `T`.
fn parameter_for(
    probe: &FuncBuilder<'_>,
    members: &Members,
    call: NodeId,
    argument: NodeId,
) -> Option<TypeId> {
    let callee = probe.implementation_of(probe.snapshot.call_targets.get(&call)?.callee?);
    if !probe.has_a_body(callee) {
        return None;
    }
    let arguments = probe.invocation(call)?.arguments(probe);
    let at = arguments.iter().position(|given| *given == argument)?;
    if arguments[..at]
        .iter()
        .any(|given| probe.kind_of(*given) == Some(syntax::SPREAD_ELEMENT))
    {
        return None;
    }
    let ty = declared_parameter(probe, callee, at)?;
    // What runs may be an override, whose parameter may be declared wider.
    members
        .overrides(probe, callee)
        .all(|other| {
            parameters_of(probe, other).len() <= at
                || declared_parameter(probe, other, at) == Some(ty)
        })
        .then_some(ty)
}

/// What a parameter is declared as, where it is a variable and nothing else:
/// not a pattern, which reads members, a rest, which gathers an array, nor a
/// parameter property, which is a field as well.
fn declared_parameter(probe: &FuncBuilder<'_>, function: NodeId, at: usize) -> Option<TypeId> {
    let parameter = *parameters_of(probe, function).get(at)?;
    let is_a_property =
        probe.node(parameter).modifiers != nts_semantic_schema::DeclarationModifiers::default();
    let is_a_rest = probe
        .children(parameter)
        .iter()
        .any(|child| probe.kind_of(*child) == Some(syntax::DOT_DOT_DOT_TOKEN));
    if is_a_property || is_a_rest {
        return None;
    }
    let name = probe
        .name_node(parameter)
        .filter(|name| probe.kind_of(*name) == Some(syntax::IDENTIFIER))?;
    probe.snapshot.node_types.get(&name).copied()
}

/// Whether this is the receiver of a `throw`, or of a member whose name only the
/// run knows.
fn is_thrown_into(probe: &FuncBuilder<'_>, receiver: NodeId) -> bool {
    let Some(access) = probe.syntactic_parent(receiver) else {
        return false;
    };
    let children = probe.children(access);
    let (Some(object), Some(member)) = (children.first(), children.last()) else {
        return false;
    };
    if *object != receiver {
        return false;
    }
    let key = match probe.kind_of(access) {
        Some(syntax::PROPERTY_ACCESS_EXPRESSION) => probe.property_key(*member),
        Some(syntax::ELEMENT_ACCESS_EXPRESSION) => probe.checked_expression_key(*member),
        _ => return false,
    };
    key.is_none_or(|key| key.is_name("throw"))
}

/// The `IteratorResult` a call of a member on this receiver answers through its
/// promise.
fn result_of_a_request(probe: &FuncBuilder<'_>, receiver: NodeId) -> Option<TypeId> {
    let access = probe.syntactic_parent(receiver)?;
    let call = probe.syntactic_parent(access)?;
    let site = probe.invocation(call)?;
    if site.callee != access {
        return None;
    }
    let promise = *probe.snapshot.node_types.get(&call)?;
    if provided(probe.snapshot, promise) != Some("Promise") {
        return None;
    }
    let result = *probe.snapshot.type_arguments.get(&promise)?.first()?;
    iterator_result_element(probe.snapshot, result).map(|_| result)
}

/// Whether a variable's mentions leave one holder at a time: it belongs to the
/// function that mentions it, and it is handed on only by its one mention,
/// which runs once.
fn held_by_one(probe: &FuncBuilder<'_>, symbol: u32, uses: &[(NodeId, bool)]) -> bool {
    let [declaration] = probe.snapshot.symbols[symbol as usize].declarations[..] else {
        return false;
    };
    if !matches!(
        probe.kind_of(declaration),
        Some(syntax::VARIABLE_DECLARATION | syntax::PARAMETER)
    ) || probe.is_module_scope(declaration)
    {
        return false;
    }
    let owner = enclosing_function(probe, declaration);
    if uses
        .iter()
        .any(|(node, _)| enclosing_function(probe, *node) != owner)
    {
        return false;
    }
    match uses {
        [(node, true)] => !repeats_after(probe, declaration, *node),
        uses => uses.iter().all(|(_, moved)| !moved),
    }
}

/// Whether a loop inside the declaration's scope can reach `node` twice.
fn repeats_after(probe: &FuncBuilder<'_>, declaration: NodeId, node: NodeId) -> bool {
    let mut declares: FxHashSet<NodeId> = FxHashSet::default();
    let mut at = Some(declaration);
    while let Some(here) = at {
        declares.insert(here);
        at = probe.syntactic_parent(here);
    }
    let mut at = probe.syntactic_parent(node);
    while let Some(here) = at {
        if declares.contains(&here) {
            return false;
        }
        if matches!(
            probe.kind_of(here),
            Some(
                syntax::FOR_STATEMENT
                    | syntax::FOR_OF_STATEMENT
                    | syntax::FOR_IN_STATEMENT
                    | syntax::WHILE_STATEMENT
                    | syntax::DO_STATEMENT
            )
        ) {
            return true;
        }
        at = probe.syntactic_parent(here);
    }
    false
}
