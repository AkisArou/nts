//! Member reads for the Error printer. A descriptor already identifies the
//! concrete class, so a getter is an ordinary direct call on that receiver.

use super::{
    BinOp, Block, BlockId, Body, Func, HirType, Layout, ManagedType, Naming, OpKind, Program,
    Terminator, TypeId, ValueId, branch, error_field, error_rule_name, finish_error_rule, span,
};
use crate::hir::Callee;

const ACCESSOR_RULE: &str = "@errorToString@";

pub(super) fn is_accessor_rule(name: &str) -> bool {
    name.rsplit_once(ACCESSOR_RULE)
        .and_then(|(_, suffix)| suffix.split_once('.'))
        .is_some_and(|(name, message)| {
            name.parse::<usize>().is_ok() && message.parse::<usize>().is_ok()
        })
}

pub(super) fn rule_name(layout: &Layout, getters: [Option<usize>; 2]) -> String {
    if getters == [None, None] {
        return error_rule_name(layout);
    }
    let [name, message] = getters.map(|getter| getter.map_or(0, |index| index + 1));
    format!("{}{ACCESSOR_RULE}{name}.{message}", layout.name)
}

pub(super) fn getter_calls(func: &Func) -> impl Iterator<Item = &str> {
    func.values.iter().filter_map(|op| match &op.kind {
        OpKind::Call {
            callee: Callee::Direct(name),
            ..
        } => Some(name.as_str()),
        _ => None,
    })
}

/// Error printers use the ordinary printer ABI but leave a getter's throw
/// pending for the conversion site.
pub(super) fn accessor_can_raise(func: &Func) -> bool {
    is_accessor_rule(&func.name)
        && getter_calls(func).any(|entry| entry.ends_with(super::super::RAISING_SUFFIX))
}

pub(super) fn printer(
    layout: &Layout,
    types: &[TypeId],
    naming: &Naming,
    program: &Program,
    rule: &str,
) -> Option<Func> {
    let [name, message] = naming.printers.error_getters(*types.first()?);
    let this_ty = HirType::Managed(ManagedType::Object(*layout.types.first()?));
    let mut code = Reads::new(&this_ty);
    let name = match name {
        Some(getter) => match code.getter(getter, naming, program)? {
            GetterResult::Text(text) => text,
            GetterResult::Never => {
                return Some(code.body.finish(
                    rule.to_owned(),
                    vec![("this", this_ty)],
                    STRING,
                    code.blocks,
                ));
            }
        },
        None => code.field(error_field(layout, "name")?),
    };
    let stored = code.field(error_field(layout, "message")?);
    let message = match message {
        Some(getter) => code.message(stored, getter, naming, program)?,
        None => stored,
    };
    // Finish the read block here so the common formatting block needs no
    // arguments, even when the message read joined the own and inherited arms.
    let format = code.block(1);
    code.end(Terminator::Jump {
        target: format,
        args: Vec::new(),
    });
    Some(finish_error_rule(
        code.body,
        code.blocks,
        code.first,
        this_ty,
        name,
        message,
        rule.to_owned(),
    ))
}

const STRING: HirType = HirType::Managed(ManagedType::String);

enum GetterResult {
    Text(ValueId),
    Never,
}

struct Reads {
    body: Body,
    blocks: Vec<Block>,
    first: ValueId,
    parameter: Vec<ValueId>,
    receiver: ValueId,
}

impl Reads {
    fn new(ty: &HirType) -> Self {
        let mut body = Body::new();
        let receiver = body.push(OpKind::Param(0), ty.clone());
        Self {
            body,
            blocks: Vec::new(),
            first: receiver,
            parameter: Vec::new(),
            receiver,
        }
    }

    fn block(&self, ahead: u32) -> BlockId {
        BlockId(
            u32::try_from(self.blocks.len()).expect("an error printer has only a few blocks")
                + ahead,
        )
    }

    fn end(&mut self, terminator: Terminator) {
        let next =
            ValueId(u32::try_from(self.body.values.len()).expect("an error printer is small"));
        let ops = if self.first.0 < next.0 {
            span(self.first, ValueId(next.0 - 1))
        } else {
            Vec::new()
        };
        self.blocks.push(Block {
            params: std::mem::take(&mut self.parameter),
            ops,
            terminator,
        });
        self.first = next;
    }

    fn field(&mut self, field: u32) -> ValueId {
        self.body.push(
            OpKind::FieldGet {
                object: self.receiver,
                field,
            },
            STRING,
        )
    }

    fn getter(&mut self, index: usize, naming: &Naming, program: &Program) -> Option<GetterResult> {
        let target = &naming.printers.targets[index];
        let can_throw = naming.throwing.contains(&target.symbol);
        let entry = target.entry_name(can_throw);
        let func = program.funcs.iter().find(|func| func.name == entry)?;
        let [receiver] = func.params.as_slice() else {
            return None;
        };
        let returns = func.return_type.clone();
        if returns != STRING && returns != HirType::Never {
            return None;
        }
        let never = returns == HirType::Never;
        let mut this = self.receiver;
        if self.body.values[this.0 as usize].ty != receiver.ty {
            this = self.body.push(OpKind::Convert(this), receiver.ty.clone());
        }
        let value = self.body.push(
            OpKind::Call {
                callee: Callee::Direct(entry),
                args: vec![this],
                frame: None,
            },
            returns,
        );
        if can_throw {
            let flag_ty = HirType::Int {
                bits: 32,
                signed: true,
            };
            let flag = self.body.push(
                OpKind::Call {
                    callee: Callee::External("nts_raising".to_owned()),
                    args: Vec::new(),
                    frame: None,
                },
                flag_ty.clone(),
            );
            let zero = self.body.push(OpKind::ConstInt(0), flag_ty);
            let raised = self.body.push(
                OpKind::Binary {
                    op: BinOp::Ne,
                    lhs: flag,
                    rhs: zero,
                },
                HirType::Bool,
            );
            let yes = self.block(1);
            let no = self.block(2);
            self.end(branch(raised, yes.0, no.0));
            let placeholder = self.body.push(OpKind::ConstNull, STRING);
            self.end(Terminator::Return(Some(placeholder)));
        }
        if never {
            self.end(Terminator::Unreachable);
            Some(GetterResult::Never)
        } else {
            Some(GetterResult::Text(value))
        }
    }

    fn message(
        &mut self,
        stored: ValueId,
        getter: usize,
        naming: &Naming,
        program: &Program,
    ) -> Option<ValueId> {
        // Error's constructor installs an own message only when given a
        // non-undefined argument. Even an empty own string shadows the getter.
        let has_own = self.body.call(
            Callee::External("nts_presence_has_error_message".to_owned()),
            vec![self.receiver],
            HirType::Bool,
        );
        let own = self.block(1);
        let inherited = self.block(2);
        self.end(branch(has_own, own.0, inherited.0));
        let own_index = own.0 as usize;
        self.end(Terminator::Unreachable);
        let getter = self.getter(getter, naming, program)?;
        let join = self.block(u32::from(matches!(getter, GetterResult::Text(_))));
        let jump = |value| Terminator::Jump {
            target: join,
            args: vec![value],
        };
        self.blocks[own_index].terminator = jump(stored);
        if let GetterResult::Text(value) = getter {
            self.end(jump(value));
        }
        let result = self.body.push(OpKind::BlockParam(0), STRING);
        self.parameter.push(result);
        self.first = ValueId(result.0 + 1);
        Some(result)
    }
}
