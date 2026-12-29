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
//! the operand of a `yield*`, a statement that drops it, a variable of the same
//! class, a `return` or an argument typed as it. A variable is moved out of --
//! returned, passed on, given to another variable -- only where that is its one
//! mention, so no two holders can walk one generator at once. Anything else,
//! `g.next()` first of all, makes the class a queued one.

use rustc_hash::{FxHashMap, FxHashSet};

use super::generator_iteration::iterator_result_element;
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
    join_declarations(probe, &classes, &mut found);
    let mut expressions: Vec<(NodeId, TypeId)> = probe
        .snapshot
        .node_types
        .iter()
        .filter(|(node, ty)| classes.contains(ty) && is_an_expression(probe, **node))
        .map(|(node, ty)| (*node, *ty))
        .collect();
    expressions.sort_unstable();
    let mut mentions: FxHashMap<u32, Vec<(NodeId, bool)>> = FxHashMap::default();
    let mut results: Vec<(TypeId, TypeId)> = Vec::new();
    let mut thrown: FxHashSet<TypeId> = FxHashSet::default();
    for &(node, ty) in &expressions {
        let place = place_of(probe, &classes, &mut found, node, ty);
        if matches!(place, Place::Escapes) {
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
                    .push((node, matches!(place, Place::Moved))),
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
fn join_declarations(probe: &FuncBuilder<'_>, classes: &FxHashSet<TypeId>, found: &mut Classes) {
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
        if let Some(ty) = probe.snapshot.node_types.get(&call)
            && classes.contains(ty)
            && let Some((own, _)) = declared(callee)
        {
            found.join(*ty, own);
        }
    }
}

/// Whether a node is a value the program computes, rather than a type or the
/// name a declaration gives.
fn is_an_expression(probe: &FuncBuilder<'_>, node: NodeId) -> bool {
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
    classes: &FxHashSet<TypeId>,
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
        if let Some(to) = to.filter(|to| classes.contains(to)) {
            found.queued.insert(to);
        }
        Place::Escapes
    };
    match probe.kind_of(parent) {
        Some(syntax::EXPRESSION_STATEMENT) => Place::Walked,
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
                .filter(|outer| classes.contains(outer))
            {
                found.delegates.push((outer, ty));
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
            moved(parameter_for(probe, parent, node), found)
        }
        _ => Place::Escapes,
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

/// The type of the parameter an argument is passed to, where this program's own
/// code receives it.
fn parameter_for(probe: &FuncBuilder<'_>, call: NodeId, argument: NodeId) -> Option<TypeId> {
    let target = probe.snapshot.call_targets.get(&call)?;
    if !probe.has_a_body(target.callee?) {
        return None;
    }
    let at = probe
        .invocation(call)?
        .arguments(probe)
        .iter()
        .position(|given| *given == argument)?;
    let signature = probe.snapshot.signatures.get(target.signature.0 as usize)?;
    signature
        .parameters
        .get(at)
        .filter(|parameter| !parameter.rest)
        .map(|parameter| parameter.ty)
}

/// Whether this is the receiver of a `throw`.
fn is_thrown_into(probe: &FuncBuilder<'_>, receiver: NodeId) -> bool {
    probe
        .syntactic_parent(receiver)
        .filter(|access| probe.kind_of(*access) == Some(syntax::PROPERTY_ACCESS_EXPRESSION))
        .and_then(|access| probe.children(access).last().copied())
        .and_then(|member| probe.member_name(member))
        .is_some_and(|name| name == "throw")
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
