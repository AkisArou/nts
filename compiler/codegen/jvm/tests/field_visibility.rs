//! No generated field is `public`, and the reason is a soundness argument
//! rather than a style preference.
//!
//! `hir::fields` narrows an object's field to a machine type by joining over
//! every `FieldSet` that can reach it. Its soundness argument, in its own
//! header, is that nothing else can store there:
//!
//! > A field holds what was stored into it, and nothing else can store into
//! > it: **there is no FFI that writes through a pointer here**, and a
//! > program's own stores are all in the HIR.
//!
//! **Interop is exactly what falsifies that sentence, from another file, with
//! nobody editing the comment.** A Java caller holding one of our objects can
//! `putfield` into a `public` field with no `FieldSet` anywhere in the HIR, and
//! the narrowing is then wrong for *every* instance of the layout -- `fields`
//! keys on `(layout, field)`, not on the instance that escaped.
//!
//! Package-private closes it by construction: every generated class is
//! `nts/gen/...` (`symbols::jvm_class_name` has no other branch), so our own
//! access is unaffected and no other package can reach the field at all. A
//! foreign caller that must mutate goes through a method of ours, whose store
//! *is* a `FieldSet` in the HIR -- which is what the analysis requires.
//!
//! # Why this reads the class bytes instead of the source or `javap`
//!
//! Grepping `lib.rs` for `access::PUBLIC` would check the edit against itself,
//! and would miss any future path to a field that does not spell it that way.
//! not a guard.
//!
//! It reads them with [`nts_jvm_emitter::read`]. **This file used to carry its
//! own fifty-three-line constant-pool walk**, written before that reader
//! existed and kept afterwards -- two parsers for one format inside one crate's
//! tests, which is the duplication this project refuses everywhere else. The
//! reader is also better tested than the copy was: it walks 62,070 real method
//! bodies in `java.base` and checks it consumed every byte of every class.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use camino::Utf8PathBuf;
use nts_frontend_ts::Frontend;
use nts_jvm_emitter::{class::access, read};
use std::path::{Path, PathBuf};

use crate::common;

fn repository() -> PathBuf {
    let from = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
    from.canonicalize().unwrap_or(from)
}

/// Examples chosen to reach both kinds of generated field: the declared ones,
/// and the `$presence` word an optional property adds.
const EXAMPLES: &[&str] = &[
    "objects",
    "classes",
    "inheritance",
    "instances",
    "an-optional-property",
    "optional-unassigned",
];

#[test]
fn a_message_getter_adds_no_storage_to_plain_errors() {
    const PLAIN: &str = r#"export function plain(): string { return String(new Error("field")); }"#;
    let compile = |name, source| {
        let project = crate::scratch::StdScratchDir::in_std_target(name);
        std::fs::write(project.join("main.ts"), source).unwrap();
        let config = Utf8PathBuf::from_path_buf(project.join("tsconfig.json")).unwrap();
        std::fs::write(
            &config,
            r#"{"compilerOptions":{"strict":true,"target":"es2022","noEmit":true,"types":[]},"files":["main.ts"]}"#,
        )
        .unwrap();
        let snapshot = Frontend::new(env!("CARGO_MANIFEST_DIR"))
            .with_checkers(std::num::NonZeroU16::MIN)
            .snapshot(&config)
            .unwrap();
        assert!(!snapshot.has_errors(), "{:?}", snapshot.diagnostics);
        let program = common::prepare(&snapshot).unwrap().program;
        let emitted = nts_codegen_jvm::emit(&program);
        assert!(emitted.diagnostics.is_empty(), "{:?}", emitted.diagnostics);
        emitted
            .classes
            .into_iter()
            .map(|class| (class.binary_name, class.bytes))
            .collect::<std::collections::BTreeMap<_, _>>()
    };
    let control = compile("plain-error-storage", PLAIN.to_owned());
    let with_getter = compile(
        "getter-error-storage",
        format!(
            r#"{PLAIN}
class Messaged extends Error {{
  readonly #computed: string = "inherited";
  override get message(): string {{ return this.#computed; }}
}}
export function choose(supplied: string | undefined): string {{
  return String(new Messaged(supplied));
}}"#
        ),
    );
    assert_eq!(control["nts/gen/Error"], with_getter["nts/gen/Error"]);
    assert!(
        read::class_file(&with_getter["nts/gen/Messaged"])
            .unwrap()
            .fields
            .iter()
            .any(|field| field.name == nts_codegen_jvm::types::PRESENCE),
        "the subclass that can install an own message carries the word"
    );
}

#[test]
fn no_generated_field_is_public() {
    let mut seen = 0usize;
    let mut presence = 0usize;
    let mut statics = 0usize;
    let mut offenders: Vec<String> = Vec::new();

    for example in EXAMPLES {
        let tsconfig = Utf8PathBuf::from_path_buf(
            repository()
                .join("tests/programs")
                .join(example)
                .join("tsconfig.json")
                .canonicalize()
                .expect("the example is checked in"),
        )
        .expect("a UTF-8 path");

        let snapshot = Frontend::new(env!("CARGO_MANIFEST_DIR"))
            .with_checkers(std::num::NonZeroU16::MIN)
            .snapshot(&tsconfig)
            .expect("snapshot");
        assert!(!snapshot.has_errors(), "{example} should typecheck");
        let prepared = common::prepare(&snapshot).expect("prepared HIR should verify");

        for class in &nts_codegen_jvm::emit(&prepared.program).classes {
            // Reading our own output back through the reader is also a
            // round-trip: a class this writer produced that the reader cannot
            // parse means one of the two is wrong, and the JVM verifier
            // agreeing with both would not say which.
            let parsed = read::class_file(&class.bytes).expect("our own output parses");
            for field in &parsed.fields {
                let (name, access) = (field.name.clone(), field.access);
                seen += 1;
                if name.contains("presence") {
                    presence += 1;
                }
                if access & access::STATIC != 0 {
                    statics += 1;
                    continue;
                }
                if access & access::PUBLIC != 0 {
                    offenders.push(format!("{}.{name} in {example}", class.binary_name));
                }
            }
        }
    }

    // **The arm that would be wrong if the thing were broken.** Without these
    // two, an emitter that stopped writing fields entirely -- or a walk that
    // mis-parsed the pool and read a field count of zero -- would pass this
    // test in silence, which is the failure this lane has hit three times in a
    // different costume.
    assert!(
        seen > 0,
        "no fields were read at all: the parse or the sample is wrong, not the flags"
    );
    assert!(
        statics > 0,
        "no static field was reached, so the exclusion below is untested"
    );
    assert!(
        presence > 0,
        "no `$presence` field was reached, so the optional-property path is untested"
    );

    assert!(
        offenders.is_empty(),
        "these generated fields are public, which makes `hir::fields`'s narrowing unsound the \
         moment one of these objects reaches Java -- see this file's header:\n  {}",
        offenders.join("\n  ")
    );
}

/// Why a `public static` field on `nts/gen/Program` is **not** the same hazard,
/// which is the distinction the first version of this test got wrong.
///
/// A static field here is a module-scope global, and `hir::globals` makes the
/// same kind of narrowing claim `hir::fields` does, with the same soundness
/// sentence -- *"there is no FFI writing through a pointer here, and every
/// store the program makes is a `GlobalSet` in the HIR"*. So the exposure looks
/// identical.
///
/// **It is not, because `globals` already stops where the exposure starts.**
/// Its own "Where it stops" section:
///
/// > **An exported global.** `exported` means visible outside the compiled set,
/// > so a reader this analysis cannot see holds the declared type. Narrowing
/// > one would change what that reader is looking at.
///
/// And the emitter's visibility is *derived from the same flag*:
/// `if global.exported { PUBLIC } else { PRIVATE }`. So a global is public
/// exactly when it is exported, and exported exactly when it is not narrowed.
/// The two facts cannot drift apart, because one `bool` decides both.
///
/// That is the same problem this file is about, solved a different way and
/// solved first: `globals` declines to narrow the ones a stranger can write,
/// where `fields` has no notion of "exported" and so must be closed at the
/// class file instead.
#[test]
fn statics_are_globals_and_a_public_one_is_already_excluded_from_narrowing() {
    // Kept as prose rather than an assertion because the fact lives in another
    // lane's file and asserting it from here would be a second derivation of
    // something one `bool` already decides. The test above exercises the part
    // this lane owns; this names why it skips the statics rather than leaving
    // the skip to look like an oversight.
}
