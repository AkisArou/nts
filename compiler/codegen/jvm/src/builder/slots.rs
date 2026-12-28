//! Owned string storage for fields and module bindings.

use nts_core::hir::{Func, HirType, Layout, ManagedType, OpKind, ValueId, own::SlotAppend};
use nts_diagnostics::Diagnostic;
use nts_jvm_emitter::{Label, Pool, VType, code::Code};
use nts_semantic_schema::Origin;
use rustc_hash::{FxHashMap, FxHashSet};

use crate::{hierarchy, program::JvmProgram};

pub(crate) const CLASS: &str = "nts/rt/NtsStringSlot";
pub(crate) const DESCRIPTOR: &str = "Lnts/rt/NtsStringSlot;";

#[derive(Debug, Default)]
pub(crate) struct Plan<'a> {
    globals: FxHashSet<usize>,
    fields: FxHashSet<(usize, usize)>,
    bodies: FxHashMap<&'a str, Body>,
}

#[derive(Debug, Default)]
pub(crate) struct Body {
    pub(crate) loads: FxHashSet<ValueId>,
    appends: FxHashSet<ValueId>,
    stores: FxHashMap<ValueId, WriteBack>,
    measured: FxHashSet<ValueId>,
}

#[derive(Clone, Copy, Debug)]
pub(crate) enum WriteBack {
    Omit,
    RefusalOnly,
}

impl Body {
    fn admit(&mut self, one: SlotAppend) {
        self.loads.insert(one.load);
        self.appends.insert(one.append);
        let writeback = if one.store_on_success {
            WriteBack::Omit
        } else {
            WriteBack::RefusalOnly
        };
        self.stores.insert(one.store, writeback);
    }

    pub(crate) fn held(&self, value: ValueId) -> Option<VType> {
        self.carries(value).then(|| VType::Object(CLASS.to_owned()))
    }

    fn carries(&self, value: ValueId) -> bool {
        self.loads.contains(&value)
            || self.appends.contains(&value)
            || self.measured.contains(&value)
    }
}

impl<'a> Plan<'a> {
    pub(crate) fn new(program: &JvmProgram<'a>) -> Self {
        let mut plan = Self::default();
        let external = program.external_globals();
        let proof = nts_core::hir::own::string_slot_appends(program.program());
        for func in &program.program().funcs {
            for &one in proof.appends(func) {
                match func.value(one.load).kind {
                    OpKind::GlobalGet(index)
                        if !external.contains(&index)
                            && program.globals.get(index as usize).is_some_and(|global| {
                                !global.constant
                                    && matches!(program.foreign_static(&global.name), Ok(None))
                                    && global.ty == HirType::Managed(ManagedType::String)
                            }) =>
                    {
                        plan.globals.insert(index as usize);
                    }
                    OpKind::FieldGet { object, field } => {
                        let Some(resolved) = concrete_field(program, func, object, field) else {
                            continue;
                        };
                        if hierarchy::is_interface(program, resolved.owner)
                            || nts_core::hir::runtime::is_foreign_layout_name(&resolved.owner.name)
                            || resolved.field.ty != HirType::Managed(ManagedType::String)
                        {
                            continue;
                        }
                        let Some(owner) = program.index(resolved.owner) else {
                            continue;
                        };
                        plan.fields.insert((owner, resolved.index));
                    }
                    _ => continue,
                }
                plan.bodies
                    .entry(func.name.as_str())
                    .or_default()
                    .admit(one);
            }
        }
        if !plan.globals.is_empty() || !plan.fields.is_empty() {
            for func in &program.program().funcs {
                let measured = proof.measurements(func, |load| match func.value(load).kind {
                    OpKind::GlobalGet(index) => plan.global(index as usize),
                    OpKind::FieldGet { object, field } => {
                        concrete_field(program, func, object, field).is_some_and(|resolved| {
                            plan.field(program, resolved.owner, resolved.index)
                        })
                    }
                    _ => false,
                });
                if !measured.is_empty() {
                    plan.bodies.entry(func.name.as_str()).or_default().measured = measured;
                }
            }
        }
        plan
    }

    pub(crate) fn body(&self, func: &Func) -> Option<&Body> {
        self.bodies.get(func.name.as_str())
    }

    pub(crate) fn global(&self, index: usize) -> bool {
        self.globals.contains(&index)
    }

    pub(crate) fn field(&self, program: &JvmProgram<'_>, owner: &Layout, at: usize) -> bool {
        program
            .index(owner)
            .is_some_and(|index| self.fields.contains(&(index, at)))
    }
}

fn concrete_field<'a>(
    program: &'a JvmProgram<'_>,
    func: &Func,
    object: ValueId,
    field: u32,
) -> Option<hierarchy::ResolvedField<'a>> {
    let HirType::Managed(ManagedType::Object(id)) = func.value(object).ty else {
        return None;
    };
    let receiver = program.layout(id)?;
    if program.is_split(receiver) {
        return None;
    }
    hierarchy::resolved_field(program, receiver, field as usize)
}

pub(crate) fn seed(code: &mut Code, pool: &mut Pool, origin: &Origin) {
    code.invoke_static(
        origin,
        pool,
        CLASS,
        "seed",
        "(Ljava/lang/String;)Lnts/rt/NtsStringSlot;",
    );
}

pub(crate) fn snapshot(code: &mut Code, pool: &mut Pool, origin: &Origin) {
    code.invoke_static(
        origin,
        pool,
        CLASS,
        "snapshot",
        "(Lnts/rt/NtsStringSlot;)Ljava/lang/String;",
    );
}

impl crate::body::Emitter<'_> {
    pub(crate) fn slot_load(&self, value: ValueId) -> bool {
        self.program
            .slot_strings
            .body(self.func)
            .is_some_and(|body| body.loads.contains(&value))
    }

    pub(crate) fn slot_writeback(&self, value: ValueId) -> Option<WriteBack> {
        self.program
            .slot_strings
            .body(self.func)
            .and_then(|body| body.stores.get(&value).copied())
    }

    pub(crate) fn skip_successful_slot_store(
        &self,
        code: &mut Code,
        pool: &mut Pool,
        result: ValueId,
        origin: &Origin,
    ) -> Result<Label, Diagnostic> {
        let complete = code.label();
        self.load_held(code, pool, result)?;
        code.branch_present(origin, true, complete);
        Ok(complete)
    }

    pub(crate) fn holds_slot_string(&self, value: ValueId) -> bool {
        self.program
            .slot_strings
            .body(self.func)
            .is_some_and(|body| body.carries(value))
    }

    pub(crate) fn measures_slot_string(&self, value: ValueId) -> bool {
        self.program
            .slot_strings
            .body(self.func)
            .is_some_and(|body| body.measured.contains(&value))
    }
}
