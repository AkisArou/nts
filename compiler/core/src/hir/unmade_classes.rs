//! A class test against classes nothing in the program makes.
//!
//! # The arm it removes
//!
//! A dispatch written as class tests, an `await` of a class with a `then`, a
//! loop that closes its iterator: each asks for every class the hierarchy
//! declares, and preparation then takes some of those classes' only makers
//! away. The function that called `new C()` was refused, or `scalarize` took
//! the object apart. No value is a `C` from then on, so the test answers
//! `false`, and the arm behind it, which reads its value as a `C`, is code that
//! cannot run: the program carried its compare, its body and its type.
//!
//! # What makes an instance
//!
//! An allocation, a static closure instance or a view given its class, placed
//! in a block ([`super::made_class`]), and a class a host constructs through
//! its published factory. The runtime allocates descriptors of its own only.
//! This is reachability's rule for a dispatch row (`reachable::dispatch`),
//! asked of a test: a class whose row is dropped for want of an instance is
//! one no test can find either.
//!
//! **Asked by descriptor**, which is what a test compares: the layout's, or the
//! class's own where the layout has other users (`LayoutClasses::distinct`).
//! Two classes of one shape are told apart, and the names one class has in the
//! copies of a generic are not.
//!
//! # Where it runs
//!
//! Beside the simplification that decides branches and removes what they rule
//! out, on every backend: after the passes that take allocations apart, and
//! before escape, ownership and counting read what is left. No later pass
//! makes an instance of a class that had none.

use rustc_hash::{FxHashMap, FxHashSet};

use super::{ClassLayouts, Func, Op, OpKind, Program, TypeId, made_class, views};

/// Whether some function that can run tests a class.
pub(super) fn asks(program: &Program) -> bool {
    let tests = |op: &Op| matches!(op.kind, OpKind::InstanceOf { .. });
    program.funcs.iter().flat_map(Func::placed).any(tests)
}

/// Drop from every class test the classes nothing makes. Returns how many
/// tests that decided: those with no class left, now the constant `false`.
pub(super) fn settle_tests(program: &mut Program) -> usize {
    let made = Made::of(program);
    let mut decided = 0;
    for op in program.funcs.iter_mut().flat_map(|func| &mut func.values) {
        if let OpKind::InstanceOf { classes, .. } = &mut op.kind {
            classes.retain(|class| made.holds(*class));
            if classes.is_empty() {
                op.kind = OpKind::ConstBool(false);
                decided += 1;
            }
        }
    }
    decided
}

/// A descriptor: a layout's, or that of one class laid out there.
type Descriptor = (usize, Option<u32>);

/// The classes a value can be an instance of at run time.
struct Made {
    of_type: FxHashMap<TypeId, Descriptor>,
    descriptors: FxHashSet<Descriptor>,
    /// A view's class has a descriptor and no layout.
    views: FxHashSet<TypeId>,
}

impl Made {
    fn of(program: &Program) -> Self {
        let identities = ClassLayouts::new(program);
        let mut of_type = FxHashMap::default();
        for (at, layout) in program.layouts.iter().enumerate() {
            let classes = identities.at(layout);
            for &ty in &layout.types {
                let own = classes.distinct_for(ty).map(|class| class.symbol);
                // The first layout to claim a type has it (`LayoutIndex`).
                of_type.entry(ty).or_insert((at, own));
            }
        }
        let placed = program
            .funcs
            .iter()
            .flat_map(|func| func.placed().filter_map(made_class));
        let published = program.published_classes().map(|class| class.receiver);
        let descriptors = placed
            .chain(published)
            .filter_map(|class| of_type.get(&class).copied())
            .collect();
        Self {
            of_type,
            descriptors,
            views: views::constructions(program).collect(),
        }
    }

    fn holds(&self, class: TypeId) -> bool {
        self.views.contains(&class)
            || self
                .of_type
                .get(&class)
                .is_some_and(|descriptor| self.descriptors.contains(descriptor))
    }
}
