//! A generic's dictionary that its caller reads as an object with fields, or
//! the reverse.
//!
//! `return out as Partial<T>`, where `out` is a `Record<string, unknown>`,
//! leaves a copy of the generic as an erased value: the copy has no layout for
//! the type the assertion names. The caller has one, because there `T` is a
//! type whose fields are known, and it reads the result at that layout. A
//! dictionary keeps its members under keys and has no such fields. An object
//! returned as a `{ [key: string]: T[keyof T] }` is the same, turned around.
//!
//! Outside a generic both types are in one place and lowering refuses the
//! assertion (`crossing_storage`). Here only the whole program shows the pair,
//! so the call is what is refused, as in [`super::dispatch`]. A copy that
//! returns the wrong one on some paths only is tested where the call is, and
//! stops by name.
//!
//! A result nothing reads a member of is left alone: `typeof` and a comparison
//! answer for a dictionary as they do for an object.

use rustc_hash::{FxHashMap, FxHashSet};

use super::claims::{Build, TAG, block_id, branch};
use super::{
    BinOp, Block, BlockId, Callee, Func, HirType, ManagedType, OpKind, Program, Terminator,
    ValueId, tags,
};

/// What a function may return.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
struct Returns {
    table: bool,
    object: bool,
    other: bool,
}

/// The two ways a value keeps its members.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Members {
    /// Under keys looked up at run time.
    Table,
    /// As fields at fixed offsets.
    Object,
}

impl Members {
    fn of(ty: &HirType) -> Option<Self> {
        match ty {
            HirType::Managed(ManagedType::Table(_, _)) => Some(Self::Table),
            HirType::Managed(ManagedType::Object(_)) => Some(Self::Object),
            _ => None,
        }
    }
}

/// A call whose erased result is read as `wanted` and may be the other.
struct Site {
    func: usize,
    call: ValueId,
    callee: String,
    wanted: Members,
    /// Whether every path returns the other.
    always: bool,
}

/// Calls whose result never is what it is read as, as `(function, value, why)`.
pub(super) fn check(program: &Program) -> Vec<(usize, ValueId, String)> {
    sites(program)
        .into_iter()
        .filter(|site| site.always)
        .map(|site| {
            let (returned, wanted) = match site.wanted {
                Members::Object => ("a table", "an object with fields"),
                Members::Table => ("an object with fields", "a table"),
            };
            let why = format!(
                "{returned} returned by `{}` where {wanted} is wanted -- one keeps its members as \
                 fields at fixed offsets and the other as keys looked up at run time, so a \
                 pointer to either is not a pointer to the other",
                site.callee
            );
            (site.func, site.call, why)
        })
        .collect()
}

/// Test each result that may not be what it is read as, where the call answers.
pub(super) fn guard(program: &mut Program) {
    for site in sites(program) {
        test(&mut program.funcs[site.func], site.call, site.wanted);
    }
}

fn sites(program: &Program) -> Vec<Site> {
    let mut functions = Functions {
        by_name: FxHashMap::default(),
        known: FxHashMap::default(),
    };
    let mut found = Vec::new();
    for (at, func) in program.funcs.iter().enumerate() {
        for &call in func.blocks.iter().flat_map(|block| &block.ops) {
            let op = func.value(call);
            let OpKind::Call {
                callee: Callee::Direct(callee),
                ..
            } = &op.kind
            else {
                continue;
            };
            let Some(wanted) = Members::of(&op.ty) else {
                continue;
            };
            let returns = functions.returns(program, callee);
            let (wrong, right) = match wanted {
                Members::Object => (returns.table, returns.object),
                Members::Table => (returns.object, returns.table),
            };
            if wrong && read(program, func, call) {
                found.push(Site {
                    func: at,
                    call,
                    callee: callee.clone(),
                    wanted,
                    always: !right && !returns.other,
                });
            }
        }
    }
    found
}

struct Functions<'p> {
    /// Filled at the first question, which few programs ask.
    by_name: FxHashMap<&'p str, &'p Func>,
    known: FxHashMap<String, Returns>,
}

impl<'p> Functions<'p> {
    fn returns(&mut self, program: &'p Program, name: &str) -> Returns {
        if let Some(known) = self.known.get(name) {
            return *known;
        }
        if self.by_name.is_empty() {
            self.by_name
                .extend(program.funcs.iter().map(|func| (func.name.as_str(), func)));
        }
        let mut returns = Returns::default();
        // Every function whose result may be this one's, each once.
        let mut entered = FxHashSet::default();
        let mut callees = vec![name.to_owned()];
        while let Some(callee) = callees.pop() {
            if !entered.insert(callee.clone()) {
                continue;
            }
            match self.by_name.get(callee.as_str()) {
                Some(func) if func.return_type == HirType::Erased => {
                    returned(func, &mut returns, &mut callees);
                }
                _ => returns.other = true,
            }
        }
        self.known.insert(name.to_owned(), returns);
        returns
    }
}

/// Add what `func` returns to `returns`, and to `callees` the functions whose
/// result it passes on.
fn returned(func: &Func, returns: &mut Returns, callees: &mut Vec<String>) {
    let mut seen = FxHashSet::default();
    let mut values: Vec<ValueId> = func
        .blocks
        .iter()
        .filter_map(|block| match block.terminator {
            Terminator::Return(value) => value,
            _ => None,
        })
        .collect();
    while let Some(value) = values.pop() {
        if !seen.insert(value) {
            continue;
        }
        let op = func.value(value);
        match Members::of(&op.ty) {
            Some(Members::Table) => returns.table = true,
            Some(Members::Object) => returns.object = true,
            None => {}
        }
        match &op.kind {
            _ if Members::of(&op.ty).is_some() => {}
            OpKind::Erase { value, .. } => values.push(*value),
            OpKind::BlockParam { .. } => {
                for (at, block) in func.blocks.iter().enumerate() {
                    if let Some(index) = block.params.iter().position(|&param| param == value) {
                        values.extend(
                            func.blocks
                                .iter()
                                .flat_map(|from| edges(from, at))
                                .filter_map(|args| args.get(index)),
                        );
                    }
                }
            }
            OpKind::Call {
                callee: Callee::Direct(callee),
                ..
            } if op.ty == HirType::Erased => callees.push(callee.clone()),
            _ => returns.other = true,
        }
    }
}

/// The arguments of each of `from`'s edges to the block at `target`.
fn edges(from: &Block, target: usize) -> Vec<&[ValueId]> {
    let to = |block: &BlockId| block.0 as usize == target;
    match &from.terminator {
        Terminator::Jump { target, args } if to(target) => vec![args],
        Terminator::Branch {
            then_target,
            then_args,
            else_target,
            else_args,
            ..
        } => [(then_target, then_args), (else_target, else_args)]
            .into_iter()
            .filter(|(target, _)| to(target))
            .map(|(_, args)| args.as_slice())
            .collect(),
        _ => Vec::new(),
    }
}

/// Whether anything but a comparison takes `value`, which is one of `func`'s,
/// or takes what a module variable it is kept in holds.
fn read(program: &Program, func: &Func, value: ValueId) -> bool {
    let mut kept = FxHashSet::default();
    if takes(func, value, &mut kept) {
        return true;
    }
    let globals: Vec<u32> = kept.into_iter().collect();
    globals.into_iter().any(|global| {
        program.funcs.iter().any(|func| {
            func.blocks.iter().flat_map(|block| &block.ops).any(|&get| {
                matches!(func.value(get).kind, OpKind::GlobalGet(at) if at == global)
                    // Kept again in another variable is a read: the rare
                    // chain is not worth following.
                    && {
                        let mut again = FxHashSet::default();
                        takes(func, get, &mut again) || !again.is_empty()
                    }
            })
        })
    })
}

/// Whether an operation of `func` takes `value` for more than a comparison;
/// the module variables it is stored in go to `kept`.
fn takes(func: &Func, value: ValueId, kept: &mut FxHashSet<u32>) -> bool {
    func.blocks.iter().any(|block| {
        super::operands_of_terminator(&block.terminator).contains(&value)
            || block.ops.iter().any(|&id| match &func.value(id).kind {
                OpKind::GlobalSet {
                    global,
                    value: held,
                } if *held == value => {
                    kept.insert(*global);
                    false
                }
                OpKind::Binary {
                    op: BinOp::Eq | BinOp::Ne,
                    ..
                } => false,
                kind => super::operands_of(kind).contains(&value),
            })
    })
}

/// Take `call`'s result as the erased value it is, stop by name where it is not
/// what is `wanted`, and read it as that after. An absent result is neither.
fn test(func: &mut Func, call: ValueId, wanted: Members) {
    let Some((block, position)) = func.blocks.iter().enumerate().find_map(|(at, block)| {
        let position = block.ops.iter().position(|&id| id == call)?;
        Some((block_id(at), position))
    }) else {
        return;
    };
    let read = ValueId(u32::try_from(func.values.len()).expect("HIR value limit"));
    let replace = |id: ValueId| if id == call { read } else { id };
    for op in &mut func.values {
        super::simplify::substitute(&mut op.kind, replace);
    }
    for block in &mut func.blocks {
        super::simplify::substitute_terminator(&mut block.terminator, replace);
    }
    let layout = std::mem::replace(&mut func.values[call.0 as usize].ty, HirType::Erased);
    let origin = func.value(call).origin.clone();
    let mut build = Build { func, origin };
    let rest = build.block();
    let stop = build.block();
    let made = build.push(rest, OpKind::unerase(call), layout);
    debug_assert_eq!(made, read);
    build.split(block, position + 1, rest);
    let table = build.push(
        block,
        OpKind::Call {
            callee: Callee::External("nts_is_table".to_owned()),
            args: vec![call],
            frame: None,
        },
        HirType::Bool,
    );
    let why = match wanted {
        Members::Object => {
            build.end(block, branch(table, stop, rest));
            "a dictionary read as an object with fields, which it is not"
        }
        Members::Table => {
            let other = build.block();
            build.end(block, branch(table, rest, other));
            let held = build.push(other, OpKind::TagOf { value: call }, TAG);
            let undefined = build.compare(other, held, tags::UNDEFINED);
            let null = build.compare(other, held, tags::NULL);
            let absent = build.push(
                other,
                OpKind::Binary {
                    op: BinOp::BitOr,
                    lhs: undefined,
                    rhs: null,
                },
                HirType::Bool,
            );
            build.end(other, branch(absent, rest, stop));
            "an object with fields read as a dictionary, which it is not"
        }
    };
    build.stop(stop, why);
}
