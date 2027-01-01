//! A dictionary or an array a `JSON.parse` built stops by name where it is read
//! as an object of another kind (`docs/foundations/json.md`).
//!
//! A parse whose type leaves something open builds the untyped tree, a
//! dictionary or an array of tagged slots. JavaScript reads a member by its name
//! and an element by its value. A layout reads the slot it would be in, which
//! such a value does not have, so `value as P`, `Promise<P>` settled with an
//! `any`, or a `(p: P) => ...` called through an `(any) => ...` would read the
//! container's own storage as a `P`'s fields.
//!
//! Every such read is one operation, [`OpKind::Unerase`] or
//! [`OpKind::SharedFieldGet`], whichever part of lowering wrote it. So the test
//! is put before the operation here and not at each place that writes one.
//! After the passes that make a dispatched call direct, which write some
//! themselves, and beside [`super::interface_fields`], which guards the reads
//! an interface's own classes disagree about.
//!
//! Only a program that can reach a parse building such a value carries the
//! tests ([`builds_one`]).

use rustc_hash::{FxHashMap, FxHashSet};

use super::claims::{Build, branch};
use super::fields::LayoutIndex;
use super::{
    BlockId, Callee, Func, HirType, Layout, ManagedType, OpKind, Program, Terminator, TypeId,
    ValueId, lower, simplify, verify,
};

/// The runtime's two tests, and what each finds.
const TESTS: [(&str, &str); 2] = [
    ("nts_is_table", "a dictionary"),
    ("nts_is_tagged_array", "an array of tagged values"),
];

/// Whether a reachable function builds a value the tests ask for. Asked of a
/// pruned program, before a reader can be copied into its caller.
pub(super) fn builds_one(program: &Program) -> bool {
    program.funcs.iter().any(lower::reads_an_open_json)
}

/// Test every read of an erased value as an object, an array or a collection
/// that a parse builds none of.
pub(super) fn guard(program: &mut Program) {
    let unread: FxHashMap<String, Vec<bool>> = program
        .funcs
        .iter()
        .map(|func| (func.name.clone(), unread_params(func)))
        .collect();
    let index = LayoutIndex::build(program);
    let Program { funcs, layouts, .. } = program;
    let names = Names { layouts, index };
    for func in funcs {
        guard_func(func, &names, &unread);
    }
}

/// Which parameters `func` never uses.
fn unread_params(func: &Func) -> Vec<bool> {
    let mut unread = vec![true; func.params.len()];
    let placed = func.blocks.iter().flat_map(|block| &block.ops);
    let used = placed
        .flat_map(|op| verify::operands(&func.value(*op).kind))
        .chain(
            func.blocks
                .iter()
                .flat_map(|block| verify::terminator_operands(&block.terminator)),
        );
    for value in used {
        if let OpKind::Param(at) = func.value(value).kind
            && let Some(unread) = unread.get_mut(at as usize)
        {
            *unread = false;
        }
    }
    unread
}

/// A read that is only erased again is what it read: `reply.data as User`
/// handed on as an `any` is `reply.data`, whatever that is. So nothing asks what
/// the value is before something reads it, and nothing after takes the cast's
/// word for it.
fn forward_erased_again(func: &mut Func, names: &Names<'_>) {
    let mut held: FxHashMap<ValueId, ValueId> = FxHashMap::default();
    for block in &func.blocks {
        for op in &block.ops {
            if let OpKind::Erase { value: cast, .. } = func.value(*op).kind
                && let OpKind::Unerase { value, .. } = func.value(cast).kind
                && names.read(&func.value(cast).ty).is_some()
            {
                held.insert(*op, value);
            }
        }
    }
    if held.is_empty() {
        return;
    }
    let of = |mut value: ValueId| {
        while let Some(from) = held.get(&value) {
            value = *from;
        }
        value
    };
    for at in 0..func.blocks.len() {
        for op in func.blocks[at].ops.clone() {
            let kind = &mut func.values[op.0 as usize].kind;
            if held.contains_key(&op) {
                // Nothing names it any more, so it reads the cast no more.
                *kind = OpKind::ConstUndefined;
            } else {
                simplify::substitute(kind, of);
            }
        }
        simplify::substitute_terminator(&mut func.blocks[at].terminator, of);
    }
}

/// A read nothing looks at the answer of is no read. A backend whose reference
/// carries its class would check it all the same.
fn drop_unread(func: &mut Func, names: &Names<'_>, unread: &FxHashMap<String, Vec<bool>>) {
    let read = read_values(func, unread);
    for block in &func.blocks {
        for op in &block.ops {
            let value = &mut func.values[op.0 as usize];
            if matches!(value.kind, OpKind::Unerase { .. })
                && !read.contains(op)
                && names.read(&value.ty).is_some()
            {
                value.kind = OpKind::ConstNull;
            }
        }
    }
}

/// The values whose own representation something reads: not one only handed to a
/// function that ignores it. A handler written `(e: Loaded) => { count += 1; }`
/// runs whatever it is given.
fn read_values(func: &Func, unread: &FxHashMap<String, Vec<bool>>) -> FxHashSet<ValueId> {
    let mut read = FxHashSet::default();
    for block in &func.blocks {
        for op in &block.ops {
            match &func.value(*op).kind {
                OpKind::Call {
                    callee: Callee::Direct(name),
                    args,
                    ..
                } => {
                    let unread = unread.get(name);
                    let ignored =
                        |at: usize| unread.is_some_and(|unread| unread.get(at) == Some(&true));
                    read.extend(
                        args.iter()
                            .enumerate()
                            .filter(|&(at, _)| !ignored(at))
                            .map(|(_, arg)| *arg),
                    );
                }
                kind => read.extend(verify::operands(kind)),
            }
        }
        read.extend(verify::terminator_operands(&block.terminator));
    }
    read
}

/// Split each block before every such read: a container goes to a block that
/// stops by name, and anything else goes on to the read and the rest.
fn guard_func(func: &mut Func, names: &Names<'_>, unread: &FxHashMap<String, Vec<bool>>) {
    forward_erased_again(func, names);
    drop_unread(func, names, unread);
    let mut known = classes_tested(func);
    let mut at = 0;
    while at < func.blocks.len() {
        let block = &func.blocks[at];
        let found = block.ops.iter().enumerate().find_map(|(position, op)| {
            let (value, label) = open_read(func, *op, names)?;
            (!known[at].contains(&value)).then_some((position, *op, value, label))
        });
        let Some((position, op, value, label)) = found else {
            at += 1;
            continue;
        };
        let origin = func.value(op).origin.clone();
        let mut build = Build { func, origin };
        let rest = build.block();
        let block = BlockId(u32::try_from(at).unwrap_or(u32::MAX));
        build.split(block, position, rest);
        let mut asking = block;
        for (step, (test, held)) in TESTS.into_iter().enumerate() {
            let wrong = build.push(
                asking,
                OpKind::Call {
                    callee: Callee::External(test.to_owned()),
                    args: vec![value],
                    frame: None,
                },
                HirType::Bool,
            );
            let stopped = build.block();
            build.stop(stopped, &format!("{held} read as {label}, which it is not"));
            let next = if step + 1 == TESTS.len() {
                rest
            } else {
                build.block()
            };
            build.end(asking, branch(wrong, stopped, next));
            asking = next;
        }
        // What went on holds neither, as does whatever this block knew.
        let mut after = std::mem::take(&mut known[at]);
        after.insert(value);
        known.resize(func.blocks.len(), FxHashSet::default());
        known[rest.0 as usize] = after;
        at += 1;
    }
}

/// The erased value `op` reads as something a parse builds none of, and what
/// that is called.
fn open_read(func: &Func, op: ValueId, names: &Names<'_>) -> Option<(ValueId, String)> {
    let defined = func.value(op);
    let (value, label) = match &defined.kind {
        OpKind::Unerase { value, .. } => (*value, names.read(&defined.ty)?),
        OpKind::SharedFieldGet { value, arms, .. } => {
            let mut arms: Vec<String> = arms.iter().map(|arm| names.object(*arm)).collect();
            arms.dedup();
            (*value, arms.join(" or "))
        }
        _ => return None,
    };
    match &func.value(value).kind {
        // Erased here from what it is, which a cast does not say.
        OpKind::Erase { value: held, .. }
            if !lower::is_open_json(&func.value(*held).ty)
                && !matches!(func.value(*held).kind, OpKind::Unerase { .. }) =>
        {
            None
        }
        _ => Some((value, label)),
    }
}

/// The values each block is entered with a class test of: the block a test's
/// answer leads to and nothing else does.
fn classes_tested(func: &Func) -> Vec<FxHashSet<ValueId>> {
    let mut entered = vec![0_usize; func.blocks.len()];
    for target in func
        .blocks
        .iter()
        .flat_map(|block| block.terminator.successors())
    {
        entered[target.0 as usize] += 1;
    }
    let mut tested = vec![FxHashSet::default(); func.blocks.len()];
    for block in &func.blocks {
        if let Terminator::Branch {
            cond, then_target, ..
        } = &block.terminator
            && let OpKind::InstanceOf { value, .. } = func.value(*cond).kind
            && entered[then_target.0 as usize] == 1
        {
            tested[then_target.0 as usize].insert(value);
        }
    }
    tested
}

/// What a stop calls a type.
struct Names<'p> {
    layouts: &'p [Layout],
    index: LayoutIndex,
}

impl Names<'_> {
    /// A type a parse builds none of. `None` for a dictionary, an array of
    /// erased values, which is read back as what it is, a string, a function,
    /// and what a test of its own answers for.
    fn read(&self, ty: &HirType) -> Option<String> {
        let HirType::Managed(managed) = ty else {
            return None;
        };
        match managed {
            ManagedType::Object(object) => {
                (!super::is_closure_type(*object)).then(|| self.object(*object))
            }
            ManagedType::Array(element) if **element != HirType::Erased => {
                Some(format!("an array of {}", self.element(element)))
            }
            ManagedType::Map(..) => Some("a `Map`".to_owned()),
            ManagedType::Set(_) => Some("a `Set`".to_owned()),
            ManagedType::Date => Some("a `Date`".to_owned()),
            ManagedType::Promise(_) => Some("a `Promise`".to_owned()),
            _ => None,
        }
    }

    /// `` `Point` ``, `a tuple`, or an object type by its fields where the
    /// program gives it no name.
    fn object(&self, ty: TypeId) -> String {
        let Some(at) = self.index.of_class(ty) else {
            return "another object".to_owned();
        };
        let layout = &self.layouts[at];
        let made = |prefix: &str| {
            layout
                .types
                .iter()
                .any(|ty| layout.name == format!("{prefix}{}", ty.0))
        };
        if made("Tuple") {
            return "a tuple".to_owned();
        }
        if made("Type") {
            let fields: Vec<String> = layout
                .fields
                .iter()
                .map(|field| field.name.to_string())
                .collect();
            return format!("an object `{{ {} }}`", fields.join(", "));
        }
        format!("`{}`", layout.name)
    }

    fn element(&self, ty: &HirType) -> String {
        match ty {
            HirType::Bool => "`boolean`".to_owned(),
            HirType::Int { .. } | HirType::Float { .. } => "`number`".to_owned(),
            HirType::BigInt | HirType::Managed(ManagedType::BoxedBigInt) => "`bigint`".to_owned(),
            HirType::Managed(ManagedType::String) => "`string`".to_owned(),
            HirType::Managed(ManagedType::Object(object)) if !super::is_closure_type(*object) => {
                self.object(*object)
            }
            HirType::Managed(ManagedType::Array(_)) => "arrays".to_owned(),
            _ => "other values".to_owned(),
        }
    }
}
