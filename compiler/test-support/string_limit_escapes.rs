//! The over-long string fixture's cases at a string limit a test can reach.
//!
//! `tests/programs/overlong-string-results-raise` builds strings past the
//! language's limit, half a gigabyte, so a JVM run of its cases that build onto
//! a builder needs more heap than a test may take. Built for [`LIMIT`] units
//! instead ([`nts_core::hir::Options::string_limit`]), the same cases cross it
//! in kilobytes, on every backend. Node cannot lower its limit, so
//! [`EXPECTED`] is node's answer for the fixture with each length that
//! depends on the limit derived for this one by hand.

use std::fmt::Write as _;

/// The limit the cases are built for: a multiple of eight, so that the
/// fixture's quarter and eighth of it are whole.
pub(crate) const LIMIT: u32 = 4096;

const FIXTURE: &str =
    include_str!("../../tests/programs/overlong-string-results-raise/src/main.ts");
const VIEW_FIXTURE: &str =
    include_str!("../../tests/programs/a-typed-view-text-past-the-string-limit/src/main.ts");

/// The fixture's source with its limit replaced by [`LIMIT`], and an
/// `escapes()` export that answers every case on both inputs, one per line,
/// as `name input result`.
pub(crate) fn source() -> String {
    const SPELLED: &str = "const limit = 536870888;";
    const VIEW_LIMIT: &str = "const viewTextLimit = 536870888;";
    assert_eq!(
        FIXTURE.matches(SPELLED).count(),
        1,
        "the fixture spells its limit once"
    );
    let mut source = FIXTURE.replace(SPELLED, &format!("const limit = {LIMIT};"));
    let cases: Vec<&str> = FIXTURE
        .lines()
        .filter_map(|line| {
            line.strip_prefix("export function ")?
                .strip_suffix("(over: boolean): string {")
        })
        .collect();
    assert!(cases.len() > 20, "the fixture's cases: {cases:?}");
    assert_eq!(VIEW_FIXTURE.matches(VIEW_LIMIT).count(), 1);
    source.push_str(&VIEW_FIXTURE.replace(VIEW_LIMIT, &format!("const viewTextLimit = {LIMIT};")));
    source.push_str("\nexport function escapes(): string {\n  const lines: string[] = [];\n");
    for case in cases {
        for over in ["false", "true"] {
            writeln!(source, "  lines.push(\"{case} {over} \" + {case}({over}));")
                .expect("writing to a string");
        }
    }
    source.push_str("  lines.push(viewTextRoutes(), viewTextForCount(2));\n");
    source.push_str("  return lines.join(\"\\n\");\n}\n");
    source
}

/// What `escapes()` answers. Node's lines for the fixture, where the one
/// length that depends on the limit, the shared part's
/// (`2 * ((limit + 4) / 4)`, 268,435,446 at the language's), is 2,050.
pub(crate) const EXPECTED: &str = "\
repeat false xyxyxy
repeat true Invalid string length
repeatOneOver false xxx
repeatOneOver true Invalid string length
padStart false zzzxy
padStart true Invalid string length
padEnd false xyzzz
padEnd true Invalid string length
join false 25
join true Invalid string length
concat false 6
concat true Invalid string length
fusedGetterOrder false first,later,27
fusedGetterOrder true first,Invalid string length
appendInLoop false 9
appendInLoop true Invalid string length:2050
appendOnce false 6
appendOnce true 2050 true
appendOnceUnread false 6
appendOnceUnread true true
intoTransparentCallee false 8
intoTransparentCallee true Invalid string length
intoCalleeCrosses false built,8
intoCalleeCrosses true Invalid string length:1
intoCalleeCrossesUnread false built,8
intoCalleeCrossesUnread true Invalid string length
refusedBeforeAnEffect false effect,6
refusedBeforeAnEffect true true Invalid string length
refusedBeforeAStore false 6
refusedBeforeAStore true true Invalid string length:0
refusedBeforeACall false 6
refusedBeforeACall true true Invalid string length
refusedBeforeAReturn false 6
refusedBeforeAReturn true true Invalid string length
refusedBeforeAThrow false 6
refusedBeforeAThrow true true Invalid string length
refusedBeforeItsLength false 6
refusedBeforeItsLength true true Invalid string length
refusedBeforeAnIndex false 120
refusedBeforeAnIndex true true Invalid string length
refusedBeforeAComparison false true
refusedBeforeAComparison true true Invalid string length
refusedBeforeASwitch false six
refusedBeforeASwitch true true Invalid string length
refusedBeforeAKey false 1
refusedBeforeAKey true true Invalid string length:0
refusedInALoopWithAnEffect false 0,1,2,12
refusedInALoopWithAnEffect true true Invalid string length:2050
refusedAtTheEnd false built
refusedAtTheEnd true true Invalid string length
refusedThroughARun false 8
refusedThroughARun true true Invalid string length
refusedBeforeAnAssignment false 7
refusedBeforeAnAssignment true true Invalid string length:0
refusedIntoAHandlersLocal false 7
refusedIntoAHandlersLocal true true Invalid string length:0
refusedInAnInnerTry false 7
refusedInAnInnerTry true inner true Invalid string length,2
stringified false 13
stringified true Invalid string length
errorText false 8
errorText true Invalid string length
errorInAnArrayText false 8
errorInAnArrayText true Invalid string length
arrayText false 7
arrayText true Invalid string length
consoleLine false written
consoleLine true Invalid string length
refusedBeforeAYield false 6
refusedBeforeAYield true true Invalid string length
Invalid string length,Invalid string length,Invalid string length,Invalid string length,Invalid string length,Invalid string length,Invalid string length,Invalid string length,1
3,3,3,3,3,4,3,3,1";

/// A project whose one source is `source`, in `dir`: the fixture's options.
/// Its names are the scratch project's own, never a package's tracked files.
pub(crate) fn write_project(dir: &std::path::Path, source: &str) -> camino::Utf8PathBuf {
    std::fs::create_dir_all(dir).expect("a work directory");
    std::fs::write(dir.join("escapes.ts"), source).expect("write the program");
    let config = dir.join("escapes.tsconfig.json");
    std::fs::write(
        &config,
        r#"{ "compilerOptions": { "target": "ESNext", "module": "ESNext",
             "moduleResolution": "bundler", "strict": true, "noEmit": true },
             "files": ["escapes.ts"] }"#,
    )
    .expect("write the tsconfig");
    camino::Utf8PathBuf::from_path_buf(config).expect("utf-8 path")
}
