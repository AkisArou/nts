//! Void callback entries, only for layouts reaching a timer/reaction reader.
pub use nts_core::hir::native_dispatch::callback_slot_argument as slot_argument;
use nts_core::hir::{Func, HirType, Layout, ManagedType, OpKind, Program, ValueId};
use nts_semantic_schema::Origin;
use rustc_hash::{FxHashMap, FxHashSet};
use std::collections::{BTreeMap, BTreeSet, VecDeque};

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
        let functions: FxHashMap<_, _> = program
            .funcs
            .iter()
            .map(|function| (function.name.as_str(), function))
            .collect();
        let (children, roots) = callback_roots(program);
        let (columns, raw_span) = callback_columns(program, &roots);
        let mut result = Self {
            columns,
            raw_span,
            entries: FxHashMap::default(),
            adapters: Vec::new(),
            errors: Vec::new(),
            rows: FxHashMap::default(),
        };
        let mut seen = FxHashSet::default();
        let mut identities = FxHashMap::<(&str, bool), usize>::default();
        let mut roots: Vec<_> = roots
            .into_iter()
            .flat_map(|(slot, roots)| roots.into_iter().map(move |root| (slot, root)))
            .collect();
        roots.sort_unstable_by_key(|&(slot, at)| (slot, program.layouts[at].name.as_str()));
        let mut pending = VecDeque::from(roots);
        while let Some((slot, at)) = pending.pop_front() {
            if !seen.insert((slot, at)) {
                continue;
            }
            pending.extend(children[at].iter().map(|child| (slot, *child)));
            let layout = &program.layouts[at];
            let Some(column) = result.column(slot) else {
                continue;
            };
            let Some(function) = layout
                .methods
                .get(&slot)
                .map(String::as_str)
                .and_then(|name| functions.get(name))
                .copied()
            else {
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
            let Some((called, uniform)) = omitted_call(program, layout, function, &functions)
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

fn callback_type(function: &Func, mut value: ValueId) -> Option<nts_semantic_schema::TypeId> {
    let mut seen = FxHashSet::default();
    while seen.insert(value) {
        let op = function.value(value);
        if let HirType::Managed(ManagedType::Object(ty)) = op.ty {
            return Some(ty);
        }
        if let OpKind::Erase {
            value: original, ..
        } = op.kind
        {
            value = original;
        } else {
            return None;
        }
    }
    None
}

type Roots = BTreeMap<u32, BTreeSet<usize>>;

fn callback_columns(program: &Program, roots: &Roots) -> (BTreeMap<u32, u32>, usize) {
    if let Some(plan) = &program.native_dispatch {
        let columns = roots
            .keys()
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
    let columns: BTreeMap<_, _> = roots
        .keys()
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

fn callback_roots(program: &Program) -> (Vec<Vec<usize>>, Roots) {
    let by_type: FxHashMap<_, _> = program
        .layouts
        .iter()
        .enumerate()
        .flat_map(|(at, layout)| layout.types.iter().map(move |ty| (*ty, at)))
        .collect();
    let mut children = vec![Vec::new(); program.layouts.len()];
    for (at, layout) in program.layouts.iter().enumerate() {
        for base in layout.base.iter().chain(&layout.interfaces) {
            if let Some(parent) = by_type.get(base) {
                children[*parent].push(at);
            }
        }
    }
    for children in &mut children {
        children.sort_unstable_by_key(|&at| program.layouts[at].name.as_str());
    }
    let mut roots = BTreeMap::<u32, BTreeSet<usize>>::new();
    for function in &program.funcs {
        for value in function.blocks.iter().flat_map(|block| &block.ops) {
            let pair = match &function.value(*value).kind {
                OpKind::PromiseSubscribe { reaction, slot, .. } => Some((*reaction, *slot)),
                OpKind::Call { callee, args, .. } => slot_argument(callee).and_then(|at| {
                    let slot = args.get(at)?;
                    let OpKind::DispatchSlot(slot) = function.value(*slot).kind else {
                        return None;
                    };
                    Some((*args.first()?, slot))
                }),
                _ => None,
            };
            if let Some((callback, slot)) = pair {
                let ty = callback_type(function, callback);
                if let Some(at) = ty.and_then(|ty| by_type.get(&ty)) {
                    roots.entry(slot).or_default().insert(*at);
                }
            }
        }
    }
    (children, roots)
}

fn omitted_call<'a>(
    program: &Program,
    layout: &Layout,
    function: &'a Func,
    functions: &FxHashMap<&str, &'a Func>,
) -> Option<(&'a Func, bool)> {
    if function.params.len() == 1 {
        return Some((function, false));
    }
    let entry = program
        .erased_call_slot
        .and_then(|slot| layout.methods.get(&slot))
        .map(String::as_str)
        .and_then(|name| functions.get(name))
        .copied()?;
    (entry.return_type == HirType::Erased
        && entry
            .params
            .iter()
            .skip(1)
            .all(|param| param.ty == HirType::Erased))
    .then_some((entry, true))
}
