/// Checker codes that are ECMAScript early errors, reported for a plain-JS file
/// although TypeScript's own `plainJSErrors` list leaves them out.
///
/// A JavaScript file with `checkJs` unset is *plain JS*: TypeScript checks it fully and
/// keeps only the errors TypeScript is sure JavaScript has. test262 requires more
/// of them -- `f() = 1` is a `SyntaxError` -- and the checker computes them and
/// drops them. A code here is reported as an error whatever category TypeScript
/// files it under (`capture/diagnostics.rs`).
///
/// **A code joins on two grounds, both required.**
///
/// - *Measured:* no valid test262 program draws it, and at least one negative
///   does. `tooling/census/semantic-codes.ts` measures that over every in-lane
///   file of all five directories, laid out as the census lays them out with
///   `checkJs: true`, in script and module code alike, with the tsrs
///   `diagnostics` instrument (2026-12-29: 42,909 positive and 4,595 negative
///   files, `~/.cache/nts-scratch/1849/codes/codes.json`). TS1450 is a
///   `Message`, which that census does not count, so its positives were counted
///   over every file calling `import(` (`~/.cache/nts-scratch/1849/early/`).
/// - *Defined:* its definition is always an early error of the ECMAScript
///   grammar, never a type, name or module-resolution fact. A strict-mode rule
///   counts: TypeScript applies it where the code is strict, as nts compiles it.
///
/// Rejecting a program over a code valid JavaScript draws is a regression on every
/// file that draws it: TS2300 (duplicate identifier) is the early error for
/// duplicate exports, and valid module code draws it 16 times. Left out on the
/// second ground although no positive draws them: TS2305, TS2459 and TS1192
/// (an import's binding, a linking fact that `CommonJS` interop can satisfy),
/// TS2662 and TS2663 (a name lookup; `arguments` in a field initializer needs
/// the node), TS2405, TS2564 and TS2855 (type facts), and TS2853 (it depends on
/// whether TypeScript thinks the file is a module).
pub(crate) const EARLY_ERRORS: &[(&str, &[i32])] = &[
    (
        "an assignment or update target: `f() = 1`, `a?.b = 1`, `a?.b++`, `for (f() in o)`",
        &[2364, 2357, 2487, 2701, 2406, 2777, 2779],
    ),
    ("`return` outside a function", &[1108]),
    (
        "module code: an export clash, a non-local export",
        &[2652, 2323, 2661],
    ),
    (
        "`import()` with more than a specifier and options, `import defer` with a default or named import",
        &[1450, 18058, 18059],
    ),
    (
        "strict mode: a reserved word, `use strict` with non-simple parameters, `yield` outside a generator",
        &[1212, 1213, 1346, 1347, 1163],
    ),
    (
        "`yield` or `await` in a parameter initializer",
        &[2523, 2524],
    ),
    (
        "a `var` initialised beside a lexical name, a function beside a class of its name",
        &[2481, 2813, 2814],
    ),
    (
        "class elements: `delete this.#x`, two constructors, a private name both static and instance, \
         `#x` in a pattern, `await` in a static block, `super` outside a method",
        &[18011, 2392, 2804, 18064, 18037, 2660],
    ),
    (
        "`using` declarations: a pattern, a `for-in` head, a case clause",
        &[1492, 1493, 1494, 1547, 1548],
    ),
    (
        "grammar the checker reports for a JS file: a missing identifier or property, a forbidden line break, \
         an unterminated escape",
        &[1003, 1136, 1142, 1199],
    ),
    (
        "a regular expression's flags, modifiers, quantifiers, escapes, classes, named groups and Unicode properties",
        &[
            1198, 1499, 1500, 1502, 1504, 1506, 1507, 1508, 1509, 1510, 1512, 1515, 1516, 1518,
            1520, 1522, 1523, 1524, 1525, 1527, 1528, 1529, 1531, 1535,
        ],
    ),
];

/// Whether `code` is on the list: an ECMAScript early error in a plain-JS file.
pub(crate) fn is_early_error(code: i32) -> bool {
    EARLY_ERRORS.iter().any(|(_, codes)| codes.contains(&code))
}
