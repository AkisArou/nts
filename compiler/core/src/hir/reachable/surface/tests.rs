use super::*;
use crate::hir::{Absent, Field, Global, Layout, SYNTHETIC_CLOSURES};
use nts_semantic_schema::Origin;

#[derive(Default, Debug)]
struct Counts([usize; 12]);

impl Observer for Counts {
    fn visit(&mut self, work: Work) {
        self.0[work as usize] += 1;
    }
}

fn object(id: u32) -> HirType {
    HirType::Managed(ManagedType::Object(TypeId(id)))
}

fn layout(types: Vec<TypeId>, fields: Vec<HirType>) -> Layout {
    Layout {
        name: format!("Record{}", types[0].0),
        types,
        fields: fields
            .into_iter()
            .enumerate()
            .map(|(index, ty)| Field {
                name: format!("field{index}").into(),
                ty,
                written: None,
                declared_by: None,
                readonly: true,
            })
            .collect(),
        methods: std::collections::BTreeMap::new(),
        interfaces: Vec::new(),
        base: None,
    }
}

fn publish(program: &mut Program, id: u32) {
    let name = format!("value{}", program.globals.len());
    program.public_api.push((name.clone(), name.clone()));
    program.globals.push(Global {
        name,
        ty: object(id),
        written: None,
        constant: true,
        initial: 0.0,
        exported: true,
        deferred: false,
        origin: origin(),
    });
}

fn origin() -> Origin {
    Origin::source(nts_diagnostics::Location {
        file: nts_diagnostics::SourceId(0),
        span: nts_diagnostics::Span::new(0, 0),
    })
}

fn closure(program: &mut Program, index: u32, face: Option<TypeId>, return_type: HirType) {
    program.closure_slot = Some(0);
    let mut body = layout(vec![TypeId(SYNTHETIC_CLOSURES + index)], Vec::new());
    body.base = face;
    let name = format!("Closure{index}#call");
    body.methods.insert(0, name.clone());
    program.layouts.push(body);
    program.funcs.push(Func {
        name,
        params: Vec::new(),
        return_type,
        values: Vec::new(),
        blocks: Vec::new(),
        origin: origin(),
        exported: false,
        raises: false,
        initializes_receiver: false,
        abstract_declaration: false,
        async_result: None,
        frame: None,
        obligations: Vec::new(),
        exact: FxHashMap::default(),
        written_return: None,
        result_absent: Absent::Impossible,
        validation: None,
        written_return_elements: Vec::new(),
    });
}

fn visit<'p>(program: &'p Program, counts: &mut Counts) -> Vec<&'p str> {
    let by_name = program
        .funcs
        .iter()
        .enumerate()
        .map(|(index, func)| (func.name.as_str(), index))
        .collect();
    let entries = observed(program, &[], Roots::EntrySurface, &by_name, counts);
    entries
        .frames
        .into_iter()
        .map(|(_, name)| name)
        .chain(entries.faces)
        .collect()
}

fn cyclic_records(n: u32) -> Program {
    let mut program = Program::default();
    for index in 0..n {
        let record = index + 1;
        let alias = n + record;
        program.layouts.push(layout(
            vec![TypeId(record), TypeId(alias)],
            vec![
                object(SYNTHETIC_CLOSURES + index),
                HirType::Managed(ManagedType::Array(Box::new(object((index + 1) % n + 1)))),
                object(1),
            ],
        ));
        // Distinct roots, repeated roots and aliases share the same walk. The
        // array edge nests records into one cycle; every record also shares 1.
        for id in [record, record, alias] {
            publish(&mut program, id);
        }
        closure(&mut program, index, None, HirType::Void);
    }
    program
}

#[test]
fn exported_shared_nested_and_cyclic_records_have_linear_actual_work() {
    for n in [16, 64, 256] {
        let program = cyclic_records(n);
        let mut counts = Counts::default();
        let found = visit(&program, &mut counts);
        assert_eq!(found.len(), n as usize);
        let expected = [0, 1, 3, 3, 2, 3, 9, 3, 2, 3, 1, 0].map(|factor| factor * n as usize);
        assert_eq!(counts.0, expected, "{n}: {counts:?}");
        println!(
            "surface_records n={n} visits={:?} total={}",
            counts.0,
            counts.0.iter().sum::<usize>()
        );
    }
}

#[test]
fn every_matching_layout_contributes_even_when_aliases_share_a_layout() {
    let mut program = Program {
        layouts: vec![
            layout(vec![TypeId(1), TypeId(2)], vec![object(SYNTHETIC_CLOSURES)]),
            layout(vec![TypeId(1)], vec![object(SYNTHETIC_CLOSURES + 1)]),
        ],
        ..Program::default()
    };
    closure(&mut program, 0, None, HirType::Void);
    closure(&mut program, 1, None, HirType::Void);
    publish(&mut program, 1);
    publish(&mut program, 2);
    let mut counts = Counts::default();
    let found = visit(&program, &mut counts);
    assert_eq!(found, ["Closure0#call", "Closure1#call"]);
    assert_eq!(counts.0[Work::LayoutEdge as usize], 5);
    assert_eq!(counts.0[Work::Layout as usize], 4);
    assert_eq!(counts.0[Work::Field as usize], 2);
}

#[test]
fn recursive_callable_results_visit_each_concrete_entry_once() {
    let mut program = Program::default();
    // F = () => F, Left = () => Right, Right = () => Left.
    for (id, result) in [(1, 1), (2, 3), (3, 2)] {
        program.layouts.push(layout(vec![TypeId(id)], Vec::new()));
        closure(&mut program, id, Some(TypeId(id)), object(result));
    }
    publish(&mut program, 1);
    publish(&mut program, 2);
    let mut counts = Counts::default();
    let found = visit(&program, &mut counts);
    assert_eq!(found, ["Closure1#call", "Closure2#call", "Closure3#call"]);
    assert_eq!(counts.0[Work::Callable as usize], found.len());
    assert_eq!(counts.0[Work::Type as usize], 2 + 2 * found.len());
}
