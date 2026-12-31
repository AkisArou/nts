//! A library namespace read as the source module that supplies it.
//!
//! A program that uses `Temporal` is checked against the library's
//! declarations: `Temporal.PlainTime` is an interface, and a variable whose
//! type constructs it. The provider's module holds the class of that name
//! ([`nts_semantic_schema::schema::SourceBuiltinModule`]). [`bind`] rewrites
//! lowering's copy of the snapshot into what the checker would have answered
//! had the program imported the module as a namespace: the namespace's name
//! denotes the module, each library class is the module's class, wherever a
//! type, a member or a call names it. So every later pass meets an ordinary
//! class, and none of them knows that a library declared it.
//!
//! A library symbol is recognised by its declarations: the library file and
//! the place in it. The application and its providers are checked apart, so
//! one declaration has a symbol in each. A program's own type of the same name
//! has other declarations, and a library interface the program adds members to
//! has more of them; neither is the provider's class.

use nts_diagnostics::{Digest, Span};
use nts_semantic_schema::{
    CallTarget, DeclarationSite, HeritageKind, Library, PropertyKey, PropertyRecord,
    SemanticSnapshot, SignatureId, SymbolFlags, SymbolId, TypeId, TypeKind,
    schema::SourceBuiltinModule, syntax, walk,
};
use rustc_hash::{FxHashMap, FxHashSet};

use super::{NodeId, instance_type_of};

mod arguments;
pub(super) mod constants;
mod narrowing;

/// How many arguments the library lets a program give each provider body it
/// calls. A provider's own parameters may go on past them, for what nts passes
/// itself, and an argument past the library's is dropped instead of filling one.
pub(super) type Arities = FxHashMap<NodeId, usize>;

/// Read each namespace a source module supplies as that module.
pub(super) fn bind(snapshot: &mut SemanticSnapshot) -> Arities {
    let mut arities = Arities::default();
    let links: Vec<_> = snapshot
        .source_builtin_modules
        .iter()
        .map(|(global, supplied)| (*global, supplied.clone()))
        .collect();
    for (global, supplied) in links {
        let Some(links) = Links::of(snapshot, global, &supplied) else {
            continue;
        };
        for (call, target) in &links.calls {
            let library = snapshot.call_targets[call].signature;
            let library = snapshot.signatures[library.0 as usize].parameters.len();
            if let Some(callee) = target.callee {
                let arity = arities.entry(callee).or_default();
                *arity = library.max(*arity);
            }
        }
        links.apply(snapshot);
    }
    arities
}

/// One declaration, by its library file rather than by the project that
/// checked it.
type Place<'a> = (&'a str, Digest, Span, u16);

fn place(snapshot: &SemanticSnapshot, site: DeclarationSite) -> Place<'_> {
    let source = &snapshot.declaration_sources[site.source.0 as usize];
    (source.path.as_str(), source.digest, site.span, site.kind)
}

/// What identifies a symbol the library alone declares.
fn identity(snapshot: &SemanticSnapshot, symbol: SymbolId) -> Option<Vec<Place<'_>>> {
    let record = &snapshot.symbols[symbol.0 as usize];
    (record.declarations.is_empty()
        && record.library.is_some()
        && !record.declaration_sites.is_empty())
    .then(|| {
        record
            .declaration_sites
            .iter()
            .map(|site| place(snapshot, *site))
            .collect()
    })
}

/// Where the library declares `symbol`, whatever a program adds to it.
fn library_places(
    snapshot: &SemanticSnapshot,
    symbol: SymbolId,
) -> impl Iterator<Item = Place<'_>> {
    snapshot.symbols[symbol.0 as usize]
        .declaration_sites
        .iter()
        .map(|site| place(snapshot, *site))
        .filter(|place| Library::of_path(place.0).is_some())
}

fn symbol_ids(snapshot: &SemanticSnapshot) -> impl Iterator<Item = SymbolId> {
    (0..snapshot.symbols.len()).filter_map(|at| u32::try_from(at).ok().map(SymbolId))
}

fn type_ids(snapshot: &SemanticSnapshot) -> impl Iterator<Item = TypeId> {
    (0..snapshot.types.len()).filter_map(|at| u32::try_from(at).ok().map(TypeId))
}

/// A class of the provider, and the library symbols that name it.
struct Class {
    /// The provider's class symbol and its declaration.
    symbol: SymbolId,
    declaration: NodeId,
    instance: TypeId,
    /// The type of the class as a value, and its construct signature.
    constructor: TypeId,
    signature: SignatureId,
    /// The library's symbols for the class, one per project that names it.
    library: FxHashSet<SymbolId>,
    /// The library's symbols for the interface of its constructor.
    constructors: FxHashSet<SymbolId>,
    /// Whether a program can name the class as a value.
    claimed: bool,
}

/// Everything the library's names of one namespace denote, in the provider.
struct Links {
    /// Where the namespace's name stands before a member the provider claims,
    /// and the module it then names. Any other use, the namespace held as a
    /// value or a member nothing provides, stays the library's and is refused
    /// as one.
    namespace: SymbolId,
    named: Vec<NodeId>,
    symbols: FxHashMap<SymbolId, SymbolId>,
    types: FxHashMap<TypeId, TypeId>,
    calls: Vec<(NodeId, CallTarget)>,
    /// Each class of the provider, and the instance that stands for the
    /// library's.
    classes: FxHashMap<SymbolId, TypeId>,
}

impl Links {
    fn of(
        snapshot: &SemanticSnapshot,
        global: SymbolId,
        supplied: &SourceBuiltinModule,
    ) -> Option<Self> {
        let module = &snapshot.modules[supplied.module.0 as usize];
        let namespace = snapshot.nodes[module.root.0 as usize].symbol?;
        let declared = global_places(snapshot, global);
        let globals: FxHashSet<SymbolId> = symbol_ids(snapshot)
            .filter(|&symbol| {
                snapshot.symbols[symbol.0 as usize].owner.is_none()
                    && global_places(snapshot, symbol) == declared
            })
            .collect();
        let classes = classes(snapshot, &globals, supplied);
        let mut symbols: FxHashMap<SymbolId, SymbolId> = FxHashMap::default();
        for class in classes.iter().filter(|class| class.claimed) {
            symbols.extend(class.library.iter().map(|symbol| (*symbol, class.symbol)));
        }
        let members = members(snapshot, &classes);
        symbols.extend(&members);
        let mut types = class_types(snapshot, &classes);
        types.extend(record_types(snapshot, &globals, &types));
        let calls = calls(snapshot, &classes, &members);
        Some(Self {
            namespace,
            named: named(snapshot, &globals, supplied),
            symbols,
            types,
            calls,
            classes: classes
                .iter()
                .map(|class| (class.symbol, class.instance))
                .collect(),
        })
    }

    fn apply(&self, snapshot: &mut SemanticSnapshot) {
        for node in &mut snapshot.nodes {
            if let Some(symbol) = &mut node.symbol
                && let Some(target) = self.symbols.get(symbol)
            {
                *symbol = *target;
            }
        }
        for name in &self.named {
            snapshot.nodes[name.0 as usize].symbol = Some(self.namespace);
        }
        for (library, target) in &self.symbols {
            snapshot.symbols[library.0 as usize].aliased = Some(*target);
        }
        for (call, target) in &self.calls {
            snapshot.call_targets.insert(*call, *target);
        }
        let interfaces = library_interfaces(snapshot, &self.types);
        rewrite(snapshot, &self.types);
        self.extend(snapshot);
        // A union of a library class and the provider's is that class alone,
        // and so is a union of such unions.
        let mut merged = 0;
        loop {
            let single = single_arms(snapshot);
            if single.len() == merged {
                break;
            }
            merged = single.len();
            rewrite(snapshot, &single);
        }
        inherit(snapshot, &self.classes.values().copied().collect());
        snapshot.node_types.extend(interfaces);
        narrowing::narrow(snapshot, &self.classes);
    }

    /// Give each class and interface that extends a library class the
    /// provider's as its base.
    ///
    /// A class that `implements` one is another object with the same members:
    /// the library's interface stays what it names, so nothing reads it by the
    /// provider class's layout and `instanceof` answers that it is not one.
    fn extend(&self, snapshot: &mut SemanticSnapshot) {
        let extending: Vec<TypeId> = snapshot
            .base_types
            .iter()
            .filter(|(ty, bases)| {
                bases
                    .first()
                    .is_some_and(|base| self.types.contains_key(base))
                    && extends(snapshot, **ty)
            })
            .map(|(ty, _)| *ty)
            .collect();
        for ty in extending {
            if let Some(base) = snapshot
                .base_types
                .get_mut(&ty)
                .and_then(|bases| bases.first_mut())
            {
                *base = self.types[base];
            }
        }
    }
}

/// The nodes where a program means the library's interface itself and not the
/// class behind it, with their types: its own declaration that adds members to
/// one, and what a class `implements`.
fn library_interfaces(
    snapshot: &SemanticSnapshot,
    types: &FxHashMap<TypeId, TypeId>,
) -> Vec<(NodeId, TypeId)> {
    snapshot
        .node_types
        .iter()
        .filter(|(node, ty)| types.contains_key(ty) && names_an_interface(snapshot, **node))
        .map(|(node, ty)| (*node, *ty))
        .collect()
}

fn names_an_interface(snapshot: &SemanticSnapshot, node: NodeId) -> bool {
    walk::kind_of(snapshot, node) == Some(syntax::INTERFACE_DECLARATION)
        || walk::parent(snapshot, node).is_some_and(|clause| {
            walk::kind_of(snapshot, clause) == Some(syntax::HERITAGE_CLAUSE)
                && HeritageKind::from_data(snapshot.nodes[clause.0 as usize].data)
                    == HeritageKind::Implements
        })
}

/// Whether `ty` is a class or interface with an `extends` clause, whose class
/// is then the first of its bases.
fn extends(snapshot: &SemanticSnapshot, ty: TypeId) -> bool {
    snapshot.types[ty.0 as usize]
        .symbol
        .into_iter()
        .flat_map(|symbol| &snapshot.symbols[symbol.0 as usize].declarations)
        .filter(|&&node| {
            matches!(
                walk::kind_of(snapshot, node),
                Some(
                    syntax::CLASS_DECLARATION
                        | syntax::CLASS_EXPRESSION
                        | syntax::INTERFACE_DECLARATION
                )
            )
        })
        .flat_map(|&class| walk::children(snapshot, class))
        .any(|clause| {
            walk::kind_of(snapshot, clause) == Some(syntax::HERITAGE_CLAUSE)
                && HeritageKind::from_data(snapshot.nodes[clause.0 as usize].data)
                    == HeritageKind::Extends
        })
}

/// A global's declarations of its value: what a program's own additions to
/// its types do not change.
fn global_places(snapshot: &SemanticSnapshot, symbol: SymbolId) -> Option<Vec<Place<'_>>> {
    let record = &snapshot.symbols[symbol.0 as usize];
    record.flags.contains(SymbolFlags::GLOBAL_VALUE).then(|| {
        record
            .value_provenance
            .iter()
            .flat_map(|provenance| &provenance.declarations)
            .filter(|declaration| declaration.library.is_some())
            .map(|declaration| place(snapshot, declaration.site))
            .collect()
    })
}

/// Each name of the namespace that a claimed member is read from.
fn named(
    snapshot: &SemanticSnapshot,
    globals: &FxHashSet<SymbolId>,
    supplied: &SourceBuiltinModule,
) -> Vec<NodeId> {
    let member = |name: NodeId| {
        let access = walk::parent(snapshot, name)?;
        let field = match walk::kind_of(snapshot, access)? {
            syntax::PROPERTY_ACCESS_EXPRESSION => "name",
            syntax::ELEMENT_ACCESS_EXPRESSION => "argumentExpression",
            syntax::QUALIFIED_NAME => "right",
            _ => return None,
        };
        let member = walk::child(snapshot, access, field)?;
        (member != name).then(|| walk::text_of(snapshot, member))?
    };
    (0..snapshot.nodes.len())
        .filter_map(|at| u32::try_from(at).ok().map(NodeId))
        .filter(|name| {
            snapshot.nodes[name.0 as usize]
                .symbol
                .is_some_and(|symbol| globals.contains(&symbol))
                && member(*name)
                    .is_some_and(|member| supplied.members.iter().any(|claimed| claimed == member))
        })
        .collect()
}

/// The classes the module exports under the names of the namespace's members.
fn classes(
    snapshot: &SemanticSnapshot,
    globals: &FxHashSet<SymbolId>,
    supplied: &SourceBuiltinModule,
) -> Vec<Class> {
    let module = &snapshot.modules[supplied.module.0 as usize];
    let mut classes = Vec::new();
    for (name, exported) in &module.exports {
        let symbol = walk::denoted(snapshot, *exported);
        let Some(declaration) = snapshot.symbols[symbol.0 as usize]
            .declarations
            .iter()
            .copied()
            .find(|&node| walk::kind_of(snapshot, node) == Some(syntax::CLASS_DECLARATION))
        else {
            continue;
        };
        let (Some(instance), Some((constructor, signature))) = (
            default_instance(snapshot, symbol, declaration),
            constructor_type(snapshot, symbol),
        ) else {
            continue;
        };
        let library: FxHashSet<SymbolId> = symbol_ids(snapshot)
            .filter(|&candidate| {
                let record = &snapshot.symbols[candidate.0 as usize];
                record.name.is_name(name)
                    && record.flags.contains(SymbolFlags::VARIABLE)
                    && record.owner.is_some_and(|owner| globals.contains(&owner))
                    && library_places(snapshot, candidate).next().is_some()
            })
            .collect();
        let constructors = snapshot
            .types
            .iter()
            .filter(|record| constructs(snapshot, &record.kind, &library))
            .filter_map(|record| record.symbol)
            .collect();
        classes.push(Class {
            symbol,
            declaration,
            instance,
            constructor,
            signature,
            library,
            constructors,
            claimed: supplied.members.contains(name),
        });
    }
    classes
}

/// Whether `kind` is a constructor's whose instances `library` names.
fn constructs(snapshot: &SemanticSnapshot, kind: &TypeKind, library: &FxHashSet<SymbolId>) -> bool {
    let TypeKind::Function(signature) = kind else {
        return false;
    };
    let signature = &snapshot.signatures[signature.0 as usize];
    signature.is_construct
        && snapshot.types[signature.return_type.0 as usize]
            .symbol
            .is_some_and(|symbol| library.contains(&symbol))
}

/// The one type of the class that stands for the library's, which has no
/// parameters: its instance type, or for a generic class the instantiation at
/// each parameter's default, else at its constraint.
fn default_instance(
    snapshot: &SemanticSnapshot,
    symbol: SymbolId,
    declaration: NodeId,
) -> Option<TypeId> {
    let arguments: Vec<Option<TypeId>> = walk::children(snapshot, declaration)
        .into_iter()
        .filter(|&child| walk::kind_of(snapshot, child) == Some(syntax::TYPE_PARAMETER))
        .map(|parameter| {
            let argument = walk::child(snapshot, parameter, "defaultType")
                .or_else(|| walk::child(snapshot, parameter, "constraint"))?;
            snapshot.node_types.get(&argument).copied()
        })
        .collect();
    if arguments.is_empty() {
        return instance_type_of(snapshot, declaration);
    }
    let arguments: Vec<TypeId> = arguments.into_iter().collect::<Option<_>>()?;
    type_ids(snapshot).find(|ty| {
        let record = &snapshot.types[ty.0 as usize];
        record.symbol == Some(symbol)
            && matches!(record.kind, TypeKind::Object { .. })
            && snapshot.type_arguments.get(ty) == Some(&arguments)
    })
}

/// Each library member, to the provider's member of that name on the same
/// side of the class.
fn members(snapshot: &SemanticSnapshot, classes: &[Class]) -> FxHashMap<SymbolId, SymbolId> {
    let mut provided: FxHashMap<(SymbolId, &PropertyKey, bool), SymbolId> = FxHashMap::default();
    let owners: FxHashSet<SymbolId> = classes.iter().map(|class| class.symbol).collect();
    for symbol in symbol_ids(snapshot) {
        let record = &snapshot.symbols[symbol.0 as usize];
        let (Some(owner), Some(&first)) = (record.owner, record.declarations.first()) else {
            continue;
        };
        if owners.contains(&owner) {
            let is_static = snapshot.nodes[first.0 as usize]
                .modifiers
                .contains(nts_semantic_schema::DeclarationModifiers::STATIC);
            provided.insert((owner, &record.name, is_static), symbol);
        }
    }
    let mut owner_of: FxHashMap<SymbolId, (SymbolId, bool)> = FxHashMap::default();
    for class in classes {
        owner_of.extend(class.library.iter().map(|at| (*at, (class.symbol, false))));
        if !class.claimed {
            continue;
        }
        owner_of.extend(
            class
                .constructors
                .iter()
                .map(|at| (*at, (class.symbol, true))),
        );
    }
    symbol_ids(snapshot)
        .filter_map(|symbol| {
            let record = &snapshot.symbols[symbol.0 as usize];
            // A static member is reached through the class's name alone.
            let &(class, is_static) = owner_of.get(&record.owner?)?;
            let target = provided.get(&(class, &record.name, is_static))?;
            Some((symbol, *target))
        })
        .collect()
}

fn class_types(snapshot: &SemanticSnapshot, classes: &[Class]) -> FxHashMap<TypeId, TypeId> {
    let mut types = FxHashMap::default();
    for ty in type_ids(snapshot) {
        let record = &snapshot.types[ty.0 as usize];
        let Some(symbol) = record.symbol else {
            continue;
        };
        for class in classes {
            if class.constructors.contains(&symbol) {
                types.insert(ty, class.constructor);
            } else if class.library.contains(&symbol)
                && !matches!(record.kind, TypeKind::TypeParameter { .. })
            {
                types.insert(ty, class.instance);
            }
        }
    }
    types
}

/// The namespace's records -- option bags and field objects -- that both
/// projects name: the type whose members the provider's capture holds stands
/// for each other one of the same declaration and arguments.
fn record_types(
    snapshot: &SemanticSnapshot,
    globals: &FxHashSet<SymbolId>,
    classes: &FxHashMap<TypeId, TypeId>,
) -> FxHashMap<TypeId, TypeId> {
    let mut groups: FxHashMap<String, Vec<TypeId>> = FxHashMap::default();
    for ty in type_ids(snapshot) {
        let owned = snapshot.types[ty.0 as usize]
            .symbol
            .and_then(|symbol| snapshot.symbols[symbol.0 as usize].owner)
            .is_some_and(|owner| globals.contains(&owner));
        if owned && !classes.contains_key(&ty) {
            groups
                .entry(description(snapshot, ty, 0))
                .or_default()
                .push(ty);
        }
    }
    let mut types = FxHashMap::default();
    for group in groups.values() {
        let Some(&known) = group
            .iter()
            .find(|ty| matches!(snapshot.types[ty.0 as usize].kind, TypeKind::Object { .. }))
        else {
            continue;
        };
        types.extend(
            group
                .iter()
                .filter(|ty| **ty != known)
                .map(|ty| (*ty, known)),
        );
    }
    types
}

/// `ty` in terms that two projects share: a library declaration by its place,
/// a primitive or literal by what it is. Any other type describes itself, so
/// it matches nothing of another project.
fn description(snapshot: &SemanticSnapshot, ty: TypeId, depth: u32) -> String {
    const NESTED: u32 = 8;
    let record = &snapshot.types[ty.0 as usize];
    if depth == NESTED {
        return format!("#{}", ty.0);
    }
    if let Some(places) = record.symbol.and_then(|symbol| identity(snapshot, symbol)) {
        let arguments: Vec<_> = snapshot
            .type_arguments
            .get(&ty)
            .into_iter()
            .flatten()
            .map(|argument| description(snapshot, *argument, depth + 1))
            .collect();
        return format!("{places:?}<{}>", arguments.join(","));
    }
    match &record.kind {
        TypeKind::Union(parts) => {
            let mut parts: Vec<_> = parts
                .iter()
                .map(|part| description(snapshot, *part, depth + 1))
                .collect();
            parts.sort_unstable();
            format!("({})", parts.join("|"))
        }
        kind @ (TypeKind::Any
        | TypeKind::Unknown
        | TypeKind::Never
        | TypeKind::Void
        | TypeKind::Undefined
        | TypeKind::Null
        | TypeKind::Boolean
        | TypeKind::Number
        | TypeKind::BigInt
        | TypeKind::String
        | TypeKind::Symbol
        | TypeKind::NonPrimitive
        | TypeKind::Literal(_)) => format!("{kind:?}"),
        _ => format!("#{}", ty.0),
    }
}

/// The calls and constructions whose selected declaration is the library's,
/// on the provider's body and its own parameters.
fn calls(
    snapshot: &SemanticSnapshot,
    classes: &[Class],
    members: &FxHashMap<SymbolId, SymbolId>,
) -> Vec<(NodeId, CallTarget)> {
    let mut bodies: FxHashMap<Place<'_>, NodeId> = FxHashMap::default();
    for (library, provided) in members {
        let body = snapshot.symbols[provided.0 as usize]
            .declarations
            .iter()
            .copied()
            .find(|&node| walk::child(snapshot, node, "body").is_some());
        let Some(body) = body else { continue };
        for site in &snapshot.symbols[library.0 as usize].declaration_sites {
            bodies.insert(place(snapshot, *site), body);
        }
    }
    let mut calls = Vec::new();
    for (&call, target) in &snapshot.call_targets {
        let (None, Some(site)) = (target.callee, target.declaration) else {
            continue;
        };
        let selected = place(snapshot, site);
        let callee = if selected.3 == syntax::CONSTRUCT_SIGNATURE {
            classes
                .iter()
                .filter(|class| class.claimed)
                .find(|class| {
                    class.constructors.iter().any(|&symbol| {
                        snapshot.symbols[symbol.0 as usize]
                            .declaration_sites
                            .iter()
                            .map(|site| place(snapshot, *site))
                            .any(|interface| {
                                (interface.0, interface.1) == (selected.0, selected.1)
                                    && interface.2.start <= selected.2.start
                                    && selected.2.end <= interface.2.end
                            })
                    })
                })
                .and_then(|class| constructor_of(snapshot, class))
        } else {
            bodies.get(&selected).and_then(|&body| {
                let signature = signature_of(snapshot, body)?;
                Some((body, signature))
            })
        };
        if let Some((callee, signature)) = callee {
            calls.push((
                call,
                CallTarget {
                    signature,
                    callee: Some(callee),
                    declaration: None,
                },
            ));
        }
    }
    calls
}

fn constructor_of(snapshot: &SemanticSnapshot, class: &Class) -> Option<(NodeId, SignatureId)> {
    let constructor = walk::children(snapshot, class.declaration)
        .into_iter()
        .find(|&member| {
            walk::kind_of(snapshot, member) == Some(syntax::CONSTRUCTOR)
                && walk::child(snapshot, member, "body").is_some()
        })?;
    Some((constructor, class.signature))
}

/// The type of the class `symbol` as a value, which the capture of a supplied
/// namespace records on it.
fn constructor_type(
    snapshot: &SemanticSnapshot,
    symbol: SymbolId,
) -> Option<(TypeId, SignatureId)> {
    let ty = snapshot.symbols[symbol.0 as usize].ty?;
    match snapshot.types[ty.0 as usize].kind {
        TypeKind::Function(signature) if snapshot.signatures[signature.0 as usize].is_construct => {
            Some((ty, signature))
        }
        _ => None,
    }
}

fn signature_of(snapshot: &SemanticSnapshot, declaration: NodeId) -> Option<SignatureId> {
    if let Some(signature) = snapshot.declared_signatures.get(&declaration) {
        return Some(*signature);
    }
    match snapshot.types[snapshot.node_types.get(&declaration)?.0 as usize].kind {
        TypeKind::Function(signature) => Some(signature),
        _ => None,
    }
}

/// Every type of the snapshot that names one of `types`, naming its target.
fn rewrite(snapshot: &mut SemanticSnapshot, types: &FxHashMap<TypeId, TypeId>) {
    let to = |ty: &mut TypeId| {
        if let Some(target) = types.get(ty) {
            *ty = *target;
        }
    };
    for record in &mut snapshot.types {
        match &mut record.kind {
            TypeKind::Object { properties } => {
                for property in properties {
                    to(&mut property.ty);
                }
            }
            TypeKind::Array(of) | TypeKind::KeyOf(of) => to(of),
            TypeKind::Tuple(tuple) => tuple.elements.iter_mut().for_each(to),
            TypeKind::Union(parts) => {
                parts.iter_mut().for_each(to);
                let mut seen = FxHashSet::default();
                parts.retain(|part| seen.insert(*part));
            }
            TypeKind::Intersection(parts) => parts.iter_mut().for_each(to),
            TypeKind::TypeParameter { constraint, .. } => constraint.iter_mut().for_each(to),
            TypeKind::Conditional {
                check,
                extends,
                true_type,
                false_type,
            } => {
                to(check);
                to(extends);
                true_type.iter_mut().chain(false_type).for_each(to);
            }
            TypeKind::IndexedAccess { object, index } => {
                to(object);
                to(index);
            }
            TypeKind::TemplateLiteral { types, .. } => types.iter_mut().for_each(to),
            TypeKind::Any
            | TypeKind::Evolving
            | TypeKind::Unknown
            | TypeKind::Never
            | TypeKind::Void
            | TypeKind::Undefined
            | TypeKind::Null
            | TypeKind::Boolean
            | TypeKind::Number
            | TypeKind::BigInt
            | TypeKind::String
            | TypeKind::Symbol
            | TypeKind::UniqueSymbol
            | TypeKind::NonPrimitive
            | TypeKind::Literal(_)
            | TypeKind::Function(_)
            | TypeKind::Structured
            | TypeKind::Unsupported { .. } => {}
        }
    }
    for signature in &mut snapshot.signatures {
        for parameter in &mut signature.parameters {
            to(&mut parameter.ty);
        }
        to(&mut signature.return_type);
        signature.type_parameters.iter_mut().for_each(to);
        signature.this_type.iter_mut().for_each(to);
        if let Some(predicate) = &mut signature.type_predicate {
            predicate.narrowed_to.iter_mut().for_each(to);
        }
    }
    for index in snapshot.index_signatures.values_mut().flatten() {
        to(&mut index.key);
        to(&mut index.value);
    }
    snapshot.type_arguments.values_mut().flatten().for_each(to);
    snapshot.node_types.values_mut().for_each(to);
    snapshot.bound_types.values_mut().for_each(to);
    for symbol in &mut snapshot.symbols {
        symbol.ty.iter_mut().for_each(to);
    }
}

/// The unions left with one arm, each to what that arm is.
fn single_arms(snapshot: &SemanticSnapshot) -> FxHashMap<TypeId, TypeId> {
    let arm = |ty: TypeId| match &snapshot.types[ty.0 as usize].kind {
        TypeKind::Union(parts) => match parts.as_slice() {
            [only] if *only != ty => Some(*only),
            _ => None,
        },
        _ => None,
    };
    type_ids(snapshot)
        .filter_map(|ty| {
            let mut at = arm(ty)?;
            for _ in 0..snapshot.types.len() {
                let Some(next) = arm(at) else { break };
                at = next;
            }
            Some((ty, at))
        })
        .collect()
}

/// A program's subclass of a library class was captured with the members the
/// library declares: data members that no source declares. It inherits the
/// provider class's accessors, methods and storage instead.
fn inherit(snapshot: &mut SemanticSnapshot, instances: &FxHashSet<TypeId>) {
    let mut inherited: Vec<(TypeId, Vec<PropertyRecord>)> = Vec::new();
    for ty in type_ids(snapshot) {
        if instances.contains(&ty) {
            continue;
        }
        let TypeKind::Object { properties } = &snapshot.types[ty.0 as usize].kind else {
            continue;
        };
        let Some(base) = provided_base(snapshot, ty, instances) else {
            continue;
        };
        let TypeKind::Object { properties: base } = &snapshot.types[base.0 as usize].kind else {
            continue;
        };
        let mut members: Vec<PropertyRecord> = properties
            .iter()
            .filter(|member| member.own || member.declaration.is_some())
            .cloned()
            .collect();
        let taken: FxHashSet<&PropertyKey> = members.iter().map(|member| &member.name).collect();
        let rest: Vec<_> = base
            .iter()
            .filter(|member| !taken.contains(&member.name))
            .map(|member| PropertyRecord {
                own: false,
                ..member.clone()
            })
            .collect();
        drop(taken);
        members.extend(rest);
        inherited.push((ty, members));
    }
    for (ty, members) in inherited {
        snapshot.types[ty.0 as usize].kind = TypeKind::Object {
            properties: members,
        };
    }
}

fn provided_base(
    snapshot: &SemanticSnapshot,
    ty: TypeId,
    instances: &FxHashSet<TypeId>,
) -> Option<TypeId> {
    let mut seen = FxHashSet::default();
    let mut pending = vec![ty];
    while let Some(ty) = pending.pop() {
        for &base in snapshot.base_types.get(&ty).into_iter().flatten() {
            if instances.contains(&base) {
                return Some(base);
            }
            if seen.insert(base) {
                pending.push(base);
            }
        }
    }
    None
}
