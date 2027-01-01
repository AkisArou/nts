#[test]
fn runtime_casts_require_external_callee_identity() {
    use nts_core::hir::{Callee, native};
    let native = |name: &str| {
        Callee::Native(std::sync::Arc::new(native::Function {
            name: name.to_owned(),
            thunk: None,
            convention: native::Convention::C,
            parameters: Vec::new(),
            result: native::Type::Void,
            retention: Vec::new(),
            variadic: None,
            declared_at: None,
            roles: Vec::new(),
            returns_string: None,
            returns_array: None,
            returns_dictionary: None,
            returns_set: None,
            send: None,
            returns_owned: false,
            consumes: Vec::new(),
            frameworks: Vec::new(),
            libraries: Vec::new(),
            defaults: Vec::new(),
            result_as: None,
            result_as_number: false,
            vtable: None,
            hresult: false,
        }))
    };
    for &(name, at) in super::ERASES_CLASS {
        assert!(super::erases_class(&Callee::External(name.into()), at));
        for callee in [
            Callee::Direct(name.into()),
            Callee::Virtual {
                declared: name.into(),
                slot: 0,
            },
            native(name),
            Callee::Closure { slot: 0 },
        ] {
            assert!(!super::erases_class(&callee, at));
        }
    }
    for name in [
        "nts_promise_reference",
        "nts_environment_platform",
        "nts_region_detach",
    ] {
        assert!(super::erases_result(&Callee::External(name.into())));
        for callee in [Callee::Direct(name.into()), native(name)] {
            assert!(!super::erases_result(&callee));
        }
    }
}

/// `erasable` and `erased_tag` are one decision written twice, and they
/// have disagreed six times.
///
/// Each time the same way: a `ManagedType` variant is added, taught to the
/// backend that has to spell it, and not to the predicate that decides
/// whether it may be boxed into an `unknown`. `Symbol` was the fourth,
/// `AnyView` the fifth, and `DataView` and `Date` together the sixth --
/// that one found by the JVM lane failing to exercise `instanceof DataView`
/// end to end, and by the C lane refusing the identical program, which is
/// what said the gap was upstream of either backend.
///
/// The comments on both lists already say some version of "a test is worth
/// nothing if the value cannot get into the thing being tested". Writing it
/// a seventh time is not the fix. This is.
/// Every `ManagedType` variant, in a list that cannot go stale.
///
/// The seventh drift was `Table`, and it is the one that says why the test
/// below was not enough on its own. The list of variants was written by
/// hand, so a variant nobody added was a variant nobody checked: the test
/// passed, green, for the single case it existed to catch. **An instrument
/// that enumerates its own inputs by hand can only fail for a variant it
/// already knows about, which is the one thing it never needs to.**
///
/// Three edits are now required to add a `ManagedType`, and each fails
/// loudly until all three are done. `position` is exhaustive with no
/// catch-all, so a new variant does not compile. `COUNT` sits beside it, so
/// an arm added without bumping it fails here. And the samples must occupy
/// `0..COUNT` exactly, so a bumped count with no sample fails here too --
/// which matters because an arm that no sample reaches never runs, and a
/// match arm is not evidence that anything was tested.
fn every_managed_variant() -> Vec<ManagedType> {
    use nts_semantic_schema::schema::TypeId;
    const COUNT: usize = 18;
    fn position(kind: &ManagedType) -> usize {
        match kind {
            ManagedType::String => 0,
            ManagedType::Object(_) => 1,
            ManagedType::Array(_) => 2,
            ManagedType::Promise(_) => 3,
            ManagedType::Map(_, _) => 4,
            ManagedType::Table(_, _) => 5,
            ManagedType::Set(_) => 6,
            ManagedType::Date => 7,
            ManagedType::Buffer => 8,
            ManagedType::View(_) => 9,
            ManagedType::AnyView => 10,
            ManagedType::DataView => 11,
            ManagedType::Symbol => 12,
            ManagedType::Template => 13,
            ManagedType::BoxedBigInt => 14,
            ManagedType::Region => 15,
            ManagedType::RegExp => 16,
            ManagedType::Identity => 17,
        }
    }
    let number = || Box::new(HirType::NUMBER);
    let samples = vec![
        ManagedType::String,
        ManagedType::Object(TypeId(1)),
        ManagedType::Array(number()),
        ManagedType::Promise(number()),
        ManagedType::Map(number(), number()),
        ManagedType::Table(number(), number()),
        ManagedType::Set(number()),
        ManagedType::Date,
        ManagedType::RegExp,
        ManagedType::Buffer,
        ManagedType::View(Box::new(HirType::Int {
            bits: 8,
            signed: false,
        })),
        ManagedType::AnyView,
        ManagedType::DataView,
        ManagedType::Symbol,
        ManagedType::Template,
        ManagedType::BoxedBigInt,
        ManagedType::Region,
        ManagedType::Identity,
    ];
    let mut covered: Vec<usize> = samples.iter().map(position).collect();
    covered.sort_unstable();
    covered.dedup();
    assert_eq!(
        covered,
        (0..COUNT).collect::<Vec<_>>(),
        "the samples do not cover every `ManagedType` variant exactly once; a \
         variant with a `position` arm and no sample is a variant this file \
         claims to check and does not",
    );
    samples
}

/// And for a handle of each family, which both lists answer from
/// `tags::erased_handle_tag`: a family with a place in the block is
/// tagged, and a C pointer nothing counts never is, nor a host family,
/// whose pair only its binding names.
#[test]
fn the_two_erasure_lists_agree_about_handles() {
    use nts_core::hir::native::{Family, Handle, Pointee};
    let host = Family::Host(nts_core::hir::native::HostFamily::of(
        "host_retain",
        "host_release",
    ));
    for family in [Family::C, Family::Objc, Family::GObject, Family::Com, host] {
        let ty = HirType::NativePointer(Pointee::Opaque(Handle {
            tag: "_Thing".to_owned(),
            ancestors: Vec::new(),
            family,
            interface: false,
            spelling: nts_core::hir::native::Spelling::Tag,
        }));
        assert_eq!(
            nts_core::hir::lower::erasable(&ty),
            erased_tag(&ty).is_some(),
            "`erasable` and `erased_tag` disagree about a {family:?} handle"
        );
        assert_eq!(
            erased_tag(&ty).is_some(),
            !matches!(family, Family::C),
            "{family:?}"
        );
    }
}

#[test]
fn the_two_erasure_lists_agree() {
    for kind in every_managed_variant() {
        let ty = HirType::Managed(kind);
        assert_eq!(
            nts_core::hir::lower::erasable(&ty),
            erased_tag(&ty).is_some(),
            "`erasable` and `erased_tag` disagree about {ty:?}; one of the two \
             lists has learned a variant the other has not, which is how \
             `Symbol`, `AnyView`, `DataView` and `Date` were each missed",
        );
    }
}

use super::layouts::a_closure_with_nothing_to_call;
use super::literals::emit_literals;
use super::memory::{array_element_kind, start_frame_object};
use super::operators::{binary_text, erased_tag};
use super::types::c_type;
use super::*;
use nts_core::hir::native::NativeAbi;
use nts_core::hir::{BinOp, Callee, Program};
use nts_semantic_schema::JsText;

#[test]
fn literals_are_constant_and_index_the_static_string_hash_table() {
    use nts_diagnostics::{Location, SourceId, Span};
    let origin = Origin::source(Location {
        file: SourceId(0),
        span: Span::new(0, 1),
    });
    let mut texts: Vec<JsText> = [
        "",
        "ascii",
        "caf\u{e9}",
        "\u{4e16}\u{754c}",
        "\u{1f600}",
        "a\0b",
    ]
    .into_iter()
    .map(JsText::from)
    .collect();
    texts.push(JsText::from_utf16(vec![0xd800, 0, 0xdc00]));
    // Pool indices with gaps, as a program that keeps only some literals
    // has: a literal's table word is its place in the emitted list, after
    // the runtime's own static strings.
    let pooled: Vec<(usize, JsText)> = texts
        .iter()
        .cloned()
        .enumerate()
        .map(|(at, text)| (at * 3 + 1, text))
        .collect();
    let mut writer = CodeWriter::new();
    emit_literals(&mut writer, &origin, &pooled, (Product::Program, false));
    let first = nts_core::hir::layout::RUNTIME_STATIC_STRINGS as usize;
    for (at, (index, text)) in pooled.iter().enumerate() {
        let slot = first + at;
        let units: Vec<u16> = text.encode_utf16().collect();
        let width = if units.iter().any(|&unit| unit > 255) {
            "NTS_TWO_BYTE | "
        } else {
            ""
        };
        let facts = nts_core::hir::layout::string_literal_flags(&units);
        let line = writer
            .text()
            .lines()
            .find(|line| line.contains(&format!("__nts_str_{index} =")))
            .expect("literal emitted");
        // Constant data whose flags say nothing of a hash, and whose hash
        // word holds its index into the static-string hash table.
        assert!(line.starts_with("static const struct {"), "{line}");
        assert!(
            line.contains(&format!("NTS_IMMORTAL, {width}{facts}u, {}", units.len())),
            "{line}"
        );
        assert!(
            line.contains(&format!("}}, __nts_str_{index}.__nts_data, {slot}u, {{")),
            "{line}"
        );
        // The unit after the text, which C borrows read as a terminator.
        assert!(
            line.contains(&format!("__nts_data[{}];", units.len() + 1))
                && line.ends_with(" 0 } };"),
            "{line}"
        );
    }
    // The runtime's words and one per literal, which the program's start
    // installs after it has the process key.
    let count = first + pooled.len();
    let text = writer.text();
    assert!(
        text.contains(&format!("static uint32_t __nts_static_hashes[{count}];")),
        "{text}"
    );
    assert!(
        text.contains(&format!(
            "__attribute__((constructor(103), cold, noinline)) static void __nts_product_start(void) {{ nts_program_start(__nts_static_hashes, {count}u); }}"
        )),
        "{text}"
    );
}

/// A program without literals lists no start, whatever it calls: it keeps
/// the runtime's own table, whose constructor draws the key before any of
/// its code runs, and one that calls nothing of the runtime links without
/// it.
#[test]
fn a_program_without_literals_lists_no_start() {
    use nts_diagnostics::{Location, SourceId, Span};

    let origin = Origin::source(Location {
        file: SourceId(0),
        span: Span::new(0, 1),
    });
    for uses_runtime_helper in [false, true] {
        let mut writer = CodeWriter::new();
        emit_literals(
            &mut writer,
            &origin,
            &[],
            (Product::Program, uses_runtime_helper),
        );
        let text = writer.text();
        assert!(!text.contains("__nts_static_hashes"), "{text}");
        assert!(!text.contains("nts_program_start"), "{text}");
        assert!(!text.contains("nts_product_state"), "{text}");
    }
}

/// A library's start and its exports' entry follow what it calls and
/// what it holds (`Product::starts`, `Product::enters`): a library that
/// calls a runtime helper enters every export through the start, with an
/// acquire load of the runtime's product state; one with literals has a start
/// that installs their table; one with neither names nothing of the
/// runtime, so it links without it. The start is a plain call: the
/// runtime runs it once however many threads enter at once.
#[test]
fn a_librarys_start_follows_its_literals_and_its_runtime_calls() {
    use nts_diagnostics::{Location, SourceId, Span};

    let origin = Origin::source(Location {
        file: SourceId(0),
        span: Span::new(0, 1),
    });
    let emitted = |literals: &[(usize, JsText)], uses_runtime_helper: bool| {
        let mut writer = CodeWriter::new();
        emit_literals(
            &mut writer,
            &origin,
            literals,
            (Product::Library, uses_runtime_helper),
        );
        writer.text().to_owned()
    };
    let start = |text: &str| {
        text.lines()
            .find(|line| line.contains("static void __nts_product_start(void)"))
            .map(str::to_owned)
    };
    let entry = "static inline void __nts_product_entry(void) { \
                 if (__builtin_expect(__atomic_load_n(&nts_product_state, __ATOMIC_ACQUIRE) != 2u, 0)) \
                 __nts_product_start(); }";
    let first = nts_core::hir::layout::RUNTIME_STATIC_STRINGS;
    let with_table = format!(
        "__attribute__((constructor(103), cold, noinline)) static void __nts_product_start(void) {{ \
         nts_program_start(__nts_static_hashes, {}u); }}",
        first + 1
    );
    let literal = [(0, JsText::from("a"))];

    let both = emitted(&literal, true);
    assert_eq!(start(&both).as_deref(), Some(with_table.as_str()), "{both}");
    assert!(both.contains(entry), "{both}");

    let helper_only = emitted(&[], true);
    assert_eq!(
        start(&helper_only).as_deref(),
        Some(
            "__attribute__((constructor(103), cold, noinline)) static void __nts_product_start(void) { \
             nts_program_start(NULL, 0u); }"
        ),
        "{helper_only}"
    );
    assert!(helper_only.contains(entry), "{helper_only}");

    // Its literals' table is installed by the start, but an export that
    // calls no helper hashes nothing, so it enters directly.
    let literals_only = emitted(&literal, false);
    assert_eq!(
        start(&literals_only).as_deref(),
        Some(with_table.as_str()),
        "{literals_only}"
    );
    assert!(
        !literals_only.contains("__nts_product_entry"),
        "{literals_only}"
    );

    let neither = emitted(&[], false);
    assert!(!neither.contains("nts_program_start"), "{neither}");
    assert!(!neither.contains("nts_product_state"), "{neither}");
    assert!(!neither.contains("__nts_product_"), "{neither}");
}

#[test]
fn frame_objects_initialize_scalar_and_boolean_fields() {
    use nts_core::hir::{Field, Layout};
    use nts_diagnostics::{Location, SourceId, Span};

    let origin = Origin::source(Location {
        file: SourceId(0),
        span: Span::new(0, 1),
    });
    let layout = Layout {
        name: "Cell0".to_owned(),
        types: Vec::new(),
        fields: [
            (
                "value",
                HirType::Int {
                    bits: 32,
                    signed: true,
                },
            ),
            ("ready", HirType::Bool),
        ]
        .into_iter()
        .map(|(name, ty)| Field {
            name: name.to_owned().into(),
            ty,
            written: None,
            declared_by: None,
            readonly: false,
        })
        .collect(),
        methods: std::collections::BTreeMap::new(),
        interfaces: Vec::new(),
        base: None,
    };
    let mut writer = CodeWriter::new();
    start_frame_object(&mut writer, &origin, "cell", "nts_desc_Cell0", &layout);
    let text = writer.text();
    // Neither member is counted: limiting initialization to references
    // left both the value and the readiness guard as stack garbage.
    for at in 0..layout.fields.len() {
        let member = object_field_name(&layout, at);
        assert!(
            text.contains(&format!("cell_frame.{member} = 0;")),
            "{text}"
        );
    }
}

/// Every scalar an array can hold has a kind, so that "unknown" keeps
/// meaning "untaught runtime" and never "untaught emitter".
///
/// `nts_array_element` reads a slot by consulting the descriptor, and it
/// refuses when the descriptor does not say what the slot holds. That
/// refusal is correct for a hand-written descriptor from before the field
/// existed -- `runtime/node` has three -- and it is wrong, and silent, for
/// an element type this backend can spell perfectly well and forgot to
/// list. The two look identical from the outside: an abort naming an array.
///
/// So the emitter is not allowed to produce `NTS_ARRAY_UNKNOWN` at all.
/// Anything `c_type` can spell for a scalar has to have an answer here, and
/// adding a spelling without adding its kind fails this rather than
/// deferring to a run that may never happen.
#[test]
fn every_element_type_this_backend_can_spell_has_a_kind() {
    let origin = Origin::source(nts_diagnostics::Location {
        file: nts_diagnostics::SourceId(0),
        span: nts_diagnostics::Span::new(0, 1),
    });
    let scalars = [
        HirType::Bool,
        HirType::BigInt,
        HirType::Erased,
        HirType::Float { bits: 32 },
        HirType::Float { bits: 64 },
        HirType::Int {
            bits: 8,
            signed: true,
        },
        HirType::Int {
            bits: 8,
            signed: false,
        },
        HirType::Int {
            bits: 16,
            signed: true,
        },
        HirType::Int {
            bits: 16,
            signed: false,
        },
        HirType::Int {
            bits: 32,
            signed: true,
        },
        HirType::Int {
            bits: 32,
            signed: false,
        },
        HirType::Int {
            bits: 64,
            signed: true,
        },
        HirType::Int {
            bits: 64,
            signed: false,
        },
    ];
    for ty in scalars {
        let Ok(spelling) = c_type(&ty, &origin) else {
            panic!("`c_type` refused {ty:?}, which an array can hold");
        };
        assert_ne!(
            array_element_kind(spelling),
            "NTS_ARRAY_UNKNOWN",
            "`array_element_kind` has no answer for `{spelling}` ({ty:?}), so an \
             array of it would emit a descriptor that says nothing and abort on \
             the first dynamic read -- indistinguishable from a runtime that \
             predates the field",
        );
    }
}

/// The width the ambiguity is actually at.
///
/// `size` and `references` were what a reader had before this field, and
/// they do separate most element types. They do not separate these two, and
/// these two are not exotic: `double` is what every `number[]` starts as,
/// and `int64_t` is what element narrowing picks for one that leaves the
/// `i32` range and stays inside the safe integers.
#[test]
fn eight_bytes_is_two_element_types_and_they_differ_only_here() {
    assert_eq!(array_element_kind("double"), "NTS_ARRAY_FLOAT");
    assert_eq!(array_element_kind("int64_t"), "NTS_ARRAY_INT");
    assert_eq!(
        std::mem::size_of::<f64>(),
        std::mem::size_of::<i64>(),
        "if these ever differ, the field is answering a question nobody asks",
    );
}

/// The runtime header's string limit, where a build passes none, is the
/// compiler's only default: a program built by default and the runtime
/// compiled by default agree on it.
#[test]
fn the_runtime_header_falls_back_to_the_compilers_string_limit() {
    let fallback = RUNTIME_HEADER
        .lines()
        .skip_while(|line| *line != "#ifndef NTS_STRING_LIMIT")
        .nth(1)
        .and_then(|line| line.strip_prefix("#define NTS_STRING_LIMIT "))
        .expect("nts_runtime.h falls back to a string limit");
    assert_eq!(
        fallback.parse::<u32>(),
        Ok(nts_core::hir::string_limit::MAX_STRING_LENGTH)
    );
}

/// The LLVM backend writes an array's element kind as the number the
/// runtime `#define`s, from `nts_codegen_common::counting::array_element`;
/// this backend writes it by name from the element's C type. Two
/// derivations of one fact, held together here, and both held to the
/// runtime header's own numbering.
#[test]
fn both_backends_answer_an_array_element_alike() {
    let defined = |name: &str| -> u32 {
        let line = RUNTIME_HEADER
            .lines()
            .find(|line| line.starts_with(&format!("#define {name} ")))
            .unwrap_or_else(|| panic!("{name} is not defined in nts_runtime.h"));
        line.rsplit(' ')
            .next()
            .and_then(|value| value.trim_end_matches('u').parse().ok())
            .unwrap_or_else(|| panic!("{name} is not defined as a number: {line}"))
    };
    let origin = Origin::source(nts_diagnostics::Location {
        file: nts_diagnostics::SourceId(0),
        span: nts_diagnostics::Span { start: 0, end: 0 },
    });
    let mut scalars = vec![
        HirType::Bool,
        HirType::BigInt,
        HirType::Erased,
        HirType::Float { bits: 64 },
        HirType::Float { bits: 32 },
    ];
    for bits in [8, 16, 32, 64] {
        scalars.push(HirType::Int { bits, signed: true });
        scalars.push(HirType::Int {
            bits,
            signed: false,
        });
    }
    for ty in scalars {
        let spelling = c_type(&ty, &origin).unwrap_or_else(|_| panic!("{ty:?} has no C spelling"));
        let by_name = array_element_kind(spelling);
        assert_eq!(
            defined(by_name),
            nts_codegen_common::counting::array_element(&ty),
            "{ty:?}: C says {by_name}, LLVM says {}",
            nts_codegen_common::counting::array_element(&ty)
        );
    }
}

#[test]
fn a_c_keyword_is_not_a_usable_function_name() {
    // `function double()` is ordinary TypeScript.
    assert_eq!(c_identifier("double"), "double_");
    assert_eq!(c_identifier("int"), "int_");
    assert_eq!(c_identifier("switch"), "switch_");
    // `main` is not a keyword, but a second definition of it does not link.
    assert_eq!(c_identifier("main"), "main_");
}

#[test]
fn a_name_this_backend_generates_is_also_reserved() {
    // A function called `v0` would shadow the first parameter of every
    // function that calls it.
    assert_eq!(c_identifier("v0"), "v0_");
    assert_eq!(c_identifier("t12"), "t12_");
    assert_eq!(c_identifier("b3"), "b3_");
    // Only the exact generated shape. These are ordinary names.
    assert_eq!(c_identifier("v"), "v");
    assert_eq!(c_identifier("value0"), "value0");
    assert_eq!(c_identifier("b3x"), "b3x");
}

#[test]
fn a_leading_underscore_is_reserved_to_the_implementation() {
    assert_eq!(c_identifier("_internal"), "_internal_");
}

/// Integer `+`, `-` and `*` are emitted as wrapping arithmetic.
///
/// Pinned on the emitted *text* rather than on an answer, and that is the
/// point. Signed overflow is undefined in C, so a program that relies on it
/// may give the right answer on Tuesday: three examples written to catch
/// this agreed with node even with the fix reverted, because clang chose to
/// wrap anyway at those shapes. A differential cannot hold a rule about
/// undefined behaviour -- it can only notice the days the optimizer took
/// the other branch.
///
/// The rule it *can* hold is that the emitted C never asks. So this reads
/// the text.
#[test]
fn integer_arithmetic_is_emitted_wrapping() {
    use nts_core::hir::Op;
    use nts_diagnostics::{Location, SourceId, Span};
    use nts_semantic_schema::Origin;

    let i32_ty = HirType::Int {
        bits: 32,
        signed: true,
    };
    let origin = Origin::source(Location {
        file: SourceId(0),
        span: Span::new(0, 1),
    });
    let value = |ty: HirType| Op {
        kind: OpKind::ConstFloat(0.0),
        ty,
        origin: origin.clone(),
    };
    let func = Func {
        name: "probe".to_owned(),
        params: Vec::new(),
        return_type: i32_ty.clone(),
        values: vec![value(i32_ty.clone()), value(i32_ty.clone())],
        blocks: Vec::new(),
        origin: origin.clone(),
        exported: false,
        raises: false,
        initializes_receiver: false,
        async_result: None,
        frame: None,
        abstract_declaration: false,
        obligations: Vec::new(),
        exact: nts_core::hir::ExactArithmetic::default(),
        written_return: None,
        result_absent: nts_core::hir::Absent::Impossible,
        validation: None,
        written_return_elements: Vec::new(),
    };
    let op = value(i32_ty);
    for (bin, operator) in [(BinOp::Add, "+"), (BinOp::Sub, "-"), (BinOp::Mul, "*")] {
        let text = binary_text(&func, &op, "out", bin, ValueId(0), ValueId(1), (false, 0));
        assert_eq!(
            text,
            format!(
                "{{ uint32_t __nts_wrapped = (uint32_t)__nts_v0 {operator} (uint32_t)__nts_v1; memcpy(&out, &__nts_wrapped, sizeof(out)); }}"
            ),
            "`{operator}` on two int32 must wrap rather than invite the optimizer",
        );
    }
}

/// A function this backend refuses takes its callers with it.
///
/// The failure this guards is the one node's `punycode` had: `error(type):
/// never` was refused at emit time, its body was dropped, a diagnostic was
/// pushed -- and its eight call sites were emitted anyway, into a
/// translation unit that called a symbol nothing defines. `clang` was the
/// only thing that noticed, and only because C wants a definition at link
/// time.
///
/// Transitive, which is the half a single pass would miss: `caller` goes
/// because it calls `refused`, and `outer` goes because it calls `caller`.
#[test]
fn a_function_this_backend_refuses_takes_its_callers_with_it() {
    use nts_core::hir::{Block, Op, Terminator};
    use nts_diagnostics::{Location, SourceId, Span};
    use nts_semantic_schema::Origin;

    let origin = Origin::source(Location {
        file: SourceId(0),
        span: Span::new(0, 1),
    });
    let func = |name: &str, values: Vec<Op>| Func {
        name: name.to_owned(),
        params: Vec::new(),
        return_type: HirType::Void,
        blocks: vec![Block {
            params: Vec::new(),
            ops: (0..values.len())
                .map(|at| ValueId(u32::try_from(at).unwrap_or(0)))
                .collect(),
            terminator: Terminator::Return(None),
        }],
        values,
        origin: origin.clone(),
        exported: true,
        raises: false,
        initializes_receiver: false,
        async_result: None,
        frame: None,
        abstract_declaration: false,
        obligations: Vec::new(),
        exact: nts_core::hir::ExactArithmetic::default(),
        written_return: None,
        result_absent: nts_core::hir::Absent::Impossible,
        validation: None,
        written_return_elements: Vec::new(),
    };
    let calling = |name: &str| Op {
        kind: OpKind::Call {
            callee: Callee::Direct(name.to_owned()),
            args: Vec::new(),
            frame: None,
        },
        ty: HirType::Void,
        origin: origin.clone(),
    };
    // A value of type `never` is what this backend refuses, and it is the
    // shape `punycode` reached it by.
    let never = Op {
        kind: OpKind::ConstFloat(0.0),
        ty: HirType::Never,
        origin: origin.clone(),
    };

    let program = Program {
        funcs: vec![
            func("refused", vec![never]),
            func("caller", vec![calling("refused")]),
            func("outer", vec![calling("caller")]),
            func("unrelated", vec![]),
        ],
        public_api: ["refused", "caller", "outer", "unrelated"]
            .into_iter()
            .map(|name| (name.to_owned(), name.to_owned()))
            .collect(),
        ..Program::default()
    };
    let emitted = emit(&program, NativeAbi::LP64);
    let text = emitted.writer.text();

    for gone in ["refused", "caller", "outer"] {
        assert!(!emitted.header.contains(&format!("{gone}(")));
        assert!(
            !text.contains(&format!("{gone}(")),
            "`{gone}` is still called or defined in:\n{text}",
        );
    }
    assert!(
        text.contains("unrelated("),
        "a function that calls nothing refused must survive:\n{text}",
    );
    assert!(emitted.header.contains("unrelated(void);"));

    let codes: Vec<&str> = emitted
        .diagnostics
        .iter()
        .map(|diagnostic| diagnostic.code.as_str())
        .collect();
    assert_eq!(
        codes,
        ["NTS2002", "NTS2009", "NTS2009"],
        "one refusal and one report per caller it orphaned",
    );
}

/// A value whose type has no layout is an opaque pointer, and only that.
///
/// It is taken, counted and handed on, which needs no struct: `takes` is
/// emitted, and its header entry agrees with its definition. `reads` differs
/// in the one operation that does need one, and is refused by the type's name.
#[test]
fn a_value_of_a_type_with_no_layout_is_a_pointer_nothing_reads_through() {
    use nts_core::hir::{Block, Op, Param, Terminator};
    use nts_diagnostics::{Location, SourceId, Span};
    use nts_semantic_schema::{Origin, TypeId};

    let origin = Origin::source(Location {
        file: SourceId(0),
        span: Span::new(0, 1),
    });
    let ty = HirType::Managed(ManagedType::Object(TypeId(31)));
    let op = |kind, ty: &HirType| Op {
        kind,
        ty: ty.clone(),
        origin: origin.clone(),
    };
    let func = |name: &str, last: Op, returned: u32| Func {
        name: name.to_owned(),
        params: vec![Param {
            name: "one".to_owned(),
            ty: ty.clone(),
            origin: origin.clone(),
            shape: nts_core::hir::ParamShape::Ordinary,
            known: nts_core::hir::facts::Facts::TOP,
            written: None,
        }],
        return_type: if returned == 0 {
            ty.clone()
        } else {
            last.ty.clone()
        },
        blocks: vec![Block {
            params: Vec::new(),
            ops: (0..3).map(ValueId).collect(),
            terminator: Terminator::Return(Some(ValueId(returned))),
        }],
        values: vec![
            op(OpKind::Param(0), &ty),
            op(OpKind::Retain(ValueId(0)), &HirType::Void),
            last,
        ],
        origin: origin.clone(),
        exported: true,
        raises: false,
        initializes_receiver: false,
        async_result: None,
        frame: None,
        abstract_declaration: false,
        obligations: Vec::new(),
        exact: nts_core::hir::ExactArithmetic::default(),
        written_return: None,
        result_absent: nts_core::hir::Absent::Impossible,
        validation: None,
        written_return_elements: Vec::new(),
    };
    let number = HirType::Float { bits: 64 };
    let read = OpKind::FieldGet {
        object: ValueId(0),
        field: 0,
    };
    let program = Program {
        funcs: vec![
            func("takes", op(OpKind::Release(ValueId(0)), &HirType::Void), 0),
            func("reads", op(read, &number), 2),
        ],
        public_api: ["takes", "reads"]
            .into_iter()
            .map(|name| (name.to_owned(), name.to_owned()))
            .collect(),
        ..Program::default()
    };
    let emitted = emit(&program, NativeAbi::LP64);
    let text = emitted.writer.text();

    assert!(text.contains("void * takes(void * "), "{text}");
    assert!(
        emitted.header.contains("void * takes(void * "),
        "{}",
        emitted.header
    );
    assert!(!text.contains("reads("), "{text}");
    let refusals: Vec<_> = emitted
        .diagnostics
        .iter()
        .map(|diagnostic| (diagnostic.code.as_str(), diagnostic.message.as_str()))
        .collect();
    assert_eq!(
        refusals,
        [("NTS2006", "an object type with no layout: type 31")]
    );
}

/// A dropped body's case-conversion calls select no tables.
///
/// Recording happens as each call is written, per body, and the union
/// runs over the bodies that survive: `gone` below spells the lowercase
/// helper in full before its call to a refused function orphans it, so
/// a recorded direction must leave with the body that recorded it.
#[test]
fn a_dropped_bodys_case_calls_select_no_tables() {
    use nts_core::hir::{Block, ManagedType, Op, Terminator};
    use nts_diagnostics::{Location, SourceId, Span};
    use nts_semantic_schema::Origin;

    let origin = Origin::source(Location {
        file: SourceId(0),
        span: Span::new(0, 1),
    });
    let func = |name: &str, values: Vec<Op>| Func {
        name: name.to_owned(),
        params: Vec::new(),
        return_type: HirType::Void,
        blocks: vec![Block {
            params: Vec::new(),
            ops: (0..values.len())
                .map(|at| ValueId(u32::try_from(at).unwrap_or(0)))
                .collect(),
            terminator: Terminator::Return(None),
        }],
        values,
        origin: origin.clone(),
        exported: true,
        raises: false,
        initializes_receiver: false,
        async_result: None,
        frame: None,
        abstract_declaration: false,
        obligations: Vec::new(),
        exact: nts_core::hir::ExactArithmetic::default(),
        validation: None,
        written_return: None,
        result_absent: nts_core::hir::Absent::Impossible,
        written_return_elements: Vec::new(),
    };
    let call = |callee: Callee, ty: HirType| Op {
        kind: OpKind::Call {
            callee,
            args: Vec::new(),
            frame: None,
        },
        ty,
        origin: origin.clone(),
    };
    let lowering = call(
        Callee::External("nts_str_to_lower_case".to_owned()),
        HirType::Managed(ManagedType::String),
    );
    let never = Op {
        kind: OpKind::ConstFloat(0.0),
        ty: HirType::Never,
        origin: origin.clone(),
    };

    let program = Program {
        funcs: vec![
            func("refused", vec![never]),
            func(
                "gone",
                vec![
                    lowering,
                    call(Callee::Direct("refused".to_owned()), HirType::Void),
                ],
            ),
            func("kept", vec![]),
        ],
        public_api: ["refused", "gone", "kept"]
            .into_iter()
            .map(|name| (name.to_owned(), name.to_owned()))
            .collect(),
        ..Program::default()
    };
    let emitted = emit(&program, NativeAbi::LP64);
    assert_eq!(emitted.unicode_needs(), UnicodeNeeds::NONE);
    let text = emitted.writer.text();
    assert!(!text.contains("nts_unicode_tables.h"), "{text}");

    // The control: the same lowering call in a surviving body records
    // the direction.
    let program = Program {
        funcs: vec![func(
            "kept_lowercase",
            vec![call(
                Callee::External("nts_str_to_lower_case".to_owned()),
                HirType::Managed(ManagedType::String),
            )],
        )],
        public_api: [("kept_lowercase".to_owned(), "kept_lowercase".to_owned())]
            .into_iter()
            .collect(),
        ..Program::default()
    };
    let emitted = emit(&program, NativeAbi::LP64);
    assert_eq!(
        emitted.unicode_needs(),
        UnicodeNeeds {
            lower: crate::Casing::Root,
            ..UnicodeNeeds::NONE
        }
    );
}

#[test]
fn changed_only_case_entries_select_their_unicode_tables() {
    use crate::Casing::{None, Root};
    for (helper, lower, upper) in [
        ("nts_str_to_lower_case_changed", Root, None),
        ("nts_str_to_upper_case_changed", None, Root),
    ] {
        let mut needs = UnicodeNeeds::NONE;
        needs.record(helper);
        assert_eq!(
            needs,
            UnicodeNeeds {
                lower,
                upper,
                ..UnicodeNeeds::NONE
            }
        );
        assert!(super::UNICODE_HEADER.contains(&format!("{helper}(const NtsString *s)")));
    }
}

#[test]
fn an_ordinary_name_is_left_alone() {
    // Mangling everything would be simpler and would make every exported
    // symbol worse to link against.
    assert_eq!(c_identifier("compute"), "compute");
    assert_eq!(c_identifier("sumTo"), "sumTo");
}

/// A closure with no body, handed to a native binding, is refused; the same
/// closure kept to itself is not.
///
/// Both halves matter and the second is the one that cost three rounds. The
/// first version of this guard refused any *live* closure without a method,
/// and `tests/programs/absent` builds five purely to ask `typeof` of them. The
/// second added stores, and `tests/programs/library` puts seven exported `const`
/// arrows into globals. Neither calls one; the pruner drops each `#call` as
/// unreachable and is right to. What makes the native case different is not
/// that the value moved -- it is that the caller is on the other side of the
/// ABI and cannot be asked.
#[test]
fn a_bodiless_closure_is_refused_only_where_native_code_can_call_it() {
    use nts_core::hir::{Block, Field, Layout, Op, Terminator};
    use nts_diagnostics::{Location, SourceId, Span};
    use nts_semantic_schema::Origin;

    let origin = Origin::source(Location {
        file: SourceId(0),
        span: Span::new(0, 1),
    });
    let closure = nts_semantic_schema::TypeId(nts_core::hir::SYNTHETIC_CLOSURES + 9);
    let ty = HirType::Managed(ManagedType::Object(closure));
    let layout = Layout {
        types: vec![closure],
        name: "Closure9".to_owned(),
        fields: Vec::<Field>::new(),
        // A slot naming a body that is not in `defined`: the backend-refusal
        // half, which used to emit `(void *)Closure9__call` and not link.
        methods: [(0, "Closure9#call".to_owned())].into(),
        interfaces: Vec::new(),
        base: None,
    };
    let op = |kind, ty: &HirType| Op {
        kind,
        ty: ty.clone(),
        origin: origin.clone(),
    };
    let holder = |last: OpKind| Func {
        name: "holds".to_owned(),
        params: Vec::new(),
        return_type: HirType::Void,
        blocks: vec![Block {
            params: Vec::new(),
            ops: vec![ValueId(0), ValueId(1)],
            terminator: Terminator::Return(None),
        }],
        values: vec![op(OpKind::ClosureStatic, &ty), op(last, &HirType::Void)],
        origin: origin.clone(),
        exported: true,
        raises: false,
        initializes_receiver: false,
        async_result: None,
        frame: None,
        abstract_declaration: false,
        obligations: Vec::new(),
        exact: nts_core::hir::ExactArithmetic::default(),
        written_return: None,
        result_absent: nts_core::hir::Absent::Impossible,
        validation: None,
        written_return_elements: Vec::new(),
    };
    let defined: rustc_hash::FxHashSet<String> = ["holds".to_owned()].into_iter().collect();

    let handed_over = OpKind::Call {
        callee: Callee::External("nts_timers_install".to_owned()),
        args: vec![ValueId(0)],
        frame: None,
    };
    let mut program = Program {
        layouts: vec![layout.clone()],
        ..Program::default()
    };
    program.funcs = vec![holder(handed_over)];
    assert!(
        a_closure_with_nothing_to_call(&Emission::new(&program), &defined, &layout, &origin)
            .is_some(),
        "a closure with no body passed to a native binding must be refused"
    );

    // Kept to itself: stored in a global, which is what an exported `const`
    // arrow does, and never handed anywhere C can call it.
    let stored = OpKind::GlobalSet {
        global: 0,
        value: ValueId(0),
    };
    program.funcs = vec![holder(stored)];
    assert!(
        a_closure_with_nothing_to_call(&Emission::new(&program), &defined, &layout, &origin)
            .is_none(),
        "a store is not a call, and refusing one refuses programs that are right"
    );

    // And with the body present it is an ordinary closure either way.
    let present: rustc_hash::FxHashSet<String> = ["holds".to_owned(), "Closure9__call".to_owned()]
        .into_iter()
        .collect();
    program.funcs = vec![holder(OpKind::Call {
        callee: Callee::External("nts_timers_install".to_owned()),
        args: vec![ValueId(0)],
        frame: None,
    })];
    assert!(
        a_closure_with_nothing_to_call(&Emission::new(&program), &present, &layout, &origin)
            .is_none(),
        "a closure whose body was emitted has something to dispatch to"
    );
}

#[test]
fn the_erasure_table_is_searchable() {
    assert!(
        ERASES_CLASS.windows(2).all(|pair| pair[0] < pair[1]),
        "ERASES_CLASS is binary-searched and is out of order"
    );
}

/// Every `NtsHeader *` parameter the header declares is in `ERASES_CLASS`.
///
/// The list used to be kept by hand and went stale three times, each time
/// as an `incompatible pointer types` error in a module that had done
/// nothing unusual. Skips without clang, because a missing tool is not a
/// broken table; fails when clang runs and refuses, because that is.
#[test]
fn the_erasures_still_match_the_header() {
    let dir = crate::scratch::StdScratchDir::path_in_std_target("nts-erasures");
    if std::fs::create_dir_all(&dir).is_err()
        || std::fs::write(dir.join("nts_runtime.h"), RUNTIME_HEADER).is_err()
        || std::fs::write(dir.join("nts_string_view.h"), STRING_VIEW_HEADER).is_err()
        || std::fs::write(dir.join("probe.c"), "#include \"nts_runtime.h\"\n").is_err()
    {
        eprintln!("SKIP: the runtime header is unavailable");
        return;
    }
    let Ok(output) = std::process::Command::new("clang")
        .args(["-Xclang", "-ast-dump", "-fsyntax-only", "-I"])
        .arg(&dir)
        .arg(dir.join("probe.c"))
        .output()
    else {
        eprintln!("SKIP: clang is unavailable");
        return;
    };
    assert!(
        output.status.success(),
        "clang refused the header:\n{}",
        String::from_utf8_lossy(&output.stderr)
    );

    let dump = String::from_utf8_lossy(&output.stdout);
    let mut declared: Vec<(String, usize)> = Vec::new();
    for line in dump.lines() {
        // `FunctionDecl 0x… <…> … name 'returns (params)'`
        let Some(at) = line.find("FunctionDecl ") else {
            continue;
        };
        let rest = &line[at..];
        let (Some(open), Some(close)) = (rest.find(" '"), rest.rfind('\'')) else {
            continue;
        };
        if close <= open + 2 {
            continue;
        }
        let name = rest[..open].split_whitespace().last().unwrap_or("");
        if !name.starts_with("nts_") {
            continue;
        }
        let signature = &rest[open + 2..close];
        let Some(paren) = signature.find('(') else {
            continue;
        };
        for (index, parameter) in signature[paren + 1..]
            .trim_end_matches(')')
            .split(',')
            .enumerate()
        {
            if matches!(parameter.trim(), "NtsHeader *" | "const NtsHeader *") {
                declared.push((name.to_owned(), index));
            }
        }
    }
    assert!(
        declared.len() > 15,
        "only {} header parameters parsed; the parse is wrong",
        declared.len()
    );
    declared.sort_unstable();
    declared.dedup();

    let known: Vec<(String, usize)> = ERASES_CLASS
        .iter()
        .map(|(name, at)| ((*name).to_owned(), *at))
        .collect();
    assert_eq!(
        declared, known,
        "the header's `NtsHeader *` parameters and `ERASES_CLASS` disagree"
    );
}

/// Every integer constant is spelled as a C literal of signed type.
///
/// Each width's edges: int64's minimum, whose magnitude alone is not an
/// int64, and the 128-bit values whose high half sets the sign bit. Each
/// spelling is compiled under the warnings that caught them, with its
/// value checked by a static assertion, so a spelling that is the right
/// text but the wrong value fails too. clang is required: this crate's
/// tests compile C, and a skipped check would pass a regression.
#[test]
#[allow(clippy::cast_sign_loss, clippy::cast_possible_truncation)]
fn integer_literal_spells_every_width_edge_as_signed() {
    use std::fmt::Write as _;
    let cases: [(i128, &str); 12] = [
        (0, "0"),
        (-1, "-1"),
        (i128::from(i64::MAX), "9223372036854775807"),
        (i128::from(i64::MIN) + 1, "-9223372036854775807"),
        (i128::from(i64::MIN), "INT64_MIN"),
        (
            i128::from(i64::MIN) - 1,
            "((__int128)(((unsigned __int128)0xffffffffffffffffULL << 64) | 0x7fffffffffffffffULL))",
        ),
        (
            i128::from(i64::MAX) + 1,
            "((__int128)(((unsigned __int128)0x0ULL << 64) | 0x8000000000000000ULL))",
        ),
        (
            i128::from(u64::MAX),
            "((__int128)(((unsigned __int128)0x0ULL << 64) | 0xffffffffffffffffULL))",
        ),
        (
            -(1_i128 << 64),
            "((__int128)(((unsigned __int128)0xffffffffffffffffULL << 64) | 0x0ULL))",
        ),
        (
            i128::MAX,
            "((__int128)(((unsigned __int128)0x7fffffffffffffffULL << 64) | 0xffffffffffffffffULL))",
        ),
        (
            i128::MIN + 1,
            "((__int128)(((unsigned __int128)0x8000000000000000ULL << 64) | 0x1ULL))",
        ),
        (
            i128::MIN,
            "((__int128)(((unsigned __int128)0x8000000000000000ULL << 64) | 0x0ULL))",
        ),
    ];
    let mut probe = String::from("#include <stdint.h>\n");
    for (index, (value, spelled)) in cases.iter().enumerate() {
        assert_eq!(super::integer_literal(*value), *spelled, "{value}");
        // The expected bits, put together in unsigned arithmetic, which
        // cannot overflow; the sign assertion checks the conversion kept
        // the sign those bits carry.
        let bits = *value as u128;
        writeln!(
            probe,
            "_Static_assert(({spelled}) == (__int128)(((unsigned __int128)0x{:x}ULL << 64) | 0x{:x}ULL), \"case {index}\");\n\
             _Static_assert((({spelled}) < 0) == {}, \"sign {index}\");",
            (bits >> 64) as u64,
            bits as u64,
            i32::from(*value < 0),
        )
        .expect("a String takes every write");
    }
    let dir = crate::scratch::StdScratchDir::path_in_std_target("nts-integer-literals");
    std::fs::create_dir_all(&dir).expect("the probe's scratch directory");
    std::fs::write(dir.join("probe.c"), &probe).expect("the probe's source");
    let output = std::process::Command::new("clang")
        .args([
            "-std=c11",
            "-Wall",
            "-Wextra",
            "-Wimplicitly-unsigned-literal",
            "-Wshift-sign-overflow",
            "-Werror",
            "-fsyntax-only",
        ])
        .arg(dir.join("probe.c"))
        .output()
        .expect("clang is required for this guard");
    assert!(
        output.status.success(),
        "the integer spellings compile as signed values:\n{}\n{probe}",
        String::from_utf8_lossy(&output.stderr)
    );
}
