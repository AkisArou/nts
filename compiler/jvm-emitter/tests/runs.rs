//! Hand-built classes, written to disk, loaded and run by a real JVM.
//!
//! # Why this test exists before any lowering does
//!
//! A verifier message is about bytes. If the first class this crate ever
//! produces comes out of a HIR lowering, then every rejection is two bugs at
//! once and neither can be isolated. So the format is proved here, against
//! classes written by hand, with no compiler in the picture.
//!
//! **`java -Xverify:all` is the point of the test.** It is a free second
//! opinion on the constant pool, the code array and -- especially -- the
//! `StackMapTable`, and it is available from the first commit. `-Xverify:none`
//! was removed in JDK 13, so there is no way to accidentally run these without
//! the check.
//!
//! Skips when no JDK is on `PATH`, and fails when one is present and a class
//! does not verify. That asymmetry is the same rule `codegen/llvm`'s signature
//! test states for clang: a missing toolchain is not a passing test.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::path::PathBuf;

use nts_diagnostics::{Location, SourceId, Span};
use nts_jvm_emitter::class::access;
use nts_jvm_emitter::code::Code;
use nts_jvm_emitter::{ClassBuilder, Compare, Kind, Pool, VType, insn, text};
use nts_semantic_schema::Origin;

fn origin() -> Origin {
    Origin::source(Location {
        file: SourceId(0),
        span: Span::new(0, 1),
    })
}

/// The JDK, or `None` -- in which case every test here reports success without
/// having proved anything, which is why the gate step that runs them will
/// require one.
fn java_home_bin(tool: &str) -> Option<PathBuf> {
    if let Ok(home) = std::env::var("JAVA_HOME") {
        let path = PathBuf::from(home).join("bin").join(tool);
        if path.exists() {
            return Some(path);
        }
    }
    let found = nts_jvm_emitter::toolchain::command("sh")
        .arg("-c")
        .arg(format!("command -v {tool}"))
        .output()
        .ok()?;
    if !found.status.success() {
        return None;
    }
    let path = String::from_utf8(found.stdout).ok()?;
    Some(PathBuf::from(path.trim()))
}

fn work_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("nts-jvm-{name}"));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("temp dir");
    dir
}

/// One class with a `main`, built, verified and run. Returns its stdout.
///
/// `locals` is the whole slot table including slot 0, which is `main`'s
/// `String[]`; `fill` writes the body after the prologue that assigns every
/// other slot.
fn run_main(
    name: &str,
    locals: Vec<VType>,
    fill: impl FnOnce(&mut Code, &mut Pool, &Origin),
) -> Option<String> {
    let java = java_home_bin("java")?;
    let origin = origin();
    let mut pool = Pool::new();
    let max_locals = locals.iter().map(VType::slots).sum();
    let mut code = Code::new(locals, max_locals);
    // Slot 0 is the argument array and arrives assigned.
    code.initialize_locals(&origin, 1);
    fill(&mut code, &mut pool, &origin);
    code.ret(&origin, None);
    let body = code.finish(&pool).expect("a body the emitter could finish");
    let listing = text::listing(&body);

    let mut class = ClassBuilder::new(name, "java/lang/Object");
    class.source_file = Some(format!("{name}.ts"));
    class
        .default_constructor(&origin, &mut pool)
        .expect("<init>");
    class.method(
        access::PUBLIC | access::STATIC,
        "main",
        "([Ljava/lang/String;)V",
        Some(body),
    );
    let built = class.build(pool).expect("a class the emitter could build");

    let dir = work_dir(name);
    std::fs::write(dir.join(built.path()), &built.bytes).expect("write the class");
    let output = nts_jvm_emitter::toolchain::command(java)
        .arg("-Xverify:all")
        // Two JVMs starting at once contend for the hsperfdata file and the
        // loser prints a warning -- on *stdout*, which is what this test
        // compares. The program was right and the capture was wrong. Killing
        // the contention at the source beats trimming the output, which would
        // make the test tolerant of anything else the JVM decides to say.
        // `System.out` encodes with the caller's locale, so under `LC_ALL=C`
        // the literal test's `é` and astral character came out as `?` and it
        // failed in a gate run that had exported the locale. The program was
        // right and the capture was wrong, again: name the encoding, for the
        // property JDK 19 reads and the one before it read, rather than trust
        // the environment.
        .arg("-Dstdout.encoding=UTF-8")
        .arg("-Dsun.stdout.encoding=UTF-8")
        .arg("-cp")
        .arg(&dir)
        .arg(name)
        .output()
        .expect("run java");
    assert!(
        output.status.success(),
        "`{name}` did not run:\n{}\n--- listing ---\n{listing}",
        String::from_utf8_lossy(&output.stderr)
    );
    Some(String::from_utf8_lossy(&output.stdout).trim().to_owned())
}

/// `System.out.println(value)`, for whichever overload the descriptor names.
fn println(code: &mut Code, pool: &mut Pool, origin: &Origin, descriptor: &str) {
    code.invoke_virtual(
        origin,
        pool,
        "java/io/PrintStream",
        "println",
        &format!("({descriptor})V"),
    );
}

fn out(code: &mut Code, pool: &mut Pool, origin: &Origin) {
    code.get_static(
        origin,
        pool,
        "java/lang/System",
        "out",
        "Ljava/io/PrintStream;",
    );
}

const ARGS: &str = "[Ljava/lang/String;";

#[test]
fn prints_a_constant() {
    let Some(stdout) = run_main(
        "Constant",
        vec![VType::Object(ARGS.into())],
        |code, pool, o| {
            out(code, pool, o);
            code.const_int(o, pool, 7);
            println(code, pool, o, "I");
        },
    ) else {
        return;
    };
    assert_eq!(stdout, "7");
}

#[test]
fn arithmetic_on_doubles() {
    let Some(stdout) = run_main(
        "Arith",
        vec![VType::Object(ARGS.into())],
        |code, pool, o| {
            out(code, pool, o);
            code.const_double(o, pool, 2.5);
            code.const_double(o, pool, 4.0);
            code.arithmetic(o, insn::MUL, Kind::Double);
            code.const_double(o, pool, 1.0);
            code.arithmetic(o, insn::SUB, Kind::Double);
            println(code, pool, o, "D");
        },
    ) else {
        return;
    };
    assert_eq!(stdout, "9.0");
}

#[test]
fn a_counted_loop_verifies_and_sums() {
    // The first test with branches, so the first with a `StackMapTable`. Every
    // block boundary here is a frame, and a wrong offset delta is a verifier
    // rejection rather than a wrong answer -- which is the property that makes
    // this cheap to get right.
    let locals = vec![
        VType::Object(ARGS.into()),
        VType::Integer, // the counter
        VType::Integer, // the total
    ];
    let Some(stdout) = run_main("Loop", locals, |code, pool, o| {
        let head = code.label();
        let done = code.label();
        code.goto(o, head);
        code.bind(head);
        code.load(o, Kind::Int, 1);
        code.const_int(o, pool, 10);
        code.branch_int(o, Compare::Ge, done);
        code.load(o, Kind::Int, 2);
        code.load(o, Kind::Int, 1);
        code.arithmetic(o, insn::ADD, Kind::Int);
        code.store(o, Kind::Int, 2);
        code.load(o, Kind::Int, 1);
        code.const_int(o, pool, 1);
        code.arithmetic(o, insn::ADD, Kind::Int);
        code.store(o, Kind::Int, 1);
        code.goto(o, head);
        code.bind(done);
        out(code, pool, o);
        code.load(o, Kind::Int, 2);
        println(code, pool, o, "I");
    }) else {
        return;
    };
    assert_eq!(stdout, "45", "0 through 9");
}

#[test]
fn a_loop_at_the_first_instruction_verifies() {
    // Every slot is a parameter, so no prologue stands before the loop and its
    // head is offset zero -- where the entry frame is implicit and a branch
    // still needs one written.
    let Some(stdout) = run_main(
        "LoopAtStart",
        vec![VType::Object(ARGS.into())],
        |code, pool, o| {
            let head = code.label();
            let done = code.label();
            code.bind(head);
            code.load(o, Kind::Ref, 0);
            code.branch_present(o, false, done);
            out(code, pool, o);
            code.const_int(o, pool, 1);
            println(code, pool, o, "I");
            code.const_null(o);
            code.store(o, Kind::Ref, 0);
            code.goto(o, head);
            code.bind(done);
        },
    ) else {
        return;
    };
    assert_eq!(stdout, "1", "once with the arguments and once without");
}

#[test]
fn a_wide_local_is_one_frame_entry_and_two_slots() {
    // JVMS 4.7.4: a `Long` entry stands for the slot after it too. Counting
    // slots where the format counts entries shifts every later local by one,
    // and the verifier reports it far from the cause -- so this is the test
    // that pins the rule.
    let locals = vec![
        VType::Object(ARGS.into()),
        VType::Long,    // slots 1 and 2
        VType::Double,  // slots 3 and 4
        VType::Integer, // slot 5
    ];
    let Some(stdout) = run_main("Wide", locals, |code, pool, o| {
        code.const_long(o, pool, 4_000_000_000);
        code.store(o, Kind::Long, 1);
        code.const_double(o, pool, 0.5);
        code.store(o, Kind::Double, 3);
        code.const_int(o, pool, 3);
        code.store(o, Kind::Int, 5);
        // A branch, so a frame gets written and the entry/slot rule is checked.
        let done = code.label();
        code.load(o, Kind::Int, 5);
        code.branch_zero(o, Compare::Eq, done);
        code.bind(done);
        out(code, pool, o);
        code.load(o, Kind::Long, 1);
        code.convert(o, insn::L2D, Kind::Long, Kind::Double);
        code.load(o, Kind::Double, 3);
        code.arithmetic(o, insn::MUL, Kind::Double);
        println(code, pool, o, "D");
    }) else {
        return;
    };
    assert_eq!(stdout, "2.0E9");
}

#[test]
fn slots_past_255_take_the_wide_prefix() {
    // One slot per SSA value means a large function reaches three digits, and
    // the one-byte operand stops fitting at 256. Deciding that inside the
    // emitter rather than at the call site is why this is not a second code
    // path in the backend.
    let mut locals = vec![VType::Object(ARGS.into())];
    locals.extend(std::iter::repeat_n(VType::Integer, 300));
    let Some(stdout) = run_main("WideSlots", locals, |code, pool, o| {
        code.const_int(o, pool, 42);
        code.store(o, Kind::Int, 299);
        out(code, pool, o);
        code.load(o, Kind::Int, 299);
        println(code, pool, o, "I");
    }) else {
        return;
    };
    assert_eq!(stdout, "42");
}

#[test]
fn negative_zero_is_not_zero() {
    // `dconst_0` pushes `+0.0`, and `-0.0 == 0.0` is true in Rust as in
    // JavaScript -- so a value comparison in `const_double` would emit the
    // wrong constant and `1 / -0` would print `Infinity`.
    let Some(stdout) = run_main(
        "NegZero",
        vec![VType::Object(ARGS.into())],
        |code, pool, o| {
            out(code, pool, o);
            code.const_double(o, pool, 1.0);
            code.const_double(o, pool, -0.0);
            code.arithmetic(o, insn::DIV, Kind::Double);
            println(code, pool, o, "D");
        },
    ) else {
        return;
    };
    assert_eq!(stdout, "-Infinity");
}

#[test]
fn nan_comparisons_take_the_form_that_answers_false() {
    // `NaN < 1` and `NaN > 1` must both be false, and `NaN != 1` must be true.
    // Each needs a different `dcmp` form, which is why `branch_float` picks it
    // rather than leaving the pairing to a caller -- the first version of this
    // crate left it to the caller and had the rule backwards.
    let Some(stdout) = run_main(
        "NanCmp",
        vec![VType::Object(ARGS.into())],
        |code, pool, o| {
            for compare in [
                Compare::Lt,
                Compare::Le,
                Compare::Gt,
                Compare::Ge,
                Compare::Eq,
                Compare::Ne,
            ] {
                let taken = code.label();
                let done = code.label();
                code.const_double(o, pool, f64::NAN);
                code.const_double(o, pool, 1.0);
                code.branch_float(o, compare, Kind::Double, taken);
                out(code, pool, o);
                code.const_int(o, pool, 0);
                println(code, pool, o, "I");
                code.goto(o, done);
                code.bind(taken);
                out(code, pool, o);
                code.const_int(o, pool, 1);
                println(code, pool, o, "I");
                code.bind(done);
            }
        },
    ) else {
        return;
    };
    assert_eq!(
        stdout.split_whitespace().collect::<Vec<_>>(),
        ["0", "0", "0", "0", "0", "1"],
        "every relational operator is false against NaN, and `!=` is true"
    );
}

#[test]
fn a_string_literal_survives_modified_utf8() {
    // A literal with a NUL, a two-byte character and an astral one: the three
    // places Java's encoding is not UTF-8. A round trip through the class file
    // and out of `println` checks all three at once.
    let text = "a\u{0}b\u{00e9}c\u{1F600}";
    let Some(stdout) = run_main(
        "Literal",
        vec![VType::Object(ARGS.into())],
        |code, pool, o| {
            out(code, pool, o);
            code.const_string(o, pool, text);
            println(code, pool, o, "Ljava/lang/String;");
        },
    ) else {
        return;
    };
    assert_eq!(stdout.chars().count(), text.chars().count());
    assert!(stdout.ends_with('\u{1F600}'));
}

#[test]
fn arrays_are_allocated_stored_and_measured() {
    let locals = vec![VType::Object(ARGS.into()), VType::Object("[D".into())];
    let Some(stdout) = run_main("Arrays", locals, |code, pool, o| {
        code.const_int(o, pool, 4);
        code.new_array(o, pool, "D");
        code.store(o, Kind::Ref, 1);
        code.load(o, Kind::Ref, 1);
        code.const_int(o, pool, 2);
        code.const_double(o, pool, 1.5);
        code.array_store(o, "D");
        out(code, pool, o);
        code.load(o, Kind::Ref, 1);
        code.const_int(o, pool, 2);
        code.array_load(o, "D");
        code.load(o, Kind::Ref, 1);
        code.array_length(o);
        code.convert(o, insn::I2D, Kind::Int, Kind::Double);
        code.arithmetic(o, insn::MUL, Kind::Double);
        println(code, pool, o, "D");
    }) else {
        return;
    };
    assert_eq!(stdout, "6.0");
}

/// Every narrow primitive array, allocated and then round-tripped.
///
/// The one array test before this used `double`, which is the case a `Kind`
/// gets right. `Kind` is what a value looks like on the **operand stack**,
/// where a boolean, a byte, a char and a short are all `int` -- so `newarray`
/// taking its operand from a `Kind` allocated an `int[]` for every one of them.
/// That verifies on its own; it fails at the first thing that declares `[Z`,
/// which was a runtime helper two crates away and reported as a type mismatch
/// on an `invokestatic`.
///
/// `bastore` on an `int[]` is a verify error, so this test is the check: if the
/// allocation and the element access disagree about width, the JVM says so
/// here, in the crate that decides both.
#[test]
fn a_narrow_array_is_allocated_at_its_own_width() {
    let locals = vec![
        VType::Object(ARGS.into()),
        VType::Object("[Z".into()),
        VType::Object("[B".into()),
        VType::Object("[C".into()),
        VType::Object("[S".into()),
    ];
    let Some(stdout) = run_main("NarrowArrays", locals, |code, pool, o| {
        // (slot, descriptor, the value stored at index 1)
        let each = [(1u16, "Z", 1i32), (2, "B", 7), (3, "C", 65), (4, "S", 300)];
        for (slot, descriptor, value) in each {
            code.const_int(o, pool, 2);
            code.new_array(o, pool, descriptor);
            code.store(o, Kind::Ref, slot);
            code.load(o, Kind::Ref, slot);
            code.const_int(o, pool, 1);
            code.const_int(o, pool, value);
            code.array_store(o, descriptor);
        }
        out(code, pool, o);
        code.const_int(o, pool, 0);
        for (slot, descriptor, _) in each {
            code.load(o, Kind::Ref, slot);
            code.const_int(o, pool, 1);
            code.array_load(o, descriptor);
            code.arithmetic(o, insn::ADD, Kind::Int);
        }
        code.convert(o, insn::I2D, Kind::Int, Kind::Double);
        println(code, pool, o, "D");
    }) else {
        return;
    };
    assert_eq!(stdout, "373.0");
}

/// A handler entry is the one block boundary whose operand stack is not empty.
///
/// Every other frame this emitter writes is `same_frame` over a fixed slot
/// table, because nothing survives a jump. The JVM pushes the caught throwable
/// before transferring control, so a handler's frame is
/// `same_locals_1_stack_item` -- the same locals, one thing on the stack -- and
/// getting that encoding wrong is a `VerifyError` at class load rather than a
/// wrong answer, which is what makes this cheap to be sure of.
///
/// The array access here is deliberately out of range: the JVM's own bounds
/// check is the thing that throws, which is exactly the arrangement the backend
/// wants for a `checked: true` subscript -- no explicit guard on the
/// straight-line path, and the refusal rebuilt in a handler that costs nothing
/// until it runs.
#[test]
fn a_handler_catches_an_out_of_range_access() {
    const AIOOBE: &str = "java/lang/ArrayIndexOutOfBoundsException";
    let locals = vec![
        VType::Object(ARGS.into()),
        VType::Object("[I".into()),
        VType::Integer,
    ];
    let Some(stdout) = run_main("Handler", locals, |code, pool, o| {
        code.const_int(o, pool, 3);
        code.new_array(o, pool, "I");
        code.store(o, Kind::Ref, 1);

        let start = code.label();
        let end = code.label();
        let caught = code.label();
        let done = code.label();
        code.try_catch(start, end, caught, AIOOBE);

        code.bind(start);
        code.load(o, Kind::Ref, 1);
        code.const_int(o, pool, 9); // past the end of a three-element array
        code.array_load(o, "I");
        code.store(o, Kind::Int, 2); // not reached
        code.bind(end);
        code.goto(o, done);

        code.bind_handler(caught, AIOOBE);
        code.pop(o, 1);
        code.const_int(o, pool, 42);
        code.store(o, Kind::Int, 2);

        code.bind(done);
        out(code, pool, o);
        code.load(o, Kind::Int, 2);
        println(code, pool, o, "I");
    }) else {
        return;
    };
    assert_eq!(
        stdout, "42",
        "the handler ran, so the frame and the table verified"
    );
}

#[test]
fn a_generated_class_with_a_field() {
    let Some(java) = java_home_bin("java") else {
        return;
    };
    let origin = origin();
    let mut pool = Pool::new();

    // The value class: one double field, a default constructor, nothing else.
    let mut point = ClassBuilder::new("Point", "java/lang/Object");
    point.field(access::PUBLIC, "x", "D");
    point
        .default_constructor(&origin, &mut pool)
        .expect("<init>");
    // Two classes cannot share a pool -- indices are per class file -- so the
    // second gets its own.
    let point = point.build(pool).expect("build Point");

    let mut pool = Pool::new();
    let locals = vec![VType::Object(ARGS.into()), VType::Object("Point".into())];
    let max_locals = locals.iter().map(VType::slots).sum();
    let mut code = Code::new(locals, max_locals);
    code.initialize_locals(&origin, 1);
    code.new_object(&origin, &mut pool, "Point");
    code.dup(&origin);
    code.invoke_special(&origin, &mut pool, "Point", "<init>", "()V");
    code.store(&origin, Kind::Ref, 1);
    code.load(&origin, Kind::Ref, 1);
    code.const_double(&origin, &mut pool, 2.25);
    code.put_field(&origin, &mut pool, "Point", "x", "D");
    out(&mut code, &mut pool, &origin);
    code.load(&origin, Kind::Ref, 1);
    code.get_field(&origin, &mut pool, "Point", "x", "D");
    println(&mut code, &mut pool, &origin, "D");
    code.ret(&origin, None);
    let body = code.finish(&pool).expect("finish main");

    let mut main = ClassBuilder::new("UsePoint", "java/lang/Object");
    main.default_constructor(&origin, &mut pool)
        .expect("<init>");
    main.method(
        access::PUBLIC | access::STATIC,
        "main",
        "([Ljava/lang/String;)V",
        Some(body),
    );
    let main = main.build(pool).expect("build UsePoint");

    let dir = work_dir("UsePoint");
    for class in [&point, &main] {
        std::fs::write(dir.join(class.path()), &class.bytes).expect("write");
    }
    let output = nts_jvm_emitter::toolchain::command(java)
        .arg("-Xverify:all")
        // Two JVMs starting at once contend for the hsperfdata file and the
        // loser prints a warning -- on *stdout*, which is what this test
        // compares. The program was right and the capture was wrong. Killing
        // the contention at the source beats trimming the output, which would
        // make the test tolerant of anything else the JVM decides to say.
        .arg("-cp")
        .arg(&dir)
        .arg("UsePoint")
        .output()
        .expect("run java");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&output.stdout).trim(), "2.25");
}

#[test]
fn the_listing_agrees_with_javap() {
    // Two independent readings of the same bytes: ours decodes the code array,
    // javap decodes the class file. A disagreement is an encoding bug, which is
    // the whole reason the listing is a decoder rather than a log of what the
    // emitter meant to write.
    let (Some(java), Some(javap)) = (java_home_bin("java"), java_home_bin("javap")) else {
        return;
    };
    let _ = java;
    let origin = origin();
    let mut pool = Pool::new();
    let locals = vec![VType::Object(ARGS.into()), VType::Integer];
    let max_locals = locals.iter().map(VType::slots).sum();
    let mut code = Code::new(locals, max_locals);
    code.initialize_locals(&origin, 1);
    let done = code.label();
    code.const_int(&origin, &mut pool, 300);
    code.store(&origin, Kind::Int, 1);
    code.load(&origin, Kind::Int, 1);
    code.branch_zero(&origin, Compare::Eq, done);
    code.load(&origin, Kind::Int, 1);
    code.const_int(&origin, &mut pool, 7);
    code.arithmetic(&origin, insn::MUL, Kind::Int);
    code.store(&origin, Kind::Int, 1);
    code.bind(done);
    code.ret(&origin, None);
    let body = code.finish(&pool).expect("finish");
    let ours = text::listing(&body);

    let mut class = ClassBuilder::new("Listing", "java/lang/Object");
    class
        .default_constructor(&origin, &mut pool)
        .expect("<init>");
    class.method(
        access::PUBLIC | access::STATIC,
        "main",
        "([Ljava/lang/String;)V",
        Some(body),
    );
    let built = class.build(pool).expect("build");
    let dir = work_dir("Listing");
    std::fs::write(dir.join(built.path()), &built.bytes).expect("write");

    let output = nts_jvm_emitter::toolchain::command(javap)
        .arg("-c")
        .arg("-p")
        .arg(dir.join("Listing.class"))
        .output()
        .expect("run javap");
    assert!(output.status.success(), "javap rejected the class");
    let theirs = String::from_utf8_lossy(&output.stdout);

    // javap prints every method; take the one after `main`, and compare the
    // `offset: mnemonic` pairs rather than the operand rendering, which the two
    // spell differently on purpose.
    let main = theirs
        .split("public static void main(")
        .nth(1)
        .expect("javap printed main");
    let expected: Vec<String> = main
        .lines()
        .filter_map(|line| {
            let (at, rest) = line.trim().split_once(": ")?;
            let at: u16 = at.trim().parse().ok()?;
            let mnemonic = rest.split_whitespace().next()?;
            Some(format!("{at} {mnemonic}"))
        })
        .collect();
    let got: Vec<String> = ours
        .lines()
        .filter_map(|line| {
            let (at, rest) = line.get(1..)?.split_once(": ")?;
            let at: u16 = at.trim().parse().ok()?;
            let mnemonic = rest.split_whitespace().next()?;
            Some(format!("{at} {mnemonic}"))
        })
        .collect();
    assert!(!expected.is_empty(), "javap output was not parsed:\n{main}");
    assert_eq!(got, expected, "\nours:\n{ours}\ntheirs:\n{main}");
}

/// A call through an interface reaches two different implementations.
///
/// The instruction is five bytes where every other invoke is three, and it
/// resolves through a pool tag of its own. Neither of those is checked by the
/// verifier -- a `Methodref` where an `InterfaceMethodref` belongs raises
/// `IncompatibleClassChangeError` at the call, on first execution of that site
/// and never at load -- so this runs the site rather than only building it.
///
/// **The local is typed `Sink` and a `Counting` is stored into it, which is the
/// half that surprises.** JVMS 4.10.1.2 makes any class assignable to any
/// interface without checking, so that store verifies whether or not `Counting`
/// declares the interface. What makes it *work* is the `implements` edge in the
/// class file, and the only thing that would report its absence is this call,
/// at run time. So the assertion that matters is not that the class verifies --
/// it would either way -- but that one call site returns two answers.
#[test]
fn a_call_through_an_interface_reaches_two_implementations() {
    let Some(java) = java_home_bin("java") else {
        return;
    };
    let origin = origin();

    // The interface: abstract, no `SUPER` bit, `java/lang/Object` as super.
    // Its pool needs nothing added -- an abstract method has no body to
    // reference anything from -- so this one is not mutable.
    let pool = Pool::new();
    let mut sink = ClassBuilder::new("Sink", "java/lang/Object");
    sink.access = access::PUBLIC | access::INTERFACE | access::ABSTRACT;
    sink.method(access::PUBLIC | access::ABSTRACT, "write", "(D)D", None);
    let sink = sink.build(pool).expect("build Sink");

    // Two implementers whose answers differ, because a dispatch with one
    // implementation is indistinguishable from a direct call.
    let mut implementers = Vec::new();
    for (name, family, operand) in [
        ("Counting", insn::ADD, 1.0f64),
        ("Doubling", insn::MUL, 2.0f64),
    ] {
        let mut pool = Pool::new();
        let locals = vec![VType::Object(name.into()), VType::Double];
        let max_locals = locals.iter().map(VType::slots).sum();
        let mut code = Code::new(locals, max_locals);
        code.load(&origin, Kind::Double, 1);
        code.const_double(&origin, &mut pool, operand);
        code.arithmetic(&origin, family, Kind::Double);
        code.ret(&origin, Some(Kind::Double));
        let body = code.finish(&pool).expect("finish write");

        let mut class = ClassBuilder::new(name, "java/lang/Object");
        class.interfaces.push("Sink".into());
        class
            .default_constructor(&origin, &mut pool)
            .expect("<init>");
        class.method(access::PUBLIC, "write", "(D)D", Some(body));
        implementers.push(class.build(pool).expect("build implementer"));
    }

    let mut pool = Pool::new();

    // One call site, reached twice. A separate method rather than two
    // `invokeinterface`s inline: two sites could each be right about a
    // different class and the test would still pass.
    let locals = vec![VType::Object("Sink".into())];
    let max_locals = locals.iter().map(VType::slots).sum();
    let mut through = Code::new(locals, max_locals);
    through.load(&origin, Kind::Ref, 0);
    through.const_double(&origin, &mut pool, 2.25);
    through.invoke_interface(&origin, &mut pool, "Sink", "write", "(D)D");
    through.ret(&origin, Some(Kind::Double));
    let through = through.finish(&pool).expect("finish through");

    let locals = vec![VType::Object(ARGS.into()), VType::Object("Sink".into())];
    let max_locals = locals.iter().map(VType::slots).sum();
    let mut code = Code::new(locals, max_locals);
    code.initialize_locals(&origin, 1);
    for name in ["Counting", "Doubling"] {
        code.new_object(&origin, &mut pool, name);
        code.dup(&origin);
        code.invoke_special(&origin, &mut pool, name, "<init>", "()V");
        // Through a `Sink`-typed slot, so the store is the assignment the
        // verifier is being asked about and not merely an argument.
        code.store(&origin, Kind::Ref, 1);
        out(&mut code, &mut pool, &origin);
        code.load(&origin, Kind::Ref, 1);
        code.invoke_static(&origin, &mut pool, "Main", "through", "(LSink;)D");
        println(&mut code, &mut pool, &origin, "D");
    }
    code.ret(&origin, None);
    let body = code.finish(&pool).expect("finish main");

    let mut main = ClassBuilder::new("Main", "java/lang/Object");
    main.default_constructor(&origin, &mut pool)
        .expect("<init>");
    main.method(
        access::PUBLIC | access::STATIC,
        "through",
        "(LSink;)D",
        Some(through),
    );
    main.method(
        access::PUBLIC | access::STATIC,
        "main",
        "([Ljava/lang/String;)V",
        Some(body),
    );
    let main = main.build(pool).expect("build Main");

    let dir = work_dir("InterfaceDispatch");
    for class in [&sink, &implementers[0], &implementers[1], &main] {
        std::fs::write(dir.join(class.path()), &class.bytes).expect("write");
    }
    let output = nts_jvm_emitter::toolchain::command(java)
        .arg("-Xverify:all")
        .arg("-cp")
        .arg(&dir)
        .arg("Main")
        .output()
        .expect("run java");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&output.stdout).trim(), "3.25\n4.5");
}

/// **Can one class implement both `java.util.Map` and `java.util.Set`?**
///
/// `docs/records/notebooks/jvm-interop.md` said no, and said the reason was structural: both
/// declare `remove(Object)`, with return types `V` and `boolean`, "which is a
/// return-type clash the JVM rejects outright".
///
/// The first half is checkable and true -- `javac` refuses
/// `class Both implements Map<Object, Object>, Set<Object>` with "both define
/// remove(Object), but with unrelated return types". But **that is javac's rule
/// and this lane never runs javac.** A JVM method is identified by name *and*
/// descriptor, and a descriptor includes the return type, so two methods
/// differing only there are two methods at the class-file level -- which is how
/// every covariant override gets its bridge.
///
/// So the question the doc answered with "the JVM" has to be put to the JVM.
#[test]
fn a_class_file_may_implement_both_map_and_set() {
    let Some(java) = java_home_bin("java") else {
        eprintln!("SKIP runs: no JDK");
        return;
    };
    let origin = origin();

    let pool = Pool::new();
    let mut both = ClassBuilder::new("Both", "java/lang/Object");
    both.access = access::PUBLIC | access::SUPER | access::ABSTRACT;
    both.interfaces = vec!["java/util/Map".to_owned(), "java/util/Set".to_owned()];
    // The clash itself: one name, two descriptors, both abstract.
    both.method(
        access::PUBLIC | access::ABSTRACT,
        "remove",
        "(Ljava/lang/Object;)Ljava/lang/Object;",
        None,
    );
    both.method(
        access::PUBLIC | access::ABSTRACT,
        "remove",
        "(Ljava/lang/Object;)Z",
        None,
    );
    let built = both.build(pool).expect("a class the emitter could build");

    // A `main` that forces `Both` to be loaded *and linked*. Writing the file
    // and not loading it would test the file system.
    let mut pool = Pool::new();
    let mut code = Code::new(vec![VType::Object(ARGS.into())], 1);
    code.initialize_locals(&origin, 1);
    out(&mut code, &mut pool, &origin);
    code.const_string(&origin, &mut pool, "Both");
    code.invoke_static(
        &origin,
        &mut pool,
        "java/lang/Class",
        "forName",
        "(Ljava/lang/String;)Ljava/lang/Class;",
    );
    code.invoke_virtual(
        &origin,
        &mut pool,
        "java/lang/Class",
        "getName",
        "()Ljava/lang/String;",
    );
    println(&mut code, &mut pool, &origin, "Ljava/lang/String;");
    code.ret(&origin, None);
    let body = code.finish(&pool).expect("a body");

    let mut main = ClassBuilder::new("LoadsBoth", "java/lang/Object");
    main.default_constructor(&origin, &mut pool)
        .expect("<init>");
    main.method(
        access::PUBLIC | access::STATIC,
        "main",
        "([Ljava/lang/String;)V",
        Some(body),
    );
    let runner = main.build(pool).expect("a class");

    let dir = work_dir("both-map-and-set");
    std::fs::write(dir.join(built.path()), &built.bytes).expect("write Both");
    std::fs::write(dir.join(runner.path()), &runner.bytes).expect("write LoadsBoth");
    let output = nts_jvm_emitter::toolchain::command(java)
        .args(["-Xverify:all", "-cp"])
        .arg(&dir)
        .arg("LoadsBoth")
        .output()
        .expect("run java");

    assert!(
        output.status.success(),
        "the JVM rejected it, so the doc's claim holds:\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&output.stdout).trim(), "Both");
}

/// And the case that matters: **concrete**, with each `remove` reached through
/// its own interface.
///
/// The abstract test above proves the class file loads. This one proves the two
/// methods are separately callable -- `invokeinterface` resolves on name *and*
/// descriptor, so the `Map` caller and the `Set` caller reach different code.
/// If that did not hold, loading would be a curiosity rather than a capability.
///
/// Two one-method interfaces rather than `Map` and `Set` themselves, because the
/// question is about the clash and not about the other 25 methods. `javac` is
/// used for the *interfaces*, which it compiles happily -- it only objects to a
/// class implementing both, which is exactly the objection under test.
#[test]
#[expect(clippy::too_many_lines, reason = "over 100 lines once formatted")]
fn both_clashing_methods_are_callable_through_their_own_interfaces() {
    let (Some(java), Some(javac)) = (java_home_bin("java"), java_home_bin("javac")) else {
        eprintln!("SKIP runs: no JDK");
        return;
    };
    let dir = work_dir("clashing-remove");
    std::fs::write(
        dir.join("Pair.java"),
        "public interface Pair {\n\
         \x20   interface Mapish { Object remove(Object k); }\n\
         \x20   interface Setish { boolean remove(Object k); }\n\
         }\n",
    )
    .expect("write");
    let built = nts_jvm_emitter::toolchain::command(&javac)
        .args(["--release", "8", "-d"])
        .arg(&dir)
        .arg(dir.join("Pair.java"))
        .output()
        .expect("javac runs");
    assert!(
        built.status.success(),
        "javac: {}",
        String::from_utf8_lossy(&built.stderr)
    );

    let origin = origin();
    let mut pool = Pool::new();
    let mut both = ClassBuilder::new("Clash", "java/lang/Object");
    both.interfaces = vec!["Pair$Mapish".to_owned(), "Pair$Setish".to_owned()];
    both.default_constructor(&origin, &mut pool)
        .expect("<init>");

    // `Object remove(Object)` returns the string "from-map".
    let mut code = Code::new(
        vec![
            VType::Object("Clash".into()),
            VType::Object("java/lang/Object".into()),
        ],
        2,
    );
    code.initialize_locals(&origin, 2);
    code.const_string(&origin, &mut pool, "from-map");
    code.ret(&origin, Some(Kind::Ref));
    let map_body = code.finish(&pool).expect("a body");
    both.method(
        access::PUBLIC,
        "remove",
        "(Ljava/lang/Object;)Ljava/lang/Object;",
        Some(map_body),
    );

    // `boolean remove(Object)` returns true. Same name, same argument, and the
    // JVM keeps them apart because the descriptors differ.
    let mut code = Code::new(
        vec![
            VType::Object("Clash".into()),
            VType::Object("java/lang/Object".into()),
        ],
        2,
    );
    code.initialize_locals(&origin, 2);
    code.const_int(&origin, &mut pool, 1);
    code.ret(&origin, Some(Kind::Int));
    let set_body = code.finish(&pool).expect("a body");
    both.method(
        access::PUBLIC,
        "remove",
        "(Ljava/lang/Object;)Z",
        Some(set_body),
    );
    let clash = both.build(pool).expect("a class");

    // A caller that reaches each through its own interface type.
    let mut pool = Pool::new();
    // The receiver goes to a local rather than being juggled on the stack: the
    // point here is which method each `invokeinterface` reaches, not stack
    // gymnastics.
    let mut code = Code::new(
        vec![VType::Object(ARGS.into()), VType::Object("Clash".into())],
        2,
    );
    code.initialize_locals(&origin, 1);
    code.new_object(&origin, &mut pool, "Clash");
    code.dup(&origin);
    code.invoke_special(&origin, &mut pool, "Clash", "<init>", "()V");
    code.store(&origin, Kind::Ref, 1);

    out(&mut code, &mut pool, &origin);
    code.load(&origin, Kind::Ref, 1);
    code.const_null(&origin);
    code.invoke_interface(
        &origin,
        &mut pool,
        "Pair$Mapish",
        "remove",
        "(Ljava/lang/Object;)Ljava/lang/Object;",
    );
    code.invoke_virtual(
        &origin,
        &mut pool,
        "java/lang/Object",
        "toString",
        "()Ljava/lang/String;",
    );
    code.load(&origin, Kind::Ref, 1);
    code.const_null(&origin);
    code.invoke_interface(
        &origin,
        &mut pool,
        "Pair$Setish",
        "remove",
        "(Ljava/lang/Object;)Z",
    );
    code.invoke_static(
        &origin,
        &mut pool,
        "java/lang/String",
        "valueOf",
        "(Z)Ljava/lang/String;",
    );
    code.invoke_virtual(
        &origin,
        &mut pool,
        "java/lang/String",
        "concat",
        "(Ljava/lang/String;)Ljava/lang/String;",
    );
    println(&mut code, &mut pool, &origin, "Ljava/lang/String;");
    code.ret(&origin, None);
    let body = code.finish(&pool).expect("a body");

    let mut main = ClassBuilder::new("CallsBoth", "java/lang/Object");
    main.default_constructor(&origin, &mut pool)
        .expect("<init>");
    main.method(
        access::PUBLIC | access::STATIC,
        "main",
        "([Ljava/lang/String;)V",
        Some(body),
    );
    let runner = main.build(pool).expect("a class");

    std::fs::write(dir.join(clash.path()), &clash.bytes).expect("write Clash");
    std::fs::write(dir.join(runner.path()), &runner.bytes).expect("write CallsBoth");
    let output = nts_jvm_emitter::toolchain::command(java)
        .args(["-Xverify:all", "-cp"])
        .arg(&dir)
        .arg("CallsBoth")
        .output()
        .expect("run java");
    assert!(
        output.status.success(),
        "dispatch through one of the two failed:\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&output.stdout).trim(),
        "from-maptrue"
    );
}
