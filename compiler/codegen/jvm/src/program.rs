//! The program this backend renders, with the facts it derives once.
//!
//! **A whole-program fact asked per descriptor has to be computed once.**
//! Whether a face is split ([`crate::split_faces`]) changes how every value of
//! it is spelled, so `types::reference_class` asks it for each object type it
//! names -- every parameter, field, frame entry and call. Answered from the
//! layouts each time, that is a scan of the program per descriptor. So the
//! answer is taken once, here, and every function of this backend is handed
//! this rather than the bare `Program`, which it dereferences to: the core's
//! questions are asked of it unchanged, and the compiler says where a fact of
//! this backend's has to reach.

use std::ops::Deref;

use nts_core::hir::{
    Callee, Func, HirType, Layout, ManagedType, OpKind, Program, ValueId,
    memory::{ArrayGrowth, ArrayGrowthFacts},
};
use nts_semantic_schema::TypeId;
use rustc_hash::{FxHashMap, FxHashSet};

#[derive(Debug)]
pub struct JvmProgram<'a> {
    program: &'a Program,
    pub(crate) regexps: nts_codegen_common::regexp::MatcherIndex<'a>,
    pub(crate) key_names: crate::key_names::Lists<'a>,
    pub(crate) identities: nts_core::hir::ClassLayouts<'a>,
    pub(crate) shared_reactions: crate::shared_reactions::Index<'a>,
    pub(crate) arrays: ArrayGrowthFacts,
    array_signatures: Vec<ArraySignature>,
    array_fields: FxHashMap<(usize, usize), ArrayGrowth>,
    /// The first physical layout for each semantic type, shared by JVM facts.
    by_type: FxHashMap<TypeId, usize>,
    pub(crate) bases: crate::hierarchy::Bases,
    pub(crate) strings: crate::builder::Plan<'a>,
    pub(crate) slot_strings: crate::builder::slots::Plan<'a>,
    guarded_members: FxHashMap<usize, crate::guarded_members::Member>,
    /// Every type a split face's layout holds; see [`crate::split_faces`].
    split: FxHashSet<TypeId>,
    /// Per split face, by layout index, every layout whose values it can hold:
    /// see [`Self::member`].
    members: FxHashMap<usize, FxHashSet<usize>>,
    /// Per layout, the split faces its class implements itself, in layout
    /// order: see [`Self::implemented`].
    implemented: FxHashMap<usize, Vec<usize>>,
    /// Each field family slot's declared accessor, which is what a call
    /// through the slot names; see [`Self::selector`].
    selectors: FxHashMap<u32, (&'a str, Option<TypeId>)>,
    /// Existing field-family and provided-generator slots are implementation
    /// protocols, distinct from authored Java method contracts.
    protocol_slots: FxHashSet<usize>,
    /// Actual first-parameter types of source-published missing-field defaults
    /// installed at field-family slots. Source faces and row receivers differ.
    selector_receivers: FxHashMap<&'a str, TypeId>,
    /// The dispatch slots some layout fills with a body; see [`Self::live`].
    live: FxHashSet<usize>,
    /// `(layout, field)` for every field some operation reads or writes by
    /// position through a value of that layout's type; see [`Self::reached`].
    positional: FxHashSet<(usize, u32)>,
    /// Each module global's static field, by global index; see
    /// [`Self::global_field`].
    global_fields: Vec<String>,
    /// One method namespace for public names and allocated internal bodies.
    implementation_names: FxHashMap<&'a str, String>,
    /// The exact existing alias/namespace Java publication population.
    published: FxHashSet<&'a str>,
    /// Per layout, its proved declared interface parents and whether its
    /// whole declared chain is proved; see [`Self::declared_parents`].
    declared: DeclaredAncestry,
    /// One collision-free definedness name per primitive optional field.
    field_components: crate::field_storage::Names,
    /// The hierarchy's indexed field-name and declaring-owner answer.
    fields: crate::hierarchy::Fields,
    /// The layouts emitted as interfaces that some operation allocates, by
    /// layout index; see [`Self::built_interface`].
    built_interfaces: FxHashSet<usize>,
}

/// Declared interface ancestry, from `InterfaceIdentity::parents` alone.
///
/// Semantic ancestry is never inferred from physical prefixes, holder flow
/// or same-shaped storage: an edge exists here only where the core
/// published a declared parent for that exact instantiation. A layout is
/// *proved* when every identity type it holds has a parents entry, every
/// parent resolves to an interface identity's layout, the chain above it
/// is likewise proved and acyclic, and its physical superclass chain
/// (`hierarchy::jvm_base`) names only declared ancestors. Anything else --
/// a missing entry (unknown), a concrete parent, a cycle, a physical base
/// the declarations do not explain -- keeps the floor a face has today.
#[derive(Debug, Default)]
struct DeclaredAncestry {
    /// Per layout index, its direct declared parents' layout indices, in
    /// declaration order with same-layout edges collapsed. Empty where the
    /// layout is no face or its ancestry is not proved.
    parents: Vec<Vec<usize>>,
    /// Per layout index, every declared ancestor's layout index.
    ancestors: Vec<FxHashSet<usize>>,
    /// Per layout index, whether its declared chain is proved whole.
    proved: Vec<bool>,
}

/// Each layout's own declared edges, before the chain above them is asked:
/// a layout holding an identity type with no parents entry, a parent with
/// no layout, or a parent that is no interface identity (a concrete
/// parent) is not proved, however its fields line up.
fn declared_edges(
    program: &Program,
    by_type: &FxHashMap<TypeId, usize>,
    identity_of: &FxHashMap<TypeId, &nts_core::hir::InterfaceIdentity>,
) -> (Vec<Vec<usize>>, Vec<bool>) {
    let count = program.layouts.len();
    let mut parents: Vec<Vec<usize>> = vec![Vec::new(); count];
    let mut local: Vec<bool> = vec![false; count];
    for (at, layout) in program.layouts.iter().enumerate() {
        let mut proved = false;
        let mut edges: Vec<usize> = Vec::new();
        for id in &layout.types {
            let Some(identity) = identity_of.get(id) else {
                continue;
            };
            proved = true;
            let Some(declared) = identity.parents.get(id) else {
                proved = false;
                break;
            };
            for parent in declared {
                if !identity_of.contains_key(parent) {
                    proved = false;
                    break;
                }
                let Some(&parent_at) = by_type.get(parent) else {
                    proved = false;
                    break;
                };
                // A semantic edge within one shared layout is no edge
                // here: there is one class and at most one companion.
                if parent_at != at && !edges.contains(&parent_at) {
                    edges.push(parent_at);
                }
            }
            if !proved {
                break;
            }
        }
        local[at] = proved;
        if proved {
            parents[at] = edges;
        }
    }
    (parents, local)
}

/// Whether layout `at`'s declared chain is proved whole: its own edges,
/// every ancestor's, no cycle, and its physical superclass chain naming
/// only declared ancestors. A parent emitted as a JVM interface is a
/// proved leaf -- its own edges are that interface's, emitted with it,
/// and no companion stands for it.
fn declared_chain(
    facts: &JvmProgram<'_>,
    parents: &[Vec<usize>],
    local: &[bool],
    at: usize,
    state: &mut [u8],
    ancestors: &mut [FxHashSet<usize>],
    proved: &mut [bool],
) -> bool {
    match state[at] {
        1 => return false,
        2 => return proved[at],
        _ => {}
    }
    state[at] = 1;
    let layout = &facts.program.layouts[at];
    let mut whole = local[at];
    let mut above: FxHashSet<usize> = FxHashSet::default();
    if whole {
        for &parent in &parents[at] {
            above.insert(parent);
            let parent_layout = &facts.program.layouts[parent];
            if crate::hierarchy::is_interface(facts, parent_layout) {
                continue;
            }
            if !declared_chain(facts, parents, local, parent, state, ancestors, proved) {
                whole = false;
                break;
            }
            above.extend(ancestors[parent].iter().copied());
        }
    }
    if whole {
        whole = crate::hierarchy::ancestry(facts, layout)
            .iter()
            .skip(1)
            .all(|base| {
                facts
                    .index(base)
                    .is_some_and(|base_at| above.contains(&base_at))
            });
    }
    state[at] = 2;
    proved[at] = whole;
    if whole {
        ancestors[at] = above;
    }
    whole
}

impl<'a> JvmProgram<'a> {
    #[must_use]
    pub fn new(program: &'a Program) -> Self {
        let mut local_types = FxHashMap::default();
        let mut by_type = FxHashMap::default();
        for (at, layout) in program.layouts.iter().enumerate() {
            let local = !nts_core::hir::runtime::is_foreign_layout_name(&layout.name);
            for id in &layout.types {
                local_types.entry(*id).or_insert(local);
                by_type.entry(*id).or_insert(at);
            }
        }
        let selectors: FxHashMap<_, _> = program
            .interface_access
            .families
            .iter()
            .flat_map(|family| {
                let local_types = &local_types;
                std::iter::once(&family.getter)
                    .chain(family.setter.iter())
                    .chain(family.raising.iter())
                    .map(move |entry| {
                        let face = local_types
                            .get(&family.face)
                            .copied()
                            .unwrap_or(false)
                            .then_some(family.face);
                        (entry.slot, (entry.declared.as_str(), face))
                    })
            })
            .collect();
        let bodies: FxHashMap<_, _> = program
            .funcs
            .iter()
            .filter(|func| !func.abstract_declaration)
            .map(|func| (func.name.as_str(), func))
            .collect();
        let mut live = FxHashSet::default();
        let protocol_slots = protocol_slots(program, selectors.keys().copied());
        let mut selector_receivers = FxHashMap::default();
        for layout in &program.layouts {
            for (&slot, entry) in &layout.methods {
                let slot = slot as usize;
                let Some(func) = bodies.get(entry.as_str()) else {
                    continue;
                };
                live.insert(slot);
                if program
                    .interface_access
                    .default_bodies
                    .contains_key(func.name.as_str())
                    && u32::try_from(slot).is_ok_and(|slot| selectors.contains_key(&slot))
                    && let Some(nts_core::hir::HirType::Managed(
                        nts_core::hir::ManagedType::Object(receiver),
                    )) = func.params.first().map(|param| &param.ty)
                {
                    selector_receivers.insert(func.name.as_str(), *receiver);
                }
            }
        }
        let published = crate::entry::published(program);
        let implementation_names = crate::entry::implementation_names(program, &published);
        let mut facts = Self {
            program,
            regexps: nts_codegen_common::regexp::MatcherIndex::placed(program),
            key_names: crate::key_names::Lists::placed(program),
            identities: nts_core::hir::ClassLayouts::new(program),
            shared_reactions: crate::shared_reactions::Index::placed(program, &by_type),
            arrays: ArrayGrowthFacts::default(),
            array_signatures: Vec::new(),
            array_fields: FxHashMap::default(),
            by_type,
            bases: crate::hierarchy::Bases::default(),
            strings: crate::builder::Plan::new(program),
            slot_strings: crate::builder::slots::Plan::default(),
            guarded_members: FxHashMap::default(),
            split: FxHashSet::default(),
            members: FxHashMap::default(),
            implemented: FxHashMap::default(),
            selectors,
            protocol_slots,
            selector_receivers,
            live,
            positional: FxHashSet::default(),
            global_fields: global_fields(program),
            implementation_names,
            published,
            declared: DeclaredAncestry::default(),
            field_components: crate::field_storage::Names::default(),
            fields: crate::hierarchy::Fields::default(),
            built_interfaces: FxHashSet::default(),
        };
        facts.settle();
        facts
    }

    /// The facts that read others, in the order they need them.
    fn settle(&mut self) {
        self.bases = crate::hierarchy::Bases::new(self);
        self.fields = crate::hierarchy::Fields::new(self);
        self.prepare_array_storage();
        self.positional = self.positional_accesses();
        self.declared = self.declared_ancestry();
        self.settle_faces();
        self.slot_strings = crate::builder::slots::Plan::new(self);
        self.guarded_members = crate::guarded_members::plan(self);
        self.field_components = crate::field_storage::Names::new(self);
        self.built_interfaces = crate::constructed_interfaces(self)
            .into_iter()
            .map(|(at, _)| at)
            .collect();
    }

    /// Whether a layout emitted as an interface `X` has the class `X$Object`
    /// its own allocations are (`types::instance_class`). Asking whether an
    /// object *is* one of those names that class: every class implementing `X`
    /// is an instance of `X` too.
    pub(crate) fn built_interface(&self, layout: &Layout) -> bool {
        !self.built_interfaces.is_empty()
            && self
                .index(layout)
                .is_some_and(|at| self.built_interfaces.contains(&at))
    }

    fn prepare_array_storage(&mut self) {
        self.arrays = ArrayGrowthFacts::with_storage(
            self.program,
            |layout, field| {
                let owner =
                    crate::hierarchy::declares_field(self, &self.program.layouts[layout], field);
                self.index(owner).unwrap_or(layout)
            },
            crate::types::wrapper,
            &|func, callee, args| self.fixed_foreign_arrays(func, callee, args),
        );
        self.array_signatures = array_signatures(self.program, &self.arrays, &self.selectors);
        self.array_fields =
            self.array_field_storage(|layout, field| self.arrays.field(layout, field));
    }

    /// A Java array has immutable length. A matching reference array can
    /// keep its outer storage while exposing the references in its slots.
    /// An adopted result detaches before any change to its own array length.
    fn fixed_foreign_arrays(&self, func: &Func, callee: &Callee, args: &[ValueId]) -> Vec<usize> {
        use nts_core::hir::runtime::ForeignKind;
        let (Callee::Direct(key) | Callee::External(key)) = callee else {
            return Vec::new();
        };
        let Some(bound) = self.program.foreign.get(key) else {
            return Vec::new();
        };
        let Some((_, member, descriptor)) = nts_jvm_emitter::bind::split_key(key) else {
            return Vec::new();
        };
        let Some(parameters) = nts_jvm_emitter::descriptor::parameters(descriptor) else {
            return Vec::new();
        };
        if matches!(bound.kind, ForeignKind::Field | ForeignKind::StaticField) {
            return Vec::new();
        }
        let receiver = !matches!(bound.kind, ForeignKind::Static)
            && (member != "<init>" || args.len() > parameters.len());
        let offset = usize::from(receiver);
        if args.len() != offset + parameters.len() {
            return Vec::new();
        }

        let shape = crate::types::Shape::of(self);
        args.iter()
            .enumerate()
            .skip(offset)
            .zip(parameters)
            .filter_map(|((index, &arg), want)| {
                let ty = &func.value(arg).ty;
                if !matches!(ty, HirType::Managed(ManagedType::Array(_))) {
                    return None;
                }
                let bare = crate::types::descriptor(shape, ty)?;
                match bare.as_str() {
                    "[D" if crate::ops::number_array_conversion(want).is_some() => Some(index),
                    "[Z" if want == "[Z" => Some(index),
                    from if from == want && want.starts_with("[L") => Some(index),
                    _ => None,
                }
            })
            .collect()
    }

    /// The same first-layout rule as core's lookup, indexed once.
    #[must_use]
    pub fn layout(&self, id: TypeId) -> Option<&'a Layout> {
        self.program.layouts.get(self.layout_index(id)?)
    }

    pub(crate) fn layout_index(&self, id: TypeId) -> Option<usize> {
        self.by_type.get(&id).copied()
    }

    #[must_use]
    pub fn base_layout(&self, layout: &Layout) -> Option<usize> {
        self.layout_index(layout.base?)
    }

    pub(crate) fn field_defined_name(&self, owner: &Layout, at: usize) -> Option<&str> {
        self.field_components.flag(self, owner, at)
    }

    pub(crate) fn field_name(&self, owner: &Layout, at: usize) -> Option<&str> {
        self.fields.name(self.index(owner)?, at)
    }

    pub(crate) fn field_names(&self, owner: &Layout) -> Option<&[Result<String, String>]> {
        self.fields.names(self.index(owner)?)
    }

    pub(crate) fn resolved_field(
        &self,
        layout: &Layout,
        at: usize,
    ) -> Option<crate::hierarchy::ResolvedField<'_>> {
        self.fields.resolve(self, layout, at)
    }

    /// `func` belongs to this program; every body and overload shares this plan.
    /// The actual entry name used by publication and every compiled call.
    #[must_use]
    pub fn implementation_name(&self, func: &nts_core::hir::Func) -> &str {
        &self.implementation_names[func.name.as_str()]
    }

    pub(crate) fn public_entry(&self, func: &nts_core::hir::Func) -> bool {
        func.exported || self.published.contains(func.name.as_str())
    }

    /// An additional internal selector, never the public ordinary spelling.
    pub(crate) fn guarded_member(&self, slot: usize) -> Option<&str> {
        self.guarded_spelling(slot).ok().flatten()
    }
    pub(crate) fn guarded_spelling(&self, slot: usize) -> Result<Option<&str>, String> {
        self.guarded_members
            .get(&slot)
            .map(|member| member.name.as_deref().map_err(Clone::clone))
            .transpose()
    }

    /// The sole owner introducing this internal contract. Interface descendants
    /// inherit it without an abstract redeclaration or a second default.
    pub(crate) fn guarded_default(&self, layout: &Layout, slot: usize) -> bool {
        self.guarded_members.get(&slot).is_some_and(|member| {
            self.index(layout) == Some(member.default_owner)
                && match member.kind {
                    crate::guarded_members::ContractKind::Interface => {
                        crate::hierarchy::is_interface(self, layout)
                    }
                    crate::guarded_members::ContractKind::Companion => self.is_split(layout),
                    crate::guarded_members::ContractKind::ClassContract => {
                        !crate::hierarchy::is_interface(self, layout) && !self.is_split(layout)
                    }
                }
        })
    }

    /// Every field read or written by position through a value of its
    /// layout's type, in any function -- a family default's included, since a
    /// default reads the face's own storage.
    fn positional_accesses(&self) -> FxHashSet<(usize, u32)> {
        let program = self.program;
        let mut found = FxHashSet::default();
        for func in &program.funcs {
            for op in &func.values {
                let (nts_core::hir::OpKind::FieldGet { object, field }
                | nts_core::hir::OpKind::FieldSet { object, field, .. }) = &op.kind
                else {
                    continue;
                };
                let Some(nts_core::hir::HirType::Managed(nts_core::hir::ManagedType::Object(id))) =
                    func.values.get(object.0 as usize).map(|value| &value.ty)
                else {
                    continue;
                };
                if let Some(at) = self.layout_index(*id) {
                    found.insert((at, *field));
                }
            }
        }
        found
    }

    /// Whether some operation reads or writes field `field` by position
    /// through a value of `layout`'s type. A field of a face no operation
    /// reaches that way is one no holder has to keep where the face does, and
    /// one its companion interface needs no accessor for.
    #[must_use]
    pub fn reached(&self, layout: &Layout, field: u32) -> bool {
        self.index(layout)
            .is_some_and(|at| self.positional.contains(&(at, field)))
    }

    /// Every layout's declared interface parents, as far as the core proved
    /// them; see [`DeclaredAncestry`].
    fn declared_ancestry(&self) -> DeclaredAncestry {
        let program = self.program;
        let count = program.layouts.len();
        let mut identity_of: FxHashMap<TypeId, &nts_core::hir::InterfaceIdentity> =
            FxHashMap::default();
        for identity in &program.interface_identities {
            for id in &identity.types {
                identity_of.entry(*id).or_insert(identity);
            }
        }
        let (mut parents, local) = declared_edges(program, &self.by_type, &identity_of);
        let mut state = vec![0u8; count];
        let mut ancestors: Vec<FxHashSet<usize>> = vec![FxHashSet::default(); count];
        let mut proved = vec![false; count];
        for at in 0..count {
            declared_chain(
                self,
                &parents,
                &local,
                at,
                &mut state,
                &mut ancestors,
                &mut proved,
            );
        }
        for at in 0..count {
            if !proved[at] {
                parents[at].clear();
                ancestors[at].clear();
            }
        }
        DeclaredAncestry {
            parents,
            ancestors,
            proved,
        }
    }

    /// `layout`'s direct declared interface parents, where its whole chain
    /// is proved; empty otherwise.
    #[must_use]
    pub fn declared_parents<'p>(&'p self, layout: &Layout) -> Vec<&'p Layout> {
        let program = self.program;
        self.index(layout)
            .and_then(|at| self.declared.parents.get(at))
            .map(|edges| edges.iter().map(|&at| &program.layouts[at]).collect())
            .unwrap_or_default()
    }

    /// Whether `layout`'s declared interface chain is proved whole.
    #[must_use]
    pub fn declared_proved(&self, layout: &Layout) -> bool {
        self.index(layout)
            .and_then(|at| self.declared.proved.get(at))
            .copied()
            .unwrap_or(false)
    }

    /// Which faces split, who belongs to each, and who implements which.
    ///
    /// **A face's values are its holders' and its holders' values.** A class
    /// holding face `L`, where `L` itself flows into face `M`, is a value of
    /// `M` too, and an `invokeinterface M$Face` reaches it. So each split face's
    /// members are the closure of its direct holders through every holder that
    /// is a face, and every member class implements the companion interface
    /// itself. Companion interfaces extend each other only along declared
    /// ancestry ([`DeclaredAncestry`]): two faces that merely flow into each
    /// other made them extend each other, and the JVM refused every class
    /// that loaded either -- `ClassCircularityError` in `in-operator` and
    /// four runtime modules. The declared graph is acyclic where proved,
    /// which is what reopens the door for it and nothing else.
    ///
    /// **Declared ancestry closes membership upward.** A holder of a child
    /// face is a value of every declared ancestor whether or not a value of
    /// it ever flows into an ancestor-typed place, and the child's own
    /// layout is one too. Each is admitted only where it can be a value of
    /// that ancestor itself ([`crate::split_faces::can_be`]): proof for the
    /// child alone does not prove the parent. An ancestor of a split face
    /// splits too, even with no direct holder of its own, because the
    /// child's companion extends its companion.
    fn settle_faces(&mut self) {
        let program = self.program;
        let direct: Vec<Vec<usize>> = program
            .layouts
            .iter()
            .map(|face| {
                if crate::split_faces::candidate(self, face) {
                    crate::split_faces::holders(self, face)
                        .into_iter()
                        .filter_map(|holder| self.index(holder))
                        .collect()
                } else {
                    Vec::new()
                }
            })
            .collect();
        let member_sets = self.close_members(&direct);
        let descends = |face: &Layout, member: usize| {
            crate::hierarchy::ancestry(self, &program.layouts[member])
                .iter()
                .any(|above| std::ptr::eq(*above, face))
        };
        let mut split: FxHashSet<usize> = FxHashSet::default();
        for (at, face) in program.layouts.iter().enumerate() {
            if crate::split_faces::eligible(self, face)
                && member_sets[at]
                    .iter()
                    .any(|member| !descends(face, *member))
            {
                split.insert(at);
            }
        }
        // A split face's companions extend its declared ancestors'
        // companions, so every proved, eligible ancestor splits too.
        let mut queue: Vec<usize> = split.iter().copied().collect();
        while let Some(at) = queue.pop() {
            for &ancestor in &self.declared.ancestors[at] {
                if !split.contains(&ancestor)
                    && crate::split_faces::eligible(self, &program.layouts[ancestor])
                {
                    split.insert(ancestor);
                    queue.push(ancestor);
                }
            }
        }
        for at in split {
            let face = &program.layouts[at];
            self.split.extend(face.types.iter().copied());
            self.members.insert(at, member_sets[at].clone());
        }
        // Each member implements the interface itself unless its class is the
        // face's or one below it, or a class above it is a member already.
        let mut implemented: FxHashMap<usize, Vec<usize>> = FxHashMap::default();
        let mut faces: Vec<&usize> = self.members.keys().collect();
        faces.sort_unstable();
        for &face in faces {
            let set = &self.members[&face];
            for &member in set {
                let chain = crate::hierarchy::ancestry(self, &program.layouts[member]);
                let inherits = chain.iter().skip(1).any(|above| {
                    self.index(above)
                        .is_some_and(|at| at == face || set.contains(&at))
                });
                let is_face = chain.iter().any(|at| self.index(at) == Some(face));
                if !inherits && !is_face {
                    implemented.entry(member).or_default().push(face);
                }
            }
        }
        self.implemented = implemented;
    }

    /// Every face's members, closed under holder flow and under declared
    /// ancestry, each admission re-asked of the face it joins.
    ///
    /// Flow first, as settlement always closed it. Then ancestry, in
    /// descendant-first order over the declared graph: a face pushes
    /// itself and its members into every ancestor, expanded through
    /// holder flow there too, so when an ancestor's turn comes its set
    /// already holds what its descendants contributed and one pass
    /// suffices.
    fn close_members(&self, direct: &[Vec<usize>]) -> Vec<FxHashSet<usize>> {
        let program = self.program;
        let mut can: FxHashMap<(usize, usize), bool> = FxHashMap::default();
        let mut admit = |facts: &Self, face: usize, candidate: usize| {
            *can.entry((face, candidate)).or_insert_with(|| {
                crate::split_faces::can_be(
                    facts,
                    &program.layouts[face],
                    &program.layouts[candidate],
                )
            })
        };
        let mut member_sets: Vec<FxHashSet<usize>> =
            vec![FxHashSet::default(); program.layouts.len()];
        for (at, face) in program.layouts.iter().enumerate() {
            if !crate::split_faces::is_face(self, face) {
                continue;
            }
            let mut queue: Vec<usize> = direct[at].clone();
            while let Some(next) = queue.pop() {
                // A holder of a holder is a member only if it can be a
                // value of *this* face: one keeping the field it reaches
                // somewhere else is not, whatever the face between them
                // allows -- 3258 refusing accessor stubs when the closure
                // did not ask.
                if next == at || member_sets[at].contains(&next) || !admit(self, at, next) {
                    continue;
                }
                member_sets[at].insert(next);
                queue.extend(direct[next].iter().copied());
            }
        }
        for at in self.descendant_first() {
            if !self.declared.proved[at] {
                continue;
            }
            let candidates: Vec<usize> = std::iter::once(at)
                .chain(member_sets[at].iter().copied())
                .collect();
            for &ancestor in &self.declared.ancestors[at] {
                let mut queue: Vec<usize> = candidates.clone();
                while let Some(candidate) = queue.pop() {
                    if candidate == ancestor
                        || member_sets[ancestor].contains(&candidate)
                        || !admit(self, ancestor, candidate)
                    {
                        continue;
                    }
                    member_sets[ancestor].insert(candidate);
                    queue.extend(direct[candidate].iter().copied());
                }
            }
        }
        member_sets
    }

    /// Layout indices with every declared descendant before its ancestors:
    /// a post-order over the declared graph, reversed. Unproved layouts
    /// have no edges and sit anywhere.
    fn descendant_first(&self) -> Vec<usize> {
        fn visit(parents: &[Vec<usize>], at: usize, state: &mut [u8], order: &mut Vec<usize>) {
            if state[at] != 0 {
                return;
            }
            state[at] = 1;
            for &parent in &parents[at] {
                visit(parents, parent, state, order);
            }
            state[at] = 2;
            order.push(at);
        }
        let count = self.program.layouts.len();
        let mut state = vec![0u8; count];
        let mut order: Vec<usize> = Vec::with_capacity(count);
        for at in 0..count {
            visit(&self.declared.parents, at, &mut state, &mut order);
        }
        order.reverse();
        order
    }

    /// The core's program, for a caller that needs the type itself.
    #[must_use]
    pub fn program(&self) -> &'a Program {
        self.program
    }

    pub(crate) fn function_index(&self, func: &Func) -> Option<usize> {
        let range = self.program.funcs.as_ptr_range();
        let at = std::ptr::from_ref(func);
        range
            .contains(&at)
            .then(|| (at as usize - range.start as usize) / std::mem::size_of::<Func>())
    }

    pub(crate) fn array_parameter(&self, func: &Func, slot: usize) -> ArrayGrowth {
        self.function_index(func)
            .and_then(|at| {
                self.array_signatures[at]
                    .parameters
                    .get(slot)
                    .copied()
                    .flatten()
            })
            .unwrap_or_default()
    }

    pub(crate) fn array_return(&self, func: &Func) -> ArrayGrowth {
        self.function_index(func)
            .and_then(|at| self.array_signatures[at].returned)
            .unwrap_or_default()
    }

    fn array_field_storage(
        &self,
        growth: impl Fn(usize, usize) -> Option<ArrayGrowth>,
    ) -> FxHashMap<(usize, usize), ArrayGrowth> {
        let mut fields = FxHashMap::default();
        for (index, layout) in self.program.layouts.iter().enumerate() {
            for (at, field) in layout.fields.iter().enumerate() {
                if matches!(field.ty, HirType::Managed(ManagedType::Array(_)))
                    && let Some(growth) = growth(index, at)
                    && let Some(owner) =
                        self.index(crate::hierarchy::declares_field(self, layout, at))
                {
                    fields
                        .entry((owner, at))
                        .and_modify(|(earlier, previous): &mut (ArrayGrowth, usize)| {
                            assert_eq!(
                                *earlier,
                                growth,
                                "internal compiler error: inconsistent array layout for {}.{} through {} and {}",
                                self.program.layouts[owner].name,
                                self.program.layouts[owner].fields[at].name,
                                self.program.layouts[*previous].name,
                                layout.name,
                            );
                        })
                        .or_insert((growth, index));
                }
            }
        }
        fields
            .into_iter()
            .map(|(slot, (growth, _))| (slot, growth))
            .collect()
    }

    fn observed_array_field(&self, layout: &Layout, at: usize) -> Option<ArrayGrowth> {
        let owner = crate::hierarchy::declares_field(self, layout, at);
        self.array_fields.get(&(self.index(owner)?, at)).copied()
    }

    pub(crate) fn array_field(&self, owner: &Layout, at: usize) -> ArrayGrowth {
        self.observed_array_field(owner, at).unwrap_or_default()
    }

    pub(crate) fn array_accessor(&self, face: &Layout, at: u32) -> ArrayGrowth {
        let own = self.observed_array_field(face, at as usize);
        self.index(face)
            .and_then(|index| self.members.get(&index))
            .into_iter()
            .flatten()
            .map(|&holder| &self.program.layouts[holder])
            .filter(|holder| crate::split_faces::positional(holder, face, at).is_some())
            .filter_map(|holder| self.observed_array_field(holder, at as usize))
            .chain(own)
            .reduce(ArrayGrowth::join)
            .unwrap_or_default()
    }

    /// `layout`'s index in the program's layouts, if it is one of them.
    #[must_use]
    pub fn index(&self, layout: &Layout) -> Option<usize> {
        #[cfg(test)]
        crate::hierarchy::field_cost::note(|c| c.index_visits += 1);
        let range = self.program.layouts.as_ptr_range();
        let at = std::ptr::from_ref(layout);
        range
            .contains(&at)
            .then(|| (at as usize - range.start as usize) / std::mem::size_of::<Layout>())
    }

    /// Whether some layout fills dispatch slot `slot` with a body: a slot that
    /// no class does is one no call reaches, since reachability keeps a body
    /// wherever a call can. A face still declares it.
    #[must_use]
    pub fn live(&self, slot: usize) -> bool {
        self.live.contains(&slot)
    }

    /// Whether `layout` is a split face.
    #[must_use]
    pub fn is_split(&self, layout: &Layout) -> bool {
        layout.types.iter().any(|id| self.split.contains(id))
    }

    /// Whether split face `face` can hold a value of `layout`: `layout` is one
    /// of its members ([`Self::settle_faces`]).
    #[must_use]
    pub fn member(&self, face: &Layout, layout: &Layout) -> bool {
        let (Some(face), Some(layout)) = (self.index(face), self.index(layout)) else {
            return false;
        };
        self.members
            .get(&face)
            .is_some_and(|members| members.contains(&layout))
    }

    /// The split faces `layout`'s class implements itself, in layout order.
    #[must_use]
    pub fn implemented(&self, layout: &Layout) -> Vec<&'a Layout> {
        let program = self.program;
        self.index(layout)
            .and_then(|at| self.implemented.get(&at))
            .map(|faces| faces.iter().map(|&at| &program.layouts[at]).collect())
            .unwrap_or_default()
    }

    /// The declared accessor of a field family's slot: the name a call through
    /// the slot carries (`Callee::Virtual`), and so the name every class's
    /// method there must have. A layout's own table holds its *row* at the
    /// slot -- `Point#nts$get$x@interface1@1` on the face itself -- and naming
    /// a method after that was a member the call never reached.
    /// The static field module global `index` is stored in.
    ///
    /// Public globals retain the authored mangler's name. Private storage uses
    /// the catalogue role and actual global index, outside the mangler's image.
    #[must_use]
    pub fn global_field(&self, index: usize) -> &str {
        &self.global_fields[index]
    }

    pub(crate) fn foreign_static(&self, binding: &str) -> Result<Option<&str>, ()> {
        let Some((class, member)) = binding.split_once('.') else {
            return Ok(None);
        };
        let mut hits = self.foreign.iter().filter(|(key, row)| {
            matches!(row.kind, nts_core::hir::runtime::ForeignKind::StaticField)
                && key.split_once(':').is_some_and(|(head, _)| {
                    head.rsplit_once('.').is_some_and(|(owner, name)| {
                        name == member
                            && (owner == class
                                || owner
                                    .strip_suffix(class)
                                    .is_some_and(|prefix| prefix.ends_with('/')))
                    })
                })
        });
        match (hits.next(), hits.next()) {
            (Some((key, _)), None) => Ok(Some(key.as_str())),
            (None, _) => Ok(None),
            _ => Err(()),
        }
    }

    pub(crate) fn global_descriptor(
        &self,
        shape: crate::types::Shape<'_>,
        index: usize,
    ) -> Option<String> {
        if self.slot_strings.global(index) {
            Some(crate::builder::slots::DESCRIPTOR.to_owned())
        } else {
            crate::types::descriptor(shape.global(index), &self.globals.get(index)?.ty)
        }
    }

    #[must_use]
    pub fn selector(&self, slot: usize) -> Option<&'a str> {
        u32::try_from(slot)
            .ok()
            .and_then(|slot| self.selectors.get(&slot).map(|(declared, _)| *declared))
    }

    /// The owned family declaration on this face, whether or not allocation
    /// supplied a concrete row in the face's method table.
    pub(crate) fn declared_selector(&self, layout: &Layout, slot: usize) -> Option<&'a str> {
        let (declared, face) = self.selectors.get(&u32::try_from(slot).ok()?)?;
        face.is_some_and(|face| layout.types.contains(&face))
            .then_some(*declared)
    }

    /// Render the actual semantic row, independent of table population.
    pub fn dispatch_name(&self, slot: usize) -> Result<String, String> {
        crate::member_identity::dispatch(self, slot)
    }

    pub(crate) fn protocol_slots(&self) -> impl Iterator<Item = usize> + '_ {
        self.protocol_slots.iter().copied()
    }

    pub(crate) fn protocol_member(&self, slot: usize) -> Result<Option<String>, String> {
        if self.protocol_slots.contains(&slot) {
            self.dispatch_name(slot).map(Some)
        } else {
            Ok(None)
        }
    }

    /// The owned receiver of the actual missing-field default at a recognized
    /// field-family slot. Its source face can have a different layout from the
    /// row's receiver; a display name or equal storage never proves ownership.
    /// Unknown and foreign selector faces do not license root storage. The
    /// published default record supplies the domain, not purity or alias proof.
    pub(crate) fn selector_receiver(&self, slot: usize, body: &str) -> Option<TypeId> {
        let (_, face) = self.selectors.get(&u32::try_from(slot).ok()?)?;
        if face.is_none() {
            return None;
        }
        self.selector_receivers.get(body).copied()
    }
}

impl Deref for JvmProgram<'_> {
    type Target = Program;

    fn deref(&self) -> &Program {
        self.program
    }
}

#[derive(Debug)]
struct ArraySignature {
    parameters: Vec<Option<ArrayGrowth>>,
    returned: Option<ArrayGrowth>,
}

/// A dispatch member's descriptor is a contract across its declaration and
/// implementations. Its representation joins at each array position.
fn array_signatures(
    program: &Program,
    facts: &ArrayGrowthFacts,
    selectors: &FxHashMap<u32, (&str, Option<TypeId>)>,
) -> Vec<ArraySignature> {
    let array = |ty: &HirType| matches!(ty, HirType::Managed(ManagedType::Array(_)));
    let mut signatures: Vec<_> = program
        .funcs
        .iter()
        .enumerate()
        .map(|(at, func)| {
            let mut parameters = vec![None; func.params.len()];
            if !func.abstract_declaration {
                for (index, op) in func.values.iter().enumerate() {
                    if let OpKind::Param(slot) = op.kind
                        && array(&op.ty)
                        && let Some(parameter) = parameters.get_mut(slot as usize)
                    {
                        *parameter = Some(
                            facts
                                .value(at, ValueId(u32::try_from(index).expect("HIR value index"))),
                        );
                    }
                }
            }
            let returned = (!func.abstract_declaration && array(&func.return_type))
                .then(|| facts.returned(at));
            ArraySignature {
                parameters,
                returned,
            }
        })
        .collect();
    let by_name: FxHashMap<_, _> = program
        .funcs
        .iter()
        .enumerate()
        .map(|(at, func)| (func.name.as_str(), at))
        .collect();
    let mut groups = program.slot_targets();
    for (&slot, &(name, _)) in selectors {
        if let Some(&target) = by_name.get(name) {
            groups.entry(slot).or_default().push(target);
        }
    }
    for func in &program.funcs {
        for op in &func.values {
            if let OpKind::Call {
                callee: Callee::Virtual { slot, declared },
                ..
            } = &op.kind
                && let Some(&target) = by_name.get(declared.as_str())
            {
                groups.entry(*slot).or_default().push(target);
            }
        }
    }
    for targets in groups.values_mut() {
        targets.sort_unstable();
        targets.dedup();
    }
    loop {
        let mut changed = false;
        for targets in groups.values() {
            let slots = targets
                .iter()
                .map(|&at| signatures[at].parameters.len())
                .max()
                .unwrap_or(0);
            for slot in 0..slots {
                let growth = targets
                    .iter()
                    .filter_map(|&at| signatures[at].parameters.get(slot).copied().flatten())
                    .reduce(ArrayGrowth::join);
                if let Some(growth) = growth {
                    for &at in targets {
                        if program.funcs[at]
                            .params
                            .get(slot)
                            .is_some_and(|param| array(&param.ty))
                        {
                            let entry = &mut signatures[at].parameters[slot];
                            changed |= entry.replace(growth) != Some(growth);
                        }
                    }
                }
            }
            let returned = targets
                .iter()
                .filter_map(|&at| signatures[at].returned)
                .reduce(ArrayGrowth::join);
            if let Some(growth) = returned {
                for &at in targets {
                    if array(&program.funcs[at].return_type) {
                        changed |= signatures[at].returned.replace(growth) != Some(growth);
                    }
                }
            }
        }
        if !changed {
            return signatures;
        }
    }
}

/// Read protocol membership from existing owned slot and generator facts once.
fn protocol_slots(program: &Program, selectors: impl Iterator<Item = u32>) -> FxHashSet<usize> {
    let mut slots: FxHashSet<usize> = selectors
        .chain(program.raising_members.keys().copied())
        .map(|slot| slot as usize)
        .collect();
    slots.extend(
        program
            .member_origins
            .generator_resume
            .map(|slot| slot as usize),
    );
    slots
}

/// Private storage uses indexed roles; public fields keep their existing names.
///
/// Public collision allocation includes every original source spelling and its
/// original position, including private globals. Moving private storage must not
/// change a field name that an existing Java caller can reach.
fn global_fields(program: &Program) -> Vec<String> {
    let public = program
        .globals
        .iter()
        .any(|global| global.exported)
        .then(|| public_global_spellings(program));
    program
        .globals
        .iter()
        .enumerate()
        .map(|(at, global)| {
            if global.exported {
                public.as_ref().expect("public global spellings")[at].clone()
            } else {
                crate::generated_members::global(&global.name)
            }
        })
        .collect()
}

/// The original source-name allocation, retained for public Java contracts.
/// Every source spelling is reserved before collisions receive a free suffix.
fn public_global_spellings(program: &Program) -> Vec<String> {
    let spelled: Vec<String> = program
        .globals
        .iter()
        .map(|global| crate::body::method_name(&global.name))
        .collect();
    let reserved: FxHashSet<&str> = spelled.iter().map(String::as_str).collect();
    let mut taken: FxHashSet<String> = FxHashSet::default();
    spelled
        .iter()
        .enumerate()
        .map(|(at, name)| {
            if taken.insert(name.clone()) {
                return name.clone();
            }
            // At most `n` spellings are reserved and `n` names taken, so one of
            // any `2n + 1` consecutive candidates is free.
            let free = (at..)
                .take(2 * spelled.len() + 1)
                .map(|index| format!("{name}_{index}"))
                .find(|candidate| {
                    !reserved.contains(candidate.as_str()) && !taken.contains(candidate)
                })
                .unwrap_or_else(|| format!("{name}_{at}"));
            taken.insert(free.clone());
            free
        })
        .collect()
}

#[cfg(test)]
mod member_contract_tests {
    use super::*;

    #[test]
    #[should_panic(expected = "inconsistent array layout for Base.items")]
    fn inherited_array_field_rejects_conflicting_storage_answers() {
        let layout = |id, name: &str, base| Layout {
            types: vec![TypeId(id)],
            name: name.to_owned(),
            fields: vec![nts_core::hir::Field {
                name: "items".into(),
                ty: HirType::Managed(ManagedType::Array(Box::new(HirType::NUMBER))),
                written: None,
                declared_by: Some(TypeId(10)),
                readonly: false,
            }],
            methods: std::collections::BTreeMap::new(),
            interfaces: Vec::new(),
            base,
        };
        let program = Program {
            layouts: vec![
                layout(10, "Base", None),
                layout(20, "Derived", Some(TypeId(10))),
            ],
            ..Program::default()
        };
        let facts = JvmProgram::new(&program);
        assert_eq!(
            crate::hierarchy::declares_field(&facts, &program.layouts[1], 0).name,
            "Base"
        );
        let _ = facts.array_field_storage(|layout, _| {
            Some(if layout == 0 {
                ArrayGrowth::Fixed
            } else {
                ArrayGrowth::Growable
            })
        });
    }

    fn verify_array_host(name: &str, source: &str, driver: &str) {
        verify_array_host_modules(name, source, &[], driver);
    }

    fn verify_array_host_modules(name: &str, source: &str, modules: &[(&str, &str)], driver: &str) {
        let Some(javac) = crate::test_common::tool("javac") else {
            eprintln!("SKIP {name}: javac unavailable");
            return;
        };
        let java = crate::test_common::tool("java").expect("Java alongside javac");
        let project = crate::scratch::ScratchDir::in_target(name);
        let config = project.join("tsconfig.json");
        std::fs::write(
            &config,
            r#"{"compilerOptions":{"strict":true},"files":["case.ts"]}"#,
        )
        .expect("write project configuration");
        std::fs::write(project.join("case.ts"), source).expect("write array layout control");
        for &(name, source) in modules {
            std::fs::write(project.join(name), source).expect("write imported array module");
        }
        let snapshot = nts_frontend_ts::Frontend::new(env!("CARGO_MANIFEST_DIR"))
            .with_checkers(std::num::NonZeroU16::MIN)
            .snapshot(&config)
            .expect("capture field layout control");
        assert!(!snapshot.has_errors(), "{:?}", snapshot.diagnostics);
        let prepared = crate::test_common::prepare(&snapshot).expect("valid HIR");
        let emitted = crate::emit(&prepared.program);
        assert!(emitted.is_complete(), "{:?}", emitted.diagnostics);
        for class in emitted.classes {
            let path = project.join(class.path());
            std::fs::create_dir_all(path.parent().expect("class parent"))
                .expect("create class package");
            std::fs::write(path, class.bytes).expect("write emitted class");
        }
        std::fs::write(project.join("nts-runtime.jar"), crate::runtime_jar())
            .expect("write runtime jar");
        std::fs::write(project.join("Driver.java"), driver).expect("write Java control");
        let compiled = crate::toolchain::command(javac)
            .current_dir(&project)
            .args(["-cp", ".:nts-runtime.jar", "-d", ".", "Driver.java"])
            .output()
            .expect("start javac");
        assert!(
            compiled.status.success(),
            "{}",
            String::from_utf8_lossy(&compiled.stderr)
        );
        let ran = crate::toolchain::command(java)
            .current_dir(&project)
            .args(["-Xverify:all", "-cp", ".:nts-runtime.jar", "nts.gen.Driver"])
            .output()
            .expect("start JVM verifier");
        assert!(
            ran.status.success(),
            "{}",
            String::from_utf8_lossy(&ran.stderr)
        );
    }

    #[test]
    fn a_foreign_getter_and_constructor_agree_on_fixed_array_storage() {
        verify_array_host(
            "jvm-fixed-array-getter",
            r"
            export class Counter { values: number[] = [1, 2]; }
            export class Box { items: number[] = [0]; }
            export function make(): Counter { return new Counter(); }
            export function snapshot(counter: Counter): number[] { return counter.values; }
            export function grow(box: Box): number { return box.items.push(17); }
            ",
            r"
            package nts.gen;
            public class Driver {
                public static void main(String[] args) {
                    double[] values = Program.snapshot(Program.make());
                    if (values.length != 2 || values[1] != 2) throw new AssertionError();
                }
            }
            ",
        );
    }

    #[test]
    fn a_public_resize_reads_growable_values_from_mixed_field_storage() {
        verify_array_host(
            "jvm-resize-mixed-array-field",
            r#"
            interface Face { items: number[]; }
            class First implements Face { items: number[] = [1]; life: number = 1; }
            class Second implements Face { items: number[] = [2]; label: string = "x"; }
            export function get(which: boolean): number {
                const a: Face = which ? new First() : new Second();
                return a.items.length;
            }
            export function grow(b: Second): number { return b.items.push(3); }
            export function makeSecond(): Second { return new Second(); }
            "#,
            r"
            package nts.gen;
            public class Driver {
                public static void main(String[] args) {
                    if (Program.get(false) != 1 || Program.grow(Program.makeSecond()) != 2) {
                        throw new AssertionError();
                    }
                }
            }
            ",
        );
    }

    #[test]
    fn a_read_reached_by_both_field_payloads_handles_both() {
        verify_array_host(
            "jvm-read-mixed-array-payloads",
            r"
            class Box { items: number[] = [1]; }
            export function make(): Box { return new Box(); }
            export function grow(box: Box): number { return box.items.push(2); }
            export function read(box: Box, privatePath: boolean): number {
                const chosen = privatePath ? new Box() : box;
                return chosen.items.length;
            }
            ",
            r"
            package nts.gen;
            public class Driver {
                public static void main(String[] args) {
                    Box box = Program.make();
                    if (Program.grow(box) != 2 || Program.read(box, false) != 2
                        || Program.read(box, true) != 1) {
                        throw new AssertionError();
                    }
                }
            }
            ",
        );
    }

    #[test]
    fn a_host_receiver_can_resize_the_array_in_a_union_field() {
        verify_array_host(
            "jvm-host-union-array-field",
            r"
            class Other { value: number = 7; }
            class Box {
                items: number[] | Other;
                constructor(items: number[] | Other) { this.items = items; }
            }
            export function make(array: boolean): Box {
                return new Box(array ? [1] : new Other());
            }
            export function grow(box: Box): number {
                const items = box.items;
                return Array.isArray(items) ? items.push(2) : items.value;
            }
            export function read(box: Box): number {
                const items = box.items;
                return Array.isArray(items) ? items.length : items.value;
            }
            ",
            r#"
            package nts.gen;
            public class Driver {
                public static void main(String[] args) {
                    Box array = Program.make(true);
                    Box other = Program.make(false);
                    double pushed = Program.grow(array);
                    double length = Program.read(array);
                    double untouched = Program.grow(other);
                    double value = Program.read(other);
                    if (pushed != 2 || length != 2 || untouched != 7 || value != 7) {
                        throw new AssertionError();
                    }
                    System.out.printf("%.0f %.0f %.0f %.0f%n", pushed, length, untouched, value);
                }
            }
            "#,
        );
    }

    #[test]
    fn an_inbound_array_only_grows_publications_of_its_wrapper_family() {
        verify_array_host(
            "jvm-typed-array-publication",
            r#"
            export function snapshot(): string[] { return ["kept"]; }
            export function feedable(): number[] { return [1]; }
            export function relay(xs: number[]): number[] { return xs; }
            export function grow(xs: number[]): number { return xs.push(2); }
            "#,
            r#"
            package nts.gen;
            import nts.rt.NtsArrayD;
            public class Driver {
                public static void main(String[] args) {
                    String[] words = Program.snapshot();
                    NtsArrayD original = Program.feedable();
                    if (words.length != 1 || !words[0].equals("kept")
                        || Program.grow(Program.relay(original)) != 2
                        || NtsArrayD.length(original) != 2) {
                        throw new AssertionError();
                    }
                }
            }
            "#,
        );
    }

    #[test]
    fn a_reference_array_relay_keeps_numeric_snapshots_bare() {
        verify_array_host(
            "jvm-reference-array-relay",
            r"
            class Item { value: number = 1; }
            export function snapshot(): number[] { return [7]; }
            export function feedable(): Item[] { return [new Item()]; }
            export function relay(xs: Item[]): Item[] { return xs; }
            export function grow(xs: Item[]): number { return xs.push(new Item()); }
            ",
            r"
            package nts.gen;
            import nts.rt.NtsArrayL;
            public class Driver {
                public static void main(String[] args) {
                    double[] snapshot = Program.snapshot();
                    NtsArrayL original = Program.feedable();
                    if (snapshot.length != 1 || snapshot[0] != 7
                        || Program.grow(Program.relay(original)) != 2
                        || NtsArrayL.length(original) != 2) {
                        throw new AssertionError();
                    }
                }
            }
            ",
        );
    }

    #[test]
    fn an_erased_relay_keeps_the_whole_publication_fallback() {
        verify_array_host(
            "jvm-erased-array-relay",
            r#"
            export function snapshot(): string[] { return ["outside"]; }
            export function feedable(): number[] { return [1]; }
            export function relay(xs: number[]): unknown { return xs; }
            export function grow(xs: number[]): number { return xs.push(2); }
            "#,
            r"
            package nts.gen;
            import nts.rt.NtsArrayD;
            import nts.rt.NtsArrayL;
            public class Driver {
                public static void main(String[] args) {
                    NtsArrayL snapshot = Program.snapshot();
                    NtsArrayD original = Program.feedable();
                    NtsArrayD relayed = (NtsArrayD) Program.relay(original).ref;
                    if (NtsArrayL.length(snapshot) != 1 || Program.grow(relayed) != 2
                        || NtsArrayD.length(original) != 2) {
                        throw new AssertionError();
                    }
                }
            }
            ",
        );
    }

    #[test]
    fn an_erased_carrier_publishes_its_array_element() {
        verify_array_host(
            "jvm-erased-array-carrier",
            r#"
            export function snapshot(): string[] { return ["kept"]; }
            export function relay(xs: number[]): unknown { return [xs]; }
            export function grow(xs: number[]): number { return xs.push(2); }
            "#,
            r"
            package nts.gen;
            import nts.rt.NtsArrayD;
            import nts.rt.NtsArrayL;
            public class Driver {
                public static void main(String[] args) {
                    NtsArrayL snapshot = Program.snapshot();
                    NtsArrayD original = NtsArrayD.of(1);
                    NtsArrayD.set(original, 0, 1);
                    Object carrier = Program.relay(original).ref;
                    Object element = carrier instanceof NtsArrayL a
                        ? NtsArrayL.get(a, 0) : ((Object[]) carrier)[0];
                    if (NtsArrayL.length(snapshot) != 1 || element != original
                        || Program.grow((NtsArrayD) element) != 2
                        || NtsArrayD.length(original) != 2) {
                        throw new AssertionError();
                    }
                }
            }
            ",
        );
    }

    #[test]
    fn a_typed_carrier_preserves_its_element_family() {
        verify_array_host(
            "jvm-typed-array-carrier",
            r#"
            export function snapshot(): string[] { return ["kept"]; }
            export function relay(xs: number[]): number[][] { return [xs]; }
            export function grow(xs: number[]): number { return xs.push(2); }
            "#,
            r#"
            package nts.gen;
            import nts.rt.NtsArrayD;
            public class Driver {
                public static void main(String[] args) throws Exception {
                    String[] snapshot = Program.snapshot();
                    NtsArrayD original = NtsArrayD.of(1);
                    NtsArrayD.set(original, 0, 1);
                    Object[] carrier = Program.relay(original);
                    if (Program.class.getMethod("relay", NtsArrayD.class) == null
                        || !snapshot[0].equals("kept") || carrier[0] != original
                        || Program.grow((NtsArrayD) carrier[0]) != 2
                        || NtsArrayD.length(original) != 2) {
                        throw new AssertionError();
                    }
                }
            }
            "#,
        );
    }

    #[test]
    fn a_private_carrier_does_not_publish_its_array_element() {
        verify_array_host(
            "jvm-private-array-carrier",
            r#"
            export function snapshot(): string[] { return ["kept"]; }
            export function read(xs: number[]): number {
                const carrier = [xs];
                return carrier[0]!.length;
            }
            export function grow(xs: number[]): number { return xs.push(2); }
            "#,
            r#"
            package nts.gen;
            import nts.rt.NtsArrayD;
            public class Driver {
                public static void main(String[] args) {
                    NtsArrayD original = NtsArrayD.of(1);
                    if (!Program.snapshot()[0].equals("kept")
                        || Program.read(new double[] {1}) != 1 || Program.grow(original) != 2) {
                        throw new AssertionError();
                    }
                }
            }
            "#,
        );
    }

    #[test]
    fn a_global_array_relay_preserves_its_element_family() {
        let driver = r#"
            package nts.gen;
            import nts.rt.NtsArrayD;
            import nts.rt.NtsArrayL;
            public class Driver {
                static NtsArrayD original(Object result) {
                    Object payload = result instanceof NtsArrayL a ? NtsArrayL.get(a, 0)
                        : result instanceof Object[] a ? a[0] : result;
                    return (NtsArrayD) payload;
                }
                public static void main(String[] args) throws Exception {
                    Program.class.getMethod("@@MODULE_INIT@@").invoke(null);
                    NtsArrayD xs = original(Program.wrap());
                    CHECK_EXPORTED_ALIAS
                    String[] snapshot = Program.snapshot();
                    if (!snapshot[0].equals("kept") || Program.grow(xs) != 2
                        || NtsArrayD.length(xs) != 2 || original(Program.wrap()) != xs) {
                        throw new AssertionError();
                    }
                }
            }
            "#
        .replace("@@MODULE_INIT@@", crate::generated_members::MODULE_INIT);
        for (name, exported, result, body) in [
            ("jvm-global-array-direct", "export ", "number[]", "live"),
            (
                "jvm-global-array-carrier",
                "export ",
                "number[][]",
                "[live]",
            ),
            ("jvm-private-global-array", "", "number[][]", "[live]"),
        ] {
            let source = format!(
                r#"
                {exported}let live: number[] = [1];
                export function wrap(): {result} {{ return {body}; }}
                export function snapshot(): string[] {{ return ["kept"]; }}
                export function grow(xs: number[]): number {{ return xs.push(2); }}
                "#,
            );
            let alias = if exported.is_empty() {
                ""
            } else {
                r#"if (Program.class.getField("live").get(null) != xs) throw new AssertionError();"#
            };
            verify_array_host(
                name,
                &source,
                &driver.replace("CHECK_EXPORTED_ALIAS", alias),
            );
        }
    }

    #[test]
    fn same_named_array_bindings_keep_their_own_element_families() {
        verify_array_host_modules(
            "jvm-imported-array-families",
            r#"
            import { live as numbers } from "./numbers";
            import { live as words } from "./words";
            export { numbers, words };
            export function wrap(): number[] { return numbers; }
            export function snapshot(): string[] { return words; }
            export function grow(xs: number[]): number { return xs.push(2); }
            "#,
            &[
                ("numbers.ts", "export let live: number[] = [1];"),
                ("words.ts", r#"export let live: string[] = ["kept"];"#),
            ],
            &r#"
            package nts.gen;
            import nts.rt.NtsArrayD;
            public class Driver {
                public static void main(String[] args) throws Exception {
                    Program.class.getMethod("@@MODULE_INIT@@").invoke(null);
                    String[] words = Program.snapshot();
                    NtsArrayD numbers = Program.wrap();
                    if (!words[0].equals("kept") || Program.grow(numbers) != 2
                        || NtsArrayD.length(numbers) != 2 || Program.wrap() != numbers
                        || Program.snapshot() != words || words.length != 1) {
                        throw new AssertionError();
                    }
                }
            }
            "#
            .replace("@@MODULE_INIT@@", crate::generated_members::MODULE_INIT),
        );
    }

    /// Reads the numeric array from `WRAP`'s carrier (an element, or the
    /// `items` field of one) and binds `SNAPSHOT` as a `String[]`.
    const CARRIER_ALIAS_DRIVER: &str = r#"
            package nts.gen;
            import nts.rt.NtsArrayD;
            import nts.rt.NtsArrayL;
            public class Driver {
                static NtsArrayD numbers(Object carrier) throws Exception {
                    Object element = carrier instanceof NtsArrayL a ? NtsArrayL.get(a, 0)
                        : ((Object[]) carrier)[0];
                    if (element instanceof NtsArrayD array) return array;
                    for (var field : element.getClass().getDeclaredFields()) {
                        if (field.getName().contains("items")) {
                            field.setAccessible(true);
                            return (NtsArrayD) field.get(element);
                        }
                    }
                    throw new AssertionError("no numeric payload");
                }
                public static void main(String[] args) throws Exception {
                    Program.class.getMethod("@@MODULE_INIT@@").invoke(null);
                    NtsArrayD input = NtsArrayD.of(1);
                    NtsArrayD.set(input, 0, 1);
                    String[] words = SNAPSHOT;
                    NtsArrayD numbers = numbers(WRAP);
                    if (!words[0].equals("kept") || words.length != 1
                        || Program.grow(numbers) != 2 || NtsArrayD.length(numbers) != 2
                        || numbers(WRAP) != numbers || SNAPSHOT != words) {
                        throw new AssertionError();
                    }
                    System.out.println("2 2 kept");
                }
            }
            "#;

    const CARRIER_ALIAS_MODULES: &[(&str, &str)] = &[
        ("numbers.ts", "export let live: number[] = [1];"),
        ("words.ts", r#"export let live: string[] = ["kept"];"#),
    ];

    const CARRIER_ALIAS_GLOBALS: &str = r#"
        export let numbers: number[] = [1];
        export let words: string[] = ["kept"];
    "#;

    const CARRIER_ALIAS_TAIL: &str = r"
        export function snapshot(): string[] { return words; }
        export function grow(xs: number[]): number { return xs.push(2); }
    ";

    /// The driver's calls for `WRAP` and `SNAPSHOT` over the globals.
    const CARRIER_ALIAS_CALLS: (&str, &str) = ("Program.wrap()", "Program.snapshot()");

    fn verify_carrier_alias(
        name: &str,
        source: &str,
        modules: &[(&str, &str)],
        (wrap, snapshot): (&str, &str),
    ) {
        let driver = CARRIER_ALIAS_DRIVER
            .replace("@@MODULE_INIT@@", crate::generated_members::MODULE_INIT)
            .replace("WRAP", wrap)
            .replace("SNAPSHOT", snapshot);
        verify_array_host_modules(name, source, modules, &driver);
    }

    /// A host-writable `string[]` input (an exported global, imported or
    /// not) may hold any published array of its JVM family, here the
    /// `number[][]` carrier. Publishing that input as `string[]` must still
    /// read the carrier's cells by the carrier's own type, so the numeric
    /// array in them keeps its route to `grow` while the strings stay
    /// `String[]`. `javac` refuses the driver when `snapshot` returns
    /// `NtsArrayL`.
    #[test]
    fn a_carrier_aliased_by_reexported_imports_keeps_its_own_cell_types() {
        // The card's case: both imports re-exported, a nested carrier.
        verify_carrier_alias(
            "jvm-reexported-carrier-alias",
            &format!(
                r#"
                import {{ live as numbers }} from "./numbers";
                import {{ live as words }} from "./words";
                export {{ numbers, words }};
                export function wrap(): number[][] {{ return [numbers]; }}
                {CARRIER_ALIAS_TAIL}"#
            ),
            CARRIER_ALIAS_MODULES,
            CARRIER_ALIAS_CALLS,
        );
        // Control: a single import that is not re-exported, beside the
        // exported numeric global, is String[] on the parent too.
        verify_carrier_alias(
            "jvm-single-import-carrier-control",
            &format!(
                r#"
                import {{ live as words }} from "./words";
                export let numbers: number[] = [1];
                export function wrap(): number[][] {{ return [numbers]; }}
                {CARRIER_ALIAS_TAIL}"#
            ),
            CARRIER_ALIAS_MODULES,
            CARRIER_ALIAS_CALLS,
        );
    }

    /// The same alias through every other route to a carrier's cells.
    #[test]
    fn a_carrier_aliased_by_another_typed_input_keeps_its_own_cell_types() {
        let cases = [
            // Both exported globals in one module.
            (
                "jvm-exported-carrier-alias",
                "export function wrap(): number[][] { return [numbers]; }",
            ),
            // An object carrier: the field is read from Box, not from string.
            (
                "jvm-object-carrier-alias",
                r"
                class Box { constructor(public items: number[]) {} }
                export function wrap(): Box[] { return [new Box(numbers)]; }
                ",
            ),
            // The carrier reaches the host through a dispatch summary: the
            // sixth call of one slot is past the bound of four contexts, and
            // only its result is returned.
            (
                "jvm-dispatch-summary-carrier-alias",
                r"
                abstract class Maker { abstract make(): number[][]; }
                class Left extends Maker { make(): number[][] { return [numbers]; } }
                class Right extends Maker { make(): number[][] { return [numbers]; } }
                function pick(left: boolean): Maker { return left ? new Left() : new Right(); }
                export function wrap(): number[][] {
                    const maker = pick(words.length > 0);
                    const early = maker.make().length + maker.make().length
                        + maker.make().length + maker.make().length + maker.make().length;
                    const late = maker.make();
                    return early > 4 ? late : [];
                }
                ",
            ),
        ];
        for (name, wrap) in cases {
            verify_carrier_alias(
                name,
                &format!("{CARRIER_ALIAS_GLOBALS}\n{wrap}\n{CARRIER_ALIAS_TAIL}"),
                &[],
                CARRIER_ALIAS_CALLS,
            );
        }
        // The parameter route: echo's string[] input may hold wrap's
        // carrier, whose element is the host's own numeric array.
        verify_carrier_alias(
            "jvm-parameter-carrier-alias",
            r#"
            let kept: string[] = ["kept"];
            export function wrap(numbers: number[]): number[][] { return [numbers]; }
            export function make(): string[] { return kept; }
            export function echo(words: string[]): string[] { return words; }
            export function grow(xs: number[]): number { return xs.push(2); }
            "#,
            &[],
            ("Program.wrap(input)", "Program.echo(Program.make())"),
        );
    }

    #[test]
    fn a_host_can_resize_arrays_extracted_from_published_carriers() {
        let cases = [
            (
                "jvm-published-map",
                r#"
                export function wrap(xs: number[]): Map<string, number[]> {
                    const map = new Map<string, number[]>();
                    map.set("key", xs);
                    return map;
                }
                "#,
                r#"NtsTable.getString((NtsTable) carrier, "key").ref"#,
            ),
            (
                "jvm-published-set",
                r"
                export function wrap(xs: number[]): Set<number[]> {
                    const set = new Set<number[]>();
                    set.add(xs);
                    return set;
                }
                ",
                "NtsTable.keyAtI((NtsTable) carrier, 0).ref",
            ),
            (
                "jvm-published-closure",
                "export function wrap(xs: number[]): () => number[] { return () => xs; }",
                r#"carrier.getClass().getMethod("call").invoke(carrier)"#,
            ),
            (
                "jvm-published-promise",
                "export function wrap(xs: number[]): Promise<number[]> { return Promise.resolve(xs); }",
                "NtsPromise.value((NtsPromise) carrier).ref",
            ),
            (
                "jvm-published-two-hop-object",
                r"
                class Inner { constructor(public values: number[]) {} }
                class Outer { constructor(public inner: Inner) {} }
                export function wrap(xs: number[]): Outer { return new Outer(new Inner(xs)); }
                ",
                r#"field(field(carrier, "inner"), "values")"#,
            ),
            (
                "jvm-published-cyclic-object",
                r"
                class Entry {
                    next: Entry = this;
                    constructor(public values: number[]) {}
                }
                export function wrap(xs: number[]): Entry {
                    const head = new Entry([]);
                    const tail = new Entry(xs);
                    head.next = tail;
                    tail.next = head;
                    return head;
                }
                ",
                r#"field(field(carrier, "next"), "values")"#,
            ),
        ];
        let driver = r#"
            package nts.gen;
            import nts.rt.*;
            public class Driver {
                static Object field(Object owner, String name) throws Exception {
                    var field = java.util.Arrays.stream(owner.getClass().getDeclaredFields())
                        .filter(member -> member.getName().endsWith("$" + name + "$payload"))
                        .findFirst().orElseThrow();
                    field.setAccessible(true);
                    return field.get(owner);
                }
                public static void main(String[] args) throws Exception {
                    NtsArrayD original = NtsArrayD.of(1);
                    NtsArrayD.set(original, 0, 1);
                    Object carrier = Program.class.getMethod("wrap", NtsArrayD.class)
                        .invoke(null, original);
                    Object payload = PAYLOAD;
                    if (payload != original || Program.grow((NtsArrayD) payload) != 2
                        || NtsArrayD.length(original) != 2) throw new AssertionError();
                }
            }
            "#;
        for (name, carrier, payload) in cases {
            let source = format!(
                "{carrier}\nexport function grow(xs: number[]): number {{ return xs.push(2); }}"
            );
            verify_array_host(name, &source, &driver.replace("PAYLOAD", payload));
        }
    }

    #[test]
    fn an_array_returned_from_a_field_can_feed_another_published_field() {
        verify_array_host(
            "jvm-array-field-relay",
            r#"
            interface Face { items: number[]; }
            class Private implements Face { items: number[] = [0]; life: number = 1; }
            class Source implements Face { items: number[] = [1]; label: string = "source"; }
            class Target { values: number[] = [0]; }
            export function privateLength(which: boolean): number {
                const a: Face = which ? new Private() : new Source();
                return a.items.length;
            }
            export function source(): Source { return new Source(); }
            export function target(): Target { return new Target(); }
            export function relay(src: Source): number[] { return src.items; }
            export function assign(dst: Target, xs: number[]): void { dst.values = xs; }
            export function grow(dst: Target): number { return dst.values.push(2); }
            "#,
            r"
            package nts.gen;
            import nts.rt.NtsArrayD;
            public class Driver {
                public static void main(String[] args) {
                    NtsArrayD original = Program.relay(Program.source());
                    Target target = Program.target();
                    Program.assign(target, original);
                    if (Program.privateLength(false) != 1 || Program.grow(target) != 2
                        || NtsArrayD.length(original) != 2) {
                        throw new AssertionError();
                    }
                }
            }
            ",
        );
    }

    #[test]
    fn a_growing_alias_keeps_a_same_typed_sibling_bare() {
        let project = crate::scratch::ScratchDir::in_target("jvm-array-layouts");
        let config = project.join("tsconfig.json");
        std::fs::write(
            &config,
            r#"{"compilerOptions":{"strict":true},"files":["case.ts"]}"#,
        )
        .expect("write project configuration");
        std::fs::write(
            project.join("case.ts"),
            r#"
            function throughAlias(array: string[]): string[] { return array; }
            export function fixed(): string[] { return ["fixed", "sibling"]; }
            export function resized(): string[] {
                const array = ["before"];
                const alias = throughAlias(array);
                alias[alias.length] = "append";
                return array;
            }
            export function joined(original: boolean): string {
                const array = original ? fixed() : resized();
                return array[0]! + array.length;
            }
        "#,
        )
        .expect("write array layout control");
        let snapshot = nts_frontend_ts::Frontend::new(env!("CARGO_MANIFEST_DIR"))
            .with_checkers(std::num::NonZeroU16::MIN)
            .snapshot(&config)
            .expect("capture array layout control");
        assert!(!snapshot.has_errors());
        let prepared = crate::test_common::prepare(&snapshot).expect("valid HIR");
        let emitted = crate::emit(&prepared.program);
        assert!(emitted.is_complete(), "{:?}", emitted.diagnostics);
        let class = emitted
            .classes
            .iter()
            .find(|class| class.binary_name == "nts/gen/Program")
            .expect("program class");
        let class =
            nts_jvm_emitter::read::class_file(&class.bytes).expect("read the emitted class");
        for (name, descriptor) in [
            ("fixed", "()[Ljava/lang/String;"),
            ("resized", "()Lnts/rt/NtsArrayL;"),
        ] {
            assert!(
                class
                    .methods
                    .iter()
                    .any(|method| method.name == name && method.descriptor == descriptor),
                "{name} must have descriptor {descriptor}"
            );
        }
    }

    #[test]
    fn private_global_names_keep_identity_across_order_and_insertion() {
        let make = |names: &[&str]| Program {
            globals: names
                .iter()
                .map(|name| nts_core::hir::Global {
                    name: (*name).to_owned(),
                    ty: nts_core::hir::HirType::NUMBER,
                    written: None,
                    constant: false,
                    initial: 0.0,
                    exported: false,
                    deferred: false,
                    origin: nts_semantic_schema::Origin::source(nts_diagnostics::Location {
                        file: nts_diagnostics::SourceId(0),
                        span: nts_diagnostics::Span::new(0, 1),
                    }),
                })
                .collect(),
            ..Program::default()
        };
        let original = make(&["Parser#state", "Parser$23$state"]);
        let reference = global_fields(&original);
        assert_ne!(
            reference[0], reference[1],
            "an escape lookalike is distinct"
        );
        for program in [
            make(&["Parser$23$state", "Parser#state"]),
            make(&["unrelated", "Parser#state", "Parser$23$state"]),
        ] {
            nts_core::hir::verify::verify(&program).expect("valid unique source globals");
            let names = global_fields(&program);
            for (original_at, global) in original.globals.iter().enumerate() {
                let at = program
                    .globals
                    .iter()
                    .position(|other| other.name == global.name)
                    .expect("the same named global remains in each reordered program");
                assert_eq!(names[at], reference[original_at]);
            }
            let emitted = crate::emit(&program);
            assert!(emitted.is_complete(), "{:?}", emitted.diagnostics);
            let class = emitted
                .classes
                .iter()
                .find(|class| class.binary_name == "nts/gen/Program")
                .expect("the emitted program class");
            let class = nts_jvm_emitter::read::class_file(&class.bytes)
                .expect("the emitted program class is readable");
            for name in &reference {
                assert!(
                    class
                        .fields
                        .iter()
                        .any(|field| &field.name == name && field.descriptor == "D")
                );
            }
        }
    }

    #[test]
    fn public_globals_keep_the_existing_collision_allocation() {
        let program = Program {
            globals: ["value@dep", "value$dep", "value$dep_1"]
                .into_iter()
                .enumerate()
                .map(|(index, name)| nts_core::hir::Global {
                    name: name.to_owned(),
                    ty: nts_core::hir::HirType::NUMBER,
                    written: None,
                    constant: false,
                    initial: 0.0,
                    exported: index != 0,
                    deferred: false,
                    origin: nts_semantic_schema::Origin::source(nts_diagnostics::Location {
                        file: nts_diagnostics::SourceId(0),
                        span: nts_diagnostics::Span::new(0, 1),
                    }),
                })
                .collect(),
            ..Program::default()
        };
        nts_core::hir::verify::verify(&program).expect("valid distinct semantic global names");
        let facts = JvmProgram::new(&program);
        assert_eq!(
            facts.global_field(0),
            crate::generated_members::global("value@dep")
        );
        assert_eq!(facts.global_field(1), "value$dep_2");
        assert_eq!(facts.global_field(2), "value$dep_1");
        let emitted = crate::emit(&program);
        assert!(emitted.is_complete(), "{:?}", emitted.diagnostics);
        let class = emitted
            .classes
            .iter()
            .find(|class| class.binary_name == "nts/gen/Program")
            .expect("actual global declarations");
        let class = nts_jvm_emitter::read::class_file(&class.bytes).expect("actual class bytes");
        for name in ["value$dep_2", "value$dep_1"] {
            assert!(class.fields.iter().any(|field| field.name == name
                && field.descriptor == "D"
                && field.access & nts_jvm_emitter::class::access::PUBLIC != 0));
        }
    }
}
