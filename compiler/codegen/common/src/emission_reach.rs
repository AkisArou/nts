//! The body and data view a backend can emit after its refusals settle.

use std::borrow::Cow;

use nts_core::hir::{
    Callee, ClassId, Func, Layout, OpKind, Program, described_classes, fields::LayoutIndex,
    global_stores::GlobalStores, identity_uses, reachable,
};
use rustc_hash::{FxHashMap, FxHashSet};

/// Backend references outside the common HIR symbol edges.
pub trait Projection<'p> {
    fn is_entry(&self, func: &Func) -> bool;
    fn constructed_classes(&self) -> impl Iterator<Item = ClassId>;
    fn row_targets(&self, layout: &'p Layout) -> impl Iterator<Item = &'p str>;
}

/// A settled view of placed body operations and the declarations they reach.
/// The immutable HIR and the backend's ABI plan still own declaration identity.
#[derive(Debug)]
pub struct Reached<'p> {
    bodies: Vec<Cow<'p, Func>>,
    pub classes: FxHashSet<ClassId>,
    pub identities: FxHashSet<ClassId>,
    pub layouts: FxHashSet<usize>,
    pub static_closures: FxHashSet<usize>,
    pub globals: FxHashSet<u32>,
}

impl<'p> Reached<'p> {
    pub fn bodies(&self) -> impl Iterator<Item = &Func> {
        self.bodies.iter().map(AsRef::as_ref)
    }

    /// Whether store and dead-code removal changed any surviving body.
    #[must_use]
    pub fn has_body_edits(&self) -> bool {
        self.bodies.iter().any(|body| matches!(body, Cow::Owned(_)))
    }

    /// Bodies eligible for the selected backend before it attempted emission
    /// come from `candidates`. Refusals include the backend's caller cascade.
    #[must_use]
    pub fn settle(
        program: &'p Program,
        candidates: impl IntoIterator<Item = &'p Func>,
        refused: &[String],
        projection: &impl Projection<'p>,
    ) -> Self {
        let refused: FxHashSet<&str> = refused.iter().map(String::as_str).collect();
        let mut bodies: Vec<_> = candidates
            .into_iter()
            .filter(|func| !func.abstract_declaration && !refused.contains(func.name.as_str()))
            .map(Cow::Borrowed)
            .collect();
        let roots = program.roots.as_ref().map_or(
            reachable::Roots::EveryExport,
            reachable::OwnedRoots::as_roots,
        );
        let roots = reachable::root_names(program, roots);
        let layouts = LayoutIndex::build(program);
        let identities = nts_core::hir::ClassLayouts::new(program);
        let stores = GlobalStores::after_counting(program);
        loop {
            let reach = walk(
                program,
                projection,
                &roots,
                (&layouts, &identities),
                &bodies,
            );
            let mut at = 0;
            bodies.retain(|_| {
                let keep = reach.bodies.contains(&at);
                at += 1;
                keep
            });
            // Removing a store can remove an allocation, matcher or other
            // operation supplying an edge. The next walk sees only the
            // remaining bodies and placed operations, so each retry shrinks.
            let (removed, globals) = stores.prune_selected(&mut bodies);
            if removed == 0 {
                return Self {
                    globals,
                    bodies,
                    classes: reach.classes,
                    identities: reach.identities,
                    layouts: reach.layouts,
                    static_closures: reach.static_closures,
                };
            }
        }
    }
}

#[derive(Default)]
struct Walk {
    bodies: FxHashSet<usize>,
    classes: FxHashSet<ClassId>,
    identities: FxHashSet<ClassId>,
    layouts: FxHashSet<usize>,
    static_closures: FxHashSet<usize>,
    pending: Vec<usize>,
    converts: bool,
}

impl Walk {
    fn reach(&mut self, at: usize) {
        if self.bodies.insert(at) {
            self.pending.push(at);
        }
    }
}

fn walk<'p>(
    program: &'p Program,
    projection: &impl Projection<'p>,
    roots: &[&str],
    (layouts, identities): (&LayoutIndex, &nts_core::hir::ClassLayouts<'_>),
    bodies: &[Cow<'p, Func>],
) -> Walk {
    let names: FxHashMap<&str, usize> = bodies
        .iter()
        .enumerate()
        .map(|(at, func)| (func.name.as_str(), at))
        .collect();
    let follow = |walk: &mut Walk, name: &str| {
        if let Some(&at) = names.get(name) {
            walk.reach(at);
        }
    };
    let conversions = |walk: &mut Walk, class| {
        let Some(at) = layouts.of_class(class) else {
            return;
        };
        let layout = &program.layouts[at];
        if let Some(methods) =
            program.primitive_methods(layout, identities.at(layout).distinct_for(class))
        {
            for name in methods.entries() {
                follow(walk, name);
            }
        }
    };
    let describe = |walk: &mut Walk, class| {
        if !walk.classes.insert(class) {
            return;
        }
        let Some(at) = layouts.of_class(class) else {
            return;
        };
        let layout = &program.layouts[at];
        if walk.layouts.insert(at) {
            for name in projection.row_targets(layout) {
                follow(walk, name);
            }
        }
        if walk.converts {
            conversions(walk, class);
        }
        // A shape and a source class sharing it can print differently. Each
        // descriptor names the printer for the identity it represents.
        let identity = identities.at(layout).distinct_for(class);
        if let Some(nts_core::hir::Printed::By(name)) = program.printing(layout, identity) {
            follow(walk, name);
        }
    };
    let mut walk = Walk::default();
    for name in roots {
        follow(&mut walk, name);
    }
    for (at, func) in bodies.iter().enumerate() {
        if projection.is_entry(func) {
            walk.reach(at);
        }
    }
    for class in projection.constructed_classes() {
        describe(&mut walk, class);
    }
    while let Some(at) = walk.pending.pop() {
        let func = &bodies[at];
        for value in func.blocks.iter().flat_map(|block| &block.ops) {
            let op = func.value(*value);
            reachable::symbol_edges(&op.kind, |name, _| follow(&mut walk, name));
            if !walk.converts && reachable::converts_through_a_descriptor(&op.kind) {
                walk.converts = true;
                let reached: Vec<_> = walk.classes.iter().copied().collect();
                for class in reached {
                    conversions(&mut walk, class);
                }
            }
            if let OpKind::Suspend { resume, .. } = &op.kind {
                follow(&mut walk, resume);
            }
            if matches!(op.kind, OpKind::ClosureStatic)
                && let Some(at) = layouts.of(&op.ty)
            {
                walk.static_closures.insert(at);
            }
            if let OpKind::NativeBridge { closure, .. } = &op.kind
                && let Some(at) = layouts.of(&func.value(*closure).ty)
                && let Some(target) = program.layouts[at].closure_call()
            {
                follow(&mut walk, target);
            }
            if let OpKind::Call {
                callee: Callee::Virtual { slot, .. } | Callee::Closure { slot },
                ..
            } = op.kind
                && let Some(default) = program.interface_access.default_for(slot)
            {
                follow(&mut walk, default);
            }
            walk.identities.extend(identity_uses(op));
            for class in described_classes(op) {
                describe(&mut walk, class);
            }
        }
    }
    walk
}

#[cfg(test)]
mod tests {
    use super::*;
    use nts_core::hir::{
        Absent, Block, Global, HirType, Op, Terminator, ValueId, lower::MODULE_INIT,
    };
    use nts_diagnostics::{Location, SourceId, Span};
    use nts_semantic_schema::Origin;

    struct NoRows;

    impl<'p> Projection<'p> for NoRows {
        fn is_entry(&self, func: &Func) -> bool {
            func.name == MODULE_INIT
        }

        fn constructed_classes(&self) -> impl Iterator<Item = ClassId> {
            std::iter::empty()
        }

        fn row_targets(&self, _: &'p Layout) -> impl Iterator<Item = &'p str> {
            std::iter::empty()
        }
    }

    fn body(name: &str, values: Vec<Op>, terminator: Terminator, origin: &Origin) -> Func {
        Func {
            name: name.to_owned(),
            params: Vec::new(),
            return_type: if matches!(terminator, Terminator::Return(None)) {
                HirType::Void
            } else {
                HirType::Bool
            },
            blocks: vec![Block {
                params: Vec::new(),
                ops: (0..values.len())
                    .map(|at| ValueId(u32::try_from(at).expect("test value fits a ValueId")))
                    .collect(),
                terminator,
            }],
            values,
            origin: origin.clone(),
            exported: name != MODULE_INIT,
            raises: false,
            initializes_receiver: false,
            abstract_declaration: false,
            async_result: None,
            frame: None,
            obligations: Vec::new(),
            exact: FxHashMap::default(),
            written_return: None,
            result_absent: Absent::Impossible,
            validation: None,
            written_return_elements: Vec::new(),
        }
    }

    #[test]
    fn removing_an_unread_store_can_make_a_second_global_unread() {
        let origin = Origin::source(Location {
            file: SourceId(0),
            span: Span::new(0, 0),
        });
        let global = |name: &str| Global {
            name: name.to_owned(),
            ty: HirType::Bool,
            written: None,
            constant: true,
            initial: 0.0,
            exported: false,
            deferred: true,
            origin: origin.clone(),
        };
        let op = |ty, kind| Op {
            ty,
            kind,
            origin: origin.clone(),
        };
        let store = |global, value| op(HirType::Void, OpKind::GlobalSet { global, value });
        let get = |global| op(HirType::Bool, OpKind::GlobalGet(global));
        let program = Program {
            globals: vec![global("first"), global("second")],
            funcs: vec![
                body(
                    MODULE_INIT,
                    vec![
                        op(HirType::Bool, OpKind::ConstBool(true)),
                        store(0, ValueId(0)),
                        get(0),
                        store(1, ValueId(2)),
                    ],
                    Terminator::Return(None),
                    &origin,
                ),
                body(
                    "read",
                    vec![get(1)],
                    Terminator::Return(Some(ValueId(0))),
                    &origin,
                ),
            ],
            ..Program::default()
        };

        let before = Reached::settle(&program, &program.funcs, &[], &NoRows);
        assert_eq!(before.globals, FxHashSet::from_iter([0, 1]));
        let after = Reached::settle(&program, &program.funcs, &["read".to_owned()], &NoRows);
        assert!(after.globals.is_empty());
        let [initializer] = after
            .bodies()
            .collect::<Vec<_>>()
            .try_into()
            .expect("only the initializer survives");
        assert_eq!(initializer.blocks[0].ops, [] as [ValueId; 0]);
        assert_eq!(program.funcs[0].blocks[0].ops.len(), 4);
    }
}
