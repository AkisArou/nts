//! What each static site runs, by the class it is reached through.

use std::collections::{BTreeMap, BTreeSet};

use nts_semantic_schema::{PropertyKey, SymbolId, TypeKind};
use rustc_hash::{FxHashMap, FxHashSet};

use super::super::brand_checks;
use super::super::receiver_binding::binds_its_own_this;
use super::super::{
    FuncBuilder, NodeId, class_symbol, declares_a_class, instance_type_of, is_static_member, syntax,
};

/// What a member of a class body is.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Kind {
    Method,
    Accessor,
    Field,
}

/// One static member, by its symbol: overloads and an accessor's two halves
/// are one member.
pub(super) struct Member {
    pub(super) owner: NodeId,
    pub(super) kind: Kind,
    pub(super) declarations: Vec<NodeId>,
    /// Sites inside it that use its receiver.
    receivers: Vec<NodeId>,
    /// Why its body cannot be written a second time.
    pub(super) uncopyable: Option<&'static str>,
}

/// The class a class extends.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Base {
    /// Nothing, or a class this program does not declare.
    None,
    Class(NodeId),
    /// An expression whose class is not known.
    Unknown,
}

pub(super) struct Class {
    base: Base,
    /// `None` for a member that may or may not be there.
    pub(super) statics: Vec<(PropertyKey, Option<SymbolId>)>,
    /// Its static elements in source order.
    elements: Vec<NodeId>,
    /// Whether its syntax is evaluated at most once.
    pub(super) once: bool,
}

/// How a site uses the member it names.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Act {
    Read,
    Write,
    Call,
}

/// A use of a class through a receiver this pass knows.
#[derive(Clone)]
pub(super) struct Site {
    /// The class before the dot: for `this` in a copy, the copy's.
    pub(super) receiver: NodeId,
    /// Whether the receiver is the member's own `this`, rebound in a copy.
    pub(super) on_this: bool,
    /// For `super.x`, the class whose base the lookup starts at.
    pub(super) above: Option<NodeId>,
    /// The member, or `None` where the class itself is the value.
    pub(super) access: Option<Access>,
}

impl Site {
    /// The site with `class` written before the dot.
    pub(super) fn through(class: NodeId, access: Access) -> Self {
        Self {
            receiver: class,
            on_this: false,
            above: None,
            access: Some(access),
        }
    }
}

#[derive(Clone)]
pub(super) struct Access {
    key: PropertyKey,
    pub(super) act: Act,
    /// The symbol the checker gave the site: the member's, or one of its own
    /// where the receiver is a union of classes that each declare the member.
    pub(super) named: SymbolId,
    /// The member named, for a union the first of its classes'.
    pub(super) member: SymbolId,
    /// For a private name, the class whose body declares it.
    private: Option<NodeId>,
}

impl Access {
    pub(super) fn spelling(&self) -> String {
        self.key.to_string()
    }
}

/// What a site runs or reaches through one class.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Debug)]
pub(super) enum Target {
    /// The static field `field` as `class` holds it.
    Slot { class: NodeId, field: SymbolId },
    /// The member's body, or its copy for `class`.
    Code {
        member: SymbolId,
        class: Option<NodeId>,
    },
    /// A private name on a class that did not declare it.
    Foreign,
    /// Nothing this pass can name; the site stays as it is.
    Unknown,
}

/// A site whose receiver is a value that may hold several classes.
pub(super) struct Dispatch {
    pub(super) access: NodeId,
    pub(super) receiver: NodeId,
    pub(super) site: Access,
    /// The classes reaching each target, the last one being where a receiver
    /// that is none of the others goes.
    pub(super) arms: Vec<(Target, Vec<NodeId>)>,
    /// Whether the last arm is what the site already does.
    pub(super) keeps_the_site: bool,
    /// Whether each class is one a name stands for, wherever it is read.
    pub(super) nameable: bool,
}

pub(super) struct Analysis<'a, 'b> {
    pub(super) probe: &'a FuncBuilder<'b>,
    pub(super) classes: BTreeMap<NodeId, Class>,
    pub(super) members: BTreeMap<SymbolId, Member>,
    /// Every site with a known receiver, by its access or, for a class used as
    /// a value, its `this`.
    pub(super) sites: BTreeMap<NodeId, Site>,
    pub(super) dispatches: Vec<Dispatch>,
    pub(super) refusals: Vec<(NodeId, Act, &'static str)>,
    /// The members a class runs its own copy of.
    pub(super) copies: BTreeSet<(SymbolId, NodeId)>,
    /// The inherited fields a write gives a class its own of.
    pub(super) shadows: BTreeSet<(NodeId, SymbolId)>,
    /// A class's own fields that code can read before their definitions run.
    pub(super) early: Vec<(NodeId, SymbolId)>,
    /// Methods read as values, which run with whatever receiver a call gives.
    pub(super) taken: FxHashSet<SymbolId>,
}

/// A dynamic receiver before its classes are known.
pub(super) struct Open {
    access: NodeId,
    pub(super) site: Access,
    pub(super) receiver: NodeId,
}

impl<'a, 'b> Analysis<'a, 'b> {
    /// `None` where no static of the program uses or is reached through a
    /// class other than the one that declares it.
    pub(super) fn new(probe: &'a FuncBuilder<'b>) -> Option<Self> {
        let mut analysis = Self {
            probe,
            classes: BTreeMap::new(),
            members: BTreeMap::new(),
            sites: BTreeMap::new(),
            dispatches: Vec::new(),
            refusals: Vec::new(),
            copies: BTreeSet::new(),
            shadows: BTreeSet::new(),
            early: Vec::new(),
            taken: FxHashSet::default(),
        };
        analysis.collect_classes();
        if analysis.members.is_empty() {
            return None;
        }
        let open = analysis.collect_sites();
        analysis.find_early_fields();
        let open = analysis.with_candidates(open);
        let reached = analysis.reach(&open);
        analysis.settle_copies(&reached);
        analysis.settle_dispatches(open);
        Some(analysis)
    }

    fn collect_classes(&mut self) {
        for (id, node) in (0..=u32::MAX).zip(&self.probe.snapshot.nodes) {
            let id = NodeId(id);
            if !matches!(node.kind, super::NodeKind::Syntax(kind) if declares_a_class(kind)) {
                continue;
            }
            let mut statics = Vec::new();
            let mut elements = Vec::new();
            for member in self.probe.children(id) {
                if self.probe.kind_of(member) == Some(syntax::CLASS_STATIC_BLOCK) {
                    elements.push(member);
                    continue;
                }
                let Some((symbol, kind)) = self.static_member(member) else {
                    continue;
                };
                if kind == Kind::Field {
                    elements.push(member);
                }
                let Some(key) = self.probe.member_key(member) else {
                    continue;
                };
                match self.probe.static_member_installed(member) {
                    Some(true) => {}
                    Some(false) => continue,
                    None => {
                        statics.push((key, None));
                        continue;
                    }
                }
                let known = self.members.entry(symbol).or_insert_with(|| Member {
                    owner: id,
                    kind,
                    declarations: Vec::new(),
                    receivers: Vec::new(),
                    uncopyable: None,
                });
                known.declarations.push(member);
                // One name as a method and then as a field is both, in turn.
                let one = known.kind == kind
                    && statics
                        .iter()
                        .all(|(own, other)| *own != key || *other == Some(symbol));
                statics.push((key, one.then_some(symbol)));
            }
            let base = match self.probe.extends_operand(id) {
                None => Base::None,
                Some(_) => match self.probe.proven_static_base_class(id) {
                    Some(base) => Base::Class(base),
                    None if self.probe.static_base_class(id).is_none() => Base::None,
                    None => Base::Unknown,
                },
            };
            let class = Class {
                base,
                statics,
                elements,
                once: self.evaluated_once(id),
            };
            self.classes.insert(id, class);
        }
        let bodies: Vec<_> = self
            .members
            .iter()
            .map(|(&symbol, member)| (symbol, member.declarations.clone()))
            .collect();
        for (symbol, declarations) in bodies {
            let reason = declarations
                .iter()
                .find_map(|&declaration| self.uncopyable(declaration));
            if let Some(member) = self.members.get_mut(&symbol) {
                member.uncopyable = reason;
            }
        }
    }

    pub(super) fn static_member(&self, member: NodeId) -> Option<(SymbolId, Kind)> {
        if !is_static_member(self.probe.snapshot, member) {
            return None;
        }
        let kind = match self.probe.kind_of(member)? {
            syntax::METHOD_DECLARATION => Kind::Method,
            syntax::GET_ACCESSOR | syntax::SET_ACCESSOR => Kind::Accessor,
            syntax::PROPERTY_DECLARATION => Kind::Field,
            _ => return None,
        };
        let symbol = self.probe.node(self.probe.name_node(member)?).symbol?;
        Some((symbol, kind))
    }

    /// Whether no loop and no function holds the class.
    fn evaluated_once(&self, class: NodeId) -> bool {
        std::iter::successors(self.probe.node(class).parent, |&at| {
            self.probe.node(at).parent
        })
        .filter_map(|at| self.probe.kind_of(at))
        .all(|kind| {
            !(kind == syntax::ARROW_FUNCTION
                || binds_its_own_this(kind)
                || matches!(
                    kind,
                    syntax::PROPERTY_DECLARATION
                        | syntax::CLASS_STATIC_BLOCK
                        | syntax::FOR_STATEMENT
                        | syntax::FOR_IN_STATEMENT
                        | syntax::FOR_OF_STATEMENT
                        | syntax::WHILE_STATEMENT
                        | syntax::DO_STATEMENT
                ))
        })
    }

    /// A body whose syntax carries an identity the program shares: a class or
    /// an object literal's methods are found by their type, and a copy would
    /// be a second declaration of the same one.
    fn uncopyable(&self, declaration: NodeId) -> Option<&'static str> {
        if self.probe.node(declaration).native.is_some() {
            return Some(
                "a binding's static member that depends on the class it is called through",
            );
        }
        let mut within = Vec::new();
        self.probe.subtree(declaration, &mut within);
        within
            .into_iter()
            .filter(|&at| at != declaration)
            .find_map(|at| match self.probe.kind_of(at)? {
                kind if declares_a_class(kind) => Some(
                    "a static member that depends on the class it is called through and declares a class",
                ),
                syntax::METHOD_DECLARATION | syntax::GET_ACCESSOR | syntax::SET_ACCESSOR => Some(
                    "a static member that depends on the class it is called through and makes an object with methods",
                ),
                _ => None,
            })
    }

    /// The static element whose `this` the keyword at `at` is, and its class.
    fn static_home(&self, at: NodeId) -> Option<(NodeId, NodeId)> {
        let mut below = at;
        let mut skip_class = false;
        while let Some(node) = self.probe.syntactic_parent(below) {
            let kind = self.probe.kind_of(node)?;
            if declares_a_class(kind) {
                // Reached from a heritage clause or a computed name, whose
                // `this` is the one around the class.
                skip_class = false;
            } else if !skip_class
                && (binds_its_own_this(kind)
                    || matches!(
                        kind,
                        syntax::PROPERTY_DECLARATION | syntax::CLASS_STATIC_BLOCK
                    ))
            {
                if self.probe.name_node(node) == Some(below)
                    && self.probe.kind_of(below) == Some(syntax::COMPUTED_PROPERTY_NAME)
                {
                    skip_class = true;
                    below = node;
                    continue;
                }
                let class = self.probe.syntactic_parent(node)?;
                return (self.classes.contains_key(&class)
                    && (kind == syntax::CLASS_STATIC_BLOCK
                        || is_static_member(self.probe.snapshot, node)))
                .then_some((node, class));
            }
            below = node;
        }
        None
    }

    fn collect_sites(&mut self) -> Vec<Open> {
        let mut open = Vec::new();
        let mut receivers: FxHashMap<NodeId, Vec<NodeId>> = FxHashMap::default();
        for index in 0..self.probe.snapshot.nodes.len() {
            let id = NodeId(u32::try_from(index).unwrap_or(u32::MAX));
            match self.probe.kind_of(id) {
                Some(syntax::THIS_KEYWORD | syntax::SUPER_KEYWORD) => {
                    if let Some((element, site)) = self.receiver_use(id) {
                        let at = if site.access.is_some() {
                            self.used_by(id)
                        } else {
                            id
                        };
                        self.sites.insert(at, site);
                        receivers.entry(element).or_default().push(at);
                    }
                }
                Some(syntax::PROPERTY_ACCESS_EXPRESSION | syntax::ELEMENT_ACCESS_EXPRESSION) => {
                    let Some(reference) = self.probe.member_reference(id) else {
                        continue;
                    };
                    let receiver = self.probe.through_assertions(reference.receiver);
                    let keyword = matches!(
                        self.probe.kind_of(receiver),
                        Some(syntax::THIS_KEYWORD | syntax::SUPER_KEYWORD)
                    );
                    if keyword && self.static_home(receiver).is_some() {
                        continue;
                    }
                    let Some(access) = self.access(id) else {
                        if self.names_a_class_or_an_object(id) {
                            self.refusals.push((
                                id,
                                self.act_at(id),
                                "a member of a value that may be a class or an object",
                            ));
                        }
                        continue;
                    };
                    match self.probe.static_class_reference(reference.receiver) {
                        Some((class, _)) if self.settled_class(class) => {
                            self.sites.insert(id, Site::through(class, access));
                        }
                        // A name the program declares without defining, whose
                        // value is another binding's to answer for.
                        _ if self
                            .probe
                            .value_receiver_chain(reference.receiver)
                            .any(|at| self.probe.snapshot.ambient_values.contains_key(&at)) => {}
                        _ => open.push(Open {
                            access: id,
                            site: access,
                            receiver: reference.receiver,
                        }),
                    }
                }
                _ => {}
            }
        }
        for member in self.members.values_mut() {
            for declaration in &member.declarations {
                member
                    .receivers
                    .extend(receivers.get(declaration).into_iter().flatten());
            }
        }
        let read = |access: &Access, members: &BTreeMap<SymbolId, Member>| {
            (access.act == Act::Read
                && members
                    .get(&access.member)
                    .is_some_and(|member| member.kind == Kind::Method))
            .then_some(access.member)
        };
        self.taken = self
            .sites
            .values()
            .filter_map(|site| site.access.as_ref())
            .chain(open.iter().map(|open| &open.site))
            .filter_map(|access| read(access, &self.members))
            .collect();
        open
    }

    fn settled_class(&self, class: NodeId) -> bool {
        self.classes.contains_key(&class)
            && !(self.probe.kind_of(class) == Some(syntax::CLASS_DECLARATION)
                && self
                    .probe
                    .name_node(class)
                    .is_some_and(|name| super::super::reassigned_anywhere(self.probe, name)))
    }

    /// The expression standing for the value at `id`, through the wrappers
    /// that only change its type.
    pub(super) fn wrapped(&self, id: NodeId) -> NodeId {
        let mut at = id;
        while let Some(parent) = self.probe.syntactic_parent(at)
            && matches!(
                self.probe.kind_of(parent),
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

    /// The access the keyword at `id` is the receiver of, or the keyword.
    fn used_by(&self, id: NodeId) -> NodeId {
        let value = self.wrapped(id);
        self.probe
            .syntactic_parent(value)
            .filter(|&parent| {
                self.probe
                    .member_reference(parent)
                    .is_some_and(|reference| reference.receiver == value)
            })
            .unwrap_or(id)
    }

    fn receiver_use(&self, id: NodeId) -> Option<(NodeId, Site)> {
        let (element, class) = self.static_home(id)?;
        if self.takes_an_instance(element) {
            return None;
        }
        let is_super = self.probe.kind_of(id) == Some(syntax::SUPER_KEYWORD);
        let at = self.used_by(id);
        let access = (at != id).then(|| self.access(at)).flatten();
        if is_super && access.is_none() {
            return None;
        }
        let site = Site {
            receiver: class,
            on_this: true,
            above: is_super.then_some(class),
            access,
        };
        Some((element, site))
    }

    /// Whether a static method writes down that its `this` is an instance of a
    /// class, `static onEnd(this: Socket)`: a function to call on one, whose
    /// receiver is then never a class.
    fn takes_an_instance(&self, method: NodeId) -> bool {
        let snapshot = self.probe.snapshot;
        self.probe
            .children(method)
            .into_iter()
            .filter(|&child| self.probe.kind_of(child) == Some(syntax::PARAMETER))
            .filter_map(|parameter| self.probe.name_node(parameter))
            .filter(|&name| self.probe.annotates_this(name))
            .filter_map(|name| {
                snapshot
                    .types
                    .get(snapshot.node_types.get(&name)?.0 as usize)
            })
            .any(|record| {
                matches!(record.kind, TypeKind::Object { .. })
                    && record.symbol.is_some_and(|symbol| {
                        snapshot.symbols[symbol.0 as usize]
                            .declarations
                            .iter()
                            .any(|&at| self.probe.kind_of(at).is_some_and(declares_a_class))
                    })
            })
    }

    /// The program's static member the access at `id` names.
    fn access(&self, id: NodeId) -> Option<Access> {
        let reference = self.probe.member_reference(id)?;
        let (_, key) = self.probe.member_access_key(id)?;
        let named = self
            .probe
            .access_member_symbol(id, reference.key)
            .or_else(|| self.named_by_a_string(reference.receiver, &key))?;
        let member = self.member_of(named)?;
        let private = match &key {
            PropertyKey::Private(name) => Some(self.probe.private_declaration_at(id, name)?.0),
            _ => None,
        };
        Some(Access {
            key,
            act: self.act_at(id),
            named,
            member,
            private,
        })
    }

    /// The member `key` names in `receiver?.["key"]`, to which the checker
    /// gives no symbol where the receiver may be absent.
    fn named_by_a_string(&self, receiver: NodeId, key: &PropertyKey) -> Option<SymbolId> {
        let mut named = self
            .classes_typed_at(receiver)
            .into_iter()
            .map(|class| self.lookup(class, key));
        let first = named.next()??;
        named.all(|other| other == Some(first)).then_some(first)
    }

    /// The static member `symbol` stands for. A union's property has a symbol
    /// of its own, whose declarations are its classes'.
    fn member_of(&self, symbol: SymbolId) -> Option<SymbolId> {
        if self.members.contains_key(&symbol) {
            return Some(symbol);
        }
        let mut found = self.members_declared_by(symbol);
        let first = found.next()??;
        found.all(|member| member.is_some()).then_some(first)
    }

    /// The static member each declaration of `symbol` is, or `None` for one
    /// that is something else.
    fn members_declared_by(&self, symbol: SymbolId) -> impl Iterator<Item = Option<SymbolId>> + '_ {
        self.probe.snapshot.symbols[symbol.0 as usize]
            .declarations
            .iter()
            .map(|&at| {
                self.static_member(at)
                    .map(|(member, _)| member)
                    .filter(|member| self.members.contains_key(member))
            })
    }

    /// Whether the access at `id` names a member of a union of a class and
    /// something that is none.
    fn names_a_class_or_an_object(&self, id: NodeId) -> bool {
        let Some(symbol) = self
            .probe
            .member_reference(id)
            .and_then(|reference| self.probe.access_member_symbol(id, reference.key))
            .filter(|symbol| !self.members.contains_key(symbol))
        else {
            return false;
        };
        let (mut classes, mut others) = (false, false);
        for member in self.members_declared_by(symbol) {
            classes |= member.is_some();
            others |= member.is_none();
        }
        classes && others
    }

    /// How the access at `id` uses what it names.
    fn act_at(&self, id: NodeId) -> Act {
        if self.call_of(id).is_some() {
            Act::Call
        } else if self.probe.writes_value_at(self.wrapped(id)) {
            Act::Write
        } else {
            Act::Read
        }
    }

    /// The call whose callee is the access at `id`.
    pub(super) fn call_of(&self, id: NodeId) -> Option<NodeId> {
        let value = self.wrapped(id);
        self.probe.syntactic_parent(value).filter(|&call| {
            self.probe
                .call_site(call)
                .is_some_and(|site| site.callee == value)
        })
    }

    /// The nearest member `key` names on `class` or above it.
    pub(super) fn lookup(&self, class: NodeId, key: &PropertyKey) -> Option<SymbolId> {
        let mut at = class;
        for _ in 0..=self.classes.len() {
            let class = self.classes.get(&at)?;
            // The last definition of a key is the one that stands.
            if let Some((_, symbol)) = class.statics.iter().rfind(|(own, _)| own == key) {
                return *symbol;
            }
            let Base::Class(base) = class.base else {
                return None;
            };
            at = base;
        }
        None
    }

    /// `class` and every class it extends.
    pub(super) fn chain(&self, class: NodeId) -> impl Iterator<Item = NodeId> + '_ {
        std::iter::successors(Some(class), |at| match self.classes.get(at)?.base {
            Base::Class(base) => Some(base),
            _ => None,
        })
        .take(self.classes.len())
    }

    /// What the site runs or reaches with `receiver` before the dot.
    pub(super) fn target(&self, site: &Site, receiver: NodeId) -> Target {
        let Some(access) = &site.access else {
            return Target::Unknown;
        };
        self.reached_through(access, site.above, receiver)
    }

    fn reached_through(&self, access: &Access, above: Option<NodeId>, receiver: NodeId) -> Target {
        if access
            .private
            .is_some_and(|declaring| declaring != receiver)
        {
            return Target::Foreign;
        }
        let start = match above {
            None => receiver,
            Some(home) => match self.classes.get(&home).map(|class| class.base) {
                Some(Base::Class(base)) => base,
                _ => return Target::Unknown,
            },
        };
        let Some(symbol) = self.lookup(start, &access.key) else {
            return Target::Unknown;
        };
        let member = &self.members[&symbol];
        if member.kind == Kind::Field {
            // A store makes the receiver's own property, wherever the name was
            // found. A read stops at the first class that has one.
            let class = if access.act == Act::Write {
                receiver
            } else {
                self.chain(start)
                    .find(|&class| class == member.owner || self.shadows.contains(&(class, symbol)))
                    .unwrap_or(member.owner)
            };
            // A field the receiver defines itself is that field.
            let field = if access.act == Act::Write && above.is_some() {
                self.lookup(receiver, &access.key).unwrap_or(symbol)
            } else {
                symbol
            };
            return Target::Slot { class, field };
        }
        Target::Code {
            member: symbol,
            class: (access.act != Act::Read || member.kind == Kind::Accessor)
                .then_some(receiver)
                .filter(|&class| self.copies.contains(&(symbol, class))),
        }
    }

    /// Whether a target is the field a class only inherits.
    pub(super) fn is_a_shadow(&self, class: NodeId, field: SymbolId) -> bool {
        self.members[&field].owner != class
    }

    /// Follow every site through each class its receiver can be, recording
    /// the fields a store gives a class its own of. Answers which members run
    /// with which inheriting class as their receiver.
    fn reach(&mut self, open: &[(Open, Vec<NodeId>)]) -> BTreeSet<(SymbolId, NodeId)> {
        let mut pairs = BTreeSet::new();
        let mut pending: Vec<(Access, Option<NodeId>, NodeId)> = self
            .sites
            .values()
            .filter_map(|site| Some((site.access.clone()?, site.above, site.receiver)))
            .chain(open.iter().flat_map(|(open, classes)| {
                classes
                    .iter()
                    .map(|&class| (open.site.clone(), None, class))
            }))
            .collect();
        while let Some((access, above, receiver)) = pending.pop() {
            match self.reached_through(&access, above, receiver) {
                Target::Slot { class, field } if access.act == Act::Write => {
                    if self.is_a_shadow(class, field) {
                        self.shadows.insert((class, field));
                    }
                }
                Target::Code { member, .. }
                    if self.members[&member].owner != receiver
                        && (access.act != Act::Read
                            || self.members[&member].kind == Kind::Accessor)
                        && pairs.insert((member, receiver)) =>
                {
                    for site in &self.members[&member].receivers {
                        let site = &self.sites[site];
                        if let Some(access) = site.access.clone() {
                            pending.push((access, site.above, receiver));
                        }
                    }
                }
                _ => {}
            }
        }
        pairs
    }

    /// The least set of copies: a member runs its own for a class where one of
    /// its uses of the receiver answers differently through that class.
    fn settle_copies(&mut self, reached: &BTreeSet<(SymbolId, NodeId)>) {
        loop {
            let more: Vec<_> = reached
                .iter()
                .filter(|pair| !self.copies.contains(pair))
                .filter(|&&(symbol, class)| {
                    let member = &self.members[&symbol];
                    member.receivers.iter().any(|site| {
                        let site = &self.sites[site];
                        site.access.is_none()
                            || self.target(site, class) != self.target(site, member.owner)
                    })
                })
                .copied()
                .collect();
            if more.is_empty() {
                return;
            }
            self.copies.extend(more);
        }
    }

    /// A class's own field, over a base's of the same name, that an earlier
    /// static element of the class can read through it.
    fn find_early_fields(&mut self) {
        let mut early = Vec::new();
        for (&class, record) in &self.classes {
            let Base::Class(base) = record.base else {
                continue;
            };
            for (at, &element) in record.elements.iter().enumerate().skip(1) {
                let Some((symbol, Kind::Field)) = self.static_member(element) else {
                    continue;
                };
                let Some(key) = self.probe.member_key(element) else {
                    continue;
                };
                let Some(inherited) = self.lookup(base, &key) else {
                    continue;
                };
                if self.members[&inherited].kind == Kind::Field
                    && self.reads_early(class, &record.elements[..at], symbol)
                {
                    early.push((class, symbol));
                }
            }
        }
        self.early = early;
    }

    fn reads_early(&self, class: NodeId, elements: &[NodeId], field: SymbolId) -> bool {
        let name = self
            .probe
            .name_node(class)
            .and_then(|name| self.probe.node(name).symbol);
        let mut pending = Vec::new();
        for &element in elements {
            let mut within = Vec::new();
            self.probe.subtree(element, &mut within);
            for at in within {
                if let Some(site) = self.sites.get(&at)
                    && site.receiver == class
                {
                    match &site.access {
                        Some(access) => pending.push((access.clone(), site.above)),
                        // The class itself goes where it can be read through.
                        None => return true,
                    }
                } else if name.is_some()
                    && self.probe.kind_of(at) == Some(syntax::IDENTIFIER)
                    && self.probe.node(at).symbol == name
                    && self.used_by(at) == at
                {
                    return true;
                }
            }
        }
        let mut seen = FxHashSet::default();
        while let Some((access, above)) = pending.pop() {
            match self.reached_through(&access, above, class) {
                Target::Slot { field: read, .. } if read == field && access.act != Act::Write => {
                    return true;
                }
                Target::Code { member, .. } if seen.insert(member) => {
                    for site in &self.members[&member].receivers {
                        let site = &self.sites[site];
                        match &site.access {
                            Some(access) => pending.push((access.clone(), site.above)),
                            None => return true,
                        }
                    }
                }
                _ => {}
            }
        }
        false
    }

    /// Group each dynamic receiver's classes by what the site reaches through
    /// them, and keep the sites where that is more than one thing.
    fn settle_dispatches(&mut self, open: Vec<(Open, Vec<NodeId>)>) {
        for (open, classes) in open {
            let mut arms: BTreeMap<Target, Vec<NodeId>> = BTreeMap::new();
            for class in classes {
                arms.entry(self.reached_through(&open.site, None, class))
                    .or_default()
                    .push(class);
            }
            let kept = self.already_done_by(&open.site);
            // No class of the program arrives, and an absence still can.
            if arms.is_empty() {
                let Some(kept) = kept else {
                    self.refusals.push((
                        open.access,
                        open.site.act,
                        "a static member of a class held in a value no class is put in",
                    ));
                    continue;
                };
                arms.insert(kept, vec![self.members[&open.site.member].owner]);
            }
            // The site runs the right member, and still has to ask for its
            // receiver.
            let settled = arms.keys().all(|target| Some(*target) == kept);
            if settled && self.is_there(open.receiver) {
                continue;
            }
            let made_again: Vec<_> = arms
                .iter()
                .filter(|(_, classes)| classes.iter().any(|class| !self.classes[class].once))
                .map(|(target, _)| *target)
                .collect();
            let refusal = if arms.contains_key(&Target::Unknown) {
                Some(
                    "a static member of a class held in a value, where one class it may be does not say what it inherits",
                )
            } else if !self.can_go_untested(&made_again, kept) {
                Some(
                    "a static member of a class held in a value, where one class it may be is evaluated more than once",
                )
            } else {
                None
            };
            if let Some(reason) = refusal {
                self.refusals.push((open.access, open.site.act, reason));
                continue;
            }
            let largest = || {
                arms.iter()
                    .max_by_key(|(_, classes)| classes.len())
                    .map(|(target, _)| *target)
            };
            let last = made_again
                .first()
                .copied()
                .or_else(|| kept.filter(|kept| arms.contains_key(kept)))
                .or_else(largest);
            let untested = last.and_then(|last| arms.remove_entry(&last));
            self.dispatches.push(Dispatch {
                access: open.access,
                receiver: open.receiver,
                site: open.site,
                arms: arms.into_iter().chain(untested).collect(),
                keeps_the_site: last == kept,
                nameable: made_again.is_empty(),
            });
        }
    }

    /// What a site reaches as it is written. A union's names no one member.
    fn already_done_by(&self, site: &Access) -> Option<Target> {
        let member = &self.members[&site.member];
        (site.named == site.member).then(|| {
            if member.kind == Kind::Field {
                Target::Slot {
                    class: member.owner,
                    field: site.member,
                }
            } else {
                Target::Code {
                    member: site.member,
                    class: None,
                }
            }
        })
    }

    /// Whether the classes evaluated more than once can all be what is left
    /// when the receiver is none of the others. No name stands for one of them,
    /// so nothing compares with it: they reach one target between them, and it
    /// is the site's own or belongs to the class that declares it.
    fn can_go_untested(&self, made_again: &[Target], kept: Option<Target>) -> bool {
        match *made_again {
            [] => true,
            [only] => {
                Some(only) == kept
                    || match only {
                        Target::Slot { class, field } => !self.is_a_shadow(class, field),
                        Target::Code { class, .. } => class.is_none(),
                        Target::Foreign | Target::Unknown => false,
                    }
            }
            _ => false,
        }
    }

    /// Whether a receiver can be left out: evaluating it does nothing, and
    /// says nothing that its type does not.
    fn is_there(&self, id: NodeId) -> bool {
        if super::super::access::nullable(self.probe, id) {
            return false;
        }
        let id = self.probe.through_assertions(id);
        match self.probe.kind_of(id) {
            Some(syntax::IDENTIFIER | syntax::THIS_KEYWORD) => true,
            Some(syntax::PROPERTY_ACCESS_EXPRESSION) => {
                !self.probe.reads_an_accessor(id)
                    && self
                        .probe
                        .member_reference(id)
                        .is_some_and(|reference| self.is_there(reference.receiver))
            }
            _ => false,
        }
    }

    /// How many classes `class` extends.
    pub(super) fn depth(&self, class: NodeId) -> usize {
        self.chain(class).count()
    }

    /// The constructor `new class()` runs, where a class of the program
    /// declares one.
    pub(super) fn constructor_of(&self, class: NodeId) -> Option<NodeId> {
        self.chain(class)
            .find_map(|class| super::super::the_constructor_declared_by(self.probe, class))
    }

    /// The class of the program `class` extends.
    pub(super) fn base_of(&self, class: NodeId) -> Option<NodeId> {
        match self.classes[&class].base {
            Base::Class(base) => Some(base),
            Base::None | Base::Unknown => None,
        }
    }

    pub(super) fn is_evaluated_once(&self, class: NodeId) -> bool {
        self.classes[&class].once
    }

    /// The slot above a class's own field or shadow of `field`.
    pub(super) fn slot_above(&self, class: NodeId, field: SymbolId) -> Option<Target> {
        let key = self
            .probe
            .member_key(*self.members[&field].declarations.first()?)?;
        let Base::Class(base) = self.classes[&class].base else {
            return None;
        };
        let symbol = self.lookup(base, &key)?;
        if self.members[&symbol].kind != Kind::Field {
            return None;
        }
        let owner = self.members[&symbol].owner;
        let class = self
            .chain(base)
            .find(|&class| class == owner || self.shadows.contains(&(class, symbol)))?;
        Some(Target::Slot {
            class,
            field: symbol,
        })
    }

    /// Node's message for an access of a private static through a class that
    /// did not declare it.
    pub(super) fn brand_message(&self, access: &Access, stores: bool) -> String {
        let member = &self.members[&access.member];
        let PropertyKey::Private(name) = &access.key else {
            return String::new();
        };
        if member.kind == Kind::Field {
            return brand_checks::Member::Field(name.clone()).message(stores);
        }
        format!(
            "Receiver must be class {}",
            self.probe
                .declared_name(member.owner)
                .unwrap_or_else(|| "anonymous".to_owned())
        )
    }

    pub(super) fn class_symbol_of(&self, class: NodeId) -> Option<SymbolId> {
        let snapshot = self.probe.snapshot;
        self.probe
            .name_node(class)
            .and_then(|name| snapshot.nodes[name.0 as usize].symbol)
            .or_else(|| {
                Some(SymbolId(class_symbol(
                    snapshot,
                    instance_type_of(snapshot, class)?,
                )?))
            })
    }
}
