//! The own enumerable keys of an error, in the order JavaScript lists them.
//!
//! An error's constructor makes `message`, `cause`, `errors` and `stack` own
//! and not enumerable, so none is a key. `name` is on `Error.prototype`: it is
//! a key of an error only once something assigns or defines one. Which errors
//! have one, and where among their keys, is read from the program: a class that
//! declares a field `name` has it at the field's place, and a constructor that
//! always assigns `this.name` puts it after the fields of its class and before
//! those of a class that extends it. Nothing is recorded in the object.
//!
//! A `name` written anywhere else, or only sometimes, is a key of some errors
//! of a class and not of others; the keys of a class such a write may reach are
//! refused ([`ErrorWrites::others`]).

use std::cell::{OnceCell, RefCell};

use rustc_hash::{FxHashMap, FxHashSet};

use super::{
    Absent, ClassTest, Diagnostic, Enumerated, FuncBuilder, HirType, Layout, NodeId, OpKind,
    PropertyKey, TypeId, ValueId,
    built_literals::Literals,
    class_members::the_constructor_declared_by,
    error_copies::is_an_error_type,
    field_initialization::{exposes_receiver, parameter_property, unconditional_write},
    instance_type_of, is_static_member,
    layout_keys::Has,
    object_layouts::declares_a_class,
    parameters_of, provided, syntax,
};
use nts_semantic_schema::DeclarationModifiers as Modifiers;

/// What `Error` and `AggregateError` give an instance that is not enumerable.
const NEVER_LISTED: [&str; 4] = ["message", "cause", "errors", "stack"];

/// Whether `name` is a member an error has without its class declaring one.
pub(super) fn an_error_has(name: &str) -> bool {
    members_of_an_error().any(|member| member == name)
}

/// The members an error has without its class declaring them, whether or not
/// the compiled error keeps them.
pub(super) fn members_of_an_error() -> impl Iterator<Item = &'static str> {
    std::iter::once("name").chain(NEVER_LISTED)
}

/// The writes of a program that may give an error a key.
#[derive(Debug, Clone, Default)]
pub(super) struct ErrorWrites {
    pub(super) message_asked: OnceCell<bool>,
    /// The classes whose constructor always assigns `this.name`, before
    /// anything else can see the object.
    constructed: FxHashSet<NodeId>,
    /// Every other write or deletion of a member an error has, and what it is
    /// a write to.
    others: Vec<(String, Receiver)>,
    /// What `others` reach, by the name written.
    changed: OnceCell<FxHashMap<String, Reached>>,
    /// The object literals that write a `message`: one held as an `Error` has
    /// it, and its `name`, for keys.
    literals: Literals,
    /// The error classes of the program, and their keys.
    classes: OnceCell<ErrorClasses>,
    /// The keys a copy of an error held as a type takes, once one was asked for.
    pub(super) taken: RefCell<FxHashMap<TypeId, Result<Vec<String>, String>>>,
}

/// The object a property is written on.
#[derive(Debug, Clone, Copy)]
enum Receiver {
    /// What `new` of a class made, and nothing else.
    Made(TypeId),
    /// A value of a type.
    Held(TypeId),
    /// Anything.
    Any,
}

impl ErrorWrites {
    /// Take an object literal of the program.
    pub(super) fn literal(&mut self, probe: &FuncBuilder, literal: NodeId) {
        let writes_a_message = probe.children(literal).into_iter().any(|member| {
            probe
                .member_key(member)
                .is_some_and(|key| key.is_name("message"))
        });
        if writes_a_message {
            self.literals.all.push(literal);
        }
    }

    /// Take the write of `object`'s property `name` at `target`.
    pub(super) fn written(
        &mut self,
        probe: &FuncBuilder,
        target: NodeId,
        (object, name): (NodeId, &str),
    ) {
        if name == "name"
            && let Some(class) = named_by_its_constructor(probe, target)
        {
            self.constructed.insert(class);
        } else {
            self.changed(probe, object, name);
        }
    }

    /// Take any other change of `object`'s property `name`.
    pub(super) fn changed(&mut self, probe: &FuncBuilder, object: NodeId, name: &str) {
        // V8 gives every error its `stack` as it is made, and a write keeps
        // the property as it is.
        if an_error_has(name) && name != "stack" {
            self.others
                .push((name.to_owned(), Receiver::of(probe, object)));
        }
    }

    /// Take the changes another scan found.
    pub(super) fn extend(&mut self, other: Self) {
        self.others.extend(other.others);
    }
}

impl Receiver {
    fn of(probe: &FuncBuilder, object: NodeId) -> Self {
        let object = probe.through_parentheses(object);
        if let Some(made) = made_by_new(probe, object) {
            return Self::Made(made);
        }
        probe
            .snapshot
            .node_types
            .get(&object)
            .map_or(Self::Any, |ty| Self::Held(probe.class_behind(*ty)))
    }
}

/// The errors that writes of one name may reach.
#[derive(Debug, Clone, Default)]
struct Reached {
    /// Every error.
    all: bool,
    /// The objects of exactly these classes.
    made: FxHashSet<TypeId>,
    /// What descends from one of these.
    held: FxHashSet<TypeId>,
    /// Types whose objects are held as another's by their shape alone.
    alike: FxHashSet<TypeId>,
}

impl Reached {
    fn has(&self, probe: &FuncBuilder, owner: TypeId) -> bool {
        self.all
            || self.made.contains(&owner)
            || self.alike.contains(&owner)
            || probe.hierarchy.descends_from_any(owner, &self.held)
    }
}

fn reached_by(asker: &FuncBuilder, writes: &[(String, Receiver)]) -> FxHashMap<String, Reached> {
    // Not `asker` itself: what a type parameter is bound to in its copy is not
    // what it is where the write is.
    let program = asker.in_no_copy();
    let mut reached: FxHashMap<String, Reached> = FxHashMap::default();
    let mut seen: FxHashSet<(&str, TypeId)> = FxHashSet::default();
    for (name, receiver) in writes {
        let reached = reached.entry(name.clone()).or_default();
        let held = match *receiver {
            Receiver::Any => {
                reached.all = true;
                continue;
            }
            Receiver::Made(made) => {
                reached.made.insert(made);
                continue;
            }
            Receiver::Held(held) => held,
        };
        if !seen.insert((name, held)) {
            continue;
        }
        let types = program.object_types_a_value_may_be(held);
        reached.all |= types.is_empty();
        for ty in types {
            if reached.held.insert(ty) {
                let families = &program.hierarchy.access_families;
                reached
                    .alike
                    .extend(families.structural_owners(&program, ty));
            }
        }
    }
    reached
}

/// The keys that errors the program declares have by the type they are held at.
#[derive(Debug, Clone, Default)]
struct ErrorClasses {
    /// For a class: those it and every class that extends it give.
    under: FxHashMap<TypeId, Vec<String>>,
    /// Those every error class of the program gives.
    any: Vec<String>,
}

impl ErrorClasses {
    fn of(program: &FuncBuilder) -> Self {
        let keys = |class| program.keys_an_error_class_gives(class).unwrap_or_default();
        let mut classes = Self::default();
        let mut any: Option<Vec<String>> = None;
        for class in (0..program.snapshot.nodes.len())
            .filter_map(|at| u32::try_from(at).ok().map(NodeId))
            .filter(|at| program.kind_of(*at).is_some_and(declares_a_class))
            .filter_map(|class| instance_type_of(program.snapshot, class))
            .filter(|class| is_an_error_type(program.snapshot, *class))
        {
            let given = keys(class);
            for held in program.settled_ancestors(class) {
                classes
                    .under
                    .entry(held)
                    .or_insert_with(|| keys(held))
                    .retain(|key| given.contains(key));
            }
            match &mut any {
                Some(any) => any.retain(|key| given.contains(key)),
                None => any = Some(given),
            }
        }
        classes.any = any.unwrap_or_default();
        classes
    }
}

/// The one class whose `new` made what `object` holds, where the source says:
/// the expression itself, or the initializer of the `const` it names.
pub(super) fn made_by_new(probe: &FuncBuilder, object: NodeId) -> Option<TypeId> {
    let object = probe.through_parentheses(object);
    let made = if probe.kind_of(object) == Some(syntax::NEW_EXPRESSION) {
        object
    } else {
        probe.through_parentheses(probe.const_initializer(object)?.1)
    };
    if probe.kind_of(made) != Some(syntax::NEW_EXPRESSION) {
        return None;
    }
    let callee = *probe.children(made).first()?;
    names_one_class(probe, callee)
        .then(|| probe.snapshot.node_types.get(&made).copied())
        .flatten()
}

/// Whether `callee` names a class, and not a variable that may hold one of
/// several.
fn names_one_class(probe: &FuncBuilder, callee: NodeId) -> bool {
    probe.checked_global_reference(callee).is_some()
        || probe
            .node(callee)
            .symbol
            .and_then(|symbol| probe.snapshot.symbols.get(symbol.0 as usize))
            .is_some_and(|symbol| {
                symbol
                    .flags
                    .contains(nts_semantic_schema::SymbolFlags::CLASS)
            })
}

/// The class whose constructor runs the assignment to `target`, a `this.name`,
/// once, whatever its arguments, and before anything else can see the object.
fn named_by_its_constructor(probe: &FuncBuilder, target: NodeId) -> Option<NodeId> {
    let write = probe.syntactic_parent(target)?;
    let statement = probe.syntactic_parent(write)?;
    if !unconditional_write(probe, statement)?.is_name("name") {
        return None;
    }
    let body = probe.syntactic_parent(statement)?;
    let constructor = probe.syntactic_parent(body)?;
    let class = probe.syntactic_parent(constructor)?;
    if !probe.kind_of(class).is_some_and(declares_a_class)
        || the_constructor_declared_by(probe, class) != Some(constructor)
    {
        return None;
    }
    for earlier in probe.children(body) {
        if exposes_receiver(probe, earlier) {
            return None;
        }
        if earlier == statement {
            return Some(class);
        }
        if probe.mentions(earlier, syntax::RETURN_STATEMENT)
            || probe.mentions(earlier, syntax::THROW_STATEMENT)
        {
            return None;
        }
    }
    None
}

impl FuncBuilder<'_> {
    pub(super) fn error_message_is_asked(&self) -> bool {
        *self
            .added_keys
            .errors
            .message_asked
            .get_or_init(|| self.an_error_is_asked_for("message"))
    }

    /// The non-enumerable keys whose presence the error's constructor records.
    pub(super) fn error_own_keys(&self, owner: TypeId, layout: &Layout) -> [(String, Has); 2] {
        let message = if self.error_message_is_asked() {
            Has::ErrorMessage(owner)
        } else {
            Has::Unsure
        };
        [
            ("message".to_owned(), message),
            self.error_cause_key(layout),
        ]
    }

    pub(super) fn error_cause_key(&self, layout: &Layout) -> (String, Has) {
        use crate::hir::{builtin::CAUSE_FIELD, presence};
        let name = CAUSE_FIELD.to_owned();
        let cause = match presence::of(
            layout,
            |key| self.keeps_presence(key),
            &PropertyKey::Name(name.clone()),
        ) {
            presence::Presence::Bit(bit) => Has::Bit(bit),
            _ => Has::Unsure,
        };
        (name, cause)
    }

    /// `enumerable`, the public fields of `owner`'s layout, as the keys an
    /// object of it has: itself for what is no error, and the reason where the
    /// program does not say which keys an error has.
    pub(super) fn keys_of_an_error(
        &self,
        owner: TypeId,
        layout: &Layout,
        mut enumerable: Vec<(Enumerated, String)>,
    ) -> Result<Vec<(Enumerated, String)>, String> {
        if !self.hierarchy.names_an_error(owner) {
            return Ok(enumerable);
        }
        self.check_error_key_writes(owner, &enumerable)?;
        let literals = &self.added_keys.errors.literals;
        if !literals.laid_out_as(self, owner, layout).is_empty() {
            return Err("an error that may be an object literal, which has other keys".to_owned());
        }
        if !self.hierarchy.is_an_error(owner) {
            // An interface: its objects are of the classes that implement it,
            // each listed at its own layout.
            enumerable.retain(|(_, name)| !an_error_has(name));
            return Ok(enumerable);
        }
        self.order_error_instance_keys(owner, enumerable)
    }

    /// The caller has distinguished an actual Error instance from any plain
    /// literal using its layout.
    pub(super) fn keys_of_an_error_instance(
        &self,
        owner: TypeId,
        enumerable: Vec<(Enumerated, String)>,
    ) -> Result<Vec<(Enumerated, String)>, String> {
        self.check_error_key_writes(owner, &enumerable)?;
        self.order_error_instance_keys(owner, enumerable)
    }

    fn check_error_key_writes(
        &self,
        owner: TypeId,
        enumerable: &[(Enumerated, String)],
    ) -> Result<(), String> {
        for (_, name) in enumerable {
            if an_error_has(name) && self.may_be_changed(owner, name) {
                return Err(format!(
                    "an error whose `{name}` the program may assign, which can make it a key"
                ));
            }
        }
        Ok(())
    }

    fn order_error_instance_keys(
        &self,
        owner: TypeId,
        mut enumerable: Vec<(Enumerated, String)>,
    ) -> Result<Vec<(Enumerated, String)>, String> {
        let mut keys = Vec::with_capacity(enumerable.len());
        for name in self.keys_an_error_class_gives(owner)? {
            let Some(at) = enumerable.iter().position(|(_, held)| *held == name) else {
                return Err(format!("an error whose key `{name}` has no storage"));
            };
            keys.push(enumerable.remove(at));
        }
        match enumerable.iter().find(|(_, name)| !an_error_has(name)) {
            Some((_, name)) => Err(format!(
                "an error whose field `{name}` its class does not define"
            )),
            None => Ok(keys),
        }
    }

    /// The test that an object has the keys of `owner`. A layout has one list of
    /// keys, but for an error: two classes laid out alike may each assign their
    /// `name` or not, and each has a descriptor of its own. Where both kinds are
    /// tested an error's comes first ([`Self::errors_first`]), so that what a
    /// layout's test meets is no error. No provided error has a key, so one of
    /// them answers for those that extend it, among them the `RangeError` the
    /// runtime throws.
    pub(super) fn keys_test(&self, owner: TypeId) -> (Vec<TypeId>, ClassTest) {
        let mut classes = vec![owner];
        if !self.hierarchy.is_an_error(owner) {
            return (classes, ClassTest::Layout);
        }
        if self.hierarchy.provided_errors.contains_key(&owner) {
            classes.extend(self.provided_errors_under(owner));
            classes.sort_unstable();
            classes.dedup();
        }
        (classes, ClassTest::Class)
    }

    /// `arms`, each of a type, with the errors before the rest.
    pub(super) fn errors_first<T>(&self, arms: &mut [T], owner: impl Fn(&T) -> TypeId) {
        arms.sort_by_key(|arm| !self.hierarchy.is_an_error(owner(arm)));
    }

    /// Whether [`Self::keys_test`] tells an object of `one` from one of `other`
    /// where the two are laid out alike.
    pub(super) fn keys_told_apart(&self, one: TypeId, other: TypeId) -> bool {
        self.hierarchy.is_an_error(one) || self.hierarchy.is_an_error(other)
    }

    /// The types an object held as `face` may be laid out as, but for `face`.
    /// The checker's `Error` is not decomposed, so what reaches it is every
    /// class of the program that extends it.
    pub(super) fn held_as(&self, face: TypeId) -> Vec<TypeId> {
        let mut owners = self.hierarchy.access_families.structural_owners(self, face);
        if self.hierarchy.provided_errors.contains_key(&face) {
            let classes = self.hierarchy.base.keys().copied();
            owners.extend(classes.filter(|class| self.hierarchy.descends_from(*class, face)));
        }
        owners.retain(|owner| *owner != face);
        owners.sort_unstable();
        owners.dedup();
        owners
    }

    /// Whether the error `object`, held as `face`, has a `name` of its own: what
    /// its class says, asked of the object where the classes it may be of differ.
    pub(super) fn an_error_has_its_own_name(
        &mut self,
        id: NodeId,
        object: ValueId,
        face: TypeId,
    ) -> Result<ValueId, Diagnostic> {
        let mut owners = if self.known_allocation(object).is_some() {
            Vec::new()
        } else {
            self.held_as(face)
        };
        owners.push(face);
        owners.retain(|owner| self.hierarchy.is_an_error(*owner));
        let every = owners.len();
        let mut named: Vec<TypeId> = Vec::new();
        for owner in owners {
            let layout = self.layout_of(id, owner)?;
            let keys = self
                .keys_of_an_error(owner, &layout, self.enumerable_fields(owner, &layout))
                .map_err(|why| {
                    self.unsupported(id, &format!("whether an own property is there, of {why}"))
                })?;
            if keys.iter().any(|(_, name)| name == "name") {
                named.push(owner);
            }
        }
        let origin = self.origin(id);
        if named.is_empty() || named.len() == every {
            let own = OpKind::ConstBool(!named.is_empty());
            return Ok(self.push(own, HirType::Bool, origin));
        }
        let erased = self.erased(object, Absent::Impossible, &origin);
        Ok(self.push(
            OpKind::InstanceOf {
                value: erased,
                classes: named,
                test: ClassTest::Class,
            },
            HirType::Bool,
            origin,
        ))
    }

    /// Whether something but a constructor of its own may give an object of
    /// the error type `owner` a key `name`, or take it away.
    fn may_be_changed(&self, owner: TypeId, name: &str) -> bool {
        let errors = &self.added_keys.errors;
        self.added_keys.unknown
            || errors
                .changed
                .get_or_init(|| reached_by(self, &errors.others))
                .get(name)
                .is_some_and(|reached| reached.has(self, owner))
    }

    /// The keys every error held as `ty` has, in the order of the first: a
    /// class and those that extend it, or for an interface any the program
    /// declares.
    pub(super) fn every_error_gives(&self, ty: TypeId) -> Vec<String> {
        if self.class_declaration_at(ty).is_none() {
            return if provided(self.snapshot, ty).is_some() {
                Vec::new()
            } else {
                self.error_classes().any.clone()
            };
        }
        match self.error_classes().under.get(&ty) {
            Some(keys) => keys.clone(),
            None => self.keys_an_error_class_gives(ty).unwrap_or_default(),
        }
    }

    fn error_classes(&self) -> &ErrorClasses {
        self.added_keys
            .errors
            .classes
            .get_or_init(|| ErrorClasses::of(self))
    }

    /// The keys the constructors of the error class `owner` give an instance,
    /// from the source: each class's fields after its base's, parameter
    /// properties first, and a `name` its constructor assigns after them.
    pub(super) fn keys_an_error_class_gives(&self, owner: TypeId) -> Result<Vec<String>, String> {
        let mut chain: Vec<TypeId> = self.settled_ancestors(owner).collect();
        chain.reverse();
        let mut keys: Vec<String> = Vec::new();
        for class in chain {
            let Some(declaration) = self.class_declaration_at(class) else {
                if provided(self.snapshot, class).is_some_and(crate::hir::builtin::is_error)
                    || self.hierarchy.provided_errors.contains_key(&class)
                {
                    continue;
                }
                return Err("an error whose base class the program does not declare".to_owned());
            };
            let mut define = |name: String| {
                if !keys.contains(&name) {
                    keys.push(name);
                }
            };
            let parameters = the_constructor_declared_by(self, declaration)
                .into_iter()
                .flat_map(|constructor| parameters_of(self, constructor))
                .filter(|parameter| parameter_property(self, *parameter));
            let fields = self.children(declaration).into_iter().filter(|member| {
                self.kind_of(*member) == Some(syntax::PROPERTY_DECLARATION)
                    && !is_static_member(self.snapshot, *member)
                    && !self.node(*member).modifiers.contains(Modifiers::DECLARE)
                    && !self.node(*member).modifiers.contains(Modifiers::ABSTRACT)
            });
            for member in parameters.chain(fields) {
                let Some(PropertyKey::Name(name)) = self.member_key(member) else {
                    continue;
                };
                if NEVER_LISTED.contains(&name.as_str()) {
                    return Err(format!("an error whose class declares `{name}` itself"));
                }
                define(name);
            }
            if self.added_keys.errors.constructed.contains(&declaration) {
                define("name".to_owned());
            }
        }
        Ok(keys)
    }
}
