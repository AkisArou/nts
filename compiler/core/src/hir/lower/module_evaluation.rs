//! Plan module evaluation order and state, probe cut initializers, and lower their evaluation bodies.

use super::module_bindings::{EvaluationDisposition, InitializerTarget};
use super::module_cut_writes::{CutProbe, CutWrites};
use super::module_exports::ModuleRoots;
use super::{
    BinOp, Callee, Copy, Diagnostic, Exit, Func, FuncBuilder, Handler, HirType, LayoutCollector,
    Lowered, LoweringSnapshot, MODULE_INIT, ModuleScope, NO_FOREIGN, NodeId, OpKind, Origin,
    SemanticSnapshot, Shared, Terminator, TypeId, ValueId, binds_its_own_this, children_that_run,
    dead_zone_reads, declares_a_class, dynamic_import_target, imports_dynamically, initialization,
    is_declaration_file, rejects_its_options, spell, syntax,
};
use crate::hir::unset_bindings::Stale;
use rustc_hash::{FxHashMap, FxHashSet};

/// Whether a class declaration has a `static` field to initialize at evaluation.
///
/// **Asked of the node rather than the kind**, and only classes that answer yes
/// join the ordered statement list. A `static` field is storage written at class
/// definition time, which is a point among the other statements and observable
/// from any of them -- so a class that has one belongs there.
///
/// A class that has none does not, and the difference is not cosmetic: putting
/// every class in the list gives a file that had no module evaluation an empty
/// `module#init`, which is a new exported function in every such program.
/// `tests/programs/delete` declares two classes, no statics, and went from eight
/// exports to nine -- caught by a test asserting the count exactly, which is the
/// kind of assertion that earns its keep here.
///
/// A field with no initializer is storage at its zero and needs no statement,
/// the same rule `collect_module_scope` follows for `let x: number;`. A static
/// member named `prototype` does need one, initializer or not: defining the
/// class throws (`FuncBuilder::static_named_prototype`). So does a member whose
/// name the program computes, so the class is refused where it is evaluated
/// (`FuncBuilder::member_named_at_run_time`).
pub(super) fn runs_a_static_initializer(probe: &FuncBuilder, id: NodeId) -> bool {
    if !probe.kind_of(id).is_some_and(declares_a_class) {
        return false;
    }
    probe.children(id).into_iter().any(|member| {
        // **A `static { … }` block counts too, and did not.** `lower_static_fields`
        // has lowered one since the day static blocks stopped being ignored, but
        // this predicate decides whether the class joins the ordered statement
        // list at all -- so a class with a block and *no static field* answered
        // false, never reached that code, and the block did not run:
        //
        //     let seen = 0;
        //     class C { static { seen = 1; } }   // node: 1.  this: 0
        //
        // Silently, on every backend. The field version worked, which is what
        // hid it: `class C { static n = 0; static { C.n = 5 } }` answers 5,
        // because the *field* put the class in the list and the block came along.
        // A class whose only static member is a block is the case nothing
        // covered.
        probe.kind_of(member) == Some(syntax::CLASS_STATIC_BLOCK)
            || (probe.kind_of(member) == Some(syntax::PROPERTY_DECLARATION)
                && probe
                    .node(member)
                    .modifiers
                    .contains(nts_semantic_schema::DeclarationModifiers::STATIC)
                && matches!(probe.child_slots::<5>(member), Some([_, _, _, _, Some(_)])))
    }) || probe.static_named_prototype(id).is_some()
        || probe.member_named_at_run_time(id).is_some()
        || probe.children(id).into_iter().any(|member| {
            probe
                .computed_class_member_key(member)
                .is_some_and(|key| probe.sequenced_class_key(key).is_some())
        })
}

/// Every source-file child belongs to a lowering path. The syntax schema
/// carries numeric kinds, so an unfamiliar kind becomes an explicit cut.
enum ModuleRoot {
    Linked,
    Statement,
    Binding,
    Class,
    DefaultExport(NodeId),
    Namespace,
    Unclaimed,
}

fn module_root(probe: &FuncBuilder, id: NodeId) -> ModuleRoot {
    if probe.node(id).flags & syntax::NODE_FLAGS_AMBIENT != 0 {
        return ModuleRoot::Linked;
    }
    match probe.kind_of(id) {
        Some(syntax::IMPORT_DECLARATION) if probe.is_source_import(id) => ModuleRoot::Statement,
        Some(
            syntax::FUNCTION_DECLARATION
            | syntax::INTERFACE_DECLARATION
            | syntax::TYPE_ALIAS_DECLARATION
            | syntax::ENUM_DECLARATION
            | syntax::IMPORT_DECLARATION
            | syntax::EXPORT_DECLARATION
            | syntax::END_OF_FILE_TOKEN,
        ) => ModuleRoot::Linked,
        Some(syntax::VARIABLE_STATEMENT) => ModuleRoot::Binding,
        Some(syntax::CLASS_DECLARATION) => ModuleRoot::Class,
        Some(syntax::EXPORT_ASSIGNMENT) => match probe.child_slots::<3>(id) {
            Some([_, _, Some(value)])
                if probe.cannot_have_effects(probe.through_assertions(value)) =>
            {
                ModuleRoot::Linked
            }
            Some([_, _, Some(value)]) => ModuleRoot::DefaultExport(value),
            _ => ModuleRoot::Unclaimed,
        },
        Some(syntax::MODULE_DECLARATION) => ModuleRoot::Namespace,
        Some(
            syntax::BLOCK
            | syntax::IF_STATEMENT
            | syntax::WHILE_STATEMENT
            | syntax::DO_STATEMENT
            | syntax::SWITCH_STATEMENT
            | syntax::FOR_STATEMENT
            | syntax::FOR_OF_STATEMENT
            | syntax::EMPTY_STATEMENT
            | syntax::THROW_STATEMENT
            | syntax::EXPRESSION_STATEMENT
            | syntax::TRY_STATEMENT
            | syntax::FOR_IN_STATEMENT
            | syntax::LABELED_STATEMENT,
        ) => ModuleRoot::Statement,
        _ => ModuleRoot::Unclaimed,
    }
}

pub(super) fn module_root_runs(probe: &FuncBuilder, id: NodeId) -> bool {
    match module_root(probe, id) {
        ModuleRoot::Statement | ModuleRoot::Binding | ModuleRoot::DefaultExport(_) => true,
        ModuleRoot::Class => class_runs_at_module_scope(probe, id),
        ModuleRoot::Linked | ModuleRoot::Namespace | ModuleRoot::Unclaimed => false,
    }
}

fn namespace_has_unclaimed_code(probe: &FuncBuilder, namespace: NodeId) -> bool {
    let Some([_, _, Some(body)]) = probe.child_slots::<3>(namespace) else {
        return false;
    };
    if probe.kind_of(body) == Some(syntax::MODULE_DECLARATION) {
        return namespace_has_unclaimed_code(probe, body);
    }
    probe
        .children(body)
        .into_iter()
        .any(|child| match module_root(probe, child) {
            ModuleRoot::Linked | ModuleRoot::Class => false,
            ModuleRoot::Binding => probe
                .variable_declarations(child)
                .into_iter()
                .any(|decl| matches!(probe.child_slots::<4>(decl), Some([_, _, _, Some(_)]))),
            ModuleRoot::Namespace => namespace_has_unclaimed_code(probe, child),
            ModuleRoot::Statement | ModuleRoot::DefaultExport(_) | ModuleRoot::Unclaimed => true,
        })
}

fn class_runs_at_module_scope(probe: &FuncBuilder, class: NodeId) -> bool {
    runs_a_static_initializer(probe, class)
        || probe.evaluated_heritage(class).is_some()
        || probe.class_decorator(class).is_some()
}

/// Namespace bindings are flattened, but their evaluated classes still run
/// in source order among the other declarations.
fn classes_in_namespace(probe: &FuncBuilder, namespace: NodeId, into: &mut Vec<NodeId>) {
    if probe.node(namespace).flags & syntax::NODE_FLAGS_AMBIENT != 0 {
        return;
    }
    let Some([_, _, Some(body)]) = probe.child_slots::<3>(namespace) else {
        return;
    };
    if probe.kind_of(body) == Some(syntax::MODULE_DECLARATION) {
        classes_in_namespace(probe, body, into);
        return;
    }
    for statement in probe.children(body) {
        match module_root(probe, statement) {
            ModuleRoot::Namespace => classes_in_namespace(probe, statement, into),
            ModuleRoot::Class if class_runs_at_module_scope(probe, statement) => {
                into.push(statement);
            }
            ModuleRoot::Class
            | ModuleRoot::Binding
            | ModuleRoot::Linked
            | ModuleRoot::Statement
            | ModuleRoot::DefaultExport(_)
            | ModuleRoot::Unclaimed => {}
        }
    }
}

/// The eager modules' statements in evaluation order, for `module#init`; and
/// each lazy module's own, for its `#evaluate`.
type ModuleStatements = (
    Option<(NodeId, Vec<NodeId>)>,
    Vec<(usize, Vec<NodeId>)>,
    Vec<Diagnostic>,
);

/// Every top-level statement in the program, in the order they must run.
///
/// Within a file that is source order. *Across* files it is the module graph,
/// and the body below computes it: `evaluation_order` gives a post-order walk
/// of the import graph, cycles are evaluated rather than refused because ES
/// modules specify them and node runs them, and the statements are concatenated
/// in that order into one `module#init`.
///
/// This comment said the opposite -- "a program with top-level statements in
/// more than one file is refused rather than run in an order this guessed at"
/// -- describing a state the function below has not been in for some time.
/// `tests/programs/module-order` is four files with top-level statements in each,
/// written to pin the order against node, and it has been green throughout.
#[must_use]
pub(super) fn module_statements(
    snapshot: &LoweringSnapshot<'_>,
    roles: &ModuleRoles,
    initialization: &initialization::Analysis,
) -> ModuleStatements {
    let lazy = roles.by_import_only();
    let probe = FuncBuilder::probe(snapshot);
    let mut refusals = Vec::new();

    let mut per_module: Vec<Vec<NodeId>> = vec![Vec::new(); snapshot.modules.len()];
    for (at, module) in snapshot.modules.iter().enumerate() {
        // **A declaration file is never evaluated**, as TypeScript emits
        // nothing for one: `declare var document: Document` in lib.dom's
        // overlay is a statement in its syntax and none in its program, and
        // taking it for one gave every Chromium app an empty `module__init`,
        // which says the program has module state (`target.chromium()` puts
        // the overlay in every program).
        if is_declaration_file(snapshot, module) {
            continue;
        }
        for child in probe.children(module.root) {
            let statements = &mut per_module[at];
            match module_root(&probe, child) {
                ModuleRoot::Linked => {}
                ModuleRoot::Statement
                | ModuleRoot::Binding
                | ModuleRoot::DefaultExport(_)
                | ModuleRoot::Unclaimed => statements.push(child),
                ModuleRoot::Class => {
                    if class_runs_at_module_scope(&probe, child)
                        || initialization.guards_declaration(child)
                    {
                        statements.push(child);
                    }
                }
                ModuleRoot::Namespace => {
                    if namespace_has_unclaimed_code(&probe, child) {
                        refusals.push(
                            probe.unsupported(child, "a module declaration, which has code in it"),
                        );
                    }
                    classes_in_namespace(&probe, child, statements);
                }
            }
        }
    }

    let (order, cycles) = evaluation_order(snapshot, lazy);

    // Cycles are *evaluated*, not refused. ES modules specify them, node runs
    // them, and the post-order walk above already handles one the way
    // `InnerModuleEvaluation` does: a module still being visited is not
    // re-entered, so it keeps the position it already has.
    //
    // Nothing to collect from `cycles` itself: a cycle is evaluated rather than
    // refused, and the walk above already orders one the way
    // `InnerModuleEvaluation` does. What a cycle *does* enable is a read of a
    // binding whose module has not run, which is checked here rather than
    // there because the check needs the order and the cycle set does not.
    let _ = cycles;
    refusals.extend(dead_zone_reads(snapshot, roles, &order));

    // Concatenated in evaluation order rather than emitted per module: with a
    // read across a cycle refused above, what a program can observe of modules
    // that evaluate in one turn is the order of their statements -- and one
    // function in that order says exactly that. A module that waits leaves it
    // for a function of its own (`async_modules`).
    let mut statements = Vec::new();
    let mut anchor = None;
    for at in order {
        if per_module[at].is_empty() {
            continue;
        }
        if anchor.is_none() {
            anchor = Some(snapshot.modules[at].root);
        }
        statements.extend(per_module[at].iter().copied());
    }
    // A lazy module keeps its statements to itself: they run when `import()`
    // first reaches it, by its `#evaluate`, and not in the order above.
    let deferred = (0..snapshot.modules.len())
        .filter(|at| lazy.get(*at).copied().unwrap_or(false))
        .map(|at| (at, std::mem::take(&mut per_module[at])))
        .collect();
    (anchor.map(|file| (file, statements)), deferred, refusals)
}

/// Evaluation order, and any cycles found on the way.
///
/// # Cycles are evaluated, not refused
///
/// ES modules specify them and node runs them, so refusing them was wrong --
/// and far too coarse. `node:fs` had four and every one was harmless: the only
/// thing crossing them was a *function*, which is hoisted and callable before
/// its module has evaluated. Refusing cost that module its whole
/// initialization to guard against something it was not doing.
///
/// The one thing a cycle can do that this compiler must not accept is a read of
/// a module-scope binding whose module has not evaluated -- a temporal dead
/// zone, where node throws a `ReferenceError` and this would quietly answer the
/// binding's static initializer. [`dead_zone_reads`] is that check, and the
/// order computed here is what makes it decidable: the violation is a read
/// whose declaring module sits *later* in this list than the module doing the
/// reading.
///
/// Post-order over each module's imports in source order, which is what
/// `InnerModuleEvaluation` specifies: a module's dependencies evaluate before
/// it, each exactly once. Verified against node with a diamond -- `d, a, b,
/// main`, and `d, b, a, main` when the entry's two import lines are swapped, so
/// the *order* of a module's imports is observable and the graph stores them
/// ordered.
///
/// Rooted at the modules nothing imports, then at the selected cyclic entry,
/// then at every other module in index order. Starting at the entry gives
/// the same order within its cycle as Node.
///
/// Every other module is still a root afterwards, because the frontend does not
/// know the product: a library's surface is its exports and an executable's is
/// its entry, and that choice is made after lowering. The cost is that an
/// executable may evaluate a module nothing imports, which node would not; the
/// alternative is not evaluating a library's modules at all.
#[must_use]
/// Which modules are evaluated at startup, and which only when an `import()`
/// first reaches them.
#[derive(Clone, Debug, Default)]
pub(crate) struct ModuleRoles {
    /// By module index: reached only through `import()` -- and through the static
    /// imports of modules that are -- so evaluated by its own `#evaluate` the first
    /// time a dynamic import asks, and never by `module#init`.
    lazy: Vec<bool>,
    /// By module index: the namespace an `import()` naming it resolves with -- the
    /// checker's type for it, which is `Promise<namespace>`'s argument.
    pub(super) namespace: Vec<Option<TypeId>>,
    /// Every `import()` whose module the checker resolved and which can
    /// evaluate it -- not one that rejects its options first: the call, and
    /// the module it names, by index.
    imports: Vec<(NodeId, usize)>,
}

impl ModuleRoles {
    /// By module index: whether only an `import()` reaches it.
    pub(super) fn by_import_only(&self) -> &[bool] {
        &self.lazy
    }

    /// The modules an `import()` names, by index.
    pub(super) fn imported(&self) -> impl Iterator<Item = usize> + '_ {
        self.imports.iter().map(|&(_, module)| module)
    }

    /// The modules `module#init` evaluates, by index: every module no
    /// `import()` alone reaches.
    pub(crate) fn at_startup(&self) -> impl Iterator<Item = usize> + '_ {
        self.lazy
            .iter()
            .enumerate()
            .filter_map(|(at, lazy)| (!lazy).then_some(at))
    }

    /// Every resolved `import()` and the modules its first call evaluates, by
    /// index: the module it names, and what that one statically imports which
    /// startup has not already evaluated -- its own `#evaluate`'s order.
    pub(crate) fn on_import<'a>(
        &'a self,
        snapshot: &'a SemanticSnapshot,
    ) -> impl Iterator<Item = (NodeId, Vec<usize>)> + 'a {
        self.imports.iter().map(move |&(call, module)| {
            let mut evaluated = Vec::new();
            let mut seen = vec![false; self.lazy.len()];
            let mut queue = vec![module];
            while let Some(at) = queue.pop() {
                if seen[at] || !self.lazy[at] {
                    continue;
                }
                seen[at] = true;
                evaluated.push(at);
                queue.extend(
                    snapshot.modules[at]
                        .imports
                        .iter()
                        .map(|target| target.0 as usize),
                );
            }
            (call, evaluated)
        })
    }
}

/// The two globals a lazy module's evaluation keeps.
#[derive(Clone, Copy, Debug)]
pub(super) struct LazyModule {
    /// [`EVALUATING`], [`EVALUATED`] or [`FAILED`] once it has started; zero
    /// before.
    state: u32,
    /// What its evaluation threw, which every later `import()` of it rejects with:
    /// a module is evaluated once, and so fails once.
    pub(super) error: u32,
}

/// A lazy module's states, held in its [`LazyModule::state`] global.
pub(super) const EVALUATING: i128 = 1;

pub(super) const EVALUATED: i128 = 2;

pub(super) const FAILED: i128 = 3;

/// The roles of every module: see [`ModuleRoles`].
///
/// **A dynamic import is an edge `link_modules` does not record** -- the module
/// graph holds static imports and re-exports only -- so a module reached only by
/// `import()` used to look like one nothing imports: a *root*, evaluated first,
/// at startup. The edge comes from the checker's type for the call,
/// `Promise<namespace>`, whose namespace's symbol is the imported module's root
/// symbol: the key `link_modules` resolves a static import by, so the two edges
/// cannot disagree about which module a specifier names.
///
/// Eager is the static closure of the static roots -- modules no static import
/// and no `import()` names. Lazy is what an `import()` target reaches through
/// static imports and the eager set does not. A module in neither (a component
/// with nothing outside it) stays as it was: evaluated at startup.
///
/// Over the snapshot alone, so lowering and the feature walk that precedes it
/// (`features::ModuleEvaluation`) read one answer.
///
/// A provider project only contributes dynamic imports from its added syntax.
pub(crate) fn module_roles(snapshot: &SemanticSnapshot, first_node: usize) -> ModuleRoles {
    module_roles_from(snapshot, &ModuleRoots::new(snapshot), first_node)
}

pub(super) fn module_roles_from(
    snapshot: &SemanticSnapshot,
    roots: &ModuleRoots,
    first_node: usize,
) -> ModuleRoles {
    let count = snapshot.modules.len();
    let mut namespace: Vec<Option<TypeId>> = vec![None; count];
    let mut imports = Vec::new();
    for at in first_node..snapshot.nodes.len() {
        let call = NodeId(u32::try_from(at).unwrap_or(u32::MAX));
        if !imports_dynamically(snapshot, call) {
            continue;
        }
        if let Some((module, target)) = dynamic_import_target(snapshot, call) {
            namespace[module].get_or_insert(target);
            // An import that rejects its options never evaluates the module
            // it names: no evaluation edge, though the module keeps its role.
            if !rejects_its_options(snapshot, call) {
                imports.push((call, module));
            }
        }
    }
    let closure_from = |starts: Vec<usize>, stop: &[bool]| {
        let mut reached = vec![false; count];
        let mut queue = starts;
        while let Some(at) = queue.pop() {
            if reached[at] || stop.get(at).copied().unwrap_or(false) {
                continue;
            }
            reached[at] = true;
            queue.extend(
                snapshot.modules[at]
                    .imports
                    .iter()
                    .map(|target| target.0 as usize),
            );
        }
        reached
    };
    let eager = closure_from(
        roots
            .unimported()
            .filter(|&at| namespace[at].is_none())
            .chain(roots.cycle_entry())
            .collect(),
        &[],
    );
    let lazy = closure_from(
        (0..count).filter(|at| namespace[*at].is_some()).collect(),
        &eager,
    );
    ModuleRoles {
        lazy,
        namespace,
        imports,
    }
}

/// The name a lazy module's evaluation is emitted under. By index, because two
/// modules may share a file name and `#` cannot appear in a declared one.
pub(super) fn module_evaluate_name(at: usize) -> String {
    format!("module{at}#evaluate")
}

/// Whether a function is module evaluation: `module#init`, or a lazy module's
/// `#evaluate` ([`module_evaluate_name`]). The question a pass asks when it means
/// "the code that writes module-scope bindings", which since dynamic `import()`
/// is no longer one function. A module that awaits runs its statements in the
/// resumption its `#evaluate` was split into, each of them once as before.
#[must_use]
pub fn evaluates_module_scope(name: &str) -> bool {
    let name = crate::hir::suspend::resumed_function(name).unwrap_or(name);
    name == MODULE_INIT
        || name
            .strip_prefix("module")
            .and_then(|rest| rest.strip_suffix("#evaluate"))
            .is_some_and(|index| !index.is_empty() && index.bytes().all(|b| b.is_ascii_digit()))
}

/// The two globals of every lazy module, appended to the module scope: see
/// [`LazyModule`]; and those of the modules that wait, which are
/// [`async_modules::Plan`](super::async_modules::Plan)'s. At collection time, because every builder reads the scope and
/// a global has to exist before a function names it.
pub(super) fn add_lazy_modules(snapshot: &LoweringSnapshot<'_>, module: &mut ModuleScope) {
    let probe = FuncBuilder::probe(snapshot);
    module.roles = module_roles_from(snapshot, snapshot.module_roots(), 0);
    module.evaluated = vec![None; snapshot.modules.len()];
    let ModuleScope {
        roles,
        evaluated,
        globals,
        types,
        waiting,
        ..
    } = module;
    let mut global = |at: usize, name: String, ty: HirType, initial: f64| {
        let index = u32::try_from(globals.len()).unwrap_or(u32::MAX);
        globals.push(crate::hir::Global {
            name,
            ty: ty.clone(),
            initial,
            exported: false,
            deferred: false,
            origin: probe.origin(snapshot.modules[at].root),
            written: None,
            constant: false,
        });
        types.push(ty);
        index
    };
    if let Some(graph) = snapshot.async_modules() {
        let plan = super::async_modules::Plan::new(graph, snapshot, roles, &mut global);
        *waiting = Some(std::rc::Rc::new(plan));
    }
    for (at, lazy) in roles.lazy.iter().enumerate() {
        if !*lazy || waiting.as_ref().is_some_and(|plan| plan.runs_apart(at)) {
            continue;
        }
        let state = global(
            at,
            format!("module{at}#state"),
            HirType::Int {
                bits: 32,
                signed: true,
            },
            0.0,
        );
        let error = global(at, format!("module{at}#error"), HirType::Erased, 0.0);
        evaluated[at] = Some(LazyModule { state, error });
    }
}

pub(super) fn evaluation_order(
    snapshot: &LoweringSnapshot<'_>,
    lazy: &[bool],
) -> (Vec<usize>, Vec<Vec<usize>>) {
    #[derive(Clone, Copy, PartialEq)]
    enum Mark {
        Unseen,
        OnStack,
        Done,
    }
    // A lazy module is evaluated by its own `#evaluate`, not here: marked done
    // before the walk, so it is neither a root nor a step of anyone's order.
    let mut marks: Vec<Mark> = (0..snapshot.modules.len())
        .map(|at| {
            if lazy.get(at).copied().unwrap_or(false) {
                Mark::Done
            } else {
                Mark::Unseen
            }
        })
        .collect();
    let mut order = Vec::new();
    let mut cycles = Vec::new();
    let mut path: Vec<usize> = Vec::new();

    let entries = snapshot.module_roots();
    let roots = entries
        .unimported()
        .chain(entries.cycle_entry())
        .chain(0..snapshot.modules.len());

    // An explicit stack rather than recursion: a module graph is program input,
    // and a deep one must not decide how much C stack this compiler has.
    let mut work: Vec<(usize, usize)> = Vec::new();
    for root in roots {
        if marks[root] != Mark::Unseen {
            continue;
        }
        work.push((root, 0));
        marks[root] = Mark::OnStack;
        path.push(root);
        while let Some((at, next)) = work.pop() {
            let imports = &snapshot.modules[at].imports;
            if next < imports.len() {
                work.push((at, next + 1));
                let target = imports[next].0 as usize;
                match marks.get(target) {
                    Some(Mark::Unseen) => {
                        marks[target] = Mark::OnStack;
                        path.push(target);
                        work.push((target, 0));
                    }
                    // A back edge: the target is still being visited, so the
                    // path from it to here closes a loop.
                    Some(Mark::OnStack) => {
                        if let Some(from) = path.iter().position(|on| *on == target) {
                            cycles.push(path[from..].to_vec());
                        }
                    }
                    _ => {}
                }
                continue;
            }
            marks[at] = Mark::Done;
            path.pop();
            order.push(at);
        }
    }
    (order, cycles)
}

/// Startup positions for checking calls made during evaluation of a project
/// whose entry participates in its own import cycle.
pub(super) fn cyclic_startup_positions(snapshot: &LoweringSnapshot<'_>) -> Option<Vec<usize>> {
    let roots = snapshot.module_roots();
    roots.cycle_entry()?;
    let roles = module_roles_from(snapshot, roots, 0);
    let (order, _) = evaluation_order(snapshot, &roles.lazy);
    let mut positions = vec![usize::MAX; snapshot.modules.len()];
    for (position, module) in order.into_iter().enumerate() {
        positions[module] = position;
    }
    Some(positions)
}

/// The module initializer: every module-scope statement, in evaluation order,
/// as one function. Separate from `lower` because losing it has a consequence
/// worth stating at length, and because it is the one lowering that is about
/// the program rather than about a declaration in it.
/// Find the declarations whose initializer cannot lower, and record them on the
/// module so that reading one refuses.
///
/// All immutable planning is built once. This first walk adds only the
/// initializer refusal facts, before any body builder can borrow the context.
pub(super) fn mark_refused_initializers(
    snapshot: &LoweringSnapshot<'_>,
    shared: &mut Shared,
    lowered: &mut Lowered,
) -> rustc_hash::FxHashSet<u32> {
    let refused = refused_initializers(snapshot, shared, lowered);
    for symbol in &refused {
        shared.module.unsupported.entry(*symbol).or_insert_with(|| {
            "a module-scope variable whose initializer was refused above".to_owned()
        });
    }
    refused
}

/// Which module-scope declarations have an initializer that cannot lower.
///
/// A module-scope declaration whose initializer cannot lower has to be refused
/// *by itself*. It used to be, because it was never part of module evaluation;
/// now that it is, one unrepresentable declaration would take the whole
/// initializer with it -- every other module's evaluation included -- and `url`
/// has one, so this is not hypothetical. Trying it apart costs lowering these
/// expressions twice and buys a refusal that names the declaration rather than
/// the program.
///
/// Apart is also *equivalent*: a module-scope initializer reads globals and
/// constants, never a local, so it lowers the same alone as in sequence.
///
/// Asked *before* any function is lowered, which is the half that was missing.
/// The initializer was dropped and the variable kept, so every function that
/// read it was emitted against a global nothing had written -- a `let rendered:
/// string = String(source)` whose conversion is refused left `rendered` a null
/// pointer, and `rendered.length` was compiled and run. The refusal was
/// printed, the program was produced, and the harness called it agreed on
/// every case because every case had stopped.
fn refused_initializers(
    snapshot: &LoweringSnapshot<'_>,
    shared: &Shared,
    lowered: &mut Lowered,
) -> rustc_hash::FxHashSet<u32> {
    let mut refused = rustc_hash::FxHashSet::default();
    for (symbol, initializer) in &shared.module.deferred {
        let mut probe = shared.builder(
            snapshot,
            NO_FOREIGN.get_or_init(rustc_hash::FxHashMap::default),
            Copy::default(),
        );
        // **At the slot it is going to fill**, which is how `lower_module_binding`
        // lowers the very same node. A bare `lower_expression` is a second
        // derivation of "can this initializer lower", and the two disagreed: a
        // `var xs = []` whose global the assignments settled to `number[]` was
        // refused *here* -- an empty array literal in a position that does not
        // say what it holds -- and the symbol marked unsupported, so the real
        // lowering, which would have known, never ran. 26 files of the slice-1
        // `test/language` population sat behind that one missing expectation.
        //
        probe.enter_module_of(*initializer);
        let result = match shared.module.variables.get(symbol) {
            Some(&global) => probe.lower_module_binding_initializer(*initializer, global),
            None => probe.lower_expression(*initializer),
        };
        // A refused initializer is one evaluation skips: its binding keeps
        // its zero (`lower_module_binding`).
        if let Err(diagnostic) = result {
            lowered.cut_module_evaluation(diagnostic);
            refused.insert(*symbol);
        }
    }
    refused
}

pub(super) fn lower_module_initializer(
    layout_collector: &mut LayoutCollector,
    snapshot: &LoweringSnapshot<'_>,
    shared: &Shared,
    lowered: &mut Lowered,
    wanted: &mut std::collections::BTreeSet<usize>,
    refused: &rustc_hash::FxHashSet<u32>,
) {
    // Module-level statements. Nothing above walks them: the loop finds
    // declarations, and `total = bump(41)` is not one -- so it was dropped, and
    // the program compiled, ran, and answered as though the line were not
    // there. Lowered *after* the declarations so that a closure it allocates
    // joins the worklist below rather than missing it.
    let (initializer, mut deferred, refusals) = module_statements(
        snapshot,
        &shared.module.roles,
        &shared.naming.initialization,
    );
    #[cfg(debug_assertions)]
    verify_initializer_dispositions(
        snapshot,
        shared,
        initializer
            .iter()
            .flat_map(|(_, statements)| statements)
            .chain(deferred.iter().flat_map(|(_, statements)| statements))
            .copied(),
    );
    // A module-scope construct evaluation cannot run, or a read of a binding
    // before its module ran: each changes what evaluation runs.
    for refusal in refusals {
        lowered.cut_module_evaluation(refusal);
    }

    if let Some((file, mut statements)) = initializer {
        // And the same for whole statements, for the same reason at a larger
        // scale. One unsupported top-level statement used to cost the program
        // *every* top-level statement -- and it was not hypothetical either:
        // eighteen of the nineteen node profile modules lost all module
        // evaluation to a single `for...of` in `util/inspect`. When that one
        // was fixed the number stayed at eighteen, because the next
        // unsupported statement in the same file took over. It is a queue, and
        // one line of it darkens eighteen modules at a time.
        //
        // Statement-level granularity turns "this module is dark" into "this
        // line is dark", which is worth more than any individual lowering: it
        // is the difference between a diagnostic that names a construct and
        // one that names a program.
        //
        // Sound apart for the reason a declaration is: a module-scope
        // statement reads and writes *globals*, never a local of the
        // initializer, because a module-scope binding is a global. A block
        // that declares its own local also consumes it.
        take_what_waits(snapshot, shared, &mut statements, &mut deferred);
        let pending = drop_the_unlowerable(snapshot, shared, &mut statements, refused, lowered);

        let mut builder = shared.builder(
            snapshot,
            NO_FOREIGN.get_or_init(rustc_hash::FxHashMap::default),
            Copy::default(),
        );
        match builder.lower_module_init(file, &statements, refused, &pending) {
            Ok(func) => lowered.program.funcs.push(func),
            Err(diagnostic) => {
                // The consequence, said out loud. One refused statement loses
                // the *whole* initializer, and that does not stop the build:
                // the program is emitted, runs, and answers from static
                // initializers alone. A wrong answer with exit status 0.
                //
                // The refusal above names a construct; what a caller notices is
                // a number, so the two are worth separate sentences.
                //
                // Whether it should stop the build is a policy question about
                // what a refusal means -- `Severity::Error` is documented as
                // "the build cannot produce an artifact" and today does not --
                // and that is a decision about every refusal, not this one.
                let origin = diagnostic.primary;
                lowered.diagnostics.push(diagnostic);
                lowered.cut_module_evaluation(Diagnostic::error(
                "NTS1001",
                "module evaluation, which the refusal above loses in full and so will not run; \
                 the program still builds, and every module-scope value it would have computed \
                 stays at its static initializer"
                    .to_owned(),
                origin,
            ));
            }
        }
        builder.harvest(wanted, &mut lowered.arrivals);
        layout_collector.collect(&mut lowered.program, builder.layouts.into_layouts());
    }

    // Each lazy module's evaluation, and each waiting one's, as a function of
    // its own: see `FuncBuilder::lower_module_evaluate`. A refusal there is the module's, so
    // it is recorded under the module's name and a call to it is refused by the
    // usual cascade rather than calling a function that is not there.
    for (at, mut statements) in deferred {
        let pending = drop_the_unlowerable(snapshot, shared, &mut statements, refused, lowered);
        let mut builder = shared.builder(
            snapshot,
            NO_FOREIGN.get_or_init(rustc_hash::FxHashMap::default),
            Copy::default(),
        );
        match builder.lower_module_evaluate(at, &statements, refused, &pending) {
            Ok(func) => lowered.program.funcs.push(func),
            Err(diagnostic) => {
                lowered
                    .program
                    .uncompiled
                    .push(crate::hir::Uncompiled::refused(
                        module_evaluate_name(at),
                        diagnostic.message.clone(),
                    ));
                // The module's evaluation, lost whole.
                lowered.cut_module_evaluation(diagnostic);
            }
        }
        builder.harvest(wanted, &mut lowered.arrivals);
        layout_collector.collect(&mut lowered.program, builder.layouts.into_layouts());
    }
    super::async_modules::evaluation::lower_functions(
        layout_collector,
        snapshot,
        shared,
        lowered,
        wanted,
    );
}

/// Move the statements of the modules that wait out of `module#init`'s, each
/// module's to the function of its own it is evaluated by.
fn take_what_waits(
    snapshot: &LoweringSnapshot<'_>,
    shared: &Shared,
    statements: &mut Vec<NodeId>,
    deferred: &mut Vec<(usize, Vec<NodeId>)>,
) {
    let (Some(plan), Some(graph)) = (&shared.module.waiting, snapshot.async_modules()) else {
        return;
    };
    let probe = FuncBuilder::probe(snapshot);
    let mut apart: Vec<(usize, Vec<NodeId>)> = plan
        .at_startup()
        .iter()
        .map(|&at| (at, Vec::new()))
        .collect();
    statements.retain(|&statement| {
        let module = graph.module_of(&probe, statement);
        let own = apart.iter_mut().find(|(at, _)| Some(*at) == module);
        let stays = own.is_none();
        if let Some((_, own)) = own {
            own.push(statement);
        }
        stays
    });
    deferred.append(&mut apart);
}

#[cfg(debug_assertions)]
fn verify_initializer_dispositions(
    snapshot: &LoweringSnapshot<'_>,
    shared: &Shared,
    statements: impl Iterator<Item = NodeId>,
) {
    let probe = FuncBuilder::probe(snapshot);
    for statement in statements {
        let initialized: Vec<_> = match probe.kind_of(statement) {
            Some(syntax::VARIABLE_STATEMENT) => probe
                .variable_declarations(statement)
                .into_iter()
                .filter(|&declaration| {
                    matches!(
                        probe.child_slots::<4>(declaration),
                        Some([_, _, _, Some(_)])
                    )
                })
                .collect(),
            Some(syntax::CLASS_DECLARATION) => probe
                .children(statement)
                .into_iter()
                .filter(|&member| probe.static_field_initializer(member).is_some())
                .collect(),
            _ => continue,
        };
        for site in initialized {
            debug_assert!(
                shared.module.initializers.contains_key(&site),
                "initialized declaration has no evaluation disposition: {:?}",
                probe.location(site)
            );
        }
    }
}

/// Keep the module-scope statements that lower, and refuse the rest one by one.
///
/// Each statement is tried alone, and one that cannot lower is dropped and named
/// rather than taking every other statement of the program with it. Asked of the
/// eager modules' statements for `module#init` and of each lazy module's for its
/// `#evaluate`: one filter, so the two cannot keep different statements.
fn drop_the_unlowerable(
    snapshot: &LoweringSnapshot<'_>,
    shared: &Shared,
    statements: &mut Vec<NodeId>,
    refused: &rustc_hash::FxHashSet<u32>,
    lowered: &mut Lowered,
) -> FxHashMap<NodeId, StatementCut> {
    let mut pending = FxHashMap::default();
    statements.retain(|statement| {
        let mut probe = shared.builder(
            snapshot,
            NO_FOREIGN.get_or_init(rustc_hash::FxHashMap::default),
            Copy::default(),
        );
        probe.enter_module_of(*statement);
        let attempt = probe.lower_module_statement(*statement, refused);
        match attempt {
            Ok(()) => {
                let sites: Vec<_> = probe
                    .catch
                    .sites
                    .iter()
                    .filter(|(_, check)| check.is_some())
                    .map(|(value, _)| probe.values[value.0 as usize].origin.location)
                    .collect();
                if !sites.is_empty() {
                    pending.insert(
                        *statement,
                        probe.module_statement_cut(
                            shared,
                            *statement,
                            sites,
                            probe.module_cut_write_probe(shared, *statement, refused, lowered),
                        ),
                    );
                }
                true
            }
            Err(diagnostic) => {
                let writes = probe.module_cut_write_probe(shared, *statement, refused, lowered);
                probe
                    .module_statement_cut(shared, *statement, Vec::new(), writes)
                    .report(lowered, diagnostic, &[]);
                false
            }
        }
    });
    pending
}

/// A source statement and the module bindings that depend on its evaluation.
#[derive(Debug, Clone)]
pub(super) struct StatementCut {
    location: nts_diagnostics::Location,
    pub(super) evaluated_regions: Vec<nts_diagnostics::Location>,
    names: Vec<String>,
    assigned: Vec<u32>,
    raising_sites: Vec<nts_diagnostics::Location>,
    write_labels: Vec<nts_diagnostics::Label>,
}

impl StatementCut {
    pub(super) fn report(&self, lowered: &mut Lowered, diagnostic: Diagnostic, calls: &[String]) {
        for &global in &self.assigned {
            // The earliest skipped statement is where the binding goes stale. A
            // binding that evaluation lost some other way is stale throughout.
            let stale = lowered
                .stale_globals
                .entry(global)
                .or_insert_with(|| Stale {
                    reason: diagnostic.message.clone(),
                    from: Some(self.location),
                });
            if let Some(from) = stale.from
                && (from.file != self.location.file || self.location.span.start < from.span.start)
            {
                stale.from = (from.file == self.location.file).then_some(self.location);
            }
        }
        lowered.diagnostics.push(diagnostic);
        let reassigned: Vec<String> = self
            .assigned
            .iter()
            .filter_map(|global| lowered.program.globals.get(*global as usize))
            .map(|global| format!("`{}`", global.name))
            .filter(|name| !self.names.contains(name))
            .collect();
        let leaving = match (self.names.is_empty(), reassigned.is_empty()) {
            (true, true) => String::new(),
            (false, true) => format!(", leaving {} unwritten", self.names.join(", ")),
            (true, false) => format!(", leaving {} as it was", reassigned.join(", ")),
            (false, false) => format!(
                ", leaving {} unwritten and {} as it was",
                self.names.join(", "),
                reassigned.join(", ")
            ),
        };
        let calls = if calls.is_empty() {
            String::new()
        } else {
            format!(". The cut includes calls to `{}`.", calls.join("`, `"))
        };
        let mut cut = Diagnostic::error(
            "NTS1005",
            format!(
                "this statement, which module evaluation therefore skips{leaving}; the \
                 rest of the module's evaluation still runs, and every value this line \
                 would have computed keeps whatever it held before it{calls}"
            ),
            self.location,
        );
        cut.labels.clone_from(&self.write_labels);
        lowered.cut_module_evaluation(cut);
    }
}

/// The entry modules' exports, as `(emitted name, published name)`.
///
/// See [`super::Program::public_api`] for why a backend needs this and why
/// `Func::exported` cannot stand in for it.
///
/// "Entry" is `evaluation_order`'s rule -- a module with no incoming edge --
/// and it has to be, because it is the one this program already treats as the
/// thing node would run. Computed separately from that function rather than
/// returned by it: that one answers a question about *order* and this one
/// answers a question about *surface*, and they share only the edges.
///
/// The alias hop is what makes `export * from "./posix.ts"` work. The frontend
/// has already followed re-export chains to the end, so one `aliased` read
/// reaches the declaration however many files the name travelled through --
/// which is most of `runtime/node`, where a module's `main.ts` is usually a
/// list of re-exports and almost nothing is declared in the file that publishes
/// it. Without the hop this returns the entry's own declarations, which for
/// `path` is none of them.
/// The function declaration a `const` binding's initializer names, if it names
/// one.
///
/// `export const alias = impl.upper` and `export const upper = impl.upper` are
/// the same value under two names, and only the second used to reach the addon
/// -- because the emitted name was taken from the binding rather than from what
/// it was bound to, and one of the two happened to match.
pub(super) fn initializer_function(
    snapshot: &LoweringSnapshot<'_>,
    declaration: NodeId,
) -> Option<(NodeId, String)> {
    let probe = FuncBuilder::probe(snapshot);
    if probe.kind_of(declaration) != Some(syntax::VARIABLE_DECLARATION) {
        return None;
    }
    // The last child that is neither the name nor a type annotation, which is
    // how `collect_module_scope` finds an initializer -- by what it *is* rather
    // than by what it is not.
    let children = probe.children(declaration);
    let name = children.first().copied();
    let initializer = children.iter().rev().find(|child| {
        Some(**child) != name && !syntax::is_type_node(probe.kind_of(**child).unwrap_or_default())
    })?;
    // A call is not an alias for what it calls.
    //
    // `= f` and `= ns.f` bind the function; `= f()` binds its *result*, which is
    // an ordinary value however the callee is spelled. The two are told apart
    // here and nowhere else, because the fallback below asks the initializer's
    // last child for a symbol -- and a call with no arguments has exactly one
    // child, its callee, whose symbol is the function.
    //
    // `fs`'s `constants` is what found it: `export const O_CREAT = nts_fs_o_creat()`
    // resolved to `nts_fs_o_creat`, a native binding with no wrapper, so three
    // POSIX flags were reported as functions that failed to cross. They are
    // numbers.
    //
    // `NEW_EXPRESSION` for the same reason: `= new Thing()` binds an instance.
    if probe.invocation(*initializer).is_some() {
        return None;
    }
    // `impl.upper` is a property access and carries no symbol of its own -- the
    // member does. Asking the node and then its last child covers both `= f`
    // and `= ns.f` without asking which one this is.
    let symbol = probe.node(*initializer).symbol.or_else(|| {
        probe
            .children(*initializer)
            .last()
            .and_then(|member| probe.node(*member).symbol)
    })?;
    let record = snapshot.symbols.get(symbol.0 as usize)?;
    let record = record
        .aliased
        .and_then(|to| snapshot.symbols.get(to.0 as usize))
        .unwrap_or(record);
    // By what the symbol DECLARES rather than by its flags: an imported name
    // carries the import's flags and the declaration is what says it is a
    // function.
    // The name comes from the SYMBOL and the node from its declaration. A
    // `FUNCTION_DECLARATION` node carries no symbol of its own -- the name
    // identifier inside it does -- so reading one off the node returned the
    // binding's name and the whole resolution came out as a no-op.
    let name = record.name.public_name()?.to_owned();
    record
        .declarations
        .iter()
        .copied()
        .find(|at| probe.kind_of(*at) == Some(syntax::FUNCTION_DECLARATION))
        .map(|at| (at, name))
}

impl FuncBuilder<'_> {
    fn module_cut_write_probe(
        &self,
        shared: &Shared,
        statement: NodeId,
        refused: &FxHashSet<u32>,
        lowered: &Lowered,
    ) -> CutWrites {
        let mut probe = shared.builder(self.snapshot, self.foreign, Copy::default());
        probe.cut_probe = CutProbe::Collect;
        probe.enter_module_of(statement);
        if let Err(error) = probe.lower_module_statement(statement, refused) {
            return probe.opaque_module_cut_writes(shared, lowered, statement, &error);
        }
        probe.resolved_cut_writes(shared, lowered)
    }

    /// Member names are evaluated before the fields and blocks run. A key
    /// whose runtime value prevents lowering can still have effects.
    fn class_cut_roots(&self, class: NodeId, assigned: &mut Vec<u32>) -> Vec<NodeId> {
        let members = self.children(class);
        let mut roots: Vec<_> = self.evaluated_heritage(class).into_iter().collect();
        roots.extend(
            members
                .iter()
                .filter_map(|&member| self.computed_class_member_key(member)),
        );
        roots.extend(members.into_iter().filter_map(|member| {
            if self.kind_of(member) == Some(syntax::CLASS_STATIC_BLOCK) {
                return Some(member);
            }
            let initializer = self.static_field_initializer(member)?;
            match self.module.initializers.get(&member)? {
                EvaluationDisposition::Deferred(InitializerTarget::Global(global)) => {
                    assigned.push(*global);
                    Some(initializer)
                }
                EvaluationDisposition::Unsupported(_) => Some(initializer),
                EvaluationDisposition::Static
                | EvaluationDisposition::Deferred(InitializerTarget::Destructure) => None,
            }
        }));
        roots
    }

    fn cut_children(&self, at: NodeId, assigned: &mut Vec<u32>) -> Vec<NodeId> {
        if self.kind_of(at).is_some_and(declares_a_class) {
            return self.class_cut_roots(at, assigned);
        }
        // Creating a callable evaluates its computed name, if any. Its body
        // and parameter defaults belong to invocation.
        if self
            .kind_of(at)
            .is_some_and(|kind| kind == syntax::ARROW_FUNCTION || binds_its_own_this(kind))
            && !initialization::inline_executor(self, at)
        {
            return self
                .children(at)
                .into_iter()
                .filter(|&child| self.kind_of(child) == Some(syntax::COMPUTED_PROPERTY_NAME))
                .collect();
        }
        children_that_run(self, at)
    }

    /// A module's top-level statements, as one function.
    ///
    /// Module evaluation is itself a job (`docs/records/notebooks/async.md` §3), so what this
    /// function queues is drained at the checkpoint after it rather than
    /// interleaved with it -- which is why it is an ordinary function the
    /// embedder calls, and not something the runtime runs implicitly.
    /// One module-scope statement, as module evaluation runs it -- `module#init`'s
    /// and a lazy module's `#evaluate` alike.
    fn module_statement_cut(
        &self,
        shared: &Shared,
        statement: NodeId,
        raising_sites: Vec<nts_diagnostics::Location>,
        writes: CutWrites,
    ) -> StatementCut {
        let deferred = !raising_sites.is_empty();
        let mut assigned = Vec::new();
        let roots = if self.kind_of(statement) == Some(syntax::CLASS_DECLARATION) {
            self.class_cut_roots(statement, &mut assigned)
        } else {
            vec![statement]
        };
        // A pending check has lowered the whole statement, including any
        // declarations hoisted out of its nested blocks. An immediate error
        // uses the written destinations and the top-level declaration names,
        // even when the compiler could not allocate storage for them.
        let mut declarations = if deferred {
            Vec::new()
        } else {
            self.children(statement)
                .into_iter()
                .flat_map(|child| self.children(child))
                .collect()
        };
        if deferred {
            let mut evaluation: Vec<_> = roots.iter().rev().copied().collect();
            while let Some(at) = evaluation.pop() {
                if self.kind_of(at) == Some(syntax::VARIABLE_DECLARATION) {
                    declarations.push(at);
                }
                evaluation.extend(self.cut_children(at, &mut assigned).into_iter().rev());
            }
        }
        let write_labels = writes.include(shared, self, &mut assigned);
        let mut bindings = Vec::new();
        for at in declarations {
            if self.kind_of(at) == Some(syntax::VARIABLE_DECLARATION)
                && let Some(name) = self.children(at).first().copied()
            {
                let first = bindings.len();
                match self.kind_of(name) {
                    Some(syntax::OBJECT_BINDING_PATTERN | syntax::ARRAY_BINDING_PATTERN) => {
                        self.pattern_names(name, &mut bindings);
                    }
                    Some(syntax::IDENTIFIER) => bindings.push(name),
                    _ => {}
                }
                // A failed declaration may replace a value the same global
                // already held. The existence of that earlier store is not
                // evidence that this declaration's readers are still valid.
                if matches!(
                    self.module.initializers.get(&at),
                    Some(EvaluationDisposition::Deferred(_))
                ) && !deferred
                {
                    assigned.extend(bindings[first..].iter().filter_map(|&binding| {
                        let symbol = self.node(binding).symbol?;
                        self.module.variables.get(&symbol.0).copied()
                    }));
                }
            }
        }
        let mut names = Vec::new();
        for name in bindings {
            if deferred {
                let Some(global) = self
                    .node(name)
                    .symbol
                    .and_then(|symbol| self.module.variables.get(&symbol.0))
                else {
                    continue;
                };
                assigned.push(*global);
            }
            if let Some(text) = self
                .node(name)
                .text
                .as_ref()
                .and_then(|text| text.as_utf8())
            {
                names.push(format!("`{text}`"));
            }
        }
        let mut seen = FxHashSet::default();
        assigned.retain(|global| seen.insert(*global));
        StatementCut {
            location: self.location(statement),
            evaluated_regions: roots.into_iter().map(|root| self.location(root)).collect(),
            names,
            assigned,
            raising_sites,
            write_labels,
        }
    }

    /// Keep the bypass of a guarded source statement until its raising checks
    /// settle, and of a linked provider's constant until its readers are known. The incoming block still belongs to the previous statement.
    pub(super) fn lower_owned_module_statement(
        &mut self,
        statement: NodeId,
        refused: &rustc_hash::FxHashSet<u32>,
        pending: &FxHashMap<NodeId, StatementCut>,
    ) -> Result<(), Diagnostic> {
        let cut = pending.get(&statement);
        if cut.is_none() && !self.is_unobserved_constant(statement) {
            return self.lower_module_statement(statement, refused);
        }
        let entry = self.new_block();
        self.terminate(Terminator::Jump {
            target: entry,
            args: Vec::new(),
        });
        self.switch_to(entry);
        let first = self.values.len();
        self.lower_module_statement(statement, refused)?;
        let continuation = self.new_block();
        self.terminate(Terminator::Jump {
            target: continuation,
            args: Vec::new(),
        });
        self.switch_to(continuation);
        let values = first..self.values.len();
        match cut {
            Some(cut) => {
                self.catch
                    .module_statements
                    .push(super::catch_calls::ModuleStatement {
                        entry,
                        continuation,
                        values,
                        cut: cut.clone(),
                    });
            }
            None => {
                self.catch
                    .unobserved_constants
                    .push(crate::hir::linked_sources::Constant {
                        entry,
                        continuation,
                        values,
                    });
            }
        }
        Ok(())
    }

    fn lower_module_statement(
        &mut self,
        statement: NodeId,
        refused: &rustc_hash::FxHashSet<u32>,
    ) -> Result<(), Diagnostic> {
        match module_root(self, statement) {
            ModuleRoot::Binding => self.lower_module_binding(statement, refused),
            ModuleRoot::DefaultExport(value) => self.lower_for_its_effects(value),
            ModuleRoot::Class => {
                self.lower_module_heritage(statement)?;
                self.lower_static_fields(statement)?;
                if !self.is_terminated()
                    && let Some(symbol) = self
                        .children(statement)
                        .into_iter()
                        .find(|at| self.kind_of(*at) == Some(syntax::IDENTIFIER))
                        .and_then(|name| self.node(name).symbol)
                {
                    self.mark_initialized(statement, symbol.0);
                }
                Ok(())
            }
            ModuleRoot::Statement => self.lower_statement(statement),
            ModuleRoot::Unclaimed => {
                let name = self.kind_of(statement).map_or_else(
                    || "a module-scope construct".to_owned(),
                    |kind| spell(kind, "a module-scope construct"),
                );
                Err(self.unsupported(statement, &format!("{name} at module scope")))
            }
            ModuleRoot::Linked | ModuleRoot::Namespace => {
                unreachable!("only scheduled source statements are lowered here")
            }
        }
    }

    /// A module's evaluation where it is a function of its own:
    /// `module{at}#evaluate`, answering whether it succeeded, or the promise of
    /// it where the module awaits.
    ///
    /// Of a lazy module nothing below which waits:
    ///
    /// ```text
    /// state != 0      -> answer state != FAILED      already run, or running (a cycle)
    /// state = EVALUATING
    /// each lazy static import, in order: if !its #evaluate() -> take its error, FAILED, false
    /// the statements, in a handler: a throw -> error = thrown, FAILED, false
    /// state = EVALUATED, true
    /// ```
    ///
    /// A module that waits is only its statements here: what it imports has
    /// settled before it is called ([`super::async_modules`]).
    ///
    /// **An answer rather than a raise**, because its callers are made by this
    /// compiler -- `import()`'s job and another lazy module's `#evaluate` -- and a
    /// raise reaches a caller only through a raising copy, which the copies'
    /// census makes from what a `try` written in the source reaches. The error
    /// lives in the module's own global, which is also what makes every later
    /// `import()` reject with the same one: a module is evaluated once, and so
    /// fails once.
    ///
    /// A call in a statement that can throw is carried to the handler where a
    /// raising copy of it exists, as `lower_try` carries one, and refused by name
    /// where none does -- an evaluation that ended the program on a throw node
    /// turns into a rejection would be a wrong answer, not a gap.
    fn lower_module_evaluate(
        &mut self,
        at: usize,
        statements: &[NodeId],
        refused: &rustc_hash::FxHashSet<u32>,
        pending: &FxHashMap<NodeId, StatementCut>,
    ) -> Result<Func, Diagnostic> {
        let root = self.snapshot.modules[at].root;
        let origin = self.origin(root);
        let waiting = self.module.waiting.clone();
        let waiting = waiting.as_deref().filter(|plan| plan.runs_apart(at));
        let lazy = self.module.evaluated.get(at).copied().flatten();
        // An error startup's own module ends with is the program's end, unless
        // an `import()` names it: a call that cannot carry one ends the program
        // itself, as it does in an `async` function.
        let must_carry = waiting.is_none_or(|plan| !plan.at_startup().contains(&at));
        self.carry_the_statements_throws(statements, pending, must_carry)?;
        if let Some(plan) = waiting.filter(|plan| plan.awaits(at)) {
            return self.lower_awaiting_module(plan, at, statements, refused, pending);
        }
        if waiting.is_none() {
            let Some(lazy) = lazy else {
                return Err(
                    self.unsupported(root, "a lazily evaluated module with no evaluation state")
                );
            };
            self.evaluate_once(at, lazy, &origin);
        }

        let entry = self.bindings.clone();
        let frame = self.handled_statements(statements, refused, pending)?;
        if !self.is_terminated() {
            if let Some(lazy) = lazy {
                self.set_module_state(lazy, EVALUATED, &origin);
            }
            let yes = self.push(OpKind::ConstBool(true), HirType::Bool, origin.clone());
            self.terminate(Terminator::Return(Some(yes)));
        }
        if let Some(caught) = frame.block {
            let thrown = self.open_handler(caught, &frame, &entry, &origin);
            self.switch_to(caught);
            match (waiting, lazy) {
                (Some(plan), _) => self.fail_waiting_module(plan, at, thrown, &origin),
                (None, Some(lazy)) => self.fail_module_evaluation(lazy, thrown, &origin),
                (None, None) => unreachable!("one of the two keeps this module's error"),
            }
        }
        Ok(self.finish(
            module_evaluate_name(at),
            Vec::new(),
            HirType::Bool,
            origin,
            false,
        ))
    }

    /// A module's statements, with a handler: a `throw` in one -- or in a call
    /// that can carry it, or a rejected `await` -- ends the evaluation with that
    /// error, not the program.
    pub(super) fn handled_statements(
        &mut self,
        statements: &[NodeId],
        refused: &rustc_hash::FxHashSet<u32>,
        pending: &FxHashMap<NodeId, StatementCut>,
    ) -> Result<Handler, Diagnostic> {
        self.exits.push(Exit::Handler(Handler::empty()));
        let mut lowered = Ok(());
        for statement in statements {
            if self.is_terminated() {
                break;
            }
            lowered = self.lower_owned_module_statement(*statement, refused, pending);
            if lowered.is_err() {
                break;
            }
        }
        let Some(Exit::Handler(frame)) = self.exits.pop() else {
            unreachable!("pushed immediately above")
        };
        lowered.map(|()| frame)
    }

    /// Take the raising copy of every call in `statements` that has one, so its
    /// throw ends the module's evaluation; and refuse a call that has none,
    /// where `must_carry`.
    fn carry_the_statements_throws(
        &mut self,
        statements: &[NodeId],
        pending: &FxHashMap<NodeId, StatementCut>,
        must_carry: bool,
    ) -> Result<(), Diagnostic> {
        self.catch.module_raising_sites.extend(
            pending
                .values()
                .flat_map(|cut| cut.raising_sites.iter().copied()),
        );
        if must_carry {
            let mut handled = Vec::new();
            for statement in statements {
                if let Some((call, why)) = self.call_within(*statement, &mut handled) {
                    return Err(self.unsupported(
                        call,
                        &format!(
                            "a call in a dynamically imported module's evaluation whose `throw` would not reach the \
                             rejection: {why}"
                        ),
                    ));
                }
            }
            self.raising_calls.extend(handled);
        } else {
            self.carry_the_throws_of(statements);
        }
        self.catch.module_raising_sites.clear();
        Ok(())
    }

    /// The head of a lazy module's `#evaluate`: answer at once where it has run,
    /// and evaluate its lazy static imports first where it has not.
    fn evaluate_once(&mut self, at: usize, lazy: LazyModule, origin: &Origin) {
        let int = HirType::Int {
            bits: 32,
            signed: true,
        };
        let constant = |builder: &mut Self, value: i128| {
            builder.push(OpKind::ConstInt(value), int.clone(), origin.clone())
        };
        let state = self.push(OpKind::GlobalGet(lazy.state), int.clone(), origin.clone());
        let zero = constant(self, 0);
        let fresh = self.compare(BinOp::Eq, state, zero, origin);
        let (run, settled) = self.split_on(fresh);
        self.switch_to(settled);
        let failed = constant(self, FAILED);
        let succeeded = self.compare(BinOp::Ne, state, failed, origin);
        self.terminate(Terminator::Return(Some(succeeded)));

        self.switch_to(run);
        self.set_module_state(lazy, EVALUATING, origin);
        // In the order it writes them -- which is the order `evaluation_order`
        // gives an eager module's.
        let imports: Vec<usize> = self.snapshot.modules[at]
            .imports
            .iter()
            .map(|target| target.0 as usize)
            .collect();
        for dependency in imports {
            let Some(depended) = self.module.evaluated.get(dependency).copied().flatten() else {
                // Eager: it ran at startup, before anything could import this.
                continue;
            };
            let ok = self.push(
                OpKind::Call {
                    callee: Callee::Direct(module_evaluate_name(dependency)),
                    args: Vec::new(),
                    frame: None,
                },
                HirType::Bool,
                origin.clone(),
            );
            let (next, inherited) = self.split_on(ok);
            self.switch_to(inherited);
            let thrown = self.push(
                OpKind::GlobalGet(depended.error),
                HirType::Erased,
                origin.clone(),
            );
            self.fail_module_evaluation(lazy, thrown, origin);
            self.switch_to(next);
        }
    }

    fn set_module_state(&mut self, lazy: LazyModule, state: i128, origin: &Origin) {
        let value = self.push(
            OpKind::ConstInt(state),
            HirType::Int {
                bits: 32,
                signed: true,
            },
            origin.clone(),
        );
        self.push(
            OpKind::GlobalSet {
                global: lazy.state,
                value,
            },
            HirType::Void,
            origin.clone(),
        );
    }

    /// Record a lazy module's evaluation as failed with `thrown`, and answer
    /// `false` from its `#evaluate`.
    fn fail_module_evaluation(&mut self, lazy: LazyModule, thrown: ValueId, origin: &Origin) {
        self.push(
            OpKind::GlobalSet {
                global: lazy.error,
                value: thrown,
            },
            HirType::Void,
            origin.clone(),
        );
        self.set_module_state(lazy, FAILED, origin);
        let no = self.push(OpKind::ConstBool(false), HirType::Bool, origin.clone());
        self.terminate(Terminator::Return(Some(no)));
    }

    fn lower_module_init(
        &mut self,
        file: NodeId,
        statements: &[NodeId],
        refused: &rustc_hash::FxHashSet<u32>,
        pending: &FxHashMap<NodeId, StatementCut>,
    ) -> Result<Func, Diagnostic> {
        let origin = self.origin(file);
        let waiting = self.module.waiting.clone();
        let starts = match (&waiting, self.snapshot.async_modules()) {
            (Some(plan), Some(graph)) => plan.starts(graph, self, statements),
            _ => Vec::new(),
        };
        let mut starts = starts.into_iter().peekable();
        for (index, statement) in statements.iter().enumerate() {
            while let Some((_, at)) = starts.next_if(|(before, _)| *before == index) {
                self.start_module(at, &origin);
            }
            self.lower_owned_module_statement(*statement, refused, pending)?;
        }
        for (_, at) in starts {
            self.start_module(at, &origin);
        }
        self.terminate(Terminator::Return(None));
        Ok(self.finish(
            MODULE_INIT.to_owned(),
            Vec::new(),
            HirType::Void,
            origin,
            true,
        ))
    }
}
