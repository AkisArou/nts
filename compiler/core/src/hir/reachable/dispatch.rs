//! A slot reaches the rows of layouts whose objects can exist in this program.
//!
//! A virtual or closure call through slot `s` can only land in the row of an
//! object something made: a placed allocation or static closure instance in a
//! reached function ([`crate::hir::made_class`]), or a class a host constructs
//! through its published factory. The runtime allocates descriptors of its
//! own only, so nothing else makes an instance of a program layout. Keeping a
//! row because the hierarchy *declares* it (class-hierarchy analysis) kept the
//! methods of classes nothing makes -- `ConcretePainter#paint` behind an
//! interface call whose only argument is `null`, `Box#m` where only `Sub` is
//! made -- and C, which emits no descriptor for such a class, refused the
//! uncalled static under `-Werror`. Every pass the walk feeds also lost facts
//! to a caller that cannot run.
//!
//! So allocations and used slots grow together, for classes as for closures
//! (rapid type analysis). A closure's row entry reached explicitly -- a
//! published entry -- also activates its frames; a class method reached
//! directly (`super.m()`) is kept by that call and activates nothing, because
//! a direct call is made on an object some allocation already accounts for.
//!
//! The runtime calling back into what it is handed obeys the same rule. A
//! value handed to the runtime (`String(v)`, a timer, a bridge) can be any
//! layout implementing its type, but the runtime can only call back into an
//! instance compiled code made, so a handed row is kept whole once its layout
//! is also made ([`Dispatch::hand`]). Kept by the hierarchy alone, a closure
//! whose only maker a fold removed (`typeof v` answered `"function"`) kept its
//! `#call` and `#erased_call` beside a printed or scheduled closure of the
//! same signature, and C emitted them as `static`s nothing names
//! (`-Wunused-function`, the sweep's `Closure0__call`;
//! `tests/programs/a-closure-only-typed-beside-a-printed-closure`).
//!
//! Only a class's or a closure's row waits; a row that is a contract is kept
//! as the hierarchy declares it. [`Row`] is where each layout is classified.
//!
//! An interface field family is a contract of entries, not of rows: while
//! its selector lives it owes an accessor at its slots in every owner's row,
//! whether or not the owner is made ([`Rows::owed`]), and nothing else of
//! that row. Kept whole as a
//! contract, an owner nothing makes kept its other methods -- `A#m` behind
//! `i.p.length + i.m()` where only a refused function makes `A` -- and C,
//! which names an unmade class's methods from no table, emitted them as
//! `static`s nothing calls, refused stubs (`nts$refused$A$N`) included
//! (`-Wunused-function`; `tests/refusals/c-unmade-field-owner-method`).

use rustc_hash::{FxHashMap, FxHashSet};

use crate::hir::fields::LayoutIndex;
use crate::hir::{Func, Program};

/// How a layout's row is kept: **the one place reachability decides it**, so
/// a new kind of layout has to choose here.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Row {
    /// Kept once an object of the layout is made in a reached function
    /// ([`crate::hir::made_class`]): a class's, a closure's or a generator's
    /// frame, whose instances only compiled code allocates.
    Allocated,
    /// Kept from the start, as the hierarchy declares it: a row that is a
    /// contract rather than code something must have made.
    ///
    /// - a face no allocation names as itself -- an interface, a function
    ///   signature's class, a record's shape: its declarations give a call
    ///   through it its ABI and a JVM interface its members;
    /// - a published class: a host constructs it through its factory,
    ///   whether or not the program does.
    ///
    /// The owner of an interface field family is not one: the family owes
    /// entries of its row, not the row ([`Rows::owed`]).
    Contract,
}

/// What [`Row`] reads, gathered once per program.
struct Rows {
    classes: FxHashSet<crate::hir::TypeId>,
    contracts: FxHashSet<usize>,
}

impl Rows {
    fn of(program: &Program, layouts: &LayoutIndex) -> Self {
        let classes = program
            .classes
            .iter()
            .flat_map(|class| class.types.iter().copied())
            .collect();
        let contracts = program
            .published_classes()
            .filter_map(|class| layouts.of_class(class.receiver))
            .collect();
        Self { classes, contracts }
    }

    /// The entries an interface field family owes, whether or not anything
    /// makes their class: each family slot (getter, setter, raising entries)
    /// in the row of each owner. Verification checks an accessor at every
    /// owner and the JVM declares one, though a pass may since have taken an
    /// owner's allocation apart; the rest of an owner's row waits for an
    /// instance, as any class's does.
    ///
    /// Owed while the family's selector lives: over [`Slots::Called`] an owed
    /// entry is kept by a reached dispatch through its slot, as an active
    /// row's is, and over [`Slots::Held`] from the start. A selector nothing
    /// dispatches through and no field access of the family reads goes with
    /// its declared shell, and so do its entries at unmade owners: the
    /// verifier asks a row only of a family whose shell survives.
    fn owed(program: &Program, layouts: &LayoutIndex) -> FxHashSet<(usize, u32)> {
        program
            .interface_access
            .families
            .iter()
            .flat_map(|family| {
                family
                    .owners
                    .iter()
                    .filter_map(|ty| layouts.of_class(*ty))
                    .flat_map(move |at| family.entries().map(move |entry| (at, entry.slot)))
            })
            .filter(|(at, slot)| program.layouts[*at].methods.contains_key(slot))
            .collect()
    }

    fn row(&self, at: usize, layout: &crate::hir::Layout) -> Row {
        let allocated = layout.types.iter().any(|ty| {
            self.classes.contains(ty)
                || crate::hir::has_a_closure_body(*ty)
                || crate::hir::is_generator_frame(*ty)
        });
        if allocated && !self.contracts.contains(&at) {
            Row::Allocated
        } else {
            Row::Contract
        }
    }
}

/// Which entries of a kept row the walk keeps.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Slots {
    /// The slots a reached call dispatches through. Before the passes that
    /// make calls direct, a slot's calls are the dispatch there is, and an
    /// entry of a slot nothing calls is code no call can enter.
    Called,
    /// Every entry the row still holds, after those passes. A call a pass
    /// made direct was a dispatch the rows were laid out for: the row an
    /// emitted descriptor names stays whole, and so does a contract's -- the
    /// declarations of a face, a family's accessors at every owner, which
    /// verification checks together, and a published class's methods. The
    /// rows of what nothing makes still go, and what only they reach.
    Held,
}

pub(super) struct Dispatch<'p> {
    program: &'p Program,
    slots: Slots,
    layouts: LayoutIndex,
    rows: FxHashMap<u32, Vec<(usize, &'p str)>>,
    entries: FxHashMap<&'p str, Vec<usize>>,
    active: FxHashSet<usize>,
    /// Entries kept whatever their row's state while their slot is called
    /// (or rows are held): an interface field family's slots at its owners
    /// ([`Rows::owed`]).
    owed: FxHashSet<(usize, u32)>,
    used: FxHashSet<u32>,
    /// Layouts handed to the runtime, which may call any entry of their rows
    /// once an instance exists.
    handed: FxHashSet<usize>,
}

impl<'p> Dispatch<'p> {
    pub(super) fn build(program: &'p Program, slots: Slots) -> Self {
        let mut rows: FxHashMap<u32, Vec<(usize, &str)>> = FxHashMap::default();
        let mut entries: FxHashMap<&str, Vec<usize>> = FxHashMap::default();
        for (at, layout) in program.layouts.iter().enumerate() {
            let closure = layout
                .types
                .iter()
                .any(|ty| crate::hir::has_a_closure_body(*ty));
            for (&slot, name) in &layout.methods {
                let name = name.as_str();
                rows.entry(slot).or_default().push((at, name));
                if closure {
                    entries.entry(name).or_default().push(at);
                }
            }
        }
        let layouts = LayoutIndex::build(program);
        let kinds = Rows::of(program, &layouts);
        let active = program
            .layouts
            .iter()
            .enumerate()
            .filter(|(at, layout)| kinds.row(*at, layout) == Row::Contract)
            .map(|(at, _)| at)
            .collect();
        let owed = Rows::owed(program, &layouts);
        Self {
            program,
            slots,
            layouts,
            rows,
            entries,
            active,
            owed,
            used: FxHashSet::default(),
            handed: FxHashSet::default(),
        }
    }

    pub(super) fn enter(&mut self, func: &Func) -> Vec<&'p str> {
        let mut frames = self
            .entries
            .get(func.name.as_str())
            .cloned()
            .unwrap_or_default();
        // The operations placed in its blocks, not the value arena: an
        // allocation a fold took out of every block makes nothing, and read
        // from the arena it kept `namedAlpha`'s closure frame -- and its
        // `#call` -- after `namedAlpha.name` folded to a string.
        frames.extend(
            super::placed(func)
                .filter_map(crate::hir::made_class)
                .filter_map(|ty| self.layouts.of_class(ty)),
        );
        frames
            .into_iter()
            .flat_map(|at| self.activate(at))
            .collect()
    }

    fn activate(&mut self, at: usize) -> Vec<&'p str> {
        if !self.active.insert(at) {
            return Vec::new();
        }
        if self.handed.contains(&at) {
            return self.whole_row(at);
        }
        self.entries_of(at)
    }

    /// The runtime is handed a value that can be of layout `at`, and may call
    /// any entry of its row back. Kept whole at once when an instance exists
    /// (or the row is a contract), otherwise when [`Self::activate`] finds the
    /// allocation.
    pub(super) fn hand(&mut self, at: usize) -> Vec<&'p str> {
        if !self.handed.insert(at) || !self.active.contains(&at) {
            return Vec::new();
        }
        self.whole_row(at)
    }

    fn whole_row(&self, at: usize) -> Vec<&'p str> {
        self.program.layouts[at]
            .methods
            .values()
            .map(String::as_str)
            .collect()
    }

    fn entries_of(&self, at: usize) -> Vec<&'p str> {
        self.program.layouts[at]
            .methods
            .iter()
            .filter(|(slot, _)| self.slots == Slots::Held || self.used.contains(slot))
            .map(|(_, name)| name.as_str())
            .collect()
    }

    /// What a walk over [`Slots::Held`] keeps from the start: every entry of
    /// a contract's row, the entries a field family owes at its owners, and
    /// every interface field family's declarations and selector defaults,
    /// which no row names: the default answers for every class without a
    /// row, as a row does.
    pub(super) fn held(&self) -> Vec<&'p str> {
        if self.slots != Slots::Held {
            return Vec::new();
        }
        let program = self.program;
        let mut held: Vec<&'p str> = self
            .active
            .iter()
            .flat_map(|at| self.entries_of(*at))
            .collect();
        held.extend(
            self.owed
                .iter()
                .filter_map(|(at, slot)| program.layouts[*at].methods.get(slot))
                .map(String::as_str),
        );
        held.extend(
            program
                .interface_access
                .families
                .iter()
                .flat_map(crate::hir::interface_access::Family::entries)
                .flat_map(|entry| {
                    std::iter::once(entry.declared.as_str())
                        .chain(program.interface_access.default_for(entry.slot))
                }),
        );
        held
    }

    pub(super) fn targets(&mut self, slot: u32) -> Vec<&'p str> {
        if !self.used.insert(slot) {
            return Vec::new();
        }
        self.rows
            .get(&slot)
            .into_iter()
            .flatten()
            .filter(|(at, _)| self.active.contains(at) || self.owed.contains(&(*at, slot)))
            .map(|(_, name)| *name)
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hir::{Absent, Block, HirType, ManagedType, Op, OpKind, Terminator, ValueId};
    use crate::hir::{Layout, TypeId};

    fn program() -> Program {
        let layout = |name: &str, ty, ordinary: &str, raises: &str| Layout {
            name: name.to_owned(),
            types: vec![TypeId(ty)],
            fields: Vec::new(),
            methods: [(0, ordinary.to_owned()), (1, raises.to_owned())].into(),
            interfaces: Vec::new(),
            base: None,
        };
        Program {
            layouts: vec![
                layout("A", crate::hir::SYNTHETIC_CLOSURES, "a", "a_raising"),
                layout("B", crate::hir::SYNTHETIC_CLOSURES + 1, "b", "b_raising"),
                layout("ClosureLookingName", 1, "class", "class_raising"),
            ],
            ..Program::default()
        }
    }

    #[test]
    fn a_later_allocation_wakes_every_previously_used_slot() {
        let program = program();
        let mut dispatch = Dispatch::build(&program, Slots::Called);
        assert_eq!(dispatch.targets(0), ["class"]);
        assert_eq!(dispatch.targets(1), ["class_raising"]);
        assert_eq!(dispatch.activate(1), ["b", "b_raising"]);
        assert_eq!(dispatch.targets(0), [] as [&str; 0]);
        assert!(!dispatch.active.contains(&0));
    }

    #[test]
    fn a_slot_discovered_after_the_allocation_keeps_its_body() {
        let program = program();
        let mut dispatch = Dispatch::build(&program, Slots::Called);
        assert_eq!(dispatch.activate(0), [] as [&str; 0]);
        assert_eq!(dispatch.targets(0), ["a", "class"]);
        assert_eq!(dispatch.activate(0), [] as [&str; 0]);
        assert!(!dispatch.active.contains(&1));
    }

    /// A class row is kept as a closure row is: by an object of the class,
    /// not by the hierarchy declaring it. A face's is kept from the start.
    #[test]
    fn a_class_row_waits_for_an_instance_of_its_class() {
        let mut program = program();
        program.classes.push(crate::hir::ClassIdentity {
            symbol: 1,
            name: "ClosureLookingName".to_owned(),
            source: None,
            types: vec![TypeId(1)],
        });
        let mut dispatch = Dispatch::build(&program, Slots::Called);
        assert_eq!(dispatch.targets(0), [] as [&str; 0]);
        assert_eq!(dispatch.activate(2), ["class"]);
        assert_eq!(dispatch.targets(1), ["class_raising"]);
    }

    /// A function whose one operation makes the closure of layout `A`: the
    /// immortal instance that stands for a named function, which lives in
    /// whatever body names it, `module#init` for one at module scope.
    fn making_the_static_instance() -> Func {
        let origin = nts_semantic_schema::Origin::source(nts_diagnostics::Location {
            file: nts_diagnostics::SourceId(0),
            span: nts_diagnostics::Span::new(0, 0),
        });
        Func {
            name: "module#init".to_owned(),
            params: Vec::new(),
            return_type: HirType::Void,
            values: vec![Op {
                kind: OpKind::ClosureStatic,
                ty: HirType::Managed(ManagedType::Object(TypeId(crate::hir::SYNTHETIC_CLOSURES))),
                origin: origin.clone(),
            }],
            blocks: vec![Block {
                params: Vec::new(),
                ops: vec![ValueId(0)],
                terminator: Terminator::Return(None),
            }],
            origin,
            exported: false,
            raises: false,
            initializes_receiver: false,
            abstract_declaration: false,
            async_result: None,
            frame: None,
            obligations: Vec::new(),
            exact: rustc_hash::FxHashMap::default(),
            written_return: None,
            result_absent: Absent::Impossible,
            validation: None,
            written_return_elements: Vec::new(),
        }
    }

    /// The runtime handed a value that could be closure `A`, which nothing
    /// makes, keeps none of `A`'s row: it can only call back into an instance.
    /// The allocation, when the walk reaches it, wakes the whole row, though
    /// no call dispatches through either slot.
    #[test]
    fn a_handed_row_waits_for_an_instance_of_its_layout() {
        let program = program();
        let mut dispatch = Dispatch::build(&program, Slots::Called);
        assert_eq!(dispatch.hand(0), [] as [&str; 0]);
        assert_eq!(dispatch.hand(0), [] as [&str; 0]);
        let mut woken = dispatch.activate(0);
        woken.sort_unstable();
        assert_eq!(woken, ["a", "a_raising"]);
        assert!(!dispatch.active.contains(&1));
    }

    /// The same allocation, made by a static closure instance: entering the
    /// body that names it makes the row, before or after the hand.
    #[test]
    fn a_static_closure_instance_makes_a_handed_row() {
        let program = program();
        let maker = making_the_static_instance();

        let mut handed_first = Dispatch::build(&program, Slots::Called);
        assert_eq!(handed_first.hand(0), [] as [&str; 0]);
        let mut woken = handed_first.enter(&maker);
        woken.sort_unstable();
        assert_eq!(woken, ["a", "a_raising"]);

        let mut made_first = Dispatch::build(&program, Slots::Called);
        assert_eq!(made_first.enter(&maker), [] as [&str; 0]);
        let mut kept = made_first.hand(0);
        kept.sort_unstable();
        assert_eq!(kept, ["a", "a_raising"]);
    }

    /// `Base` and `Sub extends Base`, both with a row at a method slot 0 and
    /// the getter slot 1 of a field family on face `I` that `owners` own.
    fn family_program(sub_method: &str, owners: &[u32]) -> Program {
        let layout = |name: &str, ty, method: &str, getter: &str| Layout {
            name: name.to_owned(),
            types: vec![TypeId(ty)],
            fields: Vec::new(),
            methods: [(0, method.to_owned()), (1, getter.to_owned())].into(),
            interfaces: Vec::new(),
            base: None,
        };
        let class = |symbol, name: &str, ty| crate::hir::ClassIdentity {
            symbol,
            name: name.to_owned(),
            source: None,
            types: vec![TypeId(ty)],
        };
        let mut program = Program {
            layouts: vec![
                layout("Base", 10, "Base#m", "Base#get p"),
                layout("Sub", 11, sub_method, "Sub#get p"),
            ],
            classes: vec![class(1, "Base", 10), class(2, "Sub", 11)],
            ..Program::default()
        };
        program
            .interface_access
            .families
            .push(crate::hir::interface_access::Family {
                face: TypeId(12),
                member: nts_semantic_schema::PropertyKey::Name("p".to_owned()),
                field: None,
                getter: crate::hir::interface_access::Entry {
                    slot: 1,
                    declared: "I#get p".to_owned(),
                },
                setter: None,
                raising: Vec::new(),
                owners: owners.iter().copied().map(TypeId).collect(),
                eager: false,
                pending: false,
                stored_dispatch: true,
            });
        program
    }

    fn sorted(mut names: Vec<&str>) -> Vec<&str> {
        names.sort_unstable();
        names
    }

    /// A field family owes its accessor at an owner nothing makes, and only
    /// that: the owner's other methods wait for an instance, as any class's
    /// do. An allocation then wakes the method.
    #[test]
    fn an_unmade_family_owner_keeps_its_accessor_and_not_its_methods() {
        let program = family_program("Sub#m", &[10, 11]);
        let mut dispatch = Dispatch::build(&program, Slots::Called);
        assert_eq!(dispatch.targets(0), [] as [&str; 0]);
        assert_eq!(sorted(dispatch.targets(1)), ["Base#get p", "Sub#get p"]);
        assert_eq!(sorted(dispatch.activate(1)), ["Sub#get p", "Sub#m"]);

        let held = Dispatch::build(&program, Slots::Held);
        assert_eq!(sorted(held.held()), ["Base#get p", "I#get p", "Sub#get p"]);
    }

    /// The base owns the family and nothing makes it; a subclass is made. The
    /// subclass's row keeps the method it inherits and its accessor; the
    /// base's own accessor is still owed.
    #[test]
    fn a_made_subclass_keeps_what_it_inherits_from_an_unmade_owner() {
        let program = family_program("Base#m", &[10, 11]);
        let mut dispatch = Dispatch::build(&program, Slots::Called);
        assert_eq!(dispatch.activate(1), [] as [&str; 0]);
        assert_eq!(dispatch.targets(0), ["Base#m"]);
        assert_eq!(sorted(dispatch.targets(1)), ["Base#get p", "Sub#get p"]);
        assert!(!dispatch.active.contains(&0));
    }

    /// The subclass owns the family (an own field or an override) and nothing
    /// makes it; the base is made. The base keeps its methods; the subclass
    /// keeps only the accessor the family owes.
    #[test]
    fn a_made_base_keeps_its_methods_beside_an_unmade_owning_subclass() {
        let program = family_program("Sub#m", &[11]);
        let mut dispatch = Dispatch::build(&program, Slots::Called);
        assert_eq!(dispatch.activate(0), [] as [&str; 0]);
        assert_eq!(dispatch.targets(0), ["Base#m"]);
        assert_eq!(sorted(dispatch.targets(1)), ["Base#get p", "Sub#get p"]);
        assert!(!dispatch.active.contains(&1));
    }

    /// An owner nothing makes is handed to the runtime (an error it prints),
    /// and nothing dispatches through the family's slot: the selector is
    /// dead, so the owner keeps neither its row nor its accessor. Kept whole
    /// as a contract, the handed row kept both (`runtime/node/http`'s
    /// `ERR_INVALID_RETURN_VALUE`). A dispatch through the slot then wakes
    /// the accessors the family owes, and only those.
    #[test]
    fn an_unmade_handed_owner_keeps_nothing_through_a_dead_selector() {
        let program = family_program("Sub#m", &[10, 11]);
        let mut dispatch = Dispatch::build(&program, Slots::Called);
        assert_eq!(dispatch.hand(1), [] as [&str; 0]);
        assert_eq!(dispatch.targets(0), [] as [&str; 0]);
        assert_eq!(sorted(dispatch.targets(1)), ["Base#get p", "Sub#get p"]);
    }

    /// A contract's row is kept at once: a face no allocation names, whose
    /// instances are the classes and closures implementing it.
    #[test]
    fn a_handed_contract_row_is_kept_at_once() {
        let program = program();
        let mut dispatch = Dispatch::build(&program, Slots::Called);
        let mut kept = dispatch.hand(2);
        kept.sort_unstable();
        assert_eq!(kept, ["class", "class_raising"]);
    }
}
