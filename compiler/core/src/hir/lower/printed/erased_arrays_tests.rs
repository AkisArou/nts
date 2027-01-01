//! `may_erase_a_joined_object` arm by arm, on programs built by hand: lowering never
//! emits a helper that may make an erased array without also handing the
//! runtime a callback whose erased parameters set the fact first, so no
//! source program shows the external-call arm alone.

#![allow(clippy::unwrap_used)]

use super::{Hierarchy, JoinedText, may_erase_a_joined_object};
use crate::hir::runtime::{self, ErasedArrays};
use crate::hir::{
    Absent, Block, Callee, Func, HirType, ManagedType, Op, OpKind, Program, Terminator, ValueId,
};
use nts_diagnostics::{Location, SourceId, Span};
use nts_semantic_schema::{Origin, SemanticSnapshot};

fn origin() -> Origin {
    Origin::source(Location {
        file: SourceId(0),
        span: Span::new(0, 1),
    })
}

/// A program of one function whose block holds `ops` in order.
fn program(exported: bool, ops: &[(OpKind, HirType)]) -> Program {
    let values: Vec<Op> = ops
        .iter()
        .map(|(kind, ty)| Op {
            kind: kind.clone(),
            ty: ty.clone(),
            origin: origin(),
        })
        .collect();
    let placed = (0..values.len())
        .map(|at| ValueId(u32::try_from(at).unwrap()))
        .collect();
    Program {
        funcs: vec![Func {
            name: "f".to_owned(),
            params: Vec::new(),
            return_type: HirType::Void,
            written_return: None,
            result_absent: Absent::Impossible,
            validation: None,
            written_return_elements: Vec::new(),
            values,
            blocks: vec![Block {
                params: Vec::new(),
                ops: placed,
                terminator: Terminator::Return(None),
            }],
            origin: origin(),
            exported,
            raises: false,
            initializes_receiver: false,
            abstract_declaration: false,
            async_result: None,
            frame: None,
            obligations: Vec::new(),
            exact: rustc_hash::FxHashMap::default(),
        }],
        ..Program::default()
    }
}

fn makes(program: &Program) -> bool {
    may_erase_a_joined_object(&SemanticSnapshot::default(), &Hierarchy::default(), program)
        != JoinedText::None
}

fn external(name: &str, ty: HirType) -> (OpKind, HirType) {
    (
        OpKind::Call {
            callee: Callee::External(name.to_owned()),
            args: Vec::new(),
            frame: None,
        },
        ty,
    )
}

fn array_of(element: HirType) -> HirType {
    HirType::Managed(ManagedType::Array(Box::new(element)))
}

const STRING: HirType = HirType::Managed(ManagedType::String);

/// The helpers that may make an erased array are exactly these, and an
/// erased answer from any of them sets the fact; one that never does leaves
/// it unset. A row flipped to `NeverMakes` fails here by name.
#[test]
fn a_helper_answers_an_erased_array_as_its_table_says() {
    let may: Vec<&str> = runtime::erased_answer_names()
        .filter(|name| runtime::erased_arrays(name) == Some(ErasedArrays::MayMake))
        .collect();
    assert_eq!(
        may,
        [
            "nts_landing_thrown",
            "nts_promise_reason",
            "nts_promise_value",
            "nts_value_of_handle",
            "nts_value_of_reference",
            "nts_winrt_unbox",
        ]
    );
    for name in runtime::erased_answer_names() {
        let answer = makes(&program(false, &[external(name, HirType::Erased)]));
        assert_eq!(
            answer,
            runtime::erased_arrays(name) == Some(ErasedArrays::MayMake),
            "{name}"
        );
    }
}

/// An external the table does not answer may make one, through any type that
/// may hold an erased value; one whose answer holds none does not.
#[test]
fn an_unanswered_external_may_make_an_erased_array() {
    for ty in [
        HirType::Erased,
        array_of(HirType::Erased),
        HirType::PossiblyUndefined(Box::new(HirType::Erased)),
        HirType::Managed(ManagedType::Object(nts_semantic_schema::TypeId(0))),
        HirType::Managed(ManagedType::Promise(Box::new(HirType::Erased))),
    ] {
        assert!(
            makes(&program(false, &[external("supplied", ty.clone())])),
            "{ty:?}"
        );
    }
    for ty in [STRING, HirType::Float { bits: 64 }, array_of(STRING)] {
        assert!(
            !makes(&program(false, &[external("supplied", ty.clone())])),
            "{ty:?}"
        );
    }
}

/// An erased view can hit the string limit without containing a Symbol.
#[test]
fn erasing_an_array_or_view_preserves_its_join_kind() {
    let erase = OpKind::Erase {
        value: ValueId(0),
        absent: Absent::Impossible,
        slots: Absent::Impossible,
    };
    for (source, answer) in [
        (array_of(STRING), JoinedText::Array),
        (HirType::Managed(ManagedType::Template), JoinedText::Array),
        (
            HirType::PossiblyUndefined(Box::new(array_of(HirType::Float { bits: 64 }))),
            JoinedText::Array,
        ),
        (
            HirType::Managed(ManagedType::View(crate::hir::builtin::ElementKind::Float64)),
            JoinedText::View,
        ),
        (STRING, JoinedText::None),
        (HirType::Float { bits: 64 }, JoinedText::None),
        (HirType::Erased, JoinedText::None),
    ] {
        let ops = [
            (OpKind::Param(0), source.clone()),
            (erase.clone(), HirType::Erased),
        ];
        let found = may_erase_a_joined_object(
            &SemanticSnapshot::default(),
            &Hierarchy::default(),
            &program(false, &ops),
        );
        assert_eq!(found, answer, "{source:?}");
    }
}

/// A host fills an exported function's erased parameter; a parameter only the
/// program's own calls fill brings no erased value it did not make.
#[test]
fn a_host_filled_parameter_may_be_an_erased_array() {
    let ops = [(OpKind::Param(0), HirType::Erased)];
    assert!(makes(&program(true, &ops)));
    assert!(!makes(&program(false, &ops)));
}

/// An operation not known to move a value that answers an erased one, such as
/// an `await` of an erased promise, may make one; a load only moves one.
#[test]
fn an_operation_not_known_to_move_a_value_may_make_one() {
    let promise = HirType::Managed(ManagedType::Promise(Box::new(HirType::Erased)));
    let awaited = [
        (OpKind::Param(0), promise.clone()),
        (
            OpKind::Await {
                promise: ValueId(0),
                rejects_to: None,
            },
            HirType::Erased,
        ),
    ];
    assert!(makes(&program(false, &awaited)));
    let loaded = [
        (OpKind::Param(0), array_of(HirType::Erased)),
        (OpKind::Retain(ValueId(0)), array_of(HirType::Erased)),
    ];
    assert!(!makes(&program(false, &loaded)));
}
