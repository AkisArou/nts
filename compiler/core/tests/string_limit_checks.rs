//! The string-limit check each concatenation owes (`lower::string_lengths`).
//!
//! An operand a pure runtime helper makes, whose length has a small known
//! bound, is checked against that bound first, `len(out) + 40 > limit` for
//! `String(n)`; only when that fast check fails is the operand made again on
//! the cold path and measured exactly. So the helper's call stays where the
//! append can fuse it (`nts_str_append_number`), and the exact length is
//! never taken on the hot path. An operand without such a bound is measured
//! once and checked once.
#![allow(clippy::expect_used, clippy::unwrap_used)]

use crate::scratch;

use camino::Utf8PathBuf;
use nts_core::hir::{self, BinOp, Callee, Func, OpKind};
use nts_frontend_ts::Frontend;

fn lower(source: &str) -> hir::Program {
    let parent = Utf8PathBuf::from_path_buf(std::env::temp_dir()).unwrap();
    let root = scratch::ScratchDir::new(&parent, "string-limit-checks");
    std::fs::write(root.join("tsconfig.json"), r#"{"compilerOptions":{"strict":true,"target":"es2022","noEmit":true,"types":[]},"files":["main.ts"]}"#).unwrap();
    std::fs::write(root.join("main.ts"), source).unwrap();
    let snapshot = Frontend::new(root.to_owned())
        .with_checkers(std::num::NonZeroU16::MIN)
        .snapshot(&root.join("tsconfig.json"))
        .unwrap();
    assert!(!snapshot.has_errors(), "{:?}", snapshot.diagnostics);
    let lowered = hir::lower::lower(&snapshot);
    assert!(lowered.rejected.is_empty(), "{:?}", lowered.rejected);
    lowered.program
}

fn named<'p>(program: &'p hir::Program, name: &str) -> &'p Func {
    program
        .funcs
        .iter()
        .find(|func| func.name == name)
        .unwrap_or_else(|| panic!("`{name}` is lowered"))
}

fn live(func: &Func) -> impl Iterator<Item = &OpKind> {
    func.blocks
        .iter()
        .flat_map(|block| &block.ops)
        .map(|op| &func.values[op.0 as usize].kind)
}

fn compares(func: &Func) -> usize {
    live(func)
        .filter(|kind| matches!(kind, OpKind::Binary { op: BinOp::Gt, .. }))
        .count()
}

fn helper_calls(func: &Func, helper: &str) -> usize {
    live(func)
        .filter(|kind| {
            matches!(kind, OpKind::Call { callee: Callee::External(name), .. } if name == helper)
        })
        .count()
}

/// Whether some sum adds the constant `bound` to a length.
fn adds_bound(func: &Func, bound: i128) -> bool {
    live(func).any(|kind| match kind {
        OpKind::Binary {
            op: BinOp::Add,
            lhs,
            rhs,
        } => [lhs, rhs].iter().any(
            |side| matches!(func.values[side.0 as usize].kind, OpKind::ConstInt(n) if n == bound),
        ),
        _ => false,
    })
}

#[test]
fn a_bounded_helper_operand_is_checked_by_its_bound_and_measured_only_cold() {
    let program = lower(
        r"
export function number(out: string, n: number): string { return out + String(n); }
export function piece(out: string, piece: string): string { return out + piece; }
",
    );
    let number = named(&program, "number");
    assert!(
        adds_bound(number, 40),
        "the fast check adds String(n)'s bound"
    );
    assert_eq!(compares(number), 2, "a fast check, then the exact one cold");
    assert_eq!(
        helper_calls(number, "nts_number_to_string"),
        2,
        "the operand, and its remeasure on the cold path"
    );
    // The control: an operand with no known bound is measured and checked once.
    let piece = named(&program, "piece");
    assert_eq!(compares(piece), 1);
    assert!(!adds_bound(piece, 40));
}

/// Whether the provided `RangeError`'s layout can be in a reference cycle.
fn range_error_is_cyclic(program: &hir::Program) -> bool {
    let at = program
        .layouts
        .iter()
        .position(|layout| layout.name == "RangeError")
        .expect("a string-limit check provides RangeError");
    program.cycles().cyclic[at]
}

/// A check's `RangeError` is erased only to be raised past every handler. Its
/// layout's erased `cause` would make every container of erased values
/// cyclic, but a program that never takes a raise can store it nowhere. The
/// control takes the raise and stores it, which is the cycle.
#[test]
fn a_raised_range_error_is_an_erased_source_only_where_a_raise_is_taken() {
    const BUILD: &str = r"
export function build(out: string, piece: string, n: number): string {
  const box: unknown[] = [n];
  return out + piece + typeof box[0];
}
";
    assert!(!range_error_is_cyclic(&lower(BUILD)));
    let taken = format!(
        "{BUILD}
export function caught(out: string, piece: string): number {{
  const kept: unknown[] = [];
  try {{ kept.push(build(out, piece, 1)); }} catch (error) {{ kept.push(error); }}
  return kept.length;
}}
"
    );
    assert!(range_error_is_cyclic(&lower(&taken)));
}
