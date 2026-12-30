//! Project native tables onto their readers without changing logical dispatch.
//!
//! Each surviving logical selector has one column. Selectors can share a
//! column when no layout writes both and no reader can observe the other's
//! body. Equal physical rows share storage, including their observable nulls.

use std::collections::{BTreeMap, BTreeSet};

use rustc_hash::{FxHashMap, FxHashSet};

use super::{Callee, Func, HirType, Layout, ManagedType, OpKind, Program};

use colour::Incidences;

pub mod callbacks;
mod colour;

mod default_getters;

/// One whole-program mapping, consumed by both native backends.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NativeDispatch {
    /// Logical selector to native column; `None` means no native reader.
    pub columns: Vec<Option<u32>>,
    /// Number of assigned physical columns, including callback adapters.
    pub width: u32,
    callback_columns: BTreeMap<u32, u32>,
    /// Bodies whose only references were in omitted table columns.
    omitted_bodies: FxHashSet<String>,
    /// Only proven table-only constant getters may change their native target.
    aliases: BTreeMap<String, String>,
    /// Rows are interned through their last written or observable column.
    rows: Vec<Vec<Option<String>>>,
    layout_rows: BTreeMap<String, Option<usize>>,
}

impl NativeDispatch {
    /// An omitted or invalid column is never an identity fallback.
    #[must_use]
    pub fn column(&self, selector: u32) -> Option<u32> {
        self.columns
            .get(selector as usize)
            .copied()
            .flatten()
            .filter(|column| *column < self.width)
    }

    /// The runtime's void callback ABI has an entry distinct from a
    /// selector's ordinary call ABI.
    #[must_use]
    pub fn callback_column(&self, selector: u32) -> Option<u32> {
        self.callback_columns.get(&selector).copied()
    }

    pub(super) fn validate_rows(&self, program: &Program) -> Result<(), String> {
        let incidences = Incidences::collect(program);
        incidences.validate(self)?;
        let aliases = default_getters::aliases(program, &self.columns);
        if aliases != self.aliases {
            return Err("native body aliases lack their prepared constant-getter proof".to_owned());
        }
        let (rows, layouts) = intern_rows(program, self, &incidences)?;
        if rows != self.rows || layouts != self.layout_rows {
            return Err("native rows differ from their complete logical projection".to_owned());
        }
        Ok(())
    }
}

impl Program {
    /// Every function a dispatch can call without naming it: each layout's
    /// table rows, and the default an interface field's selector calls on a
    /// class with no row (`interface_access::Plan::default_for`).
    ///
    /// One answer for every pass that has to keep such a function's
    /// convention fixed. Five of them derived it from the rows alone, and a
    /// default reached through no row had its return narrowed to `i32` under a
    /// selector declared `f64`.
    pub fn dispatch_targets(&self) -> impl Iterator<Item = &str> {
        self.dispatch_entries().map(|(_, body)| body)
    }

    /// The same complete dispatch authority, retaining each logical selector.
    /// Rows precede interface defaults; source order and duplicates are kept.
    pub fn dispatch_entries(&self) -> impl Iterator<Item = (u32, &str)> {
        self.layouts
            .iter()
            .flat_map(|layout| {
                layout
                    .methods
                    .iter()
                    .map(|(&slot, body)| (slot, body.as_str()))
            })
            .chain(self.interface_access.defaults())
    }

    /// Native code, without bodies made unreferenced by table projection.
    /// Logical declarations remain available for signatures and JVM emission.
    /// If a body is wrongly omitted, a surviving reference fails compilation
    /// or linking as an undefined symbol; it cannot silently call another body.
    pub fn native_funcs(&self) -> impl Iterator<Item = &Func> {
        self.funcs.iter().filter(|func| {
            !self.is_signature_only(&func.name)
                && self.native_dispatch.as_ref().is_none_or(|table| {
                    !table.omitted_bodies.contains(&func.name)
                        && !table.aliases.contains_key(&func.name)
                })
        })
    }

    /// Native position of a logical selector. Raw HIR has identity tables.
    #[must_use]
    pub fn native_column(&self, selector: u32) -> Option<u32> {
        self.native_dispatch
            .as_ref()
            .map_or(Some(selector), |table| table.column(selector))
    }

    /// The same projection for both native emitters. A row with no remaining
    /// body is emitted as no table, as an empty logical row already is.
    pub fn native_methods<'a>(
        &'a self,
        layout: &'a Layout,
    ) -> Result<Vec<Option<&'a str>>, String> {
        let Some(table) = &self.native_dispatch else {
            let mut row = vec![None; layout.raw_method_span()];
            for (&slot, name) in &layout.methods {
                if !self.is_signature_only(name) {
                    row[slot as usize] = Some(name.as_str());
                }
            }
            return Ok(row);
        };
        let Some(index) = self.native_table_index(layout)? else {
            return Ok(Vec::new());
        };
        table
            .rows
            .get(index)
            .map(|row| row.iter().map(Option::as_deref).collect())
            .ok_or_else(|| format!("native row {index} is absent"))
    }

    /// One stable row identity for both native emitters. Raw HIR keeps its
    /// per-layout tables; a prepared empty row needs no table at all.
    pub fn native_table_index(&self, layout: &Layout) -> Result<Option<usize>, String> {
        let Some(table) = &self.native_dispatch else {
            return Ok(None);
        };
        table
            .layout_rows
            .get(&layout.name)
            .copied()
            .ok_or_else(|| format!("layout `{}` has no native row", layout.name))
    }
}

type Rows = Vec<Vec<Option<String>>>;
type LayoutRows = BTreeMap<String, Option<usize>>;

fn intern_rows(
    program: &Program,
    table: &NativeDispatch,
    incidences: &Incidences,
) -> Result<(Rows, LayoutRows), String> {
    let global_span = incidences.global_span(table);
    let mut projected = BTreeMap::new();
    let mut distinct = BTreeSet::new();
    for (layout, incidence) in program.layouts.iter().zip(&incidences.layouts) {
        if incidence.writes.is_empty() {
            projected.insert(layout.name.clone(), Vec::new());
            continue;
        }
        let mut row = vec![None; global_span];
        let mut owners = FxHashMap::default();
        for &slot in &incidence.writes {
            let column = table
                .column(slot)
                .ok_or_else(|| format!("no column for selector {slot}"))?;
            if let Some(other) = owners.insert(column, slot) {
                return Err(format!(
                    "selectors {other} and {slot} both write native column {column}"
                ));
            }
            if row.len() <= column as usize {
                row.resize(column as usize + 1, None);
            }
            let body = &layout.methods[&slot];
            if !program.is_signature_only(body) {
                row[column as usize] = Some(table.aliases.get(body).unwrap_or(body).clone());
            }
        }
        incidence.observe(table, &mut row, &owners)?;
        distinct.insert(row.clone());
        projected.insert(layout.name.clone(), row);
    }
    let indexes: BTreeMap<_, _> = distinct
        .into_iter()
        .enumerate()
        .map(|(index, row)| (row, index))
        .collect();
    let layouts = projected
        .into_iter()
        .map(|(name, row)| (name, indexes.get(&row).copied()))
        .collect();
    let rows = indexes.into_keys().collect();
    Ok((rows, layouts))
}

/// Run after preparation has shaped functions and layouts. A caller that
/// rewrites a prepared program must rebuild the projection before emission.
pub fn plan(program: &mut Program) {
    let start = std::env::var_os("NTS_NATIVE_DISPATCH_TRACE").map(|_| std::time::Instant::now());
    let incidences = Incidences::collect(program);
    let mut table = NativeDispatch {
        columns: vec![None; incidences.selector_span()],
        width: 0,
        callback_columns: BTreeMap::new(),
        omitted_bodies: FxHashSet::default(),
        aliases: BTreeMap::new(),
        rows: Vec::new(),
        layout_rows: BTreeMap::new(),
    };
    let conflict_probes = if start.is_some() {
        incidences.assign::<true>(&mut table)
    } else {
        incidences.assign::<false>(&mut table)
    };
    let colour_time = start.map(|start| start.elapsed());
    table.aliases = default_getters::aliases(program, &table.columns);
    if let Ok((rows, layouts)) = intern_rows(program, &table, &incidences) {
        table.rows = rows;
        table.layout_rows = layouts;
    }
    if let Some(elapsed) = colour_time {
        incidences.trace(&table, conflict_probes, elapsed);
    }
    table.omitted_bodies = omitted_bodies(program, &table);
    program.native_dispatch = Some(table);
}

/// A conservative emission view, not another whole-program DCE. Only unread
/// table bodies and their callees can be omitted; unrelated functions stay.
/// Projected rows, public/foreign entries and printing keep their bodies, and
/// a walk keeps direct callees and targets codegen names inside native bridges.
fn omitted_bodies(program: &Program, table: &NativeDispatch) -> FxHashSet<String> {
    let mut candidates = FxHashSet::default();
    let mut pending = Vec::new();
    for layout in &program.layouts {
        for (&selector, body) in &layout.methods {
            if table
                .columns
                .get(selector as usize)
                .is_some_and(Option::is_some)
            {
                pending.push(body.as_str());
            } else {
                candidates.insert(body.as_str());
            }
        }
    }
    // A selector's default is called only by a dispatch through that
    // selector. Where no surviving call reads it, the default is as
    // unreferenced as an omitted column's rows, and C rejects an unused
    // static (`benchmarks/cases/in-narrowing`, -Werror,-Wunused-function).
    //
    // **One body can serve two selectors** -- a getter's and its raising
    // twin's -- so it is unreferenced only when *none* of them is read.
    // Asked per selector, an unread raising twin dropped `aborted`'s default
    // while the ordinary selector still called it, and five runtime modules
    // named an undeclared function.
    let read = |selector: u32| {
        table
            .columns
            .get(selector as usize)
            .is_some_and(Option::is_some)
    };
    let mut serves: FxHashMap<&str, bool> = FxHashMap::default();
    for (selector, body) in program.interface_access.defaults() {
        *serves.entry(body).or_default() |= read(selector);
    }
    candidates.extend(
        serves
            .into_iter()
            .filter(|(_, read)| !read)
            .map(|(body, _)| body),
    );
    let by_name: FxHashMap<&str, &Func> = program
        .funcs
        .iter()
        .map(|func| (func.name.as_str(), func))
        .collect();
    let layouts = super::fields::LayoutIndex::build(program);
    // A removed uniform entry can be the only caller of a non-table helper,
    // such as the written closure's raising body. Include those descendants
    // before rooting the unrelated code; any real use below keeps them back.
    let candidates = follow_calls(
        program,
        &by_name,
        &layouts,
        candidates.into_iter().collect(),
    );
    pending.extend(
        program
            .funcs
            .iter()
            .filter(|func| !candidates.contains(func.name.as_str()))
            .map(|func| func.name.as_str()),
    );
    pending.extend(super::reachable::root_names(
        program,
        super::reachable::Roots::EveryExport,
    ));
    // Class members are published under their owner's name, not their own.
    let published: FxHashSet<&str> = program
        .public_api
        .iter()
        .map(|(name, _)| name.as_str())
        .collect();
    pending.extend(program.funcs.iter().filter_map(|func| {
        func.name
            .split_once('#')
            .is_some_and(|(owner, _)| published.contains(owner))
            .then_some(func.name.as_str())
    }));
    pending.extend(program.printing_functions());
    // What a host's void entry calls: a closure that takes parameters is
    // reached through its uniform body, which no dispatch need read.
    let callbacks = callbacks::Callbacks::of(program);
    pending.extend(
        callbacks
            .bodies
            .iter()
            .filter_map(|&callback| callbacks.entry(callback))
            .map(|entry| entry.function.name.as_str()),
    );
    pending.extend(program.primitive_functions());
    let kept = follow_calls(program, &by_name, &layouts, pending);
    candidates
        .difference(&kept)
        .map(|name| (*name).to_owned())
        .collect()
}

fn follow_calls<'p>(
    program: &'p Program,
    by_name: &FxHashMap<&str, &'p Func>,
    layouts: &super::fields::LayoutIndex,
    mut pending: Vec<&'p str>,
) -> FxHashSet<&'p str> {
    let mut kept = FxHashSet::default();
    while let Some(name) = pending.pop() {
        if !kept.insert(name) {
            continue;
        }
        let Some(func) = by_name.get(name) else {
            continue;
        };
        for op in func
            .blocks
            .iter()
            .flat_map(|b| &b.ops)
            .map(|v| func.value(*v))
        {
            match &op.kind {
                OpKind::Call {
                    callee: Callee::Direct(target),
                    ..
                }
                | OpKind::Suspend { resume: target, .. } => pending.push(target),
                OpKind::NativeBridge {
                    closure, bridging, ..
                } => {
                    pending.extend(bridging.converted.iter().map(|c| c.function.as_str()));
                    if let HirType::Managed(ManagedType::Object(ty)) = func.value(*closure).ty
                        && let Some(at) = layouts.of_class(ty)
                        && let Some(target) = program.layouts[at].closure_call()
                    {
                        pending.push(target);
                    }
                }
                _ => {}
            }
        }
    }
    kept
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hir::interface_access::Receivers;
    use crate::hir::{Block, Func, Op, Printed, Terminator, ValueId};
    use nts_diagnostics::{Location, SourceId, Span};
    use nts_semantic_schema::{GeneratedReason, Origin, TypeId};

    fn function(name: &str, selectors: &[u32]) -> Func {
        let origin = Origin::generated(
            Location {
                file: SourceId(0),
                span: Span::new(0, 0),
            },
            GeneratedReason::AbiProjection,
        );
        let values: Vec<Op> = selectors
            .iter()
            .map(|slot| Op {
                kind: OpKind::DispatchSlot(*slot),
                ty: HirType::NUMBER,
                origin: origin.clone(),
            })
            .collect();
        Func {
            name: name.to_owned(),
            params: Vec::new(),
            return_type: HirType::NUMBER,
            blocks: vec![Block {
                params: Vec::new(),
                ops: (0..values.len())
                    .map(|v| ValueId(u32::try_from(v).expect("value")))
                    .collect(),
                terminator: Terminator::Return(Some(ValueId(
                    u32::try_from(values.len() - 1).expect("value"),
                ))),
            }],
            values,
            origin,
            exported: true,
            raises: false,
            initializes_receiver: false,
            async_result: None,
            frame: None,
            abstract_declaration: false,
            obligations: Vec::new(),
            exact: rustc_hash::FxHashMap::default(),
            written_return: None,
            result_absent: crate::hir::Absent::Impossible,
            validation: None,
            written_return_elements: Vec::new(),
        }
    }

    fn row(name: &str, entries: &[(u32, &str)]) -> Layout {
        let methods = entries
            .iter()
            .map(|&(slot, body)| (slot, body.to_owned()))
            .collect();
        Layout {
            name: name.to_owned(),
            types: vec![TypeId(1)],
            fields: Vec::new(),
            interfaces: Vec::new(),
            base: None,
            methods,
        }
    }

    fn virtual_read(slot: u32, face: TypeId) -> Func {
        let mut func = function(&format!("read{slot}"), &[slot]);
        let ty = HirType::Managed(ManagedType::Object(face));
        func.params.push(super::super::Param {
            name: "receiver".to_owned(),
            ty: ty.clone(),
            origin: func.origin.clone(),
            shape: super::super::ParamShape::Ordinary,
            known: super::super::facts::Facts::TOP,
            written: None,
        });
        func.values[0].kind = OpKind::Param(0);
        func.values[0].ty = ty;
        func.values.push(Op {
            kind: OpKind::Call {
                callee: Callee::Virtual {
                    slot,
                    declared: format!("member{slot}"),
                },
                args: vec![ValueId(0)],
                frame: None,
            },
            ty: HirType::NUMBER,
            origin: func.origin.clone(),
        });
        func.blocks[0].ops.push(ValueId(1));
        func.blocks[0].terminator = Terminator::Return(Some(ValueId(1)));
        func
    }

    #[test]
    fn pairwise_cofilled_interfaces_need_one_column_per_selector() {
        const CLIQUE: u32 = 12;
        let mut program = Program::default();
        for slot in 1..=CLIQUE + 1 {
            let face = TypeId(slot);
            let mut layout = row(&format!("Face{slot}"), &[]);
            layout.types = vec![face];
            program.layouts.push(layout);
            program.funcs.push(virtual_read(slot, face));
            program
                .interface_access
                .note_receivers(face, Receivers::default());
        }
        let mut next_type = CLIQUE + 2;
        for left in 1..=CLIQUE {
            for right in left + 1..=CLIQUE {
                let mut pair = row(&format!("Pair{left}_{right}"), &[(left, "a"), (right, "b")]);
                pair.types = vec![TypeId(next_type)];
                pair.interfaces = vec![TypeId(left), TypeId(right)];
                program.layouts.push(pair);
                next_type += 1;
            }
        }
        let mut disjoint = row("Disjoint", &[(CLIQUE + 1, "c")]);
        disjoint.types = vec![TypeId(next_type)];
        disjoint.interfaces = vec![TypeId(CLIQUE + 1)];
        program.layouts.push(disjoint);
        plan(&mut program);
        let table = program.native_dispatch.as_ref().expect("plan");
        assert_eq!(table.width, CLIQUE + 1);
        assert_eq!(table.column(CLIQUE + 1), Some(1));
        assert_eq!(
            program
                .native_methods(program.layouts.last().expect("disjoint"))
                .expect("row"),
            [None, Some("c")]
        );
        table.validate_rows(&program).expect("pairwise colouring");

        let before = table.clone();
        let mut traced = before.clone();
        traced.columns.fill(None);
        let probes = Incidences::collect(&program).assign::<true>(&mut traced);
        // Each pair contributes two visits from each of its selectors.
        // The disjoint layout contributes one visit to its own selector.
        assert_eq!(probes, 2 * CLIQUE as usize * (CLIQUE as usize - 1) + 1);
        assert_eq!(traced, before);

        program.layouts.reverse();
        plan(&mut program);
        assert_eq!(program.native_dispatch.as_ref(), Some(&before));

        // Keep the width and all assigned columns covered while corrupting a
        // pair. Only the row's ownership check should reject it.
        let table = program.native_dispatch.as_mut().expect("plan");
        table.columns[2] = Some(1);
        table.columns[(CLIQUE + 1) as usize] = Some(2);
        let error = program
            .native_dispatch
            .as_ref()
            .expect("corrupted plan")
            .validate_rows(&program)
            .expect_err("cofilled columns");
        assert!(error.contains("both write native column"), "{error}");
    }

    #[test]
    fn an_absent_read_conflicts_with_a_write_on_its_receiver() {
        let mut owner = row("Owner", &[(1, "one")]);
        owner.types = vec![TypeId(2)];
        let mut other = row("Other", &[(2, "two")]);
        other.types = vec![TypeId(3)];
        let mut face = row("Face", &[]);
        face.types = vec![TypeId(1)];
        let mut program = Program {
            layouts: vec![owner, other, face],
            funcs: vec![
                virtual_read(1, TypeId(2)),
                virtual_read(2, TypeId(1)),
                virtual_read(3, TypeId(3)),
            ],
            ..Program::default()
        };
        for ty in [2, 3] {
            program
                .interface_access
                .note_receivers(TypeId(ty), Receivers::default());
        }
        program.interface_access.note_receivers(
            TypeId(1),
            Receivers {
                prefix: vec![TypeId(2)],
                other: vec![TypeId(3)],
            },
        );
        plan(&mut program);
        let table = program.native_dispatch.as_ref().expect("plan");
        assert_eq!(table.column(1), table.column(3));
        assert_ne!(table.column(1), table.column(2));
        let owner = program.native_methods(&program.layouts[0]).expect("row");
        assert_eq!(owner[table.column(2).expect("missing read") as usize], None);
        table.validate_rows(&program).expect("read visibility");
        let table = program.native_dispatch.as_mut().expect("plan");
        table.columns.swap(2, 3);
        // Slot 3 shares slot 1's column, so moving slot 2 there leaves all
        // columns in use while making its missing read return slot 1's body.
        let error = program
            .native_dispatch
            .as_ref()
            .expect("corrupted plan")
            .validate_rows(&program)
            .expect_err("foreign body");
        assert!(error.contains("observes selector"), "{error}");
    }

    #[test]
    fn complete_dispatch_entries_preserve_target_order_and_duplicates() {
        let mut program = Program {
            layouts: vec![
                row("first", &[(3, "a"), (7, "b")]),
                row("second", &[(2, "c"), (7, "b")]),
            ],
            ..Program::default()
        };
        program.interface_access.note_default(0, "d".to_owned());
        program.interface_access.note_default(3, "a".to_owned());
        assert_eq!(
            program.dispatch_entries().collect::<Vec<_>>(),
            [(3, "a"), (7, "b"), (2, "c"), (7, "b"), (0, "d"), (3, "a")]
        );
        assert_eq!(
            program.dispatch_targets().collect::<Vec<_>>(),
            ["a", "b", "c", "b", "d", "a"]
        );
    }

    #[test]
    fn every_live_body_and_null_survives_on_every_row() {
        let mut program = Program {
            funcs: vec![function("read", &[3, 7])],
            layouts: vec![
                row("one", &[(2, "unused"), (3, "three"), (7, "seven")]),
                row("missing", &[(2, "unused"), (7, "other")]),
            ],
            ..Program::default()
        };
        let logical = program
            .layouts
            .iter()
            .map(|l| l.methods.clone())
            .collect::<Vec<_>>();
        plan(&mut program);
        assert_eq!(program.native_dispatch.as_ref().expect("plan").width, 3);
        assert_eq!(program.native_column(2), None);
        assert_ne!(program.native_column(3), program.native_column(7));
        for (layout, before) in program.layouts.iter().zip(logical) {
            assert_eq!(layout.methods, before, "logical rows stay unchanged");
            let native = program.native_methods(layout).expect("project");
            for selector in [0, 3, 7] {
                let column = program.native_column(selector).expect("column") as usize;
                assert_eq!(
                    native[column],
                    layout.methods.get(&selector).map(String::as_str)
                );
            }
        }
    }

    #[test]
    fn a_closures_surviving_entry_gets_the_public_column() {
        let mut closure = row("Closure11", &[(7, "Closure11#erased_call")]);
        closure.types = vec![TypeId(super::super::SYNTHETIC_CLOSURES + 11)];
        let mut program = Program {
            closure_slot: Some(6),
            erased_call_slot: Some(7),
            layouts: vec![closure],
            ..Program::default()
        };
        plan(&mut program);
        assert_eq!(program.native_column(6), None);
        assert_eq!(program.native_column(7), Some(0));
        assert_eq!(
            program.native_methods(&program.layouts[0]).expect("row"),
            [Some("Closure11#erased_call")]
        );
    }

    #[test]
    fn reader_order_does_not_choose_columns() {
        let mut program = Program {
            funcs: vec![function("a", &[9, 2]), function("b", &[5])],
            ..Program::default()
        };
        plan(&mut program);
        let before = program.native_dispatch.clone();
        program.funcs.reverse();
        plan(&mut program);
        assert_eq!(program.native_dispatch, before);
        assert_eq!(program.native_column(9), Some(3));
    }

    #[test]
    fn a_symbolic_slot_has_no_numeric_value_before_emission() {
        let mut func = function("slot", &[7]);
        let analysis = crate::hir::flow::analyze(&func);
        assert_eq!(analysis.get(ValueId(0)), crate::hir::facts::Facts::TOP);
        assert_eq!(crate::hir::fold::fold(&mut func, &analysis), 0);
        assert!(matches!(func.values[0].kind, OpKind::DispatchSlot(7)));
        assert_eq!(
            crate::hir::verify::operands(&func.values[0].kind),
            [] as [ValueId; 0]
        );
    }

    #[test]
    fn an_unused_symbolic_slot_has_no_effect_to_keep() {
        let mut func = function("slot", &[3, 7]);
        assert_eq!(crate::hir::dce::eliminate(&mut func), 1);
        assert_eq!(func.blocks[0].ops, vec![ValueId(1)]);
    }

    #[test]
    fn the_verifier_rejects_an_omitted_live_column() {
        let mut program = Program {
            funcs: vec![function("slot", &[7])],
            ..Program::default()
        };
        plan(&mut program);
        assert!(crate::hir::verify::verify(&program).is_ok());
        program.native_dispatch.as_mut().expect("plan").columns[7] = None;
        let errors = crate::hir::verify::verify(&program).expect_err("missing reader");
        assert!(errors.iter().any(|error| matches!(
            error,
            crate::hir::verify::Invalid::MissingNativeColumn { slot: 7, .. }
        )));
    }

    fn internal(name: &str) -> Func {
        let mut func = function(name, &[0]);
        func.exported = false;
        func
    }

    fn default_getter(name: &str, owner: u32) -> Func {
        let mut func = internal(name);
        func.return_type = HirType::Erased;
        func.values[0].kind = OpKind::ConstUndefined;
        func.values[0].ty = HirType::Erased;
        func.params.push(super::super::Param {
            name: "this".to_owned(),
            ty: HirType::Managed(ManagedType::Object(TypeId(owner))),
            origin: func.origin.clone(),
            shape: super::super::ParamShape::Ordinary,
            known: super::super::facts::Facts::TOP,
            written: None,
        });
        func
    }

    fn default_program() -> Program {
        let mut second = row("two", &[(3, "defaultB"), (7, "other")]);
        second.types = vec![TypeId(2)];
        let mut program = Program {
            funcs: vec![
                function("reader", &[3, 7]),
                default_getter("defaultA", 1),
                default_getter("defaultB", 2),
                internal("other"),
            ],
            layouts: vec![
                row("one", &[(3, "defaultA"), (7, "other")]),
                second,
                row("missing", &[(7, "other")]),
            ],
            ..Program::default()
        };
        program.layouts[2].types = vec![TypeId(3)];
        program.interface_access.default_bodies = [
            ("defaultA".to_owned(), false),
            ("defaultB".to_owned(), false),
        ]
        .into();
        program
    }

    #[test]
    fn proven_default_getters_and_only_complete_identical_rows_share() {
        let mut program = default_program();
        let logical = program
            .layouts
            .iter()
            .map(|layout| layout.methods.clone())
            .collect::<Vec<_>>();
        plan(&mut program);
        let table = program.native_dispatch.as_ref().expect("plan");
        assert_eq!(
            table.aliases,
            [("defaultB".to_owned(), "defaultA".to_owned())].into()
        );
        assert_eq!(
            program
                .native_table_index(&program.layouts[0])
                .expect("row"),
            program
                .native_table_index(&program.layouts[1])
                .expect("row")
        );
        assert_ne!(
            program
                .native_table_index(&program.layouts[0])
                .expect("row"),
            program
                .native_table_index(&program.layouts[2])
                .expect("row")
        );
        let missing = program.native_methods(&program.layouts[2]).expect("row");
        assert_eq!(
            missing[program.native_column(3).expect("column") as usize],
            None
        );
        assert!(program.native_funcs().any(|func| func.name == "defaultA"));
        assert!(!program.native_funcs().any(|func| func.name == "defaultB"));
        assert_eq!(program.funcs.len(), 4, "JVM keeps all functions");
        for (layout, before) in program.layouts.iter().zip(logical) {
            assert_eq!(layout.methods, before);
        }
        assert!(super::super::verify::verify(&program).is_ok());
        let before = program.native_dispatch.clone();
        program.layouts.reverse();
        program.funcs.reverse();
        plan(&mut program);
        assert_eq!(program.native_dispatch, before, "row IDs are deterministic");
    }

    #[test]
    fn default_sharing_needs_the_role_body_proof_and_no_direct_or_public_entry() {
        for boundary in ["role", "read", "call", "public", "raising", "result"] {
            let mut program = default_program();
            match boundary {
                "role" => {
                    program.interface_access.default_bodies.remove("defaultB");
                }
                "read" => {
                    program.funcs[2].values[0].kind = OpKind::FieldGet {
                        object: ValueId(0),
                        field: 0,
                    };
                }
                "call" => {
                    call(&mut program.funcs[0], "defaultB");
                }
                "public" => {
                    program
                        .public_api
                        .push(("defaultB".to_owned(), "getter".to_owned()));
                }
                "raising" => {
                    program
                        .interface_access
                        .default_bodies
                        .insert("defaultB".to_owned(), true);
                }
                "result" => {
                    program.funcs[2].return_type = HirType::NUMBER;
                }
                _ => unreachable!(),
            }
            plan(&mut program);
            assert!(
                program
                    .native_dispatch
                    .as_ref()
                    .expect("plan")
                    .aliases
                    .is_empty(),
                "{boundary}"
            );
            assert!(
                program.native_funcs().any(|func| func.name == "defaultB"),
                "{boundary}"
            );
        }
    }

    #[test]
    fn verifier_rechecks_native_alias_permissions_and_every_null_entry() {
        for sabotage in ["effect", "direct", "role", "null", "target"] {
            let mut program = default_program();
            plan(&mut program);
            match sabotage {
                "effect" => {
                    program.funcs[2].values[0].kind = OpKind::Call {
                        callee: Callee::External("nts_refused".to_owned()),
                        args: Vec::new(),
                        frame: None,
                    };
                }
                "direct" => {
                    call(&mut program.funcs[0], "defaultB");
                }
                "role" => {
                    program.interface_access.default_bodies.clear();
                }
                "null" => {
                    let column = program.native_column(3).expect("column") as usize;
                    let row = program
                        .native_table_index(&program.layouts[2])
                        .expect("row")
                        .expect("index");
                    program.native_dispatch.as_mut().expect("plan").rows[row][column] =
                        Some("defaultA".to_owned());
                }
                "target" => {
                    program
                        .native_dispatch
                        .as_mut()
                        .expect("plan")
                        .aliases
                        .insert("defaultB".to_owned(), "other".to_owned());
                }
                _ => unreachable!(),
            }
            let errors = super::super::verify::verify(&program).expect_err("bad native plan");
            assert!(
                errors.iter().any(|error| matches!(
                    error,
                    super::super::verify::Invalid::InvalidNativeDispatch { .. }
                )),
                "{sabotage}: {errors:?}"
            );
        }
    }

    fn call(func: &mut Func, target: &str) {
        func.values[0].kind = OpKind::Call {
            callee: Callee::Direct(target.to_owned()),
            args: Vec::new(),
            frame: None,
        };
    }

    #[test]
    fn emission_drops_only_unread_table_bodies_including_a_cycle() {
        let mut first = internal("first");
        let mut second = internal("second");
        call(&mut first, "second");
        call(&mut second, "first");
        let mut program = Program {
            funcs: vec![first, second, internal("other")],
            // The second body is not a table entry: it is reached only from
            // the discarded entry, like a closure's written raising body.
            layouts: vec![row("entries", &[(3, "first")])],
            ..Program::default()
        };
        assert_eq!(program.native_funcs().count(), 3, "raw HIR stays unchanged");
        plan(&mut program);
        assert_eq!(
            program
                .native_funcs()
                .map(|f| f.name.as_str())
                .collect::<Vec<_>>(),
            ["other"]
        );
        assert_eq!(program.funcs.len(), 3, "logical bodies stay unchanged");
    }

    #[test]
    fn emission_keeps_direct_public_printed_and_projected_bodies() {
        let mut caller = internal("caller");
        call(&mut caller, "direct");
        let mut exported = internal("exported");
        exported.exported = true;
        let names = ["direct", "published", "Class#member", "printed", "live"];
        let mut funcs = vec![caller, exported];
        funcs.extend(names.map(internal));
        funcs.push(function("reader", &[7]));
        let mut program = Program {
            funcs,
            layouts: vec![row(
                "entries",
                &[
                    (3, "direct"),
                    (4, "exported"),
                    (5, "published"),
                    (6, "Class#member"),
                    (7, "live"),
                    (8, "printed"),
                ],
            )],
            public_api: vec![
                ("published".to_owned(), "alias".to_owned()),
                ("Class".to_owned(), "Class".to_owned()),
            ],
            printed: [("entries".to_owned(), Printed::By("printed".to_owned()))].into(),
            ..Program::default()
        };
        plan(&mut program);
        assert_eq!(program.native_funcs().count(), program.funcs.len());
        assert_eq!(program.native_column(3), None);
    }

    #[test]
    fn emission_keeps_the_body_and_conversion_named_by_a_bridge() {
        let mut bridge = internal("bridge");
        bridge.values[0].ty = HirType::Managed(ManagedType::Object(TypeId(1)));
        bridge.values.push(Op {
            kind: OpKind::NativeBridge {
                closure: ValueId(0),
                signature: std::sync::Arc::new(super::super::native::FnPointer {
                    name: "callback".to_owned(),
                    parameters: Vec::new(),
                    result: Box::new(super::super::native::Type::Void),
                }),
                context: true,
                once: false,
                bridging: super::super::Bridging {
                    converted: vec![super::super::ConvertedParameter {
                        at: 0,
                        function: "convert".to_owned(),
                    }],
                    ..super::super::Bridging::default()
                },
            },
            ty: HirType::NUMBER,
            origin: bridge.origin.clone(),
        });
        bridge.blocks[0].ops.push(ValueId(1));
        let mut program = Program {
            funcs: vec![bridge, internal("callback"), internal("convert")],
            layouts: vec![row("entries", &[(3, "callback"), (7, "convert")])],
            ..Program::default()
        };
        plan(&mut program);
        assert_eq!(program.native_column(3), None);
        assert_eq!(program.native_funcs().count(), 3);
    }
}
