//! Collect module globals, lexical bindings, destructuring declarations, and static fields before bodies borrow the scope.

use nts_semantic_schema::{DeclarationModifiers, PropertyKey};
use rustc_hash::{FxHashMap, FxHashSet};

use super::{
    ClosureInfo, Diagnostic, FuncBuilder, Hierarchy, HirType, Layout, LazyModule, LoweringSnapshot,
    ModuleRoles, Naming, NodeId, NodeKind, SemanticSnapshot, SymbolId, TypeKind, add_lazy_modules,
    ambient_handle, closure_typed_global, declaration_is_exported, declared_literal,
    declared_string_literal, global_object, instance_type_of, literal_text,
    no_initializer_for_an_erased_slot, nominal_or_stand_in, settle_by_binding, settled_global_type,
    storable, syntax, unshared_name, wire_naming,
};

/// A binding's constant outside JavaScript's floating-point evaluator.
#[derive(Debug, Clone)]
pub(super) enum BindingConstant {
    Pointer { bits: u64, ty: HirType },
    BigInt(i128),
}

/// The collector's storage outcome for an initialized source site.
#[derive(Debug)]
pub(super) enum EvaluationDisposition<Deferred> {
    Static,
    Deferred(Deferred),
    /// There is no slot for this value. The initializer still runs.
    Unsupported(String),
}

#[derive(Clone, Copy, Debug)]
pub(super) enum InitializerTarget {
    Global(u32),
    Destructure,
}

pub(super) type InitializerDisposition = EvaluationDisposition<InitializerTarget>;

/// A module binding some read can find before anything stored it: a `var`,
/// or a `let` declared without a value.
///
/// It holds `undefined` until a store. A slot whose type admits `undefined`
/// holds that itself and is not one of these. A reference whose type admits
/// no `null` holds it as its null pointer, so `flag` is `None`: the pointer
/// is its readiness. Any other slot has an assigned flag beside it, which
/// every store sets, the declaration's initializer included.
#[derive(Clone, Copy, Debug)]
pub(super) struct Unassigned {
    pub(super) flag: Option<u32>,
}

/// What a module declares outside any function.
///
/// Two maps rather than one, because the two are not the same thing. A `const`
/// with a constant initializer is resolved to its value at each use, so it costs
/// nothing and reads like an immediate; a `let` is storage that every function
/// shares.
#[derive(Debug, Default)]
pub(super) struct ModuleScope {
    /// Computed once; cooked-only templates need a boundary for erased reflection.
    pub(super) templates: bool,
    /// Symbol to readiness flag, only where an executable access can be early.
    pub(super) initialized: rustc_hash::FxHashMap<u32, u32>,
    /// A module binding some read can find before anything stored it, by its
    /// global: how such a read tells the `undefined` it holds apart.
    pub(super) unassigned: rustc_hash::FxHashMap<u32, Unassigned>,
    /// A static field that reads as its base's until its class has its own,
    /// by its global (`static_receivers`).
    pub(super) inherited: rustc_hash::FxHashMap<u32, super::static_receivers::Inherited>,
    /// Bindings holding what a generic copy answered, tagged because the
    /// checker's type leaves an absence out
    /// ([`settle_globals`](super::generic_results::settle_globals)).
    pub(super) answers: FxHashSet<u32>,
    /// Symbol to value, for a `const` this could evaluate.
    pub(super) constants: rustc_hash::FxHashMap<u32, f64>,
    /// Symbol to text, for a declared `const` whose type is a string literal
    /// -- a binding's `export const G_KEY_FILE_DESKTOP_GROUP: "Desktop
    /// Entry";` -- folded to the string wherever it is read, as a number's
    /// literal type is ([`declared_literal`]). Not storage: there is no value
    /// for a global to start from, and the type is the whole of it.
    pub(super) string_constants: rustc_hash::FxHashMap<u32, String>,
    /// Symbol to its initializer, for a `const` that asks whether the target
    /// provides a runtime helper -- `const KERNEL = typeof nts_json_quote ===
    /// "function"` -- lowered where it is read, so that each read is the
    /// question itself and folds for the backend being prepared
    /// ([`super::features`](crate::hir::features)), as the inline `typeof` does. Not storage: the
    /// answer is a constant of the backend, and a slot `module#init` writes
    /// would hide it from the fold. Hosts ask once, at module load, where a
    /// bare `typeof` of an undeclared name in every call cost Bun 130 ns and
    /// the optimisation of the function asking.
    pub(super) questions: rustc_hash::FxHashMap<u32, NodeId>,
    /// A binding's exact integers and native pointers. Kept out of
    /// `constant_value`, which computes JavaScript number arithmetic.
    pub(super) binding_constants: rustc_hash::FxHashMap<u32, BindingConstant>,
    /// Globals initialized to a null literal, and whether their exports need
    /// backing storage. Reads keep the slot until preparation settles cuts.
    pub(super) null_globals: rustc_hash::FxHashMap<u32, bool>,
    /// Symbol to the foreign function a read of it calls, for a global the
    /// program does not own and a binding implements: lib.dom.d.ts's `declare
    /// var document`, `@ntsBoundBy "nts:dom" document`, is a call of
    /// `nts:dom`'s `document()`. Not storage, so not in `variables`.
    pub(super) bound: rustc_hash::FxHashMap<u32, (NodeId, String)>,
    /// The global object, where a binding implements it (`/** @ntsBoundBy
    /// "nts:dom" window */ declare var window`): the foreign function a bare
    /// lib.dom global's call reaches it through ([`FuncBuilder::window_global`]).
    /// Found by the declaration's name, **not** through `bound`: `bound` is
    /// keyed by symbol, and a name the program never writes has none, so bare
    /// `fetch(url)` was "a builtin this compiler does not provide" until the
    /// program mentioned `window` somewhere else.
    pub(super) global_object: Option<(NodeId, String)>,
    /// Symbol to index in [`Program::globals`](crate::hir::Program::globals).
    pub(super) variables: rustc_hash::FxHashMap<u32, u32>,
    pub(super) class_records: FxHashMap<NodeId, super::class_evaluation::ClassRecord>,
    /// The type of each global, by the same index.
    pub(super) types: Vec<HirType>,
    /// The globals themselves, handed to the program once collection is done.
    pub(super) globals: Vec<crate::hir::Global>,
    /// Symbols whose initializer is not a constant, and the expression that
    /// computes it.
    ///
    /// A module-scope binding is a global, and a global's `initial` has to be a
    /// number the artifact can carry. `let total = bump(41)` is not one -- so
    /// the whole declaration used to be refused, which is why `export const
    /// derived = imported + 1`, the most ordinary line in a module, did not
    /// compile. It is a global whose initial value is zero and whose real value
    /// is assigned by `module#init`, in evaluation order with everything else.
    pub(super) deferred: rustc_hash::FxHashMap<u32, NodeId>,

    /// Each initialized declaration or static field has one disposition at its
    /// source site. Multiple declarations may share a symbol and its storage.
    pub(super) initializers: FxHashMap<NodeId, InitializerDisposition>,
    /// Source writes available to a module cut whose effects cannot be resolved.
    pub(super) possible_cut_writes: std::cell::OnceCell<Vec<u32>>,
    // Opaque regions in different cuts can ask about the same source value.
    pub(super) cut_data_storage: std::cell::RefCell<FxHashMap<(NodeId, PropertyKey), bool>>,
    pub(super) cut_array_intrinsics: std::cell::OnceCell<bool>,
    /// Symbols this declares but cannot represent, and why.
    ///
    /// This is the reason a *read* cannot lower. A declaration with an
    /// initializer also gives its own evaluation site a disposition.
    pub(super) unsupported: rustc_hash::FxHashMap<u32, String>,
    /// The layouts the globals need.
    ///
    /// A global of object type is a `struct` in the emitted C, and naming one
    /// requires its layout. Every other layout is built by the *function* that
    /// uses the type -- so a global whose initializer was refused had none
    /// built for it by anybody, and the backend failed with `an object type
    /// with no layout` on a program the lowering had called clean.
    pub(super) layouts: Vec<Layout>,
    /// Which modules run at startup and which only when `import()` first reaches
    /// them. See [`module_roles`](super::module_evaluation::module_roles).
    pub(super) roles: ModuleRoles,
    /// By module index, for each lazy module that never waits: the globals its
    /// evaluation keeps -- whether it has run, and what it threw. See
    /// [`LazyModule`].
    pub(super) evaluated: Vec<Option<LazyModule>>,
    /// How the modules that wait are evaluated, where a module awaits.
    pub(super) waiting: Option<std::rc::Rc<super::async_modules::Plan>>,
    /// Declarations refused on sight rather than on use.
    ///
    /// The laziness above is right for *data* — a constant nothing reads is not
    /// a problem — and wrong for *code*. `export const bag = { f() {…} }` is a
    /// function the author wrote, and it was neither lowered nor reported:
    /// nothing walks into an object literal looking for methods, and the
    /// declaration itself is only refused if something reads the name. The file
    /// compiled to "0 functions, nothing refused".
    pub(super) refusals: Vec<Diagnostic>,
}

impl ModuleScope {
    /// Storage beside the declared static fields, zero until written.
    pub(super) fn add_static_slot(
        &mut self,
        name: &str,
        ty: HirType,
        origin: &super::Origin,
    ) -> u32 {
        let global = u32::try_from(self.globals.len()).unwrap_or(u32::MAX);
        self.globals.push(crate::hir::Global {
            name: unshared_name(&self.globals, Some(name.to_owned()), global),
            ty: ty.clone(),
            initial: 0.0,
            exported: false,
            deferred: false,
            origin: origin.clone(),
            written: None,
            constant: false,
        });
        self.types.push(ty);
        global
    }

    fn record_initializer(
        &mut self,
        declaration: NodeId,
        initializer: Option<NodeId>,
        disposition: InitializerDisposition,
    ) {
        if initializer.is_some() {
            let previous = self.initializers.insert(declaration, disposition);
            debug_assert!(
                previous.is_none(),
                "initializer planned twice: {declaration:?}"
            );
        }
    }

    fn refuse_binding(&mut self, symbol: SymbolId, reason: String) -> InitializerDisposition {
        self.unsupported.insert(symbol.0, reason.clone());
        EvaluationDisposition::Unsupported(reason)
    }

    fn for_snapshot(snapshot: &SemanticSnapshot) -> Self {
        let templates = snapshot
            .nodes
            .iter()
            .any(|node| node.kind == NodeKind::Syntax(syntax::TAGGED_TEMPLATE_EXPRESSION));
        Self {
            templates,
            ..Self::default()
        }
    }
}

/// Whether a name has exactly one declaration: `var f = a; var f = b` is two,
/// and the second is a write no reference shows.
pub(super) fn declared_once(probe: &FuncBuilder, name_node: NodeId) -> bool {
    probe
        .node(name_node)
        .symbol
        .and_then(|symbol| probe.snapshot.symbols.get(symbol.0 as usize))
        .is_some_and(|record| record.declarations.len() == 1)
}

/// Whether every possible read occurs after initialization. A `var` closure
/// needs this proof because its representation cannot hold hoisted `undefined`.
/// Import cycles keep their existing conservative boundary.
pub(super) fn initialized_before_use(probe: &FuncBuilder, name_node: NodeId) -> bool {
    probe
        .node(name_node)
        .symbol
        .is_some_and(|symbol| probe.initialization.proven_ready(symbol.0))
}

/// Whether anything but its own declaration can write this name.
///
/// Asked of a module-scope `let` holding an arrow, where the answer decides
/// whether the slot has one closure layout or an unknown number of them.
///
/// **Every reference, not every assignment.** The available walk --
/// [`FuncBuilder::assigned_symbols`] -- takes an assignment and reports the
/// names it writes, and it reports a bare identifier only: `[f] = pair` writes
/// `f` through an array literal and that walk says nothing was written. Reading
/// it that way would have widened a slot the program does reassign, which is
/// the one direction that turns a clean refusal into a build the backend
/// cannot type. So this starts from the *references* and asks whether each one
/// stands on the target side of something, which covers destructuring at any
/// depth for free.
///
/// Unrecognised positions are writes. The cost of a false positive is that a
/// refusal stays, and the cost of a false negative is a miscompile.
///
/// **One pass for the program, not one per question.** Every reference that
/// stands on a target side is indexed by its symbol the first time this is
/// asked (`LoweringSnapshot::written_references`); a question is then whether
/// any of its symbol's is not the name itself. Walking every node per
/// question made `initializer_settles` 68% of lowering `perf_hooks`, whose
/// planner asks it of every call through a `let`.
pub(super) fn reassigned_anywhere(probe: &FuncBuilder, name_node: NodeId) -> bool {
    let Some(symbol) = probe.node(name_node).symbol else {
        return true;
    };
    write_index(probe).reassigns(symbol, name_node)
}

/// A local var hoisted by an Annex B loop head can have no writes: its only
/// declaration's iteration store goes to the catch parameter. Use the normal
/// write index to exclude a separate assignment to the hoisted binding.
pub(super) fn unwritten_catch_var(probe: &FuncBuilder, symbol: SymbolId) -> bool {
    let Some(record) = probe.snapshot.symbols.get(symbol.0 as usize) else {
        return false;
    };
    let [declaration] = record.declarations.as_slice() else {
        return false;
    };
    let Some(name) = probe.name_node(*declaration) else {
        return false;
    };
    probe.kind_of(*declaration) == Some(syntax::VARIABLE_DECLARATION)
        && probe.kind_of(name) == Some(syntax::IDENTIFIER)
        && !probe.is_module_scope(*declaration)
        && probe
            .ancestor(*declaration, syntax::VARIABLE_DECLARATION_LIST)
            .and_then(|list| probe.syntactic_parent(list))
            .is_some_and(|at| probe.for_each_catch_binding(at).is_some())
        && !write_index(probe).reassigns(symbol, name)
}

#[derive(Default)]
pub(super) struct WriteIndex {
    bindings: FxHashMap<SymbolId, Vec<NodeId>>,
    // Unknown receivers can include any class. Constructor types are
    // structural, so neither their named class nor a checked member symbol
    // bounds the set of constructors a write can actually reach.
    installations: FxHashMap<Option<NodeId>, FxHashSet<Option<PropertyKey>>>,
}

impl WriteIndex {
    fn reassigns(&self, symbol: SymbolId, declaration_name: NodeId) -> bool {
        self.bindings
            .get(&symbol)
            .is_some_and(|references| references.iter().any(|id| *id != declaration_name))
    }

    fn exact_write_class(&self, probe: &FuncBuilder, receiver: NodeId) -> Option<NodeId> {
        let receiver = probe.through_assertions(receiver);
        if probe.kind_of(receiver) != Some(syntax::IDENTIFIER)
            || probe.snapshot.ambient_values.contains_key(&receiver)
        {
            return None;
        }
        let symbol = probe.node(receiver).symbol?;
        let [class] = probe.snapshot.symbols[symbol.0 as usize]
            .declarations
            .as_slice()
        else {
            return None;
        };
        if probe.kind_of(*class) != Some(syntax::CLASS_DECLARATION)
            || probe.node(*class).flags & syntax::NODE_FLAGS_AMBIENT != 0
            || probe
                .node(*class)
                .modifiers
                .contains(DeclarationModifiers::DECLARE)
        {
            return None;
        }
        (!self.reassigns(symbol, probe.name_node(*class)?)).then_some(*class)
    }
}

fn write_index<'a>(probe: &'a FuncBuilder<'_>) -> &'a WriteIndex {
    probe.snapshot.written_references(|| {
        let mut index = WriteIndex::default();
        let mut member_writes = Vec::new();
        let has_erased_fields = probe.snapshot.nodes.iter().any(|node| {
            node.modifiers
                .contains(DeclarationModifiers::ERASED_STATIC_FIELD)
        });
        for (at, node) in (0..=u32::MAX).zip(&probe.snapshot.nodes) {
            let id = NodeId(at);
            let member = has_erased_fields
                .then(|| probe.member_reference(id))
                .flatten();
            if (node.symbol.is_some() || member.is_some()) && probe.writes_value_at(id) {
                if let Some(symbol) = node.symbol {
                    index.bindings.entry(symbol).or_default().push(id);
                }
                member_writes.extend(member);
            }
        }
        for member in member_writes {
            let class = index.exact_write_class(probe, member.receiver);
            let key = if member.indexed {
                probe.proven_member_name(member.key).map(PropertyKey::Name)
            } else {
                probe.property_key(member.key)
            };
            index.installations.entry(class).or_default().insert(key);
        }
        index
    })
}

pub(super) fn may_install_static_field(probe: &FuncBuilder, member: NodeId) -> bool {
    let (Some(class), Some(key)) = (probe.enclosing_class(member), probe.member_key(member)) else {
        return true;
    };
    let installations = &write_index(probe).installations;
    let key = Some(key);
    [Some(class), None].into_iter().any(|receiver| {
        installations
            .get(&receiver)
            .is_some_and(|keys| keys.contains(&key) || keys.contains(&None))
    })
}

/// Declare a global holding a closure, with the initializer deferred to
/// `module#init` -- an arrow is code, never a constant to fold.
fn declare_a_closure_global(
    scope: &mut ModuleScope,
    probe: &mut FuncBuilder,
    name_node: NodeId,
    symbol: SymbolId,
    ty: HirType,
    initializer: Option<NodeId>,
) -> u32 {
    let global = u32::try_from(scope.globals.len()).unwrap_or(u32::MAX);
    let spelling = probe
        .node(name_node)
        .text
        .as_ref()
        .and_then(|text| text.as_utf8())
        .map(str::to_owned);
    scope.globals.push(crate::hir::Global {
        name: unshared_name(&scope.globals, spelling, global),
        ty: ty.clone(),
        initial: 0.0,
        exported: false,
        // A closure global always is: an arrow is code, never a constant.
        deferred: initializer.is_some(),
        origin: probe.origin(name_node),
        written: None,
        constant: false,
    });
    scope.variables.insert(symbol.0, global);
    scope.types.push(ty);
    if let Some(initializer) = initializer {
        scope.deferred.insert(symbol.0, initializer);
    }
    global
}

fn module_scope_probe<'a>(
    snapshot: &'a LoweringSnapshot<'a>,
    foreign: &'a crate::hir::runtime::ForeignTable,
    hierarchy: &'a Hierarchy,
    naming: &'a Naming,
) -> FuncBuilder<'a> {
    let mut probe = FuncBuilder::new(snapshot, foreign);
    probe.hierarchy = hierarchy;
    wire_naming(&mut probe, naming);
    probe
}

pub(super) fn collect_module_scope(
    snapshot: &LoweringSnapshot<'_>,
    foreign: &crate::hir::runtime::ForeignTable,
    closures: &[ClosureInfo],
    hierarchy: &Hierarchy,
    naming: &Naming,
) -> ModuleScope {
    let mut scope = ModuleScope::for_snapshot(snapshot);
    // With the hierarchy, and that is the whole of a silent wrong answer.
    //
    // This probe lays out every class a module-scope binding mentions, and its
    // layouts reach the program *first*, so they win the merge in
    // `collect_layouts`. Built with `Hierarchy::default()` it did not know that
    // `Request extends Body`, so `layout_of` skipped the "inherited fields
    // first, then this class's own" construction and produced the checker's
    // flattened order instead -- `bodyState` last where every function lowered
    // afterwards indexed it first.
    //
    // Identical field *sets* in two orders, and the merge keeps one and
    // discards the other without comparing them. So every accessor on `Request`
    // read one field late: `get method` returned `requestHeaders`. Three of the
    // four the Node lane found were caught by clang only because the neighbour
    // had a different type; `NtsObj_Request` has eight consecutive
    // `NtsString *` members, where the same defect compiles clean and returns
    // the wrong value.
    let mut probe = module_scope_probe(snapshot, foreign, hierarchy, naming);
    // **And with the written field order, for the same reason as the hierarchy.**
    // Without it this probe laid `interface R extends Required<Omit<O, …>> { … }`
    // out in the checker's own-members-first order while every function indexed
    // it in the order the program's literal writes -- so `url`'s
    // `inspectDefaultOptions` shipped `colors` true and `maxArrayLength` false on
    // every backend, and the reduction is invalid HIR.
    //
    // The comment above says a layout built without the hierarchy is a different
    // layout; this is the same sentence about a different input, and the site had
    // one of the two. `wire_naming`'s doc predicted exactly that: *a site that
    // copies two of the four has that same problem for the other two, and says
    // nothing about it.* So it takes all of them: an async generator held in a
    // module-scope variable was laid out here without the queue every function
    // gives it.

    scope.global_object = global_object(&probe);
    let mut exported_symbols = None;
    for (index, node) in snapshot.nodes.iter().enumerate() {
        if node.kind != NodeKind::Syntax(syntax::VARIABLE_DECLARATION) {
            continue;
        }
        let id = NodeId(u32::try_from(index).unwrap_or(u32::MAX));
        // The same storage decision capture discovery uses.
        if !probe.is_module_scope(id) {
            continue;
        }
        // **A loop head's variable is not a module binding**, and it got a
        // global that nothing ever wrote.
        //
        // `lower_for` binds the head variable as a **block parameter**,
        // whatever keyword declared it, so the global sat unwritten while a
        // closure in the body resolved the same name through module scope --
        // `reached_by_name` says a name with a global needs no capture -- and
        // emitted `global.get` against it. So
        //
        // ```js
        // let total = 0;
        // for (let i = 0; i < 3; i++) { const f = () => i; total += f(); }
        // ```
        //
        // answered **0** at module scope where node answers 3, and the
        // identical loop *inside a function* was always right: there the
        // collector never looked, so the ordinary capture path ran. Two
        // derivations of where `i` lives, agreeing everywhere except the one
        // place one of them had no business answering.
        //
        // A wrong answer that runs, found by a probe sweep against node.
        // `nts check` cannot see it -- its harness drives exported functions
        // and this is a statement -- and neither can the test262 census, which
        // ranks refusals and this compiled and returned a number.
        //
        // Lexicals in a loop body are excluded by that same decision: their
        // declarations execute per iteration and the body writes local storage.
        // `var` retains its module route; this does not change its head writes.

        let Some([Some(name), _, _, initializer]) = probe.child_slots::<4>(id) else {
            continue;
        };
        let disposition = match probe.kind_of(name) {
            Some(syntax::OBJECT_BINDING_PATTERN | syntax::ARRAY_BINDING_PATTERN) => {
                // A `for...of` or `for...in` head's pattern has no initializer
                // and stores each element: its names need their globals.
                if initializer.is_some() || in_a_loop_head(&probe, id) {
                    declare_a_destructured_module_binding(&mut scope, &mut probe, name)
                } else {
                    EvaluationDisposition::Static
                }
            }
            Some(syntax::IDENTIFIER) => plan_module_binding(
                &mut scope,
                &mut probe,
                closures,
                &mut exported_symbols,
                ModuleBinding {
                    id,
                    name,
                    initializer,
                },
            ),
            _ => EvaluationDisposition::Static,
        };
        scope.record_initializer(id, initializer, disposition);
    }
    // Keep the existing shared-slot rule for redeclarations. If any declaration
    // needs a runtime store, the other initializers of that slot do too.
    for (&declaration, disposition) in &mut scope.initializers {
        if matches!(disposition, EvaluationDisposition::Static)
            && let Some(symbol) = probe
                .name_node(declaration)
                .and_then(|name| probe.node(name).symbol)
            && scope.deferred.contains_key(&symbol.0)
            && let Some(&global) = scope.variables.get(&symbol.0)
        {
            *disposition = EvaluationDisposition::Deferred(InitializerTarget::Global(global));
        }
    }
    scope.class_records = super::class_evaluation::records(&probe, closures);
    collect_static_fields(snapshot, &mut probe, &mut scope);
    super::static_receivers::collect_slots(snapshot, &mut scope);
    add_initialized_flags(&probe, &mut scope);
    // What materializing the globals' types produced. Nothing else collects
    // from this walk, which is why they were missing.
    scope.layouts = probe.layouts.into_layouts();
    // Which modules run at startup and which only when `import()` reaches them,
    // and the globals each lazy one keeps: part of the scope, because every
    // builder reads it and a global must exist before a function names it.
    add_lazy_modules(snapshot, &mut scope);
    scope
}

#[derive(Clone, Copy)]
struct ModuleBinding {
    id: NodeId,
    name: NodeId,
    initializer: Option<NodeId>,
}

#[expect(clippy::too_many_lines, reason = "over 100 lines once formatted")]
fn plan_module_binding(
    scope: &mut ModuleScope,
    probe: &mut FuncBuilder<'_>,
    closures: &[ClosureInfo],
    exported_symbols: &mut Option<FxHashSet<SymbolId>>,
    binding: ModuleBinding,
) -> InitializerDisposition {
    let ModuleBinding {
        id,
        name: name_node,
        initializer,
    } = binding;
    let Some(symbol) = probe.node(name_node).symbol else {
        return EvaluationDisposition::Static;
    };
    let kind = probe
        .ancestor(id, syntax::VARIABLE_DECLARATION_LIST)
        .map_or(nts_semantic_schema::VariableKind::Var, |list| {
            nts_semantic_schema::VariableKind::from_flags(probe.node(list).flags)
        });
    // **A second declaration of one symbol is a store, not an initial
    // value.** `var` may be declared more than once at module scope, and
    // `Global.initial` is written once, before any statement runs -- so
    // folding a redeclaration's constant into it applied the value *before*
    // the statements between the two declarations, instead of at the
    // declaration's own position.
    //
    //   var x = 5;
    //   x = 99;
    //   var x = 5;   // node: 5.  ours, until this: 99
    //
    // Silently, on every backend, with no diagnostic: the second
    // declaration emitted no code at all. Found by running
    // `language/expressions/addition/S11.6.1_A2.4_T1.js`, which is a test
    // about `+` and never mentions redeclaration.
    let redeclared = scope.variables.contains_key(&symbol.0);

    // An erased global's initial value needs a *tag*, and `Global.initial`
    // is one `f64` with no room for one. So a constant initializer is not
    // taken as one here: the declaration is deferred to `module#init`,
    // where lowering erases it and the tag comes from the value's own
    // type. Folding it instead put `0` in the payload with the tag left at
    // `undefined`, and `typeof` then answered "undefined" for a global the
    // source initialised to a number -- which the differential caught
    // against node.
    let declared_erased = probe.type_of(name_node) == Some(HirType::Erased);
    let erased = declared_erased || probe.javascript_binding_storage(symbol.0).is_some();

    // `let x: number;` -- declared here, written later. There is nothing to
    // fold and nothing to defer, and the storage starts at the type's zero,
    // which is what `hir::fields` already does for a class field written in
    // its constructor: "zero, because that is what the allocator leaves".
    //
    // An *erased* one is refused, and now says which of the two it is. Its
    // initial value would have to be `undefined`, which is a tag, and there
    // is nowhere to put one -- so this is the representation talking rather
    // than a lowering nobody wrote yet.
    if initializer.is_none() && declared_erased {
        return scope.refuse_binding(symbol, no_initializer_for_an_erased_slot());
    }

    // An early read must see the slot before the initializer, and an early
    // write must be replaced by the initializer at its declaration.
    let accessed_early = kind == nts_semantic_schema::VariableKind::Var
        && probe.initialization.accessed_before_declaration(symbol.0);
    let constant = match initializer {
        Some(initializer) if !erased && !accessed_early => {
            probe.constant_value(initializer, &scope.constants)
        }
        _ => None,
    };
    // **A declared constant's type *is* its value.** `declare const MAX:
    // 512` has no initializer, so `constant` is `None` and `initial`
    // became `0` -- and `globals::analyze` seeds a non-exported numeric
    // global with `Facts::constant(initial)`, so every read folded to
    // zero. `Catalog.MAX` printed `0` where Java says `512`, on this
    // backend and on C, with no diagnostic on either.
    //
    // The value was always there: the checker resolves the annotation to
    // `TypeKind::Literal`, which is the one place a declaration can carry
    // one. Read here rather than special-cased later, so the global is
    // right for every pass and every backend at once.
    let declared = declared_literal(probe, name_node);
    let value = constant.or(declared).unwrap_or(0.0);
    // A null-only literal const is settled by its declaration. Inferring
    // storage from its uses can pick a `never` from an unreachable read.
    let literal_null = kind == nts_semantic_schema::VariableKind::Const
        && initializer.is_some_and(|initializer| {
            probe.kind_of(probe.through_parentheses(initializer)) == Some(syntax::NULL_KEYWORD)
        })
        && probe
            .snapshot
            .node_types
            .get(&name_node)
            .and_then(|declared| probe.snapshot.types.get(declared.0 as usize))
            .is_some_and(|ty| matches!(ty.kind, TypeKind::Null))
        && !redeclared
        && declared_once(probe, name_node)
        && !reassigned_anywhere(probe, name_node);
    // **`or_else(evolved_type)`, the way a local has always done it.**
    // `var x;` with no annotation has no type *at the declaration* -- the
    // checker fills it in from the assignments that follow, and every later
    // mention of the name carries what it settled on. `evolved_type` reads
    // one back, and the two sites in `lower_variable_statement` have asked
    // it from the beginning. This one asked `type_of` alone, so the same
    // declaration was an ordinary local inside a function and refused at
    // module scope:
    //
    //     var x;
    //     x = -1;
    //     x += -1;   // fine in a function, refused at module scope
    //
    // Two derivations of one question, and the narrower one was here. It is
    // 36 files of the 413 that reach lowering in the slice-1 test262
    // population -- and they rank under *two* headings, because the read
    // that follows the missing global refuses again as `reading a name
    // before it is bound`, which is the cascade rather than the cause.
    let Some(ty) = literal_null
        .then_some(HirType::Erased)
        .or_else(|| settled_global_type(probe, name_node, initializer.is_some()))
    else {
        // **Named, because a refusal that does not name its type cannot be
        // counted by kind.** That is `describe_node`'s whole reason for
        // existing, and this message predated it: 29 files of the slice-1
        // `test/language` population carry it, and opening them showed most
        // are `var x = new Boolean(true)` — the wrapper objects, which have
        // a ✗ row of their own and 26 more files under *a `X` of
        // unrepresentable type*. One cause, two messages, and only one of
        // them said so.
        return scope.refuse_binding(
            symbol,
            format!(
                "a module-scope variable of unrepresentable type ({})",
                probe.describe_node(name_node)
            ),
        );
    };
    // A declared string constant is its literal type's text, folded at
    // each read, and needs no global: nothing could give one a value to
    // start from.
    if kind == nts_semantic_schema::VariableKind::Const
        && initializer.is_none()
        && let Some(text) = declared_string_literal(probe, name_node)
    {
        scope.string_constants.insert(symbol.0, text);
        return EvaluationDisposition::Static;
    }
    // A string `const` initialized by a literal is that literal, as a number
    // `const` whose initializer folds is its number: each read is the
    // literal, behind the same readiness check (`check_initialized`), and the
    // read's length, width and data are the literal's. A published one keeps
    // its global for readers outside, written by `module#init`: published by
    // its own `export` or by an export list naming it (`export { X }`).
    if kind == nts_semantic_schema::VariableKind::Const
        && ty == HirType::Managed(crate::hir::ManagedType::String)
        && let Some(text) = initializer.and_then(|initializer| literal_text(probe, initializer))
    {
        scope.string_constants.insert(symbol.0, text);
        if !published_binding(probe, exported_symbols, id, symbol) {
            return EvaluationDisposition::Static;
        }
    }
    if settle_by_binding(
        probe,
        scope,
        (id, symbol),
        (kind, initializer.is_none() && declared.is_none(), &ty),
    ) {
        return scope.unsupported.get(&symbol.0).map_or_else(
            || EvaluationDisposition::Static,
            |reason| EvaluationDisposition::Unsupported(reason.clone()),
        );
    }
    // **Refused, because accepting it was worse.** Nothing in this compiler
    // had heard of `using`, so the declaration lowered as an ordinary
    // binding and `[Symbol.dispose]` was **never called** -- the program
    // compiled, ran, and silently did nothing at scope exit.
    //
    //     let disposed = 0;
    //     class R { [Symbol.dispose]() { disposed = 1; } }
    //     function f() { using r = new R(); }
    //     f();                    // node: disposed is 1.  this: 0
    //
    // `docs/records/notebooks/typescript-ledger.md` listed `using` among shapes "probed and passing",
    // which it is only if the probe stops at whether the program builds.
    if kind.disposes() {
        return scope.refuse_binding(
            symbol,
            "a `using` declaration, whose scope-exit disposal".to_owned(),
        );
    }
    // A `const` whose initializer folds is a value rather than storage: the
    // reader gets the number and nothing is allocated. One whose
    // initializer is code is storage like any other, written once by
    // `module#init`.
    //
    // Unless it is **published**, by its own `export` or by an export list
    // naming it, and then it needs both. A reader inside
    // this module still gets the number; a reader outside needs something
    // to name, and `publish_surface` publishes a *global* -- so folding an
    // exported constant away left nothing for the export table to point at
    // and the name was silently absent from the artifact.
    //
    // The asymmetry is what makes it a defect rather than a policy:
    // `export const a = 50` vanished and `export const b = 50 + 0` did not,
    // differing only in whether the value was written down or arrived at. A
    // backend declining to export values would decline both. `buffer`
    // published one of its fifteen exports and two of the missing fourteen
    // were this -- `kStringMaxLength` and `INSPECT_MAX_BYTES`, both read by
    // node's own tests.
    //
    // Both, not one: the constant keeps folding for every use this module
    // makes of it, and the global costs one static whose initial value is
    // the number and which nothing ever writes.
    if kind == nts_semantic_schema::VariableKind::Const && constant.is_some() {
        scope.constants.insert(symbol.0, value);
        if !published_binding(probe, exported_symbols, id, symbol) {
            return EvaluationDisposition::Static;
        }
    }
    // A `const` that asks whether the target provides a runtime helper is
    // that question wherever it is read (`ModuleScope::questions`), and
    // needs a global only to be published, as a folded constant does.
    if kind == nts_semantic_schema::VariableKind::Const
        && let Some(initializer) = initializer
        && probe.asks_what_is_provided(initializer)
    {
        scope.questions.insert(symbol.0, initializer);
        if !published_binding(probe, exported_symbols, id, symbol) {
            return EvaluationDisposition::Static;
        }
    }

    if let Some(ty) = closure_typed_global(probe, closures, kind, name_node, initializer) {
        let global = declare_a_closure_global(scope, probe, name_node, symbol, ty, initializer);
        return if initializer.is_some() {
            EvaluationDisposition::Deferred(InitializerTarget::Global(global))
        } else {
            EvaluationDisposition::Static
        };
    }

    if let Some(signature) = super::module_binding_types::late_callback_type(probe, id, name_node) {
        let ty = HirType::Managed(super::ManagedType::Object(signature));
        if let Err(error) = probe.materialize(name_node, &ty) {
            return EvaluationDisposition::Unsupported(error.message);
        }
        declare_a_closure_global(scope, probe, name_node, symbol, ty, None);
        return EvaluationDisposition::Static;
    }

    if let Err(reason) = storable(probe, name_node, &ty) {
        return scope.refuse_binding(symbol, reason);
    }
    // **A `const` with no initializer is ambient** -- TypeScript accepts
    // one nowhere else -- and so has no value: nothing assigns the global,
    // and a read would answer null. A native handle is made by a call or
    // named by a binding that knows how to (an Objective-C class); a
    // declaration alone names nothing. This was refused, by accident, as
    // a global having no storage for a handle, and a handle global made
    // the accident the only thing standing in front of a silent null.
    if let Some(reason) = ambient_handle(kind, initializer.is_some(), &ty) {
        return scope.refuse_binding(symbol, reason);
    }
    // The global records whether it receives a runtime write. The source
    // declaration carries the corresponding disposition at its own position.
    //
    // A declaration with no initializer needs no code — its storage is
    // already the type's zero. One whose value folds needs none either,
    // because the number is in `initial`. A *re*declaration always does,
    // since `initial` is written before any statement runs and cannot
    // express a value that arrives partway through the module.
    let needs_code = initializer.is_some() && (literal_null || constant.is_none() || redeclared);
    let global = declare_a_module_global(scope, probe, name_node, symbol, &ty, value, needs_code);
    if literal_null && let Some(&global) = scope.variables.get(&symbol.0) {
        // Export lists name a binding even when its declaration carries no
        // `export` modifier. A published module object may need its slot.
        scope.null_globals.insert(
            global,
            published_binding(probe, exported_symbols, id, symbol),
        );
    }
    if let Some(initializer) = initializer
        && needs_code
    {
        scope.deferred.insert(symbol.0, initializer);
        return EvaluationDisposition::Deferred(InitializerTarget::Global(global));
    }
    EvaluationDisposition::Static
}

/// Whether readers outside the module can name a binding: its declaration
/// carries `export`, or an export list names it (`export { X }`). The one rule
/// for every binding whose storage folds away when nothing outside reads it.
///
/// `exported_symbols` holds the export lists' symbols between questions; a
/// caller with one question passes `&mut None`.
pub(super) fn published_binding(
    probe: &FuncBuilder<'_>,
    exported_symbols: &mut Option<FxHashSet<SymbolId>>,
    declaration: NodeId,
    symbol: SymbolId,
) -> bool {
    declaration_is_exported(probe, declaration)
        || exported_symbols
            .get_or_insert_with(|| {
                probe
                    .snapshot
                    .modules
                    .iter()
                    .flat_map(|module| &module.exports)
                    .map(|(_, symbol)| probe.denoted_symbol(*symbol))
                    .collect()
            })
            .contains(&symbol)
}

/// Readiness storage is independent of value storage: a folded constant and a
/// class binding need a flag as surely as a mutable global does.
fn add_initialized_flags(probe: &FuncBuilder, scope: &mut ModuleScope) {
    let mut flagged: Vec<_> = probe.initialization.flagged().collect();
    flagged.sort_unstable_by_key(|(symbol, _)| *symbol);
    for (symbol, name) in flagged {
        let flag = add_flag(probe, scope, symbol, name, "initialized");
        scope.initialized.insert(symbol, flag);
    }
    add_assigned_flags(probe, scope);
}

/// The module bindings a read can find holding `undefined` before anything
/// stored them ([`Unassigned`]), each with an assigned flag where its slot
/// cannot tell that `undefined` apart.
fn add_assigned_flags(probe: &FuncBuilder, scope: &mut ModuleScope) {
    let mut unassigned: Vec<_> = probe
        .initialization
        .unassigned_bindings()
        .filter_map(|(symbol, name)| {
            let global = *scope.variables.get(&symbol)?;
            let flagged = probe.assignment_state(name, &scope.types[global as usize])?;
            Some((symbol, name, global, flagged))
        })
        .collect();
    if unassigned.is_empty() {
        return;
    }

    // Imports read the declaration's slot under their own symbols.
    let mut aliases = FxHashMap::<SymbolId, Vec<SymbolId>>::default();
    for (index, record) in (0..=u32::MAX).zip(&probe.snapshot.symbols) {
        if record.aliased.is_some() {
            let alias = SymbolId(index);
            aliases
                .entry(probe.denoted_symbol(alias))
                .or_default()
                .push(alias);
        }
    }

    unassigned.sort_unstable_by_key(|(symbol, ..)| *symbol);
    for (symbol, name, global, flagged) in unassigned {
        let aliases = aliases
            .get(&SymbolId(symbol))
            .map_or(&[][..], Vec::as_slice);
        if !probe.read_unassigned_anywhere(symbol, aliases) {
            continue;
        }
        let flag = flagged.then(|| add_flag(probe, scope, symbol, name, "assigned"));
        scope.unassigned.insert(global, Unassigned { flag });
    }
}

/// A boolean global beside the binding `symbol`, `false` until set.
fn add_flag(
    probe: &FuncBuilder,
    scope: &mut ModuleScope,
    symbol: u32,
    name: NodeId,
    what: &str,
) -> u32 {
    let flag = u32::try_from(scope.globals.len()).unwrap_or(u32::MAX);
    let spelling = probe
        .snapshot
        .symbols
        .get(symbol as usize)
        .map(|record| format!("{}#{what}", record.name));
    scope.globals.push(crate::hir::Global {
        name: unshared_name(&scope.globals, spelling, flag),
        ty: HirType::Bool,
        initial: 0.0,
        exported: false,
        deferred: false,
        origin: probe.origin(name),
        written: None,
        constant: false,
    });
    scope.types.push(HirType::Bool);
    flag
}

/// Whether the variable `name` declares may hold `null`, so that a null
/// pointer in its slot cannot also stand for the `undefined` it starts as. A
/// type that says nothing about it is answered yes.
pub(super) fn may_hold_null(probe: &FuncBuilder, name: NodeId) -> bool {
    let Some(&ty) = probe.snapshot.node_types.get(&name) else {
        return true;
    };
    let kind = |ty: nts_semantic_schema::TypeId| {
        probe
            .snapshot
            .types
            .get(ty.0 as usize)
            .map(|record| &record.kind)
    };
    let ty = probe.stated(ty);
    let members = match kind(ty) {
        Some(TypeKind::Union(members)) => members.as_slice(),
        _ => std::slice::from_ref(&ty),
    };
    members.iter().any(|member| {
        matches!(
            kind(*member),
            None | Some(TypeKind::Null | TypeKind::Any | TypeKind::Unknown | TypeKind::Evolving)
        )
    })
}

/// Whether `declaration` is the one a `for...of` or `for...in` head declares.
fn in_a_loop_head(probe: &FuncBuilder, declaration: NodeId) -> bool {
    probe
        .ancestor(declaration, syntax::VARIABLE_DECLARATION_LIST)
        .and_then(|list| probe.node(list).parent)
        .is_some_and(|owner| {
            matches!(
                probe.kind_of(owner),
                Some(syntax::FOR_OF_STATEMENT | syntax::FOR_IN_STATEMENT)
            )
        })
}

/// The property, binding and optional default of one binding element. The
/// checker's declaration identity distinguishes `{ a: b }` from `{ a = b }`.
pub(super) fn binding_element_parts(
    probe: &FuncBuilder,
    element: NodeId,
) -> Option<(NodeId, NodeId, Option<NodeId>)> {
    let parts: Vec<_> = probe
        .children(element)
        .into_iter()
        .filter(|at| probe.kind_of(*at) != Some(syntax::DOT_DOT_DOT_TOKEN))
        .collect();
    let binds = |at| {
        probe.declared_by(element, at)
            || matches!(
                probe.kind_of(at),
                Some(syntax::OBJECT_BINDING_PATTERN | syntax::ARRAY_BINDING_PATTERN)
            )
    };
    match parts.as_slice() {
        [only] => Some((*only, *only, None)),
        [first, second] if binds(*second) => Some((*first, *second, None)),
        [first, second] => Some((*first, *first, Some(*second))),
        [first, second, third] => Some((*first, *second, Some(*third))),
        _ => None,
    }
}

/// `const [a, b] = pair` at module scope: storage for every name the pattern
/// declares, and the declaration recorded so `module#init` destructures it.
///
/// This was refused, and the refusal read as though the *construct* were
/// unsupported: *a name from an enclosing scope*, because the collector
/// declared no global and the read then found no binding either. It is 37 files
/// of the slice-1 `test/language` population, every one of them a
/// `const`/`let`/`var` `dstr` test, and it works one scope in: inside a
/// function `bind_pattern` binds the names as ordinary locals.
///
/// **Every name or none.** A pattern that cannot be stored refuses all of its
/// names rather than some, because a half-bound pattern is a program where one
/// name holds a value and its neighbour silently holds zero — and the read that
/// would tell you is the one nobody wrote. `unsupported` is keyed by symbol and
/// reported where the name is read, so each gets its own entry.
///
/// The value always needs code: a destructured name's value comes from reads of
/// the initializer, never from a constant this could fold into `initial`.
fn declare_a_destructured_module_binding(
    scope: &mut ModuleScope,
    probe: &mut FuncBuilder,
    pattern: NodeId,
) -> InitializerDisposition {
    let mut names = Vec::new();
    probe.pattern_names(pattern, &mut names);

    // Resolved before anything is declared, so that a name this cannot store
    // refuses the whole pattern rather than leaving its neighbours holding a
    // zero nobody wrote.
    let mut storage = Vec::with_capacity(names.len());
    for name in names {
        let resolved = probe.node(name).symbol.and_then(|symbol| {
            probe
                .javascript_binding_storage(symbol.0)
                .or_else(|| probe.type_of(name))
                .or_else(|| probe.evolved_type(name))
                .filter(|ty| storable(probe, name, ty).is_ok())
                .map(|ty| (name, symbol, ty))
        });
        let Some(resolved) = resolved else {
            return refuse_the_whole_pattern(scope, probe, pattern);
        };
        storage.push(resolved);
    }
    // **A pattern that binds no names still evaluates**, and returning here for
    // want of storage meant it did not. `const [[] = init()] = []` declares
    // nothing, so `storage` is empty, so the declaration never joined
    // `destructured` -- and `lower_module_binding` then looked for a name it does
    // not have, found none, and skipped it. Its **initializer** was never lowered
    // and neither was the default, so `init()` was never called: 11 recorded
    // test262 language files, and `[[x] = init()]` one character over calls it.
    //
    // The language destructures for its effects as much as for its names:
    // `ArrayBindingPattern : [ ]` still performs `GetIterator` on the source, and a
    // nested element still evaluates its `Initializer` when the source has no
    // element there. `defaulted_array_element` already lowers exactly that -- a
    // source whose constant length is at or below the position takes the default and
    // only the default -- and nothing was reaching it.
    //
    // So the declaration is registered whatever its storage, and the loop below
    // declares as many globals as there are names, which may be none.
    for (name, symbol, ty) in storage {
        declare_a_module_global(scope, probe, name, symbol, &ty, 0.0, true);
    }
    EvaluationDisposition::Deferred(InitializerTarget::Destructure)
}

/// Refuse every name a pattern declares, under one reason.
///
/// **Every name or none.** A half-stored pattern is a program where one name
/// holds a value and its neighbour silently holds zero, and the read that would
/// tell you is the one nobody wrote. `unsupported` is keyed by symbol and
/// reported where a name is read, so each name needs its own entry for the
/// refusal to be reachable at all.
fn refuse_the_whole_pattern(
    scope: &mut ModuleScope,
    probe: &FuncBuilder,
    pattern: NodeId,
) -> InitializerDisposition {
    let reason = "a module-scope destructuring with a name of unrepresentable type";
    let mut names = Vec::new();
    probe.pattern_names(pattern, &mut names);
    for name in names {
        if let Some(symbol) = probe.node(name).symbol {
            scope.unsupported.insert(symbol.0, reason.to_owned());
        }
    }
    EvaluationDisposition::Unsupported(reason.to_owned())
}

/// How a `[key, value]` pair hands over its two halves.
///
/// Two representations, because a tuple has two: members that *differ* are an
/// object layout with named fields, members that *agree* are an array of two
/// slots -- storage that needs no names. Both are `[K, V]` to the checker, and
/// handling only the first is what made `new Map<number, number>([[1, 2]])`
/// refuse beside three string-keyed arms that passed.
pub(super) enum Pair {
    Fields(Layout),
    Slots(HirType),
}

fn declare_a_module_global(
    scope: &mut ModuleScope,
    probe: &FuncBuilder,
    name_node: NodeId,
    symbol: nts_semantic_schema::SymbolId,
    ty: &HirType,
    initial: f64,
    needs_code: bool,
) -> u32 {
    if let Some(existing) = scope.variables.get(&symbol.0).copied() {
        if needs_code {
            scope.globals[existing as usize].deferred = true;
        }
        return existing;
    }
    let global = u32::try_from(scope.globals.len()).unwrap_or(u32::MAX);
    let spelling = probe
        .node(name_node)
        .text
        .as_ref()
        .and_then(|text| text.as_utf8())
        .map(str::to_owned);
    scope.globals.push(crate::hir::Global {
        name: unshared_name(&scope.globals, spelling, global),
        ty: ty.clone(),
        initial,
        exported: false,
        deferred: needs_code,
        origin: probe.origin(name_node),
        written: probe.written_kind(name_node),
        constant: probe
            .syntactic_parent(name_node)
            .and_then(|declaration| probe.ancestor(declaration, syntax::VARIABLE_DECLARATION_LIST))
            .is_some_and(|list| {
                nts_semantic_schema::VariableKind::from_flags(probe.node(list).flags)
                    == nts_semantic_schema::VariableKind::Const
            }),
    });
    scope.variables.insert(symbol.0, global);
    scope.types.push(ty.clone());
    global
}

fn collect_static_fields(
    snapshot: &SemanticSnapshot,
    probe: &mut FuncBuilder,
    scope: &mut ModuleScope,
) {
    for (index, node) in snapshot.nodes.iter().enumerate() {
        if node.kind != NodeKind::Syntax(syntax::PROPERTY_DECLARATION)
            || !node
                .modifiers
                .contains(nts_semantic_schema::DeclarationModifiers::STATIC)
        {
            continue;
        }
        let id = NodeId(u32::try_from(index).unwrap_or(u32::MAX));
        if probe
            .enclosing_class(id)
            .is_some_and(|class| scope.class_records.contains_key(&class))
        {
            continue;
        }
        // `modifiers, name, ?/!, type, initializer`, which is the same slot
        // layout `initialize_fields` reads for an instance field.
        let Some([_, Some(name_node), _, _, initializer]) = probe.child_slots::<5>(id) else {
            continue;
        };
        let disposition = plan_static_field(scope, probe, id, name_node, initializer);
        scope.record_initializer(id, initializer, disposition);
    }
}

fn plan_static_field(
    scope: &mut ModuleScope,
    probe: &mut FuncBuilder<'_>,
    id: NodeId,
    name_node: NodeId,
    initializer: Option<NodeId>,
) -> InitializerDisposition {
    let Some(symbol) = probe.node(name_node).symbol else {
        return EvaluationDisposition::Unsupported(
            "a static field without a resolved binding".to_owned(),
        );
    };
    let Some(class) = probe.enclosing_class(id) else {
        return EvaluationDisposition::Static;
    };
    let Some(field) = probe.literal_name(name_node) else {
        return scope.refuse_binding(symbol, "a static field without named storage".to_owned());
    };
    // Class evaluation throws before it reaches any field in this case.
    if field == "prototype" {
        return EvaluationDisposition::Static;
    }
    let class_name = probe
        .children(class)
        .into_iter()
        .find(|child| probe.kind_of(*child) == Some(syntax::IDENTIFIER))
        .and_then(|child| {
            probe
                .node(child)
                .text
                .as_ref()
                .and_then(|text| text.as_utf8())
                .map(str::to_owned)
        });
    // **An anonymous class takes the same stand-in its own methods do.**
    //
    // This refused, on the grounds that "a `static` is addressed by name
    // from source -- `C.s` -- and a number here is a name no source can be
    // traced back to", while noting that a *method* does take the numbered
    // stand-in because nothing outside the program names it.
    //
    // The same is true of the field. This name reaches exactly one place:
    // the label on a `Global`, which nothing outside the compiled program
    // reads and which `unshared_name` below already disambiguates. `C.s` is
    // resolved by *symbol* -- `scope.variables.insert(symbol.0, global)` on
    // the last lines here -- so the spelling decides nothing, and a reader
    // of a dump gets `Type17.s` beside the `Type17` layout and the
    // `Type17#m` methods rather than a name that is absent from all three.
    //
    // `nominal_or_stand_in` is that one derivation, and `instance_type_of`
    // is what turns a class *expression*'s constructor type into the
    // instance type the layout and the methods are named for -- asking the
    // node's type directly would name the field after `#2` while the
    // methods beside it say `#7`.
    //
    // 7 files of the slice-1 `test/language` population, all `static #$`
    // and friends in a `var C = class { … }`.
    let class_name = class_name.unwrap_or_else(|| {
        instance_type_of(probe.snapshot, class).map_or_else(
            || "class".to_owned(),
            |ty| nominal_or_stand_in(probe.snapshot, ty),
        )
    });
    let Some(ty) = probe.type_of(name_node) else {
        return scope.refuse_binding(symbol, "a static field of unrepresentable type".to_owned());
    };
    if let Err(reason) = storable(probe, name_node, &ty) {
        return scope.refuse_binding(symbol, reason);
    }
    // The same rule module-scope constants follow: an erased slot has no
    // room for the `undefined` tag its zero would need, so a declaration
    // with no initializer is refused rather than started wrong.
    let erased = ty == HirType::Erased;
    if initializer.is_none() && erased {
        return scope.refuse_binding(
            symbol,
            "a static field with no initializer, whose type has no representation \
             for the `undefined` it starts as"
                .to_owned(),
        );
    }
    // A block or another field can read the property between definitions.
    // Each definition must write its value at its own position, even a literal.
    let constant = match initializer {
        Some(initializer)
            if !erased
                && declared_once(probe, name_node)
                && !probe.snapshot.static_receivers.defines_in_place(id) =>
        {
            probe.constant_value(initializer, &scope.constants)
        }
        _ => None,
    };
    // The same as a module-scope `declare const`: a static declared with a
    // literal type carries its value there and nowhere else. `nts bind`
    // renders a Java `static final int MAX = 512` as `static readonly MAX:
    // 512` for exactly this reason.
    let declared = declared_literal(probe, name_node);
    let deferred = initializer.filter(|_| constant.is_none());
    let global = if let Some(&global) = scope.variables.get(&symbol.0) {
        scope.globals[global as usize].deferred |= deferred.is_some();
        global
    } else {
        let global = u32::try_from(scope.globals.len()).unwrap_or(u32::MAX);
        scope.globals.push(crate::hir::Global {
            name: unshared_name(
                &scope.globals,
                Some(format!("{class_name}.{field}")),
                global,
            ),
            ty: ty.clone(),
            initial: constant.or(declared).unwrap_or(0.0),
            exported: false,
            deferred: deferred.is_some(),
            origin: probe.origin(name_node),
            written: probe.written_kind(name_node),
            constant: false,
        });
        scope.variables.insert(symbol.0, global);
        scope.types.push(ty);
        global
    };
    if let Some(initializer) = deferred {
        scope.deferred.insert(symbol.0, initializer);
        EvaluationDisposition::Deferred(InitializerTarget::Global(global))
    } else {
        EvaluationDisposition::Static
    }
}
