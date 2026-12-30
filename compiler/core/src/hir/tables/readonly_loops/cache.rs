//! Emit the scalar storage and the miss path in regular HIR, so both native
//! backends use the same answer and ownership still sees the original probe.

use super::super::super::{
    BinOp, Block, BlockId, Func, HirType, Op, OpKind, Terminator, ValueId,
    native::{Pointee, Scalar},
};
use super::Plan;

const STATE: HirType = HirType::Int {
    bits: 8,
    signed: false,
};

pub(super) fn copy(func: &mut Func, id: ValueId) -> ValueId {
    let next = ValueId(u32::try_from(func.values.len()).expect("HIR value limit"));
    func.values.push(func.value(id).clone());
    next
}

pub(super) fn install(func: &mut Func, plan: &Plan, text: ValueId, index: ValueId, slots: u32) {
    let mut edit = Edit::new(func, plan.lookup.call);
    let state = edit.local(Scalar::UInt8, slots);
    let payloads = edit.local(Scalar::Double, slots);
    let at = edit.value(OpKind::Convert(index), Scalar::Int64.representation());
    let state_at = edit.value(
        OpKind::NativeLoad {
            pointer: state,
            index: at,
        },
        STATE,
    );
    let empty = edit.value(OpKind::ConstInt(0), STATE);
    let filled = edit.value(
        OpKind::Binary {
            op: BinOp::Ne,
            lhs: state_at,
            rhs: empty,
        },
        HirType::Bool,
    );

    let cached = BlockId(u32::try_from(edit.func.blocks.len()).expect("HIR block limit"));
    let probe = BlockId(cached.0 + 1);
    let save = BlockId(cached.0 + 2);
    let join = BlockId(cached.0 + 3);
    let tail = edit.prefix(
        plan,
        [state, payloads],
        [text, plan.lookup.boxed],
        [at, state_at, empty, filled],
        [cached, probe],
    );

    edit.cached(join, state_at, payloads, at);
    edit.probe([text, plan.lookup.boxed], state, at, [save, join]);
    edit.save(join, payloads, at);
    edit.join(tail);
}

struct Edit<'a> {
    func: &'a mut Func,
    lookup: ValueId,
    original: ValueId,
}

impl<'a> Edit<'a> {
    fn new(func: &'a mut Func, lookup: ValueId) -> Self {
        let original = copy(func, lookup);
        Self {
            func,
            lookup,
            original,
        }
    }

    fn value(&mut self, kind: OpKind, ty: HirType) -> ValueId {
        let id = ValueId(u32::try_from(self.func.values.len()).expect("HIR value limit"));
        let origin = self.func.value(self.lookup).origin.clone();
        self.func.values.push(Op { kind, ty, origin });
        id
    }

    fn local(&mut self, element: Scalar, count: u32) -> ValueId {
        self.value(
            OpKind::NativeLocal { count },
            HirType::NativePointer(Pointee::Scalar(element)),
        )
    }

    fn prefix(
        &mut self,
        plan: &Plan,
        locals: [ValueId; 2],
        skipped: [ValueId; 2],
        test: [ValueId; 4],
        [cached, probe]: [BlockId; 2],
    ) -> (Vec<ValueId>, Terminator) {
        self.func.blocks[plan.entry.0 as usize].ops.extend(locals);
        let head = &mut self.func.blocks[plan.block.0 as usize];
        let at = head
            .ops
            .iter()
            .position(|&id| id == self.lookup)
            .expect("planned read is placed");
        let suffix = head.ops.split_off(at + 1);
        head.ops.pop();
        head.ops.retain(|id| !skipped.contains(id));
        head.ops.extend(test);
        let end = std::mem::replace(&mut head.terminator, branch(test[3], cached, probe));
        (suffix, end)
    }

    fn cached(&mut self, join: BlockId, state: ValueId, payloads: ValueId, at: ValueId) {
        let present = self.value(OpKind::ConstInt(2), STATE);
        let defined = self.value(
            OpKind::Binary {
                op: BinOp::Eq,
                lhs: state,
                rhs: present,
            },
            HirType::Bool,
        );
        let payload = self.value(
            OpKind::NativeLoad {
                pointer: payloads,
                index: at,
            },
            HirType::NUMBER,
        );
        let ty = self.func.value(self.lookup).ty.clone();
        let answer = self.value(OpKind::Optional { defined, payload }, ty);
        self.block(vec![present, defined, payload, answer], jump(join, answer));
    }

    fn probe(
        &mut self,
        key: [ValueId; 2],
        state: ValueId,
        at: ValueId,
        [save, join]: [BlockId; 2],
    ) {
        let defined = self.value(OpKind::OptionalDefined(self.original), HirType::Bool);
        let hit = self.value(OpKind::Convert(defined), STATE);
        let visited = self.value(OpKind::ConstInt(1), STATE);
        let status = self.value(
            OpKind::Binary {
                op: BinOp::Add,
                lhs: hit,
                rhs: visited,
            },
            STATE,
        );
        let mark = self.value(
            OpKind::NativeStore {
                pointer: state,
                index: at,
                value: status,
            },
            HirType::Void,
        );
        let [text, boxed] = key;
        self.block(
            vec![
                text,
                boxed,
                self.original,
                defined,
                hit,
                visited,
                status,
                mark,
            ],
            Terminator::Branch {
                cond: defined,
                then_target: save,
                then_args: vec![],
                else_target: join,
                else_args: vec![self.original],
            },
        );
    }

    fn save(&mut self, join: BlockId, payloads: ValueId, at: ValueId) {
        let payload = self.value(OpKind::OptionalPayload(self.original), HirType::NUMBER);
        let store = self.value(
            OpKind::NativeStore {
                pointer: payloads,
                index: at,
                value: payload,
            },
            HirType::Void,
        );
        self.block(vec![payload, store], jump(join, self.original));
    }

    fn block(&mut self, ops: Vec<ValueId>, terminator: Terminator) {
        self.func.blocks.push(Block {
            params: vec![],
            ops,
            terminator,
        });
    }

    fn join(self, (ops, terminator): (Vec<ValueId>, Terminator)) {
        self.func.values[self.lookup.0 as usize].kind = OpKind::BlockParam(0);
        self.func.blocks.push(Block {
            params: vec![self.lookup],
            ops,
            terminator,
        });
    }
}

fn branch(cond: ValueId, then_target: BlockId, else_target: BlockId) -> Terminator {
    Terminator::Branch {
        cond,
        then_target,
        then_args: vec![],
        else_target,
        else_args: vec![],
    }
}

fn jump(target: BlockId, value: ValueId) -> Terminator {
    Terminator::Jump {
        target,
        args: vec![value],
    }
}
