//! The string limit (`hir::string_limit`): a string-building operation
//! answers the refused string past it, and the test of that answer throws the
//! `RangeError`. An operation handed a refusal answers one, so a run of appends
//! is tested once, before anything sees its string (`hir::refusal_spans`).
//!
//! Lowering tests each concatenation's answer and nothing else, so the
//! building path carries no measurement of its own (`lower::string_lengths`).
//! A fused chain keeps each folded link's test only where something
//! observable lies between it and the next link, and there measures the
//! link's parts, so the throw stays before what follows (`hir::concat`). A
//! destination variant answers the refused string wherever it refuses, and its caller's
//! test throws (`hir::destinations`).
#![allow(clippy::expect_used, clippy::unwrap_used)]

use crate::scratch;

use camino::Utf8PathBuf;
use nts_core::hir::{self, BinOp, BlockId, Callee, Func, Memory, OpKind, Options, Terminator};
use nts_frontend_ts::Frontend;

fn snapshot(source: &str) -> (scratch::ScratchDir, nts_semantic_schema::SemanticSnapshot) {
    let parent = Utf8PathBuf::from_path_buf(std::env::temp_dir()).unwrap();
    let root = scratch::ScratchDir::new(&parent, "string-limit-checks");
    std::fs::write(root.join("tsconfig.json"), r#"{"compilerOptions":{"strict":true,"target":"es2022","noEmit":true,"types":[]},"files":["main.ts"]}"#).unwrap();
    std::fs::write(root.join("main.ts"), source).unwrap();
    let snapshot = Frontend::new(root.to_owned())
        .with_checkers(std::num::NonZeroU16::MIN)
        .snapshot(&root.join("tsconfig.json"))
        .unwrap();
    assert!(!snapshot.has_errors(), "{:?}", snapshot.diagnostics);
    (root, snapshot)
}

fn lower(source: &str) -> hir::Program {
    let (_root, snapshot) = snapshot(source);
    let lowered = hir::lower::lower(&snapshot);
    assert!(lowered.rejected.is_empty(), "{:?}", lowered.rejected);
    lowered.program
}

/// `source` as the C backend sees it under reference counting.
fn prepared(source: &str) -> hir::Program {
    let (_root, snapshot) = snapshot(source);
    let options = Options {
        provider: Memory::ReferenceCounting,
        ..Options::new(hir::backend::Backend::C, hir::EntryUnwind::Terminal)
    };
    hir::prepare_with(&snapshot, &options)
        .expect("prepared HIR verifies")
        .program
}

fn named<'p>(program: &'p hir::Program, name: &str) -> &'p Func {
    program
        .funcs
        .iter()
        .find(|func| func.name == name)
        .unwrap_or_else(|| panic!("`{name}` is in the program"))
}

fn has(program: &hir::Program, name: &str) -> bool {
    program.funcs.iter().any(|func| func.name == name)
}

/// Every evaluated operation, with its block and position.
fn located(func: &Func) -> impl Iterator<Item = (usize, usize, hir::ValueId)> + '_ {
    func.blocks.iter().enumerate().flat_map(|(at, block)| {
        block
            .ops
            .iter()
            .enumerate()
            .map(move |(position, op)| (at, position, *op))
    })
}

fn kind(func: &Func, value: hir::ValueId) -> &OpKind {
    &func.values[value.0 as usize].kind
}

/// The refusal tests `func` evaluates: `eq <string>, refused`.
fn refusal_tests(func: &Func) -> Vec<hir::ValueId> {
    located(func)
        .map(|(_, _, op)| op)
        .filter(|op| hir::string_limit::refused(func, &func.values[op.0 as usize]).is_some())
        .collect()
}

fn compares(func: &Func) -> usize {
    located(func)
        .filter(|(_, _, op)| matches!(kind(func, *op), OpKind::Binary { op: BinOp::Gt, .. }))
        .count()
}

/// Where `func` calls a method or getter named `name`: block and position.
fn direct_call(func: &Func, name: &str) -> Option<(usize, usize)> {
    located(func).find_map(|(at, position, op)| {
        matches!(kind(func, op), OpKind::Call { callee: Callee::Direct(callee), .. } if callee.contains(name))
            .then_some((at, position))
    })
}

/// A concatenation is tested by its answer alone: one test for a refusal, and no
/// length measured or compared. The control: a concatenation whose operands'
/// lengths are known to fit is not tested.
#[test]
fn a_concatenation_is_tested_by_its_answer() {
    let program = lower(
        r#"
export function piece(out: string, piece: string): string { return out + piece; }
export function short(): string {
  const head = "ab" + "cd";
  return head + "ef";
}
"#,
    );
    let piece = named(&program, "piece");
    let tests = refusal_tests(piece);
    assert_eq!(tests.len(), 1, "one test of the concatenation's answer");
    let tested = hir::string_limit::refused(piece, &piece.values[tests[0].0 as usize]).unwrap();
    assert!(matches!(
        kind(piece, tested),
        OpKind::Binary {
            op: BinOp::Concat,
            ..
        }
    ));
    assert_eq!(compares(piece), 0, "no length is compared");
    assert!(
        !located(piece).any(|(_, _, op)| matches!(kind(piece, op), OpKind::Length(_))),
        "no length is measured"
    );
    let short = named(&program, "short");
    assert!(
        located(short).any(|(_, _, op)| matches!(
            kind(short, op),
            OpKind::Binary {
                op: BinOp::Concat,
                ..
            }
        )),
        "the control concatenates"
    );
    assert_eq!(refusal_tests(short), Vec::new(), "and tests nothing");
}

/// A fused chain keeps a folded link's test only where something observable
/// lies between it and the next link: there the link's parts are measured and
/// compared, before the getter runs. The control has nothing between its
/// links, and its one copy's answer is its only test.
#[test]
fn a_fused_chain_measures_a_link_only_before_what_can_be_seen() {
    let program = prepared(
        r#"
class Operands {
  readonly events: string[] = [];
  constructor(readonly part: string) {}
  get later(): string { this.events.push("later"); return this.part; }
}
export function getter(a: string, b: string, o: Operands): string {
  return a + b + o.later + a;
}
export function plain(a: string, b: string, c: string): string {
  return a + b + c + a;
}
"#,
    );
    let getter = named(&program, "getter");
    assert_eq!(
        compares(getter),
        1,
        "the link before the getter is measured"
    );
    let (compare_block, compare_at) = located(getter)
        .find(|(_, _, op)| matches!(kind(getter, *op), OpKind::Binary { op: BinOp::Gt, .. }))
        .map(|(at, position, _)| (at, position))
        .unwrap();
    let (getter_block, getter_at) = direct_call(getter, "later").expect("the getter is called");
    assert!(
        compare_block != getter_block || compare_at < getter_at,
        "the measured test comes before the getter"
    );
    let plain = named(&program, "plain");
    assert_eq!(
        compares(plain),
        0,
        "nothing to measure where nothing is seen"
    );
    assert_eq!(refusal_tests(plain).len(), 1, "the copy's answer is tested");
}

/// A function whose only effect is its string gets a destination variant, and
/// the variant keeps no throw: each refusal answers the refused string, and the caller tests
/// the variant's answer. The control logs once its string is built, which a
/// caller can see, so it keeps its own throw and gets no variant: a variant
/// would refuse before the log where node logs and then throws at the
/// caller's append.
#[test]
fn a_variant_answers_the_refused_string_and_its_caller_throws() {
    let program = prepared(
        r#"
function quoted(text: string): string {
  let out = '"';
  for (let i = 0; i < text.length; i++) out += text[i]!;
  return out + '"';
}
function logged(text: string, log: string[]): string {
  let out = '"';
  for (let i = 0; i < text.length; i++) out += text[i]!;
  log.push("built");
  return out + '"';
}
export function quiet(parts: string[]): number {
  let out = "{";
  for (const part of parts) out += quoted(part);
  return out.length;
}
export function loud(parts: string[], log: string[]): number {
  let out = "{";
  for (const part of parts) out += logged(part, log);
  return out.length;
}
"#,
    );
    let variant = named(&program, "quoted#into");
    let tests = refusal_tests(variant);
    assert!(!tests.is_empty(), "the variant tests its appends");
    for block in &variant.blocks {
        let Terminator::Branch {
            cond, then_target, ..
        } = &block.terminator
        else {
            continue;
        };
        if !tests.contains(cond) {
            continue;
        }
        let BlockId(target) = *then_target;
        let refusing = &variant.blocks[target as usize];
        assert!(
            matches!(refusing.terminator, Terminator::Return(Some(value)) if matches!(kind(variant, value), OpKind::RefusedString)),
            "a refusal in the variant answers the refused string"
        );
    }
    let quiet = named(&program, "quiet");
    assert!(
        refusal_tests(quiet).iter().any(|test| {
            let tested = hir::string_limit::refused(quiet, &quiet.values[test.0 as usize]).unwrap();
            matches!(kind(quiet, tested), OpKind::Call { callee: Callee::Direct(name), .. } if name == "quoted#into")
        }),
        "the caller tests the variant's answer"
    );
    assert!(
        !has(&program, "logged#into"),
        "an effect between appends keeps its throw"
    );
}

/// Under a handler a call names its callee's raising copy, and its raise test
/// splits the call from the append. The copy's only throw is a refusal, so it
/// gets a variant too, and the call is sent to it: the variant answers a refusal
/// rather than raising, so the raise test goes and the caller's refusal test
/// throws to the handler. The control reads the caller's string in the
/// handler, so its string is not given away and the copy is called as it
/// was.
#[test]
fn a_call_under_a_handler_is_sent_to_its_raising_copy_variant() {
    let program = prepared(
        r#"
function pieces(part: string): string {
  let out = "<";
  out += part;
  out += part;
  return out;
}
export function tried(part: string): string {
  let result = "[";
  try {
    result += pieces(part);
    return String(result.length);
  } catch (error) {
    return String(error);
  }
}
export function read(part: string): string {
  let result = "[";
  try {
    result += pieces(part);
    return String(result.length);
  } catch (error) {
    return result + String(error);
  }
}
"#,
    );
    let calls = |func: &Func| -> Vec<String> {
        located(func)
            .filter_map(|(_, _, value)| match kind(func, value) {
                OpKind::Call {
                    callee: Callee::Direct(name) | Callee::External(name),
                    ..
                } => Some(name.clone()),
                _ => None,
            })
            .collect()
    };
    let tried = calls(named(&program, "tried"));
    assert!(
        tried
            .iter()
            .any(|name| name.starts_with("pieces") && name.ends_with("#into")),
        "the call is sent to a variant: {tried:?}"
    );
    assert!(
        !tried.iter().any(|name| name == "nts_raising"),
        "the variant does not raise, so nothing tests for a raise: {tried:?}"
    );
    let read = calls(named(&program, "read"));
    assert!(
        read.iter().any(|name| name == "pieces@raises"),
        "the control calls the raising copy: {read:?}"
    );
}

/// A run of appends whose only effects are the appends is tested once, where
/// its string is first seen: each append handed a refusal answers one, so the
/// test at the run's end throws for any of them, whichever branch appended.
/// The control logs after one branch's append, an effect node runs only if
/// that append did not throw, so that append keeps its own test.
#[test]
fn a_run_of_appends_is_tested_where_its_string_is_seen() {
    let program = prepared(
        r#"
export function run(a: string, b: string, c: string, k: number): number {
  let s = a;
  if (k > 0) {
    s += b;
  } else {
    s += c;
  }
  s += a;
  return s.length;
}
export function logged(a: string, b: string, c: string, k: number, log: string[]): number {
  let s = a;
  if (k > 0) {
    s += b;
    log.push("b");
  } else {
    s += c;
  }
  s += a;
  return s.length;
}
"#,
    );
    let run = named(&program, "run");
    assert_eq!(refusal_tests(run).len(), 1, "one test for the run");
    let logged = named(&program, "logged");
    assert_eq!(
        refusal_tests(logged).len(),
        2,
        "the effect keeps its branch's test"
    );
}

#[test]
fn a_test_is_covered_only_by_one_that_throws_where_it_would() {
    let program = prepared(
        r#"
export function unchanged(part: string): string {
  let step = 0;
  try {
    const a = part + part;
    const b = a + "!";
    step = 2;
    return String(b.length);
  } catch {
    return String(step);
  }
}
export function assigned(part: string): string {
  let step = 0;
  try {
    const a = part + part;
    step = 1;
    const b = a + "!";
    step = 2;
    return String(b.length);
  } catch {
    return String(step);
  }
}
export function reached(part: string): string {
  let s = "";
  try {
    s = part + part;
    s = s + "!";
    return String(s.length);
  } catch {
    return String(s.length);
  }
}
export function outerOnly(part: string, events: string[]): void {
  try {
    let r = "";
    r = part + part;
    events.push(String(("<" + r).length));
  } catch {
    events.push("outer");
  }
}
export function inner(part: string, events: string[]): void {
  try {
    let r = "";
    try {
      r = part + part;
    } catch {
      events.push("inner");
      r = "?";
    }
    events.push(String(("<" + r).length));
  } catch {
    events.push("outer");
  }
}
"#,
    );
    // A fused chain's folded link that keeps its test measures its parts
    // (`str.concat.parts` and a `>` of their lengths), so both kinds count.
    let tests = |name: &str| {
        let func = named(&program, name);
        refusal_tests(func).len() + compares(func)
    };
    assert_eq!(tests("unchanged"), 1, "the handler sees the same state");
    assert_eq!(
        tests("assigned"),
        2,
        "a local assigned between the two tests"
    );
    assert_eq!(
        tests("reached"),
        2,
        "the later test would hand the handler the refused string"
    );
    assert_eq!(tests("outerOnly"), 1, "both tests throw to the one handler");
    assert_eq!(tests("inner"), 2, "the inner handler is not the outer one");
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

/// The verifier rejects a string that may be refused reaching anything but a
/// test, a carrier or an answer (`string_limit::untested`): with its test
/// gone, a concatenation's answer reaches its length. The control is the same
/// program with its test.
#[test]
fn an_untested_refusal_that_reaches_a_reader_is_rejected() {
    let mut program = prepared(
        r"
export function measured(a: string, b: string): number { return (a + b).length; }
",
    );
    assert_eq!(
        hir::string_limit::untested(&program),
        Vec::new(),
        "the control"
    );
    let at = program
        .funcs
        .iter()
        .position(|func| func.name == "measured")
        .unwrap();
    let func = &program.funcs[at];
    let tests = refusal_tests(func);
    assert_eq!(tests.len(), 1, "one test of the concatenation");
    let built = hir::string_limit::refused(func, &func.values[tests[0].0 as usize]).unwrap();
    program.funcs[at].values[tests[0].0 as usize].kind = OpKind::ConstBool(false);
    assert_eq!(hir::string_limit::untested(&program), vec![(at, built)]);
}

#[test]
fn a_rejection_can_bypass_a_string_refusal_guard() {
    let mut program = lower(
        r"
export async function measured(
    a: string, b: string, promise: Promise<number>, alsoThrow: boolean,
): Promise<number> {
    const built = a + b;
    try {
        await promise;
        if (alsoThrow) throw 0;
        return built.length;
    } catch {
        return built.length;
    }
}
",
    );
    assert_eq!(hir::string_limit::untested(&program), Vec::new());

    let at = program
        .funcs
        .iter()
        .position(|func| func.name == "measured")
        .unwrap();
    let func = &mut program.funcs[at];
    let (guard_block, guard_position, guard) = located(func)
        .find(|&(_, _, op)| hir::string_limit::refused(func, func.value(op)).is_some())
        .unwrap();
    let built = hir::string_limit::refused(func, func.value(guard)).unwrap();
    let (await_block, await_position, awaited) = located(func)
        .find(|&(_, _, op)| {
            matches!(
                kind(func, op),
                OpKind::Await {
                    rejects_to: Some(_),
                    ..
                }
            )
        })
        .unwrap();
    assert_ne!(guard_block, await_block);

    // Both an explicit throw and a rejection reach the same reader. Move the
    // await before the guard so only the explicit throw has passed the test.
    func.blocks[await_block].ops.remove(await_position);
    func.blocks[guard_block].ops.insert(guard_position, awaited);
    assert_eq!(hir::string_limit::untested(&program), vec![(at, built)]);
}

#[test]
fn a_rejection_only_handler_can_guard_its_own_string() {
    let program = lower(
        r"
export async function guarded(
    a: string, b: string, promise: Promise<number>, extra: boolean,
): Promise<number> {
    try {
        await promise;
        return 0;
    } catch {
        const built = a + b;
        if (extra) await Promise.resolve(0);
        return built.length;
    }
}
",
    );
    assert_eq!(hir::string_limit::untested(&program), Vec::new());
}

/// A many-argument `String.fromCharCode` is one concatenation per argument,
/// each of a single unit, and lowering tests none of them: the whole chain is
/// as long as the call has arguments. The check follows that bound through
/// a chain longer than a point query follows. The control loses the bound at
/// the chain's head, and the same chain is then a refusal its exported
/// answer hands the host untested.
#[test]
fn a_bounded_chain_of_concatenations_needs_no_test() {
    let mut program = prepared(
        r"
export function units(a: number): string { return String.fromCharCode(a, a, a, a, a, a, a, a, a, a, a, a); }
",
    );
    assert_eq!(hir::string_limit::untested(&program), Vec::new());
    let at = program
        .funcs
        .iter()
        .position(|func| func.name == "units")
        .unwrap();
    assert_eq!(refusal_tests(&program.funcs[at]), Vec::new(), "no test");
    let func = &mut program.funcs[at];
    let head = func
        .values
        .iter()
        .position(|op| matches!(&op.kind, OpKind::Call { callee: Callee::External(name), .. } if name == "nts_string_from_char_code"))
        .unwrap();
    func.values[head].kind = OpKind::Param(0);
    assert!(
        !hir::string_limit::untested(&program).is_empty(),
        "an unbounded head"
    );
}

/// `JSON.stringify` tests the one string it answers, and its writers, which
/// build onto their `out` without a test, pass the verifier: each string they
/// build goes only to another concatenation, the next writer or the answer.
#[test]
fn json_stringify_tests_what_its_writers_answer() {
    let program = prepared(
        r"
export function written(parts: string[]): string { return JSON.stringify(parts); }
",
    );
    assert_eq!(hir::string_limit::untested(&program), Vec::new());
    let written = named(&program, "written");
    assert_eq!(refusal_tests(written).len(), 1, "the answer's test");
}

/// How many of `name`'s refusal tests test a conversion's text.
fn conversion_tests(program: &hir::Program, name: &str) -> usize {
    let func = named(program, name);
    refusal_tests(func)
        .into_iter()
        .filter(|test| {
            let built = hir::string_limit::refused(func, &func.values[test.0 as usize]).unwrap();
            matches!(kind(func, built), OpKind::Call { callee: Callee::External(name), .. } if name == "nts_value_to_string")
        })
        .count()
}

/// A conversion tests what the runtime forwards from a printer where an
/// error's printer can build `name: message` past the limit: here an error's
/// message is the caller's string. The value is a class's instance, which
/// two printers can format, so the conversion stays the runtime's. The
/// controls convert a number, which no printer formats, a class whose own
/// printer is called directly and answers no refusal, and the same conversion
/// in a program whose only errors carry the compiler's own short messages
/// (`printed::errors_can_refuse`).
#[test]
fn a_conversion_tests_what_a_printer_answers() {
    let source = r#"
class Quiet { toString(): string { return "quiet"; } }
class Base { toString(): string { return "base"; } }
class Derived extends Base { toString(): string { return "derived"; } }
export function converted(value: Base): string { return String(value); }
export function counted(value: number): string { return String(value); }
export function own(): string { return String(new Quiet()); }
export function made(derived: boolean): string { return converted(derived ? new Derived() : new Base()); }
"#;
    let forwarded = |program: &hir::Program| {
        assert_eq!(hir::string_limit::untested(program), Vec::new());
        conversion_tests(program, "converted")
    };
    let errors = prepared(&format!(
        "{source}export function failed(message: string): string {{ return new Error(message).message; }}\n"
    ));
    assert_eq!(forwarded(&errors), 1, "the printer's answer");
    assert_eq!(
        refusal_tests(named(&errors, "counted")),
        Vec::new(),
        "a number"
    );
    // A conversion that became a direct call of a class's own `toString`,
    // which never answers a refusal, keeps no test (`string_limit::settle`).
    assert_eq!(
        refusal_tests(named(&errors, "own")),
        Vec::new(),
        "a direct call"
    );
    assert_eq!(forwarded(&prepared(source)), 0, "short errors only");
}

/// A getter can supply a long string even when every Error field store is
/// short. Its caller checks the concatenation, but a plain Error in the same
/// program still uses the fixed-field proof.
#[test]
fn an_error_getters_result_is_checked_at_conversion() {
    let program = prepared(
        r#"
class Named extends Error {
  constructor(readonly label: string) { super("message"); }
  override get name(): string { return this.label; }
}
export function fromGetter(name: string): string {
  return String(new Named(name));
}
export function fromFields(): string {
  return String(new Error("message"));
}
"#,
    );
    assert_eq!(hir::string_limit::untested(&program), Vec::new());
    assert_eq!(refusal_tests(named(&program, "fromGetter")).len(), 1);
    assert_eq!(refusal_tests(named(&program, "fromFields")), Vec::new());
}

#[test]
fn an_uncaught_error_message_getter_can_fail_during_reporting() {
    let program = prepared(
        r#"
class Failing extends Error {
  override get message(): string { throw "failed to read"; }
}
throw new Failing();
"#,
    );
    let report = program
        .funcs
        .iter()
        .find(|func| func.name.starts_with("@reportUncaughtError"))
        .expect("an uncaught Error with a getter has a terminal report");
    let ops: Vec<_> = located(report).map(|(_, _, op)| kind(report, op)).collect();
    assert!(ops.iter().any(|op| matches!(
        op, OpKind::Call { callee: Callee::External(name), .. } if name == "nts_raise_take"
    )));
    assert!(ops.iter().any(|op| matches!(
        op, OpKind::ConstString(text) if text == "[object Error]"
    )));

    let plain = prepared("throw new Error('stored');");
    assert!(
        plain
            .funcs
            .iter()
            .all(|func| !func.name.starts_with("@reportUncaughtError")),
        "a plain Error uses the existing runtime report"
    );
}

/// A conversion of an error that became a direct call of its printer keeps a
/// test only where the error's `name: message` can pass the limit: dropping
/// the test and accepting the untested answer are one proof
/// (`errors_can_refuse`), and the checked program agrees with it.
#[test]
fn an_error_printer_called_directly_is_tested_only_where_it_can_refuse() {
    let source = r#"
const none: unknown[] = [];
const failure = new AggregateError(none, "many");
export function text(): string { return String(failure); }
"#;
    let short = prepared(source);
    assert_eq!(hir::string_limit::untested(&short), Vec::new());
    assert_eq!(
        refusal_tests(named(&short, "text")),
        Vec::new(),
        "short errors only"
    );
    let long = prepared(&format!(
        "{source}export function failed(message: string): string {{ return new AggregateError(none, message).message; }}\n"
    ));
    assert_eq!(hir::string_limit::untested(&long), Vec::new());
    assert_eq!(
        refusal_tests(named(&long, "text")).len(),
        1,
        "a message of any length"
    );
}

/// A conversion whose value may be an array keeps its test where no printer
/// can refuse: the runtime's own array text refuses past the limit
/// (`nts_array_to_string`), so `string_limit::settle` keeps the test of an
/// erased value, an array whose text the runtime prints and an object whose
/// type an array can satisfy. A class's instance is never an array, and its
/// conversion's test still goes (`a_conversion_tests_what_a_printer_answers`).
#[test]
fn a_conversion_that_may_print_an_array_keeps_its_test() {
    let program = prepared(
        r#"
interface Measured { length: number }
class Base { toString(): string { return "base"; } }
class Derived extends Base { toString(): string { return "derived"; } }
export function erased(value: unknown): string { return String(value); }
export function nested(parts: string[][]): string { return String(parts); }
export function mixed(parts: (string | number)[]): string { return "" + parts; }
export function shaped(value: Measured): string { return `${value}`; }
export function instance(value: Base): string { return String(value); }
export function made(derived: boolean): string { return instance(derived ? new Derived() : new Base()); }
"#,
    );
    assert_eq!(hir::string_limit::untested(&program), Vec::new());
    for name in ["erased", "nested", "mixed", "shaped"] {
        assert_eq!(conversion_tests(&program, name), 1, "{name}");
    }
    assert_eq!(
        conversion_tests(&program, "instance"),
        0,
        "a class's instance"
    );
}

/// An erased value is an array only in a program that can make an erased
/// array (`lower::printed::may_erase_an_array`): one that erases a value that
/// may be an array, has a host or the runtime fill an erased parameter, or
/// answers an erased value from an operation not known to move one (an
/// `await`). Where it cannot, `String(value)` of an erased value keeps no
/// test, and an array's own conversion keeps its test. The external-call arm,
/// which no source program reaches alone, is tested on hand-built programs
/// (`lower::printed::erased_arrays_tests`).
#[test]
fn an_erased_conversion_keeps_its_test_only_where_an_erased_array_can_be_made() {
    let shape = |extra: &str| {
        format!(
            r#"
class Left {{
  n: number;
  constructor(n: number) {{ this.n = n; }}
  toString(): string {{ if (this.n === 13) throw 22; return "left"; }}
}}
export function work(n: number): number {{
  const values: any[] = [new Left(n), n + 17, "plain"];
  {extra}
  let total = 0;
  for (let i = 0; i < n; i++) total += String(values[i % 3]).length;
  return total;
}}
"#
        )
    };
    // `work` and the bodies preparation splits it into (`work#whole`).
    let work_tests = |program: &hir::Program| -> usize {
        program
            .funcs
            .iter()
            .filter(|func| func.name == "work" || func.name.starts_with("work#"))
            .map(|func| conversion_tests(program, &func.name))
            .sum()
    };
    let closed = prepared(&shape(""));
    assert_eq!(hir::string_limit::untested(&closed), Vec::new());
    // Every placed conversion through the runtime in `work`'s bodies.
    let conversions = |program: &hir::Program| -> usize {
        program
            .funcs
            .iter()
            .filter(|func| func.name == "work" || func.name.starts_with("work#"))
            .map(|func| {
                located(func)
                    .filter(|(_, _, op)| matches!(kind(func, *op), OpKind::Call { callee: Callee::External(name), .. } if name == "nts_value_to_string"))
                    .count()
            })
            .sum()
    };
    assert!(
        conversions(&closed) > 0,
        "work converts through the runtime"
    );
    assert_eq!(work_tests(&closed), 0, "no erased value can be an array");
    // An array's conversion erases it into the runtime's, so a program that
    // converts one can make an erased array; its own test stays.
    let nested =
        prepared("export function nested(parts: string[][]): string { return String(parts); }\n");
    assert_eq!(conversion_tests(&nested, "nested"), 1, "an array's text");
    let open = prepared(&shape("values.push([n]);"));
    assert_eq!(hir::string_limit::untested(&open), Vec::new());
    assert!(conversions(&open) > 0);
    assert_eq!(
        work_tests(&open),
        conversions(&open),
        "an array erased into the list"
    );
    // A host fills an exported function's erased parameter (the parameter
    // arm alone); the runtime calls a reaction with what a promise settled
    // with, here an array `Promise.all` made (the parameter arm, for the
    // callback it was handed, and `nts_promise_value`'s answer); an `await`
    // answers an erased promise's value (the arm for an operation not known
    // to move one, alone). Every conversion of an erased value keeps its
    // test.
    for (source, what) in [
        (
            "export function erased(value: unknown): string { return String(value); }\n",
            "a host-filled parameter",
        ),
        (
            r#"
const settled: Promise<unknown> = Promise.all([Promise.resolve("a"), Promise.resolve("b")]);
settled.then((value) => console.log(String(value).length));
"#,
            "a reaction's argument",
        ),
        (
            r#"
async function measured(settling: Promise<unknown>): Promise<number> {
  const value = await settling;
  return String(value).length;
}
export async function all(): Promise<number> {
  return measured(Promise.all([Promise.resolve("a"), Promise.resolve("b")]));
}
export async function single(): Promise<number> {
  return measured(Promise.resolve("c"));
}
"#,
            "an awaited value",
        ),
    ] {
        let program = prepared(source);
        assert_eq!(hir::string_limit::untested(&program), Vec::new(), "{what}");
        let (converted, tested) = program.funcs.iter().fold((0, 0), |(converted, tested), func| {
            let here = located(func)
                .filter(|(_, _, op)| matches!(kind(func, *op), OpKind::Call { callee: Callee::External(name), .. } if name == "nts_value_to_string"))
                .count();
            (converted + here, tested + conversion_tests(&program, &func.name))
        });
        assert!(converted > 0, "{what}: converts through the runtime");
        assert_eq!(tested, converted, "{what}");
    }
}
