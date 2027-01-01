//! A read of a parsed tree has only JSON kinds while none of its aliases can
//! write another value into it. Follow the actual value slots in both
//! directions. A layout erased just to print or serialize it is unrelated
//! unless a call or storage edge connects it to the read.

use rustc_hash::{FxHashMap, FxHashSet};

use super::super::{
    Callee, Func, HirType, ManagedType, OpKind, Program, Terminator, ValueId, edge_arguments,
    lower, reachable, runtime, verify,
};

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct Site(usize, ValueId);

#[derive(Default)]
struct Edges {
    inputs: Vec<Site>,
    users: Vec<Site>,
    parsed: bool,
    external: bool,
    escapes: bool,
}

struct Entry {
    index: usize,
    params: Vec<(usize, ValueId)>,
    returned: Vec<ValueId>,
    parsed: bool,
}

impl Entry {
    fn of(index: usize, func: &Func) -> Self {
        let params = func
            .values
            .iter()
            .enumerate()
            .filter_map(|(at, op)| {
                let OpKind::Param(param) = op.kind else {
                    return None;
                };
                Some((
                    param as usize,
                    ValueId(u32::try_from(at).expect("HIR value limit")),
                ))
            })
            .collect();
        let returned = func
            .blocks
            .iter()
            .filter_map(|block| {
                let Terminator::Return(value) = block.terminator else {
                    return None;
                };
                value
            })
            .collect();
        let parsed = func.return_type == HirType::Erased && lower::reads_an_open_json(func);
        Self {
            index,
            params,
            returned,
            parsed,
        }
    }
}

#[derive(Default)]
pub(super) struct Sources {
    sites: FxHashMap<Site, Edges>,
}

impl Sources {
    pub(super) fn of(program: &Program) -> Self {
        let roots = program.roots.as_ref().map_or(
            reachable::Roots::EveryExport,
            reachable::OwnedRoots::as_roots,
        );
        let outward: FxHashSet<_> = reachable::root_names(program, roots)
            .into_iter()
            .chain(reachable::callback_names(program))
            .collect();
        let dispatched: FxHashSet<_> = program.slot_targets().into_values().flatten().collect();
        let functions: FxHashMap<_, _> = program
            .funcs
            .iter()
            .enumerate()
            .map(|(index, func)| (func.name.as_str(), Entry::of(index, func)))
            .collect();
        let mut sources = Self::default();
        for (index, func) in program.funcs.iter().enumerate() {
            let open = outward.contains(func.name.as_str()) || dispatched.contains(&index);
            if open {
                for &(_, param) in &functions[func.name.as_str()].params {
                    sources.at(Site(index, param)).external = true;
                }
            }
            for block in &func.blocks {
                for &id in &block.ops {
                    let site = Site(index, id);
                    sources.operation(site, func, &functions);
                    if let OpKind::Await {
                        rejects_to: Some(rejection),
                        ..
                    } = &func.value(id).kind
                    {
                        for &param in &func.blocks[rejection.handler.0 as usize].params {
                            sources.at(Site(index, param)).external = true;
                        }
                    }
                }
                if let Terminator::Return(Some(value)) = block.terminator
                    && open
                {
                    sources.at(Site(index, value)).escapes = true;
                }
                for (target, args) in block
                    .terminator
                    .successors()
                    .into_iter()
                    .zip(edge_arguments(&block.terminator))
                {
                    for (&param, &arg) in func.blocks[target.0 as usize].params.iter().zip(args) {
                        sources.connect(Site(index, arg), Site(index, param));
                    }
                }
            }
        }
        sources
    }

    fn at(&mut self, site: Site) -> &mut Edges {
        self.sites.entry(site).or_default()
    }

    fn connect(&mut self, from: Site, into: Site) {
        self.at(from).users.push(into);
        self.at(into).inputs.push(from);
    }

    fn operation(&mut self, site: Site, func: &Func, functions: &FxHashMap<&str, Entry>) {
        let local = |value| Site(site.0, value);
        let op = func.value(site.1);
        let input = match &op.kind {
            OpKind::Erase { value, .. }
            | OpKind::Unerase { value, .. }
            | OpKind::Convert(value)
            | OpKind::FieldView { value, .. } => Some(*value),
            OpKind::ArrayGet { array, .. } => Some(*array),
            OpKind::Call {
                callee: Callee::Direct(name),
                args,
                ..
            } => {
                if let Some(callee) = functions.get(name.as_str()) {
                    self.call(site, args, callee);
                    return;
                }
                None
            }
            OpKind::Call {
                callee: Callee::External(name),
                args,
                ..
            } if matches!(name.as_str(), "nts_array_element" | "nts_map_get") => {
                args.first().copied()
            }
            OpKind::Call {
                callee: Callee::External(name),
                ..
            } if observes(name, &op.ty) => {
                return;
            }
            // These observations do not expose the reference.
            OpKind::TagOf { .. }
            | OpKind::Length(_)
            | OpKind::InstanceOf { .. }
            | OpKind::IndexPresent { .. }
            | OpKind::Retain(_) => return,
            OpKind::Binary { .. } | OpKind::Unary { .. }
                if !op.ty.is_managed() && op.ty != HirType::Erased =>
            {
                return;
            }
            _ => None,
        };
        if let Some(input) = input {
            self.connect(local(input), site);
        } else {
            for arg in verify::operands(&op.kind) {
                self.at(local(arg)).escapes = true;
            }
        }
    }

    fn call(&mut self, site: Site, args: &[ValueId], target: &Entry) {
        for &(index, param) in &target.params {
            if let Some(&arg) = args.get(index) {
                self.connect(Site(site.0, arg), Site(target.index, param));
            } else {
                self.at(Site(target.index, param)).external = true;
            }
        }
        if target.parsed {
            self.at(site).parsed = true;
        } else {
            for &value in &target.returned {
                self.connect(Site(target.index, value), site);
            }
        }
    }

    /// The backward walk must end only at open parser results. The forward
    /// walk from those results includes their descendants and rejects any
    /// use that can introduce a non-JSON value through an alias.
    pub(super) fn only_json(&self, func: usize, value: ValueId) -> bool {
        let mut pending = vec![Site(func, value)];
        let mut seen = FxHashSet::default();
        let mut parsed = Vec::new();
        while let Some(site) = pending.pop() {
            if !seen.insert(site) {
                continue;
            }
            let Some(edges) = self.sites.get(&site) else {
                return false;
            };
            if edges.external {
                return false;
            }
            if edges.parsed {
                parsed.push(site);
            } else if edges.inputs.is_empty() {
                return false;
            } else {
                pending.extend(&edges.inputs);
            }
        }
        !parsed.is_empty() && self.closed(parsed)
    }

    fn closed(&self, mut pending: Vec<Site>) -> bool {
        let mut seen = FxHashSet::default();
        while let Some(site) = pending.pop() {
            if !seen.insert(site) {
                continue;
            }
            let edges = &self.sites[&site];
            if edges.escapes {
                return false;
            }
            pending.extend(&edges.users);
        }
        true
    }
}

fn observes(name: &str, ty: &HirType) -> bool {
    match name {
        // Own keys are a copy containing strings, so it cannot carry a
        // mutable alias to an object held by the dictionary.
        "nts_map_keys_str" => true,
        _ => {
            runtime::leaves_slots_untouched(name, true)
                && matches!(
                    ty,
                    HirType::Bool
                        | HirType::Int { .. }
                        | HirType::Float { .. }
                        | HirType::Void
                        | HirType::BigInt
                        | HirType::Managed(ManagedType::String)
                )
        }
    }
}
