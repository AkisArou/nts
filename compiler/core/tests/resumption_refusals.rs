//! A cascade through a refused generator rests on the generator's own refusal.
//!
//! A `for...of` over a generator made in the same body calls `g`, then
//! `g__resume` on the frame `g` made. The resumption has no refusal row of its
//! own, so a cascade that named it had no root. Which call a scan met first was
//! block order, and in a library the stack check on a recursive call moves the
//! generator's call behind its resumption's. The raising half named
//! `g@raises__resume` even under a terminal unwind.
//!
//! The control differs in one thing: the same refused generator, walked by a
//! caller with no recursion through it. And a function a program merely names
//! `x__resume` keeps its own name.
//!
//! Uses the linked in-process TypeScript frontend with one checker.
use crate::repo_input;
use crate::scratch;

use nts_core::hir;
use nts_frontend_ts::Frontend;

/// The refusal is manufactured: `eval` is permanently absent.
const SOURCE: &str = r#"
function manufactured(): number {
  return eval("1") as number;
}

function* pieces(depth: number): Generator<number[]> {
  if (depth > 0) {
    const nested: number[][] = [];
    gather(nested, depth - 1);
    for (const piece of nested) yield piece;
    return;
  }
  if (depth < -10) throw new RangeError("too shallow");
  yield [manufactured()];
}

function gather(target: number[][], depth: number): void {
  for (const piece of pieces(depth)) target.push(piece);
}

export function collect(depth: number): number {
  const target: number[][] = [];
  gather(target, depth);
  return target.length;
}

export function collectCaught(depth: number): number {
  const target: number[][] = [];
  try {
    gather(target, depth);
  } catch {
    return -1;
  }
  return target.length;
}

function* flat(depth: number): Generator<number[]> {
  if (depth < -10) throw new RangeError("too shallow");
  yield [manufactured()];
}

function gatherFlat(target: number[][], depth: number): void {
  for (const piece of flat(depth)) target.push(piece);
}

export function collectFlat(depth: number): number {
  const target: number[][] = [];
  gatherFlat(target, depth);
  return target.length;
}

function x(n: number): number {
  return n + 1;
}

function x__resume(n: number): number {
  return (eval("1") as number) + n;
}

export function spelled(n: number): number {
  return x__resume(x(n));
}
"#;

fn refusals(unwind: hir::EntryUnwind) -> Vec<(String, String)> {
    let dir = scratch::ScratchDir::in_target("resumption-refusals");
    let fixture_config = repo_input::file("tsconfig.fixtures.json");
    std::fs::write(
        dir.join("tsconfig.json"),
        format!(
            r#"{{"extends":"{}","files":["main.ts"]}}"#,
            fixture_config.display()
        ),
    )
    .expect("tsconfig");
    std::fs::write(dir.join("main.ts"), SOURCE).expect("source");
    let snapshot = Frontend::new(dir.to_path_buf())
        .with_checkers(std::num::NonZeroU16::MIN)
        .snapshot(&dir.join("tsconfig.json"))
        .expect("capture");
    assert!(!snapshot.has_errors(), "{:?}", snapshot.diagnostics);
    hir::prepare_unverified(
        &snapshot,
        &hir::Options::new(hir::backend::Backend::C, unwind),
    )
    .program
    .uncompiled
    .iter()
    .map(|entry| (entry.name.clone(), entry.reason.clone()))
    .collect()
}

fn reason<'a>(refusals: &'a [(String, String)], name: &str) -> &'a str {
    refusals
        .iter()
        .find(|(refused, _)| refused == name)
        .map_or_else(
            || panic!("`{name}` is refused: {refusals:#?}"),
            |(_, reason)| reason.as_str(),
        )
}

#[test]
fn a_walk_of_a_refused_generator_blames_the_generator() {
    for unwind in [hir::EntryUnwind::Resuming, hir::EntryUnwind::Terminal] {
        let refusals = refusals(unwind);
        for (caller, generator) in [
            ("gather", "pieces"),
            ("gather@raises", "pieces@raises"),
            ("gatherFlat", "flat"),
        ] {
            let why = reason(&refusals, caller);
            assert!(
                why.starts_with(&format!(
                    "it calls `{generator}`, and it calls `manufactured"
                )),
                "{unwind:?}: `{caller}` must rest on `{generator}`'s refusal, not its resumption's: {why}"
            );
            reason(&refusals, generator);
        }
        assert!(
            refusals
                .iter()
                .all(|(name, _)| !name.ends_with("__resume") || name == "x__resume")
                && refusals
                    .iter()
                    .all(|(_, why)| !why.contains("nothing in this program defines")),
            "{unwind:?}: every cascade has a root: {refusals:#?}"
        );
        let why = reason(&refusals, "spelled");
        assert!(
            why.starts_with("it calls `x__resume`, and"),
            "{unwind:?}: a function only spelled like a resumption keeps its name: {why}"
        );
        reason(&refusals, "x__resume");
    }
}
