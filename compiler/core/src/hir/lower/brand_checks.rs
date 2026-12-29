//! Private-name brand checks: where an access to `#x` tests its receiver.
//!
//! In JavaScript `o.#x`, `o.#x = v` and `o.#m()` throw a `TypeError` unless
//! `o` carries the brand of the class whose body declares `#x`. TypeScript
//! makes a class with a private member nominal, so a receiver typed by such a
//! class is one of its instances, and the access needs no test, **except where
//! an object of another identity can be given that type.** Two routes exist:
//!
//! - a body that proves its `this` by layout (`FuncBuilder::receive_this`): a
//!   method taken as a value and called on another object
//!   (`c.access.call(s)`), or a `function` whose `this:` names a class. The
//!   layout test admits every object laid out as the class, a literal typed as
//!   it or another class sharing its shape among them;
//! - a plain-JavaScript source, whose literals the checker types by `JSDoc` and
//!   never checks against the class: a class that source can reach
//!   ([`javascript_reach`]), and no other.
//!
//! [`Plan`] decides, before raising reachability, which accesses take a test:
//! those whose receiver's class one of the routes reaches. Every other access
//! emits nothing, so ordinary code pays no test and no raising path. The test
//! is `instanceof` against the classes carrying the brand, the set `#x in o`
//! answers with ([`FuncBuilder::brand_classes`]), and its failure throws node's
//! `TypeError` for the access's form. [`settle`] then folds each test the
//! finished program proves: where every layout hosting a branded class hosts
//! only branded classes, and every layout test meeting the set stays inside it.
//!
//! [`FuncBuilder::receive_this`] refuses a body whose class one of the routes
//! reaches without [`Plan`] having seen it, so a new route fails closed.

use nts_semantic_schema::{NodeId, PropertyKey, TypeId, TypeKind};
use rustc_hash::{FxHashMap, FxHashSet};

use super::{
    Absent, ClassTest, Diagnostic, FuncBuilder, HirType, ManagedType, OpKind, Program, ValueId,
    class_symbol, syntax,
};

/// What a branded access reaches, which decides node's message.
#[derive(Clone, Debug)]
pub(super) enum Member {
    /// A private field: `Cannot read private member #x from an object whose
    /// class did not declare it`, or `write ... to` for a store.
    Field(String),
    /// A private method or accessor of the named class: `Receiver must be an
    /// instance of class C`, for every form.
    Method(String),
}

impl Member {
    pub(super) fn message(&self, write: bool) -> String {
        match self {
            Self::Field(name) if write => {
                format!(
                    "Cannot write private member {name} to an object whose class did not declare it"
                )
            }
            Self::Field(name) => {
                format!(
                    "Cannot read private member {name} from an object whose class did not declare it"
                )
            }
            Self::Method(class) => format!("Receiver must be an instance of class {class}"),
        }
    }
}

/// The test one access takes.
#[derive(Clone, Debug)]
pub(super) struct Check {
    /// The classes whose instances carry the brand.
    pub classes: Vec<TypeId>,
    /// The class whose body declares the name.
    pub owner: TypeId,
    pub member: Member,
}

/// Which classes a foreign object can be typed as, and the accesses that test
/// their receiver as a result.
#[derive(Default)]
pub(super) struct Plan {
    /// Class symbols: a class a by-layout body proves its `this` at, and its
    /// bases, which the object then reaches by an upcast.
    foreign: Foreign,
    /// Class symbols whose bodies declare an instance private member.
    branded: FxHashSet<u32>,
    checks: FxHashMap<NodeId, Check>,
}

#[derive(Default)]
enum Foreign {
    #[default]
    None,
    Some(FxHashSet<u32>),
}

impl Foreign {
    fn contains(&self, symbol: u32) -> bool {
        match self {
            Self::None => false,
            Self::Some(symbols) => symbols.contains(&symbol),
        }
    }
}

impl Plan {
    pub(super) fn new(probe: &FuncBuilder<'_>) -> Self {
        let mut plan = Self {
            foreign: foreign_classes(probe),
            ..Self::default()
        };
        let mut sets: FxHashMap<(TypeId, String), Vec<TypeId>> = FxHashMap::default();
        for at in all_nodes(probe) {
            let kind = probe.kind_of(at);
            if kind.is_some_and(super::declares_a_class)
                && let Some(ty) = probe.declared_instance_type(at)
                && let Some(symbol) = class_symbol(probe.snapshot, ty)
                && declares_an_instance_private_member(probe, at)
            {
                plan.branded.insert(symbol);
            }
            if matches!(plan.foreign, Foreign::None)
                || kind != Some(syntax::PROPERTY_ACCESS_EXPRESSION)
            {
                continue;
            }
            let Some(check) = check_of(probe, at, &plan.foreign, &mut sets) else {
                continue;
            };
            plan.checks.insert(at, check);
        }
        plan
    }

    /// The test an access takes, where it takes one.
    pub(super) fn check_at(&self, access: NodeId) -> Option<&Check> {
        self.checks.get(&access)
    }

    /// Whether a body proving its `this` at `class` by layout was foreseen,
    /// or needs no test: no class on its chain declares a private member.
    pub(super) fn foresees(&self, probe: &FuncBuilder<'_>, class: TypeId) -> bool {
        probe.hierarchy.ancestors(class).all(|here| {
            class_symbol(probe.snapshot, here).is_none_or(|symbol| {
                !self.branded.contains(&symbol) || self.foreign.contains(symbol)
            })
        })
    }
}

fn all_nodes(probe: &FuncBuilder<'_>) -> impl Iterator<Item = NodeId> {
    (0..probe.snapshot.nodes.len()).filter_map(|at| u32::try_from(at).ok().map(NodeId))
}

/// The classes a foreign object can be typed as, with their bases: those a
/// plain-JavaScript source can reach ([`javascript_reach`]), and those a
/// by-layout body proves its `this` at.
///
/// The second is the question [`FuncBuilder::receive_this`] asks, of every body
/// that can reach it: a function-like whose first `this` has a class type. A
/// class's own instance member reaches it only as a value, read anywhere other
/// than as the callee of a call; a direct call passes the receiver it was read
/// from.
fn foreign_classes(probe: &FuncBuilder<'_>) -> Foreign {
    let taken = methods_taken_as_values(probe);
    let mut marked = FxHashSet::default();
    for class in javascript_reach(probe) {
        for here in probe.hierarchy.ancestors(class) {
            marked.extend(class_symbol(probe.snapshot, here));
        }
    }
    for at in all_nodes(probe) {
        if !probe.kind_of(at).is_some_and(receives_a_this) {
            continue;
        }
        let class_member = probe
            .syntactic_parent(at)
            .and_then(|parent| probe.kind_of(parent))
            .is_some_and(super::declares_a_class);
        if class_member && !taken.contains(&at) {
            continue;
        }
        let Some(declared) = probe
            .node(at)
            .children
            .iter()
            .find_map(|child| probe.first_receiver_use(*child))
            .and_then(|read| probe.receiver_declared_type(read))
        else {
            continue;
        };
        let Some(HirType::Managed(ManagedType::Object(class))) = probe.represent(declared) else {
            continue;
        };
        for here in probe.hierarchy.ancestors(class) {
            marked.extend(class_symbol(probe.snapshot, here));
        }
    }
    if marked.is_empty() {
        Foreign::None
    } else {
        Foreign::Some(marked)
    }
}

/// The classes a plain-JavaScript source can type an object of its own as.
///
/// The checker types a JavaScript literal by its `JSDoc` and never checks it
/// against the class, so such an object can reach a private access typed by
/// the class without its brand. To be typed as a class, the object must meet
/// the class's type in the JavaScript source: named in `JSDoc`, or carried by
/// the type of something the source uses (a parameter of a function it calls,
/// a property it assigns). So the classes are, with no source code read:
///
/// - those declared in a JavaScript source, or in a module one imports,
///   directly or through others, since a type a module's declarations carry
///   comes from the modules it imports; a file with neither imports nor
///   exports counts as a script, whose classes are global;
/// - every class a type of a node of a JavaScript source mentions, through
///   properties, signatures, elements, members of unions and type arguments:
///   the `JSDoc` `import("./m").C` of a source that imports nothing.
///
/// A TypeScript class no JavaScript source can reach keeps its private
/// accesses direct.
fn javascript_reach(probe: &FuncBuilder<'_>) -> Vec<TypeId> {
    let snapshot = probe.snapshot;
    let javascript: FxHashSet<usize> = snapshot
        .sources
        .iter()
        .enumerate()
        .filter(|(_, source)| {
            [".js", ".mjs", ".cjs", ".jsx"]
                .iter()
                .any(|end| source.uri.ends_with(end))
        })
        .map(|(at, _)| at)
        .collect();
    if javascript.is_empty() {
        return Vec::new();
    }
    let file_of = |at: NodeId| probe.node(at).origin.location.file.0 as usize;
    // The files whose declarations a JavaScript source can see.
    let mut seen_files: FxHashSet<usize> = FxHashSet::default();
    let mut pending: Vec<usize> = Vec::new();
    for (at, module) in snapshot.modules.iter().enumerate() {
        let file = module.file.0 as usize;
        if javascript.contains(&file) || (module.imports.is_empty() && module.exports.is_empty()) {
            pending.push(at);
        }
    }
    let mut seen_modules = FxHashSet::default();
    while let Some(at) = pending.pop() {
        if !seen_modules.insert(at) {
            continue;
        }
        let module = &snapshot.modules[at];
        seen_files.insert(module.file.0 as usize);
        pending.extend(module.imports.iter().map(|import| import.0 as usize));
    }
    let mut classes = Vec::new();
    let mut types: Vec<TypeId> = Vec::new();
    for at in all_nodes(probe) {
        let file = file_of(at);
        if seen_files.contains(&file)
            && probe.kind_of(at).is_some_and(super::declares_a_class)
            && let Some(ty) = probe.declared_instance_type(at)
        {
            classes.push(ty);
        }
        if javascript.contains(&file)
            && let Some(&ty) = snapshot.node_types.get(&at)
        {
            types.push(ty);
        }
    }
    // Every class the JavaScript sources' types mention.
    let mut visited = FxHashSet::default();
    while let Some(ty) = types.pop() {
        if !visited.insert(ty) {
            continue;
        }
        if class_symbol(snapshot, ty).is_some()
            && let Some(HirType::Managed(ManagedType::Object(class))) = probe.represent(ty)
        {
            classes.push(class);
        }
        if let Some(arguments) = snapshot.type_arguments.get(&ty) {
            types.extend(arguments.iter().copied());
        }
        let Some(record) = snapshot.types.get(ty.0 as usize) else {
            continue;
        };
        match &record.kind {
            TypeKind::Object { properties } => types.extend(properties.iter().map(|p| p.ty)),
            TypeKind::Array(element) => types.push(*element),
            TypeKind::Tuple(tuple) => types.extend(tuple.elements.iter().copied()),
            TypeKind::Union(members) | TypeKind::Intersection(members) => {
                types.extend(members.iter().copied());
            }
            TypeKind::Function(signature) => {
                if let Some(signature) = snapshot.signatures.get(signature.0 as usize) {
                    types.extend(signature.parameters.iter().map(|p| p.ty));
                    types.push(signature.return_type);
                    types.extend(signature.this_type);
                }
            }
            _ => {}
        }
    }
    classes
}

const fn receives_a_this(kind: u16) -> bool {
    matches!(
        kind,
        syntax::FUNCTION_DECLARATION
            | syntax::FUNCTION_EXPRESSION
            | syntax::METHOD_DECLARATION
            | syntax::GET_ACCESSOR
            | syntax::SET_ACCESSOR
    )
}

/// The method declarations a reference reads as a value: every name whose
/// symbol a method declares, other than the declaration's own name and the
/// member of an access that is called.
fn methods_taken_as_values(probe: &FuncBuilder<'_>) -> FxHashSet<NodeId> {
    let mut taken = FxHashSet::default();
    for at in all_nodes(probe) {
        if !matches!(
            probe.kind_of(at),
            Some(syntax::IDENTIFIER | syntax::PRIVATE_IDENTIFIER | syntax::STRING_LITERAL)
        ) {
            continue;
        }
        let Some(symbol) = probe.node(at).symbol else {
            continue;
        };
        let Some(record) = probe.snapshot.symbols.get(symbol.0 as usize) else {
            continue;
        };
        let parent = probe.syntactic_parent(at);
        for declaration in &record.declarations {
            if probe.kind_of(*declaration) != Some(syntax::METHOD_DECLARATION)
                || parent == Some(*declaration)
            {
                continue;
            }
            let called = parent.is_some_and(|access| {
                matches!(
                    probe.kind_of(access),
                    Some(syntax::PROPERTY_ACCESS_EXPRESSION | syntax::ELEMENT_ACCESS_EXPRESSION)
                ) && probe.children(access).get(1) == Some(&at)
                    && probe.is_callee(access)
            });
            if !called {
                taken.insert(*declaration);
            }
        }
    }
    taken
}

fn declares_an_instance_private_member(probe: &FuncBuilder<'_>, class: NodeId) -> bool {
    probe.children(class).into_iter().any(|member| {
        !super::is_static_member(probe.snapshot, member)
            && probe
                .name_node(member)
                .is_some_and(|name| probe.kind_of(name) == Some(syntax::PRIVATE_IDENTIFIER))
    })
}

/// The test an access to a private instance member takes: where its receiver's
/// class is one a foreign object can be typed as.
fn check_of(
    probe: &FuncBuilder<'_>,
    access: NodeId,
    foreign: &Foreign,
    sets: &mut FxHashMap<(TypeId, String), Vec<TypeId>>,
) -> Option<Check> {
    let [object, name] = probe.children(access)[..] else {
        return None;
    };
    let text = probe.private_name_key(name)?;
    let Some(HirType::Managed(ManagedType::Object(receiver))) = probe.type_of(object) else {
        return None;
    };
    if !foreign.contains(class_symbol(probe.snapshot, receiver)?) {
        return None;
    }
    let (class, declaration) = probe.private_declaration_at(access, &text)?;
    if super::is_static_member(probe.snapshot, declaration) {
        return None;
    }
    let owner = probe.declared_instance_type(class)?;
    // #1605: a generic class's instantiations do not yet carry its brand.
    if super::is_a_generic_declaration(probe.snapshot, owner)
        || !(receiver == owner || probe.descends_from(receiver, owner))
    {
        return None;
    }
    let classes = sets
        .entry((owner, text.clone()))
        .or_insert_with(|| probe.brand_classes(owner, &text))
        .clone();
    if classes.is_empty() {
        return None;
    }
    let member = if probe.kind_of(declaration) == Some(syntax::PROPERTY_DECLARATION) {
        Member::Field(text)
    } else {
        Member::Method(
            probe
                .declared_name(class)
                .unwrap_or_else(|| "anonymous".to_owned()),
        )
    };
    Some(Check {
        classes,
        owner,
        member,
    })
}

impl FuncBuilder<'_> {
    /// The class whose body declares the private name `name` written at `at`,
    /// and that declaration: the innermost enclosing class declaring it, which
    /// is how the specification resolves a private name.
    pub(super) fn private_declaration_at(
        &self,
        at: NodeId,
        name: &str,
    ) -> Option<(NodeId, NodeId)> {
        let mut class = self.enclosing_class(at);
        while let Some(node) = class {
            if let Some(declaration) = self.children(node).into_iter().find(|member| {
                self.name_node(*member).is_some_and(|written| {
                    self.kind_of(written) == Some(syntax::PRIVATE_IDENTIFIER)
                        && self.private_name_key(written).as_deref() == Some(name)
                })
            }) {
                return Some((node, declaration));
            }
            class = self.enclosing_class(node);
        }
        None
    }

    /// The classes whose instances carry `owner`'s private name `name`:
    /// `owner` and every class under it, as the checker lists the name on each.
    /// The one set a brand check and `#name in o` test against.
    pub(super) fn brand_classes(&self, owner: TypeId, name: &str) -> Vec<TypeId> {
        let key = PropertyKey::Private(name.to_owned());
        let mut declaring: Vec<TypeId> = (0..self.snapshot.types.len())
            .filter_map(|at| u32::try_from(at).ok().map(TypeId))
            .filter(|ty| matches!(self.declares(*ty, &key), super::Declares::Always))
            .collect();
        self.carrying_the_brand(owner, &mut declaring);
        declaring
    }

    /// Keep, of the types declaring a private name, those carrying `owner`'s:
    /// a private name is scoped to the class body that declares it, so another
    /// class spelling `#name` the same declares a different name, while a
    /// subclass carries its base's.
    pub(super) fn carrying_the_brand(&self, owner: TypeId, declaring: &mut Vec<TypeId>) {
        declaring.retain(|ty| *ty == owner || self.descends_from(*ty, owner));
        declaring.sort_unstable_by_key(|ty| ty.0);
        declaring.dedup();
    }

    /// The test before a private member is reached on `receiver`, where the
    /// access takes one ([`Plan`]): node's `TypeError` for the form where the
    /// receiver does not carry the brand.
    pub(super) fn require_brand(
        &mut self,
        access: NodeId,
        receiver: ValueId,
        check: &Check,
        write: bool,
    ) -> Result<(), Diagnostic> {
        let origin = self.origin(access);
        // The test reads the class out of an erased value's reference; a
        // receiver typed as an object is erased for it first.
        let receiver = if self.values[receiver.0 as usize].ty == HirType::Erased {
            receiver
        } else {
            self.push(
                OpKind::Erase {
                    value: receiver,
                    absent: Absent::Impossible,
                    slots: Absent::Impossible,
                },
                HirType::Erased,
                origin.clone(),
            )
        };
        let carries = self.push(
            OpKind::InstanceOf {
                value: receiver,
                classes: check.classes.clone(),
                test: ClassTest::Class,
            },
            HirType::Bool,
            origin,
        );
        self.arrivals.pending_brand_tests.push(carries);
        let (rejected, accepted) = (self.new_block(), self.new_block());
        self.terminate(super::Terminator::Branch {
            cond: carries,
            then_target: accepted,
            then_args: Vec::new(),
            else_target: rejected,
            else_args: Vec::new(),
        });
        self.switch_to(rejected);
        self.throw_provided_error(access, "TypeError", &check.member.message(write))?;
        self.switch_to(accepted);
        Ok(())
    }

    /// Node's `TypeError` for a body whose `this` failed its layout test at
    /// `class`, where that failure decides the body's first effect: a brand
    /// check of `this` against a class at or under `class`, with nothing
    /// observable before it. The layout test admits every instance of `class`,
    /// so an object it rejects carries no brand at or under it either.
    pub(super) fn brand_failure_on_entry(&self, function: NodeId, class: TypeId) -> Option<String> {
        let modifiers = self.node(function).modifiers;
        if modifiers.contains(nts_semantic_schema::DeclarationModifiers::ASYNC)
            || modifiers.contains(nts_semantic_schema::DeclarationModifiers::GENERATOR)
        {
            return None;
        }
        let parameters = super::parameters_of(self, function);
        // Binding a simple parameter runs nothing; a pattern, a rest or a
        // default runs code before the body, which the test would precede.
        if parameters.iter().any(|parameter| {
            let children = self.children(*parameter);
            self.kind_of(*children.first().unwrap_or(parameter)) != Some(syntax::IDENTIFIER)
                || children
                    .iter()
                    .any(|child| self.kind_of(*child) == Some(syntax::DOT_DOT_DOT_TOKEN))
                || self.default_of(*parameter).is_some()
        }) {
            return None;
        }
        let body = self
            .children(function)
            .into_iter()
            .find(|child| self.kind_of(*child) == Some(syntax::BLOCK))?;
        let first = self.children(body).into_iter().find(|statement| {
            !matches!(
                self.kind_of(*statement),
                Some(syntax::FUNCTION_DECLARATION | syntax::EMPTY_STATEMENT)
            )
        })?;
        let expression = match self.kind_of(first) {
            Some(syntax::RETURN_STATEMENT | syntax::EXPRESSION_STATEMENT) => {
                *self.children(first).first()?
            }
            _ => return None,
        };
        let (access, write) = self.first_brand_check(function, expression)?;
        let check = self.brands.check_at(access)?;
        (check.owner == class || self.descends_from(check.owner, class))
            .then(|| check.member.message(write))
    }

    /// The private access on `this` whose brand check is the first effect of
    /// evaluating `expression`, and whether it is a store.
    fn first_brand_check(&self, function: NodeId, expression: NodeId) -> Option<(NodeId, bool)> {
        let children = self.children(expression);
        match self.kind_of(expression)? {
            syntax::PARENTHESIZED_EXPRESSION
            | syntax::AS_EXPRESSION
            | syntax::NON_NULL_EXPRESSION
            | syntax::SATISFIES_EXPRESSION
            | syntax::PREFIX_UNARY_EXPRESSION
            | syntax::POSTFIX_UNARY_EXPRESSION
            | syntax::TYPE_OF_EXPRESSION
            | syntax::CALL_EXPRESSION
            | syntax::ELEMENT_ACCESS_EXPRESSION => {
                self.first_brand_check(function, *children.first()?)
            }
            syntax::PROPERTY_ACCESS_EXPRESSION => {
                let [object, _] = children[..] else {
                    return None;
                };
                if self.private_on_this(expression) {
                    Some((expression, false))
                } else {
                    self.first_brand_check(function, object)
                }
            }
            syntax::BINARY_EXPRESSION => {
                let [target, operator, value] = children[..] else {
                    return None;
                };
                if self.kind_of(operator) != Some(syntax::EQUALS_TOKEN) {
                    return self.first_brand_check(function, target);
                }
                // A store tests its receiver after the value is evaluated.
                (self.private_on_this(target) && self.evaluates_quietly(function, value))
                    .then_some((target, true))
            }
            _ => None,
        }
    }

    fn private_on_this(&self, access: NodeId) -> bool {
        self.kind_of(access) == Some(syntax::PROPERTY_ACCESS_EXPRESSION)
            && matches!(self.children(access)[..], [object, name]
                if self.kind_of(object) == Some(syntax::THIS_KEYWORD)
                    && self.kind_of(name) == Some(syntax::PRIVATE_IDENTIFIER))
    }

    /// A literal, or a read of one of `function`'s own simple parameters.
    fn evaluates_quietly(&self, function: NodeId, value: NodeId) -> bool {
        match self.kind_of(value) {
            Some(
                syntax::STRING_LITERAL
                | syntax::NUMERIC_LITERAL
                | syntax::NO_SUBSTITUTION_TEMPLATE_LITERAL
                | syntax::TRUE_KEYWORD
                | syntax::FALSE_KEYWORD
                | syntax::NULL_KEYWORD,
            ) => true,
            Some(syntax::IDENTIFIER) => {
                let parameters = super::parameters_of(self, function);
                self.node(value)
                    .symbol
                    .and_then(|symbol| self.snapshot.symbols.get(symbol.0 as usize))
                    .is_some_and(|record| {
                        // The symbol records the parameter or its name.
                        record.declarations.iter().any(|declaration| {
                            parameters.contains(declaration)
                                || self
                                    .syntactic_parent(*declaration)
                                    .is_some_and(|parent| parameters.contains(&parent))
                        })
                    })
            }
            _ => false,
        }
    }
}

/// Fold each brand test the finished program proves: the receiver's static
/// class is in the set, every layout hosting a class of the set hosts only
/// classes of it, and every layout test meeting the set stays inside it -- so
/// no object of another identity is laid out where a branded class is, and
/// none is admitted as one. After `expand_layout_tests`, which widens each
/// layout test to every identity laid out where its classes are.
pub(super) fn settle(program: &mut Program, tests: &FxHashMap<String, Vec<ValueId>>) {
    if tests.is_empty() {
        return;
    }
    let layout_tests: Vec<Vec<TypeId>> = program
        .funcs
        .iter()
        .flat_map(|func| &func.values)
        .filter_map(|op| match &op.kind {
            OpKind::InstanceOf {
                classes,
                test: ClassTest::Layout,
                ..
            } => Some(classes.clone()),
            _ => None,
        })
        .collect();
    let mut proven: FxHashMap<Vec<TypeId>, bool> = FxHashMap::default();
    let mut folds: Vec<(usize, ValueId)> = Vec::new();
    for (at, func) in program.funcs.iter().enumerate() {
        let Some(values) = tests.get(&func.name) else {
            continue;
        };
        for value in values {
            let Some(OpKind::InstanceOf {
                value: receiver,
                classes,
                test: ClassTest::Class,
            }) = func.values.get(value.0 as usize).map(|op| &op.kind)
            else {
                continue;
            };
            // `require_brand` erased a receiver typed as an object; its class
            // is the type it was erased from.
            let typed = match func.values.get(receiver.0 as usize).map(|op| &op.kind) {
                Some(OpKind::Erase { value, .. }) => *value,
                _ => *receiver,
            };
            let Some(HirType::Managed(ManagedType::Object(static_class))) =
                func.values.get(typed.0 as usize).map(|op| &op.ty)
            else {
                continue;
            };
            if !classes.contains(static_class) {
                continue;
            }
            let holds = *proven.entry(classes.clone()).or_insert_with(|| {
                let set: FxHashSet<TypeId> = classes.iter().copied().collect();
                let inside = |types: &[TypeId]| {
                    !types.iter().any(|ty| set.contains(ty))
                        || types.iter().all(|ty| set.contains(ty))
                };
                program.layouts.iter().all(|layout| inside(&layout.types))
                    && layout_tests.iter().all(|admits| inside(admits))
            });
            if holds {
                folds.push((at, *value));
            }
        }
    }
    for (at, value) in folds {
        program.funcs[at].values[value.0 as usize].kind = OpKind::ConstBool(true);
    }
}
