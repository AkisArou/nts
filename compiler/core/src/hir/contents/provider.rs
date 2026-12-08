//! Scalar facts local to a function. Collection reads enter from the
//! shared memory query. There is no local collection identity or writer model.

use super::{Facts, Tags, Unknown, ValueFact};
use crate::hir::{
    self, Callee, Func, HirType, OpKind, Terminator, ValueId,
    tables::{self, ColumnAccess},
};

mod refine;

const MAX_VALUES: usize = 4096;
const MAX_BLOCKS: usize = 256;
const WORK: usize = 65_536;

struct Budget {
    left: usize,
}

impl Budget {
    fn new() -> Self {
        Self { left: WORK }
    }

    fn charge(&mut self, count: usize) -> Result<(), ()> {
        if count > self.left {
            self.left = 0;
            return Err(());
        }
        self.left -= count;
        Ok(())
    }

    fn used(&self) -> usize {
        WORK - self.left
    }
}

#[derive(Debug)]
pub(in crate::hir) struct FunctionFacts {
    values: Vec<ValueFact>,
    pub visits: usize,
    pub budget_exhaustions: usize,
}

impl FunctionFacts {
    pub(in crate::hir) fn of(func: &Func, read: impl Fn(ValueId) -> Option<ValueFact>) -> Self {
        let mut budget = Budget::new();
        let values = if func.values.len() <= MAX_VALUES && func.blocks.len() <= MAX_BLOCKS {
            analyze(func, read, &mut budget)
        } else {
            Err(())
        };
        let budget_exhaustions = usize::from(values.is_err());
        Self {
            values: values.unwrap_or_default(),
            visits: budget.used(),
            budget_exhaustions,
        }
    }

    pub(in crate::hir) fn value(&self, id: ValueId) -> ValueFact {
        self.values
            .get(id.0 as usize)
            .copied()
            .unwrap_or(ValueFact::Unknown(Unknown::Budget))
    }
}

fn incoming(func: &Func, budget: &mut Budget) -> Result<Vec<Vec<ValueId>>, ()> {
    budget.charge(func.values.len())?;
    let mut incoming = vec![Vec::new(); func.values.len()];
    for block in &func.blocks {
        budget.charge(1)?;
        budget.charge(block.params.len())?;
        let mut edge = |target: hir::BlockId, arguments: &[ValueId]| {
            // Charge the full edge, including repeated arguments, before
            // appending anything. No predecessor helper clones it first.
            budget.charge(arguments.len())?;
            for (&param, &argument) in func.blocks[target.0 as usize].params.iter().zip(arguments) {
                incoming[param.0 as usize].push(argument);
            }
            Ok::<(), ()>(())
        };
        match &block.terminator {
            Terminator::Jump { target, args } => edge(*target, args)?,
            Terminator::Branch {
                then_target,
                then_args,
                else_target,
                else_args,
                ..
            } => {
                edge(*then_target, then_args)?;
                edge(*else_target, else_args)?;
            }
            _ => {}
        }
    }
    Ok(incoming)
}

fn analyze(
    func: &Func,
    read: impl Fn(ValueId) -> Option<ValueFact>,
    budget: &mut Budget,
) -> Result<Vec<ValueFact>, ()> {
    let incoming = incoming(func, budget)?;
    budget.charge(func.values.len())?;
    let mut values: Vec<_> = func
        .values
        .iter()
        .enumerate()
        .map(|(at, op)| {
            let id = ValueId(u32::try_from(at).expect("bounded scalar values"));
            read(id).or_else(|| scalar(func, op))
        })
        .collect();
    let mut contexts = None;
    loop {
        let mut changed = false;
        for block in &func.blocks {
            for &id in block.params.iter().chain(&block.ops) {
                budget.charge(1)?;
                let at = id.0 as usize;
                if values[at].is_none()
                    && let Some(fact) =
                        propagated(func, &incoming, &mut contexts, budget, id, &values)?
                {
                    values[at] = Some(fact);
                    changed = true;
                }
            }
        }
        if !changed {
            break;
        }
    }
    Ok(values
        .into_iter()
        .map(|value| value.unwrap_or(ValueFact::Unknown(Unknown::RecursiveValue)))
        .collect())
}

fn propagated(
    func: &Func,
    incoming: &[Vec<ValueId>],
    contexts: &mut Option<refine::Contexts>,
    budget: &mut Budget,
    id: ValueId,
    values: &[Option<ValueFact>],
) -> Result<Option<ValueFact>, ()> {
    Ok(match &func.value(id).kind {
        OpKind::Erase { value, .. } => values[value.0 as usize].map(|fact| {
            if matches!(func.value(*value).ty, HirType::Managed(_))
                && matches!(fact, ValueFact::Known { tags, .. }
                    if tags.intersects(Tags::NULL.union(Tags::UNDEFINED)))
            {
                // Keep the possible zero-pointer alternatives. A concrete
                // non-null producer, such as a string literal, needs neither.
                fact.join(ValueFact::Known {
                    tags: Tags::NULL.union(Tags::UNDEFINED),
                    numbers: Facts::BOTTOM,
                })
            } else {
                fact
            }
        }),
        OpKind::Convert(value) | OpKind::Unerase { value, .. }
            if func.value(id).ty == (HirType::Float { bits: 64 }) =>
        {
            let incoming = values[value.0 as usize];
            match incoming {
                Some(fact) => {
                    let fact = if fact.numeric().is_some() {
                        fact
                    } else {
                        if contexts.is_none() {
                            *contexts = Some(refine::Contexts::new(func, budget)?);
                        }
                        contexts
                            .as_ref()
                            .ok_or(())?
                            .at(func, id, *value, fact, budget)?
                    };
                    // An unproved coercion still returns a number, but not a
                    // bounded one. Never use just the numeric subset while
                    // undefined or managed alternatives remain possible.
                    Some(ValueFact::number(fact.numeric().unwrap_or(Facts::TOP)))
                }
                None => None,
            }
        }
        OpKind::Convert(value) | OpKind::Unerase { value, .. } => values[value.0 as usize],
        OpKind::BlockParam(_) => {
            budget.charge(incoming[id.0 as usize].len())?;
            join_ready(&incoming[id.0 as usize], values)
        }
        _ => Some(ValueFact::Unknown(Unknown::ExternalValue)),
    })
}

fn join_ready(arriving: &[ValueId], values: &[Option<ValueFact>]) -> Option<ValueFact> {
    let mut sources = arriving.iter();
    let mut result = values[sources.next()?.0 as usize]?;
    for source in sources {
        result = result.join(values[source.0 as usize]?);
    }
    Some(result)
}

pub(in crate::hir) fn scalar(func: &Func, op: &hir::Op) -> Option<ValueFact> {
    let known = |tags| {
        Some(ValueFact::Known {
            tags,
            numbers: Facts::BOTTOM,
        })
    };
    match &op.kind {
        OpKind::ConstString(_) => return known(Tags::STRING),
        OpKind::ConstUndefined => return Some(ValueFact::undefined()),
        OpKind::ConstNull => return known(Tags::NULL),
        OpKind::Erase { .. } | OpKind::Unerase { .. } | OpKind::BlockParam(_)
            if op.ty == HirType::Erased =>
        {
            return None;
        }
        OpKind::Unerase { .. } | OpKind::BlockParam(_)
            if op.ty == (HirType::Float { bits: 64 }) =>
        {
            return None;
        }
        OpKind::Convert(value)
            if op.ty == (HirType::Float { bits: 64 })
                && matches!(
                    func.value(*value).ty,
                    HirType::Int {
                        bits: 8 | 16 | 32,
                        ..
                    } | HirType::Float { bits: 32 | 64 }
                ) =>
        {
            return None;
        }
        _ => {}
    }
    match op.ty {
        HirType::PossiblyUndefined(_)
            if matches!(&op.kind,
                OpKind::Call { callee: Callee::External(name), .. }
                    if tables::column_access(name) == Some(ColumnAccess::Read { optional: true })
            ) =>
        {
            None
        }
        HirType::Float { bits: 64 } => Some(ValueFact::number(match op.kind {
            OpKind::ConstFloat(value) => Facts::constant(value),
            _ => Facts::TOP,
        })),
        // A narrower store may round a constant across an int32 boundary.
        // This first numeric consumer makes no range claim for that storage.
        HirType::Float { .. } => Some(ValueFact::number(Facts::TOP)),
        HirType::Int { bits, signed } => {
            let facts = if bits <= 32 {
                let (lo, hi) = if signed {
                    let edge = 2_f64.powi(i32::from(bits) - 1);
                    (-edge, edge - 1.0)
                } else {
                    (0.0, 2_f64.powi(i32::from(bits)) - 1.0)
                };
                Facts::new(lo, hi, true, false, false)
            } else {
                Facts::TOP
            };
            Some(ValueFact::number(facts))
        }
        HirType::Bool => known(Tags::BOOLEAN),
        HirType::Managed(_) | HirType::BigInt => {
            known(Tags::REFERENCE.union(Tags::NULL).union(Tags::UNDEFINED))
        }
        HirType::Erased => match op.kind {
            OpKind::Call { .. } | OpKind::Convert(_) => None,
            _ => Some(ValueFact::Unknown(Unknown::ExternalValue)),
        },
        _ => Some(ValueFact::Unknown(Unknown::ExternalValue)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hir::contents::CollectionSlot;
    use hir::memory::{Contents, Limits};
    use hir::{Absent, Block, JsText, ManagedType, Op, Origin, Program, Terminator};
    use nts_diagnostics::{Location, SourceId, Span};
    use rustc_hash::FxHashMap;

    mod numeric;

    fn origin() -> Origin {
        Origin::source(Location {
            file: SourceId(0),
            span: Span::new(0, 1),
        })
    }

    fn op(kind: OpKind, ty: HirType) -> Op {
        Op {
            kind,
            ty,
            origin: origin(),
        }
    }
    fn number() -> HirType {
        HirType::Float { bits: 64 }
    }
    fn string() -> HirType {
        HirType::Managed(ManagedType::String)
    }
    fn map(value: HirType) -> HirType {
        HirType::Managed(ManagedType::Map(Box::new(string()), Box::new(value)))
    }
    fn call(name: &str, args: &[u32], ty: HirType) -> Op {
        op(
            OpKind::Call {
                callee: Callee::External(name.to_owned()),
                args: args.iter().copied().map(ValueId).collect(),
                frame: None,
            },
            ty,
        )
    }
    fn erase(value: u32) -> Op {
        op(
            OpKind::Erase {
                value: ValueId(value),
                absent: Absent::Impossible,
                slots: Absent::Impossible,
            },
            HirType::Erased,
        )
    }

    // The receiver is declared number-valued; writes go through an erased and
    // widened view. Only the actual producer of value 4 differs in the pair.
    fn fixture(stored: Op) -> Func {
        let values = vec![
            op(
                OpKind::ConstInt(i128::from(hir::tables::STRING)),
                hir::tables::KIND_TYPE,
            ),
            call("nts_map_new", &[0], map(number())),
            op(
                OpKind::ConstString(JsText::Utf8("key".to_owned())),
                string(),
            ),
            erase(2),
            stored,
            erase(4),
            erase(1),
            op(
                OpKind::Unerase {
                    value: ValueId(6),
                    failure: None,
                },
                map(HirType::Erased),
            ),
            call("nts_map_set", &[7, 3, 5, 0], map(HirType::Erased)),
            call("nts_map_get", &[1, 3, 0], HirType::Erased),
            op(OpKind::Release(ValueId(9)), HirType::Void),
        ];
        Func {
            name: "closed".to_owned(),
            params: Vec::new(),
            return_type: HirType::Void,
            blocks: vec![Block {
                params: Vec::new(),
                ops: (0..values.len())
                    .map(|n| ValueId(u32::try_from(n).expect("small fixture")))
                    .collect(),
                terminator: Terminator::Return(None),
            }],
            values,
            origin: origin(),
            exported: true,
            raises: false,
            initializes_receiver: false,
            async_result: None,
            frame: None,
            abstract_declaration: false,
            obligations: Vec::new(),
            exact: FxHashMap::default(),
            written_return: None,
            result_absent: Absent::Impossible,
            validation: None,
            written_return_elements: Vec::new(),
        }
    }

    fn facts(body: &Func) -> FunctionFacts {
        let program = Program {
            funcs: vec![body.clone()],
            ..Program::default()
        };
        let contents = hir::memory::Contents::observe(&program);
        FunctionFacts::of(body, |id| contents.read(0, id))
    }

    fn push(func: &mut Func, value: Op) -> ValueId {
        let id = ValueId(u32::try_from(func.values.len()).expect("small fixture"));
        func.values.push(value);
        func.blocks[0].ops.push(id);
        id
    }

    fn through_callee(stored: Op, reverse: bool) -> (Program, ValueId) {
        let mut caller = fixture(op(OpKind::ConstFloat(4.0), number()));
        caller.values[8] = call("nts_map_set", &[1, 3, 5, 0], map(number()));
        let view = map(HirType::Erased);
        let mut writer = caller.clone();
        writer.name = "write_wide".to_owned();
        writer.exported = false;
        writer.params = vec![hir::Param {
            name: "receiver".to_owned(),
            ty: view.clone(),
            origin: origin(),
            shape: hir::ParamShape::Ordinary,
            known: Facts::TOP,
            written: None,
        }];
        writer.values = vec![
            op(OpKind::Param(0), view.clone()),
            caller.value(ValueId(0)).clone(),
            caller.value(ValueId(2)).clone(),
            erase(2),
            stored,
            erase(4),
            call("nts_map_set", &[0, 3, 5, 1], view),
        ];
        writer.blocks[0].ops = (0..7).map(ValueId).collect();
        let write = push(
            &mut caller,
            op(
                OpKind::Call {
                    callee: Callee::Direct(writer.name.clone()),
                    args: vec![ValueId(7)],
                    frame: None,
                },
                HirType::Void,
            ),
        );
        if reverse {
            caller.blocks[0].ops.swap(8, write.0 as usize);
        }
        (
            Program {
                funcs: vec![caller, writer],
                ..Program::default()
            },
            write,
        )
    }

    #[test]
    fn every_aliasing_store_reaches_the_writer_set() {
        for reverse in [false, true] {
            let (program, _) = through_callee(
                op(
                    OpKind::ConstString(JsText::Utf8("actual".to_owned())),
                    string(),
                ),
                reverse,
            );
            let contents = Contents::observe(&program);
            assert_eq!(contents.failure(), None);
            let [row] = contents.allocations() else {
                panic!("one Map allocation")
            };
            for writers in [&row.key_writers, &row.value_writers] {
                let sites: Vec<_> = writers.iter().map(|w| (w.function, w.operation)).collect();
                assert_eq!(sites, [(0, ValueId(8)), (1, ValueId(6))]);
            }
        }
    }

    #[test]
    fn membership_caches_do_not_write_slots_and_only_map_has_accepts_a_raw_receiver() {
        // Pass the same receiver directly in both arms to isolate the helper's
        // ABI rule from the erasure that normally precedes table membership.
        for (membership, raw) in [
            (call("nts_map_has", &[1, 3, 0], HirType::Bool), true),
            (
                call(
                    "nts_table_membership",
                    &[1, 3],
                    HirType::Int {
                        bits: 32,
                        signed: true,
                    },
                ),
                false,
            ),
        ] {
            let mut caller = fixture(op(OpKind::ConstFloat(4.0), number()));
            caller.blocks[0].ops.retain(|id| !matches!(id.0, 6 | 7));
            caller.values[8] = call("nts_map_set", &[1, 3, 5, 0], map(number()));
            push(&mut caller, membership);
            let program = Program {
                funcs: vec![caller],
                ..Program::default()
            };
            let contents = Contents::observe(&program);
            assert_eq!(contents.failure(), None);
            let [row] = contents.allocations() else {
                panic!("one Map allocation")
            };
            assert_eq!(row.open_route, None);
            assert_eq!(row.value_slot, ValueFact::number(Facts::constant(4.0)));
            for writers in [&row.key_writers, &row.value_writers] {
                assert!(matches!(writers.as_slice(), [writer] if writer.operation == ValueId(8)));
            }
            assert_eq!(contents.raw_number_column(0, ValueId(1)), raw);
        }
    }

    #[test]
    fn widened_writer_joins_the_actual_payload_in_either_order() {
        for reverse in [false, true] {
            for (stored, tags) in [
                (op(OpKind::ConstFloat(9.0), number()), Tags::NUMBER),
                (
                    op(
                        OpKind::ConstString(JsText::Utf8("actual".to_owned())),
                        string(),
                    ),
                    Tags::NUMBER.union(Tags::STRING),
                ),
            ] {
                let (program, _) = through_callee(stored, reverse);
                let contents = Contents::observe(&program);
                for (function, receiver) in [(0, ValueId(1)), (0, ValueId(7)), (1, ValueId(0))] {
                    let fact = contents.slot(function, receiver, CollectionSlot::Value);
                    assert!(
                        matches!(fact, ValueFact::Known { tags: actual, .. } if actual == tags),
                        "{function} {receiver:?}: {fact:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn an_unknown_arrival_vetoes_a_known_collection_in_another_context() {
        let (mut program, _) = through_callee(op(OpKind::ConstFloat(9.0), number()), false);
        program.funcs[1].exported = true;
        let contents = Contents::observe(&program);

        let [row] = contents.allocations() else {
            panic!("one Map allocation");
        };
        assert!(row.value_slot.numeric().is_some());
        assert_eq!(row.value_writers.len(), 2);
        assert_eq!(
            contents.slot(1, ValueId(0), CollectionSlot::Value),
            ValueFact::Unknown(Unknown::AmbiguousIdentity),
        );
    }

    #[test]
    fn an_open_writer_and_budget_never_publish_the_closed_prefix() {
        let (mut program, _) = through_callee(op(OpKind::ConstFloat(9.0), number()), false);
        push(
            &mut program.funcs[1],
            call("unknown_writer", &[0], HirType::Void),
        );
        let contents = Contents::observe(&program);
        let [row] = contents.allocations() else {
            panic!("one Map allocation")
        };
        assert_eq!(
            row.open_route.as_deref(),
            Some("foreign or unresolved operation")
        );
        assert_eq!(row.value_slot, ValueFact::Unknown(Unknown::OpenWriterSet));
        assert_eq!(row.value_writers.len(), 2);
        let bounded = Contents::observe_with_limits(
            &program,
            Limits {
                work_per_operation: 1,
                ..Limits::default()
            },
        );
        assert!(bounded.allocations().is_empty());
        assert_eq!(
            bounded.slot(0, ValueId(1), CollectionSlot::Value),
            ValueFact::Unknown(Unknown::Budget)
        );
    }

    #[test]
    fn iterable_writer_slots_keep_the_values_instead_of_the_constructed_map_type() {
        let tuple_entry = op(
            OpKind::ConstString(JsText::Utf8("entry".to_owned())),
            string(),
        );
        let mut body = fixture(tuple_entry);
        body.values[0].kind = OpKind::ConstInt(i128::from(hir::tables::NUMBER));
        body.values[1].ty =
            HirType::Managed(ManagedType::Map(Box::new(number()), Box::new(number())));
        // The iterable fill loop calls the ordinary setter. Here the two
        // operands are the payloads read from its actual [string, string].
        body.values[8] = call("nts_map_set", &[1, 3, 5, 0], HirType::Void);
        let program = Program {
            funcs: vec![body],
            ..Program::default()
        };
        let contents = Contents::observe(&program);
        for slot in [CollectionSlot::Key, CollectionSlot::Value] {
            assert!(contents.slot(0, ValueId(1), slot).has_only(Tags::STRING));
        }
        assert!(!contents.raw_number_column(0, ValueId(1)));
    }

    #[test]
    fn set_elements_are_keys_and_only_keys_normalize_negative_zero() {
        let mut body = fixture(op(OpKind::ConstFloat(-0.0), number()));
        body.values[0].kind = OpKind::ConstInt(i128::from(hir::tables::NUMBER));
        let set = HirType::Managed(ManagedType::Set(Box::new(number())));
        body.values[1] = call("nts_set_new", &[0], set.clone());
        body.values[8] = call("nts_set_add", &[1, 5, 0], set);
        body.blocks[0].ops.retain(|id| id.0 <= 5 || id.0 == 8);
        let map = fixture(op(OpKind::ConstFloat(-0.0), number()));
        let program = Program {
            funcs: vec![
                body,
                Func {
                    name: "map".into(),
                    ..map
                },
            ],
            ..Program::default()
        };
        let contents = Contents::observe(&program);
        let key = contents
            .slot(0, ValueId(1), CollectionSlot::Key)
            .numeric()
            .expect("Set key");
        let value = contents
            .slot(1, ValueId(1), CollectionSlot::Value)
            .numeric()
            .expect("Map value");
        assert!(!key.maybe_negative_zero);
        assert!(value.maybe_negative_zero);
        assert_eq!(
            contents.slot(0, ValueId(1), CollectionSlot::Value),
            ValueFact::empty()
        );
    }

    #[test]
    fn export_and_erased_field_open_an_otherwise_closed_map() {
        for publish in [true, false] {
            let mut body = fixture(op(OpKind::ConstFloat(4.0), number()));
            let holder = hir::TypeId(100);
            if publish {
                body.return_type = map(number());
                body.blocks[0].terminator = Terminator::Return(Some(ValueId(1)));
            } else {
                let object = push(
                    &mut body,
                    op(
                        OpKind::ObjectNew { frame: false },
                        HirType::Managed(ManagedType::Object(holder)),
                    ),
                );
                push(
                    &mut body,
                    op(
                        OpKind::FieldSet {
                            object,
                            field: 0,
                            value: ValueId(6),
                        },
                        HirType::Void,
                    ),
                );
            }
            let program = Program {
                funcs: vec![body],
                layouts: vec![hir::Layout {
                    types: vec![holder],
                    name: "Holder".into(),
                    fields: vec![hir::Field {
                        name: "anyField".into(),
                        ty: HirType::Erased,
                        written: None,
                        declared_by: None,
                        readonly: false,
                    }],
                    methods: Vec::new(),
                    interfaces: Vec::new(),
                    base: None,
                }],
                ..Program::default()
            };
            let contents = Contents::observe(&program);
            let [row] = contents.allocations() else {
                panic!("one Map allocation")
            };
            assert_eq!(row.value_slot, ValueFact::Unknown(Unknown::OpenWriterSet));
            assert_eq!(
                row.open_route.as_deref(),
                Some(if publish {
                    "exported value or module slot"
                } else {
                    "any-typed field"
                }),
            );
        }
    }
}
