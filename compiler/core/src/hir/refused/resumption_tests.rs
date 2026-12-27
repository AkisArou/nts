//! A missing resumption is attributed to the generator that made its frame.
#![allow(clippy::expect_used, clippy::unwrap_used)]

use nts_diagnostics::{Location, SourceId, Span};
use nts_semantic_schema::{Origin, TypeId};
use rustc_hash::FxHashSet;

use super::missing_callee;
use crate::hir::{
    Absent, Block, Callee, Func, HirType, ManagedType, Op, OpKind, Terminator, ValueId,
    generator_frame,
};

/// `%0 = call made() : made_ty`, then `%1 = call stepped(%0)`.
fn stepping(made: &str, made_ty: TypeId, stepped: &str) -> Func {
    let origin = Origin::source(Location {
        file: SourceId(0),
        span: Span::new(10, 20),
    });
    let call = |callee: &str, args: Vec<ValueId>, ty: HirType| Op {
        kind: OpKind::Call {
            callee: Callee::Direct(callee.into()),
            args,
            frame: None,
        },
        ty,
        origin: origin.clone(),
    };
    Func {
        name: "caller".into(),
        params: Vec::new(),
        return_type: HirType::Void,
        written_return: None,
        validation: None,
        written_return_elements: Vec::new(),
        result_absent: Absent::Impossible,
        values: vec![
            call(
                made,
                Vec::new(),
                HirType::Managed(ManagedType::Object(made_ty)),
            ),
            call(stepped, vec![ValueId(0)], HirType::Bool),
        ],
        blocks: vec![Block {
            params: Vec::new(),
            ops: vec![ValueId(1), ValueId(0)],
            terminator: Terminator::Return(None),
        }],
        origin: origin.clone(),
        exported: false,
        raises: false,
        initializes_receiver: false,
        abstract_declaration: false,
        async_result: None,
        frame: None,
        obligations: Vec::new(),
        exact: rustc_hash::FxHashMap::default(),
    }
}

#[test]
fn a_missing_resumption_names_the_generator_that_made_its_frame() {
    let gone = FxHashSet::default();
    for generator in ["g", "g@raises", "g<str>"] {
        let resume = crate::hir::suspend::resume_name(generator);
        let func = stepping(generator, generator_frame(3), &resume);
        assert_eq!(missing_callee(&func, ValueId(1), &gone), Some(generator));
    }
}

#[test]
fn a_function_only_spelled_like_a_resumption_keeps_its_name() {
    let gone = FxHashSet::default();
    // Not a generator's frame: `x` returns an ordinary object.
    let func = stepping("x", TypeId(7), "x__resume");
    assert_eq!(missing_callee(&func, ValueId(1), &gone), Some("x__resume"));
    // A generator's frame, but another generator's.
    let func = stepping("y", generator_frame(3), "x__resume");
    assert_eq!(missing_callee(&func, ValueId(1), &gone), Some("x__resume"));
    // And a resumption that is present is no dependency at all.
    let here = FxHashSet::from_iter(["g__resume".to_owned()]);
    let func = stepping("g", generator_frame(3), "g__resume");
    assert_eq!(missing_callee(&func, ValueId(1), &here), None);
}
