//! Plan the evaluation of modules that wait: the ones with a top-level `await`,
//! and the ones that import one.
//!
//! ECMAScript's async module evaluation (`InnerModuleEvaluation`,
//! `AsyncModuleExecutionFulfilled` and their neighbours) keeps, for each module
//! at run time, how many dependencies it still waits for and who waits for it.
//! The module graph is known here, so most of that is decided while compiling:
//!
//! ```text
//! which modules can wait       those that reach an awaiting one by static imports
//! when each starts at startup  a constant: its place in the evaluation order
//! whom each waits for          a constant list; `import()` decides only the order
//!                              in which the modules it alone reaches are visited
//! ```
//!
//! A program with no top-level `await` has no plan, and nothing here emits for
//! it. In one that has, a module no awaiting one is below is evaluated as
//! before. [`evaluation`] holds the functions the others get.
//!
//! # Components
//!
//! Modules that import each other settle together: the specification keeps one
//! promise, on the first of them visited (its `[[CycleRoot]]`), and an importer
//! outside waits for that one. So what settled, with what error, is kept once
//! per strongly connected component of the import graph.

use rustc_hash::FxHashMap;

use super::module_evaluation::{evaluation_order, module_roles_from};
use super::{
    FuncBuilder, HirType, LoweringSnapshot, ManagedType, ModuleRoles, NodeId, initialization,
    syntax,
};

pub(super) mod evaluation;

/// What the import graph says of a program in which some module awaits.
#[derive(Debug)]
pub(super) struct Graph {
    by_file: FxHashMap<nts_diagnostics::SourceId, usize>,
    /// By module: one of its own statements awaits.
    awaits: Vec<bool>,
    /// By module: it awaits, or statically reaches a module that does.
    reaches: Vec<bool>,
    /// By module: its component.
    component: Vec<usize>,
    /// By component: how many modules it has.
    members: Vec<usize>,
    /// The modules evaluated at startup that do not finish there: they await,
    /// or wait for one that does. In evaluation order.
    startup: Vec<usize>,
    /// By module evaluated at startup: its place in the evaluation order.
    position: Vec<usize>,
}

impl Graph {
    /// `None` where no module awaits, which is what makes the whole of this
    /// cost such a program nothing.
    pub(super) fn new(snapshot: &LoweringSnapshot<'_>) -> Option<Self> {
        let probe = FuncBuilder::probe(snapshot);
        let count = snapshot.modules.len();
        let by_file: FxHashMap<_, _> = snapshot
            .modules
            .iter()
            .enumerate()
            .map(|(at, module)| (module.file, at))
            .collect();
        let mut awaits = vec![false; count];
        for index in 0..snapshot.nodes.len() {
            let id = NodeId(u32::try_from(index).unwrap_or(u32::MAX));
            if awaits_here(&probe, id)
                && initialization::execution_owner(&probe, id).is_none()
                && let Some(&module) = by_file.get(&probe.location(id).file)
            {
                awaits[module] = true;
            }
        }
        if !awaits.contains(&true) {
            return None;
        }
        let edges: Vec<Vec<usize>> = snapshot
            .modules
            .iter()
            .map(|module| module.imports.iter().map(|to| to.0 as usize).collect())
            .collect();
        let component = crate::hir::strongly_connected(&edges);
        let mut members = vec![0; component.iter().max().map_or(0, |last| last + 1)];
        for of in &component {
            members[*of] += 1;
        }
        let mut importers: Vec<Vec<usize>> = vec![Vec::new(); count];
        for (at, imports) in edges.iter().enumerate() {
            for to in imports {
                importers[*to].push(at);
            }
        }
        let mut reaches = awaits.clone();
        let mut queue: Vec<usize> = (0..count).filter(|at| awaits[*at]).collect();
        while let Some(at) = queue.pop() {
            for &importer in &importers[at] {
                if !std::mem::replace(&mut reaches[importer], true) {
                    queue.push(importer);
                }
            }
        }

        let roles = module_roles_from(snapshot, snapshot.module_roots(), 0);
        let (order, _) = evaluation_order(snapshot, roles.by_import_only());
        let mut position = vec![usize::MAX; count];
        // The last member of a component to be evaluated is the first the walk
        // visited: the one whose promise stands for the component.
        let mut root = vec![usize::MAX; members.len()];
        for (rank, &at) in order.iter().enumerate() {
            position[at] = rank;
            root[component[at]] = at;
        }
        let mut waits = vec![false; count];
        let mut startup = Vec::new();
        for &at in &order {
            waits[at] = awaits[at]
                || edges[at].iter().any(|&to| {
                    if component[to] == component[at] {
                        position[to] < position[at] && waits[to]
                    } else {
                        waits[root[component[to]]]
                    }
                });
            if waits[at] {
                startup.push(at);
            }
        }
        Some(Self {
            by_file,
            awaits,
            reaches,
            component,
            members,
            startup,
            position,
        })
    }

    /// The module a source node is written in.
    pub(super) fn module_of(&self, probe: &FuncBuilder, at: NodeId) -> Option<usize> {
        self.by_file.get(&probe.location(at).file).copied()
    }

    /// Whether the module a statement is written in awaits, so that the
    /// statement runs in a body that can suspend.
    pub(super) fn suspends(&self, probe: &FuncBuilder, statement: NodeId) -> bool {
        self.module_of(probe, statement)
            .is_some_and(|module| self.awaits[module])
    }

    /// Whether other code can run while `module` is only partly evaluated and
    /// can name its bindings: it is in an import cycle that waits.
    pub(super) fn seen_unfinished(&self, module: usize) -> bool {
        self.reaches[module] && self.members[self.component[module]] > 1
    }

    /// Whether a module's statements run as a function that hands its importers
    /// the error it ended with, instead of ending the program.
    pub(super) fn hands_on_its_error(&self, module: usize) -> bool {
        self.startup.contains(&module)
            || (self.reaches[module] && self.position[module] == usize::MAX)
    }
}

/// An `await` the source writes: the expression, or a `for await`.
fn awaits_here(probe: &FuncBuilder, id: NodeId) -> bool {
    match probe.kind_of(id) {
        Some(syntax::AWAIT_EXPRESSION) => true,
        Some(syntax::FOR_OF_STATEMENT) => {
            super::for_each_parts(probe, id).is_some_and(|(awaiting, _)| awaiting)
        }
        _ => false,
    }
}

/// The statements of the module at `root`, where what they throw goes to the
/// modules that import it.
pub(super) fn rejecting_statements(probe: &FuncBuilder, root: NodeId) -> Vec<NodeId> {
    probe
        .snapshot
        .async_modules()
        .filter(|graph| {
            graph
                .module_of(probe, root)
                .is_some_and(|module| graph.hands_on_its_error(module))
        })
        .map(|_| {
            probe
                .children(root)
                .into_iter()
                .filter(|&at| super::module_root_runs(probe, at))
                .collect()
        })
        .unwrap_or_default()
}

/// What a module waits for before it runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Wait {
    /// A module of its own component, by index: that module itself.
    Module(usize),
    /// Any other: the whole of that module's component.
    Component(usize),
}

/// A module that can wait, and the globals its evaluation keeps.
#[derive(Clone, Debug)]
struct Waiting {
    awaits: bool,
    state: u32,
    /// Its place among the modules `import()` reached, taken when it is visited.
    /// `None` for one evaluated at startup, whose place is a constant.
    order: Option<u32>,
    /// What to say if the program ends with this module stopped at an `await`:
    /// see [`evaluation`]'s `#unsettled`. Only a startup module can hold the
    /// program's end back.
    stopped_at: Option<u32>,
    waits: Vec<Wait>,
}

/// A component's settlement.
#[derive(Clone, Debug)]
struct Component {
    outcome: u32,
    error: u32,
    root: Root,
    /// The promise an `import()` of a member awaits, made by the first that has
    /// to; `None` where nothing imports one.
    capability: Option<u32>,
    /// Startup's own: no other component waits for it, so its failure is the
    /// program's, and so is its never settling.
    ends_the_program: bool,
}

/// The member whose completion settles its component.
#[derive(Clone, Copy, Debug)]
enum Root {
    Known(usize),
    /// The first member `import()` visited, held as its index plus one.
    Visited(u32),
}

/// [`Graph`], with the globals the generated functions keep.
#[derive(Debug, Default)]
pub(super) struct Plan {
    /// By module: `Some` for each that can wait and has a function of its own.
    modules: Vec<Option<Waiting>>,
    /// By component: `Some` for each with a member that can wait.
    components: Vec<Option<Component>>,
    component: Vec<usize>,
    startup: Vec<usize>,
    /// The modules only `import()` reaches, among those that can wait.
    on_import: Vec<usize>,
    /// How many of [`Self::on_import`] have been visited.
    visited: Option<u32>,
}

impl Plan {
    /// Allocate what evaluation keeps, through `global(name, type, initial)`.
    pub(super) fn new(
        graph: &Graph,
        snapshot: &LoweringSnapshot<'_>,
        roles: &ModuleRoles,
        global: &mut dyn FnMut(usize, String, HirType, f64) -> u32,
    ) -> Self {
        let count = snapshot.modules.len();
        let on_import: Vec<usize> = (0..count)
            .filter(|&at| graph.reaches[at] && roles.by_import_only()[at])
            .collect();
        let own: Vec<usize> = graph.startup.iter().chain(&on_import).copied().collect();
        let mut plan = Self {
            modules: vec![None; count],
            components: vec![None; graph.members.len()],
            component: graph.component.clone(),
            startup: graph.startup.clone(),
            visited: on_import
                .first()
                .map(|&at| global(at, "module#visited".to_owned(), INT, 0.0)),
            on_import,
        };
        for &at in &own {
            let component = graph.component[at];
            let lazily = roles.by_import_only()[at];
            let initial = if lazily { 0.0 } else { f64::from(WAITING) };
            plan.modules[at] = Some(Waiting {
                awaits: graph.awaits[at],
                state: global(at, format!("module{at}#state"), INT, initial),
                order: lazily.then(|| global(at, format!("module{at}#order"), INT, 0.0)),
                stopped_at: (!lazily && graph.awaits[at]).then(|| {
                    let text = HirType::Managed(ManagedType::String);
                    global(at, format!("module{at}#stoppedAt"), text, 0.0)
                }),
                waits: graph.waits_of(snapshot, at, lazily),
            });
            // Of a startup component, the last member in the order wins.
            let root = if lazily && graph.members[component] > 1 {
                None
            } else {
                Some(Root::Known(at))
            };
            if let Some(settles) = &mut plan.components[component] {
                if let Some(root) = root {
                    settles.root = root;
                }
                continue;
            }
            let mut members = (0..count).filter(|&other| graph.component[other] == component);
            let imported = members
                .clone()
                .any(|other| roles.namespace[other].is_some());
            let depended = snapshot
                .modules
                .iter()
                .enumerate()
                .any(|(importer, module)| {
                    graph.component[importer] != component
                        && !roles.by_import_only()[importer]
                        && module
                            .imports
                            .iter()
                            .any(|to| graph.component[to.0 as usize] == component)
                });
            let named = members.next().unwrap_or(at);
            let promise = HirType::Managed(ManagedType::Promise(Box::new(HirType::Void)));
            plan.components[component] = Some(Component {
                outcome: global(at, format!("modules{named}#outcome"), INT, 0.0),
                error: global(at, format!("modules{named}#error"), HirType::Erased, 0.0),
                root: root.unwrap_or_else(|| {
                    Root::Visited(global(at, format!("modules{named}#root"), INT, 0.0))
                }),
                capability: imported
                    .then(|| global(at, format!("modules{named}#settled"), promise, 0.0)),
                ends_the_program: !lazily && !depended,
            });
        }
        plan
    }

    fn component_of(&self, module: usize) -> Option<&Component> {
        self.components[self.component[module]].as_ref()
    }

    /// Whether `import()` of `module` may have to wait for it.
    pub(super) fn holds(&self, module: usize) -> bool {
        self.component_of(module).is_some()
    }

    /// The modules startup evaluates that wait, in evaluation order.
    pub(super) fn at_startup(&self) -> &[usize] {
        &self.startup
    }

    /// Whether `module`'s own statements await.
    pub(super) fn awaits(&self, module: usize) -> bool {
        self.modules[module].as_ref().is_some_and(|it| it.awaits)
    }

    /// Whether `module#init` leaves `module`'s statements to their own function.
    pub(super) fn runs_apart(&self, module: usize) -> bool {
        self.modules[module].is_some()
    }
}

impl Graph {
    fn waits_of(&self, snapshot: &LoweringSnapshot<'_>, at: usize, lazily: bool) -> Vec<Wait> {
        let mut waits = Vec::new();
        for target in &snapshot.modules[at].imports {
            let to = target.0 as usize;
            if to == at || !self.reaches[to] {
                continue;
            }
            let wait = if self.component[to] != self.component[at] {
                Wait::Component(self.component[to])
            } else if lazily
                || (self.position[to] < self.position[at] && self.startup.contains(&to))
            {
                Wait::Module(to)
            } else {
                continue;
            };
            if !waits.contains(&wait) {
                waits.push(wait);
            }
        }
        waits
    }
}

const INT: HirType = HirType::Int {
    bits: 32,
    signed: true,
};

/// A module's states beside those every module `import()` reaches has
/// ([`super::module_evaluation`]): visited, and waiting for what it imports;
/// and stopped at an `await` of its own.
const WAITING: i32 = 4;
const RUNNING: i32 = 5;
