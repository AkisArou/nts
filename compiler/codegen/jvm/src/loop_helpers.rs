//! Check the full index range of a large inner numeric loop before entering
//! it. Each typed-view accessor expands to bounds and buffer-state checks when
//! `HotSpot` inlines it. Repeating those checks throughout a large loop can put
//! C2's graph past its register allocator node limit.
//!
//! The range check selects a method whose accesses are proved in bounds, or a
//! separate method with the original checked loop. A failed range check
//! preserves the order of writes and the first failing access.
//!
//! The enclosing loop keeps the original entry and exit edges. An extracted
//! loop takes its initial loop-carried values and invariants as parameters,
//! and returns the original exit arguments. Two 32-bit exit arguments fit
//! in a JVM long, so taking the exit needs no result object.

use nts_codegen_common::{block_order, destruct, symbols::jvm_member_name};
use nts_core::hir::{
    BinOp, Block, BlockId, Callee, Func, HirType, ManagedType, Op, OpKind, Param, ParamShape,
    Program, Terminator, ValueId, operands_of, operands_of_terminator, simplify,
};
use rustc_hash::{FxHashMap, FxHashSet};

mod view_ranges;

use view_ranges::ViewRanges;

const MIN_METHOD_OPS: usize = 256;
const MIN_LOOP_OPS: usize = 64;
const MAX_INPUTS: usize = 32;
const LONG: HirType = HirType::Int {
    bits: 64,
    signed: true,
};
const WORD: i128 = 1 << 32;
const UINT: HirType = HirType::Int {
    bits: 32,
    signed: false,
};

pub(super) fn outline(program: &Program) -> Option<(Program, FxHashSet<String>)> {
    let mut names: FxHashSet<_> = program
        .funcs
        .iter()
        .map(|f| jvm_member_name(&f.name))
        .collect();
    let mut rewritten = None;
    let mut helpers = Vec::new();
    for (index, func) in program.funcs.iter().enumerate() {
        let splits = loops(func);
        if splits.is_empty() {
            continue;
        }
        let rewritten = rewritten.get_or_insert_with(|| program.clone());
        let target = &mut rewritten.funcs[index];
        for split in splits {
            let mut fresh = |suffix| {
                // Each numeric suffix spells a distinct member name.
                (0..=names.len())
                    .map(|number| format!("{}#{suffix}{number}", func.name))
                    .find(|name| names.insert(jvm_member_name(name)))
                    .expect("a fresh loop helper name")
            };
            let proved = fresh("loop");
            let checked = fresh("checkedLoop");
            helpers.push(split.helper(func, proved.clone(), true));
            helpers.push(split.helper(func, checked.clone(), false));
            split.replace(target, proved, checked);
        }
    }
    let mut program = rewritten?;
    let names = helpers.iter().map(|func| func.name.clone()).collect();
    program.funcs.extend(helpers);
    Some((program, names))
}

struct InnerLoop {
    head: BlockId,
    body: BlockId,
    exit: BlockId,
    invariants: Vec<ValueId>,
    results: Vec<ValueId>,
    ranges: ViewRanges,
}

fn loops(func: &Func) -> Vec<InnerLoop> {
    if func.frame.is_some()
        || func.async_result.is_some()
        || func.initializes_receiver
        || func
            .blocks
            .iter()
            .map(|block| block.ops.len())
            .sum::<usize>()
            < MIN_METHOD_OPS
    {
        return Vec::new();
    }
    let order = block_order(func);
    let mut incoming = vec![0; func.blocks.len()];
    for &from in &order {
        for target in func.blocks[from.0 as usize].terminator.successors() {
            incoming[target.0 as usize] += 1;
        }
    }
    order
        .into_iter()
        .filter_map(|head| InnerLoop::find(func, head, &incoming))
        .collect()
}

fn numeric(ty: &HirType) -> bool {
    matches!(
        ty,
        HirType::Int { bits: 1..=64, .. } | HirType::Float { bits: 32 | 64 } | HirType::Bool
    )
}

fn input(ty: &HirType) -> bool {
    numeric(ty) || matches!(ty, HirType::Managed(ManagedType::View(_)))
}

fn movable(func: &Func, value: ValueId) -> bool {
    let op = func.value(value);
    match &op.kind {
        OpKind::ArrayGet { array, .. } | OpKind::ArraySet { array, .. } => {
            matches!(
                func.value(*array).ty,
                HirType::Managed(ManagedType::View(_))
            ) && (op.ty == HirType::Void || numeric(&op.ty))
        }
        OpKind::Call {
            callee: Callee::External(name),
            args,
            frame: None,
        } => {
            numeric(&op.ty)
                && args.iter().all(|arg| numeric(&func.value(*arg).ty))
                && matches!(
                    name.as_str(),
                    "nts_to_int32"
                        | "nts_to_uint32"
                        | "nts_to_int8"
                        | "nts_to_uint8"
                        | "nts_to_int16"
                        | "nts_to_uint16"
                )
        }
        OpKind::Length(value) => matches!(
            func.value(*value).ty,
            HirType::Managed(ManagedType::View(_))
        ),
        OpKind::ConstInt(_)
        | OpKind::ConstFloat(_)
        | OpKind::ConstBool(_)
        | OpKind::Binary { .. }
        | OpKind::Unary { .. }
        | OpKind::Convert(_) => numeric(&op.ty),
        _ => false,
    }
}

impl InnerLoop {
    fn find(func: &Func, head: BlockId, incoming: &[usize]) -> Option<Self> {
        let header = &func.blocks[head.0 as usize];
        let Terminator::Branch { .. } = header.terminator else {
            return None;
        };
        let edges = destruct::outgoing(&header.terminator);
        let back = |target: BlockId| {
            incoming[target.0 as usize] == 1
                && matches!(func.blocks[target.0 as usize].terminator,
                    Terminator::Jump { target, .. } if target == head)
        };
        let [(first, first_args), (second, second_args)] = edges.as_slice() else {
            return None;
        };
        let (body, exit, results) = if back(*first) {
            (*first, *second, second_args)
        } else if back(*second) {
            (*second, *first, first_args)
        } else {
            return None;
        };
        if head == BlockId(0) || incoming[head.0 as usize] != 2 || !reaches(func, exit, head) {
            return None;
        }
        let work = &func.blocks[body.0 as usize];
        if header.ops.len() + work.ops.len() < MIN_LOOP_OPS
            || !header
                .ops
                .iter()
                .chain(&work.ops)
                .all(|value| movable(func, *value))
            || !header
                .params
                .iter()
                .chain(&work.params)
                .all(|value| input(&func.value(*value).ty))
            || !supported_results(func, results)
        {
            return None;
        }
        let definitions: FxHashSet<_> = header
            .params
            .iter()
            .chain(&header.ops)
            .chain(&work.params)
            .chain(&work.ops)
            .copied()
            .collect();
        let outside_uses_loop = func.blocks.iter().enumerate().any(|(index, block)| {
            index != head.0 as usize
                && index != body.0 as usize
                && reads(func, block).any(|value| definitions.contains(&value))
        });
        if outside_uses_loop {
            return None;
        }
        let mut seen = FxHashSet::default();
        let invariants: Vec<_> = reads(func, header)
            .chain(reads(func, work))
            .filter(|value| !definitions.contains(value) && seen.insert(*value))
            .collect();
        if header.params.len() + invariants.len() > MAX_INPUTS
            || !invariants.iter().all(|value| input(&func.value(*value).ty))
        {
            return None;
        }
        let ranges = ViewRanges::plan(func, header, work, body, &invariants)?;
        Some(Self {
            head,
            body,
            exit,
            invariants,
            results: results.clone(),
            ranges,
        })
    }

    fn helper(&self, func: &Func, name: String, proved: bool) -> Func {
        const HEAD: BlockId = BlockId(1);
        const BODY: BlockId = BlockId(2);
        const EXIT: BlockId = BlockId(3);
        let head = &func.blocks[self.head.0 as usize];
        let body = &func.blocks[self.body.0 as usize];
        let mut builder = HelperBuilder::new(func);
        let mut params = Vec::new();
        let mut entry = Vec::new();
        let mut initial = Vec::new();
        for (index, &source) in head.params.iter().chain(&self.invariants).enumerate() {
            let input = func.value(source);
            let param = u32::try_from(index).expect("loop helper parameters are capped");
            let id = builder.push(OpKind::Param(param), input.ty.clone());
            entry.push(id);
            params.push(Param {
                name: format!("in{index}"),
                ty: input.ty.clone(),
                origin: input.origin.clone(),
                known: nts_core::hir::facts::Facts::TOP,
                written: None,
                shape: ParamShape::Ordinary,
            });
            if index < head.params.len() {
                initial.push(id);
            } else {
                builder.mapping.insert(source, id);
            }
        }
        for &value in head
            .params
            .iter()
            .chain(&head.ops)
            .chain(&body.params)
            .chain(&body.ops)
        {
            let mut op = func.value(value).clone();
            if proved {
                match &mut op.kind {
                    OpKind::ArrayGet { checked, .. } | OpKind::ArraySet { checked, .. } => {
                        *checked = false;
                    }
                    _ => {}
                }
            }
            builder.insert(value, op);
        }
        let mut header = builder.block(head);
        let Terminator::Branch {
            then_target,
            then_args,
            else_target,
            else_args,
            ..
        } = &mut header.terminator
        else {
            unreachable!("loop header checked")
        };
        if *then_target == self.body {
            *then_target = BODY;
            *else_target = EXIT;
            else_args.clear();
        } else {
            *else_target = BODY;
            *then_target = EXIT;
            then_args.clear();
        }
        let mut work = builder.block(body);
        let Terminator::Jump { target, .. } = &mut work.terminator else {
            unreachable!("loop backedge checked");
        };
        *target = HEAD;
        let results: Vec<_> = self
            .results
            .iter()
            .map(|value| builder.mapping[value])
            .collect();
        let exit = builder.returning(&results);
        super::split::helper_function(
            func,
            name,
            params,
            self.return_type(func),
            builder.values,
            vec![
                Block {
                    params: Vec::new(),
                    ops: entry,
                    terminator: Terminator::Jump {
                        target: HEAD,
                        args: initial,
                    },
                },
                header,
                work,
                exit,
            ],
        )
    }

    fn return_type(&self, func: &Func) -> HirType {
        match self.results.as_slice() {
            [] => HirType::Void,
            [value] => func.value(*value).ty.clone(),
            _ => LONG,
        }
    }

    fn replace(&self, func: &mut Func, proved: String, checked: String) {
        let proved = self.call_block(func, proved);
        let checked = self.call_block(func, checked);
        self.ranges.emit(func, self.head, proved, checked);
        func.blocks[self.body.0 as usize] = Block {
            params: Vec::new(),
            ops: Vec::new(),
            terminator: Terminator::Unreachable,
        };
    }

    fn call_block(&self, func: &mut Func, name: String) -> BlockId {
        let args = func.blocks[self.head.0 as usize]
            .params
            .iter()
            .chain(&self.invariants)
            .copied()
            .collect();
        let mut ops = Vec::new();
        let mut args_out = Vec::new();
        let ty = self.return_type(func);
        let result_types: Vec<_> = self
            .results
            .iter()
            .map(|value| func.value(*value).ty.clone())
            .collect();
        let mut append = |kind, ty| {
            let value = ValueId(u32::try_from(func.values.len()).expect("HIR value index"));
            func.values.push(Op {
                kind,
                ty,
                origin: func.origin.clone(),
            });
            ops.push(value);
            value
        };
        let call = append(
            OpKind::Call {
                callee: Callee::Direct(name),
                args,
                frame: None,
            },
            ty,
        );
        match self.results.len() {
            0 => {}
            1 => args_out.push(call),
            _ => {
                let mask = append(OpKind::ConstInt(-WORD), LONG);
                let high = append(binary(BinOp::BitAnd, call, mask), LONG);
                let word = append(OpKind::ConstInt(WORD), LONG);
                let high = append(binary(BinOp::Div, high, word), LONG);
                for (ty, bits) in result_types.into_iter().zip([high, call]) {
                    args_out.push(append(OpKind::Convert(bits), ty));
                }
            }
        }
        let block = BlockId(u32::try_from(func.blocks.len()).expect("HIR block index"));
        func.blocks.push(Block {
            params: Vec::new(),
            ops,
            terminator: Terminator::Jump {
                target: self.exit,
                args: args_out,
            },
        });
        block
    }
}

fn reads<'a>(func: &'a Func, block: &'a Block) -> impl Iterator<Item = ValueId> + 'a {
    block
        .ops
        .iter()
        .flat_map(|&value| operands_of(&func.value(value).kind))
        .chain(operands_of_terminator(&block.terminator))
}

fn reaches(func: &Func, start: BlockId, target: BlockId) -> bool {
    let mut pending = vec![start];
    let mut seen = FxHashSet::default();
    while let Some(block) = pending.pop() {
        if block == target {
            return true;
        }
        if seen.insert(block) {
            pending.extend(func.blocks[block.0 as usize].terminator.successors());
        }
    }
    false
}

fn supported_results(func: &Func, results: &[ValueId]) -> bool {
    match results {
        [] => true,
        [value] => numeric(&func.value(*value).ty),
        [first, second] => [first, second]
            .iter()
            .all(|&&value| matches!(func.value(value).ty, HirType::Int { bits: 32, .. })),
        _ => false,
    }
}

fn binary(op: BinOp, lhs: ValueId, rhs: ValueId) -> OpKind {
    OpKind::Binary { op, lhs, rhs }
}

struct HelperBuilder<'a> {
    source: &'a Func,
    mapping: FxHashMap<ValueId, ValueId>,
    values: Vec<Op>,
}

impl<'a> HelperBuilder<'a> {
    fn new(source: &'a Func) -> Self {
        Self {
            source,
            mapping: FxHashMap::default(),
            values: Vec::new(),
        }
    }

    fn insert(&mut self, original: ValueId, op: Op) {
        let value = ValueId(u32::try_from(self.values.len()).expect("HIR value index"));
        self.mapping.insert(original, value);
        self.values.push(op);
    }

    fn push(&mut self, kind: OpKind, ty: HirType) -> ValueId {
        let value = ValueId(u32::try_from(self.values.len()).expect("HIR value index"));
        self.values.push(Op {
            kind,
            ty,
            origin: self.source.origin.clone(),
        });
        value
    }

    fn block(&mut self, block: &Block) -> Block {
        let ops: Vec<_> = block.ops.iter().map(|value| self.mapping[value]).collect();
        for value in &ops {
            simplify::substitute(&mut self.values[value.0 as usize].kind, |read| {
                self.mapping[&read]
            });
        }
        let mut terminator = block.terminator.clone();
        simplify::substitute_terminator(&mut terminator, |read| self.mapping[&read]);
        Block {
            params: block
                .params
                .iter()
                .map(|param| self.mapping[param])
                .collect(),
            ops,
            terminator,
        }
    }

    fn returning(&mut self, results: &[ValueId]) -> Block {
        let start = self.values.len();
        let result = match *results {
            [] => None,
            [value] => Some(value),
            [first, second] => {
                let first = self.push(OpKind::Convert(first), LONG);
                let word = self.push(OpKind::ConstInt(WORD), LONG);
                let high = self.push(binary(BinOp::Mul, first, word), LONG);
                let low = self.push(OpKind::Convert(second), UINT);
                let low = self.push(OpKind::Convert(low), LONG);
                Some(self.push(binary(BinOp::BitOr, high, low), LONG))
            }
            _ => unreachable!("loop exit arity checked"),
        };
        Block {
            params: Vec::new(),
            ops: (start..self.values.len())
                .map(|index| ValueId(u32::try_from(index).expect("HIR value index")))
                .collect(),
            terminator: Terminator::Return(result),
        }
    }
}
