//! A shared state dispatches the indexed waiters that refer to it.

use nts_core::hir::{HirType, Layout, ManagedType, OpKind, Program};
use nts_diagnostics::Diagnostic;
use nts_jvm_emitter::class::access;
use nts_jvm_emitter::code::Code;
use nts_jvm_emitter::{ClassBuilder, Kind, Pool, VType};
use nts_semantic_schema::{Origin, TypeId};
use rustc_hash::FxHashMap;

use crate::{JvmProgram, body, entry, generated_members, types};

pub(super) const STATE_CLASS: &str = "nts/rt/NtsPromise$IndexedReaction";
const RUN: &str = "(I)V";
pub(super) const SUBSCRIBE: &str = "(Lnts/rt/NtsPromise;Lnts/rt/NtsPromise$IndexedReaction;I)V";

/// Dense dispatch positions for each physical state layout. Assign them in
/// placement order, using the same index to emit subscriptions and dispatch.
#[derive(Debug, Default)]
pub(super) struct Index<'a> {
    entries: FxHashMap<usize, Vec<&'a str>>,
    positions: FxHashMap<(usize, &'a str), i32>,
}

impl<'a> Index<'a> {
    pub(super) fn placed(program: &'a Program, by_type: &FxHashMap<TypeId, usize>) -> Self {
        let mut index = Self::default();
        for func in &program.funcs {
            for op in func.placed() {
                let OpKind::Suspend {
                    frame,
                    resume,
                    shared: true,
                    ..
                } = &op.kind
                else {
                    continue;
                };
                let HirType::Managed(ManagedType::Object(id)) = func.value(*frame).ty else {
                    continue;
                };
                let Some(&layout) = by_type.get(&id) else {
                    continue;
                };
                index.positions.entry((layout, resume)).or_insert_with(|| {
                    let entries = index.entries.entry(layout).or_default();
                    let position = i32::try_from(entries.len()).expect("shared reaction count");
                    entries.push(resume);
                    position
                });
            }
        }
        index
    }

    pub(super) fn position(&self, layout: usize, resume: &str) -> Option<i32> {
        self.positions.get(&(layout, resume)).copied()
    }

    pub(super) fn uses_layout(&self, layout: usize) -> bool {
        self.entries.contains_key(&layout)
    }
}

/// The tuple state's own forwarder. The waiter carries the position across
/// settlement, so every position calls its typed body with the same receiver.
pub(super) fn declare(
    package: &str,
    program: &JvmProgram<'_>,
    layout: &Layout,
    (builder, pool): (&mut ClassBuilder, &mut Pool),
    origin: &Origin,
) -> Result<(), Diagnostic> {
    let Some(entries) = program
        .index(layout)
        .and_then(|at| program.shared_reactions.entries.get(&at))
    else {
        return Ok(());
    };

    let error = |message| Diagnostic::error("NTS4008", message, origin.location);
    let class = types::class_name(package, layout);
    let program_class = body::program_class(package);
    let signature = format!("(L{class};)V");
    let mut code = Code::new(vec![VType::Object(class), VType::Integer], 2);
    let invalid = code.label();
    let labels: Vec<_> = entries.iter().map(|_| code.label()).collect();
    code.load(origin, Kind::Int, 1);
    code.table_switch(origin, invalid, &labels);
    for (&name, label) in entries.iter().zip(labels) {
        let target = program
            .funcs
            .iter()
            .find(|func| func.name == name)
            .ok_or_else(|| {
                error(format!(
                    "shared reaction body `{name}` absent from the program"
                ))
            })?;
        code.bind(label);
        code.load(origin, Kind::Ref, 0);
        code.invoke_static(
            origin,
            pool,
            &program_class,
            entry::implementation_name(program, target),
            &signature,
        );
        code.ret(origin, None);
    }
    code.bind(invalid);
    let exception = "java/lang/IllegalStateException";
    code.new_object(origin, pool, exception);
    code.dup(origin);
    code.invoke_special(origin, pool, exception, "<init>", "()V");
    code.athrow(origin);
    let rendered = code
        .finish(pool)
        .map_err(|why| error(format!("the shared reaction forwarder: {why}")))?;
    builder.method(
        access::PUBLIC,
        generated_members::RESUME,
        RUN,
        Some(rendered),
    );
    Ok(())
}
