//! Bridge a direct reaction entry and its shared state to `NtsResumable`.

use std::collections::BTreeSet;

use nts_core::hir::{Func, OpKind};
use nts_diagnostics::Diagnostic;
use nts_jvm_emitter::class::access;
use nts_jvm_emitter::code::Code;
use nts_jvm_emitter::{Class, ClassBuilder, Kind, Pool, VType};

use crate::{JvmProgram, body, entry, generated_members, types};

pub(super) fn class_name(package: &str, resume: &str) -> String {
    format!(
        "{}$Reaction${}",
        body::program_class(package),
        generated_members::escaped_name(resume),
    )
}

/// One adapter class per entry. A normal suspended frame is its own adapter;
/// shared state can be queued several times with a different entry each time.
pub(super) fn emit(package: &str, program: &JvmProgram<'_>) -> Result<Vec<Class>, Diagnostic> {
    let mut names = BTreeSet::new();
    for func in &program.funcs {
        for value in func.blocks.iter().flat_map(|block| &block.ops) {
            if let OpKind::Suspend {
                resume,
                shared: true,
                ..
            } = &func.value(*value).kind
            {
                names.insert(resume.as_str());
            }
        }
    }
    names
        .into_iter()
        .map(|resume| {
            let target = program
                .funcs
                .iter()
                .find(|func| func.name == resume)
                .ok_or_else(|| {
                    Diagnostic::error(
                        "NTS4008",
                        "a shared reaction body absent from the program",
                        crate::program_origin(program).location,
                    )
                })?;
            adapter(package, program, target)
        })
        .collect()
}

fn adapter(package: &str, program: &JvmProgram<'_>, target: &Func) -> Result<Class, Diagnostic> {
    let origin = &target.origin;
    let error = |message| Diagnostic::error("NTS4008", message, origin.location);
    let shape = types::Shape::packaged(program, package);
    let state = target
        .params
        .first()
        .and_then(|param| types::descriptor(shape, &param.ty))
        .ok_or_else(|| error("a shared reaction with unrepresentable state".to_owned()))?;
    let state_class = state
        .strip_prefix('L')
        .and_then(|name| name.strip_suffix(';'))
        .ok_or_else(|| error("a shared reaction with non-object state".to_owned()))?;
    let signature = format!("({state})V");
    let class = class_name(package, &target.name);
    let mut pool = Pool::new();
    let mut builder = ClassBuilder::new(&class, "java/lang/Object");
    builder.access |= access::FINAL;
    builder.source_file = Some("nts".to_owned());
    builder.interfaces.push(types::RESUMABLE.to_owned());
    builder.field(access::PRIVATE | access::FINAL, "state", &state);

    let receiver = VType::Object(class.clone());
    let mut init = Code::new(
        vec![receiver.clone(), VType::Object(state_class.to_owned())],
        2,
    );
    init.initialize_locals(origin, 2);
    init.load(origin, Kind::Ref, 0);
    init.invoke_special(origin, &mut pool, "java/lang/Object", "<init>", "()V");
    init.load(origin, Kind::Ref, 0);
    init.load(origin, Kind::Ref, 1);
    init.put_field(origin, &mut pool, &class, "state", &state);
    init.ret(origin, None);
    let init = init
        .finish(&pool)
        .map_err(|why| error(format!("the shared reaction constructor: {why}")))?;
    builder.method(access::PACKAGE, "<init>", &signature, Some(init));

    let mut run = Code::new(vec![receiver], 1);
    run.load(origin, Kind::Ref, 0);
    run.get_field(origin, &mut pool, &class, "state", &state);
    run.invoke_static(
        origin,
        &mut pool,
        &body::program_class(package),
        entry::implementation_name(program, target),
        &signature,
    );
    run.ret(origin, None);
    let run = run
        .finish(&pool)
        .map_err(|why| error(format!("the shared reaction forwarder: {why}")))?;
    builder.method(access::PUBLIC, generated_members::RESUME, "()V", Some(run));
    builder
        .build(pool)
        .map_err(|why| error(format!("the shared reaction class: {why}")))
}
