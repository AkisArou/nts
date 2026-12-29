//! The bodies a host calls with no arguments: a timer's, a job's and a
//! reaction's.
//!
//! One answer for the two that need it. Each native backend writes a table
//! column of entries a host can call through a void ABI, and the projection
//! keeps the bodies those entries call although no dispatch reads them.

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use rustc_hash::{FxHashMap, FxHashSet};

use super::super::{Callee, Func, HirType, Layout, ManagedType, OpKind, Program, TypeId, ValueId};

/// The slot argument of helpers that invoke a timer or job with a void ABI.
#[must_use]
pub fn slot_argument(callee: &Callee) -> Option<usize> {
    match callee {
        Callee::External(name)
            if matches!(name.as_str(), "nts_set_timeout" | "nts_enqueue_job") =>
        {
            Some(1)
        }
        _ => None,
    }
}

/// One layout's body for a selector a host calls it through.
#[derive(Debug, Clone, Copy)]
pub struct Callback<'a> {
    pub slot: u32,
    pub layout: &'a Layout,
    pub function: &'a Func,
}

/// The entry a host's call reaches: the body itself where it takes nothing,
/// else the closure's uniform entry, whose every argument can be `undefined`.
#[derive(Debug, Clone, Copy)]
pub struct Entry<'a> {
    pub function: &'a Func,
    /// Whether the arguments the host leaves out are passed as `undefined`.
    pub uniform: bool,
}

/// Every callback of the program, and the selectors they are called through.
#[derive(Debug)]
pub struct Callbacks<'a> {
    pub slots: BTreeSet<u32>,
    pub bodies: Vec<Callback<'a>>,
    functions: FxHashMap<&'a str, &'a Func>,
    uniform: Option<u32>,
}

impl<'a> Callbacks<'a> {
    #[must_use]
    pub fn of(program: &'a Program) -> Self {
        let functions: FxHashMap<_, _> = program
            .funcs
            .iter()
            .map(|function| (function.name.as_str(), function))
            .collect();
        let (children, roots) = roots(program);
        let slots = roots.keys().copied().collect();
        let mut order: Vec<_> = roots
            .into_iter()
            .flat_map(|(slot, roots)| roots.into_iter().map(move |root| (slot, root)))
            .collect();
        order.sort_unstable_by_key(|&(slot, at)| (slot, program.layouts[at].name.as_str()));
        let mut pending = VecDeque::from(order);
        let mut seen = FxHashSet::default();
        let mut bodies = Vec::new();
        while let Some((slot, at)) = pending.pop_front() {
            if !seen.insert((slot, at)) {
                continue;
            }
            pending.extend(children[at].iter().map(|child| (slot, *child)));
            let layout = &program.layouts[at];
            if let Some(&function) = layout
                .methods
                .get(&slot)
                .and_then(|name| functions.get(name.as_str()))
            {
                bodies.push(Callback {
                    slot,
                    layout,
                    function,
                });
            }
        }
        Self {
            slots,
            bodies,
            functions,
            uniform: program.erased_call_slot,
        }
    }

    /// The entry a host's call of `callback` reaches, or `None` where its
    /// parameters admit no omission.
    #[must_use]
    pub fn entry(&self, callback: Callback<'a>) -> Option<Entry<'a>> {
        if callback.function.params.len() == 1 {
            return Some(Entry {
                function: callback.function,
                uniform: false,
            });
        }
        let entry = self
            .uniform
            .and_then(|slot| callback.layout.methods.get(&slot))
            .and_then(|name| self.functions.get(name.as_str()))
            .copied()?;
        (entry.return_type == HirType::Erased
            && entry
                .params
                .iter()
                .skip(1)
                .all(|param| param.ty == HirType::Erased))
        .then_some(Entry {
            function: entry,
            uniform: true,
        })
    }
}

fn callback_type(function: &Func, mut value: ValueId) -> Option<TypeId> {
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

/// The layouts a host's callback is stated at, by selector, and every
/// layout's descendants, which a value of it can be.
fn roots(program: &Program) -> (Vec<Vec<usize>>, Roots) {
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
