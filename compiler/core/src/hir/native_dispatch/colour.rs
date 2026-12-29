//! Receiver domains and the incidences used to assign and verify native columns.

use std::cmp::Reverse;
use std::collections::BTreeMap;

use rustc_hash::{FxHashMap, FxHashSet};

use super::super::fields::LayoutIndex;
use super::super::{Callee, HirType, ManagedType, OpKind, Program, TypeId, ValueId, class_sets};
use super::NativeDispatch;

#[derive(Default)]
struct Reads {
    layouts: FxHashSet<usize>,
    faces: FxHashSet<TypeId>,
    unknown: bool,
}

impl Reads {
    fn include(&mut self, layouts: Option<&[usize]>) {
        if self.unknown {
            return;
        }
        if let Some(layouts) = layouts {
            self.layouts.extend(layouts);
        } else {
            self.unknown = true;
            self.layouts.clear();
            self.faces.clear();
        }
    }
}

#[derive(Default)]
struct Selector {
    fixed: bool,
    reads: Reads,
    writes: Vec<usize>,
}

#[derive(Default)]
pub(super) struct LayoutIncidence {
    pub(super) writes: Vec<u32>,
    readers: Vec<u32>,
    callbacks: Vec<u32>,
}

pub(super) struct Incidences {
    closure: u32,
    selectors: BTreeMap<u32, Selector>,
    callbacks: BTreeMap<u32, Reads>,
    pub(super) layouts: Vec<LayoutIncidence>,
}

/// The lowering's complete receiver contract includes the face itself, both
/// kinds of structural owners, and the final hierarchy's descendants. The
/// latter also accounts for signature and entry layouts shaped after lowering
/// recorded its field-view authority.
struct Domains<'p> {
    program: &'p Program,
    index: LayoutIndex,
    children: Vec<Vec<usize>>,
    certified: FxHashMap<TypeId, Option<Vec<usize>>>,
    facts: Option<class_sets::Facts<'p>>,
}

impl<'p> Domains<'p> {
    fn new(program: &'p Program) -> Self {
        let index = LayoutIndex::build(program);
        let mut children = vec![Vec::new(); program.layouts.len()];
        for (at, layout) in program.layouts.iter().enumerate() {
            for parent in layout.base.iter().chain(&layout.interfaces) {
                if let Some(parent) = index.of_class(*parent) {
                    children[parent].push(at);
                }
            }
        }
        Self {
            program,
            index,
            children,
            certified: FxHashMap::default(),
            facts: None,
        }
    }

    fn include(&mut self, reads: &mut Reads, at: usize, receiver: Option<ValueId>) {
        if reads.unknown {
            return;
        }
        let Some(receiver) = receiver else {
            reads.include(None);
            return;
        };
        let facts = self
            .facts
            .get_or_insert_with(|| class_sets::Facts::for_native_dispatch(self.program));
        if let Some(classes) = facts.receiver_classes(at, receiver) {
            let layouts: Option<Vec<_>> = classes
                .into_iter()
                .map(|class| self.index.of_class(class))
                .collect();
            if let Some(layouts) = layouts {
                reads.include(Some(&layouts));
                return;
            }
        }
        let HirType::Managed(ManagedType::Object(ty)) = self.program.funcs[at].value(receiver).ty
        else {
            reads.include(None);
            return;
        };
        if !reads.faces.insert(ty) {
            return;
        }
        let domain = self.certified.entry(ty).or_insert_with(|| {
            let access = &self.program.interface_access;
            let own = self.index.of_class(ty)?;
            let mut pending = vec![own];
            for &owner in access
                .prefix_receivers(ty)?
                .iter()
                .chain(access.other_receivers(ty)?)
            {
                pending.push(self.index.of_class(owner)?);
            }
            let mut seen = FxHashSet::default();
            while let Some(at) = pending.pop() {
                if seen.insert(at) {
                    pending.extend(&self.children[at]);
                }
            }
            Some(seen.into_iter().collect())
        });
        reads.include(domain.as_deref());
    }
}

impl Incidences {
    pub(super) fn collect(program: &Program) -> Self {
        let closure = super::super::closure_call_slot(program);
        let mut selectors = BTreeMap::<u32, Selector>::new();
        let closure_reader = selectors.entry(closure).or_default();
        closure_reader.fixed = true;
        closure_reader.reads.include(None);
        let mut callbacks = BTreeMap::<u32, Reads>::new();
        let mut domains = Domains::new(program);
        for (at, func) in program.funcs.iter().enumerate() {
            for op in func
                .blocks
                .iter()
                .flat_map(|block| &block.ops)
                .map(|id| func.value(*id))
            {
                match &op.kind {
                    OpKind::Call {
                        callee: Callee::Virtual { slot, .. } | Callee::Closure { slot },
                        args,
                        ..
                    } => {
                        let reads = &mut selectors.entry(*slot).or_default().reads;
                        domains.include(reads, at, args.first().copied());
                    }
                    OpKind::Call { callee, args, .. } => {
                        if let Some(arg) =
                            super::callbacks::slot_argument(callee).and_then(|pos| args.get(pos))
                            && let OpKind::DispatchSlot(slot) = func.value(*arg).kind
                        {
                            domains.include(
                                callbacks.entry(slot).or_default(),
                                at,
                                args.first().copied(),
                            );
                        }
                    }
                    OpKind::PromiseSubscribe { reaction, slot, .. } => {
                        let selector = selectors.entry(*slot).or_default();
                        selector.fixed = true;
                        domains.include(&mut selector.reads, at, Some(*reaction));
                        domains.include(callbacks.entry(*slot).or_default(), at, Some(*reaction));
                    }
                    OpKind::DispatchSlot(slot) => {
                        // The numeric value can escape this function and be
                        // used by a host on a receiver the HIR does not name.
                        let selector = selectors.entry(*slot).or_default();
                        selector.fixed = true;
                        selector.reads.include(None);
                    }
                    // A dynamic NativeBridge reads the public closure slot.
                    _ => {}
                }
            }
        }
        let mut layouts: Vec<_> = (0..program.layouts.len())
            .map(|_| LayoutIncidence::default())
            .collect();
        for (at, layout) in program.layouts.iter().enumerate() {
            for &slot in layout.methods.keys() {
                if let Some(selector) = selectors.get_mut(&slot) {
                    selector.writes.push(at);
                    selector.reads.layouts.remove(&at);
                    layouts[at].writes.push(slot);
                }
            }
        }
        for (&slot, selector) in &selectors {
            for &at in &selector.reads.layouts {
                layouts[at].readers.push(slot);
            }
        }
        for (&slot, reads) in &callbacks {
            for &at in &reads.layouts {
                layouts[at].callbacks.push(slot);
            }
        }
        Self {
            closure,
            selectors,
            callbacks,
            layouts,
        }
    }

    fn fixed(&self) -> impl Iterator<Item = u32> + '_ {
        std::iter::once(self.closure).chain(
            self.selectors
                .iter()
                .filter_map(|(&slot, entry)| (slot != self.closure && entry.fixed).then_some(slot)),
        )
    }

    fn unresolved(&self) -> impl Iterator<Item = u32> + '_ {
        self.selectors
            .iter()
            .filter_map(|(&slot, entry)| (!entry.fixed && entry.reads.unknown).then_some(slot))
    }

    fn pressure(&self, selector: &Selector) -> usize {
        selector
            .writes
            .iter()
            .map(|&at| {
                let layout = &self.layouts[at];
                layout.writes.len() + layout.readers.len() - 1
            })
            .sum::<usize>()
            + selector
                .reads
                .layouts
                .iter()
                .map(|&at| self.layouts[at].writes.len())
                .sum::<usize>()
    }

    /// With tracing enabled, count every visit to a conflict candidate,
    /// including the selector itself and candidates with no assigned column.
    pub(super) fn assign<const TRACE: bool>(&self, table: &mut NativeDispatch) -> usize {
        let mut width = 0u32;
        for slot in self.fixed() {
            table.columns[slot as usize] = Some(width);
            width += 1;
        }
        for &slot in self.callbacks.keys() {
            table.callback_columns.insert(slot, width);
            width += 1;
        }
        for slot in self.unresolved() {
            table.columns[slot as usize] = Some(width);
            width += 1;
        }
        let first = width as usize;
        let mut order: Vec<_> = self
            .selectors
            .iter()
            .filter(|(_, selector)| !selector.fixed && !selector.reads.unknown)
            .map(|(&slot, selector)| (Reverse(self.pressure(selector)), slot))
            .collect();
        order.sort_unstable();
        let mut blocked = Vec::new();
        let mut conflict_probes = 0;
        for (at, (_, slot)) in order.into_iter().enumerate() {
            let stamp = at + 1;
            let selector = &self.selectors[&slot];
            let mut exclude = |other: &u32| {
                if TRACE {
                    conflict_probes += 1;
                }
                if let Some(column) = table.columns[*other as usize]
                    && column as usize >= first
                {
                    blocked[column as usize - first] = stamp;
                }
            };
            for &at in &selector.writes {
                let layout = &self.layouts[at];
                layout
                    .writes
                    .iter()
                    .chain(&layout.readers)
                    .for_each(&mut exclude);
            }
            for &at in &selector.reads.layouts {
                self.layouts[at].writes.iter().for_each(&mut exclude);
            }
            let local = blocked
                .iter()
                .position(|&seen| seen != stamp)
                .unwrap_or(blocked.len());
            if local == blocked.len() {
                blocked.push(0);
                width += 1;
            }
            table.columns[slot as usize] =
                Some(u32::try_from(first + local).expect("native column"));
        }
        table.width = width;
        conflict_probes
    }

    pub(super) fn selector_span(&self) -> usize {
        self.selectors
            .last_key_value()
            .map_or(0, |(&slot, _)| slot as usize + 1)
    }

    pub(super) fn global_span(&self, table: &NativeDispatch) -> usize {
        self.selectors
            .iter()
            .filter(|(_, selector)| selector.reads.unknown)
            .filter_map(|(&slot, _)| table.column(slot))
            .chain(
                self.callbacks
                    .iter()
                    .filter(|(_, reads)| reads.unknown)
                    .filter_map(|(&slot, _)| table.callback_column(slot)),
            )
            .max()
            .map_or(0, |column| column as usize + 1)
    }

    /// Check the submitted colouring rather than trusting its pressure order.
    /// A filled column has one owner on this layout. Missing readers may share
    /// the same null cell, but may never see another selector's body.
    pub(super) fn validate(&self, table: &NativeDispatch) -> Result<(), String> {
        let mut uses = FxHashMap::<u32, usize>::default();
        for (slot, &column) in (0u32..).zip(&table.columns) {
            if self.selectors.contains_key(&slot) != column.is_some() {
                return Err(format!(
                    "native selector {slot} disagrees with reader inventory"
                ));
            }
            if let Some(column) = column {
                *uses.entry(column).or_default() += 1;
            }
        }
        if table.columns.len() != self.selector_span()
            || !self.callbacks.keys().eq(table.callback_columns.keys())
        {
            return Err("native selector inventory is incomplete".to_owned());
        }
        for &column in table.callback_columns.values() {
            *uses.entry(column).or_default() += 1;
        }
        if uses.len() != table.width as usize || uses.keys().any(|&column| column >= table.width) {
            return Err("native columns must cover the row width".to_owned());
        }
        let prefix = self
            .fixed()
            .map(|slot| table.columns[slot as usize])
            .chain(
                self.callbacks
                    .keys()
                    .map(|slot| table.callback_column(*slot)),
            )
            .chain(self.unresolved().map(|slot| table.columns[slot as usize]));
        for (expected, actual) in (0u32..).zip(prefix) {
            if actual != Some(expected) || uses.get(&expected) != Some(&1) {
                return Err(format!(
                    "fixed or unresolved native column {expected} must be dedicated"
                ));
            }
        }
        Ok(())
    }

    pub(super) fn trace(
        &self,
        table: &NativeDispatch,
        conflict_probes: usize,
        elapsed: std::time::Duration,
    ) {
        let incidences = self
            .layouts
            .iter()
            .map(|row| row.writes.len() + row.readers.len() + row.callbacks.len())
            .sum::<usize>();
        eprintln!(
            "native dispatch: layouts={} selectors={} adapters={} unresolved={} width={} incidences={incidences} conflict-probes={conflict_probes} interned-cells={} colour-us={}",
            self.layouts.len(),
            self.selectors.len(),
            self.callbacks.len(),
            self.unresolved().count(),
            table.width,
            table.rows.iter().map(Vec::len).sum::<usize>(),
            elapsed.as_micros(),
        );
    }
}

impl LayoutIncidence {
    pub(super) fn observe(
        &self,
        table: &NativeDispatch,
        row: &mut Vec<Option<String>>,
        owners: &FxHashMap<u32, u32>,
    ) -> Result<(), String> {
        let mut span = row.len();
        for &slot in &self.readers {
            let column = table
                .column(slot)
                .ok_or_else(|| format!("no column for selector {slot}"))?;
            if let Some(owner) = owners.get(&column) {
                return Err(format!(
                    "selector {slot} observes selector {owner} in column {column}"
                ));
            }
            span = span.max(column as usize + 1);
        }
        for &slot in &self.callbacks {
            let column = table
                .callback_column(slot)
                .ok_or_else(|| format!("no adapter column for selector {slot}"))?;
            span = span.max(column as usize + 1);
        }
        row.resize(span, None);
        Ok(())
    }
}
