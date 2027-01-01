//! Dropping functions nothing can call.
//!
//! # The roots depend on the product
//!
//! An executable and a shared library are different products, and they have
//! different public surfaces — so "what can be called from outside" is a
//! different question for each, and using one answer for both is either
//! unsound or wasteful.
//!
//! - An **executable** has no outside. Nothing but its entry point can be
//!   called, and a module's `export` means only "visible to another module of
//!   this program". Exports are *not* roots.
//! - A **library** can have any of its exports called by a caller this
//!   compilation cannot see. Every export is a root.
//! - A library with a **declared surface** narrows that. This is what the
//!   `exports: [...]` list in `nts.config.ts` is for: naming fewer than the
//!   source exports shrinks the ABI *and* the binary, which is the only reason
//!   declaring them is worth the trouble.
//!
//! Treating every export as a root regardless is the safe default and a poor
//! one for an executable — it keeps every exported function of every module,
//! whether the program can reach it or not.
//!
//! # Why this is exact rather than heuristic
//!
//! A JavaScript bundler tree-shaking has to guess whether importing a module
//! has side effects. This walks a call graph the checker already resolved, so
//! the root set is exact.
//!
//! # Why here and not left to the linker
//!
//! The linker does drop unreferenced functions, given `-ffunction-sections` and
//! `--gc-sections`, and it should still be asked to. But it runs last, and two
//! things follow from that.
//!
//! The smaller one is cost: everything the linker drops was first lowered,
//! analyzed interprocedurally, specialized, bounds-proven, emitted and compiled.
//! Using ten functions from a hundred means paying for a hundred to ship ten.
//!
//! The one that matters is **precision**, and no linker can undo it. Facts cross
//! function boundaries, so a call site widens what its callee's parameters are
//! known to be — including a call site that can never execute:
//!
//! ```text
//! function scale(v: number) { return v * 2; }        // called from `hot` with 0..99
//! function dead(v: number)  { return scale(v); }     // unreachable, `v` unbounded
//! ```
//!
//! With `dead` present, `scale`'s parameter is unbounded and it compiles to
//! `v0 * 2.0`. With `dead` pruned, it compiles to `(int64_t)v0 * 2`. Same
//! function, same body; the difference is a caller that cannot run. Dead code
//! does not merely cost bytes, it costs the surviving code its proofs — and by
//! the time the linker sees the program, the damage is in the object file.

use rustc_hash::{FxHashMap, FxHashSet};

use super::{Callee, Func, OpKind, Program};

mod dispatch;
mod surface;

/// Where a walk over the call graph starts.
#[derive(Debug, Clone, Copy)]
pub enum Roots<'a> {
    /// An executable: only these entry points. A module's exports are not
    /// roots, because nothing outside the program can call them — there is no
    /// outside.
    Entry(&'a [String]),
    /// A library whose whole export surface is public. The safe default, and
    /// the correct one whenever the product is not known.
    EveryExport,
    /// A library whose surface is **what its entry modules publish**, which is
    /// what every artifact this compiler emits actually exposes.
    ///
    /// `EveryExport` roots at the `exported` flag, so a helper exported for a
    /// sibling module to import is a root -- correct for a TypeScript package,
    /// where a consumer can import any module, and wrong for a `.so`, a
    /// `.node`, a jar or an `.xcframework`. None of those has a way to reach
    /// internal module: there is one entry and its surface is the ABI.
    ///
    /// **This is what removed a config field.** `exports: [...]` in
    /// `nts.config.ts` was a hand-written list of the names crossing the ABI,
    /// and it was a second statement of something the source already made: the
    /// entry's exports. It only had a case to answer because the default here
    /// was wider than any artifact -- so a helper the entry did not publish
    /// stayed a root, and narrowing it needed a list. Naming the entry, which a
    /// product must do anyway, says the same thing and cannot disagree with the
    /// source.
    ///
    /// Derived from the program rather than carried as names, because
    /// `public_api` is an output of lowering and roots are an input to it.
    EntrySurface,
    /// A library with a declared surface. Names that are not
    /// actually exported are reported rather than ignored: a manifest that
    /// names a function the source does not export is a mistake in the
    /// manifest, and silently exporting nothing is the worst way to find out.
    Declared(&'a [String]),
}

/// [`Roots`], owned: what a prepared program keeps of where its walk started
/// (`Program::roots`), so an analysis after preparation asks the question the
/// walk answered rather than a second one.
#[derive(Debug, Clone)]
pub enum OwnedRoots {
    Entry(Vec<String>),
    EveryExport,
    EntrySurface,
    Declared(Vec<String>),
}

impl Roots<'_> {
    #[must_use]
    pub fn to_owned(self) -> OwnedRoots {
        match self {
            Self::Entry(names) => OwnedRoots::Entry(names.to_vec()),
            Self::EveryExport => OwnedRoots::EveryExport,
            Self::EntrySurface => OwnedRoots::EntrySurface,
            Self::Declared(names) => OwnedRoots::Declared(names.to_vec()),
        }
    }
}

impl OwnedRoots {
    #[must_use]
    pub fn as_roots(&self) -> Roots<'_> {
        match self {
            Self::Entry(names) => Roots::Entry(names),
            Self::EveryExport => Roots::EveryExport,
            Self::EntrySurface => Roots::EntrySurface,
            Self::Declared(names) => Roots::Declared(names),
        }
    }
}

/// Whether an outside host may keep running after an uncaught compiled throw.
/// A closed executable terminates instead. Before root selection the product
/// is unknown, so it must keep the open-program convention.
#[must_use]
pub fn host_may_reenter_after_uncaught(program: &Program) -> bool {
    !matches!(&program.roots, Some(OwnedRoots::Entry(_)))
}

/// The functions something outside the program can call, with arguments the
/// program does not show: the roots the build chose, and every callback the
/// runtime was handed.
///
/// The question analyses asked of `Func::exported`, which answers another:
/// whether the declaration carries `export`. In an executable those differ
/// wherever one module exports a helper for a sibling to import. Nothing
/// outside can call it, because there is no outside, and still its parameters
/// were treated as written by a caller nobody can see. `runtime/web-platform`'s
/// `utf8.ts` exports `utf8Write` for `encoding.ts`, so `owned_view_kinds` took
/// every `u8` view for one a host might hold, and node-utf8 on Wasm kept eleven
/// length-tracking reads per access: 16% of its instructions.
///
/// Before preparation has chosen roots (`Program::roots` is `None`: lowering,
/// or a program built by hand) the answer is the `exported` flag, which is
/// what every reader had before, so nothing becomes narrower than it was by
/// asking early. `typed_signatures::entries_from_elsewhere` keeps the flag for
/// that reason: lowering decides with it, and the verifier must ask what
/// lowering asked.
#[must_use]
pub fn outside_callers(program: &Program) -> FxHashSet<&str> {
    outside_callers_with(program, root_names)
}

/// Array layout also covers the typed and erased entries of closures
/// published through the selected surface. Pruning keeps these same entries.
pub(super) fn array_layout_entries(program: &Program) -> FxHashSet<&str> {
    outside_callers_with(program, artifact_entries)
}

fn outside_callers_with<'p>(
    program: &'p Program,
    entries: impl FnOnce(&'p Program, Roots<'_>) -> Vec<&'p str>,
) -> FxHashSet<&'p str> {
    match &program.roots {
        Some(roots) => entries(program, roots.as_roots())
            .into_iter()
            // The runtime can invoke callbacks independently of the library
            // surface, including in an executable.
            .chain(callback_names(program))
            .collect(),
        None => program
            .funcs
            .iter()
            .filter(|func| func.exported)
            .map(|func| func.name.as_str())
            .collect(),
    }
}

/// The layouts the arguments can be, and everything deriving from them.
/// The declared argument type can be an abstract base whose own methods
/// have no bodies. The runtime can call the implementations off its table.
fn callback_layouts(
    program: &Program,
    hierarchy: &Hierarchy,
    func: &Func,
    args: &[super::ValueId],
) -> Vec<usize> {
    let types = args
        .iter()
        .flat_map(|arg| super::carried_values(func, *arg))
        .map(|arg| &func.values[arg.0 as usize].ty);
    super::exposure::reachable_types(program, &hierarchy.layouts, types)
        .into_iter()
        .filter_map(|ty| hierarchy.layouts.of(ty))
        .flat_map(|at| hierarchy.implementations(at))
        .collect()
}

fn methods_of(layout: &super::Layout) -> impl Iterator<Item = &str> {
    layout.methods.values().map(String::as_str)
}

/// Whether an operation hands the runtime an erased value to print, or the
/// array whose elements it prints, which can call the `toString` of every layout ([`super::Printed::By`]).
///
/// [`callback_layouts`] follows an argument back through its erasure to the
/// layouts it can be, which is how `String(o)` on a typed object keeps that
/// class's `toString`. A value that was never anything else -- an `unknown`
/// parameter -- names no layout, and what it holds at run time can be any
/// object the program made. So the entry that prints an erased value reaches
/// every function a descriptor prints by: kept, and an edge for
/// `interprocedural`, whose callers for a function only the runtime calls are
/// otherwise none.
fn prints_through_an_erasure(func: &Func, kind: &OpKind) -> bool {
    let OpKind::Call {
        callee: Callee::External(name),
        args,
        ..
    } = kind
    else {
        return false;
    };
    // `join` takes the array itself, whose elements' type can be an interface:
    // that names no layout either.
    name == "nts_array_join_any"
        || matches!(
            name.as_str(),
            "nts_value_to_string" | "nts_value_to_implicit_string"
        ) && args.iter().any(|arg| {
            super::carried_values(func, *arg)
                .any(|value| func.values[value.0 as usize].ty == super::HirType::Erased)
        })
}

/// Whether this operation may call ordinary conversion hooks from a descriptor.
#[must_use]
pub fn converts_through_a_descriptor(kind: &OpKind) -> bool {
    matches!(kind, OpKind::Call { callee: Callee::External(name), .. } if matches!(name.as_str(), "nts_to_primitive" | "nts_value_to_string" | "nts_value_to_implicit_string" | "nts_array_join_any"))
}

/// The printers the walk has reached, and the layouts whose printers wait.
///
/// The runtime calls a printer off a descriptor -- C's and LLVM's `to_string`,
/// the JVM class's `nts$print` -- so only on an instance of its class. A
/// layout's printers are reached when the walk has both **requested** them,
/// by handing the runtime a value of the layout or one to print through an
/// erasure, and **described** the layout: allocated or tested it in a reached
/// function, or published its class, which is when a backend emits its
/// descriptor at all ([`super::described_classes`]). Nothing else makes an
/// instance: the runtime allocates descriptors of its own, and an error it
/// raises is built by compiled code. Both sets grow as the walk reaches
/// functions, as [`dispatch::Dispatch`] grows a closure's frames with its
/// slots.
///
/// Requested alone kept the `toString` of every class deriving from one the
/// runtime is handed: a live `throw new Error(...)` kept `RangeError`'s,
/// though nothing made a `RangeError`, and C, which emits no descriptor for a
/// class nothing makes, refused the uncalled static under `-Werror`
/// (`compiler/core/tests/programs/a-class-nothing-makes-keeps-no-printer`).
struct Printers<'p> {
    program: &'p Program,
    identities: super::ClassLayouts<'p>,
    requested: FxHashSet<usize>,
    /// Every layout, by a print through an erasure.
    everything: bool,
    described: FxHashSet<usize>,
    reached: FxHashSet<usize>,
    converts: bool,
    converted: FxHashSet<usize>,
}

impl<'p> Printers<'p> {
    fn new(program: &'p Program, layouts: &super::fields::LayoutIndex) -> Self {
        let mut printers = Self {
            program,
            identities: super::ClassLayouts::new(program),
            requested: FxHashSet::default(),
            everything: false,
            described: FxHashSet::default(),
            reached: FxHashSet::default(),
            converts: false,
            converted: FxHashSet::default(),
        };
        // A host constructs a published class through its factory, whether or
        // not the program does.
        printers.described.extend(
            program
                .published_classes()
                .filter_map(|class| layouts.of_class(class.receiver)),
        );
        printers
    }

    fn request(&mut self, at: usize) -> Vec<&'p str> {
        self.requested.insert(at);
        self.release(at)
    }

    fn request_everything(&mut self) -> Vec<&'p str> {
        if self.everything {
            return Vec::new();
        }
        self.everything = true;
        let described: Vec<usize> = self.described.iter().copied().collect();
        described
            .into_iter()
            .flat_map(|at| self.release(at))
            .collect()
    }

    fn request_primitive(&mut self) -> Vec<&'p str> {
        if self.converts {
            return Vec::new();
        }
        self.converts = true;
        let described: Vec<_> = self.described.iter().copied().collect();
        described
            .into_iter()
            .flat_map(|at| self.release_primitive(at))
            .collect()
    }

    fn describe(&mut self, at: usize) -> Vec<&'p str> {
        self.described.insert(at);
        let mut reached = self.release(at);
        reached.extend(self.release_primitive(at));
        reached
    }

    fn release_primitive(&mut self, at: usize) -> Vec<&'p str> {
        if !self.converts || !self.converted.insert(at) {
            return Vec::new();
        }
        let layout = &self.program.layouts[at];
        std::iter::once(None)
            .chain(
                self.identities
                    .at(layout)
                    .distinct()
                    .iter()
                    .copied()
                    .map(Some),
            )
            .filter_map(|class| self.program.primitive_methods(layout, class))
            .flat_map(super::PrimitiveMethods::entries)
            .collect()
    }

    fn release(&mut self, at: usize) -> Vec<&'p str> {
        let wanted = self.everything || self.requested.contains(&at);
        if !wanted || !self.described.contains(&at) || !self.reached.insert(at) {
            return Vec::new();
        }
        let program = self.program;
        program
            .printing_functions_of(&program.layouts[at])
            .collect()
    }
}

/// What the runtime can call that `op` makes reachable, whether or not anything
/// here calls it: the rows of what it is handed ([`called_back`]) that an
/// instance exists of ([`dispatch::Dispatch::hand`]), and the printers that are
/// now both requested and described ([`Printers`]).
fn called_by_the_runtime<'p>(
    program: &'p Program,
    hierarchy: &Hierarchy,
    (dispatch, printers): (&mut dispatch::Dispatch<'p>, &mut Printers<'p>),
    func: &Func,
    op: &super::Op,
) -> Vec<&'p str> {
    let mut targets = Vec::new();
    let handed = called_back(&op.kind);
    if !handed.is_empty() {
        for at in callback_layouts(program, hierarchy, func, handed) {
            targets.extend(dispatch.hand(at));
            targets.extend(printers.request(at));
        }
    }
    if converts_through_a_descriptor(&op.kind) {
        targets.extend(printers.request_primitive());
        targets.extend(printers.request_everything());
    }
    if prints_through_an_erasure(func, &op.kind) {
        targets.extend(printers.request_everything());
    }
    for class in super::described_classes(op) {
        if let Some(at) = hierarchy.layouts.of_class(class) {
            targets.extend(printers.describe(at));
        }
    }
    targets
}

/// Runtime helpers that access descriptor data or a header bit without
/// invoking any of the receiver's compiled methods.
const NO_CALLBACKS: &[&str] = &[
    "nts_function_name",
    "nts_is_table",
    "nts_is_tagged_array",
    "nts_presence_has_error_message",
    "nts_presence_set_error_message",
];

/// The values an operation hands to the runtime, which calls their methods back
/// later: an external call's arguments, a bridge's closure, a subscribed reaction.
///
/// **One answer for the three readers that need it.** `prune` keeps what the
/// runtime calls, or the body goes and its table entry is emitted as a null;
/// [`callback_names`] makes it an `outward` edge for `interprocedural`, or a
/// function whose only caller is the runtime has no callers, and its facts are
/// folded from none; and the C backend's `escapes_uncalled` refuses a closure the
/// runtime will call through a table with nothing in it. Each reader used to ask
/// its own question: `prune` knew about the bridge and the other two did not, and
/// none knew about a reaction -- so the first `.then` emitted its reaction's table
/// pointing at nothing, and the microtask that called through it segfaulted.
///
/// Without this the body was pruned, and because the layout's entry went with it
/// the table was emitted as a null pointer. Nothing failed the first time:
/// `tests/programs/timers` cancels every timer before it can fire, so the call through
/// the null was never made -- which is what a rule with no case that executes it
/// looks like from the outside.
#[must_use]
pub fn called_back(kind: &OpKind) -> &[super::ValueId] {
    match kind {
        OpKind::Call {
            callee: Callee::External(name),
            ..
        } if NO_CALLBACKS.contains(&name.as_str()) => &[],
        OpKind::Call {
            callee: Callee::External(_) | Callee::Native(_),
            args,
            ..
        } => args,
        OpKind::NativeBridge { closure, .. } => std::slice::from_ref(closure),
        OpKind::PromiseSubscribe { reaction, .. } => std::slice::from_ref(reaction),
        _ => &[],
    }
}

/// The layout list read as a tree, once, for a walk that asks of it per call.
///
/// Both questions below are searches over the whole list -- which layout holds
/// a type, which layouts derive from a layout -- and `callback_names` asks them
/// for every external call in the program, inside a pass that itself runs once
/// per round of the interprocedural fixpoint. Read once, they are lookups.
struct Hierarchy {
    layouts: super::fields::LayoutIndex,
    /// The layouts whose base is each layout, by index.
    derived: Vec<Vec<usize>>,
}

impl Hierarchy {
    fn build(program: &Program) -> Self {
        let layouts = super::fields::LayoutIndex::build(program);
        let mut derived = vec![Vec::new(); program.layouts.len()];
        for (at, layout) in program.layouts.iter().enumerate() {
            if let Some(base) = layout.base.and_then(|base| layouts.of_class(base)) {
                derived[base].push(at);
            }
        }
        Self { layouts, derived }
    }

    /// A layout and everything that derives from it, transitively.
    ///
    /// For the external-argument rule: a value declared as a base may be any of
    /// its implementations at run time, and the runtime calls through the table
    /// of whichever it actually got.
    ///
    /// Breadth-first with a seen set rather than recursion, because a malformed
    /// hierarchy that reaches itself is a wrong answer here and a stack
    /// overflow with recursion -- and this runs on every external call in the
    /// program.
    fn implementations(&self, at: usize) -> Vec<usize> {
        let mut seen = vec![at];
        let mut frontier = vec![at];
        while let Some(base) = frontier.pop() {
            for derived in &self.derived[base] {
                if !seen.contains(derived) {
                    seen.push(*derived);
                    frontier.push(*derived);
                }
            }
        }
        seen
    }
}

/// Every function the runtime can call, across the whole program.
///
/// The program-wide union of the methods and printers of the layouts handed
/// to the runtime, in first-seen order. The interprocedural analysis adds
/// these entries to its outward set because the runtime supplies arguments
/// at call sites the compiler cannot see.
#[must_use]
pub fn callback_names(program: &Program) -> Vec<&str> {
    let hierarchy = Hierarchy::build(program);
    let mut seen_layouts = FxHashSet::default();
    let mut seen_names = FxHashSet::default();
    let mut printed_everything = false;
    let mut converted = false;
    let mut found = Vec::new();
    let mut add = |name| {
        if seen_names.insert(name) {
            found.push(name);
        }
    };
    for func in &program.funcs {
        for op in &func.values {
            let handed = called_back(&op.kind);
            if handed.is_empty() {
                continue;
            }
            for at in callback_layouts(program, &hierarchy, func, handed) {
                if seen_layouts.insert(at) {
                    let layout = &program.layouts[at];
                    methods_of(layout)
                        .chain(program.printing_functions_of(layout))
                        .for_each(&mut add);
                }
            }
            let primitive = converts_through_a_descriptor(&op.kind);
            if primitive && !converted {
                converted = true;
                program.primitive_functions().for_each(&mut add);
            }
            if !printed_everything && (primitive || prints_through_an_erasure(func, &op.kind)) {
                printed_everything = true;
                program.printing_functions().for_each(&mut add);
            }
        }
    }
    found
}

pub fn undeclared<'a>(program: &Program, declared: &'a [String]) -> Vec<&'a str> {
    declared
        .iter()
        .filter(|name| {
            !program
                .funcs
                .iter()
                .any(|func| func.exported && func.name == **name)
        })
        .map(String::as_str)
        .collect()
}

/// The names something outside this compilation can call, as a set.
///
/// A named type rather than the set itself, because three passes take it and
/// each was otherwise spelling a concrete hasher into its public signature.
pub type RootNames = FxHashSet<String>;

/// The functions something outside this compilation can call.
///
/// Two passes need this and they need the *same* answer. Reachability starts
/// here; the interprocedural analysis stops here, because a root's parameters
/// are written by a caller it cannot see and are therefore as wide as their
/// declared types.
///
/// Using `exported` for the second question is what an executable gets wrong.
/// A class exported so another module can import it makes every one of its
/// methods exported -- and in an executable, none of them is callable from
/// outside, because there is no outside.
#[must_use]
pub fn root_names<'p>(program: &'p Program, roots: Roots<'_>) -> Vec<&'p str> {
    let published_classes: FxHashSet<&str> = program
        .published_classes()
        .map(|class| class.emitted)
        .collect();
    let mut names: Vec<&str> = match roots {
        // An executable's launcher also asks whether its modules settled, where
        // one can wait (`lower::MODULES_UNSETTLED`).
        Roots::Entry(names) => program
            .funcs
            .iter()
            .filter(|func| {
                names.contains(&func.name) || func.name == super::lower::MODULES_UNSETTLED
            })
            .map(|func| func.name.as_str())
            .collect(),
        Roots::Declared(names) => program
            .funcs
            .iter()
            .filter(|func| names.contains(&func.name))
            .map(|func| func.name.as_str())
            .collect(),
        // The entry's surface alone: `EveryExport` without the `exported`
        // flag. What a single-entry artifact publishes, and nothing a sibling
        // module merely exported so another sibling could import it.
        //
        // **Module evaluation is a root here too**, for the reason it is one
        // under `Entry`: nothing *calls* it and the program is wrong without it.
        // Leaving it out was measured rather than reasoned about --
        // `tests/programs/library` exports `add` and a module-level
        // `const greeting`, and without this line the emitted C lost
        // `module__init` and the string it stores, so a library whose whole
        // surface is two names published one of them as null. That is the same
        // wrong *answer* the named-entry arm was fixed for, arrived at from the
        // other direction.
        Roots::EntrySurface => program
            .funcs
            .iter()
            .filter(|func| {
                func.name == super::lower::MODULE_INIT
                    || program
                    .public_api
                    .iter()
                    .any(|(emitted, _)| *emitted == func.name)
                    || program.public_namespaces.iter().any(|(_, properties)| {
                        properties.iter().any(|(_, emitted)| *emitted == func.name)
                    })
                    // **A published class's members are published with it.**
                    //
                    // `public_api` names the class -- `Counter` -- and its
                    // methods are functions called `Counter#bump`, which match
                    // none of the tests above. `EveryExport` kept them by the
                    // `exported` flag, and dropping that flag is the whole point
                    // of this variant, so removing it took the methods with it:
                    // a consumer got a class it could construct and could not
                    // call. `javap` on `ts-from-java` showed
                    // `- public double bump();` and `- public double hits();`
                    // against a checked-in capture, which is what that capture
                    // is for.
                    //
                    // Not DCE being right, and the arm that separates them is
                    // one export: add `drive(c: Counter) { return c.bump(); }`
                    // and `bump` comes back while an unused sibling stays gone.
                    // So a member reached through the call graph was already a
                    // root and a member reachable only *as the class's surface*
                    // was not -- which is the thing a published class is.
                    //
                    // Every member rather than the public ones: HIR carries no
                    // visibility, and keeping a private method a consumer cannot
                    // name is what `EveryExport` did anyway. Over-rooting is the
                    // safe direction here; under-rooting is a jar that does not
                    // link.
                    // Source members only: a numeric specialization is a
                    // direct implementation, not a second published member.
                    // Boundary emission reads this same member rule.
                    || func.name.split_once('#').is_some_and(|(owner, member)| {
                        // **A published *class*, not anything with a `#` in its
                        // name.** The first version asked only whether the owner
                        // was in `public_api`, and `eachUpTo#Closure0` -- a
                        // closure *specialization* of an exported function --
                        // has owner `eachUpTo`, which is. Rooting those kept
                        // specializations alive past the point their call sites
                        // had been rewritten, and the verifier reported
                        // `Unreachable { func: "eachUpTo", block: BlockId(6) }`
                        // for the original and its clone alike.
                        //
                        // The tell that it was not the root *list*: for
                        // `native-buffer` the list into `prune` is
                        // `["uppercaseAscii"]` either way, because
                        // specializations do not exist yet when pruning runs.
                        // They exist at the later `analyze_program` calls, which
                        // take the same root set through `root_names` -- so the
                        // damage was downstream of the list I had instrumented
                        // and identical to it.
                        //
                        // Class identity is recorded independently of storage.
                        // An interface may own the canonical layout's name;
                        // asking that name dropped the class's entire surface.
                        published_classes.contains(owner)
                            && !program.funcs.iter().any(|func| func.name == owner)
                            && (member == "constructor" || surface::declared_member(&func.name).is_some())
                    })
            })
            .map(|func| func.name.as_str())
            .collect(),
        // `exported` *and* whatever the entry modules publish. The flag means
        // "the declaration carries `export`", so a module-private function the
        // entry re-exports under another name -- `export const alias = local`
        // -- carries none and was pruned out from under its own export.
        //
        // Both, rather than `public_api` alone: the flag is what makes a
        // library's whole surface a root, and `public_api` is the entry's, and
        // a program built as a library wants the first. `EntrySurface` above is
        // the arm that deliberately does *not* want it.
        Roots::EveryExport => program
            .funcs
            .iter()
            .filter(|func| {
                func.exported
                    || program
                        .public_api
                        .iter()
                        .any(|(emitted, _)| *emitted == func.name)
                    // A namespace's members are reached only through the object
                    // the addon builds, which nothing in the IR does.
                    || program.public_namespaces.iter().any(|(_, properties)| {
                        properties.iter().any(|(_, emitted)| *emitted == func.name)
                    })
            })
            .map(|func| func.name.as_str())
            .collect(),
    };
    // A method of a class the program writes over a foreign one is reached
    // through that runtime -- by selector, or through a table -- which no call
    // in the IR names.
    // Every function a class's runtime calls: `ForeignClass::entered`, the one
    // list that also says which are called with borrowed arguments.
    for class in &program.foreign_classes {
        names.extend(class.entered());
    }
    if !matches!(roots, Roots::Entry(_)) {
        for generator in &program.generators {
            if names.contains(&generator.constructor.as_str())
                && program
                    .funcs
                    .iter()
                    .any(|func| func.name == generator.resume)
            {
                names.push(&generator.resume);
            }
        }
    }
    // What a host calls, which nothing in the program does: rejecting a
    // promise a foreign function answered (`lower::REJECT_ERROR`).
    names.extend(
        program
            .funcs
            .iter()
            .filter(|func| func.name == super::lower::REJECT_ERROR)
            .map(|func| func.name.as_str()),
    );
    names
}

/// Every entry the artifact publishes, including closures carried only by its
/// callable surface. Ownership and materialization use pruning's enumeration.
#[must_use]
pub fn published_names(program: &Program) -> Vec<&str> {
    artifact_entries(program, Roots::EntrySurface)
}

fn artifact_entries<'p>(program: &'p Program, roots: Roots<'_>) -> Vec<&'p str> {
    if matches!(roots, Roots::Entry(_)) {
        return root_names(program, roots);
    }
    let by_name = program
        .funcs
        .iter()
        .enumerate()
        .map(|(at, func)| (func.name.as_str(), at))
        .collect();
    entries(program, roots, &by_name)
}

/// The source members of a published class, shared with boundary emitters.
#[must_use]
pub fn declared_members<'p>(program: &'p Program, class: &str) -> Vec<(&'p Func, &'p str)> {
    surface::declared_members(program, class)
}

/// Entries reached with borrowed arguments: the published surface, table
/// rows, foreign methods and the actual callback/bridge targets. Direct calls
/// can use another entry, but none of these uses may take over its argument.
#[must_use]
pub fn borrowed_names(program: &Program) -> FxHashSet<&str> {
    let converted = program
        .funcs
        .iter()
        .flat_map(Func::placed)
        .filter_map(|op| {
            if let OpKind::NativeBridge { bridging, .. } = &op.kind {
                Some(bridging)
            } else {
                None
            }
        })
        .flat_map(|bridging| {
            bridging
                .converted
                .iter()
                .map(|converted| converted.function.as_str())
        });
    published_names(program)
        .into_iter()
        .chain(
            program
                .foreign_classes
                .iter()
                .flat_map(super::ForeignClass::entered),
        )
        .chain(program.dispatch_targets())
        .chain(callback_names(program))
        .chain(converted)
        .collect()
}

fn entries<'p>(
    program: &'p Program,
    roots: Roots<'_>,
    by_name: &FxHashMap<&str, usize>,
) -> Vec<&'p str> {
    let mut names = root_names(program, roots);
    if !matches!(roots, Roots::Entry(_)) {
        names.extend(surface::entries(program, &names, roots, by_name));
    }
    names
}

/// Where [`walk`] starts: the roots, the JVM callback faces the surface
/// keeps, and the entries of each closure layout a surface type carries
/// that the program makes somewhere.
///
/// A closure reaches the outside only once something has made it. One whose
/// only maker a fold took out of every block -- `typeof f` answered as
/// `"function"` -- made nothing, and its `#call` and `#erased_call` were
/// kept as roots of a library. Made *somewhere* rather than in a reached
/// function: a published value is made by module evaluation, which a
/// declared surface does not name as a root.
fn walk_entries<'p>(
    program: &'p Program,
    roots: Roots<'_>,
    by_name: &FxHashMap<&str, usize>,
    layouts: &super::fields::LayoutIndex,
) -> Vec<&'p str> {
    let mut names = root_names(program, roots);
    if matches!(roots, Roots::Entry(_)) {
        return names;
    }
    let surface = surface::frame_entries(program, &names, roots, by_name);
    let made: FxHashSet<usize> = program
        .funcs
        .iter()
        .flat_map(Func::placed)
        .filter_map(super::made_class)
        .filter_map(|ty| layouts.of_class(ty))
        .collect();
    names.extend(
        surface
            .frames
            .into_iter()
            .filter(|(layout, _)| made.contains(layout))
            .map(|(_, name)| name),
    );
    names.extend(surface.faces);
    names
}

#[derive(Default)]
struct Reached<'p> {
    bodies: FxHashSet<&'p str>,
    declarations: FxHashSet<&'p str>,
    /// What an edge names and the program does not hold: a refused body.
    missing: FxHashSet<String>,
    /// The layouts, by index, that the runtime can be asked to print.
    printed: FxHashSet<usize>,
}

/// Edges where the operation names a function definition. Indirect dispatch
/// rows and their defaults are supplied separately by the walk's projection.
pub fn symbol_edges<'p>(kind: &'p OpKind, mut follow: impl FnMut(&'p str, bool)) {
    match kind {
        OpKind::Call {
            callee: Callee::Direct(target),
            ..
        } => follow(target, true),
        OpKind::NativeBridge { bridging, .. } => {
            for converted in &bridging.converted {
                follow(&converted.function, false);
            }
        }
        _ => {}
    }
}

/// Every function the roots can reach, telling `edge` how each executable edge enters
/// its target: `true` for a direct call written in the program, `false` for
/// every other way in -- a root, a dispatch row, the runtime calling back, a
/// bridge, an interface target. [`prune`] keeps what this reaches;
/// [`entered_only_directly`] asks which functions no `false` edge enters.
/// One walk for both, so an edge added for pruning is an indirect entry for
/// every reader of the second without anyone listing it twice. `edge` is a
/// trait object so that the walk is compiled once: two copies of it left the
/// per-op work they share out of line in both, which cost pruning 7% of its
/// instructions.
fn walk<'p>(
    program: &'p Program,
    roots: Roots<'_>,
    slots: dispatch::Slots,
    edge: &mut dyn FnMut(&'p str, bool),
) -> Reached<'p> {
    walk_from(program, roots, Vec::new(), slots, edge)
}

fn walk_from<'p>(
    program: &'p Program,
    roots: Roots<'_>,
    kept: Vec<&'p str>,
    slots: dispatch::Slots,
    edge: &mut dyn FnMut(&'p str, bool),
) -> Reached<'p> {
    // Both indexes read the program once for questions this walk asks per
    // name and per external call: which function answers to a name, and which
    // layouts a value's own can be at run time. Searched instead, each is a
    // pass over the whole program inside a loop over the whole program.
    let by_name: FxHashMap<&str, usize> = program
        .funcs
        .iter()
        .enumerate()
        .map(|(at, func)| (func.name.as_str(), at))
        .collect();
    let hierarchy = Hierarchy::build(program);
    let mut dispatch = dispatch::Dispatch::build(program, slots);
    let mut printers = Printers::new(program, &hierarchy.layouts);
    let mut reached = Reached::default();
    let mut pending: Vec<&str> = walk_entries(program, roots, &by_name, &hierarchy.layouts);
    pending.extend(dispatch.held());
    pending.extend(kept);
    // **And what the outside calls through a function it is handed.** A
    // library whose surface carries a function type gives a caller this
    // program cannot see a value to call, or a slot to fill, and that caller
    // calls it as any site that does not know the closure would: through its
    // written `#call` (a JVM callback interface binds to it) or its uniform
    // entry. A closure that leaves only through an exported return used to
    // keep neither, and Java received an object it could not call
    // (`blockers/a-closure-returned-to-java-with-no-typescript-caller-is-an-empty-shell`).
    // The closures admitted into a function type the surface carries, rather
    // than every closure: keeping every closure's entries in a library made
    // whatever they call reachable too, and with it refusals nothing could
    // reach before. An executable has no outside.
    reached.bodies.extend(pending.iter().copied());
    for name in &pending {
        edge(name, false);
    }
    // Enter the function `target` names, by a direct call written in the
    // program or not.
    let mut follow =
        |target: &str, written: bool, reached: &mut Reached<'p>, pending: &mut Vec<&'p str>| {
            let Some(callee) = by_name
                .get(target)
                .map(|at| program.funcs[*at].name.as_str())
            else {
                if !reached.missing.contains(target) {
                    reached.missing.insert(target.to_owned());
                }
                return;
            };
            edge(callee, written);
            if reached.bodies.insert(callee) {
                pending.push(callee);
            }
        };

    while let Some(name) = pending.pop() {
        let Some(func) = by_name.get(name).map(|at| &program.funcs[*at]) else {
            continue;
        };
        let mut targets = dispatch.enter(func);
        for op in func.placed() {
            targets.extend(called_by_the_runtime(
                program,
                &hierarchy,
                (&mut dispatch, &mut printers),
                func,
                op,
            ));
            targets.extend(
                program
                    .interface_access
                    .future_targets(program, func, &op.kind),
            );
            // A virtual call's declaration supplies its ABI even when no
            // concrete row names that declaration (field-family shells).
            if let OpKind::Call {
                callee: Callee::Virtual { declared, slot },
                ..
            } = &op.kind
            {
                reached.declarations.insert(declared.as_str());
                // And the body it calls on a class with no row there.
                targets.extend(program.interface_access.default_for(*slot));
            }
            // A virtual call reaches every class row. Source closure rows
            // additionally need a live frame; dispatch tracks allocations and
            // explicitly reached entries together with the used slots.
            symbol_edges(&op.kind, |target, direct| {
                if direct {
                    follow(target, true, &mut reached, &mut pending);
                } else {
                    targets.push(target);
                }
            });
            if let OpKind::Call {
                callee: Callee::Virtual { slot, .. } | Callee::Closure { slot },
                ..
            } = &op.kind
            {
                targets.extend(dispatch.targets(*slot));
            }
        }
        for target in targets {
            follow(target, false, &mut reached, &mut pending);
        }
    }
    reached.printed = printers.reached;
    reached
}

/// The functions only direct calls written in the program enter, so every
/// argument they receive is one of those calls' arguments: no root, no
/// callback, no dispatch row or other edge [`walk`] follows reaches them.
#[must_use]
pub(super) fn entered_only_directly(program: &Program, roots: Roots<'_>) -> FxHashSet<String> {
    let mut indirect: FxHashSet<&str> = FxHashSet::default();
    // The runtime calls these with arguments the program does not show, even
    // in an executable whose roots do not name them.
    indirect.extend(callback_names(program));
    let reached = walk(
        program,
        roots,
        dispatch::Slots::Called,
        &mut |target, direct| {
            if !direct {
                indirect.insert(target);
            }
        },
    );
    // A name used as a virtual ABI must also keep that ABI at its direct calls.
    indirect.extend(reached.declarations);
    reached
        .bodies
        .into_iter()
        .filter(|name| !indirect.contains(name))
        .map(str::to_owned)
        .collect()
}

/// What the roots reach by name: the functions the program holds, and the
/// names of those it does not.
pub(super) struct Names {
    pub held: FxHashSet<String>,
    pub missing: FxHashSet<String>,
    /// The layouts, by index, whose instances the runtime can be asked to
    /// print, whether or not anything says how they do.
    pub printed: FxHashSet<usize>,
}

/// Reached from the roots and from each function `kept` names.
pub(super) fn names(program: &Program, roots: Roots<'_>, kept: Vec<&str>) -> Names {
    let Reached {
        bodies,
        declarations,
        missing,
        printed,
    } = walk_from(
        program,
        roots,
        kept,
        dispatch::Slots::Called,
        &mut |_, _| {},
    );
    Names {
        held: bodies
            .into_iter()
            .chain(declarations)
            .map(str::to_owned)
            .collect(),
        missing,
        printed,
    }
}

/// Remove every function the roots cannot reach, and report how many.
pub fn prune(program: &mut Program, roots: Roots<'_>) -> usize {
    prune_with_slots(program, roots, dispatch::Slots::Called)
}

/// Remove every function the roots cannot reach, after the passes that
/// change what a call reaches are done, and report how many.
///
/// Rows are kept whole ([`dispatch::Slots::Held`]): what this removes is what
/// a pass after the other prunes left with no maker or caller -- the row of a
/// class or closure nothing makes any more, a function no call names, and
/// what only those reach. Clearing the entries of a slot devirtualization
/// left uncalled is a further step this does not take.
pub fn prune_last(program: &mut Program, roots: Roots<'_>) -> usize {
    prune_with_slots(program, roots, dispatch::Slots::Held)
}

fn prune_with_slots(program: &mut Program, roots: Roots<'_>, slots: dispatch::Slots) -> usize {
    let Reached {
        bodies,
        declarations,
        ..
    } = walk(program, roots, slots, &mut |_, _| {});
    let mut signatures = FxHashSet::default();
    let mut keep = FxHashSet::default();
    for func in &program.funcs {
        let body = bodies.contains(func.name.as_str());
        if body || declarations.contains(func.name.as_str()) {
            keep.insert(func.name.clone());
            if program.is_signature_only(&func.name) || (!body && !func.abstract_declaration) {
                signatures.insert(func.name.clone());
            }
        }
    }
    debug_assert!(
        slots != dispatch::Slots::Held
            || dropped_references(program, &keep, &signatures).is_empty(),
        "the last prune removed what kept code names: {:?}",
        dropped_references(program, &keep, &signatures)
    );
    retain(program, &keep, signatures)
}

/// Executable references to discarded bodies, using the entries and dispatch
/// rules of the last prune. The verifier calls this after rewrites.
pub(super) fn called_signatures(program: &Program) -> Vec<&str> {
    if program.signature_only.is_empty() {
        return Vec::new();
    }
    let roots = program
        .roots
        .as_ref()
        .map_or(Roots::EveryExport, OwnedRoots::as_roots);
    let mut names = walk(program, roots, dispatch::Slots::Held, &mut |_, _| {}).bodies;
    // A prepared body is eligible for emission even if a subsequent rewrite
    // removed its last caller. Check its explicit symbol references as well.
    for op in program.funcs.iter().flat_map(Func::placed) {
        match &op.kind {
            OpKind::Call {
                callee: Callee::Direct(name),
                ..
            } => {
                names.insert(name);
            }
            OpKind::NativeBridge { bridging, .. } => {
                names.extend(
                    bridging
                        .converted
                        .iter()
                        .map(|converted| converted.function.as_str()),
                );
            }
            _ => {}
        }
    }
    names
        .into_iter()
        .filter(|name| program.is_signature_only(name))
        .collect()
}

/// What [`prune_last`] must never remove, that `keep` leaves out: what a
/// contract holds from the start ([`dispatch::Dispatch::held`]), and what a
/// kept body names -- a direct callee, a virtual call's declaration, a
/// function a bridge converts through.
///
/// Always empty, by the walk's own edges; checked in every build with debug
/// assertions, which every test and landing compiles, so an edge the walk
/// someday misses is a named failure and not a link error.
fn dropped_references<'p>(
    program: &'p Program,
    keep: &FxHashSet<String>,
    signatures: &FxHashSet<String>,
) -> Vec<&'p str> {
    let named = program
        .funcs
        .iter()
        .filter(|func| keep.contains(&func.name) && !signatures.contains(&func.name))
        .flat_map(|func| {
            func.placed().flat_map(|op| -> Vec<&str> {
                match &op.kind {
                    OpKind::Call {
                        callee: Callee::Direct(name) | Callee::Virtual { declared: name, .. },
                        ..
                    } => vec![name.as_str()],
                    OpKind::NativeBridge { bridging, .. } => bridging
                        .converted
                        .iter()
                        .map(|converted| converted.function.as_str())
                        .collect(),
                    _ => Vec::new(),
                }
            })
        });
    let defined: FxHashSet<&str> = program
        .funcs
        .iter()
        .map(|func| func.name.as_str())
        .collect();
    dispatch::Dispatch::build(program, dispatch::Slots::Held)
        .held()
        .into_iter()
        .chain(named)
        .filter(|name| defined.contains(name) && !keep.contains(*name))
        .collect()
}

fn retain(program: &mut Program, keep: &FxHashSet<String>, signatures: FxHashSet<String>) -> usize {
    let before = program.funcs.len();
    program.funcs.retain(|func| keep.contains(&func.name));
    for func in &mut program.funcs {
        if signatures.contains(&func.name) && !program.signature_only.contains(&func.name) {
            func.values.truncate(func.params.len());
            func.blocks = vec![super::Block {
                params: Vec::new(),
                ops: Vec::new(),
                terminator: super::Terminator::Unreachable,
            }];
            func.async_result = None;
            func.frame = None;
            func.validation = None;
            func.obligations.clear();
            func.exact = super::ExactArithmetic::default();
        }
    }
    let body = |name: &str| keep.contains(name) && !signatures.contains(name);
    // A proof can license bridge sharing only while both names remain live.
    // Inlining may leave the adapter alive after consuming its target.
    program
        .identity_projections
        .retain(|adapter, target| body(adapter) && body(target));
    program
        .interface_access
        .storage_bodies
        .retain(|name, _| body(name));
    program
        .interface_access
        .default_bodies
        .retain(|name, _| body(name));
    program
        .interface_access
        .retain_defaults(|name| keep.contains(name));
    program.interface_access.prune_views(&program.funcs);

    // A table entry naming a function that is gone. It is unreachable by the
    // same argument that removed the function -- no call site dispatches
    // through this slot -- and leaving the name would ask the linker for a
    // definition that no longer exists.
    for layout in &mut program.layouts {
        layout.methods.retain(|_, name| keep.contains(name));
    }
    program.signature_only = signatures;
    super::refused::retain_guarded(program);
    retain_printed(program, keep);
    let uses_generic_hints = program.funcs.iter().any(|func| {
        func.blocks.iter().flat_map(|block| &block.ops).any(|&value| {
            matches!(&func.value(value).kind, OpKind::Call { callee: Callee::External(name), args, .. }
                if name == "nts_to_primitive" && !matches!(func.value(args[1]).kind, OpKind::ConstInt(hint) if hint & 3 == 2))
        })
    });
    program.primitive_descriptors.retain(|_, methods| {
        for entry in [&mut methods.value_of, &mut methods.to_string] {
            if entry
                .as_ref()
                .is_some_and(|name| !keep.contains(name) || program.signature_only.contains(name))
            {
                *entry = None;
            }
        }
        if !uses_generic_hints && methods.to_string.is_none() {
            methods.value_of = None;
        }
        methods.entries().next().is_some()
    });
    before - program.funcs.len()
}

/// A descriptor never names a missing callback. Lowering's pending printer
/// checks read the same settled table as emission and reachability do.
pub(super) fn retain_printed(program: &mut Program, keep: &FxHashSet<String>) {
    let classes = program
        .printed_classes
        .values_mut()
        .flat_map(|classes| classes.values_mut());
    for printed in program.printed.values_mut().chain(classes) {
        if matches!(printed, super::Printed::By(name)
            if !keep.contains(name) || program.signature_only.contains(name))
        {
            *printed = super::Printed::Refused;
        }
    }
}
