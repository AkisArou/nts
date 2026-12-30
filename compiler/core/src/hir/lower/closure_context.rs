//! Closure facts and cell identities shared by the builders of one program.

use std::{cell::RefCell, ops::Deref, rc::Rc};

use nts_semantic_schema::NodeId;
use rustc_hash::{FxHashMap, FxHashSet};

use super::{ClosureInfo, HirType, LoweringSnapshot};

#[derive(Debug, Default)]
struct Context {
    closures: Vec<ClosureInfo>,
    capturing: FxHashSet<NodeId>,
    boxed: Rc<[u32]>,
    guarded: Rc<[u32]>,
    parameter_entries: Rc<FxHashSet<NodeId>>,
    cell_shapes: RefCell<CellShapes>,
}

#[derive(Debug, Default)]
struct CellShapes {
    by_source: FxHashMap<usize, Vec<(HirType, bool, usize)>>,
    extra: usize,
}

/// Source parameter membership precedes initialization and raising analysis.
/// Final variants share that membership and derive their own symbol positions.
#[derive(Clone, Debug, Default)]
pub(super) struct SharedClosures(Rc<Context>);

impl From<Vec<ClosureInfo>> for SharedClosures {
    fn from(closures: Vec<ClosureInfo>) -> Self {
        Self::with_entries(closures, Rc::default())
    }
}

impl SharedClosures {
    /// Once for the authored closures of this immutable lowering snapshot.
    pub(super) fn new(snapshot: &LoweringSnapshot<'_>, closures: Vec<ClosureInfo>) -> Self {
        let parameter_entries = super::parameter_entries::affected(snapshot, &closures);
        Self::with_entries(closures, Rc::new(parameter_entries))
    }

    /// Variants keep the authored node identity; runtime-made closures add no
    /// parameter environment. Reuse the one source-membership decision made
    /// before initialization and raising analysis.
    pub(super) fn with_entries(
        closures: Vec<ClosureInfo>,
        parameter_entries: Rc<FxHashSet<NodeId>>,
    ) -> Self {
        Self(Rc::new(Context {
            boxed: super::boxed_symbols(&closures).into(),
            guarded: super::guarded_symbols(&closures).into(),
            capturing: super::capture_discovery::capturing_nodes(&closures),
            closures,
            parameter_entries,
            cell_shapes: RefCell::default(),
        }))
    }

    pub(super) fn parameter_entries(&self) -> Rc<FxHashSet<NodeId>> {
        Rc::clone(&self.0.parameter_entries)
    }

    pub(super) fn needs_parameter_entry(&self, callable: NodeId) -> bool {
        self.0.parameter_entries.contains(&callable)
    }

    pub(super) fn taken_as_a_closure(&self, node: NodeId) -> bool {
        #[cfg(test)]
        super::collection_tests::note(|counts| counts.capture_membership_work += 1);
        self.0.capturing.contains(&node)
    }

    /// The first layout uses the cell's source index. A generic copy with a
    /// different payload or flag gets its own identity within the cell range.
    pub(super) fn cell_index(&self, source: usize, ty: &HirType, assignment_flag: bool) -> usize {
        let mut shapes = self.0.cell_shapes.borrow_mut();
        let CellShapes { by_source, extra } = &mut *shapes;
        let variants = by_source.entry(source).or_default();
        if let Some((_, _, index)) = variants
            .iter()
            .find(|(payload, flag, _)| payload == ty && *flag == assignment_flag)
        {
            return *index;
        }
        let index = if variants.is_empty() {
            source
        } else {
            let index = self.0.boxed.len() + *extra;
            *extra += 1;
            index
        };
        variants.push((ty.clone(), assignment_flag, index));
        index
    }

    pub(super) fn is_cell_copy(&self, source: usize, index: usize) -> bool {
        self.0
            .cell_shapes
            .borrow()
            .by_source
            .get(&source)
            .is_some_and(|variants| variants.iter().any(|(_, _, variant)| *variant == index))
    }

    pub(super) fn boxed(&self) -> Rc<[u32]> {
        Rc::clone(&self.0.boxed)
    }

    pub(super) fn guarded(&self) -> Rc<[u32]> {
        Rc::clone(&self.0.guarded)
    }
}

impl Deref for SharedClosures {
    type Target = [ClosureInfo];

    fn deref(&self) -> &Self::Target {
        &self.0.closures
    }
}

impl<'a> IntoIterator for &'a SharedClosures {
    type Item = &'a ClosureInfo;
    type IntoIter = std::slice::Iter<'a, ClosureInfo>;

    fn into_iter(self) -> Self::IntoIter {
        self.iter()
    }
}
