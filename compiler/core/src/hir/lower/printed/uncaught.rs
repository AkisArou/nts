//! The terminal diagnostic reads an Error's members even if the class
//! supplies its own toString. Crossing a host landing still delivers the
//! original throw, without evaluating either getter.

use std::collections::BTreeMap;

use super::{
    BinOp, Block, BlockId, Body, Func, Hierarchy, HirType, Naming, OpKind, Program, Terminator,
    TypeId, ValueId, branch, error_members, span,
};
use crate::hir::{Absent, Callee, ClassTest, ManagedType};

const STRING: HirType = HirType::Managed(ManagedType::String);
const UNCAUGHT: &str = "nts_uncaught";

struct Report {
    reader: String,
    receiver: HirType,
}

pub(super) fn install(program: &mut Program, hierarchy: &Hierarchy, naming: &Naming) {
    if !naming.printers.has_error_getters() {
        return;
    }
    let mut readers = BTreeMap::new();
    let reports = collect_reports(program, naming, &mut readers);
    let mut dispatchers = BTreeMap::<Vec<TypeId>, String>::new();
    let mut new_functions = Vec::new();
    for func in &mut program.funcs {
        for index in 0..func.values.len() {
            let OpKind::Call {
                callee: Callee::External(callee),
                args,
                ..
            } = &func.values[index].kind
            else {
                continue;
            };
            let [value, _] = args.as_slice() else {
                continue;
            };
            if callee != UNCAUGHT {
                continue;
            }
            let candidates = candidate_reports(hierarchy, func, *value, &reports);
            if candidates.is_empty() {
                continue;
            }
            let at = dispatchers.len();
            let name = dispatchers.entry(candidates).or_insert_with_key(|classes| {
                let name = format!("@reportUncaughtError{at}");
                new_functions.push(dispatcher(&name, classes, &reports));
                name
            });
            let OpKind::Call { callee, .. } = &mut func.values[index].kind else {
                unreachable!()
            };
            *callee = Callee::Direct(name.clone());
        }
    }
    if !dispatchers.is_empty() {
        program.funcs.extend(readers.into_values());
        program.funcs.extend(new_functions);
    }
}

fn collect_reports(
    program: &Program,
    naming: &Naming,
    readers: &mut BTreeMap<String, Func>,
) -> BTreeMap<TypeId, Report> {
    let defined: rustc_hash::FxHashMap<&str, &Func> = program
        .funcs
        .iter()
        .map(|func| (func.name.as_str(), func))
        .collect();
    program
        .layouts
        .iter()
        .flat_map(|layout| layout.types.iter().map(move |ty| (layout, *ty)))
        .filter_map(|(layout, ty)| {
            let getters = naming.printers.error_getters(ty);
            if getters == [None, None] {
                return None;
            }
            let rule = error_members::rule_name(layout, getters);
            let reader = if let Some(reader) = defined.get(rule.as_str()) {
                *reader
            } else {
                if !readers.contains_key(&rule) {
                    let reader = error_members::printer(layout, &[ty], naming, program, &rule)?;
                    readers.insert(rule.clone(), reader);
                }
                &readers[&rule]
            };
            Some((
                ty,
                Report {
                    reader: rule,
                    receiver: reader.params[0].ty.clone(),
                },
            ))
        })
        .collect()
}

fn candidate_reports(
    hierarchy: &Hierarchy,
    func: &Func,
    value: ValueId,
    reports: &BTreeMap<TypeId, Report>,
) -> Vec<TypeId> {
    let OpKind::Erase { value, .. } = func.value(value).kind else {
        return reports.keys().copied().collect();
    };
    match func.value(value).ty {
        HirType::Managed(ManagedType::Object(ty))
            if hierarchy.provided_errors.contains_key(&ty)
                || (hierarchy.name.contains_key(&ty) && !hierarchy.faces.contains(&ty)) =>
        {
            reports
                .keys()
                .copied()
                .filter(|class| hierarchy.descends(*class, ty))
                .collect()
        }
        HirType::Managed(ManagedType::Object(_)) | HirType::Erased => {
            reports.keys().copied().collect()
        }
        _ => Vec::new(),
    }
}

fn dispatcher(name: &str, classes: &[TypeId], reports: &BTreeMap<TypeId, Report>) -> Func {
    let mut body = Body::new();
    let value = body.push(OpKind::Param(0), HirType::Erased);
    let detail = body.push(OpKind::Param(1), STRING);
    let process = body.call(
        Callee::External("nts_uncaught_reports_to_process".to_owned()),
        Vec::new(),
        HirType::Bool,
    );
    let fallback = BlockId(1);
    let mut blocks = vec![block(span(value, process), branch(process, 2, fallback.0))];
    let uncaught = body.call(
        Callee::External(UNCAUGHT.to_owned()),
        vec![value, detail],
        HirType::Void,
    );
    blocks.push(block(vec![uncaught], Terminator::Unreachable));

    let mut by_reader = BTreeMap::<&str, (Vec<TypeId>, &HirType)>::new();
    for class in classes {
        let report = &reports[class];
        by_reader
            .entry(&report.reader)
            .or_insert_with(|| (Vec::new(), &report.receiver))
            .0
            .push(*class);
    }
    let count = by_reader.len();
    for (index, (reader, (classes, receiver))) in by_reader.into_iter().enumerate() {
        let at = u32::try_from(blocks.len()).expect("one arm per error class");
        let matches = body.push(
            OpKind::InstanceOf {
                value,
                classes,
                test: ClassTest::Class,
            },
            HirType::Bool,
        );
        let next = if index + 1 == count {
            fallback.0
        } else {
            at + 2
        };
        blocks.push(block(vec![matches], branch(matches, at + 1, next)));
        let object = body.push(OpKind::unerase(value), receiver.clone());
        let text = body.call(Callee::Direct(reader.to_owned()), vec![object], STRING);
        let jump = Terminator::Jump {
            target: BlockId(u32::try_from(2 + count * 2).expect("one arm per error class")),
            args: vec![text],
        };
        blocks.push(block(span(object, text), jump));
    }
    finish_report(&mut body, &mut blocks, detail);
    body.finish(
        name.to_owned(),
        vec![("value", HirType::Erased), ("detail", STRING)],
        HirType::Void,
        blocks,
    )
}

fn finish_report(body: &mut Body, blocks: &mut Vec<Block>, detail: ValueId) {
    let at = u32::try_from(blocks.len()).expect("one arm per error class");
    let text = body.push(OpKind::BlockParam(0), STRING);
    let fallback = body.push(OpKind::ConstString("[object Error]".into()), STRING);
    let flag_ty = HirType::Int {
        bits: 32,
        signed: true,
    };
    let flag = body.call(
        Callee::External("nts_raising".to_owned()),
        Vec::new(),
        flag_ty.clone(),
    );
    let zero = body.push(OpKind::ConstInt(0), flag_ty);
    let raised = body.push(
        OpKind::Binary {
            op: BinOp::Ne,
            lhs: flag,
            rhs: zero,
        },
        HirType::Bool,
    );
    blocks.push(Block {
        params: vec![text],
        ops: span(fallback, raised),
        terminator: branch(raised, at + 1, at + 2),
    });

    // A failed read leaves the original uncaught error as an object. Consume
    // the secondary throw once so reporting cannot recurse into another one.
    let discarded = body.call(
        Callee::External("nts_raise_take".to_owned()),
        Vec::new(),
        HirType::Erased,
    );
    let report = BlockId(at + 4);
    let show = |text| Terminator::Jump {
        target: report,
        args: vec![text],
    };
    blocks.push(block(vec![discarded], show(fallback)));

    let refused = body.push(OpKind::RefusedString, STRING);
    let invalid = body.push(
        OpKind::Binary {
            op: BinOp::Eq,
            lhs: text,
            rhs: refused,
        },
        HirType::Bool,
    );
    // The branch passes the successful text on one edge and the fallback
    // through its own predecessor. LLVM assigns one phi input per predecessor.
    blocks.push(block(
        span(refused, invalid),
        Terminator::Branch {
            cond: invalid,
            then_target: BlockId(at + 3),
            then_args: Vec::new(),
            else_target: report,
            else_args: vec![text],
        },
    ));
    blocks.push(block(Vec::new(), show(fallback)));

    let answer = body.push(OpKind::BlockParam(0), STRING);
    let erased = body.push(
        OpKind::Erase {
            value: answer,
            absent: Absent::Impossible,
            slots: Absent::Impossible,
        },
        HirType::Erased,
    );
    let uncaught = body.call(
        Callee::External(UNCAUGHT.to_owned()),
        vec![erased, detail],
        HirType::Void,
    );
    blocks.push(Block {
        params: vec![answer],
        ops: span(erased, uncaught),
        terminator: Terminator::Unreachable,
    });
}

fn block(ops: Vec<ValueId>, terminator: Terminator) -> Block {
    Block {
        params: Vec::new(),
        ops,
        terminator,
    }
}
