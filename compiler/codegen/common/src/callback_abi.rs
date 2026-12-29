//! Void callback entries, only for layouts reaching a timer/reaction reader.
use nts_core::hir::native_dispatch::callbacks;
pub use nts_core::hir::native_dispatch::callbacks::slot_argument;
use nts_core::hir::{Func, HirType, Layout, Program};
use nts_semantic_schema::Origin;
use rustc_hash::FxHashMap;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug)]
pub struct Adapter<'a> {
    pub name: String,
    pub function: &'a Func,
    pub uniform: bool,
    /// Dispatch entries use core's owned-result convention. An ignored
    /// counted answer therefore belongs to this adapter, including a borrowed
    /// source expression whose dispatch body retained it on return.
    pub release: Option<crate::counting::Counter>,
}

#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
enum Row<'a> {
    Source(&'a str),
    Adapter(usize),
}

#[derive(Debug, Clone, Copy)]
enum Binding<'a> {
    Direct(&'a Func),
    Adapter(usize),
}

#[derive(Debug)]
pub struct Callbacks<'a> {
    columns: BTreeMap<u32, u32>,
    raw_span: usize,
    entries: FxHashMap<&'a str, BTreeMap<u32, Binding<'a>>>,
    adapters: Vec<Adapter<'a>>,
    errors: Vec<(Origin, String)>,
    rows: FxHashMap<&'a str, usize>,
}

impl<'a> Callbacks<'a> {
    #[must_use]
    pub fn new(program: &'a Program) -> Self {
        let reached = callbacks::Callbacks::of(program);
        let (columns, raw_span) = callback_columns(program, &reached.slots);
        let mut result = Self {
            columns,
            raw_span,
            entries: FxHashMap::default(),
            adapters: Vec::new(),
            errors: Vec::new(),
            rows: FxHashMap::default(),
        };
        let mut identities = FxHashMap::<(&str, bool), usize>::default();
        for &callback in &reached.bodies {
            let callbacks::Callback {
                slot,
                layout,
                function,
            } = callback;
            let Some(column) = result.column(slot) else {
                continue;
            };
            if function.params.len() == 1 && function.return_type == HirType::Void {
                result
                    .entries
                    .entry(layout.name.as_str())
                    .or_default()
                    .insert(column, Binding::Direct(function));
                continue;
            }
            let Some(callbacks::Entry {
                function: called,
                uniform,
            }) = reached.entry(callback)
            else {
                result.errors.push((
                    function.origin.clone(),
                    "a timer callback has no published entry admitting its omitted arguments"
                        .to_owned(),
                ));
                continue;
            };
            let key = (called.name.as_str(), uniform);
            let release = if program.provider == nts_core::hir::Memory::ReferenceCounting
                && called.return_type.is_counted()
            {
                match crate::counting::counter(&called.return_type) {
                    Ok(counter) => Some(counter),
                    Err(why) => {
                        result.errors.push((called.origin.clone(), why.to_owned()));
                        continue;
                    }
                }
            } else {
                None
            };
            let next = identities.len();
            let index = *identities.entry(key).or_insert_with(|| {
                result.adapters.push(Adapter {
                    name: format!("__nts_timer_{next}"),
                    function: called,
                    uniform,
                    release,
                });
                next
            });
            // Store the actual called Func identity; the adapter index is
            // indexed separately so no readable symbol can impersonate it.
            result
                .entries
                .entry(layout.name.as_str())
                .or_default()
                .insert(column, Binding::Adapter(index));
        }
        result.index_rows(program);
        result
    }

    fn index_rows(&mut self, program: &'a Program) {
        if self.columns.is_empty() {
            return;
        }
        let mut by_layout = Vec::new();
        let mut distinct = BTreeSet::new();
        for layout in &program.layouts {
            let Ok(methods) = program.native_methods(layout) else {
                continue;
            };
            let mut row: Vec<_> = methods
                .into_iter()
                .map(|name| name.map(Row::Source))
                .collect();
            self.fill_row(layout, &mut row, |function, adapter| {
                Some(adapter.map_or(Row::Source(function.name.as_str()), Row::Adapter))
            });
            if row.iter().any(Option::is_some) {
                distinct.insert(row.clone());
                by_layout.push((layout.name.as_str(), row));
            }
        }
        let indexes: BTreeMap<_, _> = distinct
            .into_iter()
            .enumerate()
            .map(|(at, row)| (row, at))
            .collect();
        for (layout, row) in by_layout {
            self.rows.insert(layout, indexes[&row]);
        }
    }

    #[must_use]
    pub fn row_index(&self, layout: &Layout) -> Option<usize> {
        self.rows.get(layout.name.as_str()).copied()
    }

    #[must_use]
    pub fn column(&self, selector: u32) -> Option<u32> {
        self.columns.get(&selector).copied()
    }

    pub fn fill_row<T: Clone>(
        &self,
        layout: &Layout,
        row: &mut Vec<Option<T>>,
        mut entry: impl FnMut(&'a Func, Option<usize>) -> Option<T>,
    ) {
        if row.len() < self.raw_span {
            row.resize(self.raw_span, None);
        }
        for (&column, &binding) in self.entries.get(layout.name.as_str()).into_iter().flatten() {
            if row.len() <= column as usize {
                row.resize(column as usize + 1, None);
            }
            row[column as usize] = match binding {
                Binding::Direct(function) => entry(function, None),
                Binding::Adapter(at) => entry(self.adapters[at].function, Some(at)),
            };
        }
    }

    #[must_use]
    pub fn has_columns(&self) -> bool {
        !self.columns.is_empty()
    }

    #[must_use]
    pub fn adapters(&self) -> &[Adapter<'a>] {
        &self.adapters
    }
    pub fn foreign_counters(&self) -> impl Iterator<Item = nts_core::hir::native::Counting> + '_ {
        self.adapters
            .iter()
            .filter_map(|adapter| match adapter.release {
                Some(crate::counting::Counter::Foreign(counting)) => Some(counting),
                _ => None,
            })
    }
    pub fn errors(&self) -> impl Iterator<Item = (&Origin, &str)> {
        self.errors
            .iter()
            .map(|(origin, reason)| (origin, reason.as_str()))
    }
}

fn callback_columns(program: &Program, slots: &BTreeSet<u32>) -> (BTreeMap<u32, u32>, usize) {
    if let Some(plan) = &program.native_dispatch {
        let columns = slots
            .iter()
            .filter_map(|&slot| plan.callback_column(slot).map(|column| (slot, column)))
            .collect();
        return (columns, 0);
    }
    // Raw HIR has no receiver certificate or reserved prefix. Preserve its
    // full callback tail on that emission route.
    let width = program
        .layouts
        .iter()
        .map(Layout::raw_method_span)
        .max()
        .unwrap_or(0);
    let columns: BTreeMap<_, _> = slots
        .iter()
        .enumerate()
        .filter_map(|(at, &slot)| {
            let column = u32::try_from(width.checked_add(at)?).ok()?;
            Some((slot, column))
        })
        .collect();
    let span = columns
        .last_key_value()
        .map_or(0, |(_, &column)| column as usize + 1);
    (columns, span)
}
