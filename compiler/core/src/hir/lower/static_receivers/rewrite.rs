//! Writes what [`analysis`](super::analysis) settled into the snapshot.

use std::collections::BTreeMap;

use nts_semantic_schema::{
    CallTarget, DeclarationModifiers, NodeData, NodeRecord, PropertyKey, SemanticSnapshot,
    SymbolId, TypeId, TypeKind, TypeRecord, children::properties, walk,
};
use rustc_hash::{FxHashMap, FxHashSet};

use super::super::{NodeId, NodeKind, declares_a_class, is_static_member, syntax};
use super::analysis::{Access, Act, Analysis, Dispatch, Kind, Site, Target};
use super::{Asked, InheritedSlot, StaticReceivers, constructor_type};

/// How many nodes the arms of one test may add. Each class past the first
/// repeats the arguments, so nested sites multiply.
const ARM_BUDGET: usize = 4_000;

pub(super) fn apply(
    snapshot: &SemanticSnapshot,
    analysis: &Analysis<'_, '_>,
) -> Option<(SemanticSnapshot, StaticReceivers)> {
    let mut rewriter = Rewriter {
        analysis,
        out: snapshot.clone(),
        plan: StaticReceivers {
            source_nodes: Some(snapshot.nodes.len()),
            ..StaticReceivers::default()
        },
        sites: analysis.sites.clone(),
        shadows: BTreeMap::new(),
        copies: BTreeMap::new(),
        changed: false,
    };
    for &(at, act, reason) in &analysis.refusals {
        rewriter.refuse(at, act, reason);
    }
    rewriter.make_slots();
    rewriter.expand_dispatches();
    rewriter.make_copies();
    rewriter.bind_sites();
    let changed = rewriter.changed || !rewriter.plan.is_empty();
    changed.then_some((rewriter.out, rewriter.plan))
}

/// One member's copy for a class: its symbol, and each declaration's.
struct MemberCopy {
    symbol: SymbolId,
    declarations: FxHashMap<NodeId, NodeId>,
}

struct Rewriter<'a, 'b, 'c> {
    analysis: &'a Analysis<'b, 'c>,
    out: SemanticSnapshot,
    plan: StaticReceivers,
    /// Every site, those the copies and arms add included.
    sites: BTreeMap<NodeId, Site>,
    shadows: BTreeMap<(NodeId, SymbolId), SymbolId>,
    copies: BTreeMap<(SymbolId, NodeId), MemberCopy>,
    changed: bool,
}

impl Rewriter<'_, '_, '_> {
    fn node(&self, id: NodeId) -> &NodeRecord {
        &self.out.nodes[id.0 as usize]
    }

    fn kind(&self, id: NodeId) -> Option<u16> {
        walk::kind_of(&self.out, id)
    }

    /// Refuse the access at `at` and what performs `act` on it, whichever of
    /// the two is lowered first.
    fn refuse(&mut self, at: NodeId, act: Act, reason: &str) {
        for at in [at, self.expression_of(at, act)] {
            self.plan.refusals.insert(at, reason.to_owned());
        }
    }

    fn push_node(&mut self, node: NodeRecord) -> NodeId {
        let id = NodeId(u32::try_from(self.out.nodes.len()).unwrap_or(u32::MAX));
        self.out.nodes.push(node);
        id
    }

    fn push_symbol(&mut self, record: nts_semantic_schema::SymbolRecord) -> SymbolId {
        let id = SymbolId(u32::try_from(self.out.symbols.len()).unwrap_or(u32::MAX));
        self.out.symbols.push(record);
        id
    }

    /// A node of `kind` with `children`, at `at`'s place in the source.
    fn make(&mut self, kind: u16, at: NodeId, children: Vec<NodeId>) -> NodeId {
        let data = if children.is_empty() {
            NodeData::Flags { small: 0 }
        } else {
            every_child_of(kind)
        };
        let id = self.push_node(NodeRecord {
            kind: NodeKind::Syntax(kind),
            origin: self.node(at).origin.clone(),
            parent: None,
            children: Vec::new(),
            symbol: None,
            flags: 0,
            modifiers: DeclarationModifiers::default(),
            native: None,
            data,
            text: None,
        });
        self.adopt(id, children);
        id
    }

    fn adopt(&mut self, parent: NodeId, children: Vec<NodeId>) {
        for child in &children {
            self.out.nodes[child.0 as usize].parent = Some(parent);
        }
        self.out.nodes[parent.0 as usize].children = children;
    }

    fn wrapped(&self, id: NodeId) -> NodeId {
        let mut at = id;
        while let Some(parent) = walk::parent(&self.out, at)
            && matches!(
                self.kind(parent),
                Some(
                    syntax::PARENTHESIZED_EXPRESSION
                        | syntax::AS_EXPRESSION
                        | syntax::NON_NULL_EXPRESSION
                        | syntax::SATISFIES_EXPRESSION
                )
            )
        {
            at = parent;
        }
        at
    }

    /// The call whose callee is the access at `id`.
    fn call_of(&self, id: NodeId) -> Option<NodeId> {
        let value = self.wrapped(id);
        walk::parent(&self.out, value).filter(|&call| {
            super::super::call_site::CallSite::from_snapshot(&self.out, call)
                .is_some_and(|site| site.callee == value)
        })
    }

    /// The expression that performs `act` on the access: the call, the
    /// assignment or step, or the access itself.
    fn expression_of(&self, access: NodeId, act: Act) -> NodeId {
        match act {
            Act::Read => access,
            Act::Call => self.call_of(access).unwrap_or(access),
            Act::Write => walk::parent(&self.out, self.wrapped(access))
                .filter(|&parent| match self.kind(parent) {
                    Some(syntax::PREFIX_UNARY_EXPRESSION | syntax::POSTFIX_UNARY_EXPRESSION) => {
                        true
                    }
                    Some(syntax::BINARY_EXPRESSION) => {
                        walk::children(&self.out, parent).first() == Some(&self.wrapped(access))
                    }
                    _ => false,
                })
                .unwrap_or(access),
        }
    }

    fn subtree(&self, root: NodeId) -> Vec<NodeId> {
        let mut nodes = vec![root];
        let mut at = 0;
        while at < nodes.len() {
            nodes.extend(self.node(nodes[at]).children.iter().copied());
            at += 1;
        }
        nodes
    }

    /// A second copy of the syntax at `root`, with the checker's answers and
    /// this pass's. What the syntax declares, the copy declares again.
    fn copy(&mut self, root: NodeId, parent: Option<NodeId>) -> FxHashMap<NodeId, NodeId> {
        let nodes = self.subtree(root);
        let first = u32::try_from(self.out.nodes.len()).unwrap_or(u32::MAX);
        let map: FxHashMap<NodeId, NodeId> =
            nodes.iter().copied().zip((first..).map(NodeId)).collect();
        let symbols = self.copy_symbols(&nodes, &map);
        for &old in &nodes {
            let mut node = self.node(old).clone();
            node.parent = if old == root {
                parent
            } else {
                node.parent.map(|parent| map[&parent])
            };
            for child in &mut node.children {
                *child = map[child];
            }
            node.symbol = node
                .symbol
                .map(|symbol| symbols.get(&symbol).copied().unwrap_or(symbol));
            let new = self.push_node(node);
            self.copy_answers(old, new, &map);
        }
        for old in nodes {
            if let Some(names) = self.plan.shared.get(&old) {
                let names = names.iter().map(|name| map[name]).collect();
                self.plan.shared.insert(map[&old], names);
            }
            if let Some(asked) = self.plan.receivers.get(&old).cloned() {
                self.plan.receivers.insert(map[&old], asked);
            }
            if let Some(receiver) = self.plan.places.get(&old) {
                let receiver = map.get(receiver).copied().unwrap_or(*receiver);
                self.plan.places.insert(map[&old], receiver);
            }
        }
        map
    }

    fn copy_symbols(
        &mut self,
        nodes: &[NodeId],
        map: &FxHashMap<NodeId, NodeId>,
    ) -> FxHashMap<SymbolId, SymbolId> {
        let mut named: Vec<SymbolId> = nodes
            .iter()
            .filter_map(|&node| self.node(node).symbol)
            .collect();
        named.sort_unstable();
        named.dedup();
        named.retain(|symbol| {
            let declarations = &self.out.symbols[symbol.0 as usize].declarations;
            // The member copied is named by its receiver, at each site.
            !self.analysis.members.contains_key(symbol)
                && !declarations.is_empty()
                && declarations.iter().all(|at| {
                    // A type parameter is one type wherever it is written.
                    map.contains_key(at) && self.kind(*at) != Some(syntax::TYPE_PARAMETER)
                })
        });
        let mut symbols = FxHashMap::default();
        for symbol in named {
            let mut record = self.out.symbols[symbol.0 as usize].clone();
            for declaration in &mut record.declarations {
                *declaration = map[declaration];
            }
            symbols.insert(symbol, self.push_symbol(record));
        }
        for &new in symbols.values() {
            let record = &mut self.out.symbols[new.0 as usize];
            for link in [&mut record.owner, &mut record.aliased] {
                *link = link.map(|symbol| symbols.get(&symbol).copied().unwrap_or(symbol));
            }
        }
        symbols
    }

    fn copy_answers(&mut self, old: NodeId, new: NodeId, map: &FxHashMap<NodeId, NodeId>) {
        let out = &mut self.out;
        if let Some(ty) = out.node_types.get(&old).copied() {
            out.node_types.insert(new, ty);
        }
        if let Some(mut target) = out.call_targets.get(&old).copied() {
            // What a call of a static member runs is settled at its site.
            target.callee = target.callee.map(|callee| {
                map.get(&callee)
                    .copied()
                    .filter(|_| !is_static_member(out, callee))
                    .unwrap_or(callee)
            });
            out.call_targets.insert(new, target);
        }
        if let Some(call) = out.source_builtin_calls.get(&old).copied() {
            out.source_builtin_calls.insert(new, call);
        }
        if let Some(value) = out.constants.get(&old).cloned() {
            out.constants.insert(new, value);
        }
        if let Some(signature) = out.declared_signatures.get(&old).copied() {
            out.declared_signatures.insert(new, signature);
        }
        if let Some(value) = out.ambient_values.get(&old).cloned() {
            out.ambient_values.insert(new, value);
        }
        if let Some(member) = out.ambient_members.get(&old).copied() {
            out.ambient_members.insert(new, member);
        }
        if let Some(site) = self.sites.get(&old).cloned() {
            self.sites.insert(new, site);
        }
        if let Some(reason) = self.plan.refusals.get(&old).cloned() {
            self.plan.refusals.insert(new, reason);
        }
    }

    /// Make the node at `at` the name of `class`.
    fn name_class(&mut self, at: NodeId, class: NodeId) {
        let probe = self.analysis.probe;
        let text = probe
            .name_node(class)
            .and_then(|name| probe.node(name).text.clone())
            .or_else(|| probe.class_name(class).map(Into::into));
        let symbol = self.analysis.class_symbol_of(class);
        let node = &mut self.out.nodes[at.0 as usize];
        node.kind = NodeKind::Syntax(syntax::IDENTIFIER);
        node.children.clear();
        node.data = NodeData::Flags { small: 0 };
        node.symbol = symbol;
        node.text = text;
        node.flags = 0;
        if let Some(ty) = constructor_type(probe, class) {
            self.out.node_types.insert(at, ty);
        }
        self.out.constants.remove(&at);
        self.out.ambient_values.remove(&at);
        self.out.ambient_members.remove(&at);
        self.changed = true;
    }

    fn type_of_kind(&mut self, kind: TypeKind) -> TypeId {
        let at = self
            .out
            .types
            .iter()
            .position(|record| record.kind == kind)
            .unwrap_or_else(|| {
                self.out.types.push(TypeRecord { kind, symbol: None });
                self.out.types.len() - 1
            });
        TypeId(u32::try_from(at).unwrap_or(u32::MAX))
    }

    /// A symbol, and so storage of its own, for each inherited field a write
    /// gives a class its own of.
    fn make_slots(&mut self) {
        for &(class, field) in &self.analysis.shadows {
            let record = self.out.symbols[field.0 as usize].clone();
            let own = self.push_symbol(record);
            self.shadows.insert((class, field), own);
        }
        let slots: Vec<_> = self
            .analysis
            .shadows
            .iter()
            .map(|&(class, field)| (class, field, None))
            .chain(self.analysis.early.iter().map(|&(class, field)| {
                let definition = self.analysis.members[&field]
                    .declarations
                    .iter()
                    .copied()
                    .find(|&at| self.kind(at) == Some(syntax::PROPERTY_DECLARATION));
                (class, field, definition)
            }))
            .collect();
        // A base's slot is made before the slots that read through it.
        let depth = |class: NodeId| self.analysis.depth(class);
        let mut slots = slots;
        slots.sort_by_key(|&(class, field, _)| (depth(class), class, field));
        for (class, field, definition) in slots {
            let Some(base) = self.analysis.slot_above(class, field) else {
                continue;
            };
            let base = self.slot_symbol(base);
            let own = self.shadows.get(&(class, field)).copied().unwrap_or(field);
            self.plan.slots.push(InheritedSlot {
                class,
                key: self.out.symbols[field.0 as usize].name.clone(),
                own,
                base,
                definition,
            });
        }
    }

    fn slot_symbol(&self, target: Target) -> SymbolId {
        match target {
            Target::Slot { class, field } => {
                self.shadows.get(&(class, field)).copied().unwrap_or(field)
            }
            Target::Code { member, .. } => member,
            Target::Foreign | Target::Unknown => {
                unreachable!("a slot is read off a field's target")
            }
        }
    }

    /// Innermost first, so that an arm repeats arguments already bound. In one
    /// optional chain the last link comes first: an earlier one is then in
    /// its receiver, which no arm repeats.
    fn expand_dispatches(&mut self) {
        let depth = |rewriter: &Self, at: NodeId| {
            std::iter::successors(Some(at), |&at| rewriter.node(at).parent).count()
        };
        let mut order: Vec<_> = self
            .analysis
            .dispatches
            .iter()
            .enumerate()
            .map(|(index, dispatch)| {
                let expression = self.expression_of(dispatch.access, dispatch.site.act);
                let whole = self.chain_around(expression);
                (
                    std::cmp::Reverse(depth(self, whole)),
                    depth(self, dispatch.access),
                    index,
                )
            })
            .collect();
        order.sort_unstable();
        // An expansion moves the expression it replaces, and a later one may
        // name the access that was there.
        let mut moved = FxHashMap::default();
        for (_, _, index) in order {
            let dispatch = &self.analysis.dispatches[index];
            let access = moved
                .get(&dispatch.access)
                .copied()
                .unwrap_or(dispatch.access);
            if let Err(reason) = self.expand(access, dispatch, &mut moved) {
                self.refuse(access, dispatch.site.act, reason);
            }
        }
    }

    fn expand(
        &mut self,
        access: NodeId,
        dispatch: &Dispatch,
        moved: &mut FxHashMap<NodeId, NodeId>,
    ) -> Result<(), &'static str> {
        let act = dispatch.site.act;
        let (kept, tested) = dispatch.arms.split_last().ok_or("no class")?;
        let one = tested.is_empty();
        let receiver = self.node(access).children[0];
        if act == Act::Write && one {
            self.write_through_the_one_class(access, dispatch, kept.1[0]);
            return Ok(());
        }
        let written = self.expression_of(access, act);
        if act == Act::Write && written == access {
            return Err(
                "a static field of a class held in a value, as the target of a destructuring or a loop",
            );
        }
        let expression = self.chain_around(written);
        if !one {
            self.can_repeat(expression, dispatch.arms.len())?;
        }
        let skips = self.skips_its_chain(access, dispatch.receiver)?;
        // The replaced expression moves to a node of its own, and the choice
        // takes its place.
        let last = self.push_node(self.node(expression).clone());
        self.adopt(last, self.node(expression).children.clone());
        self.copy_answers(expression, last, &FxHashMap::default());
        self.sites.remove(&expression);
        moved.insert(expression, last);
        let access = if expression == access { last } else { access };
        self.leave_the_chain(access, last);
        let &[before_the_dot, key] = &self.node(access).children[..] else {
            return Err(
                "a static member of a class held in a value, written in an unexpected shape",
            );
        };
        // The checker names no member in `c?.["m"]` where `c` may be absent.
        self.out.nodes[key.0 as usize]
            .symbol
            .get_or_insert(dispatch.site.named);
        let mut arms = Vec::with_capacity(tested.len());
        for (_, classes) in tested {
            let map = self.copy(last, None);
            self.name_class(map[&before_the_dot], classes[0]);
            self.sites
                .insert(map[&access], site_through(classes[0], &dispatch.site));
            arms.push(map[&last]);
        }
        // The first test evaluates the receiver, the others compare the same
        // value, and no arm evaluates it.
        let asked = match act {
            _ if skips => Asked::Nothing,
            Act::Write => {
                self.plan.places.insert(access, receiver);
                Asked::AtThePlace(dispatch.site.spelling())
            }
            Act::Read | Act::Call => Asked::Now(dispatch.site.spelling()),
        };
        self.plan.receivers.insert(receiver, asked);
        let mut shared = Vec::new();
        let name = if dispatch.nameable {
            let name = self.push_node(self.node(receiver).clone());
            self.name_class(name, kept.1[0]);
            name
        } else {
            self.same_value(receiver, &mut shared)
        };
        self.out.nodes[access.0 as usize].children[0] = name;
        self.out.nodes[name.0 as usize].parent = Some(access);
        if !dispatch.keeps_the_site {
            self.sites
                .insert(access, site_through(kept.1[0], &dispatch.site));
        }
        let tests: usize = tested.iter().map(|(_, classes)| classes.len()).sum();
        let mut test_receivers = Vec::with_capacity(tests);
        for at in 0..tests {
            test_receivers.push(if at == 0 && !skips {
                receiver
            } else {
                self.same_value(receiver, &mut shared)
            });
        }
        let chosen = if one {
            last
        } else {
            self.choose(last, tested, arms, test_receivers)
        };
        if skips {
            self.skip_where_absent(expression, receiver, chosen);
        } else if one {
            // Nothing to test, and the receiver still runs first.
            let comma = self.make(syntax::COMMA_TOKEN, last, Vec::new());
            self.replace(
                expression,
                syntax::BINARY_EXPRESSION,
                vec![receiver, comma, last],
            );
        } else {
            let parts = self.node(chosen).children.clone();
            self.replace(expression, syntax::CONDITIONAL_EXPRESSION, parts);
        }
        if !shared.is_empty() {
            self.plan.shared.insert(receiver, shared);
        }
        Ok(())
    }

    /// A store that only `class` can be the receiver of. The place evaluates
    /// that receiver, so the expression stays where it is.
    fn write_through_the_one_class(&mut self, access: NodeId, dispatch: &Dispatch, class: NodeId) {
        let receiver = self.node(access).children[0];
        self.plan
            .receivers
            .insert(receiver, Asked::AtThePlace(dispatch.site.spelling()));
        self.plan.places.insert(access, receiver);
        if !dispatch.keeps_the_site {
            self.sites
                .insert(access, site_through(class, &dispatch.site));
        }
        self.changed = true;
    }

    /// Whether each class can have an arm of its own, repeating `expression`.
    fn can_repeat(&self, expression: NodeId, arms: usize) -> Result<(), &'static str> {
        let within = self.subtree(expression);
        if within.len() * arms > ARM_BUDGET {
            return Err(
                "a static member of a class held in a value, whose call would repeat too much code",
            );
        }
        if within.into_iter().any(|at| {
            self.kind(at).is_some_and(|kind| {
                declares_a_class(kind)
                    || matches!(
                        kind,
                        syntax::METHOD_DECLARATION | syntax::GET_ACCESSOR | syntax::SET_ACCESSOR
                    )
            })
        }) {
            return Err(
                "a static member of a class held in a value, called with an object that has methods",
            );
        }
        Ok(())
    }

    /// A name for the value `receiver` is evaluated to.
    fn same_value(&mut self, receiver: NodeId, shared: &mut Vec<NodeId>) -> NodeId {
        let name = self.make(syntax::IDENTIFIER, receiver, Vec::new());
        if let Some(ty) = self.out.node_types.get(&receiver).copied() {
            self.out.node_types.insert(name, ty);
        }
        shared.push(name);
        name
    }

    fn through_assertions(&self, id: NodeId) -> NodeId {
        walk::through_value_wrappers(&self.out, id).unwrap_or(id)
    }

    fn through_parentheses(&self, id: NodeId) -> NodeId {
        let mut at = id;
        while self.kind(at) == Some(syntax::PARENTHESIZED_EXPRESSION)
            && let Some(&inner) = walk::children(&self.out, at).first()
        {
            at = inner;
        }
        at
    }

    fn is_chained(&self, at: NodeId) -> bool {
        self.node(at).flags & syntax::NODE_FLAGS_OPTIONAL_CHAIN != 0
    }

    /// The `?.` of a link, where it has one of its own.
    fn question_dot(&self, link: NodeId) -> Option<NodeId> {
        walk::children(&self.out, link)
            .into_iter()
            .find(|&child| self.kind(child) == Some(syntax::QUESTION_DOT_TOKEN))
    }

    /// The whole optional chain `expression` is a link of: what one absence in
    /// it skips.
    fn chain_around(&self, expression: NodeId) -> NodeId {
        let mut at = expression;
        while self.is_chained(at)
            && let Some(parent) = walk::parent(&self.out, at)
            && self.is_chained(parent)
            && walk::children(&self.out, parent).first() == Some(&at)
        {
            at = parent;
        }
        at
    }

    /// Whether an absent class before the dot skips the chain the access is
    /// in, by the access's own `?.` or by one in the receiver.
    fn skips_its_chain(&self, access: NodeId, receiver: NodeId) -> Result<bool, &'static str> {
        if !super::super::access::nullable(self.analysis.probe, receiver) {
            return Ok(false);
        }
        let skips = self.question_dot(access).is_some();
        if !skips && !self.is_chained(access) {
            return Ok(false);
        }
        // `o?.c!.m()` throws for no `c` and skips for no `o`, and what
        // `c!?.m()` skips to is in no type the checker gives it.
        let written = self.node(access).children[0];
        let asserted = self.through_assertions(written) != self.through_parentheses(written);
        if asserted {
            return Err(
                "a static member of a class that may be missing, asserted inside an optional chain",
            );
        }
        Ok(true)
    }

    /// Make the links from `access` up to the chain's end `last` plain ones, as
    /// far as the next `?.`: what they are read from is there.
    fn leave_the_chain(&mut self, access: NodeId, last: NodeId) {
        if let Some(token) = self.question_dot(access) {
            let kind = self.kind(access).unwrap_or_default();
            let node = &mut self.out.nodes[access.0 as usize];
            node.children.retain(|&child| child != token);
            node.data = without_the_child(kind, "questionDotToken");
        }
        let mut at = access;
        loop {
            self.out.nodes[at.0 as usize].flags &= !syntax::NODE_FLAGS_OPTIONAL_CHAIN;
            if at == last {
                return;
            }
            let Some(parent) = walk::parent(&self.out, at) else {
                return;
            };
            if !self.is_chained(parent) || self.question_dot(parent).is_some() {
                return;
            }
            // The checker types a link by what the whole chain may be.
            if let Some(&ty) = self.out.node_types.get(&at) {
                let ty = self.present_part(ty);
                self.out.node_types.insert(at, ty);
            }
            at = parent;
        }
    }

    /// `ty` without the `undefined` an earlier `?.` of the chain adds.
    fn present_part(&mut self, ty: TypeId) -> TypeId {
        let kind = |rewriter: &Self, ty: TypeId| {
            rewriter
                .out
                .types
                .get(ty.0 as usize)
                .map(|record| record.kind.clone())
        };
        let Some(TypeKind::Union(members)) = kind(self, ty) else {
            return ty;
        };
        let rest: Vec<_> = members
            .iter()
            .copied()
            .filter(|&member| kind(self, member) != Some(TypeKind::Undefined))
            .collect();
        match rest[..] {
            [] => ty,
            [one] => one,
            _ if rest.len() == members.len() => ty,
            _ => self.type_of_kind(TypeKind::Union(rest)),
        }
    }

    /// `receiver == null ? undefined : present`, written at `expression`.
    fn skip_where_absent(&mut self, expression: NodeId, receiver: NodeId, present: NodeId) {
        let null = self.make(syntax::NULL_KEYWORD, receiver, Vec::new());
        let ty = self.type_of_kind(TypeKind::Null);
        self.out.node_types.insert(null, ty);
        let boolean = self.type_of_kind(TypeKind::Boolean);
        let absent = self.binary(receiver, syntax::EQUALS_EQUALS_TOKEN, null, boolean);
        let zero = self.make(syntax::NUMERIC_LITERAL, receiver, Vec::new());
        self.out.nodes[zero.0 as usize].text = Some("0".into());
        let ty = self.type_of_kind(TypeKind::Number);
        self.out.node_types.insert(zero, ty);
        let nothing = self.make(syntax::VOID_EXPRESSION, receiver, vec![zero]);
        let ty = self.type_of_kind(TypeKind::Undefined);
        self.out.node_types.insert(nothing, ty);
        let parts = self.choice(absent, nothing, present);
        self.replace(expression, syntax::CONDITIONAL_EXPRESSION, parts);
    }

    /// Write an expression of `kind` in the place of the one at `expression`,
    /// which has moved into `parts`.
    fn replace(&mut self, expression: NodeId, kind: u16, parts: Vec<NodeId>) {
        let node = &mut self.out.nodes[expression.0 as usize];
        node.kind = NodeKind::Syntax(kind);
        node.data = every_child_of(kind);
        node.symbol = None;
        node.flags = 0;
        node.text = None;
        self.adopt(expression, parts);
        self.out.call_targets.remove(&expression);
        self.out.source_builtin_calls.remove(&expression);
        self.out.constants.remove(&expression);
        self.out.ambient_members.remove(&expression);
        self.changed = true;
    }

    /// `receiver === K || … ? arm : …`, ending in `last`.
    fn choose(
        &mut self,
        last: NodeId,
        tested: &[(Target, Vec<NodeId>)],
        arms: Vec<NodeId>,
        test_receivers: Vec<NodeId>,
    ) -> NodeId {
        let boolean = self.type_of_kind(TypeKind::Boolean);
        let ty = self.out.node_types.get(&last).copied();
        let mut receivers = test_receivers.into_iter();
        let mut conditions = Vec::with_capacity(tested.len());
        for (_, classes) in tested {
            let mut condition = None;
            for &class in classes {
                let receiver = receivers.next().expect("one receiver for each test");
                let name = self.make(syntax::IDENTIFIER, last, Vec::new());
                self.name_class(name, class);
                let test = self.binary(receiver, syntax::EQUALS_EQUALS_EQUALS_TOKEN, name, boolean);
                condition = Some(match condition {
                    None => test,
                    Some(earlier) => self.binary(earlier, syntax::BAR_BAR_TOKEN, test, boolean),
                });
            }
            conditions.push(condition.expect("an arm has a class"));
        }
        let mut otherwise = last;
        for (condition, arm) in conditions.into_iter().zip(arms).rev() {
            let parts = self.choice(condition, arm, otherwise);
            otherwise = self.make(syntax::CONDITIONAL_EXPRESSION, last, parts);
            if let Some(ty) = ty {
                self.out.node_types.insert(otherwise, ty);
            }
        }
        otherwise
    }

    fn choice(&mut self, condition: NodeId, arm: NodeId, otherwise: NodeId) -> Vec<NodeId> {
        let question = self.make(syntax::QUESTION_TOKEN, otherwise, Vec::new());
        let colon = self.make(syntax::COLON_TOKEN, otherwise, Vec::new());
        vec![condition, question, arm, colon, otherwise]
    }

    fn binary(&mut self, left: NodeId, operator: u16, right: NodeId, ty: TypeId) -> NodeId {
        let operator = self.make(operator, left, Vec::new());
        let id = self.make(syntax::BINARY_EXPRESSION, left, vec![left, operator, right]);
        self.out.node_types.insert(id, ty);
        id
    }

    /// Hang each copy under the class it is for, as a static member of it.
    fn make_copies(&mut self) {
        let mut names: FxHashSet<(NodeId, PropertyKey)> = FxHashSet::default();
        for &(symbol, class) in &self.analysis.copies {
            let member = &self.analysis.members[&symbol];
            if member.uncopyable.is_some() {
                continue;
            }
            let probe = self.analysis.probe;
            let spelling = probe
                .member_key(member.declarations[0])
                .map_or_else(|| "member".to_owned(), |key| key.to_string());
            let owner = probe
                .class_name(member.owner)
                .unwrap_or_else(|| "class".to_owned());
            // `@` is in no TypeScript name, so the copy never takes the place
            // of a member the class declares.
            let mut name = format!("{spelling}@{owner}");
            for ordinal in 2.. {
                if names.insert((class, PropertyKey::Name(name.clone()))) {
                    break;
                }
                name = format!("{spelling}@{owner}{ordinal}");
            }
            let mut record = self.out.symbols[symbol.0 as usize].clone();
            record.name = PropertyKey::Name(name.clone());
            record.owner = self.analysis.class_symbol_of(class);
            let copied = self.push_symbol(record);
            let mut declarations = FxHashMap::default();
            for &declaration in &member.declarations {
                let map = self.copy(declaration, None);
                let new = map[&declaration];
                self.join_class(class, new);
                if let Some(written) = probe.name_node(declaration) {
                    let node = &mut self.out.nodes[map[&written].0 as usize];
                    node.kind = NodeKind::Syntax(syntax::IDENTIFIER);
                    node.children.clear();
                    node.data = NodeData::Flags { small: 0 };
                    node.text = Some(name.clone().into());
                    node.symbol = Some(copied);
                }
                for new in map.values() {
                    if let Some(site) = self.sites.get_mut(new)
                        && site.on_this
                    {
                        site.receiver = class;
                    }
                }
                declarations.insert(declaration, new);
            }
            let mut written: Vec<_> = declarations.values().copied().collect();
            written.sort_unstable();
            self.out.symbols[copied.0 as usize].declarations = written;
            self.copies.insert(
                (symbol, class),
                MemberCopy {
                    symbol: copied,
                    declarations,
                },
            );
            self.changed = true;
        }
    }

    fn join_class(&mut self, class: NodeId, member: NodeId) {
        let list = walk::child(&self.out, class, "members")
            .filter(|&list| self.node(list).kind == NodeKind::List)
            .expect("a class whose members are a list");
        self.out.nodes[member.0 as usize].parent = Some(list);
        let node = &mut self.out.nodes[list.0 as usize];
        node.children.push(member);
        node.data = NodeData::ListLength(u32::try_from(node.children.len()).unwrap_or(u32::MAX));
    }

    /// Name at every site what it runs through its receiver.
    fn bind_sites(&mut self) {
        let sites: Vec<_> = self
            .sites
            .iter()
            .map(|(&at, site)| (at, site.clone()))
            .collect();
        for (at, site) in sites {
            match &site.access {
                Some(access) => {
                    let target = self.analysis.target(&site, site.receiver);
                    self.bind(at, access, target);
                    if site.on_this && target != Target::Unknown {
                        self.name_receiver(at, &site);
                    }
                }
                None => self.bind_receiver(at, &site),
            }
        }
    }

    /// Name the class before the dot of a member access in an arrow, which
    /// then has no receiver to capture.
    fn name_receiver(&mut self, at: NodeId, site: &Site) {
        let class = match site.above {
            None => Some(site.receiver),
            Some(home) => self.analysis.base_of(home),
        };
        let in_an_arrow = std::iter::successors(walk::parent(&self.out, at), |&at| {
            walk::parent(&self.out, at)
        })
        .map_while(|at| {
            self.kind(at)
                .filter(|&kind| !bounds_a_static_receiver(kind))
        })
        .any(|kind| kind == syntax::ARROW_FUNCTION);
        if let Some(class) = class
            && in_an_arrow
            && self.is_nameable(class)
            && !self.is_in_a_taken_method(at)
        {
            let mut keyword = self.node(at).children[0];
            while let Some(&within) = self.node(keyword).children.first() {
                keyword = within;
            }
            self.name_class(keyword, class);
        }
    }

    fn is_nameable(&self, class: NodeId) -> bool {
        let probe = self.analysis.probe;
        probe.kind_of(class) == Some(syntax::CLASS_DECLARATION) && probe.name_node(class).is_some()
    }

    /// Whether `at` is in a method read as a value, which runs with the
    /// receiver of its call and not with the class it was read through.
    fn is_in_a_taken_method(&self, at: NodeId) -> bool {
        self.enclosing_static(at)
            .and_then(|member| self.analysis.static_member(member))
            .is_some_and(|(symbol, _)| self.analysis.taken.contains(&symbol))
    }

    /// `this` where its value is used: the class it is.
    fn bind_receiver(&mut self, at: NodeId, site: &Site) {
        let class = site.receiver;
        if !self.analysis.is_evaluated_once(class)
            || !self.is_nameable(class)
            || self.is_in_a_taken_method(at)
        {
            return;
        }
        let value = self.wrapped(at);
        let construction = walk::parent(&self.out, value).filter(|&parent| {
            super::super::call_site::CallSite::from_snapshot(&self.out, parent)
                .is_some_and(|site| site.construct && site.callee == value)
        });
        if let Some(new) = construction
            && !self.construct(new, class)
        {
            return;
        }
        self.name_class(at, class);
    }

    fn enclosing_static(&self, at: NodeId) -> Option<NodeId> {
        std::iter::successors(walk::parent(&self.out, at), |&at| {
            walk::parent(&self.out, at)
        })
        .find(|&at| self.kind(at).is_some_and(bounds_a_static_receiver))
    }

    /// Resolve `new this(…)` to `class`'s constructor. `false` where the site
    /// does not say enough to.
    fn construct(&mut self, new: NodeId, class: NodeId) -> bool {
        let probe = self.analysis.probe;
        let Some(ty) = constructor_type(probe, class) else {
            return false;
        };
        let TypeKind::Function(signature) = self.out.types[ty.0 as usize].kind else {
            return false;
        };
        let record = &self.out.signatures[signature.0 as usize];
        if !record.type_parameters.is_empty() {
            return false;
        }
        let needed = record
            .parameters
            .iter()
            .filter(|parameter| !parameter.optional && !parameter.rest)
            .count();
        let instance = record.return_type;
        let given = super::super::call_site::CallSite::from_snapshot(&self.out, new)
            .map_or(0, |site| site.arguments_in(&self.out).len());
        if given < needed {
            return false;
        }
        let callee = self.analysis.constructor_of(class);
        self.out.call_targets.insert(
            new,
            CallTarget {
                signature,
                callee,
                declaration: None,
            },
        );
        self.out.node_types.insert(new, instance);
        true
    }

    fn bind(&mut self, at: NodeId, access: &Access, target: Target) {
        let act = access.act;
        match target {
            Target::Unknown => {}
            Target::Foreign => {
                let at = self.expression_of(at, act);
                let stores = self.kind(at) == Some(syntax::BINARY_EXPRESSION)
                    && walk::children(&self.out, at)
                        .get(1)
                        .is_some_and(|&token| self.kind(token) == Some(syntax::EQUALS_TOKEN));
                let message = self.analysis.brand_message(access, stores);
                self.plan.brand_failures.insert(at, message);
            }
            Target::Slot { .. } => {
                let symbol = self.slot_symbol(target);
                if symbol == access.named {
                    return;
                }
                if act == Act::Call && self.analysis.members[&access.member].kind != Kind::Field {
                    self.refuse(at, act, "a static method a subclass declares as a field");
                    return;
                }
                self.name_member(at, access, symbol);
                self.plan.overridden.insert(at);
                if act == Act::Call
                    && let Some(call) = self.call_of(at)
                    && let Some(target) = self.out.call_targets.get_mut(&call)
                {
                    // The base field's own function is not what is held here.
                    target.callee = None;
                    target.declaration = None;
                }
            }
            Target::Code { member, class } => self.bind_code(at, access, member, class),
        }
    }

    fn bind_code(&mut self, at: NodeId, access: &Access, member: SymbolId, class: Option<NodeId>) {
        let record = &self.analysis.members[&member];
        if class.is_some()
            && let Some(reason) = record.uncopyable
        {
            self.refuse(at, access.act, reason);
            return;
        }
        let copy = class.and_then(|class| self.copies.get(&(member, class)));
        let symbol = copy.map_or(member, |copy| copy.symbol);
        if symbol == access.named {
            return;
        }
        if access.act == Act::Call {
            let named = self.analysis.members[&access.member].kind;
            if named != record.kind {
                self.refuse(
                    at,
                    access.act,
                    "a static member a subclass declares as another kind",
                );
                return;
            }
            if record.kind == Kind::Method
                && let Some(call) = self.call_of(at)
                && let Some(target) = self.out.call_targets.get(&call).copied()
            {
                // An overload the checker chose stays the one chosen; an
                // override is entered at its implementation.
                let declared = target.callee.filter(|_| member == access.named);
                let declaration = declared.or_else(|| {
                    record
                        .declarations
                        .iter()
                        .copied()
                        .find(|&at| self.analysis.probe.has_a_body(at))
                });
                let signature = if declared.is_some() {
                    Some(target.signature)
                } else {
                    declaration.and_then(|at| {
                        crate::hir::generics::own_signature_id(self.analysis.probe.snapshot, at)
                    })
                };
                let (Some(declaration), Some(signature)) = (declaration, signature) else {
                    self.refuse(at, access.act, "a static method with no body to run");
                    return;
                };
                let callee = copy
                    .and_then(|copy| copy.declarations.get(&declaration).copied())
                    .unwrap_or(declaration);
                self.out.call_targets.insert(
                    call,
                    CallTarget {
                        signature,
                        callee: Some(callee),
                        declaration: target.declaration.filter(|_| declared.is_some()),
                    },
                );
                if member != access.named {
                    self.plan.overridden.insert(call);
                }
            }
        }
        self.name_member(at, access, symbol);
        if member != access.named {
            self.plan.overridden.insert(at);
        }
    }

    /// Make the access name `symbol`. A bracketed constant key becomes the
    /// name it spells, since its own symbol is the key expression's.
    fn name_member(&mut self, at: NodeId, access: &Access, symbol: SymbolId) {
        self.changed = true;
        let Some(&key) = self.node(at).children.last() else {
            return;
        };
        if self.kind(at) == Some(syntax::ELEMENT_ACCESS_EXPRESSION) {
            self.out.nodes[at.0 as usize].kind =
                NodeKind::Syntax(syntax::PROPERTY_ACCESS_EXPRESSION);
            let node = &mut self.out.nodes[key.0 as usize];
            node.kind = NodeKind::Syntax(syntax::IDENTIFIER);
            node.children.clear();
            node.data = NodeData::Flags { small: 0 };
            node.text = Some(access.spelling().into());
            self.out.constants.remove(&key);
        }
        self.out.nodes[key.0 as usize].symbol = Some(symbol);
        let node = &mut self.out.nodes[at.0 as usize];
        if node.symbol.is_some() {
            node.symbol = Some(symbol);
        }
    }
}

/// Whether `this` in the syntax `kind` is not the `this` around it.
fn bounds_a_static_receiver(kind: u16) -> bool {
    super::super::receiver_binding::binds_its_own_this(kind)
        || matches!(
            kind,
            syntax::PROPERTY_DECLARATION | syntax::CLASS_STATIC_BLOCK
        )
}

/// A node of `kind` that has all of its children.
fn every_child_of(kind: u16) -> NodeData {
    NodeData::Children {
        present: u8::try_from((1_u16 << properties(kind).len()) - 1).unwrap_or(u8::MAX),
        small: 0,
    }
}

/// Every child of a node of `kind` but `missing`.
fn without_the_child(kind: u16, missing: &str) -> NodeData {
    let names = properties(kind);
    let all = (1_u16 << names.len()) - 1;
    let absent = names
        .iter()
        .position(|&name| name == missing)
        .map_or(0, |at| 1_u16 << at);
    NodeData::Children {
        present: u8::try_from(all & !absent).unwrap_or(u8::MAX),
        small: 0,
    }
}

fn site_through(class: NodeId, access: &Access) -> Site {
    Site::through(class, access.clone())
}
