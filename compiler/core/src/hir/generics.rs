//! One copy of a generic class per instantiation.
//!
//! # Why a copy rather than an erasure
//!
//! `hir::monomorphize` already makes one clone of a function per closure class,
//! "for the same reason and with the same result" as a C++ template. A generic
//! class is the same decision one level up: `Vector<Body>` and `Vector<double>`
//! want different field widths, different element loads and different dispatch,
//! and a single erased copy would have to box both.
//!
//! # What the checker gives, and what it does not
//!
//! A generic class arrives as *two or more* object types with one declaring
//! symbol:
//!
//! ```text
//! #1  `Box` args[T]       Object { items: Array(T),      first: () => T      }
//! #10 `Box` args[number]  Object { items: Array(number), first: () => number }
//! ```
//!
//! So the **properties are already substituted** and an instantiation's layout
//! needs no work at all. What is missing is the bodies: the AST inside a generic
//! method is shared by every instantiation, so `type_of` on a node in `first`
//! answers `T` whichever copy is being lowered.
//!
//! Zipping the declaration's arguments — which are its own type parameters —
//! against an instantiation's gives the map from `T` to `number` that the bodies
//! need. That map is the whole of what this module computes.

use nts_semantic_schema::{
    NodeId, NodeKind, SemanticSnapshot, SignatureRecord, SymbolId, TupleElementKind, TupleType,
    TypeId, TypeKind, syntax,
};
use rustc_hash::{FxHashMap, FxHashSet};

use super::HirType;
use super::instantiate::{Owner, Sigma, Templates, mentions_a_parameter, sigma_of_instance};
use super::lower::representation;

/// What a copy stands for.
///
/// Each type parameter's representation -- what `T` *is* in this copy -- and
/// each template the copy contains resolved to the instantiation it makes of
/// it: `new Inner<T>` inside `Outer<number>`'s copy is `Inner<number>`, a
/// record `instantiate::materialise` wrote and `representation_of` answers
/// for the template's id. The first is what a body's expressions need, the
/// second what its object types need; one value carries both so a copy cannot
/// have one without the other.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Substitution {
    types: FxHashMap<TypeId, HirType>,
    instances: FxHashMap<TypeId, TypeId>,
}

impl Substitution {
    /// An owned context for the native-constructor cache's negative control.
    #[cfg(test)]
    pub(crate) fn test_instance(&mut self, template: TypeId, instance: TypeId) {
        self.instances.insert(template, instance);
    }

    #[must_use]
    pub fn get(&self, parameter: &TypeId) -> Option<&HirType> {
        self.types.get(parameter)
    }

    pub fn insert(&mut self, parameter: TypeId, representation: HirType) -> Option<HirType> {
        self.types.insert(parameter, representation)
    }

    #[must_use]
    pub fn contains_key(&self, parameter: &TypeId) -> bool {
        self.types.contains_key(parameter)
    }

    /// The instantiation this copy makes of a template, where it makes one.
    #[must_use]
    pub fn instance_of(&self, template: TypeId) -> Option<TypeId> {
        self.instances.get(&template).copied()
    }

    /// Every template this copy instantiates, with its instance.
    pub fn instances(&self) -> impl Iterator<Item = (TypeId, TypeId)> + '_ {
        self.instances
            .iter()
            .map(|(template, instance)| (*template, *instance))
    }

    /// Whether it binds nothing.
    ///
    /// For `unify`'s union arm, which unifies each member on a copy and has to
    /// tell "this member bound nothing" from "this member bound something".
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.types.is_empty() && self.instances.is_empty()
    }

    /// Take everything another one binds.
    ///
    /// Also for the union arm: the member that agreed is merged into the caller's
    /// substitution once, rather than `unify` writing into it speculatively and
    /// having to undo a binding that turned out to disagree.
    pub fn absorb(&mut self, other: Self) {
        self.types.extend(other.types);
        self.instances.extend(other.instances);
    }

    /// Wire the templates a copy of `owner` under `sigma` resolves.
    fn with_instances(mut self, templates: &Templates, owner: Owner, sigma: &Sigma) -> Self {
        self.instances = templates.instances(owner, sigma);
        self
    }
}

/// One instantiation of one generic class.
#[derive(Debug, Clone)]
pub struct Instantiation {
    /// The instantiated object type. Its properties are the layout.
    pub ty: TypeId,
    /// What each of the declaration's type parameters stands for here.
    pub substitution: Substitution,
    /// The source types behind [`Self::substitution`]. See [`Sources`].
    ///
    /// **`FunctionInstance` has carried this since the day a representation was
    /// found not to name a copy, and a class instantiation did not**, which cost
    /// the arity of every tuple bound to a class type parameter: inside
    /// `Held<[f64, f64]>`'s methods `A` represents as an array of `f64`, the array
    /// does not carry `2`, and `fixed_arity_positions` had nothing to recover it
    /// from. So a spread of `this.args` could not be expanded and the callee got
    /// one erased array where its uniform entry wanted two values --
    /// `tests/programs/a-rest-tuple-stored-in-a-field-and-spread`'s `uniform` arm, which
    /// was an `outcomes` record until this line existed.
    ///
    /// One line beside the substitution, at the one place that holds the
    /// parameter and the argument together, because that is where the function
    /// side records it too.
    pub sources: Sources,
}

/// The type each class **declaration** node has, by the symbol it declares.
///
/// The search below has to know which member of a group is the declaration, and
/// *"the one whose arguments are its own type parameters"* does not decide it.
/// `class Entry<K, V>` with a method returning `Entry<V, K>` gives **two** such
/// types, both `Object`, both all-parameter, and picking the second reverses
/// every substitution: `key` becomes the string and `value` the number, in
/// silence, because a reversed map is still a total map and nothing downstream
/// has anything to check it against.
///
/// The declaration node's own type is the authority, and the type record
/// carries the declaring symbol, so no walk of the class's name is needed.
fn declared_types(snapshot: &SemanticSnapshot) -> FxHashMap<SymbolId, TypeId> {
    let mut declared = FxHashMap::default();
    for (index, node) in snapshot.nodes.iter().enumerate() {
        if node.kind != NodeKind::Syntax(syntax::CLASS_DECLARATION) {
            continue;
        }
        let id = NodeId(u32::try_from(index).unwrap_or(u32::MAX));
        let Some(&ty) = snapshot.node_types.get(&id) else {
            continue;
        };
        let Some(symbol) = snapshot
            .types
            .get(ty.0 as usize)
            .and_then(|record| record.symbol)
        else {
            continue;
        };
        declared.insert(symbol, ty);
    }
    declared
}

/// Every instantiation of every generic type, by the symbol that declares it.
///
/// Types this compiler cannot represent are left out rather than reported: a
/// generic class instantiated at something unrepresentable is refused where it
/// is *used*, which names the use rather than a type the reader never wrote.
#[must_use]
pub fn instantiations(snapshot: &SemanticSnapshot) -> FxHashMap<SymbolId, Vec<Instantiation>> {
    // Every generic object type, grouped by what declares it. A type with no
    // arguments is not generic and a type with no symbol has no declaration to
    // group under.
    let mut groups: FxHashMap<SymbolId, Vec<TypeId>> = FxHashMap::default();
    for (index, record) in snapshot.types.iter().enumerate() {
        let ty = TypeId(u32::try_from(index).unwrap_or(u32::MAX));
        let Some(symbol) = record.symbol else {
            continue;
        };
        if !snapshot.type_arguments.contains_key(&ty) {
            continue;
        }
        // An *instantiation* has to be decomposed to be lowered, but the
        // **declaration** does not, and requiring it of both is what kept
        // generic classes refused. `class Holder<T> { v: T }` has a field
        // whose type has no width, so the frontend leaves `Holder<T>` as a
        // `Structured` placeholder -- correctly, because that type is never
        // laid out and never constructed. It is still the only thing that
        // names the type parameters, and without it the search below finds
        // no declaration and abandons every instantiation with it.
        let declares_itself = arguments(snapshot, ty)
            .iter()
            .all(|argument| is_parameter(snapshot, *argument));
        if !matches!(record.kind, TypeKind::Object { .. }) && !declares_itself {
            continue;
        }
        groups.entry(symbol).or_default().push(ty);
    }

    let declared = declared_types(snapshot);
    let templates = Templates::new(snapshot);

    let mut found: FxHashMap<SymbolId, Vec<Instantiation>> = FxHashMap::default();
    for (symbol, members) in groups {
        // The class declaration's own type, when the symbol has one. Everything
        // else in the group was made from it.
        //
        // The fallback is for a symbol with no class declaration node -- a
        // generic *interface*, which reaches this the same way. It keeps the
        // shape the ambiguity above lives in, and is safe there because nothing
        // asks this module for an interface's copies.
        let Some(&declaration) = declared
            .get(&symbol)
            .filter(|ty| members.contains(ty))
            .or_else(|| {
                members.iter().find(|ty| {
                    arguments(snapshot, **ty)
                        .iter()
                        .all(|arg| is_parameter(snapshot, *arg))
                })
            })
        else {
            continue;
        };
        let parameters = arguments(snapshot, declaration);

        let mut instances = Vec::new();
        for ty in members {
            if ty == declaration {
                continue;
            }
            let concrete = arguments(snapshot, ty);
            if concrete.len() != parameters.len() {
                continue;
            }
            // An argument that is still a type parameter is a *use* inside
            // another generic — `Box<T>` written in a generic function — and not
            // an instantiation this can emit a copy for.
            let mut substitution = Substitution::default();
            let mut sources = Sources::default();
            let mut usable = true;
            for (parameter, argument) in parameters.iter().zip(&concrete) {
                match representation(snapshot, *argument) {
                    Some(ty) if !is_parameter(snapshot, *argument) => {
                        substitution.insert(*parameter, ty);
                        // Beside the representation and not instead of it, which
                        // is `unify`'s own wording: the representation still
                        // decides sharing for every type that has no arity, and
                        // this is what a tuple's arity survives in.
                        sources.insert(*parameter, *argument);
                    }
                    _ => usable = false,
                }
            }
            if usable {
                let sigma = sigma_of_instance(snapshot, declaration, ty);
                let substitution =
                    substitution.with_instances(&templates, Owner::Type(symbol), &sigma);
                instances.push(Instantiation {
                    ty,
                    substitution,
                    sources,
                });
            }
        }
        // Sorted, so one compiler on one input emits its copies in one order.
        instances.sort_by_key(|instance| instance.ty.0);
        if !instances.is_empty() {
            found.insert(symbol, instances);
        }
    }
    found
}

fn arguments(snapshot: &SemanticSnapshot, ty: TypeId) -> Vec<TypeId> {
    snapshot
        .type_arguments
        .get(&ty)
        .cloned()
        .unwrap_or_default()
}

fn is_parameter(snapshot: &SemanticSnapshot, ty: TypeId) -> bool {
    matches!(
        snapshot.types.get(ty.0 as usize).map(|record| &record.kind),
        Some(TypeKind::TypeParameter { .. })
    )
}

/// What each type parameter's *source* type was, beside its representation.
///
/// Only the types whose representation loses something the copy's identity
/// needs are read back out of this: a tuple's arity, or which absence a null
/// reference pointer carries when an argument crosses a uniform entry.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Sources {
    types: FxHashMap<TypeId, TypeId>,
    /// What the other calls this copy answers bound the parameters to: `number |
    /// undefined` and `boolean | null` are both held tagged, and one copy. What
    /// its body asks of a type has to hold for each of these.
    shared: Vec<FxHashMap<TypeId, TypeId>>,
}

impl std::ops::Deref for Sources {
    type Target = FxHashMap<TypeId, TypeId>;
    fn deref(&self) -> &Self::Target {
        &self.types
    }
}

impl std::ops::DerefMut for Sources {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.types
    }
}

impl Sources {
    pub(super) fn is_shared(&self) -> bool {
        !self.shared.is_empty()
    }

    /// Every type `parameter` was bound to by a call this copy answers, each
    /// once.
    #[must_use]
    pub fn every(&self, parameter: TypeId) -> Vec<TypeId> {
        let mut every = Vec::new();
        for types in self.each_call() {
            if let Some(source) = types.get(&parameter)
                && !every.contains(source)
            {
                every.push(*source);
            }
        }
        every
    }

    /// What each call this copy answers bound, the one it is named for first.
    pub(super) fn each_call(&self) -> impl Iterator<Item = &FxHashMap<TypeId, TypeId>> {
        std::iter::once(&self.types).chain(&self.shared)
    }

    /// Apply one concrete binding (for example a class whose fields are being
    /// initialized) inside every call this copy answers.
    pub(super) fn absorb_concrete(&mut self, other: Self) {
        debug_assert_eq!(other.shared.as_slice(), &[]);
        for types in &mut self.shared {
            types.extend(
                other
                    .types
                    .iter()
                    .map(|(&parameter, &source)| (parameter, source)),
            );
        }
        self.types.extend(other.types);
    }

    fn answer(&mut self, other: Self) {
        for types in std::iter::once(other.types).chain(other.shared) {
            if self.types != types && !self.shared.contains(&types) {
                self.shared.push(types);
            }
        }
    }
}

/// What each call written inside one copy of a generic function names, by the
/// copy it is written in: that function's declaration node and the copy's own
/// suffix.
///
/// Keyed that way because a function instantiation has no `TypeId`. A call node
/// belongs to exactly one body, so the declaration half is redundant for
/// lookup and is kept anyway -- a map whose key does not say what it identifies
/// is read wrongly by the next person, and the cost is one `String` clone per
/// copy emitted.
pub type CallsInCopy = FxHashMap<
    (nts_semantic_schema::NodeId, String),
    FxHashMap<nts_semantic_schema::NodeId, String>,
>;

/// One instantiation of one generic *function*.
#[derive(Debug, Clone)]
pub struct FunctionInstance {
    /// What each of the declaration's type parameters stands for here.
    pub substitution: Substitution,
    /// The source types behind [`Self::substitution`]. See [`Sources`].
    pub sources: Sources,
    /// What the copy's name carries, so two copies do not collide.
    pub suffix: String,
}

/// Adds the copy `suffix` names to `copies`, or, where a call already asked for
/// it, that it answers `sources` too.
fn offer(
    copies: &mut Vec<FunctionInstance>,
    suffix: &str,
    sources: Sources,
    substitution: impl FnOnce(&Sources) -> Substitution,
) {
    if let Some(copy) = copies.iter_mut().find(|copy| copy.suffix == suffix) {
        copy.sources.answer(sources);
        return;
    }
    copies.push(FunctionInstance {
        substitution: substitution(&sources),
        sources,
        suffix: suffix.to_owned(),
    });
}

#[derive(Debug, Clone)]
pub struct ValueContext {
    pub instance: FunctionInstance,
    pub receiving: Vec<TypeId>,
}

/// Which copies of which generic functions to emit, and what each call names.
#[derive(Debug, Default)]
pub struct GenericFunctions {
    /// Copies to emit, by declaration node.
    pub copies: FxHashMap<nts_semantic_schema::NodeId, Vec<FunctionInstance>>,
    /// One erased source kernel behind a named generic function's singleton.
    /// Its actual body is lowered through the same copy path as direct calls.
    pub value_fallbacks: FxHashMap<NodeId, FunctionInstance>,
    /// Finite kernel contexts offered by concrete receiving signatures. Several
    /// signatures may offer the same kernel; runtime evidence is kept separate.
    pub value_contexts: FxHashMap<NodeId, Vec<ValueContext>>,
    /// The suffix each *call site* appends to its callee's name.
    pub at_call: FxHashMap<nts_semantic_schema::NodeId, String>,
    /// And the suffix a call names *inside one copy of a generic class*,
    /// where the two differ.
    ///
    /// Keyed by the instantiation whose copy the call is lowered in. A call
    /// written in a generic body binds its callee's parameters to the
    /// enclosing class's, so the same call node names `extract<f64>` in one
    /// copy and `extract<u8>` in another -- exactly what `Structural::at_call`
    /// carries for a re-typed argument, one mechanism along.
    pub at_call_in: FxHashMap<TypeId, FxHashMap<nts_semantic_schema::NodeId, String>>,
    /// And the suffix a call names inside one copy of a generic *function*.
    ///
    /// The same fact as [`Self::at_call_in`], one map along, and a second map
    /// rather than a second entry in that one because **a function
    /// instantiation is not a type**: `Link<f64>` is a `TypeId` and
    /// `outer<f64>` is a `(declaration, suffix)` pair. See [`CallsInCopy`].
    pub at_call_in_copy: CallsInCopy,
    /// Generic declarations a call *reached* and could not pin down, and the
    /// type parameters that stayed unbound.
    ///
    /// **This exists because the alternative was silence.** A generic with no
    /// instantiation produces no copy, and producing no copy produced no
    /// diagnostic anywhere -- so a function that could not be compiled was
    /// indistinguishable from one nobody called, and the cascade said "calls X,
    /// which was refused above" with no refusal above. `asRequest` was the
    /// largest chokepoint in the node profile for a day while being invisible
    /// to every census, because a census reads diagnostics and there was none
    /// to read.
    ///
    /// Recorded here rather than decided here: whether an empty answer is dead
    /// code or a refusal is a question about the *whole* program, and this pass
    /// sees one call at a time.
    pub unpinned: FxHashMap<nts_semantic_schema::NodeId, Vec<String>>,
    /// What distinguishes copies that can differ despite equal machine types.
    apart: super::separate_copies::CopyParameters,
}

/// Every instantiation of every generic function, from the calls that make one.
///
/// # Why this is not the class version
///
/// A generic class arrives as one object type per instantiation, so
/// [`instantiations`] can find them by grouping types. A generic *function* has
/// no such type: what the checker gives is one **instantiated signature per call
/// site**, which `nts types` prints as
///
/// ```text
/// sig#2 <[TypeId(2)]> (xs: #3) -> #2      the declaration, generic
/// sig#3 (xs: #18) -> #8                   `first` at T = number
/// ```
///
/// So the instantiations are found at the calls, and the substitution is
/// recovered by matching the declaration's parameter types against the call's.
/// That is the same split the class version documents — what the checker
/// substitutes is the *signature*, and what it leaves alone is the body, whose
/// AST every copy shares.
#[must_use]
pub fn function_instantiations(snapshot: &SemanticSnapshot) -> GenericFunctions {
    let templates = Templates::new(snapshot);
    let mut found = GenericFunctions {
        apart: kept_apart(snapshot, &templates),
        ..GenericFunctions::default()
    };
    // **Until it stops growing, bounded.** A call written inside a generic
    // function's body makes its callee's copies out of the copies of the
    // function *around* it, so a copy discovered by one pass is what lets the
    // next pass expand the calls written in it: `direct` pins `outer<f64>`, and
    // only then can `outer`'s body name `inner<f64>`. Three functions deep needs
    // three passes.
    //
    // Bounded because `f<T>(x: T) { f<T[]>([x]); }` is legal TypeScript and
    // instantiates without end. The bound is on nesting depth, not on program
    // size, and a program past it keeps the refusal it has today.
    for _ in 0..PASSES {
        let before = copies_made(&found);
        // An answer rather than an accumulation: a parameter this pass pins down
        // must not still be recorded as loose by the last one. Every other map
        // here is keyed by a call or a copy and re-answers identically.
        found.unpinned.clear();
        one_pass(snapshot, &templates, &mut found);
        if copies_made(&found) == before {
            break;
        }
    }
    settle_copies(&templates, &mut found);
    found
}

/// Add an erased kernel only for a generic declaration actually used as a value.
/// A checker-owned unknown/any source is required: source identities feed nested
/// type substitution, and an unresolved parameter is not an erased source type.
pub(super) fn add_value_fallbacks(
    snapshot: &SemanticSnapshot,
    found: &mut GenericFunctions,
    declarations: impl IntoIterator<Item = NodeId>,
) {
    let source = snapshot
        .types
        .iter()
        .enumerate()
        .find(|(_, record)| matches!(record.kind, TypeKind::Unknown))
        .or_else(|| {
            snapshot
                .types
                .iter()
                .enumerate()
                .find(|(_, record)| matches!(record.kind, TypeKind::Any))
        })
        .and_then(|(at, _)| u32::try_from(at).ok())
        .map(TypeId);
    let Some(source) = source else {
        return;
    };
    for declaration in declarations {
        let Some(signature) = declared_signature(snapshot, declaration) else {
            continue;
        };
        if signature.type_parameters.is_empty() || found.value_fallbacks.contains_key(&declaration)
        {
            continue;
        }
        let mut substitution = Substitution::default();
        let mut sources = Sources::default();
        for parameter in &signature.type_parameters {
            substitution.insert(*parameter, HirType::Erased);
            sources.insert(*parameter, source);
        }
        // Distinct from a direct call at an erased union: its source membership
        // can authorize different narrowing than this genuinely open kernel.
        let fallback = FunctionInstance {
            substitution,
            sources,
            suffix: "<value-erased>".to_owned(),
        };
        found
            .copies
            .entry(declaration)
            .or_default()
            .push(fallback.clone());
        found.value_fallbacks.insert(declaration, fallback);
    }
    if found.value_fallbacks.is_empty() {
        return;
    }
    let templates = Templates::new(snapshot);
    for _ in 0..PASSES {
        let before = copies_made(found);
        found.unpinned.clear();
        one_pass(snapshot, &templates, found);
        if copies_made(found) == before {
            break;
        }
    }
    settle_copies(&templates, found);
}

/// A shared body names the template types for all its calls together. Its
/// individual bindings still name the nested copies each call needs.
fn settle_copies(templates: &Templates<'_>, found: &mut GenericFunctions) {
    for (&declaration, copies) in &mut found.copies {
        for copy in &mut *copies {
            if copy.sources.is_shared() {
                copy.substitution.instances =
                    templates.shared_instances(Owner::Function(declaration), &copy.sources);
            }
        }
        // Sorted, so one compiler on one input emits its copies in one order.
        copies.sort_by(|a, b| a.suffix.cmp(&b.suffix));
    }
}

/// Offer one concrete receiving signature without changing the source object.
/// Kernel identity includes the actual representation and its source bindings:
/// equal-width literal/nullable/tuple/nominal contexts must not collide.
/// Typed contexts a generic function used as a value gets, per declaration,
/// before its further receiving signatures share the erased root. Its own
/// budget: independent of the erased-parameter copies (`COPY_CAP` in
/// `lower/erased_calls.rs`) and of the declaration's direct-call copies.
pub const VALUE_CONTEXT_CAP: usize = 8;

pub(super) fn add_value_context(
    snapshot: &SemanticSnapshot,
    templates: &Templates,
    found: &mut GenericFunctions,
    declaration: NodeId,
    receiving: TypeId,
) {
    let Some(TypeKind::Function(signature)) = snapshot
        .types
        .get(receiving.0 as usize)
        .map(|record| &record.kind)
    else {
        return;
    };
    let Some(actual) = snapshot.signatures.get(signature.0 as usize) else {
        return;
    };
    let Some(generic) = declared_signature(snapshot, declaration) else {
        return;
    };
    if generic.parameters.len() != actual.parameters.len() {
        return;
    }
    let Pinned {
        substitution,
        sources,
        deferred,
    } = pin_down(templates, generic, actual);
    if !deferred.is_empty()
        || generic.type_parameters.iter().any(|parameter| {
            !substitution.contains_key(parameter) || !sources.contains_key(parameter)
        })
    {
        return;
    }
    let contexts = found.value_contexts.entry(declaration).or_default();
    if let Some(context) = contexts.iter_mut().find(|context| {
        context.instance.sources == sources
            && generic.type_parameters.iter().all(|parameter| {
                context.instance.substitution.get(parameter) == substitution.get(parameter)
            })
    }) {
        if !context.receiving.contains(&receiving) {
            context.receiving.push(receiving);
        }
        return;
    }
    // Independent of existing direct-call copies and the always-open fallback.
    if contexts.len() >= VALUE_CONTEXT_CAP {
        return;
    }
    let identity: Vec<_> = generic
        .type_parameters
        .iter()
        .map(|parameter| {
            format!(
                "{}@{}",
                spell(substitution.get(parameter).expect("pinned parameter")),
                sources[parameter].0
            )
        })
        .collect();
    let sigma = sources.iter().map(|(k, v)| (*k, *v)).collect();
    let instance = FunctionInstance {
        substitution: substitution.with_instances(templates, Owner::Function(declaration), &sigma),
        sources,
        suffix: format!("<value-{}>", identity.join(",")),
    };
    found
        .copies
        .entry(declaration)
        .or_default()
        .push(instance.clone());
    contexts.push(ValueContext {
        instance,
        receiving: vec![receiving],
    });
}

pub(super) fn settle_value_contexts(snapshot: &SemanticSnapshot, found: &mut GenericFunctions) {
    let templates = Templates::new(snapshot);
    for _ in 0..PASSES {
        let before = copies_made(found);
        found.unpinned.clear();
        one_pass(snapshot, &templates, found);
        if copies_made(found) == before {
            break;
        }
    }
    for copies in found.copies.values_mut() {
        copies.sort_by(|a, b| a.suffix.cmp(&b.suffix));
    }
    for contexts in found.value_contexts.values_mut() {
        contexts.sort_by(|a, b| a.instance.suffix.cmp(&b.instance.suffix));
        for context in contexts {
            context.receiving.sort();
            context.receiving.dedup();
        }
    }
}

/// How many passes the fixpoint runs; each one expands the calls written inside
/// whatever the last one made a copy of, so this bounds how deeply generic
/// functions may call one another.
const PASSES: usize = 8;

/// Every copy made so far and every type each answers, which is what the
/// fixpoint watches.
fn copies_made(found: &GenericFunctions) -> usize {
    let copies = found.copies.values().flatten();
    copies.map(|copy| copy.sources.each_call().count()).sum()
}

/// The generic declaration a call names, its signature, and what the call binds
/// that signature's type parameters to.
fn pinned_by<'a>(
    snapshot: &'a SemanticSnapshot,
    templates: &Templates,
    target: &nts_semantic_schema::CallTarget,
) -> Option<(NodeId, &'a SignatureRecord, Pinned)> {
    // **A method's instances are of the implementation the call runs**, and of
    // its own type parameters: the checker resolves a call to the overload
    // signature it selected, whose parameters are the overload's, and a
    // generic method's body binds its own. A plain implementation behind a
    // generic overload has one body and nothing to instantiate. See
    // [`instantiated`] for functions.
    let (declaration, generic) = instantiated(snapshot, target.callee?)?;
    let actual = snapshot.signatures.get(target.signature.0 as usize)?;
    if generic.type_parameters.is_empty() || generic.parameters.len() != actual.parameters.len() {
        return None;
    }
    Some((declaration, generic, pin_down(templates, generic, actual)))
}

/// The type parameters that keep a function's copies apart: those its own types
/// do ([`super::separate_copies::parameters`]), and those a call in its body
/// hands to a callee whose own do, since the one call there names one copy.
fn kept_apart(
    snapshot: &SemanticSnapshot,
    templates: &Templates,
) -> super::separate_copies::CopyParameters {
    let mut apart = super::separate_copies::CopyParameters {
        kinds: super::separate_copies::parameters(templates),
        ..Default::default()
    };
    if apart.kinds.is_empty() {
        return apart;
    }
    let mut signatures = FxHashSet::default();
    let mut handed: Vec<(TypeId, Vec<TypeId>)> = Vec::new();
    for target in snapshot.call_targets.values() {
        let Some((declaration, signature, pinned)) = pinned_by(snapshot, templates, target) else {
            continue;
        };
        if signatures.insert(declaration) {
            super::separate_copies::signature_layouts(
                snapshot,
                declaration,
                signature,
                &mut apart.layouts,
            );
        }
        for (parameter, bound_to) in pinned.deferred.iter() {
            let mut mentioned = Vec::new();
            super::instantiate::parameters_in(snapshot, *bound_to, &mut mentioned);
            handed.push((*parameter, mentioned));
        }
    }
    loop {
        let before = apart.kinds.len() + apart.layouts.len();
        for (parameter, mentioned) in &handed {
            if apart.kinds.contains(parameter) {
                apart.kinds.extend(mentioned);
            }
            if apart.layouts.contains(parameter) {
                apart.layouts.extend(mentioned);
            }
        }
        if apart.kinds.len() + apart.layouts.len() == before {
            return apart;
        }
    }
}

/// One sweep over every call, adding the copies it implies to what is already
/// found. Idempotent: a call answers the same suffix every pass, and a copy is
/// pushed only if no copy of that name is there.
fn one_pass(snapshot: &SemanticSnapshot, templates: &Templates, found: &mut GenericFunctions) {
    for (call, target) in &snapshot.call_targets {
        let Some((declaration, generic, pinned)) = pinned_by(snapshot, templates, target) else {
            continue;
        };
        let Pinned {
            substitution,
            sources,
            deferred,
        } = pinned;

        // **A call inside a generic body is one copy short.** Everything it
        // left deferred is pinned to a parameter of an enclosing class, and
        // that class's instantiations say what each is: `extractSizeAlgorithm
        // (strategy)` in `WritableStream<W>`'s constructor pins `T` to `W`,
        // and `W` is `number` in one copy and `Uint8Array` in another.
        //
        // One copy of the callee per instantiation, and `at_call_in` records
        // which copy the call names *in that copy* -- the same shape
        // `Structural::at_call` uses, and for the same reason: one call node
        // answers differently in different copies of the function around it.
        if !deferred.is_empty()
            && generic.type_parameters.iter().all(|parameter| {
                substitution.contains_key(parameter) || deferred.contains_key(parameter)
            })
        {
            expand_within_a_generic(
                snapshot,
                templates,
                found,
                &Deferred {
                    call: *call,
                    declaration,
                    parameters: &generic.type_parameters,
                    substitution: &substitution,
                    sources: &sources,
                    bound_to: &deferred,
                },
            );
            continue;
        }

        // Every type parameter has to have been pinned down, and to something
        // this compiler can represent. One that was not is a call this cannot
        // emit a copy for, and it is refused where it is *written* rather than
        // here — which names the call rather than a type nobody wrote.
        if !generic
            .type_parameters
            .iter()
            .all(|parameter| substitution.contains_key(parameter))
        {
            // Which ones, by name, so the diagnostic names the thing the author
            // wrote rather than the count of them.
            let loose: Vec<String> = generic
                .type_parameters
                .iter()
                .filter(|parameter| !substitution.contains_key(parameter))
                .filter_map(
                    |parameter| match &snapshot.types.get(parameter.0 as usize)?.kind {
                        TypeKind::TypeParameter { name, .. } => Some(name.clone()),
                        #[expect(
                            clippy::match_same_arms,
                            reason = "keep audited semantic type variants explicit"
                        )]
                        TypeKind::NonPrimitive | TypeKind::UniqueSymbol => None,
                        _ => None,
                    },
                )
                .collect();
            let seen = found.unpinned.entry(declaration).or_default();
            for name in loose {
                if !seen.contains(&name) {
                    seen.push(name);
                }
            }
            continue;
        }
        let parameters = &generic.type_parameters;
        let suffix = suffix_of(snapshot, parameters, &substitution, &sources, &found.apart);
        found.at_call.insert(*call, suffix.clone());
        let copies = found.copies.entry(declaration).or_default();
        offer(copies, &suffix, sources, |sources| {
            let sigma: Sigma = sources.iter().map(|(k, v)| (*k, *v)).collect();
            substitution.with_instances(templates, Owner::Function(declaration), &sigma)
        });
    }
}

/// The signature a declaration **itself** declares: for an overload's
/// implementation its own parameters and type parameters, which its body binds,
/// rather than the overload set's first signature that [`declared_signature`]
/// reads off its type. See `SemanticSnapshot::declared_signatures`.
///
/// **Asked of methods**, which are lowered once per instance of their own type
/// parameters (`copies_of_the_member`). A function's overloads keep the type's
/// reading, because the result-overload planner (`lower::overload_results`) is
/// built on it: it pairs the copy a call's overload pins with the
/// implementation's, under that overload's parameters.
pub(super) fn own_signature(
    snapshot: &SemanticSnapshot,
    declaration: nts_semantic_schema::NodeId,
) -> Option<&nts_semantic_schema::SignatureRecord> {
    let signature = own_signature_id(snapshot, declaration)?;
    snapshot.signatures.get(signature.0 as usize)
}

pub(super) fn own_signature_id(
    snapshot: &SemanticSnapshot,
    declaration: nts_semantic_schema::NodeId,
) -> Option<nts_semantic_schema::SignatureId> {
    snapshot
        .declared_signatures
        .get(&declaration)
        .copied()
        .or_else(|| declared_signature_id(snapshot, declaration))
}

/// The declaration a call's generic instances are keyed by, and the signature
/// whose type parameters they bind: for a method, the implementation the call
/// runs and its [`own_signature`]; for a function, the callee and its type's
/// signature (see [`own_signature`] for why the two differ).
fn instantiated(
    snapshot: &SemanticSnapshot,
    callee: nts_semantic_schema::NodeId,
) -> Option<(
    nts_semantic_schema::NodeId,
    &nts_semantic_schema::SignatureRecord,
)> {
    let implementation = crate::hir::lower::implementation_in(snapshot, callee);
    if snapshot.nodes.get(implementation.0 as usize)?.kind
        == nts_semantic_schema::NodeKind::Syntax(nts_semantic_schema::syntax::METHOD_DECLARATION)
    {
        return Some((implementation, own_signature(snapshot, implementation)?));
    }
    Some((callee, declared_signature(snapshot, callee)?))
}

/// The signature a function declaration declares, if it is one.
pub(super) fn declared_signature(
    snapshot: &SemanticSnapshot,
    declaration: nts_semantic_schema::NodeId,
) -> Option<&nts_semantic_schema::SignatureRecord> {
    let signature = declared_signature_id(snapshot, declaration)?;
    snapshot.signatures.get(signature.0 as usize)
}

fn declared_signature_id(
    snapshot: &SemanticSnapshot,
    declaration: nts_semantic_schema::NodeId,
) -> Option<nts_semantic_schema::SignatureId> {
    // The declaration's own type, which the checker records per node. Reading
    // it off the *name*'s symbol also works for a plain function and does not
    // for a generic one, whose symbol carries the declaration's type while the
    // node carries the signature.
    let ty = snapshot.node_types.get(&declaration).copied().or_else(|| {
        let node = snapshot.nodes.get(declaration.0 as usize)?;
        let name = node.children.iter().find_map(|child| {
            let child = snapshot.nodes.get(child.0 as usize)?;
            matches!(
                child.kind,
                nts_semantic_schema::NodeKind::Syntax(nts_semantic_schema::syntax::IDENTIFIER)
            )
            .then_some(child)
        })?;
        snapshot.symbols.get(name.symbol?.0 as usize)?.ty
    })?;
    let TypeKind::Function(signature) = snapshot.types.get(ty.0 as usize)?.kind else {
        return None;
    };
    Some(signature)
}

/// Recover `T = number` by matching a generic type against an instantiated one.
///
/// Structural and deliberately shallow: a type parameter binds to whatever
/// stands opposite it, and an array matches an array. Anything else contributes
/// nothing, which leaves the type parameter unbound and the call refused —
/// wrong only in being conservative.
/// [`unify`]'s union arm, extracted to keep that function under the line
/// limit. Every word of the argument is in the comments below.
fn unify_through_a_union(
    templates: &Templates<'_>,
    members: &[TypeId],
    actual_id: TypeId,
    pinned: &mut Pinned,
    depth: u32,
) {
    let snapshot = templates.snapshot();
    {
        // **A union against a union is *paired*, not absorbed**, and this is what
        // the arm below gets wrong on its own.
        //
        // The checker resolves `outer(start)` with `start: number` to a parameter
        // type `(() => number) | number` -- a union too. Unifying each generic
        // member against the *whole* actual union then binds the bare `S` member
        // to that union, whose representation is `Erased`: one member binds,
        // nothing disagrees, and `S = erased`. So `outer<erased>` was made where
        // `outer<f64>` was meant, and React's `useState<erased>` is the same
        // answer in the same place.
        //
        // The rule is TypeScript's: **subtract, then pair.** Drop the members both
        // sides hold identically (`null` against `null`); pair the members whose
        // *kind* is unique on each side, so `() => S` meets `() => number` and the
        // signature arm binds `S = number`; and unify what is left one-to-one.
        //
        // **Never by position.** Union member order comes from the checker, so a
        // positional pairing would bind `S` to whichever member came first -- a
        // wrong copy rather than a missing one, which is the trade this function
        // refuses everywhere else.
        if let Some(TypeKind::Union(theirs)) = snapshot
            .types
            .get(actual_id.0 as usize)
            .map(|record| &record.kind)
        {
            let (ours, theirs) = (members.to_vec(), theirs.clone());
            let mut left: Vec<TypeId> = ours
                .iter()
                .copied()
                .filter(|m| !theirs.contains(m))
                .collect();
            let mut right: Vec<TypeId> = theirs
                .iter()
                .copied()
                .filter(|m| !ours.contains(m))
                .collect();
            // A member whose kind only one member on each side has: the function
            // case, which is the one React's hooks need.
            let is_function = |ty: &TypeId| {
                matches!(
                    snapshot.types.get(ty.0 as usize).map(|record| &record.kind),
                    Some(TypeKind::Function(_))
                )
            };
            if left.iter().filter(|m| is_function(m)).count() == 1
                && right.iter().filter(|m| is_function(m)).count() == 1
                && let Some(ours) = left.iter().copied().find(is_function)
                && let Some(theirs) = right.iter().copied().find(is_function)
            {
                unify(templates, ours, theirs, pinned, depth + 1);
                left.retain(|m| !is_function(m));
                right.retain(|m| !is_function(m));
            }
            if let ([ours_left], [theirs_left]) = (left.as_slice(), right.as_slice()) {
                let shared: Vec<TypeId> = ours
                    .iter()
                    .copied()
                    .filter(|member| theirs.contains(member))
                    .collect();
                if !already_bound_with(snapshot, pinned, *ours_left, (*theirs_left, &shared)) {
                    unify(templates, *ours_left, *theirs_left, pinned, depth + 1);
                }
            }
            return;
        }
        let mut agreed: Option<Pinned> = None;
        let mut disagreed = false;
        for member in members {
            let mut mine = Pinned::default();
            unify(templates, *member, actual_id, &mut mine, depth + 1);
            if mine.is_empty() {
                continue;
            }
            match &agreed {
                Some(seen) if seen.substitution != mine.substitution => disagreed = true,
                Some(_) => {}
                None => agreed = Some(mine),
            }
        }
        if let Some(mine) = agreed
            && !disagreed
        {
            pinned.substitution.absorb(mine.substitution);
            pinned.sources.absorb_concrete(mine.sources);
            pinned.deferred.absorb_concrete(mine.deferred);
        }
    }
}

/// Whether `parameter` is bound already, to `rest` and some of the members a
/// union pairing dropped from both sides.
///
/// `T | undefined` is `number | undefined` for a `T` of `number` and for one of
/// `number | undefined`, so the pairing cannot tell which. An argument of type
/// `T[]` could, and what it said stands: the call would name a copy made for a
/// type its argument is not.
fn already_bound_with(
    snapshot: &SemanticSnapshot,
    pinned: &Pinned,
    parameter: TypeId,
    (rest, shared): (TypeId, &[TypeId]),
) -> bool {
    let bound = pinned
        .sources
        .get(&parameter)
        .or_else(|| pinned.deferred.get(&parameter));
    let Some(TypeKind::Union(members)) = bound
        .and_then(|bound| snapshot.types.get(bound.0 as usize))
        .map(|record| &record.kind)
    else {
        return false;
    };
    members.contains(&rest)
        && members
            .iter()
            .all(|member| *member == rest || shared.contains(member))
}

fn unify(
    templates: &Templates<'_>,
    generic: TypeId,
    actual: TypeId,
    pinned: &mut Pinned,
    depth: u32,
) {
    let snapshot = templates.snapshot();
    // A type's structure is a graph, not a tree -- a signature can mention a
    // type that mentions the signature -- so the descent is bounded rather than
    // trusted. Eight is past anything a declaration in this corpus nests; the
    // cost of being wrong about that is a type parameter left unpinned, which
    // is the behaviour that already existed.
    if depth > 8 {
        return;
    }
    if is_parameter(snapshot, generic) {
        // **A parameter some generic declares stays itself.** `call(r)` written
        // in `outer<T extends Box>` binds `call`'s `T` to `outer`'s `T`, and
        // what that is depends on `outer`'s copy: `Other` in `outer<Other>`,
        // which matches `Box` only structurally, so `call<Box>` would lay out
        // a `Box` and run `Box#m` on an `Other` (#896). Deferred below, the
        // call names its callee's copy through each enclosing copy's own
        // sources, the copy a direct `call(new Other(...))` names. Only a
        // parameter no generic declares -- the polymorphic `this`, an
        // interface's or a contextual signature's -- has no copy to read, and
        // stands for its constraint. See [`concrete`].
        let actual = if templates.owner_of(actual).is_some() {
            actual
        } else {
            concrete(snapshot, actual)
        };
        // **Pinned to a type parameter is pinned, one copy short.** A call
        // written inside a generic body binds the callee's `T` to the
        // enclosing `W`, or a type built from it such as `W[] | (() => W)`.
        // Neither is concrete until the enclosing copy is known, so it must not
        // be pinned just because a union happens to have an erased representation.
        // A bare `W` has no representation and so never reached
        // `into` -- the call counted as unpinned and the callee was refused as
        // `a generic function no call pins down`. It is recorded here instead,
        // and `function_instantiations` makes one copy per instantiation of
        // whatever declares `W`. See `Templates::bindings_of`.
        if mentions_a_parameter(snapshot, actual) {
            pinned.deferred.insert(generic, actual);
            return;
        }
        if let Some(ty) = representation(snapshot, actual) {
            pinned.substitution.insert(generic, ty);
            // **The representation is not enough to name the copy.** `[number]`
            // and `[number, number]` both represent as an array of `f64` and so
            // both spell `[f64]`, which put three arities of `pack` into one
            // copy -- harmless while the parameter was an array, and a
            // miscompile the moment the declaration became positional. The
            // source type is kept beside the representation rather than
            // replacing it: the representation is still what decides sharing
            // for every type that has no arity.
            pinned.sources.insert(generic, actual);
        }
        return;
    }
    let (generic_id, actual_id) = (generic, actual);
    let (Some(generic), Some(actual)) = (
        snapshot.types.get(generic.0 as usize),
        snapshot.types.get(actual.0 as usize),
    ) else {
        return;
    };
    if let (TypeKind::Array(inner), TypeKind::Array(against)) = (&generic.kind, &actual.kind) {
        unify(templates, *inner, *against, pinned, depth + 1);
    }
    // **And through an instantiation's arguments**, which is where the rest of
    // the corpus's unpinned calls were. A parameter `stream:
    // WritableStream<T>` against an argument of type `WritableStream<W>` pins
    // `T` to `W` and nothing here looked: the descent had an arm for an array
    // and an arm for a signature, so a type parameter reachable only through
    // another generic's arguments was never bound and the call counted as
    // pinning nothing.
    //
    // Both sides must be instantiations of the *same* generic. Two unrelated
    // ones with equal arity would pair arguments that have nothing to do with
    // each other, and a wrong binding is worse than a missing one -- it names
    // a copy the call does not make.
    if generic.symbol.is_some() && generic.symbol == actual.symbol {
        let ours = snapshot.type_arguments.get(&generic_id);
        let theirs = snapshot.type_arguments.get(&actual_id);
        if let (Some(ours), Some(theirs)) = (ours, theirs)
            && ours.len() == theirs.len()
        {
            for (ours, theirs) in ours.iter().zip(theirs) {
                unify(templates, *ours, *theirs, pinned, depth + 1);
            }
        }
    }
    // **And through a written object type's members**: `{ ok?: { v: T } }` has no
    // name to compare and no arguments to pair. Its instantiation keeps the
    // member declarations it was written with, so two records with the same
    // ones are the same written type, member for member.
    if let (TypeKind::Object { properties: ours }, TypeKind::Object { properties: theirs }) =
        (&generic.kind, &actual.kind)
        && generic.symbol.is_none()
        && actual.symbol.is_none()
        && ours.len() == theirs.len()
        && ours.iter().zip(theirs).all(|(ours, theirs)| {
            ours.declaration.is_some() && ours.declaration == theirs.declaration
        })
    {
        for (ours, theirs) in ours.iter().zip(theirs) {
            if mentions_a_parameter(snapshot, ours.ty) {
                unify(templates, ours.ty, theirs.ty, pinned, depth + 1);
            }
        }
    }
    // **Through a function type, which is where the corpus's largest root
    // lives.** Until 2026-09-15 this function bound a type parameter only from
    // a position that names it *directly* -- a parameter `v: T`, or the return
    // type. A parameter appearing only inside a callback was never pinned, so
    // the call was skipped and the declaration refused as "a generic function
    // no call pins down".
    //
    // Nine probe arms located it, and the rule they establish is exactly that:
    // `call<T>(f: (a: T) => T): T` compiled because the *return* is `T`, and
    // `g<T>(f: (a: T) => void): void` did not, though the callback pins `T`
    // just as well to a reader.
    //
    // What it costs: `asRequest<Arguments extends unknown[]>` in `fs`, whose
    // parameter is a callback and nothing else, with **22 exported fs
    // functions** declining behind it -- `access`, `chmod`, `chown`,
    // `copyFile`, `fsync` and the rest -- each saying only "it calls
    // `asRequest`, which was refused above". It is the top root of all 26
    // modules by `tooling/conformance/gates.mjs`.
    //
    // Arity has to match. A callback passed where fewer parameters are declared
    // is ordinary TypeScript, and pairing them off positionally past the short
    // one would unify a parameter against whatever happened to follow.
    // **Through a union on the declared side, which is where React's hooks
    // live.** `useState<S>(initialState: (() => S) | S)` is the shape, and this
    // function had no arm for it: the argument `start: number` was unified
    // against a `TypeKind::Union`, nothing descended, `S` was never bound, and
    // `useState` -- with `mountState`, `mountStateImpl`, `updateState`,
    // `updateReducer`, `dispatchSetStateInternal` and `useStateThroughDispatcher`
    // behind it -- refused as "a generic function no call pins down". Every
    // reduction of the shape compiled, because a reduction writes the parameter
    // as a bare `S`.
    //
    // The rule is **agreement, not first match**. Each member is unified against
    // the argument on a copy, and a binding is taken only where the members that
    // produce one agree about it. For `(() => S) | S` against `number`: the
    // function member binds nothing (the kinds differ) and `S` binds `number`, so
    // one answer and no disagreement. For the same union against `() => number`
    // -- React's lazy initial state -- the function member binds `S = number` and
    // the bare member binds `S = () => number`, which disagree, so nothing is
    // bound and the call stays unpinned exactly as it was. A wrong binding names
    // a copy the call does not make, and that is worse than a missing one; this
    // file's own comment says so about instantiation arguments and it is the same
    // rule.
    //
    // **Nothing in the corpus reaches the disagreement branch**, and that is
    // recorded rather than assumed: a fixture arm was written for it --
    // `ambiguous<S>(value: (() => S) | S)` called with an arrow -- and it
    // compiled, because by the time this runs the checker has resolved the
    // call's signature and both members agree. The branch is the conservative
    // answer if that ever stops holding, and it is a guard nobody reaches until
    // then.
    if let TypeKind::Union(members) = &generic.kind {
        let members = members.clone();
        unify_through_a_union(templates, &members, actual_id, pinned, depth);
        return;
    }
    // **Through a tuple's positions**, which is where the rest of React's hook
    // family lives. `useState<S>(...): [S, Dispatch<BasicStateAction<S>>]`
    // mentions `S` in its return only inside a tuple, and this function had arms
    // for an array's element and a signature's parameters and result but none for
    // a tuple -- so `mountState`, `updateReducer` and `dispatchSetStateInternal`
    // stayed unpinned after the union arm above cleared the other four.
    //
    // Position by position, and **only at equal arity**. Two tuples of different
    // lengths have nothing to pair: `[S]` against `[number, string]` would bind
    // `S` from position 0 and silently ignore the rest, which is the same wrong
    // binding the instantiation-arguments arm below refuses for the same reason.
    if let (TypeKind::Tuple(ours), TypeKind::Tuple(theirs)) = (&generic.kind, &actual.kind)
        && ours.elements.len() == theirs.elements.len()
    {
        // `...T` is not a position but however many `T` has, so one position
        // beside it says nothing about `T` unless it is a spread too: `[...T, U]`
        // is as long as `[string, string]` and `T` is `[string]`.
        for (at, (ours_at, theirs_at)) in ours.elements.iter().zip(&theirs.elements).enumerate() {
            let spreads = |tuple: &TupleType| {
                tuple.element_flags.get(at) == Some(&TupleElementKind::Variadic)
            };
            if spreads(ours) && !spreads(theirs) {
                continue;
            }
            unify(templates, *ours_at, *theirs_at, pinned, depth + 1);
        }
    }
    if let (TypeKind::Function(generic_signature), TypeKind::Function(actual_signature)) =
        (&generic.kind, &actual.kind)
        && let (Some(declared), Some(resolved)) = (
            snapshot.signatures.get(generic_signature.0 as usize),
            snapshot.signatures.get(actual_signature.0 as usize),
        )
        && declared.parameters.len() == resolved.parameters.len()
    {
        for (declared, resolved) in declared.parameters.iter().zip(&resolved.parameters) {
            unify(templates, declared.ty, resolved.ty, pinned, depth + 1);
        }
        unify(
            templates,
            declared.return_type,
            resolved.return_type,
            pinned,
            depth + 1,
        );
    }
}

/// What one call binds its callee's type parameters to.
#[derive(Default)]
struct Pinned {
    substitution: Substitution,
    sources: Sources,
    /// Pinned to a type mentioning an *enclosing* generic's parameter:
    /// one copy short of a copy. See `unify`.
    deferred: Sources,
}

impl Pinned {
    fn is_empty(&self) -> bool {
        self.substitution.is_empty() && self.sources.is_empty() && self.deferred.is_empty()
    }
}

/// Unify a generic signature against the one the checker resolved for a call.
///
/// Lifted out of [`function_instantiations`] for length, on the seam the
/// function already had: everything here is about one call's *arguments*, and
/// everything left is about what to do with the answer.
fn pin_down(
    templates: &Templates<'_>,
    generic: &SignatureRecord,
    actual: &SignatureRecord,
) -> Pinned {
    let mut pinned = Pinned::default();
    for (parameter, argument) in generic.parameters.iter().zip(&actual.parameters) {
        unify(templates, parameter.ty, argument.ty, &mut pinned, 0);
    }
    unify(
        templates,
        generic.return_type,
        actual.return_type,
        &mut pinned,
        0,
    );
    pinned
}

/// One call that pinned its callee's parameters to an enclosing generic's.
struct Deferred<'a> {
    call: nts_semantic_schema::NodeId,
    declaration: nts_semantic_schema::NodeId,
    parameters: &'a [TypeId],
    substitution: &'a Substitution,
    sources: &'a Sources,
    /// Each callee parameter bound to a type built from an enclosing generic's.
    bound_to: &'a Sources,
}

/// Make the callee's copies a call inside a generic body implies.
///
/// One per instantiation of the enclosing generic: whatever `W` is in that
/// copy is what the callee's `T` is there. A binding the enclosing generic has
/// no instantiation for makes no copy, which leaves the call exactly as
/// unpinned as it was -- the refusal it already had, rather than a new one.
///
/// **Every deferred parameter has to come from one instantiation.** A callee
/// pinned to two enclosing parameters is fine -- they are bound together, by
/// the same copy -- and one pinned to parameters of two *different* generics
/// is not: there is no single copy to name. Those are left unpinned.
fn expand_within_a_generic(
    snapshot: &SemanticSnapshot,
    templates: &Templates,
    found: &mut GenericFunctions,
    call: &Deferred<'_>,
) {
    // Whatever declares the first deferred parameter, which is the generic
    // every other one must be bound by too.
    let mut deferred: Vec<(TypeId, TypeId)> = call.bound_to.iter().map(|(k, v)| (*k, *v)).collect();
    deferred.sort();
    let Some((_, first)) = deferred.first().copied() else {
        return;
    };
    // **Two questions, not one.** A class's instantiations are types the
    // checker already wrote down, and a generic function's are copies *this
    // pass* is in the middle of making -- so one is a lookup and the other is a
    // read of the answer so far, which is what makes the fixpoint in
    // `function_instantiations` necessary rather than decorative.
    let Some(owner) = templates.owner_of(first) else {
        return;
    };
    if deferred
        .iter()
        .any(|(_, ty)| templates.owner_of(*ty) != Some(owner))
    {
        return;
    }
    match owner {
        Owner::Type(_) => within_a_class(snapshot, templates, found, call, &deferred),
        Owner::Function(of) => {
            within_a_function(snapshot, templates, found, call, &deferred, of);
        }
    }
}

/// The callee's copies, one per instantiation of the *class* around the call.
fn within_a_class(
    snapshot: &SemanticSnapshot,
    templates: &Templates,
    found: &mut GenericFunctions,
    call: &Deferred<'_>,
    deferred: &[(TypeId, TypeId)],
) {
    let Some((_, first)) = deferred.first().copied() else {
        return;
    };
    for (instance, _) in templates.bindings_of(first) {
        let mut bound = Bindings::new(call);
        for (parameter, within) in deferred {
            let what = templates
                .bindings_of(*within)
                .into_iter()
                .find(|(at, _)| *at == instance)
                .map(|(_, what)| what);
            if !bound.pin(snapshot, *parameter, what) {
                break;
            }
        }
        if let Some(suffix) = bound.finish(snapshot, templates, found, call) {
            found
                .at_call_in
                .entry(instance)
                .or_default()
                .insert(call.call, suffix);
        }
    }
}

/// The callee's copies, one per copy of the generic *function* around the call.
///
/// The half `Templates::bindings_of` deliberately does not answer: the enclosing
/// function's parameter is bound by that function's own call sites, so what it
/// stands for here is read off the copies made for it -- `outer<f64>`'s `sources`
/// say `S := f64`, which is what `inner`'s deferred `S` is in that copy and in no
/// other.
fn within_a_function(
    snapshot: &SemanticSnapshot,
    templates: &Templates,
    found: &mut GenericFunctions,
    call: &Deferred<'_>,
    deferred: &[(TypeId, TypeId)],
    of: nts_semantic_schema::NodeId,
) {
    // Cloned because the loop pushes copies of the *callee*, which is this same
    // list when a generic function calls itself.
    let Some(around) = found.copies.get(&of).cloned() else {
        return;
    };
    for enclosing in &around {
        // Its one body makes one call, so what each call it answers would bind
        // has to name one copy.
        let mut joined: Option<Bindings> = None;
        for sources in enclosing.sources.each_call() {
            let sigma = sources.iter().map(|(k, v)| (*k, *v)).collect();
            let mut bound = Bindings::new(call);
            for (parameter, within) in deferred {
                if !bound.pin(snapshot, *parameter, templates.resolve(*within, &sigma)) {
                    break;
                }
            }
            match &mut joined {
                Some(joined) => joined.join(snapshot, bound),
                None => joined = Some(bound),
            }
        }
        let suffix = joined.and_then(|bound| bound.finish(snapshot, templates, found, call));
        let within = (of, enclosing.suffix.clone());
        let named = found.at_call_in_copy.entry(within).or_default();
        // An earlier pass may have named a copy before it knew every type this
        // one answers.
        match suffix {
            Some(suffix) => named.insert(call.call, suffix),
            None => named.remove(&call.call),
        };
    }
}

/// One candidate copy of the callee, as its deferred parameters are pinned.
///
/// Shared by the class and function halves so the two cannot drift: what a
/// deferred parameter is bound *to* is found differently, and everything after
/// that -- the representation, the suffix, the copy, the refusal to make one --
/// is the same question and is answered here once.
struct Bindings {
    substitution: Substitution,
    sources: Sources,
    /// Every deferred parameter so far has a concrete type behind it. One that
    /// does not leaves the call exactly as unpinned as it was.
    bound: bool,
}

impl Bindings {
    fn new(call: &Deferred<'_>) -> Self {
        Self {
            substitution: call.substitution.clone(),
            sources: call.sources.clone(),
            bound: true,
        }
    }

    /// Bind one deferred parameter to `what`. `false` once anything is unbound,
    /// so the caller stops asking.
    fn pin(
        &mut self,
        snapshot: &SemanticSnapshot,
        parameter: TypeId,
        what: Option<TypeId>,
    ) -> bool {
        let Some(representation) = what.and_then(|what| {
            representation(snapshot, what).map(|representation| (what, representation))
        }) else {
            self.bound = false;
            return false;
        };
        let (what, representation) = representation;
        self.substitution.insert(parameter, representation);
        self.sources.insert(parameter, what);
        true
    }

    /// Makes this answer `other` too. A parameter the two would spell differently
    /// is held tagged: `T & {}` is a number for one type a shared copy answers
    /// and a boolean for another.
    fn join(&mut self, snapshot: &SemanticSnapshot, other: Self) {
        let spelled = |bound: &Self, parameter| {
            let none = super::separate_copies::CopyParameters::default();
            let Self {
                substitution,
                sources,
                ..
            } = bound;
            suffix_of(snapshot, &[parameter], substitution, sources, &none)
        };
        let parameters: Vec<TypeId> = other.sources.keys().copied().collect();
        for parameter in parameters {
            if spelled(self, parameter) != spelled(&other, parameter) {
                self.substitution.insert(parameter, super::HirType::Erased);
            }
        }
        self.sources.answer(other.sources);
        self.bound &= other.bound;
    }

    /// The copy this binding makes, and the suffix naming it -- which the caller
    /// records under whatever identifies the copy the call is *in*.
    fn finish(
        self,
        snapshot: &SemanticSnapshot,
        templates: &Templates,
        found: &mut GenericFunctions,
        call: &Deferred<'_>,
    ) -> Option<String> {
        if !self.bound {
            return None;
        }
        let suffix = suffix_of(
            snapshot,
            call.parameters,
            &self.substitution,
            &self.sources,
            &found.apart,
        );
        let copies = found.copies.entry(call.declaration).or_default();
        offer(copies, &suffix, self.sources, |sources| {
            let sigma: Sigma = sources.iter().map(|(k, v)| (*k, *v)).collect();
            let owner = Owner::Function(call.declaration);
            self.substitution.with_instances(templates, owner, &sigma)
        });
        Some(suffix)
    }
}

/// A type parameter resolved through its constraint, where that pins it down.
///
/// **The polymorphic `this` type is a type parameter**, and the checker spells
/// it as one named after the class with the class as its constraint:
///
/// ```text
/// #6 `Emitter` TypeParameter { constraint: Some(TypeId(1)) }
/// ```
///
/// So `addTo(this, by)` instantiates `T` to *another parameter*, and the caller
/// below refused to bind one parameter to another -- correctly, for an unbound
/// one, and wrongly for this. Nothing was inserted, `T` was not pinned, the call
/// was skipped, and **no diagnostic was emitted anywhere**: the only sign was a
/// cascade saying "calls `addTo`, which was refused above" with no refusal
/// above.
///
/// What it cost is `EventEmitter#on`. node's `addListener(target, ...)` is
/// called as `addListener(this, ...)` from `on`, `addListener` and
/// `prependListener`, so all three were dropped -- and `on` is the base of
/// `net.Server`, `http.Server`, every stream, `process`, `readline` and
/// `dgram`. The `http.createServer` chain bottoms out here, and the Node lane
/// ranks that at 274 failing test files.
///
/// **Substituting the constraint is what the run-time already does.** `this`
/// inside `C` is "the receiver's class, which is `C` or a subclass", and
/// base-first layout makes a derived pointer valid wherever a `C *` is wanted
/// -- so one copy over `C` serves every subclass, which is exactly what node's
/// single JavaScript function does. What is lost is TypeScript's tracking of
/// the subclass through the *return* type, and that costs nothing here: the
/// pointer is the same and any member reached through it is at a prefix offset.
///
/// **Only for a parameter no generic declares.** A *declared* parameter's
/// constraint is not what it stands for: `outer<T extends Box>` copied at an
/// `Other` that matches `Box` only structurally holds an `Other`, and one copy
/// over `Box` would read it as a `Box`. [`unify`] defers such a parameter to
/// the enclosing copy instead, and asks this only of the rest.
///
/// Bounded rather than followed to a fixed point. A constraint that is itself a
/// parameter is a genuinely unbound one -- `<T extends U, U>` -- and belongs in
/// the refusal the caller's guard already gives it.
pub(super) fn concrete(snapshot: &SemanticSnapshot, ty: TypeId) -> TypeId {
    let Some(TypeKind::TypeParameter {
        constraint: Some(constraint),
        ..
    }) = snapshot.types.get(ty.0 as usize).map(|record| &record.kind)
    else {
        return ty;
    };
    if is_parameter(snapshot, *constraint) {
        return ty;
    }
    *constraint
}

/// What one instantiation's copy is called.
///
/// The *machine* types rather than the source ones: `first<f64>` is the copy a
/// program needs, and two source types that share a representation want one
/// copy rather than two identical ones. `<` and `>` cannot appear in a
/// TypeScript identifier, so a copy's name cannot collide with a plain
/// function's — the same trick the class version uses.
fn suffix_of(
    snapshot: &SemanticSnapshot,
    parameters: &[TypeId],
    substitution: &Substitution,
    sources: &Sources,
    apart: &super::separate_copies::CopyParameters,
) -> String {
    let spelled: Vec<String> = parameters
        .iter()
        .map(|parameter| {
            substitution.get(parameter).map_or_else(
                || "?".to_owned(),
                |ty| {
                    let mut spelled = spell(ty);
                    if let Some(source) = sources.get(parameter)
                        && apart.layouts.contains(parameter)
                        && super::separate_copies::needs_layout_identity(snapshot, ty, *source)
                    {
                        use std::fmt::Write as _;
                        let _ = write!(spelled, "_layout{}", source.0);
                    } else if *ty == super::HirType::Erased && apart.kinds.contains(parameter) {
                        spelled += &super::separate_copies::kinds(snapshot, *parameter, sources);
                    }
                    // A tuple's arity is part of what the copy is, because the
                    // copy declares one parameter per position. Appended rather
                    // than substituted so every existing copy keeps its name:
                    // only a type parameter bound to a tuple gets the suffix,
                    // and nothing else was sharing with it.
                    match sources
                        .get(parameter)
                        .and_then(|source| snapshot.types.get(source.0 as usize))
                        .map(|record| &record.kind)
                    {
                        Some(TypeKind::Tuple(positions)) => {
                            format!("{spelled}x{}", positions.elements.len())
                        }
                        _ => match sources.get(parameter) {
                            Some(source) => spelled + &absences(snapshot, ty, *source),
                            None => spelled,
                        },
                    }
                },
            )
        })
        .collect();
    format!("<{}>", spelled.join(","))
}

/// Which absence the null references of `ty` are, where `source` is its source
/// type: `T | null` and `T | undefined` are one representation, and a body
/// that writes, compares or stores a `T` answers differently for them.
///
/// Empty where the representation says it all: a reference that is never
/// absent, and a value whose tag tells the two apart.
fn absences(snapshot: &SemanticSnapshot, ty: &super::HirType, source: TypeId) -> String {
    use super::{Absent, HirType, ManagedType};
    let HirType::Managed(managed) = ty else {
        return String::new();
    };
    let mut said = match super::lower::absent_of_result(snapshot, source) {
        Absent::Impossible => String::new(),
        Absent::Null => "_or_null".to_owned(),
        Absent::Undefined => "_or_undefined".to_owned(),
    };
    if let ManagedType::Array(held) | ManagedType::Promise(held) = managed
        && let Some(element) = element_of(snapshot, source)
    {
        let within = absences(snapshot, held, element);
        if !within.is_empty() {
            said.push_str("_of");
            said.push_str(&within);
        }
    }
    said
}

/// The element of an array's or a promise's type, through its absences.
fn element_of(snapshot: &SemanticSnapshot, ty: TypeId) -> Option<TypeId> {
    let kind = |ty: TypeId| snapshot.types.get(ty.0 as usize).map(|record| &record.kind);
    let held = match kind(ty)? {
        TypeKind::Union(members) => *members.iter().find(|member| {
            super::lower::absent_of_result(snapshot, **member) == super::Absent::Impossible
        })?,
        _ => ty,
    };
    match kind(held)? {
        TypeKind::Array(element) => Some(*element),
        _ => arguments(snapshot, held).first().copied(),
    }
}

/// A machine type, spelled the way `nts hir` spells it.
///
/// Short on purpose: this ends up in a C identifier, and `Float { bits: 64 }`
/// is both unreadable and full of characters that have to be escaped.
pub(crate) fn spell(ty: &super::HirType) -> String {
    use super::{HirType, ManagedType};
    match ty {
        HirType::Void => "void".to_owned(),
        HirType::PossiblyUndefined(payload) => format!("optional_{}", spell(payload)),
        HirType::Never => "never".to_owned(),
        HirType::NativePointer(super::native::Pointee::Opaque(name)) => {
            format!("native{}_{}", name.len(), name)
        }
        HirType::NativePointer(super::native::Pointee::Scalar(scalar)) => {
            format!("native_scalar_{scalar:?}")
        }
        // No pointer to a bit-field exists in C, so this spelling names a
        // specialization that cannot be reached. Spelled anyway rather than
        // unreachable!(): a name that is wrong is a link error, and a panic in
        // a monomorphizer is a crash with no program to look at.
        HirType::NativePointer(super::native::Pointee::Flexible(element)) => {
            format!(
                "flex{}",
                spell(&HirType::NativePointer((**element).clone()))
            )
        }
        HirType::NativePointer(super::native::Pointee::Bits { unit, width }) => {
            format!("nativebits{}x{width}", unit.c_type().replace(' ', "_"))
        }
        HirType::NativePointer(super::native::Pointee::Record(layout)) => {
            format!("native_struct_{}_{}", layout.name.len(), layout.name)
        }
        HirType::NativePointer(super::native::Pointee::Pointer(pointee)) => format!(
            "ptr_{}",
            spell(&HirType::NativePointer((**pointee).clone()))
        ),
        HirType::NativePointer(super::native::Pointee::Void) => "native_void".to_owned(),
        HirType::NativePointer(super::native::Pointee::Array { element, length }) => {
            format!(
                "arr{length}_{}",
                spell(&HirType::NativePointer((**element).clone()))
            )
        }
        HirType::NativePointer(super::native::Pointee::Const(pointee)) => {
            format!(
                "const_{}",
                spell(&HirType::NativePointer((**pointee).clone()))
            )
        }
        // The typedef name, which is already a function of the signature's
        // shape -- so two spellings agree exactly when the signatures do.
        HirType::NativePointer(super::native::Pointee::FnPointer(signature)) => {
            format!("fn_{}", signature.name)
        }
        HirType::NativePointer(super::native::Pointee::Unaligned(pointee)) => {
            format!(
                "unaligned_{}",
                spell(&HirType::NativePointer((**pointee).clone()))
            )
        }
        HirType::Bool => "bool".to_owned(),
        HirType::Erased => "erased".to_owned(),
        HirType::BigInt => "bigint".to_owned(),
        HirType::Managed(ManagedType::BoxedBigInt) => "boxedBigInt".to_owned(),
        HirType::Float { bits } => format!("f{bits}"),
        HirType::Int { bits, signed } => {
            format!("{}{bits}", if *signed { 'i' } else { 'u' })
        }
        HirType::Managed(ManagedType::String) => "str".to_owned(),
        HirType::Managed(ManagedType::Template) => "template".to_owned(),
        HirType::Managed(ManagedType::Symbol) => "sym".to_owned(),
        HirType::Managed(ManagedType::Date) => "date".to_owned(),
        HirType::Managed(ManagedType::RegExp) => "regexp".to_owned(),
        HirType::Managed(ManagedType::Region) => "region".to_owned(),
        HirType::Managed(ManagedType::Identity) => "identity".to_owned(),
        HirType::Managed(ManagedType::Buffer) => "buffer".to_owned(),
        HirType::Managed(ManagedType::View(kind)) => match kind {
            super::builtin::ElementKind::Uint8Clamped => "viewu8clamped".to_owned(),
            super::builtin::ElementKind::BigInt64 => "viewbigint64".to_owned(),
            super::builtin::ElementKind::BigUint64 => "viewbiguint64".to_owned(),
            _ => format!("view{}", spell(kind.value_type())),
        },
        HirType::Managed(ManagedType::DataView) => "dataview".to_owned(),
        HirType::Managed(ManagedType::AnyView) => "anyview".to_owned(),
        HirType::Managed(ManagedType::Array(element)) => format!("[{}]", spell(element)),
        HirType::Managed(ManagedType::Object(id)) => format!("obj{}", id.0),
        HirType::Managed(ManagedType::Promise(payload)) => {
            format!("promise{}", spell(payload))
        }
        HirType::Managed(ManagedType::Map(key, value)) => {
            format!("map{}_{}", spell(key), spell(value))
        }
        // A distinct spelling, because this ends up in a C identifier and a
        // `Map<string, V>` and a `Record<string, V>` are different types that
        // must not share a specialization.
        HirType::Managed(ManagedType::Table(key, value)) => {
            format!("table{}_{}", spell(key), spell(value))
        }
        HirType::Managed(ManagedType::Set(element)) => format!("set{}", spell(element)),
    }
}

/// How many type parameters a function declaration has of its own.
#[must_use]
pub fn declared_type_parameters(
    snapshot: &SemanticSnapshot,
    declaration: nts_semantic_schema::NodeId,
) -> usize {
    declared_signature(snapshot, declaration).map_or(0, |signature| signature.type_parameters.len())
}
