//! Runtime values of closed allocation identities, rather than their written
//! element types. A wider alias is a writer too.
//!
//! Tags and number facts travel together. An inert-cleanup consumer needs the
//! tag proof; a numeric consumer must first exclude every nonnumeric tag. The
//! provider must publish Unknown on an open writer set or exhausted budget,
//! never the partial union visited before that failure.

use super::facts::Facts;

pub(super) mod presence;
mod provider;
pub(in crate::hir) mod slots;
pub(super) use provider::{FunctionFacts, scalar};
pub use slots::versioning::{Version, Versioning};

use rustc_hash::{FxHashMap, FxHashSet};

use super::{
    BlockId, Callee, HirType, OpKind, Origin, Program, ValueId,
    memory::{Contents, ContentsAllocation},
    tables::{self, RewrittenRead, SlotRole},
};

/// The stored payload whose complete writer set licenses a representation.
/// Occupancy and a read's possible absence are separate from these slots.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum CollectionSlot {
    Key,
    Value,
}

#[derive(Debug, Clone)]
pub struct Read {
    pub function: String,
    pub value: ValueId,
    pub origin: Origin,
    pub fact: ValueFact,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cleanup {
    Retain,
    Release,
}

/// The actual operation removed, including its old location for execution
/// controls that restore the disabled optimization without changing producers.
#[derive(Debug, Clone)]
pub struct Elision {
    pub function: String,
    pub block: BlockId,
    pub operation: ValueId,
    pub operand: ValueId,
    pub before: Option<ValueId>,
    pub cleanup: Cleanup,
}

#[derive(Debug, Default)]
pub struct Report {
    pub allocations: Vec<ContentsAllocation>,
    pub failure: Option<Unknown>,
    pub reads: Vec<Read>,
    pub elisions: Vec<Elision>,
    pub inserted_retains_removed: usize,
    pub inserted_releases_removed: usize,
    pub visits: usize,
    pub budget_exhaustions: usize,
}

/// Payload facts remapped by late layout selection, before counting can
/// introduce any new value IDs.
#[derive(Default)]
pub(super) struct Inputs {
    reads: FxHashMap<(usize, ValueId), ValueFact>,
    allocations: Vec<ContentsAllocation>,
    visits: usize,
    exhausted: usize,
    failure: Option<Unknown>,
    has_consumers: bool,
}

impl Inputs {
    pub(super) fn of(contents: &Contents<'_>) -> Self {
        let program = contents.program();
        let reads = program
            .funcs
            .iter()
            .enumerate()
            .filter(|(function, _)| contents.demanded(*function))
            .flat_map(|(function, func)| {
                func.blocks
                    .iter()
                    .flat_map(|block| &block.ops)
                    .filter_map(move |&id| {
                        contents
                            .read(function, id)
                            .map(|fact| ((function, id), fact))
                    })
            })
            .collect();
        Self {
            reads,
            allocations: contents.allocations().to_vec(),
            visits: contents.work(),
            exhausted: usize::from(contents.failure() == Some(Unknown::Budget)),
            failure: contents.failure(),
            has_consumers: contents.has_consumers(),
        }
    }

    pub(super) fn map_raw_reads(&mut self, rewrites: Vec<RewrittenRead>) {
        for read in rewrites {
            let fact = *self
                .reads
                .get(&(read.function, read.original))
                .expect("raw collection read has no original contents fact");
            let previous = self.reads.insert((read.function, read.replacement), fact);
            assert!(
                previous.is_none(),
                "raw collection read reused a proof identity"
            );
        }
    }

    pub(super) fn prepare(self, program: &Program) -> CleanupPlan {
        let mut report = Report {
            allocations: self.allocations,
            failure: self.failure,
            visits: self.visits,
            budget_exhaustions: self.exhausted,
            ..Report::default()
        };
        let allocated: FxHashSet<_> = report
            .allocations
            .iter()
            .filter(|_| self.has_consumers)
            .map(|row| row.function)
            .collect();
        let mut functions = Vec::with_capacity(program.funcs.len());
        for (index, function) in program.funcs.iter().enumerate() {
            let read = |id| self.reads.get(&(index, id)).copied();
            let mut proved_read = false;
            for &id in function.blocks.iter().flat_map(|block| &block.ops) {
                if matches!(&function.value(id).kind,
                    OpKind::Call { callee: Callee::External(name), .. }
                        if matches!(tables::slot_role(name), Some(SlotRole::Read { slot: CollectionSlot::Value, .. })))
                    && let Some(fact) = read(id)
                {
                    report.reads.push(Read {
                        function: function.name.clone(),
                        value: id,
                        origin: function.value(id).origin.clone(),
                        fact,
                    });
                    proved_read |= fact.is_inert();
                }
            }
            let facts = (allocated.contains(&index) || proved_read).then(|| {
                let facts = FunctionFacts::of(function, read);
                report.visits += facts.visits;
                report.budget_exhaustions += facts.budget_exhaustions;
                facts
            });
            functions.push((function.values.len(), facts));
        }
        CleanupPlan { functions, report }
    }
}

pub(super) struct CleanupPlan {
    functions: Vec<(usize, Option<FunctionFacts>)>,
    report: Report,
}

/// Only remove operations whose actual SSA payload cannot affect a reference
/// count. Generic scalar retain/release does not collect or run a finalizer.
pub(super) fn elide(program: &mut Program, plan: CleanupPlan) -> Report {
    let CleanupPlan {
        functions,
        mut report,
    } = plan;
    assert_eq!(program.funcs.len(), functions.len());
    for (function, (old_len, facts)) in program.funcs.iter_mut().zip(functions) {
        let Some(facts) = facts else { continue };
        let values = &function.values;
        for (index, block) in function.blocks.iter_mut().enumerate() {
            let mut remove = rustc_hash::FxHashSet::default();
            for (position, &id) in block.ops.iter().enumerate() {
                let (operand, cleanup) = match values[id.0 as usize].kind {
                    OpKind::Retain(value) => (value, Cleanup::Retain),
                    OpKind::Release(value) => (value, Cleanup::Release),
                    _ => continue,
                };
                let op = &values[operand.0 as usize];
                if op.ty != HirType::Erased {
                    continue;
                }
                if operand.0 as usize >= old_len {
                    // Counting loads old slot contents to release them. The
                    // pre-counting proof has no observation of these loads.
                    assert!(
                        matches!(
                            op.kind,
                            OpKind::FieldGet { .. }
                                | OpKind::ArrayGet { .. }
                                | OpKind::GlobalGet(_)
                        ),
                        "counting introduced an unmapped erased operand {operand:?}"
                    );
                    continue;
                }
                if !facts.value(operand).is_inert() {
                    continue;
                }
                remove.insert(id);
                report.elisions.push(Elision {
                    function: function.name.clone(),
                    block: BlockId(u32::try_from(index).unwrap_or(u32::MAX)),
                    operation: id,
                    operand,
                    before: block.ops.get(position + 1).copied(),
                    cleanup,
                });
                if id.0 as usize >= old_len {
                    match cleanup {
                        Cleanup::Retain => report.inserted_retains_removed += 1,
                        Cleanup::Release => report.inserted_releases_removed += 1,
                    }
                }
            }
            block.ops.retain(|id| !remove.contains(id));
        }
    }
    report
}

/// Possible payload kinds, using the one tag numbering in `hir::tags`.
/// Reference masks include managed objects and foreign handles; neither is
/// licensed inert. A broad reference mask proves no particular payload kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Tags(u32);

impl Tags {
    pub const NUMBER: Self = Self(1 << super::tags::NUMBER);
    pub const BOOLEAN: Self = Self(1 << super::tags::BOOLEAN);
    pub const NULL: Self = Self(1 << super::tags::NULL);
    pub const UNDEFINED: Self = Self(1 << super::tags::UNDEFINED);
    pub const STRING: Self = Self(1 << super::tags::STRING);
    pub const FUNCTION: Self = Self(1 << super::tags::FUNCTION);
    pub const SYMBOL: Self = Self(1 << super::tags::SYMBOL);
    pub const OBJECT: Self = Self(1 << super::tags::OBJECT);
    pub const BIGINT: Self = Self(1 << super::tags::BIGINT);
    pub const HANDLE_GOBJECT: Self = Self(1 << super::tags::HANDLE_GOBJECT);
    pub const HANDLE_OBJC: Self = Self(1 << super::tags::HANDLE_OBJC);
    pub const HANDLE_COM: Self = Self(1 << super::tags::HANDLE_COM);
    pub const HANDLE_HOST: Self = Self(1 << super::tags::HANDLE_HOST);
    pub const MANAGED: Self = Self::STRING
        .union(Self::FUNCTION)
        .union(Self::SYMBOL)
        .union(Self::OBJECT)
        .union(Self::BIGINT);
    pub const FOREIGN: Self =
        Self(((1 << super::tags::HANDLE_BLOCK_SIZE) - 1) << super::tags::HANDLE_BLOCK);
    pub const REFERENCE: Self = Self::MANAGED.union(Self::FOREIGN);

    #[must_use]
    pub const fn from_runtime(tag: u32) -> Option<Self> {
        let all = Self::REFERENCE
            .union(Self::NUMBER)
            .union(Self::BOOLEAN)
            .union(Self::NULL)
            .union(Self::UNDEFINED);
        if tag < u32::BITS && all.0 & (1 << tag) != 0 {
            Some(Self(1 << tag))
        } else {
            None
        }
    }

    pub fn names(self) -> impl Iterator<Item = &'static str> {
        let named_foreign = Self::HANDLE_GOBJECT
            .union(Self::HANDLE_OBJC)
            .union(Self::HANDLE_COM)
            .union(Self::HANDLE_HOST);
        [
            (Self::NUMBER, "number"),
            (Self::BOOLEAN, "boolean"),
            (Self::NULL, "null"),
            (Self::UNDEFINED, "undefined"),
            (Self::STRING, "string"),
            (Self::FUNCTION, "function"),
            (Self::SYMBOL, "symbol"),
            (Self::OBJECT, "object"),
            (Self::BIGINT, "bigint"),
            (Self::HANDLE_GOBJECT, "gobject"),
            (Self::HANDLE_OBJC, "objc"),
            (Self::HANDLE_COM, "com"),
            (Self::HANDLE_HOST, "host"),
        ]
        .into_iter()
        .filter_map(move |(tag, name)| self.contains(tag).then_some(name))
        .chain(
            self.intersects(Self::FOREIGN.without(named_foreign))
                .then_some("other-foreign"),
        )
    }

    #[must_use]
    pub const fn union(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }

    #[must_use]
    pub const fn contains(self, other: Self) -> bool {
        self.0 & other.0 == other.0
    }

    #[must_use]
    pub const fn intersects(self, other: Self) -> bool {
        self.0 & other.0 != 0
    }

    #[must_use]
    pub const fn intersect(self, other: Self) -> Self {
        Self(self.0 & other.0)
    }

    #[must_use]
    pub const fn without(self, other: Self) -> Self {
        Self(self.0 & !other.0)
    }

    #[must_use]
    pub const fn is_inert(self) -> bool {
        self.0 != 0 && self.0 & Self::REFERENCE.0 == 0
    }
}

/// Failed proof, exposed with a read's origin in the prepared report.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unknown {
    NotAnalysed,
    ExternalValue,
    OpenWriterSet,
    AmbiguousIdentity,
    EscapingIdentity,
    RecursiveValue,
    Budget,
}

impl Unknown {
    #[must_use]
    pub const fn reason(self) -> &'static str {
        match self {
            Self::NotAnalysed => "not analysed",
            Self::ExternalValue => "external or unresolved value",
            Self::OpenWriterSet => "not every writer is known",
            Self::AmbiguousIdentity => "not one closed fresh identity",
            Self::EscapingIdentity => "identity escapes the closed writer scope",
            Self::RecursiveValue => "recursive value proof is unresolved",
            Self::Budget => "content proof budget exhausted",
        }
    }
}

/// One answer for both tag and numeric consumers. The number component is the
/// existing core lattice, not a second account of JavaScript arithmetic.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ValueFact {
    Unknown(Unknown),
    Known { tags: Tags, numbers: Facts },
}

impl ValueFact {
    pub(crate) const fn empty() -> Self {
        Self::Known {
            tags: Tags(0),
            numbers: Facts::BOTTOM,
        }
    }

    pub(crate) fn same_value_zero_key(self) -> Self {
        match self {
            Self::Known { tags, mut numbers } => {
                numbers.maybe_negative_zero = false;
                Self::Known { tags, numbers }
            }
            unknown @ Self::Unknown(_) => unknown,
        }
    }

    /// Every possible tag must be allowed, and an empty payload does not
    /// vacuously license any particular representation or operation.
    #[must_use]
    pub const fn has_only(self, allowed: Tags) -> bool {
        matches!(self, Self::Known { tags, .. } if tags.0 != 0 && tags.0 & !allowed.0 == 0)
    }

    #[must_use]
    pub const fn number(numbers: Facts) -> Self {
        Self::Known {
            tags: Tags::NUMBER,
            numbers,
        }
    }

    #[must_use]
    pub const fn undefined() -> Self {
        Self::Known {
            tags: Tags::UNDEFINED,
            numbers: Facts::BOTTOM,
        }
    }

    #[must_use]
    pub fn join(self, other: Self) -> Self {
        match (self, other) {
            (Self::Unknown(why), _) | (_, Self::Unknown(why)) => Self::Unknown(why),
            (
                Self::Known {
                    tags: a,
                    numbers: x,
                },
                Self::Known {
                    tags: b,
                    numbers: y,
                },
            ) => Self::Known {
                tags: a.union(b),
                numbers: x.join(y),
            },
        }
    }

    #[must_use]
    pub const fn is_inert(self) -> bool {
        matches!(self, Self::Known { tags, .. } if tags.is_inert())
    }

    /// The double a value of this fact reads as: its numbers when it can
    /// only be one, and any number otherwise.
    #[must_use]
    pub fn as_number(self) -> Self {
        Self::number(self.numeric().unwrap_or(Facts::TOP))
    }

    /// Every alternative must be numeric. A Map's absent result or an array
    /// hole cannot disappear merely because the numeric subset is bounded.
    #[must_use]
    pub fn numeric(self) -> Option<Facts> {
        match self {
            Self::Known {
                tags: Tags::NUMBER,
                numbers,
            } => Some(numbers),
            _ => None,
        }
    }
}

impl std::fmt::Display for ValueFact {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Unknown(why) => write!(f, "Unknown({})", why.reason()),
            Self::Known { tags, numbers } => {
                let mut separator = "";
                for name in tags.names() {
                    write!(f, "{separator}{name}")?;
                    separator = "|";
                }
                if separator.is_empty() {
                    write!(f, "empty")?;
                }
                if tags.contains(Tags::NUMBER) {
                    write!(
                        f,
                        "; numbers=[{}, {}], whole={}, NaN={}, -0={}",
                        numbers.lo,
                        numbers.hi,
                        numbers.whole,
                        numbers.maybe_nan,
                        numbers.maybe_negative_zero
                    )?;
                }
                Ok(())
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Facts, Tags, Unknown, ValueFact};

    #[test]
    fn report_keeps_absence_and_failed_proofs_visible() {
        assert_eq!(
            ValueFact::Unknown(Unknown::OpenWriterSet).to_string(),
            "Unknown(not every writer is known)"
        );
        let number = ValueFact::number(Facts::constant(-0.0));
        let text = number.join(ValueFact::undefined()).to_string();
        assert!(text.starts_with("number|undefined; numbers="));
        assert!(text.ends_with("-0=true"));
    }

    #[test]
    fn absence_is_inert_but_not_a_numeric_proof() {
        let stored = ValueFact::number(Facts::new(1.0, 4.0, true, false, false));
        let read = stored.join(ValueFact::undefined());
        assert!(read.is_inert());
        assert!(read.numeric().is_none());
        assert_eq!(stored.numeric().map(|n| (n.lo, n.hi)), Some((1.0, 4.0)));
    }

    #[test]
    fn every_writer_contributes_including_a_managed_wider_alias() {
        let scalar = ValueFact::number(Facts::TOP);
        let managed = ValueFact::Known {
            tags: Tags::MANAGED,
            numbers: Facts::BOTTOM,
        };
        assert!(!scalar.join(managed).is_inert());
        assert!(scalar.join(managed).numeric().is_none());
    }

    #[test]
    fn unknown_writers_never_recover_after_a_later_scalar_store() {
        let unknown = ValueFact::Unknown(Unknown::OpenWriterSet);
        let scalar = ValueFact::number(Facts::TOP);
        assert_eq!(unknown.join(scalar), unknown);
        assert_eq!(scalar.join(unknown), unknown);
        assert!(!unknown.is_inert());
    }

    #[test]
    fn numeric_flags_are_not_discarded_by_the_tag_proof() {
        let zero = ValueFact::number(Facts::new(0.0, 0.0, true, false, true));
        let nan = ValueFact::number(Facts::TOP);
        assert!(zero.numeric().is_some_and(|n| n.maybe_negative_zero));
        assert!(zero.join(nan).numeric().is_some_and(|n| n.maybe_nan));
        assert!(zero.is_inert());
    }

    #[test]
    fn narrow_kind_licences_require_the_whole_nonempty_tag_set() {
        let string = ValueFact::Known {
            tags: Tags::STRING,
            numbers: Facts::BOTTOM,
        };
        assert!(string.has_only(Tags::STRING));
        assert!(!string.join(ValueFact::undefined()).has_only(Tags::STRING));
        assert!(
            !ValueFact::Known {
                tags: Tags::REFERENCE,
                numbers: Facts::BOTTOM
            }
            .has_only(Tags::STRING)
        );
        assert!(
            !ValueFact::Known {
                tags: Tags(0),
                numbers: Facts::BOTTOM
            }
            .has_only(Tags::STRING)
        );
        assert!(!ValueFact::Unknown(Unknown::OpenWriterSet).has_only(Tags::STRING));
    }

    #[test]
    fn precise_reference_tags_keep_every_reference_counted() {
        for tag in [
            super::super::tags::STRING,
            super::super::tags::FUNCTION,
            super::super::tags::SYMBOL,
            super::super::tags::OBJECT,
            super::super::tags::BIGINT,
            super::super::tags::HANDLE_GOBJECT,
            super::super::tags::HANDLE_OBJC,
            super::super::tags::HANDLE_COM,
            super::super::tags::HANDLE_HOST,
        ] {
            let tags = Tags::from_runtime(tag).expect("known runtime tag");
            assert!(!tags.is_inert());
            assert!(Tags::REFERENCE.contains(tags));
        }
        assert_eq!(Tags::from_runtime(32), None);
    }
}
