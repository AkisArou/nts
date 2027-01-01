//! Record the reference family of a construction that can reach a checked
//! read under another family. The array's type at allocation supplies the
//! answer even where none of its slots has been written.

use rustc_hash::FxHashSet;

use super::super::array_helpers::{self, ArrayOp};
use super::super::erased_arrays::{QuestionedFamilies, array_element, family};
use super::super::{Callee, Func, HirType, Licence, Op, OpKind, Program, ValueId, runtime};
use super::Classes;

pub(super) const MARK: &str = "nts_array_mark_family";

pub(in crate::hir) fn settle(program: &mut Program, questioned: &QuestionedFamilies) {
    if questioned.arrays.is_empty() {
        return;
    }
    let mut classes = Classes::beside_erased(program);
    let roots: FxHashSet<_> = questioned
        .arrays
        .iter()
        .filter_map(|&(at, value)| classes.value(at, &program.funcs[at], value))
        .collect();
    let mut recorded = false;
    for (at, func) in program.funcs.iter_mut().enumerate() {
        for index in 0..func.blocks.len() {
            let ops = std::mem::take(&mut func.blocks[index].ops);
            let mut placed = Vec::with_capacity(ops.len());
            for id in ops {
                placed.push(id);
                if let Some(tag) = made(func.value(id))
                    && classes
                        .value(at, func, id)
                        .is_some_and(|root| roots.contains(&root))
                {
                    record(func, &mut placed, id, tag);
                    recorded = true;
                }
            }
            func.blocks[index].ops = placed;
        }
    }
    if recorded {
        for &(at, id) in &questioned.checks {
            if let OpKind::Unerase { licence, .. } =
                &mut program.funcs[at].values[id.0 as usize].kind
                && *licence == Licence::Slots
            {
                *licence = Licence::FamilySlots;
            }
        }
    }
}

fn made(op: &Op) -> Option<u32> {
    let HirType::Managed(element) = array_element(&op.ty)? else {
        return None;
    };
    match &op.kind {
        OpKind::ArrayNew { .. } => Some(family(element)),
        OpKind::Call {
            callee: Callee::External(name),
            ..
        } if runtime::STRING_ARRAY_PRODUCERS.contains(&name.as_str())
            || matches!(
                array_helpers::operation(name),
                Some((ArrayOp::Concat | ArrayOp::Slice | ArrayOp::Splice, _))
            ) =>
        {
            Some(family(element))
        }
        _ => None,
    }
}

fn record(func: &mut Func, placed: &mut Vec<ValueId>, array: ValueId, tag: u32) {
    let origin = func.value(array).origin.clone();
    let mut add = |kind, ty| {
        let id = ValueId(u32::try_from(func.values.len()).expect("HIR value limit"));
        func.values.push(Op {
            kind,
            ty,
            origin: origin.clone(),
        });
        placed.push(id);
        id
    };
    let tag = add(
        OpKind::ConstInt(i128::from(tag)),
        HirType::Int {
            bits: 32,
            signed: false,
        },
    );
    add(
        OpKind::Call {
            callee: Callee::External(MARK.to_owned()),
            args: vec![array, tag],
            frame: None,
        },
        HirType::Void,
    );
}
