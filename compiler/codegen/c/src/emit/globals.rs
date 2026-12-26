use super::context::{Context, Emission};
use super::dispatch_abi;
use super::literals::float_literal;
use super::types::c_type_of;
use nts_codegen_common::CodeWriter;
use nts_core::hir::{Func, HirType, ManagedType, ValueId};
use nts_diagnostics::Diagnostic;
use nts_semantic_schema::Origin;

/// The C name of a module-scope variable.
pub(super) fn global_name(program: &Emission<'_>, global: u32) -> String {
    program.globals.get(global as usize).map_or_else(
        || format!("__nts_global_missing_{global}"),
        |_| program.source_symbols.global(global as usize),
    )
}

pub(super) fn emit_globals(
    writer: &mut CodeWriter,
    program: &Emission<'_>,
    declared: &rustc_hash::FxHashSet<u32>,
    published: &mut rustc_hash::FxHashMap<usize, dispatch_abi::ValueReader>,
) -> Result<(), Diagnostic> {
    for (at, global) in program.globals.iter().enumerate() {
        // Not `continue`-ing on an exported one: external linkage *is* a
        // reader, and the whole point of publishing a constant is that
        // something outside this translation unit names it.
        if !declared.contains(&u32::try_from(at).unwrap_or(u32::MAX)) {
            continue;
        }
        // `c_type_of` rather than `c_type`: an object type is named per
        // program, so a global holding one cannot be spelled without it.
        let ty = c_type_of(program, &global.ty, &global.origin)?;
        let visibility =
            if global.exported || program.source_symbols.is_public(global.name.as_str()) {
                ""
            } else {
                "static "
            };
        writer.line(
            &global.origin,
            format!(
                "{visibility}{ty} {} = {};",
                program.source_symbols.global(at),
                match global.ty {
                    HirType::Bool => (global.initial != 0.0).to_string(),
                    // A global's `initial` is one `f64`, which cannot spell a
                    // tag beside a payload. It does not have to: an erased
                    // global starts as `undefined`, and whatever the source
                    // wrote is assigned by `module#init` -- which is where
                    // every module-scope initializer that is not a constant
                    // already runs.
                    //
                    // The macro rather than the accessor, because this is a
                    // static's initializer and C wants a constant expression
                    // there. The call compiled everywhere else and not here.
                    HirType::Erased => "NTS_VALUE_UNDEFINED".to_owned(),
                    // A reference global starts null, and `module#init`
                    // assigns whatever the source wrote -- the same place every
                    // non-constant module-scope initializer already runs.
                    // `initial` is one `f64` and cannot spell a pointer, so
                    // emitting it here would declare `NtsString *s = 0.0;`.
                    ref ty if ty.may_hold_a_reference() => "0".to_owned(),
                    // A native handle starts null for the same reason.
                    HirType::NativePointer(_) => "0".to_owned(),
                    _ => float_literal(global.initial),
                }
            ),
        );
        if program.dispatch_abi.value_readers && visibility.is_empty() {
            let result = dispatch_abi::channel_type(program, &global.ty, false, &global.origin)?;
            let symbol = format!("__nts_value_reader_{at}");
            let value = program.source_symbols.global(at);
            let value = if matches!(global.ty, HirType::Managed(ManagedType::Object(_))) {
                format!("(NtsHeader *)({value})")
            } else {
                value
            };
            writer.line(
                &global.origin,
                format!("{result} {symbol}(void) {{ return {value}; }}"),
            );
            published.insert(at, dispatch_abi::ValueReader { symbol, result });
        }
    }
    if !program.globals.is_empty() {
        writer.blank(&program.globals[0].origin);
    }
    Ok(())
}

/// The cast a store into a global needs, or nothing.
///
/// Only an *up*cast is reachable -- TypeScript checked assignability long
/// before this ran -- and base-first layout makes one free: the same address,
/// with the base's fields at the base's offsets. C still wants it spelled,
/// because the two pointers have different struct types.
pub(super) fn upcast_to_global(
    global: u32,
    value: ValueId,
    func: &Func,
    context: &Context<'_>,
    origin: &Origin,
) -> String {
    let Some(declared) = context
        .program
        .globals
        .get(global as usize)
        .map(|held| &held.ty)
    else {
        return String::new();
    };
    let actual = &func.values[value.0 as usize].ty;
    if declared == actual || !declared.is_managed() || context.same_object_type(declared, actual) {
        return String::new();
    }
    c_type_of(context.program, declared, origin)
        .map_or_else(|_| String::new(), |ty| format!("({ty})"))
}
