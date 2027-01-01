//! Fields a program can read before anything wrote them.
//!
//! `class H { t!: T }` tells the checker that `t` is written before it is
//! read. That writes nothing, so until the program does, `h.t` is `undefined`
//! at a type without room for it. This module decides which of these fields
//! hold the claim good, and what becomes of a read of one that does not.
//!
//! `declare t: T` says as much and is not among them: programs converted from
//! JavaScript declare every field so, few of theirs are proved, and a tag on
//! each number would cost their reads (`docs/language/types.md`).
//!
//! **A field is proved** where every object that has it is written before it
//! goes anywhere another reader could see it ([`Proof`]): by its constructor,
//! or by the statements right after `const h = new H()`, by `h.t = v` or by a
//! method that writes it first, `h.init(v)`. That is asked of every class with
//! the field that the program makes, and a class some code can make unseen
//! proves nothing. A proved field is an ordinary one and costs nothing.
//!
//! **Any other field is a claim.** A reference has room for the absence, the
//! null pointer it starts as, and its reads are a record's missing entries'
//! ([`missing_entries`](super::missing_entries)). A number, a boolean, a
//! `bigint` and a reference that admits `null` have none, so such a field is
//! stored tagged, as an optional one is, and its reads are
//! [`claimed_reads`](super::claimed_reads)'s.

use rustc_hash::{FxHashMap, FxHashSet};

use nts_semantic_schema::{DeclarationModifiers as Modifiers, NodeKind, PropertyKey};

use super::field_initialization::{Receiver, exposes, stored_whole};
use super::{
    ClassTest, Diagnostic, FuncBuilder, HirType, MemberKind, NodeId, OpKind, PropertyRecord,
    SemanticSnapshot, SymbolId, Terminator, TypeId, TypeKind, ValueId, closed_calls,
    declares_a_class, instance_type_of, interfaces, is_static_member, parameters_of, syntax,
    the_constructor_declared_by,
};

/// The fields that can be read before they are written.
#[derive(Debug, Default)]
pub(super) struct UnsetFields {
    declarations: FxHashSet<NodeId>,
    /// The classes such a field is declared in, by its name: what a structural
    /// type with that name may hold.
    classes: FxHashMap<PropertyKey, Vec<TypeId>>,
}

impl UnsetFields {
    pub(super) fn collect(probe: &FuncBuilder<'_>) -> Self {
        let candidates: Vec<_> = (0..=u32::MAX)
            .zip(&probe.snapshot.nodes)
            .filter(|(_, node)| node.kind == NodeKind::Syntax(syntax::PROPERTY_DECLARATION))
            .filter_map(|(at, _)| {
                let field = NodeId(at);
                promises_a_write(probe.snapshot, field)
                    .then(|| {
                        Some((
                            field,
                            probe.enclosing_class(field)?,
                            probe.member_key(field)?,
                        ))
                    })
                    .flatten()
            })
            .filter(|(_, class, key)| {
                !inherits(probe, *class, key) && !admits_undefined(probe, *class, key)
            })
            .collect();
        if candidates.is_empty() {
            return Self::default();
        }
        let classes = Classes::collect(probe);
        let mut unset = Self::default();
        for (field, class, key) in candidates {
            let proof = Proof {
                probe,
                classes: &classes,
                declaring: class,
                key: &key,
            };
            if proof.holds() {
                continue;
            }
            unset.declarations.insert(field);
            unset
                .declarations
                .extend(classes.restated(probe, class, &key));
            if let Some(ty) = instance_type_of(probe.snapshot, class) {
                unset.classes.entry(key).or_default().push(ty);
            }
        }
        unset
    }

    fn declares(&self, property: &PropertyRecord) -> bool {
        property
            .declaration
            .is_some_and(|declaration| self.declarations.contains(&declaration))
    }
}

/// Whether `field` is one the checker takes the program's word for: `t!: T` of
/// a class that is not itself only declared.
pub(super) fn promises_a_write(snapshot: &SemanticSnapshot, field: NodeId) -> bool {
    let Some(node) = snapshot.nodes.get(field.0 as usize) else {
        return false;
    };
    let mut class = node.parent;
    while let Some(at) = class
        && snapshot.nodes[at.0 as usize].kind == NodeKind::List
    {
        class = snapshot.nodes[at.0 as usize].parent;
    }
    let child = |name| nts_semantic_schema::walk::child(snapshot, field, name);
    let asserted = child("postfixToken").is_some_and(|token| {
        nts_semantic_schema::walk::kind_of(snapshot, token) == Some(syntax::EXCLAMATION_TOKEN)
    });
    node.kind == NodeKind::Syntax(syntax::PROPERTY_DECLARATION)
        && asserted
        && !node.modifiers.contains(Modifiers::STATIC)
        && !node.modifiers.contains(Modifiers::ABSTRACT)
        && child("initializer").is_none()
        && class.is_some_and(|class| {
            snapshot.nodes[class.0 as usize].flags & syntax::NODE_FLAGS_AMBIENT == 0
        })
}

/// Whether a declaration of this kind is a class's field: written in its body,
/// or a parameter of its constructor.
fn declares_a_class_field(kind: Option<u16>) -> bool {
    matches!(kind, Some(syntax::PROPERTY_DECLARATION | syntax::PARAMETER))
}

/// Whether a base of `class` has the member, so that this only restates it. A
/// private one is its own class's.
fn inherits(probe: &FuncBuilder<'_>, class: NodeId, key: &PropertyKey) -> bool {
    !matches!(key, PropertyKey::Private(_))
        && instance_type_of(probe.snapshot, class)
            .and_then(|ty| probe.snapshot.base_types.get(&ty))
            .is_some_and(|bases| {
                bases
                    .iter()
                    .any(|base| interfaces::property(probe.snapshot, *base, key).is_some())
            })
}

/// Whether the type `class` gives the member has room for `undefined`, so that
/// starting unset is one of its ordinary states.
fn admits_undefined(probe: &FuncBuilder<'_>, class: NodeId, key: &PropertyKey) -> bool {
    instance_type_of(probe.snapshot, class)
        .and_then(|ty| interfaces::property(probe.snapshot, ty, key))
        .is_some_and(|property| property.optional || probe.parts_of(property.ty).undefined)
}

/// What a class extends.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Base {
    None,
    Class(NodeId),
    /// A library's class, or one an expression answers.
    Unknown,
}

/// What extending the library's `operand` does to an object: an error's
/// constructor runs nothing of the program's, and any other may.
fn library_base(probe: &FuncBuilder<'_>, operand: NodeId) -> Base {
    probe
        .builtin_global_reference(operand)
        .filter(|global| global.name.ends_with("Error"))
        .map_or(Base::Unknown, |_| Base::None)
}

/// The program's classes, and how each is made.
struct Classes<'s> {
    published: FxHashSet<SymbolId>,
    /// The names of the members `{ h }` lists, by what they say: each reads a
    /// binding and carries the member's symbol.
    listed: FxHashMap<&'s str, Vec<NodeId>>,
    bases: Vec<(NodeId, Base)>,
    /// The `new` expressions naming each class.
    made: FxHashMap<NodeId, Vec<NodeId>>,
    /// The classes some code may make where no `new` names them.
    unseen: FxHashSet<NodeId>,
    /// The classes whose static members hand on the class they were called on,
    /// which can be a subclass.
    remade: FxHashSet<NodeId>,
    /// The members some `delete` names.
    deleted: FxHashSet<PropertyKey>,
}

impl<'s> Classes<'s> {
    fn collect(probe: &FuncBuilder<'s>) -> Self {
        let snapshot = probe.snapshot;
        let declared = |at: NodeId| {
            let symbol = probe.denoted_symbol(probe.node(at).symbol?);
            snapshot.symbols[symbol.0 as usize]
                .declarations
                .iter()
                .copied()
                .find(|&at| probe.kind_of(at).is_some_and(declares_a_class))
        };
        let published = closed_calls::published(snapshot);
        let namespaces = closed_calls::namespace_exports(probe, &published);
        let entries: FxHashSet<SymbolId> = snapshot
            .modules
            .iter()
            .zip(super::module_exports::entry_modules(snapshot))
            .filter(|(_, entry)| *entry)
            .flat_map(|(module, _)| &module.exports)
            .map(|(_, symbol)| probe.denoted_symbol(*symbol))
            .collect();
        let mut found = Self {
            published,
            listed: FxHashMap::default(),
            bases: Vec::new(),
            made: FxHashMap::default(),
            unseen: FxHashSet::default(),
            remade: FxHashSet::default(),
            deleted: FxHashSet::default(),
        };
        let mut any_unseen = false;
        for at in (0..=u32::MAX)
            .zip(&snapshot.nodes)
            .map(|(at, _)| NodeId(at))
        {
            match probe.kind_of(at) {
                Some(kind) if declares_a_class(kind) => {
                    let base = probe.extends_operand(at).map_or(Base::None, |operand| {
                        declared(operand).map_or_else(|| library_base(probe, operand), Base::Class)
                    });
                    found.bases.push((at, base));
                    let named = (kind == syntax::CLASS_DECLARATION)
                        .then(|| probe.name_node(at))
                        .flatten()
                        .and_then(|name| probe.node(name).symbol)
                        .map(|symbol| probe.denoted_symbol(symbol));
                    let handed_out = named
                        .is_none_or(|name| entries.contains(&name) || namespaces.contains(&name));
                    if handed_out || decorated(probe, at) {
                        found.unseen.insert(at);
                    }
                    if passes_its_class_on(probe, at) {
                        found.remade.insert(at);
                    }
                }
                Some(syntax::SHORTHAND_PROPERTY_ASSIGNMENT) => {
                    if let Some(name) = probe.name_node(at)
                        && let Some(text) = text_of(snapshot, name)
                    {
                        found.listed.entry(text).or_default().push(name);
                    }
                }
                Some(syntax::IDENTIFIER) => {
                    match declared(at).map(|class| (class, use_of(probe, at))) {
                        Some((class, Use::Makes(site))) => {
                            found.made.entry(class).or_default().push(site);
                        }
                        Some((class, Use::Other)) => {
                            found.unseen.insert(class);
                        }
                        Some((_, Use::Names)) | None => {}
                    }
                }
                Some(syntax::DELETE_EXPRESSION) => {
                    let operand = probe.children(at).first().copied();
                    if let Some((_, key)) = operand.and_then(|operand| {
                        probe.member_access_key(probe.through_parentheses(operand))
                    }) {
                        found.deleted.insert(key);
                    }
                }
                Some(syntax::PROPERTY_ACCESS_EXPRESSION | syntax::ELEMENT_ACCESS_EXPRESSION) => {
                    any_unseen |= hands_out_a_constructor(probe, at);
                }
                _ => {}
            }
        }
        let listed: Vec<_> = found
            .bases
            .iter()
            .map(|(class, _)| *class)
            .filter(|&class| {
                any_unseen
                    || probe
                        .name_node(class)
                        .and_then(|name| text_of(snapshot, name))
                        .is_some_and(|name| found.listed.contains_key(name))
            })
            .collect();
        found.unseen.extend(listed);
        found
    }

    fn base(&self, class: NodeId) -> Base {
        self.bases
            .binary_search_by_key(&class, |(at, _)| *at)
            .map_or(Base::Unknown, |found| self.bases[found].1)
    }

    /// `class` and what it extends, itself first. `None` where a base is not
    /// the program's.
    fn chain(&self, class: NodeId) -> Option<Vec<NodeId>> {
        let mut chain = vec![class];
        loop {
            match self.base(*chain.last()?) {
                Base::None => return Some(chain),
                Base::Class(base) if !chain.contains(&base) => chain.push(base),
                Base::Class(_) | Base::Unknown => return None,
            }
        }
    }

    /// Where the classes below `class` declare its member `key` again: the
    /// slot is the one `class` gave it.
    fn restated(&self, probe: &FuncBuilder<'_>, class: NodeId, key: &PropertyKey) -> Vec<NodeId> {
        let mut found = Vec::new();
        if matches!(key, PropertyKey::Private(_)) {
            return found;
        }
        for &(below, _) in &self.bases {
            if below != class && self.descends(below, class) {
                found.extend(probe.children(below).into_iter().filter(|&member| {
                    probe.kind_of(member) == Some(syntax::PROPERTY_DECLARATION)
                        && !is_static_member(probe.snapshot, member)
                        && probe.member_key(member).as_ref() == Some(key)
                }));
            }
        }
        found
    }

    fn descends(&self, class: NodeId, ancestor: NodeId) -> bool {
        let mut at = class;
        for _ in 0..=self.bases.len() {
            if at == ancestor {
                return true;
            }
            let Base::Class(base) = self.base(at) else {
                return false;
            };
            at = base;
        }
        false
    }
}

fn text_of(snapshot: &SemanticSnapshot, name: NodeId) -> Option<&str> {
    snapshot.nodes[name.0 as usize].text.as_ref()?.as_utf8()
}

/// What a mention of a class's name does with the class.
enum Use {
    Makes(NodeId),
    /// Declares it, extends it, types something by it, tests it or reads a
    /// static member: nothing that could make one.
    Names,
    Other,
}

fn use_of(probe: &FuncBuilder<'_>, mention: NodeId) -> Use {
    let Some(mut parent) = probe.syntactic_parent(mention) else {
        return Use::Other;
    };
    let mut at = mention;
    // `ns.H` names what `H` does.
    if probe
        .member_reference(parent)
        .is_some_and(|member| member.key == at && !member.indexed)
    {
        at = parent;
        let Some(above) = probe.syntactic_parent(at) else {
            return Use::Other;
        };
        parent = above;
    }
    let Some(kind) = probe.kind_of(parent) else {
        return Use::Other;
    };
    if syntax::is_type_node(kind) {
        return Use::Names;
    }
    match kind {
        syntax::NEW_EXPRESSION if probe.children(parent).first() == Some(&at) => Use::Makes(parent),
        syntax::QUALIFIED_NAME
        | syntax::IMPORT_CLAUSE
        | syntax::IMPORT_SPECIFIER
        | syntax::EXPORT_SPECIFIER
        | syntax::EXPRESSION_WITH_TYPE_ARGUMENTS => Use::Names,
        syntax::CLASS_DECLARATION | syntax::CLASS_EXPRESSION
            if probe.name_node(parent) == Some(at) =>
        {
            Use::Names
        }
        syntax::BINARY_EXPRESSION => match probe.children(parent)[..] {
            [_, operator, right]
                if right == at && probe.kind_of(operator) == Some(syntax::INSTANCEOF_KEYWORD) =>
            {
                Use::Names
            }
            _ => Use::Other,
        },
        syntax::PROPERTY_ACCESS_EXPRESSION => match probe.member_access_key(parent) {
            Some((object, key)) if object == at && !key.is_name("prototype") => Use::Names,
            _ => Use::Other,
        },
        _ => Use::Other,
    }
}

fn decorated(probe: &FuncBuilder<'_>, class: NodeId) -> bool {
    probe
        .children(class)
        .iter()
        .any(|&child| probe.kind_of(child) == Some(syntax::DECORATOR))
}

/// Whether a static member does more with its `this`, the class, than read a
/// member of it: `new this()` makes whichever class it was called on.
fn passes_its_class_on(probe: &FuncBuilder<'_>, class: NodeId) -> bool {
    probe
        .children(class)
        .into_iter()
        .filter(|&member| {
            is_static_member(probe.snapshot, member)
                || probe.kind_of(member) == Some(syntax::CLASS_STATIC_BLOCK)
        })
        .any(|member| {
            let mut nodes = Vec::new();
            probe.subtree(member, &mut nodes);
            nodes.into_iter().any(|at| {
                probe.kind_of(at) == Some(syntax::THIS_KEYWORD)
                    && !probe
                        .syntactic_parent(at)
                        .and_then(|parent| probe.member_access_key(parent))
                        .is_some_and(|(object, key)| object == at && !key.is_name("prototype"))
            })
        })
}

/// Whether `access` reads `x.constructor`, the class of `x`, for more than its
/// name or a comparison.
fn hands_out_a_constructor(probe: &FuncBuilder<'_>, access: NodeId) -> bool {
    let Some((_, key)) = probe.member_access_key(access) else {
        return false;
    };
    key.is_name("constructor")
        && !probe
            .syntactic_parent(access)
            .is_some_and(|parent| match probe.kind_of(parent) {
                Some(syntax::PROPERTY_ACCESS_EXPRESSION) => probe
                    .member_access_key(parent)
                    .is_some_and(|(_, key)| key.is_name("name")),
                Some(syntax::BINARY_EXPRESSION) => {
                    probe.children(parent).get(1).is_some_and(|&operator| {
                        matches!(
                            probe.kind_of(operator),
                            Some(
                                syntax::EQUALS_EQUALS_EQUALS_TOKEN
                                    | syntax::EXCLAMATION_EQUALS_EQUALS_TOKEN
                                    | syntax::EQUALS_EQUALS_TOKEN
                                    | syntax::EXCLAMATION_EQUALS_TOKEN
                            )
                        )
                    })
                }
                _ => false,
            })
}

/// How a run of statements leaves the field of the object it was given.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Left {
    /// Written on every path that comes out, or no path does.
    Written,
    /// Not written yet, and nobody else has seen the object.
    Private,
    /// Read, or shown to code that could read it.
    Seen,
}

/// The question for one field.
struct Proof<'p, 's> {
    probe: &'p FuncBuilder<'s>,
    classes: &'p Classes<'s>,
    declaring: NodeId,
    key: &'p PropertyKey,
}

impl Proof<'_, '_> {
    /// Whether every object that has the field is written before it is shown.
    fn holds(&self) -> bool {
        if self.classes.deleted.contains(self.key) {
            return false;
        }
        self.classes
            .bases
            .iter()
            .map(|(class, _)| *class)
            .filter(|&class| self.classes.descends(class, self.declaring))
            .filter(|&class| {
                !self
                    .probe
                    .node(class)
                    .modifiers
                    .contains(Modifiers::ABSTRACT)
            })
            .all(|class| match self.constructed(class) {
                (Left::Written, _) => true,
                (Left::Seen, _) => false,
                (Left::Private, watched) => {
                    !self.classes.unseen.contains(&class)
                        && self.classes.chain(class).is_some_and(|chain| {
                            chain.iter().all(|at| !self.classes.remade.contains(at))
                        })
                        && self.classes.made.get(&class).is_none_or(|sites| {
                            sites
                                .iter()
                                .all(|&site| self.finished(class, site, watched))
                        })
                }
            })
    }

    /// The field once `new class()` has run: every initializer and constructor
    /// of the chain, the base's first. And whether the object then holds a
    /// function that uses it.
    fn constructed(&self, class: NodeId) -> (Left, bool) {
        let Some(chain) = self.classes.chain(class) else {
            return (Left::Seen, true);
        };
        let mut run = Run::new(self, class, Receiver::This);
        let mut left = Left::Private;
        for &at in chain.iter().rev() {
            for member in self.probe.children(at) {
                if self.probe.kind_of(member) != Some(syntax::PROPERTY_DECLARATION)
                    || is_static_member(self.probe.snapshot, member)
                {
                    continue;
                }
                let initializer = self
                    .probe
                    .child_slots::<5>(member)
                    .and_then(|slots| slots[4]);
                if left == Left::Private
                    && let Some(initializer) = initializer
                {
                    if run.shows(initializer) || run.receiver.is(self.probe, initializer) {
                        return (Left::Seen, true);
                    }
                    run.watched |= enters_a_function(self.probe.kind_of(initializer))
                        && run.receiver.in_subtree(self.probe, initializer);
                }
                // Declaring it again defines it again: as `undefined`, unless
                // it says what as, or only `declare`s it.
                if at != self.declaring
                    && !matches!(self.key, PropertyKey::Private(_))
                    && self.classes.descends(at, self.declaring)
                    && self.probe.member_key(member).as_ref() == Some(self.key)
                    && !self
                        .probe
                        .node(member)
                        .modifiers
                        .contains(Modifiers::DECLARE)
                {
                    if initializer.is_none() {
                        return (Left::Seen, true);
                    }
                    left = Left::Written;
                }
            }
            if left == Left::Written {
                continue;
            }
            if let Some(constructor) = the_constructor_declared_by(self.probe, at) {
                left = run.body(constructor);
                if left == Left::Seen {
                    return (left, true);
                }
            }
        }
        (left, run.watched)
    }

    /// Whether the statements after `const h = new class()` write the field
    /// before anything but them can read `h`, which holds a function that
    /// could where it is `watched`.
    fn finished(&self, class: NodeId, site: NodeId, watched: bool) -> bool {
        let probe = self.probe;
        let parent = |at: NodeId| probe.syntactic_parent(at);
        let Some(declaration) = parent(site)
            .filter(|&at| probe.kind_of(at) == Some(syntax::VARIABLE_DECLARATION))
            .filter(|&at| probe.declaration_kind(at) != nts_semantic_schema::VariableKind::Var)
        else {
            return false;
        };
        let Some([Some(name), _, _, Some(made)]) = probe.child_slots::<4>(declaration) else {
            return false;
        };
        let Some(symbol) = probe
            .node(name)
            .symbol
            .filter(|_| made == site && probe.kind_of(name) == Some(syntax::IDENTIFIER))
        else {
            return false;
        };
        let Some(list) =
            parent(declaration).filter(|&list| probe.children(list).last() == Some(&declaration))
        else {
            return false;
        };
        let Some(statement) =
            parent(list).filter(|&at| probe.kind_of(at) == Some(syntax::VARIABLE_STATEMENT))
        else {
            return false;
        };
        let Some(block) = parent(statement)
            .filter(|&at| matches!(probe.kind_of(at), Some(syntax::BLOCK | syntax::SOURCE_FILE)))
        else {
            return false;
        };
        let statements = probe.children(block);
        let Some(first) = statements.iter().position(|&at| at == statement) else {
            return false;
        };
        let after = &statements[first + 1..];
        let mut run = Run::new(self, class, Receiver::Name(symbol));
        run.watched = watched;
        let Some(written) = run.written_by(after) else {
            return false;
        };
        // A function that names `h` and exists before the write can read it,
        // from any call the statements up to the write make, and after one of
        // them throws, unless that ends the program.
        let named = self.classes.published.contains(&symbol)
            || self.mentions(symbol, name).any(|mention| {
                self.runs_apart(mention, block)
                    && !after[written..]
                        .iter()
                        .any(|&later| self.made_by(mention, later))
            });
        if !named {
            return true;
        }
        run.watched = true;
        probe.kind_of(block) == Some(syntax::SOURCE_FILE) && run.written_by(after) == Some(written)
    }

    /// Every place the source names what `name` declares, `{ h }` included.
    fn mentions(&self, symbol: SymbolId, name: NodeId) -> impl Iterator<Item = NodeId> {
        let snapshot = self.probe.snapshot;
        let listed = text_of(snapshot, name).and_then(|name| self.classes.listed.get(name));
        snapshot
            .mentions_of(symbol)
            .iter()
            .chain(listed.into_iter().flatten())
            .copied()
    }

    /// Whether `mention` is in a function or a class of `block`'s, which runs
    /// when something calls it.
    fn runs_apart(&self, mention: NodeId, block: NodeId) -> bool {
        let mut at = mention;
        while at != block {
            if enters_a_function(self.probe.kind_of(at)) {
                return true;
            }
            let Some(parent) = self.probe.syntactic_parent(at) else {
                return true;
            };
            at = parent;
        }
        false
    }

    /// Whether the function around `mention` first exists when `statement`
    /// runs. A declared function exists from the start of its block.
    fn made_by(&self, mention: NodeId, statement: NodeId) -> bool {
        let mut at = mention;
        loop {
            if self.probe.kind_of(at) == Some(syntax::FUNCTION_DECLARATION) {
                return false;
            }
            if at == statement {
                return true;
            }
            let Some(parent) = self.probe.syntactic_parent(at) else {
                return false;
            };
            at = parent;
        }
    }

    /// The method `key` of an object made by `new class()`, where it is one
    /// body that runs to its end when called.
    fn method(&self, class: NodeId, call: NodeId, key: &PropertyKey) -> Option<NodeId> {
        let probe = self.probe;
        // A private name is its class's own, whatever a subclass calls its.
        let from = match key {
            PropertyKey::Private(_) => vec![probe.enclosing_class(call)?],
            _ => self.classes.chain(class)?,
        };
        let found = from.into_iter().find_map(|class| {
            probe.children(class).into_iter().find(|&member| {
                !is_static_member(probe.snapshot, member)
                    && probe.kind_of(member) != Some(syntax::DECORATOR)
                    && probe.member_key(member).as_ref() == Some(key)
            })
        })?;
        let method = probe.implementation_of(found);
        let child = |name| nts_semantic_schema::walk::child(probe.snapshot, method, name);
        (probe.kind_of(method) == Some(syntax::METHOD_DECLARATION)
            && !probe.node(method).modifiers.contains(Modifiers::ASYNC)
            && child("asteriskToken").is_none()
            && !decorated(probe, method))
        .then_some(method)
    }
}

/// One object being written, known here as `receiver`.
struct Run<'r, 'p, 's> {
    proof: &'r Proof<'p, 's>,
    /// The class of the object, which decides what a method call runs.
    class: NodeId,
    receiver: Receiver,
    /// The name the object was given, which a method can use as well.
    name: Receiver,
    /// Whether a function out of sight can read the object, and so any call
    /// could.
    watched: bool,
    calls: Vec<NodeId>,
}

impl<'r, 'p, 's> Run<'r, 'p, 's> {
    fn new(proof: &'r Proof<'p, 's>, class: NodeId, receiver: Receiver) -> Self {
        Self {
            proof,
            class,
            receiver,
            name: receiver,
            watched: false,
            calls: Vec::new(),
        }
    }

    /// How many of `statements` it takes to write the field unseen.
    fn written_by(&mut self, statements: &[NodeId]) -> Option<usize> {
        for (at, &statement) in statements.iter().enumerate() {
            match self.statement(statement) {
                Left::Written => return Some(at + 1),
                Left::Private => {}
                Left::Seen => return None,
            }
        }
        None
    }

    fn all(&mut self, statements: &[NodeId]) -> Left {
        for &statement in statements {
            let left = self.statement(statement);
            if left != Left::Private {
                return left;
            }
        }
        Left::Private
    }

    /// The body of a constructor or a method, whose `this` is the object.
    fn body(&mut self, function: NodeId) -> Left {
        let probe = self.proof.probe;
        if self.calls.contains(&function) || self.calls.len() > 16 {
            return Left::Seen;
        }
        let Some(body) = nts_semantic_schema::walk::child(probe.snapshot, function, "body") else {
            return Left::Seen;
        };
        if self.name != Receiver::This && self.name.in_subtree(probe, function) {
            return Left::Seen;
        }
        let receiver = std::mem::replace(&mut self.receiver, Receiver::This);
        self.calls.push(function);
        let left = if parameters_of(probe, function)
            .into_iter()
            .any(|parameter| self.shows(parameter))
        {
            Left::Seen
        } else {
            self.all(&probe.children(body))
        };
        self.calls.pop();
        self.receiver = receiver;
        left
    }

    fn statement(&mut self, statement: NodeId) -> Left {
        let probe = self.proof.probe;
        self.watched |= runs(probe, statement, |at| {
            enters_a_function(probe.kind_of(at))
                && self.receiver.in_subtree(probe, at)
                && stored_whole(probe, at, self.receiver)
        });
        match probe.kind_of(statement) {
            Some(syntax::BLOCK) => self.all(&probe.children(statement)),
            Some(syntax::IF_STATEMENT) => {
                let children = probe.children(statement);
                let [condition, ref arms @ ..] = children[..] else {
                    return Left::Seen;
                };
                if self.shows(condition) {
                    return Left::Seen;
                }
                let arms: Vec<_> = arms.iter().map(|&arm| self.statement(arm)).collect();
                if arms.contains(&Left::Seen) {
                    Left::Seen
                } else if arms == [Left::Written; 2] {
                    Left::Written
                } else {
                    Left::Private
                }
            }
            Some(syntax::EXPRESSION_STATEMENT) => {
                let children = probe.children(statement);
                children
                    .first()
                    .map_or(Left::Seen, |&expression| self.expression(expression))
            }
            // Nothing holds the object once this leaves.
            Some(syntax::THROW_STATEMENT) if !self.watched && !self.shows(statement) => {
                Left::Written
            }
            Some(syntax::RETURN_STATEMENT)
                if self.receiver != Receiver::This && !self.watched && !self.shows(statement) =>
            {
                Left::Written
            }
            // The one who made or called for the object goes on with it.
            _ if self.receiver == Receiver::This
                && runs(probe, statement, |at| {
                    probe.kind_of(at) == Some(syntax::RETURN_STATEMENT)
                }) =>
            {
                Left::Seen
            }
            _ if self.shows(statement) => Left::Seen,
            _ => Left::Private,
        }
    }

    fn expression(&mut self, expression: NodeId) -> Left {
        let probe = self.proof.probe;
        let expression = probe.through_parentheses(expression);
        if self.writes(expression) {
            return if self.shows(expression) {
                Left::Seen
            } else {
                Left::Written
            };
        }
        let called = probe
            .call_site(expression)
            .filter(|site| !site.optional)
            .and_then(|site| probe.member_access_key(site.callee))
            .filter(|(object, _)| self.receiver.is(probe, *object));
        let Some((_, key)) = called else {
            return if self.shows(expression) {
                Left::Seen
            } else {
                Left::Private
            };
        };
        if probe
            .arguments_of(expression)
            .into_iter()
            .any(|argument| self.receiver.is(probe, argument) || self.shows(argument))
        {
            return Left::Seen;
        }
        match self.proof.method(self.class, expression, &key) {
            Some(method) => self.body(method),
            None => Left::Seen,
        }
    }

    /// Whether `expression` is an assignment of the field, `a.t = v`, or one
    /// that passes the value on, `a.u = a.t = v`.
    fn writes(&self, expression: NodeId) -> bool {
        let probe = self.proof.probe;
        let mut at = expression;
        while let Some((left, right)) = self.assignment(at) {
            if self.is_the_field(left) && self.names_its_own(left) {
                return true;
            }
            at = probe.through_parentheses(right);
        }
        false
    }

    fn assignment(&self, at: NodeId) -> Option<(NodeId, NodeId)> {
        let probe = self.proof.probe;
        if probe.kind_of(at) != Some(syntax::BINARY_EXPRESSION) {
            return None;
        }
        let [left, operator, right] = probe.children(at)[..] else {
            return None;
        };
        (probe.kind_of(operator) == Some(syntax::EQUALS_TOKEN)).then_some((left, right))
    }

    fn is_the_field(&self, access: NodeId) -> bool {
        self.proof
            .probe
            .member_access_key(access)
            .is_some_and(|(object, key)| {
                key == *self.proof.key && self.receiver.is(self.proof.probe, object)
            })
    }

    /// Whether `access` is written where a private name is the field's: a
    /// subclass can have one that is spelled the same.
    fn names_its_own(&self, access: NodeId) -> bool {
        !matches!(self.proof.key, PropertyKey::Private(_))
            || self.proof.probe.enclosing_class(access) == Some(self.proof.declaring)
    }

    /// Whether running `at` reads the field, or lets other code see the object,
    /// under a second name among them.
    fn shows(&self, at: NodeId) -> bool {
        exposes(self.proof.probe, at, self.receiver)
            || runs(self.proof.probe, at, |at| {
                self.receiver.is(self.proof.probe, at)
                    && stored_whole(self.proof.probe, at, self.receiver)
            })
            || self.reads(at)
            || self.watched && calls_out(self.proof.probe, at)
    }

    fn reads(&self, root: NodeId) -> bool {
        let probe = self.proof.probe;
        let mut pending = vec![root];
        while let Some(at) = pending.pop() {
            if enters_a_function(probe.kind_of(at)) {
                continue;
            }
            if let Some((left, right)) = self.assignment(at)
                && self.is_the_field(left)
            {
                pending.push(right);
                continue;
            }
            if self.is_the_field(at) {
                return true;
            }
            pending.extend(probe.children(at));
        }
        false
    }
}

/// Whether running `root` runs a node `test` picks, itself included, without
/// entering a function.
fn runs(probe: &FuncBuilder<'_>, root: NodeId, test: impl Fn(NodeId) -> bool) -> bool {
    let mut pending = vec![root];
    while let Some(at) = pending.pop() {
        if test(at) {
            return true;
        }
        if !enters_a_function(probe.kind_of(at)) {
            pending.extend(probe.children(at));
        }
    }
    false
}

fn enters_a_function(kind: Option<u16>) -> bool {
    super::names_a_body(kind)
        || kind == Some(syntax::CONSTRUCTOR)
        || kind.is_some_and(declares_a_class)
}

/// Whether running `root` can run code of the program's that is not in it.
fn calls_out(probe: &FuncBuilder<'_>, root: NodeId) -> bool {
    // `new Map()` runs the library's own.
    let library = |at| {
        probe.kind_of(at) == Some(syntax::NEW_EXPRESSION)
            && probe.arguments_of(at).is_empty()
            && probe
                .children(at)
                .first()
                .is_some_and(|&made| probe.builtin_global_reference(made).is_some())
    };
    runs(probe, root, |at| {
        !library(at)
            && matches!(
                probe.kind_of(at),
                Some(
                    syntax::CALL_EXPRESSION
                        | syntax::NEW_EXPRESSION
                        | syntax::TAGGED_TEMPLATE_EXPRESSION
                        | syntax::AWAIT_EXPRESSION
                        | syntax::YIELD_EXPRESSION
                        | syntax::FOR_OF_STATEMENT
                        | syntax::SPREAD_ELEMENT
                        | syntax::TEMPLATE_EXPRESSION
                )
            )
            || probe.is_accessor_property(at)
    })
}

/// The fields of `layouts` that are null until the program writes them, by the
/// class the layout says declares each.
pub(super) fn references(
    snapshot: &super::LoweringSnapshot<'_>,
    layouts: &[super::Layout],
) -> FxHashSet<(TypeId, PropertyKey)> {
    let probe = FuncBuilder::probe(snapshot);
    if probe.unset_fields().declarations.is_empty() {
        return FxHashSet::default();
    }
    // Classes of one shape share a layout, whose fields name one of them.
    let unset = |layout: &super::Layout, name: &PropertyKey| {
        layout
            .types
            .iter()
            .filter_map(|&ty| interfaces::property(probe.snapshot, ty, name))
            .any(|property| probe.starts_unset(property))
    };
    layouts
        .iter()
        .flat_map(|layout| {
            layout
                .fields
                .iter()
                .filter(move |field| field.ty.is_managed() && unset(layout, &field.name))
        })
        .filter_map(|field| Some((field.declared_by?, field.name.clone())))
        .collect()
}

impl FuncBuilder<'_> {
    fn unset_fields(&self) -> &UnsetFields {
        self.snapshot
            .unset_fields
            .get_or_init(|| UnsetFields::collect(&FuncBuilder::probe(self.snapshot)))
    }

    /// What the fields that can be unset are called.
    pub(super) fn unset_names(&self) -> FxHashSet<&str> {
        self.unset_fields()
            .classes
            .keys()
            .filter_map(|key| match key {
                PropertyKey::Name(name) | PropertyKey::Private(name) => Some(name.as_str()),
                PropertyKey::Symbol(_) => None,
            })
            .collect()
    }

    /// Whether `property` is a field that can be read before it is written.
    pub(super) fn starts_unset(&self, property: &PropertyRecord) -> bool {
        property.kind == MemberKind::Field && self.unset_fields().declares(property)
    }

    /// Whether `property` is a field that only a promise writes. The program is
    /// seen to keep it, or every read of the field asks.
    pub(super) fn promises_a_write(&self, property: &PropertyRecord) -> bool {
        property.kind == MemberKind::Field
            && property
                .declaration
                .is_some_and(|at| promises_a_write(self.snapshot, at))
    }

    /// The `read` of a field's storage at `at`, as its consumer takes it.
    pub(super) fn narrowed_field(
        &mut self,
        at: NodeId,
        read: ValueId,
    ) -> Result<ValueId, Diagnostic> {
        if self.kept_member(at).is_some() {
            self.take_answer(at, read)
        } else if self.reads_an_unset_member(at) {
            self.claimed_field(at, read)
        } else {
            self.narrowed(at, read)
        }
    }

    /// [`Self::narrowed_field`] of a `read` that no other rule narrows.
    pub(super) fn claimed_field(
        &mut self,
        at: NodeId,
        read: ValueId,
    ) -> Result<ValueId, Diagnostic> {
        // What binds a name of a pattern says how the name holds it.
        if self.kind_of(at) == Some(syntax::BINDING_ELEMENT) {
            return Ok(read);
        }
        let tagged_union_field = matches!(&self.values[read.0 as usize].kind,
            OpKind::Call { callee: super::Callee::Direct(name), .. }
                if super::key_answers::is_fixed_field_answer(name));
        if !tagged_union_field && !self.reads_an_unset_member(at) {
            return Ok(read);
        }
        super::claimed_reads::narrowed(self, at, read)
    }

    /// `value.member` at `at`, where the arms of the union `value` is one of
    /// keep the member tagged for the `undefined` it can be, or as the plain
    /// value it is in every other. The answer is tagged.
    pub(super) fn field_with_unset_arms(
        &mut self,
        at: NodeId,
        value: ValueId,
        member: &str,
    ) -> Option<ValueId> {
        if !self.reads_an_unset_member(at) {
            return None;
        }
        let (tagged, plain): (Vec<_>, Vec<_>) = self
            .arm_slots(at, member)?
            .into_iter()
            .partition(|(_, ty)| *ty == HirType::Erased);
        let (first, held) = plain.first()?.clone();
        if tagged.is_empty() || plain.iter().any(|(_, ty)| *ty != held) {
            return None;
        }
        let declared =
            interfaces::property(self.snapshot, first.ty, &self.access_key(at, member)?)?.ty;
        let absent = self.absence_of_type(declared, &held, false);
        let origin = self.origin(at);
        let classes = plain
            .iter()
            .flat_map(|(arm, _)| self.classes_under(arm.ty))
            .collect();
        let is_plain = self.push(
            OpKind::InstanceOf {
                value,
                classes,
                test: ClassTest::Class,
            },
            HirType::Bool,
            origin.clone(),
        );
        let merge = self.new_block();
        let answer = self.push_block_param(merge, HirType::Erased, origin.clone());
        let (plainly, otherwise) = (self.new_block(), self.new_block());
        self.terminate(Terminator::Branch {
            cond: is_plain,
            then_target: plainly,
            then_args: Vec::new(),
            else_target: otherwise,
            else_args: Vec::new(),
        });
        for (block, arms, ty) in [(plainly, plain, held), (otherwise, tagged, HirType::Erased)] {
            self.switch_to(block);
            let read = self.push(
                OpKind::OpenFieldGet {
                    object: value,
                    arms: arms.into_iter().map(|(arm, _)| arm).collect(),
                },
                ty,
                origin.clone(),
            );
            let read = self.erased(read, absent, &origin);
            self.terminate(Terminator::Jump {
                target: merge,
                args: vec![read],
            });
        }
        self.switch_to(merge);
        Some(answer)
    }

    /// Whether `property`, held as a `held`, needs a tag for the `undefined`
    /// it starts as: a pointer is null for one absence and no more.
    pub(super) fn holds_its_unset_state(&self, property: &PropertyRecord, held: &HirType) -> bool {
        let parts = || self.parts_of(property.ty);
        self.starts_unset(property)
            && !matches!(held, HirType::NativePointer(_))
            && !parts().undefined
            && (!held.is_managed() || parts().null)
    }

    /// Whether `node`, a member access or a name in an object pattern, can
    /// read a field that is unset: off a class that has it, or off a structural
    /// type that such a class fits.
    pub(super) fn reads_an_unset_member(&self, node: NodeId) -> bool {
        let unset = self.unset_fields();
        !unset.declarations.is_empty()
            && self
                .members_behind(node)
                .into_iter()
                .any(|(face, property)| {
                    self.starts_unset(property) || self.stands_for_an_unset_field(face, property)
                })
    }

    /// Whether `property` of the structural type `face` is a field that can be
    /// unset in some class of that shape.
    fn stands_for_an_unset_field(&self, face: TypeId, property: &PropertyRecord) -> bool {
        property.kind == MemberKind::Field
            && property
                .declaration
                .is_none_or(|at| !declares_a_class_field(self.kind_of(at)))
            && self
                .unset_fields()
                .classes
                .get(&property.name)
                .is_some_and(|holders| holders.iter().any(|&at| self.fits(at, face)))
    }

    /// Each type `node` can read a member off, and the member: every arm of a
    /// union has its own.
    fn members_behind(&self, node: NodeId) -> Vec<(TypeId, &PropertyRecord)> {
        let read = if self.kind_of(node) == Some(syntax::BINDING_ELEMENT) {
            self.syntactic_parent(node)
                .filter(|&at| self.kind_of(at) == Some(syntax::OBJECT_BINDING_PATTERN))
                .zip(
                    super::binding_element_parts(self, node)
                        .and_then(|(property, _, _)| self.property_key(property)),
                )
        } else {
            self.member_access_key(node)
        };
        let Some((receiver, key)) = read else {
            return Vec::new();
        };
        let Some(&face) = self.snapshot.node_types.get(&receiver) else {
            return Vec::new();
        };
        self.object_types_a_value_may_be(face)
            .into_iter()
            .filter_map(|face| {
                let face = self.substitution.instance_of(face).unwrap_or(face);
                Some((face, interfaces::property(self.snapshot, face, &key)?))
            })
            .collect()
    }

    /// Whether a value of `class` has every member `face` requires.
    fn fits(&self, class: TypeId, face: TypeId) -> bool {
        let Some(TypeKind::Object { properties }) = self
            .snapshot
            .types
            .get(face.0 as usize)
            .map(|record| &record.kind)
        else {
            return false;
        };
        properties.iter().all(|wanted| {
            wanted.optional || interfaces::property(self.snapshot, class, &wanted.name).is_some()
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use nts_frontend_ts::Frontend;

    #[test]
    fn a_field_is_proved_only_where_every_object_is_written_unseen() {
        let config = camino::Utf8Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../tests/programs/a-field-written-before-it-is-shown/tsconfig.json");
        let snapshot = Frontend::new(env!("CARGO_MANIFEST_DIR"))
            .with_checkers(std::num::NonZeroU16::MIN)
            .snapshot(&config)
            .unwrap_or_else(|error| panic!("snapshot failed: {error:?}"));
        let snapshot = super::super::LoweringSnapshot::new(&snapshot);
        let probe = FuncBuilder::probe(&snapshot);
        let unset = UnsetFields::collect(&probe);
        let mut classes = 0;
        for at in (0..=u32::MAX)
            .zip(&snapshot.nodes)
            .map(|(at, _)| NodeId(at))
        {
            if !promises_a_write(&snapshot, at) {
                continue;
            }
            let name = probe
                .enclosing_class(at)
                .and_then(|class| probe.name_node(class))
                .and_then(|name| text_of(&snapshot, name))
                .unwrap_or_else(|| panic!("a class has a name"));
            let expected = name.starts_with("Un") || name == "Tested";
            assert_eq!(unset.declarations.contains(&at), expected, "{name}.value");
            classes += 1;
        }
        assert_eq!(classes, 27);
    }
}
