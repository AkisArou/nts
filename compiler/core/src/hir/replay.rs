//! A fingerprint of the HIR at the entry to the late rewrite suffix.

use std::{
    fmt::{self, Write},
    hash::{Hash, Hasher},
    mem::{discriminant, take},
};

use nts_semantic_schema::Origin;
use rustc_hash::FxHasher;

use super::{Callee, OpKind, Program};

/// The pre-late revision is live only once on a successful compile. Walk both
/// arenas and metadata here, including values absent from the CFG, which the
/// descriptor query still reads. The stamp is compared only within this run.
pub(super) fn fingerprint(program: &mut Program) -> u64 {
    let mut stamp = Stamp::default();
    let mut funcs = take(&mut program.funcs);
    stamp.metadata(program);
    funcs.len().hash(&mut stamp.0);
    for func in &mut funcs {
        let values = take(&mut func.values);
        let blocks = take(&mut func.blocks);
        stamp.metadata(func);
        values.len().hash(&mut stamp.0);
        for value in &values {
            value.ty.hash(&mut stamp.0);
            stamp.origin(&value.origin);
            stamp.operation(&value.kind);
        }
        blocks.len().hash(&mut stamp.0);
        for block in &blocks {
            (&block.params, &block.ops, &block.terminator).hash(&mut stamp.0);
        }
        func.values = values;
        func.blocks = blocks;
    }
    program.funcs = funcs;
    stamp.0.finish()
}

#[derive(Default)]
struct Stamp(FxHasher);

impl Write for Stamp {
    fn write_str(&mut self, text: &str) -> fmt::Result {
        self.0.write(text.as_bytes());
        Ok(())
    }
}

impl Stamp {
    // Metadata and uncommon operations use the full structural Debug form
    // without allocating a listing. Hot arenas use the binary field hashes.
    fn metadata(&mut self, value: &impl fmt::Debug) {
        let _ = write!(self, "{value:?}");
        self.0.write_u8(0xff);
    }

    fn origin(&mut self, origin: &Origin) {
        let Origin {
            location,
            scope,
            inline_chain,
            async_parent,
            generated,
        } = origin;
        (location, scope, inline_chain, async_parent, generated).hash(&mut self.0);
    }

    fn operation(&mut self, op: &OpKind) {
        discriminant(op).hash(&mut self.0);
        match op {
            OpKind::Param(at)
            | OpKind::BlockParam(at)
            | OpKind::GlobalGet(at)
            | OpKind::DispatchSlot(at) => at.hash(&mut self.0),
            OpKind::ConstInt(value) => value.hash(&mut self.0),
            OpKind::ConstFloat(value) => value.to_bits().hash(&mut self.0),
            OpKind::ConstBool(value) => value.hash(&mut self.0),
            OpKind::ConstString(value) => value.hash(&mut self.0),
            OpKind::ConstNull
            | OpKind::ConstUndefined
            | OpKind::RefusedString
            | OpKind::ClosureStatic
            | OpKind::OwnFrame => {}
            OpKind::Convert(value)
            | OpKind::Length(value)
            | OpKind::Release(value)
            | OpKind::Retain(value)
            | OpKind::OptionalDefined(value)
            | OpKind::OptionalPayload(value)
            | OpKind::TagOf { value } => value.hash(&mut self.0),
            OpKind::Optional { defined, payload } => (defined, payload).hash(&mut self.0),
            OpKind::ObjectNew { frame, region } => (frame, region).hash(&mut self.0),
            OpKind::ArrayNew {
                length,
                fill,
                region,
            } => (length, fill, region).hash(&mut self.0),
            OpKind::Erase {
                value,
                absent,
                slots,
            } => (value, absent, slots).hash(&mut self.0),
            OpKind::Unerase {
                value,
                failure,
                licence,
                slots,
            } => (value, failure, licence, slots).hash(&mut self.0),
            OpKind::Unary { op, operand } => (op, operand).hash(&mut self.0),
            OpKind::Binary { op, lhs, rhs } => (op, lhs, rhs).hash(&mut self.0),
            OpKind::Yield { value } | OpKind::Return(value) => value.hash(&mut self.0),
            OpKind::FieldGet { object, field } => (object, field).hash(&mut self.0),
            OpKind::FieldSet {
                object,
                field,
                value,
            } => (object, field, value).hash(&mut self.0),
            OpKind::ArrayGet {
                array,
                index,
                checked,
            } => (array, index, checked).hash(&mut self.0),
            OpKind::IndexPresent { array, index } => (array, index).hash(&mut self.0),
            OpKind::KeyIndex { key, names } => (key, names).hash(&mut self.0),
            OpKind::ArraySet {
                array,
                index,
                value,
                checked,
            } => {
                (array, index, value, checked).hash(&mut self.0);
            }
            OpKind::StringUnitAt {
                string,
                index,
                checked,
            } => (string, index, checked).hash(&mut self.0),
            OpKind::GlobalSet { global, value } => (global, value).hash(&mut self.0),
            OpKind::InstanceOf {
                value,
                classes,
                test,
            } => (value, classes, test).hash(&mut self.0),
            OpKind::ConcatParts(parts) => parts.hash(&mut self.0),
            OpKind::StringFragment { input, format } => (input, format).hash(&mut self.0),
            OpKind::Call {
                callee,
                args,
                frame,
            } => {
                (discriminant(callee), args, frame).hash(&mut self.0);
                match callee {
                    Callee::Direct(name) | Callee::External(name) => name.hash(&mut self.0),
                    Callee::Virtual { slot, declared } => (slot, declared).hash(&mut self.0),
                    Callee::Closure { slot } => slot.hash(&mut self.0),
                    Callee::Native(native) => self.metadata(native),
                }
            }
            _ => self.metadata(op),
        }
    }
}
