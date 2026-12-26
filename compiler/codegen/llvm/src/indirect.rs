//! The runtime's sixteen-byte values under x86-64 Windows.
//!
//! An erased value and an `i128` cross a call into C as a pointer to a copy,
//! and come back through a hidden pointer (erased) or as `<2 x i64>` in an SSE
//! register (`i128`), where System V passes and returns both in two
//! registers. `signatures_win64` is clang's word for which helper does which;
//! this is how a call site says it.
//!
//! The copies live in scratch slots a function declares in its entry block
//! when it calls through them: [`SLOTS`] for arguments and one for a result,
//! issued by its frame-slot owner (`frames::Frame`). Each call reuses them,
//! which is sound because the Win64 ABI gives the callee the copy for the
//! call and no longer -- a guarantee binding on the clang-compiled runtime,
//! not an attribute this module emits -- and a result is read straight after
//! its call. A runtime helper that kept the pointer past its return would
//! break this, and neither the drift check nor `opt -passes=lint` would say
//! so.

use nts_core::hir::{Func, HirType};

use crate::Platform;
use crate::frames::Frame;
use crate::runtime_call::{self, Operand, Site};
use crate::target_abi::RuntimeAbi;
use nts_diagnostics::Diagnostic;

/// The most sixteen-byte arguments one runtime helper takes on Win64.
/// `tests/signatures.rs` holds the generated table to it, so a helper that
/// needs a third slot fails there rather than overwriting the second here.
pub const SLOTS: usize = 2;

/// Whether calls into the C runtime pass sixteen-byte values through memory.
pub(crate) fn applies(platform: Platform) -> bool {
    match RuntimeAbi::of(platform) {
        RuntimeAbi::WindowsX86_64 => true,
        RuntimeAbi::SysVX86_64
        | RuntimeAbi::AppleArm64
        | RuntimeAbi::LinuxArm64
        | RuntimeAbi::WindowsArm64 => false,
    }
}

/// The entry-block slots of a function emitted for `platform` whose `body`
/// calls through them, issued by the function's frame-slot owner. A slot no
/// call touches is not declared: the census counts what the function holds.
pub(crate) fn scratch<'l>(
    platform: Platform,
    frame: &mut Frame<'_>,
    body: &(impl Iterator<Item = &'l String> + Clone),
) -> Result<Vec<String>, Diagnostic> {
    if !applies(platform) {
        return Ok(Vec::new());
    }
    let mut lines = Vec::new();
    for slot in (0..SLOTS)
        .map(|at| format!("%win64.a{at}"))
        .chain(std::iter::once("%win64.r".to_owned()))
    {
        if body.clone().any(|line| mentions(line, &slot)) {
            lines.extend(frame.abi(slot, "[16 x i8]", Some(16))?);
        }
    }
    Ok(lines)
}

/// Whether `line` names the local `name` itself, not a longer name it begins.
fn mentions(line: &str, name: &str) -> bool {
    line.match_indices(name).any(|(at, _)| {
        !line[at + name.len()..]
            .starts_with(|c: char| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '$' | '-'))
    })
}

/// Whether a value of this type crosses into C through memory on Win64.
pub(crate) fn is_indirect(ty: &HirType) -> bool {
    matches!(ty, HirType::Erased | HirType::BigInt)
}

/// An argument passed as a pointer to its copy in slot `at`, which `spelled`
/// (`{ i32, i64 }` or `i128`) is stored into first.
pub(crate) fn argument(
    spelled: &str,
    value: &str,
    at: usize,
    before: &mut Vec<String>,
) -> Operand<'static> {
    before.push(format!(
        "store {spelled} {value}, ptr %win64.a{at}, align 16"
    ));
    Operand::new("ptr", format!("%win64.a{at}"))
}

/// The hidden first argument of a call returning an erased value.
pub(crate) fn result() -> Operand<'static> {
    Operand::with_attributes("ptr", "%win64.r", "sret({ i32, i64 }) align 8 ")
}

/// Read an erased result back out of the slot its call wrote.
pub(crate) fn erased_result(out: &str) -> String {
    format!("{out} = load {{ i32, i64 }}, ptr %win64.r, align 8")
}

/// A call into C returning sixteen bytes on Win64: an erased value through the
/// hidden pointer, read back from its slot, or an `i128` as `<2 x i64>` in
/// XMM0, which is the same 128 bits.
pub(crate) fn call_returning(
    site: Site<'_>,
    platform: Platform,
    out: &str,
    helper: &str,
    arguments: &[Operand<'_>],
    result_type: &HirType,
) -> Result<String, Diagnostic> {
    if *result_type == HirType::Erased {
        let mut with_result = vec![result()];
        with_result.extend_from_slice(arguments);
        let call = runtime_call::call(site, platform, helper, &with_result)?;
        Ok(format!("{call}\n  {}", erased_result(out)))
    } else {
        let call = runtime_call::call(site, platform, helper, arguments)?;
        Ok(format!(
            "{out}.v = {call}\n  {out} = bitcast <2 x i64> {out}.v to i128"
        ))
    }
}

/// Whether `func` is defined behind an entry of C's shape on `platform`: a
/// `public` function taking or returning a value C passes otherwise than
/// this backend's own split of it -- a sixteen-byte value under Win64,
/// which C passes as a pointer to a copy and returns an erased one through a
/// hidden pointer, and an erased value on arm64, which C passes and returns
/// as `[2 x i64]`. The body is internal (`body_symbol`), and the exported name
/// is the entry that calls it (`c_entry` in `lib.rs`).
pub(crate) fn behind_entry(
    func: &Func,
    platform: Platform,
    public: bool,
    extra: &[&HirType],
) -> bool {
    let crosses = |test: &dyn Fn(&HirType) -> bool| {
        func.params.iter().any(|param| test(&param.ty))
            || extra.iter().any(|ty| test(ty))
            || test(&func.return_type)
    };
    public
        && match RuntimeAbi::of(platform) {
            RuntimeAbi::WindowsX86_64 => crosses(&is_indirect),
            RuntimeAbi::AppleArm64 | RuntimeAbi::LinuxArm64 => {
                crosses(&|ty: &HirType| *ty == HirType::Erased)
            }
            RuntimeAbi::SysVX86_64 | RuntimeAbi::WindowsArm64 => false,
        }
}

/// Why `func` cannot be defined for C to call on `platform`, if it cannot:
/// on arm64 Windows, where C passes a sixteen-byte value in two registers
/// and not as the pointer x86-64 Windows passes, no entry is written.
pub(crate) fn unexportable(func: &Func, platform: Platform, public: bool) -> Option<&'static str> {
    let crosses =
        func.params.iter().any(|param| is_indirect(&param.ty)) || is_indirect(&func.return_type);
    match RuntimeAbi::of(platform) {
        RuntimeAbi::WindowsArm64 => (public && crosses).then_some(
            "an exported function taking or returning an erased value or a bigint on arm64 Windows, whose convention this backend does not implement; the C backend builds it",
        ),
        RuntimeAbi::SysVX86_64
        | RuntimeAbi::WindowsX86_64
        | RuntimeAbi::AppleArm64
        | RuntimeAbi::LinuxArm64 => None,
    }
}

/// The internal name the body of a function [`behind_entry`] is defined
/// under, beside its exported entry.
pub(crate) fn body_symbol(exported: &str) -> String {
    format!("{exported}.body")
}

/// How `func`, whose symbol is `symbol`, is defined: its linkage -- external
/// where it is `public` (`nts_codegen_common::symbols::is_public`) -- the name
/// its body is defined under, and whether an entry of C's shape is exported
/// beside it ([`behind_entry`]), which makes the body internal.
pub(crate) fn definition(
    func: &Func,
    platform: Platform,
    (symbol, public): (String, bool),
    extra: &[&HirType],
) -> (&'static str, String, bool) {
    if behind_entry(func, platform, public, extra) {
        ("internal ", body_symbol(&symbol), true)
    } else {
        (if public { "" } else { "internal " }, symbol, false)
    }
}
