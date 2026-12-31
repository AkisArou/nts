//! Source nothing in the program reaches, taken out before lowering.
//!
//! A helper object (`const Helpers = { a() {}, b() {} }`) is compiled method by
//! method: a method nothing reaches is code the program does not contain, so it
//! is not lowered, asks for no closure and no generic copy, and refuses nothing.
//!
//! # What makes a method unreachable
//!
//! The literal is **held**: one module-scope binding is its only name, and the
//! object itself never leaves that name. [`Search::mention`] is an allow-list
//! of the uses that keep it held -- `Helpers.name` read or called, where the
//! callee is a function the literal wrote -- and any other mention of the
//! binding, or of `this` in one of the literal's functions, reaches every
//! member. A member of a held literal is then reached only where source names
//! it, and reached code is what a mention outside every candidate starts from.
//!
//! A function declaration goes with the members when only cut code mentions
//! it. One that *nothing* mentions stays, with whatever it refuses: that rule
//! is about functions, and this pass is not where it changes.
//!
//! # What a missed route does
//!
//! Each cut declaration keeps its name in `Program::uncompiled`
//! ([`note_member`], [`note_function`]). A direct call of one is refused by
//! that name, and a dispatch slot holding one is a stop that prints it
//! (`refused::guard_slots`). A route that lowers one all the same is refused
//! too (`has_its_code`), so an emptied body never becomes a function.

use nts_semantic_schema::{MemberKind, NodeData, walk};
use rustc_hash::{FxHashMap, FxHashSet};

use super::raising_copies::RAISING_SUFFIX;
use super::receiver_binding::{binds_its_own_this, uses_the_receiver};
use super::snapshot_queries::declaration_initializer;
use super::{
    Copy, DeclarationModifiers, Diagnostic, FuncBuilder, Lowered, LoweringSnapshot, NodeId,
    NodeKind, SemanticSnapshot, Shared, SymbolId, TypeId, TypeKind, closed_calls, declares_a_class,
    module_exports, probe_kind, syntax,
};

const REASON: &str = "nothing in the program reaches it";

/// A function that may be cut, by its place in [`Search::items`].
type Item = usize;

/// What a held literal has under one name.
enum Slot {
    Method(Item),
    /// A getter, a setter, or both.
    Accessor(Vec<Item>),
    /// A function the literal wrote as a value: it runs with the literal as
    /// its receiver, and is evaluated with the literal.
    Function,
    Data,
}

struct Held {
    literal: NodeId,
    slots: FxHashMap<String, Slot>,
}

#[derive(Clone, Copy)]
enum Named {
    Literal(usize),
    Function(Item),
}

struct Search<'a> {
    probe: FuncBuilder<'a>,
    held: Vec<Held>,
    items: Vec<NodeId>,
    /// The binding or function a symbol names, and the same by spelling, for a
    /// mention whose symbol the checker did not give.
    symbols: FxHashMap<SymbolId, Named>,
    spelled: FxHashMap<String, Vec<Named>>,
    /// The candidate whose evaluation runs each node. A computed key runs with
    /// the literal, not with the method it names.
    owners: FxHashMap<NodeId, Item>,
    /// What each candidate mentions, and what the rest of the program does.
    mentioned: Vec<Vec<Item>>,
    roots: Vec<Item>,
}

/// The declarations of `snapshot` that nothing reaches. One pass over the
/// nodes where no module-scope binding holds a literal with methods.
pub(super) fn find(snapshot: &SemanticSnapshot, entry: &[String]) -> FxHashSet<NodeId> {
    let candidates: Vec<(NodeId, NodeId)> = (0..=u32::MAX)
        .map(NodeId)
        .zip(&snapshot.nodes)
        .filter(|(_, node)| node.kind == NodeKind::Syntax(syntax::VARIABLE_DECLARATION))
        .filter_map(|(at, _)| Some((at, literal_with_methods(snapshot, at)?)))
        .collect();
    if candidates.is_empty() {
        return FxHashSet::default();
    }
    let mut indexed = LoweringSnapshot::new(snapshot);
    indexed.entry_files = entry.to_vec();
    let mut search = Search {
        probe: FuncBuilder::probe(&indexed),
        held: Vec::new(),
        items: Vec::new(),
        symbols: FxHashMap::default(),
        spelled: FxHashMap::default(),
        owners: FxHashMap::default(),
        mentioned: Vec::new(),
        roots: Vec::new(),
    };
    let exported = closed_calls::published(snapshot);
    let outside = named_from_outside(&indexed, &search.probe, &exported);
    for (declaration, literal) in candidates {
        search.hold(declaration, literal, &outside);
    }
    if search.held.is_empty() {
        return FxHashSet::default();
    }
    search.collect_functions(&exported);
    search.collect_mentions();
    search.unreached()
}

/// The literal a module-scope declaration with no annotation starts at, where
/// it has a member that could be cut.
fn literal_with_methods(snapshot: &SemanticSnapshot, declaration: NodeId) -> Option<NodeId> {
    let children = walk::children(snapshot, declaration);
    let &[name, initializer] = children.as_slice() else {
        return None;
    };
    let literal = super::typeof_expression::through_parentheses(snapshot, initializer);
    (probe_kind(snapshot, name) == Some(syntax::IDENTIFIER)
        && probe_kind(snapshot, literal) == Some(syntax::OBJECT_LITERAL_EXPRESSION)
        && walk::children(snapshot, literal)
            .iter()
            .any(|member| is_a_member_function(probe_kind(snapshot, *member))))
    .then_some(())?;
    let list = walk::parent(snapshot, declaration)?;
    let statement = walk::parent(snapshot, list)?;
    (probe_kind(snapshot, statement) == Some(syntax::VARIABLE_STATEMENT)
        && probe_kind(snapshot, walk::parent(snapshot, statement)?) == Some(syntax::SOURCE_FILE))
    .then_some(literal)
}

const fn is_a_member_function(kind: Option<u16>) -> bool {
    matches!(
        kind,
        Some(syntax::METHOD_DECLARATION | syntax::GET_ACCESSOR | syntax::SET_ACCESSOR)
    )
}

const fn is_grouping(kind: u16) -> bool {
    matches!(
        kind,
        syntax::PARENTHESIZED_EXPRESSION | syntax::NON_NULL_EXPRESSION
    )
}

/// Another type for one value. A call through one keeps its receiver.
const fn is_an_assertion(kind: u16) -> bool {
    matches!(
        kind,
        syntax::AS_EXPRESSION
            | syntax::SATISFIES_EXPRESSION
            | syntax::TYPE_ASSERTION_EXPRESSION
            | syntax::EXPRESSION_WITH_TYPE_ARGUMENTS
    )
}

/// What a caller outside the program can name, or a module's namespace.
fn named_from_outside(
    snapshot: &LoweringSnapshot<'_>,
    probe: &FuncBuilder,
    exported: &FxHashSet<SymbolId>,
) -> FxHashSet<SymbolId> {
    let mut named = closed_calls::namespace_exports(probe, exported);
    let entries = module_exports::entry_modules(snapshot);
    for (module, _) in snapshot.modules.iter().zip(entries).filter(|(_, at)| *at) {
        let exports = module.exports.iter();
        named.extend(exports.map(|(_, symbol)| walk::denoted(snapshot, *symbol)));
    }
    named
}

impl Search<'_> {
    fn hold(&mut self, declaration: NodeId, literal: NodeId, outside: &FxHashSet<SymbolId>) {
        let probe = &self.probe;
        let Some(name) = probe.name_node(declaration) else {
            return;
        };
        let Some(symbol) = self.sole_symbol(name, declaration) else {
            return;
        };
        if outside.contains(&symbol) || probe.node(declaration).native.is_some() {
            return;
        }
        let mut items = Vec::new();
        let Some(slots) = self.slots(name, literal, &mut items) else {
            return;
        };
        let held = Named::Literal(self.held.len());
        self.held.push(Held { literal, slots });
        for item in items {
            self.admit(item);
        }
        self.name(name, symbol, held);
    }

    /// The symbol `name` declares, where `declaration` is all that declares it:
    /// a second `var`, a namespace or a class of the same name has others.
    fn sole_symbol(&self, name: NodeId, declaration: NodeId) -> Option<SymbolId> {
        let symbol = walk::denoted(self.probe.snapshot, self.probe.node(name).symbol?);
        let record = self.probe.snapshot.symbols.get(symbol.0 as usize)?;
        (record.declarations.as_slice() == [declaration] && record.declaration_sites.len() == 1)
            .then_some(symbol)
    }

    /// The literal's members by name, or nothing where a member's name or
    /// function is not the one written: a spread can replace a method, a
    /// prototype can add one, and a key no constant decides can be any of them.
    fn slots(
        &self,
        name: NodeId,
        literal: NodeId,
        items: &mut Vec<NodeId>,
    ) -> Option<FxHashMap<String, Slot>> {
        let probe = &self.probe;
        let mut slots = FxHashMap::default();
        for member in probe.children(literal) {
            let kind = probe.kind_of(member)?;
            let function = is_a_member_function(Some(kind));
            if !function
                && !matches!(
                    kind,
                    syntax::PROPERTY_ASSIGNMENT | syntax::SHORTHAND_PROPERTY_ASSIGNMENT
                )
            {
                return None;
            }
            let key = probe.member_key(member)?.public_name()?.to_owned();
            if key == "__proto__" || function && !self.declares_its_own_type(name, member, &key) {
                return None;
            }
            let item = self.items.len() + items.len();
            let slot = match kind {
                syntax::METHOD_DECLARATION => Slot::Method(item),
                syntax::GET_ACCESSOR | syntax::SET_ACCESSOR => Slot::Accessor(vec![item]),
                _ if self.is_an_own_function(member) => Slot::Function,
                _ => Slot::Data,
            };
            if function {
                items.push(member);
            }
            match (slots.remove(&key), slot) {
                (None, slot) => slots.insert(key, slot),
                (Some(Slot::Accessor(mut pair)), Slot::Accessor(other)) => {
                    pair.extend(other);
                    slots.insert(key, Slot::Accessor(pair))
                }
                // Two members of one name: the later one replaced the other.
                _ => return None,
            };
        }
        Some(slots)
    }

    /// Whether the binding's type is the literal's own, with `member` a method
    /// or accessor of it: a declared type (`@type` in JavaScript) can make the
    /// member a field, and gives other values the same members.
    fn declares_its_own_type(&self, name: NodeId, member: NodeId, key: &str) -> bool {
        let snapshot = self.probe.snapshot;
        let Some(TypeKind::Object { properties }) = snapshot
            .node_types
            .get(&name)
            .and_then(|ty| snapshot.types.get(ty.0 as usize))
            .map(|record| &record.kind)
        else {
            return false;
        };
        let literal = walk::parent(snapshot, member);
        properties.iter().any(|property| {
            property.name.is_name(key)
                && !matches!(property.kind, MemberKind::Field)
                && property.declaration.is_some_and(|declared| {
                    declared == member || walk::parent(snapshot, declared) == literal
                })
        })
    }

    fn is_an_own_function(&self, member: NodeId) -> bool {
        let probe = &self.probe;
        probe.kind_of(member) == Some(syntax::PROPERTY_ASSIGNMENT)
            && probe.children(member).last().is_some_and(|value| {
                matches!(
                    probe.kind_of(probe.through_parentheses(*value)),
                    Some(syntax::ARROW_FUNCTION | syntax::FUNCTION_EXPRESSION)
                )
            })
    }

    /// The top-level functions only this file's own source can name.
    fn collect_functions(&mut self, exported: &FxHashSet<SymbolId>) {
        let snapshot = self.probe.snapshot;
        for (at, node) in (0..=u32::MAX).map(NodeId).zip(&snapshot.nodes) {
            if node.kind != NodeKind::Syntax(syntax::FUNCTION_DECLARATION)
                || node.native.is_some()
                || node.modifiers.contains(DeclarationModifiers::EXPORT)
                || self
                    .probe
                    .syntactic_parent(at)
                    .and_then(|parent| self.probe.kind_of(parent))
                    != Some(syntax::SOURCE_FILE)
                || !self.probe.has_a_body(at)
            {
                continue;
            }
            let Some(name) = self.probe.name_node(at) else {
                continue;
            };
            if let Some(symbol) = self.sole_symbol(name, at)
                && !exported.contains(&symbol)
            {
                let item = self.admit(at);
                self.name(name, symbol, Named::Function(item));
            }
        }
    }

    fn admit(&mut self, declaration: NodeId) -> Item {
        let item = self.items.len();
        self.items.push(declaration);
        self.mentioned.push(Vec::new());
        let mut pending: Vec<NodeId> = self
            .probe
            .children(declaration)
            .into_iter()
            .filter(|child| self.probe.kind_of(*child) != Some(syntax::COMPUTED_PROPERTY_NAME))
            .collect();
        while let Some(node) = pending.pop() {
            self.owners.insert(node, item);
            pending.extend(self.probe.children(node));
        }
        item
    }

    fn name(&mut self, at: NodeId, symbol: SymbolId, named: Named) {
        self.symbols.insert(symbol, named);
        if let Some(text) = self.text(at) {
            self.spelled.entry(text.to_owned()).or_default().push(named);
        }
    }

    fn text(&self, at: NodeId) -> Option<&str> {
        self.probe.snapshot.nodes[at.0 as usize]
            .text
            .as_ref()?
            .as_utf8()
    }

    fn collect_mentions(&mut self) {
        let snapshot = self.probe.snapshot;
        for (at, node) in (0..=u32::MAX).map(NodeId).zip(&snapshot.nodes) {
            match node.kind {
                NodeKind::Syntax(syntax::IDENTIFIER) => match node.symbol {
                    Some(symbol) => {
                        let named = self.symbols.get(&walk::denoted(snapshot, symbol)).copied();
                        if let Some(named) = named {
                            self.mention(at, named);
                        }
                    }
                    None => self.mention_by_spelling(at),
                },
                // `globalThis["Helpers"]`, for a script's own global.
                NodeKind::Syntax(syntax::STRING_LITERAL)
                    if self
                        .probe
                        .syntactic_parent(at)
                        .and_then(|parent| self.probe.kind_of(parent))
                        == Some(syntax::ELEMENT_ACCESS_EXPRESSION) =>
                {
                    self.mention_by_spelling(at);
                }
                _ => {}
            }
        }
        for held in 0..self.held.len() {
            for receiver in self.receivers_in(self.held[held].literal) {
                // A syntax error, which only the method's body reports.
                if self.is_a_super_call(receiver)
                    && let Some(&member) = self.owners.get(&receiver)
                {
                    self.roots.push(member);
                }
                self.mention(receiver, Named::Literal(held));
            }
        }
        // A call the checker resolved to a candidate, however it is written.
        let items: FxHashMap<NodeId, Item> = self
            .items
            .iter()
            .enumerate()
            .map(|(item, declaration)| (*declaration, item))
            .collect();
        for (&call, target) in &snapshot.call_targets {
            if let Some(&item) = target.callee.and_then(|callee| items.get(&callee)) {
                self.reach(call, item);
            }
        }
    }

    fn is_a_super_call(&self, at: NodeId) -> bool {
        let probe = &self.probe;
        probe.kind_of(at) == Some(syntax::SUPER_KEYWORD)
            && probe
                .syntactic_parent(at)
                .and_then(|call| probe.call_site(call))
                .is_some_and(|site| site.callee == at)
    }

    fn mention_by_spelling(&mut self, at: NodeId) {
        let named = self
            .text(at)
            .and_then(|text| self.spelled.get(text))
            .cloned()
            .unwrap_or_default();
        for named in named {
            match named {
                Named::Literal(held) => self.escape(at, held),
                Named::Function(item) => self.reach(at, item),
            }
        }
    }

    /// What one mention reaches, by the allow-list of the module's header.
    fn mention(&mut self, at: NodeId, named: Named) {
        let probe = &self.probe;
        let used = self.outermost(at, is_grouping);
        let parent = probe.syntactic_parent(used);
        // An import's own spelling, or a type: neither has the value. An
        // expression with type arguments does (`const f = helper<number>`).
        if parent
            .and_then(|parent| probe.kind_of(parent))
            .is_some_and(|kind| {
                syntax::is_type_node(kind) && kind != syntax::EXPRESSION_WITH_TYPE_ARGUMENTS
                    || matches!(
                        kind,
                        syntax::QUALIFIED_NAME | syntax::IMPORT_SPECIFIER | syntax::IMPORT_CLAUSE
                    )
            })
        {
            return;
        }
        // The first identifier of `const { bad } = Helpers` is not its name.
        let declares = parent.is_some_and(|parent| match probe.kind_of(parent) {
            Some(syntax::VARIABLE_DECLARATION) => probe.children(parent).first() == Some(&at),
            Some(syntax::FUNCTION_DECLARATION) => probe.name_node(parent) == Some(at),
            _ => false,
        });
        if declares {
            return;
        }
        match named {
            Named::Function(item) => self.reach(at, item),
            Named::Literal(held) => match parent.and_then(|access| self.uses(held, used, access)) {
                Some(items) => {
                    for item in items {
                        self.reach(at, item);
                    }
                }
                None => self.escape(at, held),
            },
        }
    }

    /// The members `access` uses, where it is a use that keeps the object held:
    /// `None` is every other parent a mention can have.
    fn uses(&self, held: usize, receiver: NodeId, access: NodeId) -> Option<Vec<Item>> {
        let probe = &self.probe;
        let (object, key) = probe.member_access(access)?;
        if object != receiver {
            return None;
        }
        let written = probe.writes_value_at(access);
        let used = self.outermost(access, |kind| is_grouping(kind) || is_an_assertion(kind));
        let parent = probe.syntactic_parent(used)?;
        // The callee receives the object, so it has to be the literal's own.
        let called = match probe.kind_of(parent) {
            Some(syntax::DELETE_EXPRESSION) => return None,
            Some(syntax::DECORATOR) => true,
            _ => probe
                .call_site(parent)
                .is_some_and(|site| site.callee == used),
        };
        match self.held[held].slots.get(&key)? {
            Slot::Method(item) => (!written).then(|| vec![*item]),
            Slot::Accessor(items) => (!called).then(|| items.clone()),
            Slot::Function => (!written).then(Vec::new),
            Slot::Data => (!called).then(Vec::new),
        }
    }

    /// `node` with what `wraps` it and gives the same value.
    fn outermost(&self, mut node: NodeId, wraps: impl Fn(u16) -> bool) -> NodeId {
        while let Some(parent) = self.probe.syntactic_parent(node)
            && self.probe.kind_of(parent).is_some_and(&wraps)
        {
            node = parent;
        }
        node
    }

    /// Every `this` and `super` whose receiver is the literal, when one of its
    /// functions is called through it.
    fn receivers_in(&self, literal: NodeId) -> Vec<NodeId> {
        let probe = &self.probe;
        let mut pending = Vec::new();
        for member in probe.children(literal) {
            if is_a_member_function(probe.kind_of(member)) {
                pending.extend(self.evaluated_inside(member));
            } else if let Some(value) = probe.children(member).last().copied() {
                let value = probe.through_parentheses(value);
                if probe.kind_of(value) == Some(syntax::FUNCTION_EXPRESSION) {
                    pending.extend(self.evaluated_inside(value));
                }
            }
        }
        let mut receivers = Vec::new();
        while let Some(node) = pending.pop() {
            let Some(kind) = probe.kind_of(node) else {
                continue;
            };
            if uses_the_receiver(kind) {
                receivers.push(node);
            } else if declares_a_class(kind) {
                // Its heritage, and each member's key and decorators, are
                // evaluated where the class is; the rest has its own `this`.
                for child in probe.children(node) {
                    if probe.kind_of(child) == Some(syntax::HERITAGE_CLAUSE) {
                        pending.push(child);
                    } else {
                        pending.extend(self.evaluated_outside(child));
                    }
                }
            } else if binds_its_own_this(kind) {
                pending.extend(self.evaluated_outside(node));
            } else {
                pending.extend(probe.children(node));
            }
        }
        receivers
    }

    fn evaluated_inside(&self, function: NodeId) -> Vec<NodeId> {
        let mut children = self.probe.children(function);
        children.retain(|child| self.probe.kind_of(*child) != Some(syntax::COMPUTED_PROPERTY_NAME));
        children
    }

    fn evaluated_outside(&self, member: NodeId) -> Vec<NodeId> {
        let mut children = self.probe.children(member);
        children.retain(|child| {
            matches!(
                self.probe.kind_of(*child),
                Some(syntax::COMPUTED_PROPERTY_NAME | syntax::DECORATOR)
            )
        });
        children
    }

    fn escape(&mut self, at: NodeId, held: usize) {
        let items: Vec<Item> = self.held[held]
            .slots
            .values()
            .flat_map(|slot| match slot {
                Slot::Method(item) => std::slice::from_ref(item),
                Slot::Accessor(items) => items.as_slice(),
                Slot::Function | Slot::Data => &[],
            })
            .copied()
            .collect();
        for item in items {
            self.reach(at, item);
        }
    }

    fn reach(&mut self, at: NodeId, item: Item) {
        match self.owners.get(&at) {
            Some(&owner) => self.mentioned[owner].push(item),
            None => self.roots.push(item),
        }
    }

    fn unreached(self) -> FxHashSet<NodeId> {
        let mut live = vec![false; self.items.len()];
        self.follow(&mut live, self.roots.clone());
        // A function no cut member leads to is one the program never uses, or
        // one only such functions do: reached, by the rule for functions. A
        // chain from a cut member holds only cut code, so once is enough.
        let mut led_to = vec![false; self.items.len()];
        let is_a_function = |item: &Item| {
            self.probe.kind_of(self.items[*item]) == Some(syntax::FUNCTION_DECLARATION)
        };
        let members = (0..self.items.len()).filter(|item| !live[*item] && !is_a_function(item));
        self.follow(&mut led_to, members.collect());
        let unused = (0..self.items.len()).filter(|item| !live[*item] && !led_to[*item]);
        let unused = unused.collect();
        self.follow(&mut live, unused);
        self.items
            .iter()
            .zip(live)
            .filter_map(|(declaration, live)| (!live).then_some(*declaration))
            .collect()
    }

    fn follow(&self, reached: &mut [bool], mut pending: Vec<Item>) {
        while let Some(item) = pending.pop() {
            if !std::mem::replace(&mut reached[item], true) {
                pending.extend(&self.mentioned[item]);
            }
        }
    }
}

/// Take the code of each cut declaration out of `snapshot`. Its name, its
/// parameters' types and a computed key stay: the key is evaluated with the
/// literal, and the name is what a missed route is refused by.
pub(super) fn remove(snapshot: &mut SemanticSnapshot, cut: &FxHashSet<NodeId>) {
    for &declaration in cut {
        for child in walk::children(snapshot, declaration) {
            match probe_kind(snapshot, child) {
                Some(syntax::BLOCK) => empty(snapshot, child),
                Some(syntax::PARAMETER) => {
                    let parts = walk::children(snapshot, child);
                    let Some(&name) = parts
                        .iter()
                        .find(|part| is_a_binding(probe_kind(snapshot, **part)))
                    else {
                        continue;
                    };
                    empty(snapshot, name);
                    let default =
                        declaration_initializer(&parts, name, |at| probe_kind(snapshot, at));
                    if let Some(default) = default.filter(|at| {
                        !matches!(
                            probe_kind(snapshot, *at),
                            Some(syntax::DOT_DOT_DOT_TOKEN | syntax::QUESTION_TOKEN)
                        )
                    }) {
                        empty(snapshot, default);
                        erase(snapshot, default);
                    }
                }
                _ => {}
            }
        }
    }
}

const fn is_a_binding(kind: Option<u16>) -> bool {
    matches!(
        kind,
        Some(syntax::IDENTIFIER | syntax::OBJECT_BINDING_PATTERN | syntax::ARRAY_BINDING_PATTERN)
    )
}

fn empty(snapshot: &mut SemanticSnapshot, root: NodeId) {
    let mut pending = std::mem::take(&mut snapshot.nodes[root.0 as usize].children);
    while let Some(node) = pending.pop() {
        pending.extend(std::mem::take(
            &mut snapshot.nodes[node.0 as usize].children,
        ));
        erase(snapshot, node);
    }
}

/// Make a node no construct at all, with none of the checker's answers.
fn erase(snapshot: &mut SemanticSnapshot, at: NodeId) {
    let node = &mut snapshot.nodes[at.0 as usize];
    node.kind = NodeKind::List;
    node.data = NodeData::ListLength(0);
    node.symbol = None;
    node.flags = 0;
    node.modifiers = DeclarationModifiers::default();
    node.native = None;
    node.text = None;
    snapshot.node_types.remove(&at);
    snapshot.call_targets.remove(&at);
    snapshot.source_builtin_calls.remove(&at);
    snapshot.constants.remove(&at);
    snapshot.declared_signatures.remove(&at);
    snapshot.ambient_values.remove(&at);
    snapshot.ambient_members.remove(&at);
}

impl FuncBuilder<'_> {
    /// Refuse to make a function of a declaration [`remove`] emptied.
    pub(super) fn has_its_code(&self, declaration: NodeId) -> Result<(), Diagnostic> {
        if self.snapshot.unreached.contains(&declaration) {
            return Err(self.unsupported(
                declaration,
                "a use of a function this compiler left out because nothing seemed to reach it",
            ));
        }
        Ok(())
    }
}

/// Keep a cut member's name, and say whether `member` is one.
pub(super) fn note_member(
    (snapshot, shared): (&LoweringSnapshot<'_>, &Shared),
    foreign: &crate::hir::runtime::ForeignTable,
    lowered: &mut Lowered,
    (owner, member): (NodeId, NodeId),
    instance: TypeId,
) -> bool {
    if !snapshot.unreached.contains(&member) {
        return false;
    }
    let mut builder = shared.builder(snapshot, foreign, Copy::default());
    if let Ok((_, name)) = builder.emitted_member_name(owner, member, Some(instance)) {
        note(lowered, member, name);
    }
    true
}

/// As [`note_member`], for a function declaration.
pub(super) fn note_function(
    (snapshot, shared): (&LoweringSnapshot<'_>, &Shared),
    foreign: &crate::hir::runtime::ForeignTable,
    lowered: &mut Lowered,
    function: NodeId,
) -> bool {
    if !snapshot.unreached.contains(&function) {
        return false;
    }
    let builder = shared.builder(snapshot, foreign, Copy::default());
    if let Some(name) = builder.emitted_function_name(function) {
        note(lowered, function, name);
    }
    true
}

fn note(lowered: &mut Lowered, declaration: NodeId, name: String) {
    // By node too, which is how the conservation law asks (`unaccounted`).
    lowered.refused_at.insert(declaration);
    for name in [format!("{name}{RAISING_SUFFIX}"), name] {
        lowered
            .program
            .uncompiled
            .push(crate::hir::Uncompiled::explanation(name, REASON.to_owned()));
    }
}
