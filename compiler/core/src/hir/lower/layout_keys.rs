//! Which keys the objects of each layout have: what a question about a key
//! only the run knows is answered from.
//!
//! **From what makes the object, never from the type it is held at.** An
//! instance of a class has the fields its class defines and inherits its
//! methods; an object literal has what it writes. An object held at an
//! interface may be either, with members the interface does not name, so each
//! kind of object is told by its descriptor and has a list of its own.
//!
//! A name an object may or may not have, where nothing in the object says which,
//! is `unsure`: a member some of the literals of one shape write as a getter, a
//! property a copy left behind. A question about one stops by name.

use std::collections::{BTreeMap, BTreeSet};

use rustc_hash::FxHashSet;

use super::error_keys::members_of_an_error;
use super::own_key_calls::{Question, settled_objects};
use super::property_keys::OBJECT_PROTOTYPE_MEMBERS;
use super::{
    ClassTest, Declares, Enumerated, FuncBuilder, HeldMembers, HirType, Layout, MemberKind, NodeId,
    PropertyKey, PropertyRecord, TypeId, TypeKind, ValueId, class_symbol, syntax,
};
use crate::hir::presence::{self, Presence};

/// The keys of the objects one test passes.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct Keys {
    /// Those an object has where its presence bit is set: each one's bit is its
    /// position here past `first_bit`.
    pub(super) recorded: Vec<String>,
    pub(super) first_bit: u32,
    /// Those every object has.
    pub(super) always: Vec<String>,
    /// Those an object may have, and does not say.
    pub(super) unsure: Vec<String>,
    /// Non-enumerable Error keys with their own presence checks.
    pub(super) special: Vec<(String, Has)>,
    /// Any other name may be one more of `unsure`.
    pub(super) open: bool,
    /// Symbols a rest copy may have left outside this layout.
    rest_symbols: BTreeSet<TypeId>,
}

/// Whether an object has a key.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Has {
    Constant(bool),
    Bit(u32),
    ErrorMessage(TypeId),
    Unsure,
}

impl Keys {
    pub(super) fn has(&self, name: &str) -> Has {
        if let Some((_, answer)) = self.special.iter().find(|(key, _)| key == name) {
            return *answer;
        }
        if let Some(at) = self.recorded.iter().position(|key| key == name) {
            Has::Bit(u32::try_from(at).map_or(u32::MAX, |at| at.saturating_add(self.first_bit)))
        } else if self.always.iter().any(|key| key == name) {
            Has::Constant(true)
        } else if self.open || self.unsure.iter().any(|key| key == name) {
            Has::Unsure
        } else {
            Has::Constant(false)
        }
    }
}

/// One kind of object: the test its descriptor passes, and what is known of its
/// keys.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Kind<T> {
    pub(super) classes: Vec<TypeId>,
    pub(super) test: ClassTest,
    pub(super) keys: T,
}

/// The objects a value may be.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Reach {
    /// Those held as one of these types.
    Held(Vec<TypeId>),
    /// Any object of the program.
    Any,
}

impl Reach {
    fn requires(&self, probe: &FuncBuilder, name: &str) -> bool {
        match self {
            Self::Held(faces) => faces.iter().all(|face| {
                probe.declares(*face, &PropertyKey::Name(name.to_owned())) == Declares::Always
            }),
            Self::Any => false,
        }
    }
}

/// A type whose objects are literals and copies, laid out alike with the others
/// of its group.
struct Plain {
    layout: Layout,
    types: Vec<TypeId>,
    literals: Vec<NodeId>,
}

/// What a literal says of the keys of the object it makes.
#[derive(Default)]
struct Written {
    always: BTreeSet<String>,
    unsure: BTreeSet<String>,
    open: bool,
    rest_symbols: BTreeSet<TypeId>,
}

impl FuncBuilder<'_> {
    /// The types the program's objects have, and the members each may lack.
    pub(super) fn held_members(&self) -> std::rc::Rc<std::cell::OnceCell<HeldMembers>> {
        let snapshot = self.snapshot;
        self.held_members
            .get_or_init(|| HeldMembers::collect(&FuncBuilder::probe(snapshot)));
        self.held_members.clone()
    }

    /// What `object`, read at `node`, may be.
    pub(super) fn reach_of(&self, node: NodeId, object: ValueId) -> Reach {
        if let Some(made) = self.known_allocation(object) {
            return Reach::Held(vec![made]);
        }
        if let HirType::Managed(super::ManagedType::Object(face)) =
            self.values[object.0 as usize].ty
            && !self.hierarchy.cast_faces.contains(&face)
        {
            return Reach::Held(vec![face]);
        }
        let claimed = |face: &TypeId| self.hierarchy.cast_faces.contains(face);
        self.snapshot
            .node_types
            .get(&node)
            .and_then(|ty| settled_objects(self.snapshot, *ty))
            .filter(|faces| !faces.is_empty() && !faces.iter().any(claimed))
            .map_or(Reach::Any, Reach::Held)
    }

    /// Every kind of object `object` may be, with its keys. A class is before
    /// the class it extends, which on the JVM a test of the base passes too,
    /// and what no class makes is after every class.
    pub(super) fn kinds_of_object(
        &mut self,
        id: NodeId,
        object: ValueId,
        reach: &Reach,
        question: Question,
    ) -> Vec<Kind<Keys>> {
        let owners = self.owners_reached(object, reach);
        let mut classes: Vec<TypeId> = Vec::new();
        let mut plains: Vec<Plain> = Vec::new();
        for owner in owners {
            let class = class_symbol(self.snapshot, owner).is_some()
                || self.hierarchy.provided_errors.contains_key(&owner);
            if class {
                let at = classes
                    .iter()
                    .position(|earlier| self.hierarchy.descends_from(owner, *earlier))
                    .unwrap_or(classes.len());
                classes.insert(at, owner);
            }
            self.plain_objects_at(id, owner, class, reach, &mut plains);
        }
        self.errors_first(&mut classes, |class| *class);
        let mut kinds: Vec<Kind<Keys>> = Vec::new();
        for class in classes {
            // One whose layout is refused is never built.
            let Ok(layout) = self.layout_of(id, class) else {
                continue;
            };
            let keys = self.keys_of_a_class(class, &layout, question);
            let (tested, _) = self.keys_test(class);
            self.join_a_class(&mut kinds, tested, keys);
        }
        let in_generics = if plains.is_empty() {
            Vec::new()
        } else {
            self.written_in_generics()
        };
        for plain in &plains {
            let keys = self.keys_of_plain_objects(plain, &in_generics, question);
            match kinds
                .iter_mut()
                .find(|kind| kind.test == ClassTest::Layout && kind.keys == keys)
            {
                Some(kind) => kind.classes.extend(&plain.types),
                None => kinds.push(Kind {
                    classes: plain.types.clone(),
                    test: ClassTest::Layout,
                    keys,
                }),
            }
        }
        kinds
    }

    /// Add a class to the kinds before it that have its keys, where no kind
    /// after that one has a class extending it: its test would pass theirs.
    fn join_a_class<T: PartialEq>(&self, kinds: &mut Vec<Kind<T>>, tested: Vec<TypeId>, keys: T) {
        for at in (0..kinds.len()).rev() {
            if kinds[at].keys == keys {
                kinds[at].classes.extend(tested);
                return;
            }
            if self.extends_one_of(&kinds[at].classes, &tested) {
                break;
            }
        }
        kinds.push(Kind {
            classes: tested,
            test: ClassTest::Class,
            keys,
        });
    }

    pub(super) fn extends_one_of(&self, classes: &[TypeId], bases: &[TypeId]) -> bool {
        classes.iter().any(|class| {
            bases
                .iter()
                .any(|base| self.hierarchy.descends_from(*class, *base))
        })
    }

    /// The types `object` may have been made at.
    fn owners_reached(&self, object: ValueId, reach: &Reach) -> Vec<TypeId> {
        if let Some(made) = self.known_allocation(object) {
            return vec![made];
        }
        let held = self.held_members();
        let held = held.get().expect("made by `held_members`");
        let errors = self.hierarchy.provided_errors.keys().copied().chain(
            self.hierarchy
                .base
                .keys()
                .copied()
                .filter(|class| self.hierarchy.is_an_error(*class)),
        );
        let mut owners = match reach {
            Reach::Any => held.objects().to_vec(),
            Reach::Held(faces) => faces
                .iter()
                .flat_map(|face| {
                    let mut owners = held.held_as(self.snapshot, *face);
                    owners.push(*face);
                    owners.extend(self.held_as(*face));
                    owners
                })
                .collect(),
        };
        // An error's type names no member of its own among the program's types.
        let an_error_may_be = match reach {
            Reach::Any => true,
            Reach::Held(faces) => faces.iter().any(|face| self.an_error_has_what(*face)),
        };
        if an_error_may_be {
            owners.extend(errors);
        }
        let mut owners: Vec<TypeId> = owners
            .into_iter()
            .flat_map(|owner| self.hierarchy.made_at(owner))
            .collect();
        owners.sort_unstable();
        owners.dedup();
        owners
    }

    /// Whether an error has every member `face` requires.
    pub(super) fn an_error_has_what(&self, face: TypeId) -> bool {
        self.properties_of(face)
            .iter()
            .filter(|property| !property.optional)
            .filter_map(|property| property.name.public_name())
            .all(|name| {
                super::error_keys::an_error_has(name) || OBJECT_PROTOTYPE_MEMBERS.contains(&name)
            })
    }

    fn properties_of(&self, ty: TypeId) -> &[PropertyRecord] {
        match self
            .snapshot
            .types
            .get(ty.0 as usize)
            .map(|record| &record.kind)
        {
            Some(TypeKind::Object { properties }) => properties,
            _ => &[],
        }
    }

    /// Add to `plains` the objects laid out at `owner` that no class makes, which
    /// are its literals'. A type nothing makes one of is left out but where the
    /// value is held at it.
    fn plain_objects_at(
        &mut self,
        id: NodeId,
        owner: TypeId,
        class: bool,
        reach: &Reach,
        plains: &mut Vec<Plain>,
    ) {
        let added = self.added_keys.clone();
        // A literal typed as a class is laid out where the class is, and not at
        // its own type.
        let at_a_class = |probe: &Self, literal: NodeId| {
            probe
                .built_at(literal)
                .next()
                .is_some_and(|home| home != owner && class_symbol(probe.snapshot, home).is_some())
        };
        let is_face = matches!(reach, Reach::Held(faces)
            if faces.iter().any(|face| self.hierarchy.made_at(*face).any(|at| at == owner)));
        let mut built = added.literals.built_as(self, owner);
        built.extend(added.rests.built_as(self, owner));
        if (class || !is_face) && built.is_empty() {
            return;
        }
        if !class && !built.is_empty() && built.iter().all(|literal| at_a_class(self, *literal)) {
            return;
        }
        let Ok(layout) = self.layout_of(id, owner) else {
            return;
        };
        let mut literals = added.literals.laid_out_as(self, owner, &layout);
        literals.extend(added.rests.laid_out_as(self, owner, &layout));
        if let Some(alike) = plains.iter_mut().find(|plain| {
            plain
                .layout
                .same_shape(&layout.fields, &layout.methods, layout.base)
        }) {
            alike.types.push(owner);
            alike.literals.extend(literals);
            alike.literals.sort_unstable();
            alike.literals.dedup();
        } else {
            plains.push(Plain {
                layout,
                types: vec![owner],
                literals,
            });
        }
    }

    /// The keys of an instance of `class`.
    fn keys_of_a_class(&self, class: TypeId, layout: &Layout, question: Question) -> Keys {
        let own = self.enumerable_fields(class, layout);
        let mut inherited: BTreeSet<String> = BTreeSet::new();
        if question == Question::Member {
            inherited.extend(
                OBJECT_PROTOTYPE_MEMBERS
                    .iter()
                    .map(|name| (*name).to_owned()),
            );
            inherited.extend(
                self.properties_of(class)
                    .iter()
                    .filter(|property| property.kind != MemberKind::Field)
                    .filter(|property| !self.declared_with_a_private_name(property))
                    .filter_map(|property| property.name.public_name().map(str::to_owned)),
            );
        }
        if !self.hierarchy.is_an_error(class) {
            let mut keys = self.keys_of_fields(&[class], layout, &own);
            keys.add(inherited, BTreeSet::new());
            return keys;
        }
        let special = match question {
            Question::Own => self.error_own_keys(class, layout).into(),
            Question::Member => vec![self.error_cause_key(layout)],
            Question::Enumerable => Vec::new(),
        };
        if question == Question::Member {
            // The class test identifies real errors even when a plain literal
            // shares their layout and makes its enumerable keys ambiguous.
            inherited.extend(["message".to_owned(), "name".to_owned()]);
        }
        if question != Question::Enumerable {
            inherited.insert("stack".to_owned());
        }
        let Ok(own) = self.keys_of_an_error_instance(class, own) else {
            return Keys {
                open: true,
                always: inherited.into_iter().collect(),
                special,
                ..Keys::default()
            };
        };
        let mut keys = self.keys_of_fields(&[class], layout, &own);
        keys.special = special;
        let mut unsure = BTreeSet::new();
        if question != Question::Enumerable {
            for name in members_of_an_error().filter(|name| *name != "stack") {
                match question {
                    // `Error.prototype` has a `name` and a `message`.
                    Question::Member if matches!(name, "name" | "message") => {}
                    // An error has a `message` or a `cause` that it was given.
                    _ if name != "name" && !keys.special.iter().any(|(key, _)| key == name) => {
                        unsure.insert(name.to_owned());
                    }
                    _ => {}
                }
            }
        }
        keys.add(inherited, unsure);
        keys
    }

    /// `own`, the enumerable members of objects laid out as `layout` at each of
    /// `types`, as keys.
    fn keys_of_fields(
        &self,
        types: &[TypeId],
        layout: &Layout,
        own: &[(Enumerated, String)],
    ) -> Keys {
        let optional = |key: &PropertyKey| {
            types.iter().any(|ty| {
                self.declares(*ty, key) == Declares::Optionally
                    // A plain literal can use Error's layout. Its reserved
                    // cause slot also carries a value only when written.
                    || key.is_name(crate::hir::builtin::CAUSE_FIELD)
                        && self.keeps_presence(key)
                        && self.hierarchy.is_an_error(*ty)
            })
        };
        let named = |name: &str| own.iter().any(|(_, own)| own == name);
        let mut recorded: Vec<Option<&str>> = layout
            .fields
            .iter()
            .filter(|field| self.keeps_presence(&field.name))
            .map(|field| field.name.public_name())
            .collect();
        // The position of a name is that of its bit, so the names are a run of
        // fields that each have a bit saying the truth: an error's `name`, which
        // its base lays out first and which is no key, is not one.
        let readable = |(at, name): (usize, Option<&str>)| {
            let Some(name) = name else { return false };
            let key = PropertyKey::Name(name.to_owned());
            named(name)
                && (optional(&key) || !self.defined_by_a_write(types, &key))
                && matches!(
                    presence::of(layout, |field| self.keeps_presence(field), &key),
                    Presence::Bit(bit) if usize::try_from(bit).is_ok_and(|bit| bit == at)
                )
        };
        let first = (0..recorded.len())
            .rev()
            .find(|at| !readable((*at, recorded[*at])))
            .map_or(0, |at| at + 1);
        recorded.drain(..first);
        let mut keys = Keys::default();
        let asks = recorded
            .iter()
            .flatten()
            .any(|name| optional(&PropertyKey::Name((*name).to_owned())));
        if asks && let Ok(first) = u32::try_from(first) {
            keys.recorded = recorded.into_iter().flatten().map(str::to_owned).collect();
            keys.first_bit = first;
        }
        let mut always = BTreeSet::new();
        let mut unsure = BTreeSet::new();
        for (_, name) in own {
            let key = PropertyKey::Name(name.clone());
            if optional(&key) || self.defined_by_a_write(types, &key) {
                unsure.insert(name.clone());
            } else {
                always.insert(name.clone());
            }
        }
        keys.add(always, unsure);
        keys
    }

    /// Whether one of `types` has the field `name` only once some statement
    /// writes it: `declare name: T`, and a property a program adds to an object
    /// after it made it.
    pub(super) fn defined_by_a_write(&self, types: &[TypeId], key: &PropertyKey) -> bool {
        types.iter().any(|ty| {
            self.properties_of(*ty)
                .iter()
                .filter(|property| property.name == *key && !property.optional)
                .filter_map(|property| property.declaration)
                .any(|declaration| {
                    self.node(declaration)
                        .modifiers
                        .contains(nts_semantic_schema::DeclarationModifiers::DECLARE)
                        || matches!(
                            self.kind_of(declaration),
                            Some(
                                syntax::BINARY_EXPRESSION
                                    | syntax::PROPERTY_ACCESS_EXPRESSION
                                    | syntax::ELEMENT_ACCESS_EXPRESSION
                            )
                        )
                })
        })
    }

    /// The keys of objects no class makes.
    fn keys_of_plain_objects(
        &self,
        plain: &Plain,
        in_generics: &[(NodeId, Written)],
        question: Question,
    ) -> Keys {
        let fields: Vec<(Enumerated, String)> = plain
            .layout
            .fields
            .iter()
            .enumerate()
            .filter_map(|(at, field)| {
                let name = field.name.public_name()?;
                Some((Enumerated::Slot(at), name.to_owned()))
            })
            .collect();
        let mut keys = self.keys_of_fields(&plain.types, &plain.layout, &fields);
        let makers: Vec<Written> = plain
            .literals
            .iter()
            .map(|literal| self.written_by_a_literal(*literal))
            .collect();
        // A name every object made here has, and one only some of them have.
        let mut counted: BTreeMap<&String, usize> = BTreeMap::new();
        for name in makers.iter().flat_map(|made| &made.always) {
            *counted.entry(name).or_default() += 1;
        }
        let of_the_layout = |name: &String| fields.iter().any(|(_, field)| field == name);
        let (every, some): (Vec<_>, Vec<_>) = counted
            .into_iter()
            .filter(|(name, _)| !of_the_layout(name))
            .partition(|(_, count)| *count == makers.len());
        let mut always: BTreeSet<String> =
            every.into_iter().map(|(name, _)| name.clone()).collect();
        let mut unsure: BTreeSet<String> = some.into_iter().map(|(name, _)| name.clone()).collect();
        for made in &makers {
            keys.open |= made.open;
            keys.rest_symbols.extend(made.rest_symbols.iter().copied());
            unsure.extend(
                made.unsure
                    .iter()
                    .filter(|name| !of_the_layout(name))
                    .cloned(),
            );
        }
        // A copy of a generic's literal that writes every field may make its
        // object here.
        unsure.extend(
            in_generics
                .iter()
                .filter(|(literal, _)| !plain.literals.contains(literal))
                .filter(|(_, written)| {
                    fields
                        .iter()
                        .all(|(_, field)| written.always.contains(field))
                })
                .flat_map(|(_, written)| &written.always)
                .filter(|name| !of_the_layout(name))
                .cloned(),
        );
        unsure.retain(|name| !always.contains(name));
        if question == Question::Member {
            always.extend(
                OBJECT_PROTOTYPE_MEMBERS
                    .iter()
                    .map(|name| (*name).to_owned()),
            );
        }
        keys.add(always, unsure);
        keys
    }

    /// What each literal of a generic declaration says of its object's keys,
    /// where a copy may build it at a type that is not its own.
    fn written_in_generics(&self) -> Vec<(NodeId, Written)> {
        self.added_keys
            .literals
            .for_another_type_in_generics(self)
            .iter()
            .map(|literal| (*literal, self.written_by_a_literal(*literal)))
            .collect()
    }

    /// The names the object `literal` makes has in JavaScript.
    fn written_by_a_literal(&self, literal: NodeId) -> Written {
        if let Some(rest) = self.object_rest_site(literal) {
            return self.written_by_rest(rest);
        }
        let mut written = Written::default();
        for member in self.children(literal) {
            if self.kind_of(member) != Some(syntax::SPREAD_ASSIGNMENT) {
                match self.member_key(member) {
                    Some(PropertyKey::Name(name)) => {
                        written.always.insert(name);
                    }
                    Some(_) => {}
                    None => written.open = true,
                }
                continue;
            }
            let source = self
                .children(member)
                .first()
                .and_then(|source| self.snapshot.node_types.get(source));
            match source.and_then(|ty| settled_objects(self.snapshot, *ty)) {
                Some(faces) => {
                    let sole =
                        faces.len() == 1 && source.is_some_and(|source| faces.contains(source));
                    for face in faces {
                        self.copied_from(face, sole, &mut written);
                    }
                }
                None => written.open = true,
            }
        }
        written.unsure.retain(|name| !written.always.contains(name));
        written
    }

    fn written_by_rest(&self, rest: super::object_rest::RestSite) -> Written {
        let mut written = Written::default();
        let Some(faces) = rest
            .source_type
            .and_then(|ty| settled_objects(self.snapshot, ty))
        else {
            written.open = true;
            return written;
        };
        let Some(excluded) = rest.excluded else {
            written.open = true;
            return written;
        };
        for face in faces {
            // A rest operation may see a wider object than its source's type.
            // Keys without a result slot must remain uncertain, even when
            // every known object can supply one.
            if super::error_copies::is_an_error_type(self.snapshot, face) {
                written
                    .unsure
                    .extend(self.the_error_gives(rest.source.unwrap_or(rest.target), face));
            } else {
                self.copied_from(face, false, &mut written);
            }
            written
                .rest_symbols
                .extend(self.keys_held_as(face).filter_map(|key| match key {
                    PropertyKey::Symbol(symbol) if !excluded.contains(key) => Some(*symbol),
                    _ => None,
                }));
        }
        written
            .unsure
            .retain(|name| !excluded.iter().any(|key| key.is_name(name)));
        written
    }

    /// Add what a copy of an object held as `face` takes from it, where `sole`
    /// says that nothing else is copied there.
    fn copied_from(&self, face: TypeId, sole: bool, written: &mut Written) {
        if self.snapshot.index_signatures.contains_key(&face) {
            written.open = true;
        }
        for property in self.properties_of(face) {
            if let Some(name) = property.name.public_name()
                && self.may_be_own(property)
            {
                if sole && !property.optional && property.kind == MemberKind::Field {
                    written.always.insert(name.to_owned());
                } else {
                    written.unsure.insert(name.to_owned());
                }
            }
        }
        written.unsure.extend(
            self.keys_held_as(face)
                .filter_map(PropertyKey::public_name)
                .map(str::to_owned),
        );
    }

    /// Whether an object may have `property` itself: every member but the
    /// methods and accessors a class gives its prototype.
    fn may_be_own(&self, property: &PropertyRecord) -> bool {
        !self.declared_with_a_private_name(property)
            && (property.kind == MemberKind::Field || !self.declared_in_a_class(property))
    }

    /// The names an object held as `face` may have of its own.
    fn keys_held_as(&self, face: TypeId) -> impl Iterator<Item = &PropertyKey> {
        let held = self.held_members();
        let held = held.get().expect("made by `held_members`");
        held.held_as(self.snapshot, face)
            .into_iter()
            .flat_map(move |ty| self.properties_of(ty))
            .filter(move |property| self.may_be_own(property))
            .map(|property| &property.name)
    }

    /// Whether `value`'s objects have the symbol `key`, by kind.
    pub(super) fn kinds_by_symbol(
        &mut self,
        id: NodeId,
        object: ValueId,
        reach: &Reach,
        question: Question,
        key: Option<TypeId>,
    ) -> Vec<Kind<Has>> {
        let mut kinds: Vec<Kind<Has>> = Vec::new();
        for kind in self.kinds_of_object(id, object, reach, question) {
            // The same names, and each its own symbols: types laid out alike are
            // one kind still.
            let mut alike: Vec<(Vec<TypeId>, Has)> = Vec::new();
            for ty in kind.classes {
                let mut has = self.has_a_symbol(ty, &kind.test, question, key);
                if has == Has::Constant(false)
                    && key.map_or_else(
                        || !kind.keys.rest_symbols.is_empty(),
                        |key| kind.keys.rest_symbols.contains(&key),
                    )
                {
                    has = Has::Unsure;
                }
                let with = alike
                    .iter_mut()
                    .find(|(types, _)| self.laid_out_alike(types[0], ty));
                match with {
                    Some((types, answer)) if kind.test == ClassTest::Layout => {
                        types.push(ty);
                        if *answer != has {
                            *answer = Has::Unsure;
                        }
                    }
                    _ => alike.push((vec![ty], has)),
                }
            }
            for (classes, has) in alike {
                match kinds
                    .last_mut()
                    .filter(|last| last.keys == has && last.test == kind.test)
                {
                    Some(last) => last.classes.extend(classes),
                    None => kinds.push(Kind {
                        classes,
                        test: kind.test.clone(),
                        keys: has,
                    }),
                }
            }
        }
        kinds
    }

    /// Whether the objects of two types have one layout.
    pub(super) fn laid_out_alike(&self, one: TypeId, other: TypeId) -> bool {
        let shape = |ty: TypeId| {
            self.layouts
                .iter()
                .find(|layout| layout.types.contains(&ty))
        };
        one == other
            || matches!((shape(one), shape(other)), (Some(one), Some(other))
                if one.same_shape(&other.fields, &other.methods, other.base))
    }

    /// Whether the objects of `ty`, told by `test`, have the symbol `key`, or
    /// any symbol at all where only the run knows it.
    fn has_a_symbol(
        &self,
        ty: TypeId,
        test: &ClassTest,
        question: Question,
        key: Option<TypeId>,
    ) -> Has {
        let mut answer = Has::Constant(false);
        for property in self.properties_of(ty) {
            let PropertyKey::Symbol(symbol) = property.name else {
                continue;
            };
            if key.is_some_and(|key| key != symbol) {
                continue;
            }
            let of_a_class = property.kind != MemberKind::Field
                && (self.declared_in_a_class(property) || *test == ClassTest::Class);
            let has = question == Question::Member || !of_a_class;
            let said = !property.optional
                && (property.kind == MemberKind::Field
                    || of_a_class
                    || self.declared_in_an_object_literal(property));
            answer = match key {
                Some(_) if said => Has::Constant(has),
                Some(_) if property.optional && has => {
                    match self.presence_of_key(ty, &property.name) {
                        Some(Presence::Bit(bit)) => Has::Bit(bit),
                        _ => Has::Unsure,
                    }
                }
                None if said && !has => answer,
                _ => Has::Unsure,
            };
        }
        answer
    }

    /// Whether every object `reach` allows has the member `name`, because each
    /// type it is held at requires it.
    pub(super) fn required_by(&self, reach: &Reach, name: &str) -> bool {
        reach.requires(self, name)
    }
}

impl Keys {
    /// Add names to a list that has none of them yet.
    fn add(&mut self, always: BTreeSet<String>, unsure: BTreeSet<String>) {
        let recorded: FxHashSet<&String> = self.recorded.iter().collect();
        let mut sure: BTreeSet<String> = std::mem::take(&mut self.always).into_iter().collect();
        sure.extend(always.into_iter().filter(|name| !recorded.contains(name)));
        let mut other: BTreeSet<String> = std::mem::take(&mut self.unsure).into_iter().collect();
        other.extend(unsure.into_iter().filter(|name| !recorded.contains(name)));
        other.retain(|name| !sure.contains(name));
        self.always = sure.into_iter().collect();
        self.unsure = other.into_iter().collect();
    }
}
