//! Native string values whose units start in their own header's allocation.

use rustc_hash::{FxHashMap, FxHashSet};

mod continuations;

use super::{
    BinOp, BlockId, Callee, Func, HirType, ManagedType, OpKind, Program, Terminator, ValueId,
};

/// A storage proof for a value in a prepared function. It licenses addressing
/// the units from the string pointer and reclaiming it without a backing edge.
/// It says nothing about width, immortality, or the number of owners.
#[derive(Debug, Clone, Default)]
pub struct Proofs(FxHashMap<String, FxHashSet<ValueId>>);

const STRING: HirType = HirType::Managed(ManagedType::String);

impl Proofs {
    pub(super) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    #[must_use]
    pub fn contains(&self, func: &Func, value: ValueId) -> bool {
        self.0
            .get(&func.name)
            .is_some_and(|values| values.contains(&value))
    }

    /// The native comparison ABI's storage bits, in operand order.
    #[must_use]
    pub fn comparison_mask(&self, func: &Func, lhs: ValueId, rhs: ValueId) -> u32 {
        self.0.get(&func.name).map_or(0, |values| {
            u32::from(values.contains(&lhs)) | (u32::from(values.contains(&rhs)) << 1)
        })
    }
}

pub(super) fn prepare(program: &mut Program, eliding: bool) -> Proofs {
    Proofs(
        program
            .funcs
            .iter_mut()
            .filter_map(|func| {
                let mut inline = inline_values(func);
                if eliding {
                    continuations::specialize(func, &mut inline);
                }
                (!inline.is_empty()).then(|| (func.name.clone(), inline))
            })
            .collect(),
    )
}

/// The allocation and return paths of these native helpers establish inline
/// storage. A result type or an ownership effect alone grants no such fact.
fn inline_result(name: &str, in_frame: bool) -> bool {
    match name {
        "nts_number_to_string"
        | "nts_number_to_string_into"
        | "nts_number_to_string_radix"
        | "nts_bool_to_string"
        | "nts_bigint_to_string"
        | "nts_string_from_char_code"
        | "nts_string_from_char_code_into"
        | "nts_string_from_code_point"
        | "nts_string_from_code_point_into"
        | "nts_concat"
        | "nts_concat_into"
        | "nts_str_concat_grown"
        | "nts_str_append"
        | "nts_str_concat_number"
        | "nts_str_concat_at"
        | "nts_str_concat_char_at"
        | "nts_str_concat_char_code"
        | "nts_str_concat_slice"
        | "nts_str_concat_json_quoted"
        | "nts_str_append_at"
        | "nts_str_append_char_code"
        | "nts_str_append_json_quoted"
        | "nts_str_append_number" => true,
        // Explicit frame storage forces the copy even when a heap result
        // could retain the owner. The unplaced operation can return a slice.
        "nts_str_slice" | "nts_str_substring" => in_frame,
        _ => false,
    }
}

fn edges(term: &Terminator) -> impl Iterator<Item = (BlockId, &[ValueId])> {
    let edges = match term {
        Terminator::Jump { target, args } => [Some((*target, args.as_slice())), None],
        Terminator::Branch {
            then_target,
            then_args,
            else_target,
            else_args,
            ..
        } => [
            Some((*then_target, then_args.as_slice())),
            Some((*else_target, else_args.as_slice())),
        ],
        _ => [None, None],
    };
    edges.into_iter().flatten()
}

fn inline_values(func: &Func) -> FxHashSet<ValueId> {
    if func.blocks.is_empty() || !func.values.iter().any(|op| op.ty == STRING) {
        return FxHashSet::default();
    }
    let mut candidates = FxHashSet::default();
    let mut dependants = FxHashMap::<ValueId, Vec<ValueId>>::default();
    let mut unknown_entries = FxHashSet::default();
    let mut reached_params = FxHashSet::default();
    for block in super::flow::reverse_postorder(func) {
        let body = &func.blocks[block.0 as usize];
        for &id in &body.ops {
            let op = func.value(id);
            if let OpKind::Await {
                rejects_to: Some(rejection),
                ..
            } = &op.kind
            {
                unknown_entries.insert(rejection.handler);
            }
            if op.ty != STRING {
                continue;
            }
            let candidate = match &op.kind {
                OpKind::ConstString(_)
                | OpKind::Binary {
                    op: BinOp::Concat, ..
                }
                | OpKind::ConcatParts(_) => true,
                OpKind::Convert(source) if func.value(*source).ty == STRING => {
                    dependants.entry(*source).or_default().push(id);
                    true
                }
                OpKind::Call {
                    callee: Callee::External(name),
                    args,
                    frame,
                } => {
                    if matches!(
                        name.as_str(),
                        "nts_str_append_char_at"
                            | "nts_str_append_slice"
                            | "nts_str_to_locale_lower_case"
                            | "nts_str_to_locale_upper_case"
                            | "nts_str_to_lower_case"
                            | "nts_str_to_upper_case"
                    ) && let Some(&source) = args.first()
                    {
                        // An empty append or unchanged conversion can return
                        // its input as it stands.
                        dependants.entry(source).or_default().push(id);
                        true
                    } else {
                        inline_result(name, frame.is_some())
                    }
                }
                _ => false,
            };
            if candidate {
                candidates.insert(id);
            }
        }
        for (target, args) in edges(&body.terminator) {
            if target == BlockId(0) {
                continue;
            }
            let params = &func.blocks[target.0 as usize].params;
            for (&param, &arg) in params.iter().zip(args) {
                if func.value(param).ty == STRING {
                    reached_params.insert((target, param));
                    dependants.entry(arg).or_default().push(param);
                }
            }
        }
    }
    candidates.extend(
        reached_params
            .into_iter()
            .filter_map(|(block, param)| (!unknown_entries.contains(&block)).then_some(param)),
    );

    // At a join, every incoming edge must prove the fact. Start with the
    // candidate producers and remove the transitive dependants of each unproved
    // input. This also handles a loop whose backedge forwards the same value.
    let mut refuted: Vec<_> = dependants
        .keys()
        .copied()
        .filter(|input| !candidates.contains(input))
        .collect();
    while let Some(input) = refuted.pop() {
        if let Some(users) = dependants.get(&input) {
            refuted.extend(users.iter().copied().filter(|user| candidates.remove(user)));
        }
    }
    candidates
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hir::{Absent, Block, Op, Param, ParamShape, facts::Facts};

    /// A function that converts its string parameter and reads the result
    /// once with `read`, then releases it.
    fn read_case(read: impl FnOnce(ValueId) -> OpKind) -> (Program, OpKind) {
        let origin = nts_semantic_schema::Origin::source(nts_diagnostics::Location {
            file: nts_diagnostics::SourceId(0),
            span: nts_diagnostics::Span::new(0, 1),
        });
        let op = |kind, ty| Op {
            kind,
            ty,
            origin: origin.clone(),
        };
        let input = ValueId(0);
        let result = ValueId(1);
        let answer = ValueId(3);
        let case = OpKind::Call {
            callee: Callee::External("nts_str_to_lower_case".to_owned()),
            args: vec![input],
            frame: None,
        };
        let func = Func {
            name: "read_case".to_owned(),
            params: vec![Param {
                name: "input".to_owned(),
                ty: STRING,
                origin: origin.clone(),
                known: Facts::TOP,
                written: None,
                shape: ParamShape::Ordinary,
            }],
            return_type: HirType::NUMBER,
            values: vec![
                op(OpKind::Param(0), STRING),
                op(case.clone(), STRING),
                op(OpKind::ConstFloat(0.0), HirType::NUMBER),
                op(read(result), HirType::NUMBER),
                op(OpKind::Release(result), HirType::Void),
            ],
            blocks: vec![Block {
                params: Vec::new(),
                ops: vec![input, result, ValueId(2), answer, ValueId(4)],
                terminator: Terminator::Return(Some(answer)),
            }],
            origin: origin.clone(),
            exported: true,
            raises: false,
            initializes_receiver: false,
            async_result: None,
            frame: None,
            abstract_declaration: false,
            obligations: Vec::new(),
            exact: crate::hir::ExactArithmetic::default(),
            validation: None,
            written_return: None,
            result_absent: Absent::Impossible,
            written_return_elements: Vec::new(),
        };
        let program = Program {
            funcs: vec![func],
            ..Program::default()
        };
        (program, case)
    }

    fn assert_split(program: &Program) {
        let func = &program.funcs[0];
        assert_eq!(func.blocks.len(), 4);
        assert!(matches!(
            &func.value(ValueId(1)).kind,
            OpKind::Call { callee: Callee::External(name), .. }
                if name == "nts_str_to_lower_case_changed"
        ));
    }

    #[test]
    fn case_continuations_only_split_when_eliding_ownership() {
        let index = ValueId(2);
        let (mut naive, case) = read_case(|string| OpKind::StringUnitAt {
            string,
            index,
            checked: true,
        });
        let mut elided = naive.clone();

        assert!(prepare(&mut naive, false).is_empty());
        assert_eq!(naive.funcs[0].blocks.len(), 1);
        assert_eq!(naive.funcs[0].value(ValueId(1)).kind, case);

        assert!(!prepare(&mut elided, true).is_empty());
        assert_split(&elided);
    }

    /// A conversion whose result is only measured still splits: the unchanged
    /// arm reads the input's length with no retain and release of the result.
    #[test]
    fn a_length_only_case_continuation_splits() {
        let (mut program, _) = read_case(OpKind::Length);
        assert!(!prepare(&mut program, true).is_empty());
        assert_split(&program);
        let func = &program.funcs[0];
        let general = func
            .blocks
            .iter()
            .find(|block| {
                block
                    .ops
                    .iter()
                    .any(|&id| func.value(id).kind == OpKind::Length(ValueId(0)))
            })
            .expect("the unchanged arm reads the input's length");
        assert!(
            general
                .ops
                .iter()
                .all(|&id| !matches!(func.value(id).kind, OpKind::Release(_) | OpKind::Retain(_)))
        );
    }
}
