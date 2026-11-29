//! The counting check owns the compiled module's final reference roots.

use std::collections::HashSet;

use nts_codegen_c::c_identifier;
use nts_core::hir::{self, Block, Func, HirType, Op, OpKind, Program, Terminator, ValueId};
use nts_semantic_schema::Origin;

/// Add an entry that can take the actual slots out of service, including
/// private ones and the slots of lazily evaluated modules. This runs after RC
/// insertion. The load takes over the slot's ownership without a retain, and
/// the ordinary backend release operation gives it back with the right ABI.
pub(super) fn install(program: &mut Program) -> Option<String> {
    let origin = program
        .globals
        .iter()
        .find(|global| global.ty.is_counted())?
        .origin
        .clone();
    let name = entry_name(program);
    let mut values = Vec::new();
    let mut held = Vec::new();
    for (index, global) in program.globals.iter().enumerate() {
        if !global.ty.is_counted() {
            continue;
        }
        let slot = u32::try_from(index).expect("HIR global index");
        let ty = &global.ty;
        let origin = &global.origin;
        let owner = push(&mut values, OpKind::GlobalGet(slot), ty.clone(), origin);
        let empty = push(&mut values, hir::zero_of(ty), ty.clone(), origin);
        push(
            &mut values,
            OpKind::GlobalSet {
                global: slot,
                value: empty,
            },
            HirType::Void,
            origin,
        );
        held.push((owner, origin));
    }
    // Detach every root before any release can call foreign code.
    for (owner, origin) in held {
        push(&mut values, OpKind::Release(owner), HirType::Void, origin);
    }
    let ops = (0..u32::try_from(values.len()).expect("HIR value count"))
        .map(ValueId)
        .collect();
    program.funcs.push(Func {
        name: name.clone(),
        params: Vec::new(),
        return_type: HirType::Void,
        written_return: None,
        written_return_elements: Vec::new(),
        validation: None,
        result_absent: hir::Absent::Impossible,
        values,
        blocks: vec![Block {
            params: Vec::new(),
            ops,
            terminator: Terminator::Return(None),
        }],
        origin,
        exported: true,
        initializes_receiver: false,
        raises: false,
        abstract_declaration: false,
        async_result: None,
        frame: None,
        obligations: Vec::new(),
        exact: hir::ExactArithmetic::default(),
    });
    Some(name)
}

fn entry_name(program: &Program) -> String {
    let symbols = nts_codegen_common::source_symbols::SourceSymbols::new(program);
    let taken: HashSet<_> = program
        .funcs
        .iter()
        .map(|func| c_identifier(&func.name))
        .chain(
            program
                .globals
                .iter()
                .enumerate()
                .flat_map(|(index, global)| [c_identifier(&global.name), symbols.global(index)]),
        )
        .collect();
    let mut name = "nts_check_release_globals".to_owned();
    while taken.contains(&name) {
        name.push('_');
    }
    name
}

fn push(values: &mut Vec<Op>, kind: OpKind, ty: HirType, origin: &Origin) -> ValueId {
    let id = ValueId(u32::try_from(values.len()).expect("HIR value index"));
    values.push(Op {
        kind,
        ty,
        origin: origin.clone(),
    });
    id
}
