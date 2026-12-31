//! What `"k" in value` lowers to, and what it declines to lower.
//!
//! The interesting assertion is not that it works — the differential says that
//! against node on 232 cases. It is *which* of three shapes each site takes:
//! a constant `true`, a constant `false`, or a class test against exactly the
//! arms that declare the property. A lowering that emitted the test in all three
//! cases would agree with node and be slower for no reason; one that folded the
//! mixed case to a constant would be silently wrong.
//!
//! Uses the linked in-process TypeScript frontend with one checker.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use camino::Utf8Path;
use nts_core::hir::{self, OpKind};
use nts_frontend_ts::Frontend;

fn lowered(name: &str) -> hir::lower::Lowered {
    let tsconfig = Utf8Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/programs")
        .join(name)
        .join("tsconfig.json")
        .canonicalize_utf8()
        .unwrap_or_else(|_| panic!("tests/programs/{name} is checked in"));
    let snapshot = Frontend::new(env!("CARGO_MANIFEST_DIR"))
        .with_checkers(std::num::NonZeroU16::MIN)
        .snapshot(&tsconfig)
        .expect("snapshot should succeed");
    hir::lower::lower(&snapshot)
}

/// The ops of one exported function, by name.
fn func<'a>(lowered: &'a hir::lower::Lowered, name: &str) -> &'a hir::Func {
    lowered
        .program
        .funcs
        .iter()
        .find(|func| func.name == name)
        .unwrap_or_else(|| panic!("`{name}` is exported from tests/programs/in-operator"))
}

fn class_tests(func: &hir::Func) -> Vec<usize> {
    func.values
        .iter()
        .filter_map(|op| match &op.kind {
            OpKind::InstanceOf { classes, .. } => Some(classes.len()),
            _ => None,
        })
        .collect()
}

fn constants(func: &hir::Func) -> Vec<bool> {
    func.values
        .iter()
        .filter_map(|op| match op.kind {
            OpKind::ConstBool(value) => Some(value),
            _ => None,
        })
        .collect()
}

/// The field names of the layout behind every class each `in` test names, in
/// the order the tests appear.
fn tested_layouts(lowered: &hir::lower::Lowered, func: &hir::Func) -> Vec<Vec<Vec<String>>> {
    func.values
        .iter()
        .filter_map(|op| match &op.kind {
            OpKind::InstanceOf { classes, .. } => Some(
                classes
                    .iter()
                    .filter_map(|class| {
                        lowered
                            .program
                            .layouts
                            .iter()
                            .find(|layout| layout.types.contains(class))
                    })
                    .map(|layout| {
                        layout
                            .fields
                            .iter()
                            .map(|f| {
                                f.name
                                    .public_name()
                                    .expect("the fixture declares public fields")
                                    .to_owned()
                            })
                            .collect()
                    })
                    .collect(),
            ),
            _ => None,
        })
        .collect()
}

/// A union of interfaces where some arms declare the property becomes a class
/// test against the object types that declare it, and none that do not.
///
/// **Not against the arms alone.** An interface arm holds any object of its
/// shape -- a class nothing declares related, or a literal laid out wider --
/// so the arms' own members decide only the `true` direction. Asked of the
/// arms, `"extra" in value` with `value: Short` holding a wider literal folded
/// to `false`, 8 of 29 cases against node
/// (`tests/outcomes/an-in-test-on-an-interface-holding-a-wider-object`).
/// This test once asserted one candidate per test, the arm that declared it;
/// the honest number is every object type with the key, here the arm and the
/// literals laid out as it.
#[test]
fn a_mixed_union_becomes_a_test_against_the_types_that_declare_it() {
    let lowered = lowered("in-operator");
    for (name, keys) in [
        ("narrows", &["radius"][..]),
        ("chained", &["duplex", "read"][..]),
    ] {
        let tests = tested_layouts(&lowered, func(&lowered, name));
        assert_eq!(
            tests.len(),
            keys.len(),
            "`{name}` tests once per `in`: {tests:?}"
        );
        for (layouts, key) in tests.iter().zip(keys) {
            assert!(
                !layouts.is_empty(),
                "`{name}`'s `{key}` test names a layout"
            );
            assert!(
                layouts
                    .iter()
                    .all(|fields| fields.iter().any(|field| field == key)),
                "`{name}`'s `{key}` test names only layouts holding it: {layouts:?}",
            );
        }
    }
}

/// The candidate set is each arm *and everything below it*.
///
/// The first version of this lowering asked the arms alone, and folded
/// `"extra" in v` to `false` for a `v: Base | Unrelated` holding a `Derived`
/// that has one. Node said true on 20 of 29 cases. Inheritance is additive, so
/// the `true` direction is safe from the arms and the `false` direction is not.
///
/// Every test in this file passed before that fix, because every fixture used
/// interfaces with nothing below them — which is why the assertion here is
/// about a hierarchy specifically.
#[test]
fn the_candidates_include_the_subclasses_of_every_arm() {
    let lowered = lowered("in-operator");
    // `Base | Unrelated`, and only `Derived` declares `extra`. Neither arm
    // does, so an arms-only lowering emits no test at all.
    let tests = class_tests(func(&lowered, "aSubclassHasMore"));
    assert!(
        tests.contains(&1),
        "`extra` is a test against `Derived` alone: {tests:?}",
    );
    // And `common`, which `Base` declares, is a test against `Base` and
    // `Derived` both -- two classes, because `Unrelated` does not have it.
    assert!(
        tests.contains(&2),
        "`common` is a test against `Base` and `Derived`: {tests:?}",
    );
}

/// When every arm declares it, or none does, the answer is a constant and no
/// test is emitted.
#[test]
fn a_decided_answer_is_a_constant_and_not_a_test() {
    let lowered = lowered("in-operator");
    for (name, want) in [("everyArmHasIt", true), ("noArmHasIt", false)] {
        let function = func(&lowered, name);
        assert!(
            class_tests(function).is_empty(),
            "`{name}` needs no class test: {:?}",
            class_tests(function),
        );
        assert!(
            constants(function).contains(&want),
            "`{name}` should fold to {want}: {:?}",
            constants(function),
        );
    }
}

/// The operand is evaluated even where the answer is a constant.
///
/// `in` has no short circuit. `"nope" in look(n)` is false whatever `look`
/// returns, and `look` still has to run — it increments a module-scope counter
/// here, and `tests/programs/in-operator` compares the count against node.
#[test]
fn a_constant_answer_still_evaluates_its_operand() {
    let lowered = lowered("in-operator");
    let function = func(&lowered, "evaluatesItsOperand");
    let calls = function
        .values
        .iter()
        .filter(|op| matches!(op.kind, OpKind::Call { .. }))
        .count();
    // Two calls to `look`, one of which is behind a constant-folded `in`.
    assert!(
        calls >= 2,
        "both operands are evaluated, so both calls survive: {calls}",
    );
}

/// `in` naming an optional property is a presence test, and naming a required
/// one is still a constant.
///
/// Both halves. The first is the feature; the second is what it must not cost,
/// because answering every `in` at run time would be a correct implementation
/// that gave back what the closed world buys. `tests/programs/in-operator` and
/// `tests/programs/an-optional-property` are compared against node by the gate, so
/// what is asserted here is the shape rather than the answer.
///
/// This test read the other way until 2026-09-12 — it asserted the *refusal*,
/// and that the refusal named the property rather than the feature. That
/// distinction still holds and has just moved: a required property is answered
/// statically and an optional one is answered from a bit, on the same object.
#[test]
fn in_on_an_optional_property_reads_a_presence_bit() {
    let lowered = lowered("an-optional-property");
    assert!(
        lowered.is_complete(),
        "nothing in the fixture refuses: {:?}",
        lowered
            .diagnostics
            .iter()
            .map(|d| d.message.as_str())
            .collect::<Vec<_>>()
    );

    let optional = func(&lowered, "aLiteralWithout");
    let calls: Vec<&str> = optional
        .values
        .iter()
        .filter_map(|op| match &op.kind {
            OpKind::Call {
                callee: hir::Callee::External(name),
                ..
            } => Some(name.as_str()),
            _ => None,
        })
        .collect();
    // `nts_presence_has_value` where the receiver is an interface, which is
    // tested over every object type and so as an erased value.
    assert!(
        calls
            .iter()
            .any(|name| name.starts_with("nts_presence_has")),
        "the answer comes from the header: {calls:?}",
    );

    // And the required one pays nothing at all -- not a cheaper test, none.
    let required = func(&lowered, "aRequiredPropertyIsStatic");
    let tested: Vec<&str> = required
        .values
        .iter()
        .filter_map(|op| match &op.kind {
            OpKind::Call {
                callee: hir::Callee::External(name),
                ..
            } => Some(name.as_str()),
            _ => None,
        })
        .filter(|name| name.starts_with("nts_presence"))
        .collect();
    assert!(
        tested.is_empty(),
        "a required property is answered from the type: {tested:?}",
    );
}

/// A key only the run knows is looked up among the object's names, and a key the
/// source writes is not.
#[test]
fn only_a_computed_key_is_looked_up() {
    let questions = |program: &str, name: &str| {
        let lowered = lowered(program);
        func(&lowered, name)
            .values
            .iter()
            .filter(|op| matches!(op.kind, OpKind::KeyIndex { .. }))
            .count()
    };
    let program = "a-key-asked-of-an-object-at-run-time";
    assert!(questions(program, "literal") > 0);
    assert_eq!(questions(&format!("{program}-control"), "written"), 0);
}

/// Two sites that ask one question of `object`, which may be anything of the
/// program's, call one function: written out at each, the tests would grow with
/// the types times the questions.
#[test]
fn sites_that_ask_one_question_share_its_answer() {
    let lowered = lowered("a-key-asked-of-an-object-at-run-time");
    let mut asked: Vec<(&str, &str)> = Vec::new();
    for func in &lowered.program.funcs {
        for op in &func.values {
            if let OpKind::Call {
                callee: hir::Callee::Direct(name),
                ..
            } = &op.kind
                && name.starts_with("¢has")
            {
                asked.push((name, &func.name));
            }
        }
    }
    let answers = lowered
        .program
        .funcs
        .iter()
        .filter(|func| func.name.starts_with("¢has"))
        .count();
    assert!(
        answers > 0,
        "an object of several kinds is asked by a function"
    );
    assert!(
        answers < asked.len(),
        "{answers} functions for the sites {asked:?}"
    );
}

/// `"k" in value` where the value is `object` and nothing narrower.
///
/// The shape every duck-typing site is written in — `value !== null && typeof
/// value === "object" && "k" in value` — and 67 sites in `runtime/node`, the
/// most of any refusal there. The candidate set is every object type the
/// program has, which is the same closed-world argument the union arms get.
///
/// The `typeof` guard is what makes it sound: `"k" in 5` throws, and the value
/// has been proved an object by the *program* before the test runs. An
/// unguarded `unknown` is still refused, because the type says so.
#[test]
fn an_object_becomes_a_test_against_every_class_declaring_it() {
    let lowered = lowered("in-operator");
    // The helpers are not exported, so they are found among all functions
    // rather than by an export's name.
    let sets: Vec<usize> = lowered
        .program
        .funcs
        .iter()
        .filter(|func| func.name == "hasLabel" || func.name == "hasMessage")
        .flat_map(class_tests)
        .collect();
    assert_eq!(sets.len(), 2, "one class test in each helper: {sets:?}");
    assert!(
        sets.iter().all(|len| *len > 0),
        "and each names the types declaring its key: {sets:?}",
    );
}

/// The candidate set is every object *type*, not every class.
///
/// An object literal typed by an interface has a layout and no entry in the
/// hierarchy. Asking the hierarchy answered `false` for `"label" in { label:
/// "l" }` — 20 of 29 cases against node, from a fixture written to check
/// exactly this and nothing else.
#[test]
fn an_object_literals_type_is_a_candidate() {
    let lowered = lowered("in-operator");
    // `Labelled` is an interface: nothing constructs it with `new`, and the
    // only value of it in the program is a literal. So the class test in
    // `hasLabel` names a type the hierarchy does not have, and a set built from
    // the hierarchy would be empty.
    let sets: Vec<usize> = lowered
        .program
        .funcs
        .iter()
        .filter(|func| func.name == "hasLabel")
        .flat_map(class_tests)
        .collect();
    assert_eq!(sets.len(), 1, "one class test in `hasLabel`: {sets:?}");
    assert!(
        sets[0] > 0,
        "`label` is declared only by an interface and the literal that satisfies it, \
         neither of which is in the hierarchy -- a candidate set built from the \
         hierarchy is empty here, which is the wrong answer this test exists for: {sets:?}",
    );
    // More than one, and that is the type table rather than a mistake: a
    // structural type reaches the checker under several ids -- the interface's,
    // the literal's inferred type, the annotation's -- and every one of them
    // declares `label`. They resolve to the same layout, so the emitted test is
    // over descriptors and not over ids.
}

/// Narrowing to `{}` is declined.
///
/// The checker narrows `unknown` to the empty object type after `!== null`, and
/// unerasing to it is a claim that the value *is* one of those — about a type
/// no object belongs to. Unchecked and invisible on a lane with pointers; the
/// JVM says `ClassCastException: nts.gen.Messaged cannot be cast to
/// nts.gen.Type117`.
///
/// There is nothing to read through it either: it declares no member, so the
/// narrowing buys exactly nothing in exchange for the lie.
#[test]
fn an_unknown_is_not_narrowed_to_the_empty_object_type() {
    let lowered = lowered("in-operator");
    for name in ["hasLabel", "hasMessage"] {
        let Some(helper) = lowered.program.funcs.iter().find(|func| func.name == name) else {
            continue;
        };
        let unerased: Vec<&hir::HirType> = helper
            .values
            .iter()
            .filter(|op| matches!(op.kind, OpKind::Unerase { .. }))
            .map(|op| &op.ty)
            .collect();
        assert!(
            unerased.is_empty(),
            "`{name}` reads the tag rather than claiming a shape: {unerased:?}",
        );
    }
}

/// A key a natively represented type answers for is **answered**, by that
/// type's own test.
///
/// `object` includes an array, a `Map`, a `Set`, a `Promise` and a typed array,
/// and none of them has a layout to find a name on — so a set built from the
/// layouts answers `false` for them, and for their own property names
/// JavaScript answers `true`. This was a refusal by name for as long as that
/// was all the lowering could say.
///
/// What closed it is that none of these needs a layout: each is one descriptor
/// comparison the runtime already performs for `instanceof`. So the assertion
/// is on the **set** of predicates each key reaches, not merely that it reaches
/// one — a key wired to the wrong native compiles, runs, and answers `false`
/// for the type it should have named, which is what the refusal was avoiding.
#[test]
fn a_key_a_native_type_answers_for_reaches_that_type_s_test() {
    let lowered = lowered("in-on-an-object-a-native-answers-for");
    for (name, wanted) in [
        // A `Promise` and nothing else. 27 of the 50 sites in `runtime/node`.
        ("thenable", &["nts_is_promise"][..]),
        ("catchAndFinally", &["nts_is_promise"][..]),
        // One struct here and one descriptor, told apart by whether the entries
        // hold values — so both, and a `Set` answering as a `Map` would pass a
        // test that only asked for one of them.
        ("sized", &["nts_is_map", "nts_is_set"][..]),
        // A typed array is a view that is not a `DataView`, which is why the
        // second name is here: without it a `DataView` gains a `length`.
        (
            "lengthy",
            &["nts_is_array", "nts_is_data_view", "nts_value_is_view"][..],
        ),
        ("overABuffer", &["nts_value_is_view"][..]),
        // The one of the three an `ArrayBuffer` answers for too.
        ("byteLength", &["nts_is_buffer", "nts_value_is_view"][..]),
        // Deliberately empty: a function is its *tag*, and a call here would
        // mean the lowering had gone looking for a descriptor a closure has
        // no business carrying.
        ("functionNames", &[][..]),
        // The two controls, which must reach no native test at all — the class
        // path is what they cover and this change must not have touched it.
        ("declaredByAClass", &[][..]),
        ("declaredByNothing", &[][..]),
    ] {
        let mut called: Vec<&str> = func(&lowered, name)
            .values
            .iter()
            .filter_map(|op| match &op.kind {
                OpKind::Call {
                    callee: hir::Callee::External(name),
                    ..
                } => Some(name.as_str()),
                _ => None,
            })
            .filter(|name| name.starts_with("nts_is") || name.starts_with("nts_value_is"))
            .collect();
        called.sort_unstable();
        called.dedup();
        assert_eq!(called, wanted, "`{name}` reaches the wrong native tests");
    }
}

/// The function arm is a tag test, and the object beside it is not.
///
/// Separate from the set above because "no `nts_is_*` call" is also what a key
/// nothing answers for produces, and those two must not read alike: one has a
/// `TagOf` and the other has none.
#[test]
fn a_function_is_answered_by_its_tag_and_a_class_is_not() {
    let lowered = lowered("in-on-an-object-a-native-answers-for");
    let tags = |name: &str| {
        func(&lowered, name)
            .values
            .iter()
            .filter(|op| matches!(op.kind, OpKind::TagOf { .. }))
            .count()
    };
    // `name`, `call` and `bind`, asked of a closure and of an object: six sites.
    assert_eq!(tags("functionNames"), 6, "a function is its tag");
    assert_eq!(tags("declaredByAClass"), 0, "a class is a descriptor");
    assert_eq!(
        tags("declaredByNothing"),
        0,
        "and a name nothing has is neither"
    );
}

/// A dictionary answers from its table, so asking one records no optional
/// property of the program's other objects; asking one of those does.
#[test]
fn a_question_of_a_dictionary_records_no_presence() {
    let root = crate::scratch::ScratchDir::in_target("dictionary-question");
    let config = root.join("tsconfig.json");
    std::fs::write(
        &config,
        r#"{"compilerOptions":{"target":"ESNext","strict":true,"types":[]},"files":["main.ts"]}"#,
    )
    .unwrap();
    let presence = |receiver: &str| {
        std::fs::write(
            root.join("main.ts"),
            format!(
                "interface Options {{ a?: number; b?: number }}\n\
                 export function ask(k: string, n: number): boolean {{\n\
                 const table: Record<string, number> = {{ x: n }};\n\
                 const options: Options = n > 1 ? {{ a: n }} : {{ b: n }};\n\
                 return k in {receiver} || Object.hasOwn({receiver}, k) || options.a === table[k];\n\
                 }}\n"
            ),
        )
        .unwrap();
        let snapshot = Frontend::new(env!("CARGO_MANIFEST_DIR"))
            .with_checkers(std::num::NonZeroU16::MIN)
            .snapshot(&config)
            .expect("snapshot should succeed");
        let lowered = hir::lower::lower(&snapshot);
        assert!(lowered.diagnostics.is_empty(), "{:?}", lowered.diagnostics);
        lowered
            .program
            .funcs
            .iter()
            .flat_map(|func| &func.values)
            .filter(|op| {
                matches!(&op.kind, OpKind::Call { callee: hir::Callee::External(name), .. }
                    if name.starts_with("nts_presence"))
            })
            .count()
    };
    assert_eq!(presence("table"), 0);
    assert!(presence("options") > 0);
}
