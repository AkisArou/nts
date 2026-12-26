//! Cohort regions: allocation sites whose objects, made in one activation,
//! all die together, placed in one region that is reset once per activation.
//!
//! The memory analysis proves a cohort from the same solved graph frame
//! placement reads (`build::cohort`): its activation, the selected sites, the
//! values that may name what they made, and for each site a witness of its
//! lifetime, its retention and its runtime edges. This module holds the
//! plan that proof publishes and the witnesses the report shows; placement
//! (`regions::place_cohorts`) consumes exactly this plan.
//!
//! An activation is one iteration of a natural loop of one function. The
//! region's handle is made at the iteration's first block and held after
//! every use of a value that may name a member; reference counting releases
//! it after its last hold on every path, and that release is the reset.

use super::super::regions::Hold;
use super::super::{BlockId, ValueId};
use super::Storage;

/// How one selected site is proved: why its objects die with the
/// activation, why the region keeps no more dead memory than a bound, and why
/// nothing the runtime walks can reach it after the reset.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Witness {
    pub owner: String,
    pub lifetime: String,
    pub retention: String,
    pub runtime: String,
}

/// One selected allocation site: the operation placement brackets.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::hir) struct Member {
    pub value: ValueId,
    pub storage: Storage,
}

/// One proved activation: a loop iteration of one function.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::hir) struct Cohort {
    pub function: usize,
    pub header: BlockId,
    /// The block each iteration enters once, which dominates every member.
    pub open: BlockId,
    pub members: Vec<Member>,
    /// Every value that may name an object a member made.
    pub read: Vec<ValueId>,
    /// After the block's last reader of `read`, or first in a block whose
    /// entry edge was where all of it died: [`super::super::regions::Flow::holds`].
    pub holds: Vec<Hold>,
}

/// Indexed by function and value of the immutable revision that was solved;
/// applied to that revision only (`regions::place_cohorts`).
#[derive(Debug, Default)]
pub(in crate::hir) struct Plan {
    pub cohorts: Vec<Cohort>,
}

impl Plan {
    #[must_use]
    pub(in crate::hir) fn is_empty(&self) -> bool {
        self.cohorts.is_empty()
    }
}
