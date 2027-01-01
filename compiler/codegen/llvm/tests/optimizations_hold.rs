//! The facts each optimization won, asserted so losing one is a failing test.
//!
//! # Why not a snapshot of the emitted code
//!
//! A golden `.ll` file churns on every unrelated change -- this emitter moved a
//! dozen times in a day -- and a diff nobody can read gets waved through. That
//! is a check that has stopped being a check.
//!
//! So each test states the *fact* the optimization won, in a sentence: the
//! counter is an integer, the loop vectorizes, the byte does not go through a
//! double. When one fails it names which fact was lost, where a snapshot diff
//! says "1,200 lines changed".
//!
//! # Why the differential does not already cover this
//!
//! It proves the answer is right, which is a different question from whether
//! the optimization still fires. `benchmarks/cases/elementwise` could go back to
//! 4.95x hand-written C++ with every existing test green -- the numbers are
//! timings, and nobody fails a build on a timing.
//!
//! The project already works this way twice over: generated C carries
//! `_Static_assert(offsetof(...) == N)` for every field, and
//! `tests/signatures.rs` regenerates the runtime table from clang and fails on
//! drift. Assert the claim; let the toolchain check it.

use camino::Utf8Path;
use nts_core::hir;
use nts_frontend_ts::Frontend;

/// A class test on an object that is there is a load and a compare in the loop
/// that reads through it; one on a value that may be no object is a call
/// (`hir::class_tests`, #1919).
#[test]
fn a_class_test_of_an_object_calls_nothing() {
    let (module, _) = rendered(
        "class-tests",
        r"interface Point { x: number; y: number }
        class Flat { x: number; y: number; constructor(x: number) { this.x = x; this.y = 1; } }
        class Moved { tag = 1; x: number; y: number; constructor(x: number) { this.x = x; this.y = 1; } }
        export function through(n: number): number {
          const all: Point[] = [new Flat(n), new Moved(n)];
          let sum = 0;
          for (let i = 0; i < n; i++) sum += all[i % 2]!.x;
          return sum;
        }
        export function erased(value: unknown): boolean { return value instanceof Moved; }",
    );
    let named = module
        .lines()
        .filter(|line| line.contains("= icmp eq ptr ") && line.contains(".desc, @nts_desc_"))
        .count();
    let asked = module
        .lines()
        .filter(|line| line.contains("= call ") && line.contains("@nts_is_class("))
        .count();
    // However many copies `through` is compiled to, no test in it calls.
    assert!(named > 0, "no class test names its object: {module}");
    assert_eq!(asked, 1, "only `erased` asks the runtime: {module}");
}

/// An array read out of an erased value is checked by two loads where it is
/// read, and the word they ask is where a descriptor says what its slots are:
/// a wrong one would answer right and always call (`array_slots`, #1961).
#[test]
fn the_check_of_an_arrays_slots_asks_the_word_that_says_them() {
    let (module, _) = rendered(
        "array-slots",
        r"class Slot { value: number[] | string | null = null; }
        export function given(v: any): number {
          const s = new Slot(); s.value = v; const held = s.value;
          return Array.isArray(held) ? held[0]! : 0;
        }
        export function names(n: number): unknown { const all: unknown[] = [['a'], [n]]; return all[n]; }",
    );
    assert!(
        module.contains("call ptr @__nts_array_read_as("),
        "no array is checked: {module}"
    );
    let descriptor = module
        .lines()
        .find(|line| line.starts_with("@nts_desc_arr_f64 = "))
        .and_then(|line| line.split_once("%NtsDescriptor {"))
        .expect("an array of doubles has a descriptor")
        .1;
    let words: Vec<&str> = descriptor.split(',').map(str::trim).collect();
    let asked = |name: &str| {
        let line = module
            .lines()
            .find(|line| line.trim().starts_with(&format!("%{name}.at = ")))
            .expect("the check reads a word");
        let at = line.rsplit_once("i32 ").expect("an index").1;
        words[at.parse::<usize>().expect("a number")]
    };
    assert_eq!(asked("width"), "i32 8", "a double's bytes");
    assert_eq!(asked("found"), "i32 3", "`NTS_ARRAY_FLOAT`");
}

/// Throw-only blocks are a function of their own, `cold` and never inlined,
/// so clang cannot put them back into the loop's machine function
/// (`hir::cold_regions`, #1481).
#[test]
fn throw_only_blocks_stay_out_of_their_caller() {
    let (module, program) = rendered(
        "cold-regions",
        r#"class Reader {
          pos = 0;
          state = 0;
          field = -1;
          finish(): void {
            if (this.state !== 0) {
              let where = "";
              if (this.pos >= 0) where = " at " + this.pos;
              if (this.field === 7) throw new TypeError("bad field" + where);
              throw new TypeError("unexpected end" + where);
            }
          }
        }
        export function total(n: number, state: number): number {
          let sum = 0;
          for (let i = 0; i < n; i++) {
            const reader = new Reader();
            reader.state = state;
            reader.finish();
            sum += reader.pos;
          }
          return sum;
        }"#,
    );
    let outlined = program
        .outlined
        .iter()
        .find(|(_, from)| from.starts_with("Reader#finish"))
        .map(|(into, _)| into.clone())
        .expect("finish's throws are outlined");
    let symbol = format!(
        "@{}(",
        crate::c_function_symbol::function_symbol(&module, &outlined)
    );
    let header = module
        .lines()
        .find(|line| line.starts_with("define ") && line.contains(&symbol))
        .unwrap_or_else(|| panic!("no definition of {symbol}"));
    assert!(
        header.ends_with("nounwind cold noinline {"),
        "the outlined function is cold and never inlined: {header}"
    );
    assert!(
        module
            .lines()
            .any(|line| line.contains("call ") && line.contains(&symbol)),
        "its caller calls it"
    );
}

#[test]
fn literals_are_constant_and_index_the_static_string_hash_table() {
    let (module, _) = rendered(
        "literal-hashes",
        r#"export function pick(i: number): string {
          const texts = ["", "ascii", "caf\u00e9", "\u4e16\u754c", "\ud83d\ude00", "a\u0000b"];
          return texts[i % texts.length];
        }"#,
    );
    let mut slots = Vec::new();
    for text in [
        "",
        "ascii",
        "caf\u{e9}",
        "\u{4e16}\u{754c}",
        "\u{1f600}",
        "a\0b",
    ] {
        let units: Vec<u16> = text.encode_utf16().collect();
        let wide = units.iter().any(|&unit| unit > 255);
        let flags = u32::from(wide) | hir::layout::string_literal_flags(&units);
        let slot = module.lines().find_map(|line| {
            // Constant, so that LLVM folds over its text; its flags say
            // nothing of a hash, and its hash word is its index into the
            // static-string hash table, after the runtime's own words.
            let (name, _) = line.split_once(" = internal constant ")?;
            let element = if wide { "i16" } else { "i8" };
            let data = format!("ptr {name}, i32 0, i32 3, i32 0), i32 ");
            let (_, after) = line.split_once(&data)?;
            let (slot, _) = after.split_once(',')?;
            // Its own units, and the one after the text, which C borrows read
            // as a terminator.
            let data: Vec<String> = units
                .iter()
                .chain(std::iter::once(&0))
                .map(|unit| format!("{element} {unit}"))
                .collect();
            (name.starts_with("@nts_str_")
                && line.contains(&format!("i32 {flags}, i32 {} }},", units.len()))
                && line.ends_with(&format!(
                    "[{} x {element}] [{}] }}",
                    units.len() + 1,
                    data.join(", ")
                )))
            .then(|| slot.parse::<usize>().ok())
            .flatten()
        });
        let Some(slot) = slot else {
            panic!("missing constant, terminated literal {text:?} indexing the hash table");
        };
        slots.push(slot);
    }
    let count = module
        .lines()
        .find_map(|line| {
            line.strip_prefix("@nts_static_hashes = internal global [")?
                .strip_suffix(" x i32] zeroinitializer")?
                .parse::<usize>()
                .ok()
        })
        .expect("the static-string hash table, zeroed");
    let mut distinct = slots.clone();
    distinct.sort_unstable();
    distinct.dedup();
    assert_eq!(
        distinct.len(),
        slots.len(),
        "one word per literal: {slots:?}"
    );
    let first = hir::layout::RUNTIME_STATIC_STRINGS as usize;
    assert!(
        slots.iter().all(|&slot| (first..count).contains(&slot)),
        "every index is past the runtime's {first} words, inside the table of {count}: {slots:?}"
    );
    assert!(
        module
            .lines()
            .any(|line| line.starts_with("@llvm.global_ctors")
                && line.contains("{ i32 103, ptr @__nts_product_start, ptr null }")),
        "the table is installed by the program's start, after the process key's (102)"
    );
    assert!(
        module.contains(&format!(
            "call void @nts_program_start(ptr @nts_static_hashes, i32 {count})"
        )),
        "the program's start hands the runtime the table and its length"
    );
}

/// A module's `llvm.global_ctors` lines: a module has at most one.
fn constructor_lists(module: &str) -> Vec<String> {
    module
        .lines()
        .filter(|line| line.starts_with("@llvm.global_ctors"))
        .map(str::to_owned)
        .collect()
}

/// `program`'s module emitted as a library.
fn library_of(program: &hir::Program) -> nts_codegen_llvm::Emitted {
    let symbols = std::rc::Rc::new(nts_codegen_common::source_symbols::SourceSymbols::new(
        program,
    ));
    let library = nts_codegen_llvm::emit_for_census(
        program,
        nts_codegen_llvm::Platform::SYSV_X86_64,
        symbols,
        nts_codegen_common::release::Counting::Off,
        None,
        nts_codegen_llvm::Product::Library,
    );
    assert!(library.diagnostics.is_empty(), "{:?}", library.diagnostics);
    library
}

/// The text of `symbol`'s definition in `module`, up to its closing brace.
fn body_of(module: &str, symbol: &str) -> String {
    let at = module
        .lines()
        .position(|line| line.starts_with("define") && line.contains(&format!(" @{symbol}(")))
        .unwrap_or_else(|| panic!("no definition of {symbol}: {module}"));
    module
        .lines()
        .skip(at)
        .take_while(|line| *line != "}")
        .collect::<Vec<_>>()
        .join("\n")
}

/// A library that calls the runtime enters each export through its start:
/// its consumer can call one from a constructor of its own before the
/// library's constructors or the runtime's have run (Mach-O orders priorities
/// only within one object), from any thread, and the export may hash under
/// the key. So each export starts with an acquire load of the runtime's
/// readiness and a branch predicted taken, with a call to the start when it
/// is clear; the start is a plain call, which the runtime runs once however
/// many threads enter, here with no literals and so no table. Its control:
/// the same module built into a program, whose functions are entered only
/// after load, reads no such flag, and one without literals lists no start.
#[test]
fn a_librarys_exports_enter_through_the_products_start() {
    let (called, program) = rendered(
        "host-entry",
        "let calls = 0;
        export function counted(k: number): number {
          const seen = new Map<number, number>();
          seen.set(k, 1);
          calls = calls + 1;
          return seen.size + calls;
        }",
    );
    assert!(!called.contains("@nts_static_hashes"), "{called}");
    assert!(constructor_lists(&called).is_empty(), "{called}");
    assert!(!called.contains("@nts_product_state"), "{called}");
    assert!(!called.contains("@__nts_product_start"), "{called}");
    assert!(!called.contains("call void @nts_program_start"), "{called}");
    let program: &hir::Program = &program;
    assert!(hir::runtime::uses_runtime_helper(program));
    let symbols = nts_codegen_common::source_symbols::SourceSymbols::new(program);
    let initializer = symbols.function(hir::lower::MODULE_INIT);
    let counted = program
        .funcs
        .iter()
        .find(|func| func.exported)
        .map(|func| symbols.function(&func.name))
        .expect("the exported function");
    let library = library_of(program);
    assert_eq!(
        constructor_lists(&library.text),
        [
            "@llvm.global_ctors = appending global [2 x { i32, ptr, ptr }] \
          [{ i32, ptr, ptr } { i32 103, ptr @__nts_product_start, ptr null }, \
          { i32, ptr, ptr } { i32 65535, ptr @nts_auto_init, ptr null }]"
        ],
        "{}",
        library.text
    );
    assert!(
        library
            .text
            .contains("@nts_product_state = external global i8\n")
            && library.text.contains(
                "define internal void @__nts_product_start() cold noinline {\n  \
                 call void @nts_program_start(ptr null, i32 0)\n  ret void\n}"
            ),
        "the start is the runtime's once-only call: {}",
        library.text
    );
    for symbol in [counted.as_str(), initializer.as_str()] {
        let body = body_of(&library.text, symbol);
        assert!(
            body.contains(
                "  %host.state = load atomic i8, ptr @nts_product_state acquire, align 1\n  \
                 %host.ready = icmp eq i8 %host.state, 2\n  \
                 %host.expected = call i1 @llvm.expect.i1(i1 %host.ready, i1 true)\n  \
                 br i1 %host.expected, label %host.entered, label %host.start\n\
                 host.start:\n  \
                 call void @__nts_product_start()\n  \
                 br label %host.entered\n\
                 host.entered:"
            ),
            "{symbol} enters through the product's start: {body}"
        );
    }
    assert!(
        library.text.contains(&format!(
            "define internal void @nts_auto_init() {{\n  call void @{initializer}()\n  ret void\n}}"
        )),
        "the evaluation, an export itself, enters through the product's start: {}",
        library.text
    );
}

/// A library that calls nothing of the runtime and has no literals has no
/// start and no entry: it hashes nothing, and names nothing of the runtime,
/// so it links without it (`docs/targets/native.md`).
#[test]
fn a_library_that_calls_no_runtime_helper_has_no_start() {
    let (_, program) = rendered(
        "runtime-free",
        "export function answer(): number {
          return 42;
        }",
    );
    let program: &hir::Program = &program;
    assert!(!hir::runtime::uses_runtime_helper(program));
    let library = library_of(program);
    // The module declares every runtime helper, the start's included; only a
    // call or a definition names one to the linker.
    for name in [
        "@nts_product_state",
        "@__nts_product_start",
        "call void @nts_program_start",
        "@nts_static_hashes",
    ] {
        assert!(!library.text.contains(name), "{name}: {}", library.text);
    }
    assert!(!library.text.contains("%host."), "{}", library.text);
}

/// A library's export adopts each string a host hands it (`nts_string_adopt`),
/// since another nts library's runtime may have made it, and releases the
/// copy before every return; a number parameter is passed as it is. The test
/// is inline: the export's own runtime's string -- a null test, then its
/// descriptor against the runtime's two -- takes no call, and only another
/// runtime's string reaches the cold copy (`nts_string_adopt_foreign`), in a
/// block of its own. Its control: the same module built into a program, whose
/// functions only its own code calls, adopts nothing.
#[test]
fn a_librarys_export_adopts_the_strings_a_host_hands_it() {
    let (called, program) = rendered(
        "adopted-strings",
        "export function longer(key: string, n: number): number {
          if (key.length > n) return 1;
          return key.length + n;
        }",
    );
    assert!(!called.contains("nts_string_adopt"), "{called}");
    let program: &hir::Program = &program;
    let symbols = nts_codegen_common::source_symbols::SourceSymbols::new(program);
    let longer = program
        .funcs
        .iter()
        .find(|func| func.exported)
        .map(|func| symbols.function(&func.name))
        .expect("the exported function");
    let library = library_of(program);
    let body = body_of(&library.text, &longer);
    let define = body.lines().next().unwrap_or_default();
    // The parameter as the host passes it, `<value>.host`.
    let value = define
        .split(['(', ',', ')'])
        .map(str::trim)
        .find_map(|param| param.strip_prefix("ptr ")?.strip_suffix(".host"))
        .unwrap_or_else(|| panic!("no adopted parameter: {define}"));
    let (host, bare) = (format!("{value}.host"), &value[1..]);
    let blocks = blocks_of(&body);
    let block = |label: &str| {
        blocks.iter().find(|(name, _)| *name == label).map_or_else(
            || panic!("no block {label}: {body}"),
            |(_, lines)| lines.clone(),
        )
    };
    // The own string's path: the block that tests for null (the entry's,
    // or the host entry's last), then the test, then the join.
    let null = format!("{value}.null = icmp eq ptr {host}, null");
    let entry = blocks
        .iter()
        .find(|(_, lines)| lines.contains(&null.as_str()))
        .map_or_else(
            || panic!("no null test: {body}"),
            |(_, lines)| lines.clone(),
        );
    assert_eq!(calls(&entry), Vec::<String>::new(), "{body}");
    let test = block(&format!("{bare}.test"));
    for line in [
        format!("{value}.descriptor = load ptr, ptr {host}, align 8"),
        format!("{value}.narrow = icmp eq ptr {value}.descriptor, @nts_desc_string1"),
        format!("{value}.wide = icmp eq ptr {value}.descriptor, @nts_desc_string2"),
        format!("{value}.expected = call i1 @llvm.expect.i1(i1 {value}.mine, i1 true)"),
        format!("br i1 {value}.expected, label %{bare}.own, label %{bare}.foreign"),
    ] {
        assert!(test.contains(&line.as_str()), "{line}: {body}");
    }
    assert_eq!(calls(&test), Vec::<String>::new(), "{body}");
    // The copy, only for another runtime's string, and only here.
    let foreign = block(&format!("{bare}.foreign"));
    assert_eq!(
        calls(&foreign),
        [format!(
            "{value}.copy = call ptr @nts_string_adopt_foreign(ptr {host})"
        )],
        "{body}"
    );
    assert_eq!(
        body.matches("@nts_string_adopt_foreign(").count(),
        1,
        "{body}"
    );
    assert!(!body.contains("@nts_string_adopt("), "{body}");
    let returns = body
        .lines()
        .filter(|line| line.trim_start().starts_with("ret "))
        .count();
    let releases = body
        .matches(&format!("call void @nts_release(ptr {value}.adopted)"))
        .count();
    assert!(
        returns >= 1 && releases == returns,
        "{returns} returns, {releases} releases: {body}"
    );
    assert!(
        library
            .text
            .contains("declare ptr @nts_string_adopt_foreign(ptr) nounwind cold"),
        "{}",
        library.text
    );
    // And LLVM takes the module as written.
    let _ = optimized("adopted-strings", &library.text);
}

/// The blocks of a function's text, by label, each with its trimmed lines.
fn blocks_of(body: &str) -> Vec<(&str, Vec<&str>)> {
    let mut blocks: Vec<(&str, Vec<&str>)> = Vec::new();
    for line in body.lines().skip(1) {
        match line.strip_suffix(':') {
            Some(label) if !line.starts_with(' ') => blocks.push((label, Vec::new())),
            _ => {
                if let Some((_, lines)) = blocks.last_mut() {
                    lines.push(line.trim());
                }
            }
        }
    }
    blocks
}

/// The calls among `lines` other than a branch's expectation.
fn calls(lines: &[&str]) -> Vec<String> {
    lines
        .iter()
        .filter(|line| line.contains("call ") && !line.contains("@llvm.expect.i1"))
        .map(|line| (*line).to_owned())
        .collect()
}

/// A library's module evaluation runs at load from the module's one
/// constructor list, beside the program's start, which a second
/// `llvm.global_ctors` would redefine. Its control: the same program for a
/// caller that runs the evaluation itself lists no such constructor.
#[test]
fn a_librarys_evaluation_joins_the_modules_one_constructor_list() {
    let (called, program) = rendered(
        "library-evaluation",
        r#"const words = ["one", "two"];
        export function pick(i: number): string {
          return words[i & 1];
        }"#,
    );
    assert_eq!(
        constructor_lists(&called),
        [
            "@llvm.global_ctors = appending global [1 x { i32, ptr, ptr }] \
          [{ i32, ptr, ptr } { i32 103, ptr @__nts_product_start, ptr null }]"
        ],
        "a module its caller evaluates lists only the program's start"
    );
    assert!(!called.contains("@nts_auto_init"), "{called}");
    let program: &hir::Program = &program;
    let initializer = nts_codegen_common::source_symbols::SourceSymbols::new(program)
        .function(hir::lower::MODULE_INIT);
    let library = library_of(program);
    assert_eq!(
        constructor_lists(&library.text),
        [
            "@llvm.global_ctors = appending global [2 x { i32, ptr, ptr }] \
          [{ i32, ptr, ptr } { i32 103, ptr @__nts_product_start, ptr null }, \
          { i32, ptr, ptr } { i32 65535, ptr @nts_auto_init, ptr null }]"
        ],
        "a library's evaluation joins the one list, after the product's start"
    );
    // A library with literals establishes them with its key wherever it
    // starts: the start installs its table, and no path starts it without.
    assert!(
        library.text.contains(
            "cold noinline {\n  call void @nts_program_start(ptr @nts_static_hashes, i32 "
        ),
        "{}",
        library.text
    );
    assert!(
        !library.text.contains("@nts_program_start(ptr null"),
        "a library with literals starts nowhere without its table: {}",
        library.text
    );
    assert!(
        library.text.contains(&format!(
            "define internal void @nts_auto_init() {{\n  call void @{initializer}()\n  ret void\n}}"
        )),
        "the constructor runs the module's own evaluation: {}",
        library.text
    );
}

/// The LLVM module for one small program, and the HIR behind it.
fn rendered(case: &str, source: &str) -> (String, crate::scratch::ScratchValue<hir::Program>) {
    rendered_under(case, source, hir::Memory::NoGc)
}

/// [`rendered`], under one memory provider.
fn rendered_under(
    case: &str,
    source: &str,
    provider: hir::Memory,
) -> (String, crate::scratch::ScratchValue<hir::Program>) {
    // Per case, because `cargo test` runs these in parallel.
    let dir = crate::scratch::StdScratchDir::path_in_std_target(&format!("nts-opt-{case}"));
    let src = dir.join("src");
    std::fs::create_dir_all(&src).expect("a work directory");
    std::fs::write(src.join("main.ts"), source).expect("write the program");
    std::fs::write(
        dir.join("tsconfig.json"),
        r#"{ "compilerOptions": { "target": "ESNext", "module": "ESNext",
             "moduleResolution": "bundler", "strict": true, "noEmit": true },
             "include": ["src"] }"#,
    )
    .expect("write the tsconfig");

    let tsconfig = Utf8Path::from_path(&dir)
        .expect("utf-8 path")
        .join("tsconfig.json");
    let mut api =
        Frontend::new(env!("CARGO_MANIFEST_DIR")).with_checkers(std::num::NonZeroU16::MIN);
    let snapshot = api.snapshot(&tsconfig).expect("snapshot should succeed");
    assert!(!snapshot.has_errors(), "the fixture should typecheck");
    let prepared = hir::prepare_with(
        &snapshot,
        &hir::Options {
            provider,
            ..hir::Options::new(
                nts_core::hir::backend::Backend::Llvm,
                nts_core::hir::EntryUnwind::Terminal,
            )
        },
    )
    .expect("prepared HIR should verify");
    let emitted =
        nts_codegen_llvm::emit(&prepared.program, nts_codegen_llvm::Platform::SYSV_X86_64);
    assert!(
        emitted.diagnostics.is_empty(),
        "{case}: the backend declined: {:?}",
        emitted
            .diagnostics
            .iter()
            .map(|d| &d.message)
            .collect::<Vec<_>>()
    );
    (emitted.text, dir.hold(prepared.program))
}

/// Optimize the module the way `tooling/bench` does and hand back the assembly,
/// or `None` when there is no clang to ask.
///
/// Only a missing clang is a skip. A module clang rejects is a defect in what
/// the emitter wrote, so it fails here with clang's own message, as does a
/// scratch file that cannot be written.
fn optimized(case: &str, module: &str) -> Option<String> {
    let dir = crate::scratch::StdScratchDir::path_in_std_target(&format!("nts-opt-{case}"));
    std::fs::create_dir_all(&dir)
        .unwrap_or_else(|error| panic!("{case}: cannot make {}: {error}", dir.display()));
    let path = dir.join("program.ll");
    std::fs::write(&path, module)
        .unwrap_or_else(|error| panic!("{case}: cannot write {}: {error}", path.display()));
    let out = match std::process::Command::new("clang")
        .args(["-x", "ir", "-O2", "-S", "-w"])
        .arg(&path)
        .arg("-o")
        .arg("-")
        .output()
    {
        Ok(out) => out,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return None,
        Err(error) => panic!("{case}: cannot run clang: {error}"),
    };
    assert!(
        out.status.success(),
        "{case}: clang rejected the emitted module:\n{}",
        String::from_utf8_lossy(&out.stderr)
    );
    Some(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// A loop counter bounded by a length is an **`i32`**, not a double and not an
/// `i64`.
///
/// Left a `double`, every index is an `fptoui` of a floating-point induction
/// variable, which LLVM's scalar evolution cannot model.
/// `benchmarks/cases/elementwise` was 4.95x hand-written C++ and is 1.25x.
///
/// # Why `i32` specifically, and why this used to accept either
///
/// It asserted `phi i64 || phi i32` and passed whichever came out, so the
/// difference between them was invisible to it — and the difference is the
/// whole of what a counted loop is. An `i64` induction variable gets no
/// range-check elimination, no unrolling and no vectorisation from either
/// optimiser. The JVM session measured it by writing the same loop over the
/// same `double[]` twice, differing only in the counter: **13.1x**, 0.67
/// instructions per element against 8.8.
///
/// It is an `i32` because `hir::facts::MAX_LENGTH` bounds a length at
/// `2^31 - 2` and the runtime refuses past it — so this assertion is what
/// connects that refusal to the thing it was made for, and reverting the bound
/// fails here rather than nowhere.
#[test]
fn a_length_bounded_counter_is_an_integer() {
    let (module, _) = rendered(
        "counter",
        "export function scale(xs: number[]): void {\n\
         for (let i = 0; i < xs.length; i++) { xs[i] = xs[i] * 2; }\n}",
    );
    assert!(
        module.contains("phi i32"),
        "the counter is not an `i32` -- a wider one is not a counted loop to \
         either optimiser, which is worth 13.1x on the JVM lane:\n{module}"
    );
    assert!(
        !module.contains("fptoui double"),
        "an index is converted from a double per iteration:\n{module}"
    );
}

/// And the loop that counter is in vectorizes.
///
/// The counter is why it could not: every iteration is independent here, so
/// there is no ordering to preserve and a compiler is free to do four at a
/// time. Asserted on the *assembly*, because that is where the claim is true or
/// not.
#[test]
fn an_elementwise_loop_vectorizes() {
    let (module, _) = rendered(
        "vectorize",
        "export function scale(xs: number[], k: number): void {\n\
         for (let i = 0; i < xs.length; i++) { xs[i] = xs[i] * k; }\n}",
    );
    let Some(assembly) = optimized("vectorize", &module) else {
        eprintln!("SKIP: clang is unavailable");
        return;
    };
    assert!(
        assembly.contains("mulpd") || assembly.contains("vmulpd"),
        "the elementwise loop stopped vectorizing:\n{assembly}"
    );
}

/// A byte out of a typed array reaches integer arithmetic as an integer.
///
/// The lowering converts to `number` because that is the expression's type and
/// specialization converts back because that is what the arithmetic wants, so
/// the byte went `u8 -> f64 -> i32` around a value that was already an integer.
/// `simplify::fold_conversions` collapses the detour.
///
/// The extension is `zext`, and that half is a correctness claim rather than a
/// speed one: widening reads the *source's* signedness, and asking the
/// destination made bytes 128..255 negative.
#[test]
fn a_byte_does_not_travel_through_a_double() {
    let (module, _) = rendered(
        "bytes",
        "export function sum(data: Uint8Array): number {\n\
         let total = 0;\n\
         for (let i = 0; i < data.length; i++) { total = (total + data[i]) | 0; }\n\
         return total;\n}",
    );
    assert!(
        module.contains("zext i8"),
        "a byte is not widened with `zext`:\n{module}"
    );
    assert!(
        !module.contains("uitofp i8"),
        "a byte still travels through a double:\n{module}"
    );
}

/// A loop whose index is proven in range carries no bounds check.
///
/// `hir::bounds` removes them where the guard proves the index, and it does so
/// on the *natural* form -- coercing the bound with `| 0` breaks the connection
/// and puts two checks per iteration back, which is worse than the double
/// counter it was meant to fix.
#[test]
fn a_proven_index_costs_no_check() {
    let (module, _) = rendered(
        "checks",
        "export function total(xs: number[]): number {\n\
         let t = 0;\n\
         for (let i = 0; i < xs.length; i++) { t = t + xs[i]; }\n\
         return t;\n}",
    );
    let body: String = module
        .lines()
        .filter(|line| !line.starts_with("declare"))
        .collect::<Vec<_>>()
        .join("\n");
    assert!(
        !body.contains("@nts_check_fn") && !body.contains("@nts_index_fn"),
        "a proven index grew a bounds check:\n{body}"
    );
}

/// The control for the test above: a shape that *does* carry a check.
///
/// An assertion that something is absent is only worth having if it can see the
/// thing when it is there.
///
/// # This control used to be `xs.length | 0`, and stopped working
///
/// Coercing the bound with `| 0` broke the connection `hir::bounds` needs and
/// put two checks back per iteration. It does not any more, and the reason is a
/// *win*: `hir::facts::MAX_LENGTH` bounds a length at `2^31 - 2`, so `| 0` --
/// which is `ToInt32` -- is the identity on a value already proven inside the
/// int32 range, and `simplify` removes it. The connection survives and the
/// check stays eliminated.
///
/// So the control found no check and failed, correctly: the shape it was
/// controlling for had stopped existing. A bound that is not related to the
/// array at all is one the analysis genuinely cannot connect, which is what a
/// control for this needs to be.
#[test]
fn the_check_for_a_check_can_see_one() {
    let (module, _) = rendered(
        "control",
        "export function total(xs: number[], n: number): number {\n\
         let t = 0;\n\
         for (let i = 0; i < n; i++) { t = t + xs[i]; }\n\
         return t;\n}",
    );
    let body: String = module
        .lines()
        .filter(|line| !line.starts_with("declare"))
        .collect::<Vec<_>>()
        .join("\n");
    assert!(
        body.contains("@nts_check_fn") || body.contains("@nts_index_fn"),
        "the control found no check, so the test above proves nothing:\n{body}"
    );
}

/// The bounds helpers that take their index as a word, each of which returns
/// only with the slot its index names.
const CHECKS: [&str; 3] = ["nts_check_fn", "nts_check_or_grow_fn", "nts_view_check_fn"];

/// The lines of the function the module defines as `@name`.
fn defined<'m>(module: &'m str, name: &str) -> Vec<&'m str> {
    let head = format!(" @{name}(");
    module
        .lines()
        .skip_while(|line| !(line.starts_with("define") && line.contains(&head)))
        .take_while(|line| *line != "}")
        .collect()
}

/// The checks in `body`, each as its call line, after asserting the call is a
/// guard: its result is used nowhere, so every slot comes from its index.
fn guards<'b>(body: &[&'b str]) -> Vec<&'b str> {
    let calls: Vec<&str> = body
        .iter()
        .copied()
        .filter(|line| {
            CHECKS
                .iter()
                .any(|check| line.contains(&format!("@{check}(")))
        })
        .collect();
    for call in &calls {
        let result = call
            .trim()
            .split(" = ")
            .next()
            .expect("a check's call names its result");
        let uses = body
            .iter()
            .filter(|line| !std::ptr::eq(**line, *call))
            .flat_map(|line| {
                line.match_indices(result)
                    .map(move |(at, _)| &line[at + result.len()..])
            })
            .filter(|rest| {
                !rest.starts_with(|c: char| c.is_ascii_alphanumeric() || c == '.' || c == '_')
            })
            .count();
        assert_eq!(
            uses,
            0,
            "{call}: the slot is the index, so a check's result goes unused:\n{}",
            body.join("\n")
        );
    }
    calls
}

/// **A checked read and the store it proves name one slot**: the index, the
/// same way in both, with the check a guard whose result is unused.
///
/// The helper returns that slot whenever it returns, but LLVM sees through it
/// only once the link inlines it. When the read took its slot from the call,
/// it and a store `hir::bounds` proved after it (`read_slots`) named two
/// different slots until then, and the optimizer arranged loops and inlining
/// around the difference: str-compare rose from 141962 to 147737 instructions
/// an operation when the proof removed a check (#1321). C reads the same fact
/// out of `nts_check`'s `static inline` body.
#[test]
fn a_read_and_the_store_it_proves_name_one_slot() {
    let (module, _) = rendered(
        "one-slot",
        "export function bump(xs: number[], j: number): void {\n\
         const i = j | 0;\n\
         const v = xs[i];\n\
         xs[i] = v + 1;\n}",
    );
    let body = defined(&module, "bump");
    assert_eq!(
        guards(&body).len(),
        1,
        "the read keeps its check and the store has none:\n{}",
        body.join("\n")
    );
    let slots: Vec<&str> = body
        .iter()
        .filter_map(|line| line.split_once(".i = ").map(|(_, slot)| slot))
        .collect();
    assert_eq!(slots.len(), 2, "a read and a store:\n{}", body.join("\n"));
    assert_eq!(
        slots[0],
        slots[1],
        "the read and the store it proves name one slot:\n{}",
        body.join("\n")
    );
}

/// The control: a `pop` between them may shorten the array, so the store keeps
/// a check of its own, a growing one -- and it too is a guard, with the slot
/// still the index. `nts_append_slot` grows only at `index == length` and
/// returns that old length, so the index is the slot on its growing path too;
/// `tests/programs/an-array-grown-by-index` runs that path.
#[test]
fn a_pop_between_leaves_the_store_its_own_guard() {
    let (module, _) = rendered(
        "one-slot-control",
        "export function bump(xs: number[], j: number): void {\n\
         const i = j | 0;\n\
         const v = xs[i];\n\
         xs.pop();\n\
         xs[i] = v + 1;\n}",
    );
    let body = defined(&module, "bump");
    let checks = guards(&body);
    assert_eq!(
        checks.len(),
        2,
        "the read's check and the store's own:\n{}",
        body.join("\n")
    );
    assert!(
        checks
            .iter()
            .any(|call| call.contains("@nts_check_or_grow_fn(")),
        "the store after a pop may grow the array:\n{}",
        body.join("\n")
    );
}

/// A counted store splits into a guard and a store (`hir::rc`), and the guard
/// is a bounds helper too: its slot is the index, so the slot it reads the old
/// reference from and the one it stores into are the store's own index.
#[test]
fn a_counted_store_guards_its_slot() {
    let (module, _) = rendered_under(
        "counted-store",
        "export function put(xs: string[], j: number, s: string): void {\n\
         const i = j | 0;\n\
         xs[i] = s;\n}",
        hir::Memory::ReferenceCounting,
    );
    let body = defined(&module, "put");
    assert_eq!(
        guards(&body).len(),
        1,
        "the store's guard:\n{}",
        body.join("\n")
    );
}

/// The other side of the rule: a helper that takes its index as a double
/// returns the slot it converted, and the read keeps that result. Converting
/// the double again after the call would keep it live across a call that saves
/// no vector register (json-parse-builtin spilled it, +7.28 bp).
#[test]
fn a_double_index_keeps_its_helpers_slot() {
    let (module, _) = rendered(
        "double-slot",
        "export function bump(xs: number[], i: number): void {\n\
         const v = xs[i];\n\
         xs[i] = v + 1;\n}",
    );
    let body = defined(&module, "bump");
    assert!(
        body.iter()
            .any(|line| line.contains(".i = call i32 @nts_index_fn(")),
        "the read takes its slot from the helper:\n{}",
        body.join("\n")
    );
    assert!(
        guards(&body).is_empty() && !body.iter().any(|line| line.contains(".guard = ")),
        "no guard for a double's helper:\n{}",
        body.join("\n")
    );
}

/// An erased value is read and written as `NtsValue`'s two fields, each under
/// clang's struct-path tag for it, and never whole under the char node.
///
/// The char node aliases everything, so an erased read could not pass an
/// inlined `nts_retain`'s count or flags store: awfy-richards' `TaskControlBlock`
/// constructor kept reading a just-zeroed field and its whole release branch
/// (#1503).
///
/// Every kind of erased storage the emitter reaches is here, and each access
/// is checked where it is, not as one witness per width anywhere in the
/// module: each erased field, element and global read or write in `run`, found
/// by its HIR operation; the zeroing of a frame object's erased fields; the
/// open chain a union whose layouts disagree about `held` reads through, once
/// per arm; and every object's release and trace callbacks.
#[test]
fn erased_storage_is_read_through_ntsvalues_fields() {
    // Counted, so the objects' release and trace callbacks are emitted.
    // `Box | Pair` keeps `held` at two offsets (an open chain), `Box | Cell`
    // at one (a shared read).
    let (module, program) = rendered_under(
        "erased-tags",
        "class Box { held: unknown; constructor(v: unknown) { this.held = v; } }\n\
         class Pair { first = 1; held: unknown; constructor(v: unknown) { this.held = v; } }\n\
         class Cell { held: unknown; count = 2; constructor(v: unknown) { this.held = v; } }\n\
         let last: unknown = 0;\n\
         export function run(n: number): number {\n\
         const items: unknown[] = [n, 'text', new Box(n)];\n\
         const box = new Box(items[0]);\n\
         box.held = items[1];\n\
         items[2] = box.held;\n\
         last = items[n & 1];\n\
         const open: Box | Pair = n > 1 ? box : new Pair(last);\n\
         const shared: Box | Cell = n > 2 ? box : new Cell(open.held);\n\
         const seen = shared.held;\n\
         return typeof seen === 'number' ? seen : items.length;\n}",
        hir::Memory::ReferenceCounting,
    );
    for whole in ["load { i32, i64 }, ptr", "store { i32, i64 } "] {
        let found: Vec<&str> = module.lines().filter(|line| line.contains(whole)).collect();
        assert!(
            found.is_empty(),
            "an erased value is accessed whole, under one tag for both fields:\n{}",
            found.join("\n")
        );
    }
    let run = definition(&module, "@run");
    let func = program
        .funcs
        .iter()
        .find(|func| func.name == "run")
        .expect("run is lowered");
    let mut seen = std::collections::BTreeSet::new();
    for id in func.blocks.iter().flat_map(|block| &block.ops) {
        let Some((kind, pairs)) = erased_storage(&program, func, &func.values[id.0 as usize])
        else {
            continue;
        };
        seen.insert(kind);
        let text = if kind == OPEN_READ {
            definition(&module, &open_chain(run, id.0)).to_owned()
        } else {
            accesses_of(run, id.0, kind)
        };
        fields_tagged(&format!("{kind} (%v{})", id.0), &text, pairs);
    }
    let every = [
        "a field read",
        "a shared field read",
        "an element read",
        "a global read",
        "a field write",
        "an element write",
        "a global write",
        OPEN_READ,
        FRAME_INIT,
    ];
    for kind in every {
        assert!(
            seen.contains(kind),
            "the fixture no longer exercises {kind}:\n{run}"
        );
    }
    for class in ["Box", "Pair", "Cell"] {
        for callback in ["release", "trace"] {
            let symbol = format!("@__nts_{callback}_fields_{class}");
            fields_tagged(&symbol, definition(&module, &symbol), 1);
        }
    }
    if optimized("erased-tags", &module).is_none() {
        eprintln!("SKIP: clang is unavailable, so the module is not compiled");
    }
}

/// The open chain's read, which [`erased_storage`] names apart because its
/// loads are in the chain's own function.
const OPEN_READ: &str = "an open field read";

/// A frame object's initialization, which zeroes every field where
/// `nts_object_new` would have handed back zeroed memory.
const FRAME_INIT: &str = "a frame object's field initialization";

/// Which kind of erased storage `op` reads or writes, if it is one, and how
/// many tag and payload pairs it accesses: one, but one per arm of an open
/// chain and one per erased field of a frame object.
fn erased_storage(
    program: &hir::Program,
    func: &hir::Func,
    op: &hir::Op,
) -> Option<(&'static str, usize)> {
    use hir::{HirType, ManagedType, OpKind};
    let erased = |id: hir::ValueId| func.values[id.0 as usize].ty == HirType::Erased;
    let read = op.ty == HirType::Erased;
    let kind = match &op.kind {
        OpKind::FieldGet { .. } if read => "a field read",
        OpKind::SharedFieldGet { .. } if read => "a shared field read",
        OpKind::OpenFieldGet { arms, .. } if read => return Some((OPEN_READ, arms.len())),
        OpKind::ArrayGet { .. } if read => "an element read",
        OpKind::GlobalGet(_) if read => "a global read",
        OpKind::FieldSet { value, .. } if erased(*value) => "a field write",
        OpKind::ArraySet { value, .. } if erased(*value) => "an element write",
        OpKind::GlobalSet { value, .. } if erased(*value) => "a global write",
        OpKind::ObjectNew { frame: true, .. } => {
            let HirType::Managed(ManagedType::Object(class)) = &op.ty else {
                return None;
            };
            let layout = program
                .layouts
                .iter()
                .find(|layout| layout.types.contains(class))?;
            let fields = layout
                .fields
                .iter()
                .filter(|field| field.ty == HirType::Erased)
                .count();
            return (fields > 0).then_some((FRAME_INIT, fields));
        }
        _ => return None,
    };
    Some((kind, 1))
}

/// The lines of `run` that access storage for the operation `%v{id}`: the
/// field slots (`%v{id}.f0`, ...) of a frame object, and everything named
/// after the operation otherwise.
fn accesses_of(run: &str, id: u32, kind: &str) -> String {
    let named = format!("%v{id}.");
    let slot = format!("%v{id}.f");
    let field_slot = |line: &str| {
        line.match_indices(&slot)
            .any(|(at, _)| line[at + slot.len()..].starts_with(|c: char| c.is_ascii_digit()))
    };
    run.lines()
        .filter(|line| {
            if kind == FRAME_INIT {
                field_slot(line)
            } else {
                line.contains(&named)
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// The chain the open read `%v{id}` calls.
fn open_chain(run: &str, id: u32) -> String {
    let call = format!("%v{id} = call ");
    let line = run
        .lines()
        .find(|line| line.trim_start().starts_with(&call))
        .unwrap_or_else(|| panic!("no call for the open read %v{id}:\n{run}"));
    let (symbol, _) = line
        .split_once("@\"")
        .and_then(|(_, rest)| rest.split_once('"'))
        .unwrap_or_else(|| panic!("the open read calls no chain: {line}"));
    format!("@\"{symbol}\"")
}

/// The text of `symbol`'s definition in `module`.
fn definition<'a>(module: &'a str, symbol: &str) -> &'a str {
    module
        .split("\ndefine ")
        .find(|definition| {
            definition
                .lines()
                .next()
                .is_some_and(|header| header.contains(&format!("{symbol}(")))
        })
        .unwrap_or_else(|| panic!("no {symbol} in:\n{module}"))
}

/// `text` reads or writes an erased value's fields exactly `pairs` times each,
/// the tag as an `i32` under `NtsValue.tag`'s tag (`!21`) and the payload as an
/// `i64` under `NtsValue.payload`'s (`!22`), with no other 4- or 8-byte integer
/// access beside them.
fn fields_tagged(what: &str, text: &str, pairs: usize) {
    for (field, tag) in [("i32", "!tbaa !21"), ("i64", "!tbaa !22")] {
        let accesses: Vec<&str> = text
            .lines()
            .filter(|line| {
                line.contains(&format!("load {field}, ptr"))
                    || line.contains(&format!("store {field} "))
            })
            .collect();
        assert!(
            accesses.len() == pairs && accesses.iter().all(|line| line.ends_with(tag)),
            "{what}: expected {pairs} `{field}` access(es), each ending `{tag}`, found:\n{}",
            accesses.join("\n")
        );
    }
}
