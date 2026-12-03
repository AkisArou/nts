//! What a Java caller can reach, and what it deliberately cannot.
//!
//! Two access flags decide the whole published surface, and both were measured
//! before being relied on:
//!
//! - **Fields are package-private**, so `hir::fields`'s narrowing stays sound
//!   once an object reaches Java. `field_visibility.rs` covers that.
//! - **A method's static is `access::SYNTHETIC` exactly when an instance method
//!   replaces it.** `Session$bump` is not something a caller should type -- `$`
//!   is the JVM's own mark for a generated name -- and `javac` *refuses to
//!   reference* a synthetic member rather than merely hiding it. So the flag is
//!   safe only because `member_forwarders` gives Java `s.bump()` instead, and
//!   the two must move together or TypeScript becomes uncallable from Java.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use camino::{Utf8Path, Utf8PathBuf};
use nts_core::hir;
use nts_frontend_ts::Frontend;
use nts_jvm_emitter::{class::access, read};
use std::path::{Path, PathBuf};

use crate::common;

fn repository() -> PathBuf {
    let from = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
    from.canonicalize().unwrap_or(from)
}

/// Emit `tests/interop/ts-from-java`, which exists to be read from Java.
/// The program both helpers below are about, prepared once.
///
/// Shared rather than duplicated because the two answers must be about the same
/// build: a test asserting the surface and a test asserting the pool disagreeing
/// about which project or which provider they compiled would be two results
/// nobody could compare.
fn prepared() -> hir::Program {
    let tsconfig = Utf8PathBuf::from_path_buf(
        repository()
            .join("tests/interop/ts-from-java/tsconfig.json")
            .canonicalize()
            .expect("the project is checked in"),
    )
    .expect("a UTF-8 path");

    let snapshot = Frontend::new(env!("CARGO_MANIFEST_DIR"))
        .with_checkers(std::num::NonZeroU16::MIN)
        .snapshot(&tsconfig)
        .expect("snapshot");
    assert!(!snapshot.has_errors(), "ts-from-java should typecheck");
    let prepared = common::prepare(&snapshot).expect("prepared HIR should verify");
    prepared.program
}

/// The emitted classes as bytes, for a question about the constant pool.
fn emitted_bytes() -> Vec<(String, Vec<u8>)> {
    let program = prepared();
    nts_codegen_jvm::emit(&program)
        .classes
        .iter()
        .map(|class| (class.binary_name.clone(), class.bytes.clone()))
        .collect()
}

fn emitted() -> Vec<read::ClassFile> {
    let program = prepared();
    nts_codegen_jvm::emit(&program)
        .classes
        .iter()
        .map(|class| read::class_file(&class.bytes).expect("our own output parses"))
        .collect()
}

/// **Proven to fail in both directions**, because a test that only rejects one
/// kind of wrong is half a test. Sabotaged on 2026-09-13:
///
/// | the rule replaced by | fails on |
/// | --- | --- |
/// | `let synthetic = 0` -- nothing marked | *a replaced static is synthetic* |
/// | `let synthetic = access::SYNTHETIC` -- everything marked | *a free function is the API* |
///
/// The second is the one worth having. Marking every static is the obvious
/// simplification, it passes the first assertion, and it makes every free
/// function in the program uncallable from Java -- silently, because
/// `javac` reports a missing symbol rather than a visibility error.
#[test]
fn a_methods_static_is_synthetic_and_a_free_functions_is_not() {
    let classes = emitted();
    let program = classes
        .iter()
        .find(|class| class.binary_name == "nts/gen/Program")
        .expect("a Program class");

    let flags = |name: &str| {
        program
            .methods
            .iter()
            .find(|m| m.name == name)
            .map(|m| m.access)
    };

    // A class method's static: public, static, and **synthetic**, because
    // `Session.bump()` is the API and this is the implementation.
    let bump = flags("Session$bump").expect("Session$bump");
    assert!(bump & access::STATIC != 0, "still a static");
    assert!(
        bump & access::SYNTHETIC != 0,
        "a replaced static is synthetic, so `javac` refuses `Program.Session$bump(s)`"
    );

    // **The control, and it is the half that matters.** A free function has no
    // forwarder, so `Program.greet(...)` IS its API and marking it synthetic
    // would make it uncallable. A rule that marked every static would pass the
    // assertion above and break every free function in the program.
    let greet = flags("greet").expect("greet");
    assert!(
        greet & access::STATIC != 0 && greet & access::PUBLIC != 0,
        "public static"
    );
    assert!(
        greet & access::SYNTHETIC == 0,
        "a free function is the API and must stay referenceable from Java"
    );
}

#[test]
fn a_class_carries_an_instance_method_for_each_of_its_statics() {
    let classes = emitted();
    let session = classes
        .iter()
        .find(|class| class.binary_name == "nts/gen/Session")
        .expect("a Session class");

    for member in ["bump", "hits"] {
        let found = session
            .methods
            .iter()
            .find(|m| m.name == member)
            .unwrap_or_else(|| panic!("Session.{member}()"));
        assert!(found.access & access::PUBLIC != 0, "{member} is public");
        assert!(
            found.access & access::STATIC == 0,
            "{member} is an instance method"
        );
        // The receiver is implicit, so the forwarder takes one fewer argument
        // than the static it calls.
        assert_eq!(
            found.descriptor, "()D",
            "{member} takes no explicit receiver"
        );
    }

    // The control: the class has not simply grown every function. `greet` is a
    // free function and belongs on `Program` alone.
    assert!(
        !session.methods.iter().any(|m| m.name == "greet"),
        "a free function does not become an instance method"
    );
}

/// **Zero interface dispatch on `java.util.Map` or `java.util.Set`**, which
/// `docs/records/notebooks/jvm-interop.md` row 7 calls "zero, by construction".
///
/// Every table operation is a `public static` taking the table as its first
/// argument, so emitted code never calls through the interface -- an interface a
/// class does not call through is itable entries and no instructions.
///
/// **Checked by absence from the constant pool**, which is stronger than
/// counting `invokeinterface` and needs no JDK: a class cannot dispatch on a
/// type it never names, and every `invokeinterface` requires an
/// `InterfaceMethodref` whose class entry is that UTF-8 string. So an emitted
/// class containing neither string cannot reach either interface at all.
///
/// The row became worth asserting rather than believing when `NtsSet` was split
/// off `NtsMap`: a refactor that gives a helper a new receiver type is exactly
/// the kind that turns a static into a virtual call without anyone noticing.
#[test]
fn no_emitted_class_names_a_java_collection_interface() {
    let classes = emitted_bytes();
    assert!(!classes.is_empty(), "ts-from-java emits classes");

    // **The control, because a search that finds nothing proves nothing until it
    // can find something.** `ts-from-java` returns a `Map` and a `Set`, so its
    // `Program` must name the concrete classes even though it names neither
    // interface -- which is the whole claim in one line. Without this, deleting
    // the scan's body would leave the assertion below passing.
    let names = |needle: &str| {
        classes
            .iter()
            .any(|(_, bytes)| bytes.windows(needle.len()).any(|w| w == needle.as_bytes()))
    };
    assert!(
        names("nts/rt/NtsMap"),
        "the emitted code names the concrete Map"
    );
    assert!(
        names("nts/rt/NtsSet"),
        "the emitted code names the concrete Set"
    );

    for (name, bytes) in &classes {
        for interface in ["java/util/Map", "java/util/Set"] {
            assert!(
                !bytes
                    .windows(interface.len())
                    .any(|w| w == interface.as_bytes()),
                "`{name}` names `{interface}` in its constant pool, so it may be dispatching \
                 through the interface where every table operation should be an `invokestatic`"
            );
        }
    }
}

#[test]
fn returned_array_can_be_grown_and_passed_back_by_java() {
    let root = repository();
    for (resize, host, expected) in [
        (
            "export function resize(xs: number[], n: number): number {
                xs.push(Math.pow(n, 0.5));
                return xs.length;
            }",
            "nts.rt.NtsArrayD xs = Program.read();
             nts.rt.NtsArrayD.push(xs, 30);
             System.out.println((int) Program.resize(xs, 20));
             System.out.println(nts.rt.NtsArrayD.count(Program.read()));",
            b"4\n4\n".as_slice(),
        ),
        (
            "",
            "double[] xs = Program.read();
             System.out.println(xs.length);",
            b"2\n".as_slice(),
        ),
    ] {
        let dir = crate::scratch::ScratchDir::in_target("returned-array");
        std::fs::write(
            dir.join("main.ts"),
            format!(
                "let data: number[];
                 export function publish(): void {{ data = [10, 11]; }}
                 export function read(): number[] {{ return data; }}
                 {resize}"
            ),
        )
        .unwrap();
        let config = dir.join("tsconfig.json");
        std::fs::write(
            &config,
            format!(
                r#"{{"extends":"{}/tsconfig.fixtures.json","files":["main.ts"]}}"#,
                root.display()
            ),
        )
        .unwrap();
        run_surface_driver(&config, &dir, host, expected);
    }
}

#[test]
fn arrays_from_published_closures_can_be_passed_back_by_java() {
    let config = Utf8PathBuf::from_path_buf(
        repository().join("tests/interop/java-published-closure-array/tsconfig.json"),
    )
    .unwrap();
    let dir = crate::scratch::ScratchDir::in_target("returned-closure-array");
    let call = nts_codegen_jvm::generated_members::ERASED_CALL;
    let read_field = nts_codegen_jvm::generated_members::storage_field("n:read");
    run_surface_driver(
        &config,
        &dir,
        &format!(
            "Closure0 direct = (Closure0) Program.read();
         System.out.println((int) Program.resize(direct.call(), 20));
         nts.rt.NtsValue missing = nts.rt.NtsValue.UNDEFINED_VALUE;
         nts.rt.NtsArrayD erased = (nts.rt.NtsArrayD) Program.read().{call}(missing, missing).ref;
         System.out.println((int) Program.resize(erased, 20));
         Closure1 field = (Closure1) Program.readHolder().{read_field};
         System.out.println((int) Program.resize(field.call(0), 20));
         Closure2 argument = (Closure2) Program.readArgument().ref;
         if (!Program.accepts(argument)) throw new AssertionError(\"callable argument\");
         System.out.println((int) Program.resize(argument.call(\"argument\"), 20));"
        ),
        b"3\n4\n4\n2\n",
    );
}

#[test]
fn arrays_from_callables_in_closure_results_can_be_passed_back_by_java() {
    let config = Utf8PathBuf::from_path_buf(
        repository().join("tests/interop/java-published-closure-array/tsconfig.nested.json"),
    )
    .unwrap();
    let dir = crate::scratch::ScratchDir::in_target("returned-nested-closure-array");
    let call = nts_codegen_jvm::generated_members::ERASED_CALL;
    let read_field = nts_codegen_jvm::generated_members::storage_field("n:read");
    run_surface_driver(
        &config,
        &dir,
        &format!(
            "nts.rt.NtsValue missing = nts.rt.NtsValue.UNDEFINED_VALUE;
         Closure0 inner = (Closure0) Program.read(true).{call}(missing, missing).ref;
         System.out.println((int) Program.resize((nts.rt.NtsArrayD) (Object) inner.call(\"test\"), 20));
         Holder holder = (Holder) Program.readHolder(true).{call}(missing, missing).ref;
         Closure4 field = (Closure4) holder.{read_field};
         System.out.println((int) Program.resize((nts.rt.NtsArrayD) (Object) field.call(0), 20));"
        ),
        b"3\n4\n",
    );
}

#[test]
fn concrete_callable_results_survive_erased_and_interface_faces() {
    let config = Utf8PathBuf::from_path_buf(
        repository().join("tests/interop/java-published-closure-array/tsconfig.concrete.json"),
    )
    .unwrap();
    let dir = crate::scratch::ScratchDir::in_target("concrete-closure-results");
    let run_field = nts_codegen_jvm::generated_members::storage_field("n:run");
    run_surface_driver(
        &config,
        &dir,
        &format!(
            "Object unknown = ((Closure3) Program.read(true)).call().call(\"test\");
         System.out.println((int) Program.resize((nts.rt.NtsArrayD) unknown, 20));
         Object any = ((Closure7) Program.readAny(true)).call().call(0);
         System.out.println((int) Program.resize((nts.rt.NtsArrayD) any, 20));
         Carrier$Face carrier = ((Closure11) Program.readCarrier(true)).call();
         ArrayCarrier array = (ArrayCarrier) carrier;
         Closure9 run = (Closure9) array.{run_field};
         Object items = ((Closure8) run.call()).call(true);
         System.out.println((int) Program.resize((nts.rt.NtsArrayD) items, 20));
         carrier = ((Closure11) Program.readCarrier(false)).call();
         ScalarCarrier scalar = (ScalarCarrier) carrier;
         Closure10 get = (Closure10) scalar.{run_field};
         System.out.println((int) get.call());"
        ),
        b"3\n4\n5\n7\n",
    );
}

fn run_surface_driver(config: &Utf8Path, dir: &Utf8Path, host: &str, expected: &[u8]) {
    let (Some(javac), Some(java)) = (common::tool("javac"), common::tool("java")) else {
        eprintln!("SKIP java_surface/array_roundtrip: no JDK");
        return;
    };
    let snapshot = Frontend::new(env!("CARGO_MANIFEST_DIR"))
        .with_checkers(std::num::NonZeroU16::MIN)
        .snapshot(config)
        .unwrap();
    assert!(!snapshot.has_errors(), "{:?}", snapshot.diagnostics);
    let emitted = nts_codegen_jvm::emit(&common::prepare(&snapshot).unwrap().program);
    assert!(emitted.is_complete(), "{:?}", emitted.diagnostics);
    for class in emitted.classes {
        let file = dir.join(class.path());
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, class.bytes).unwrap();
    }
    std::fs::write(dir.join("nts-runtime.jar"), nts_codegen_jvm::runtime_jar()).unwrap();
    std::fs::write(
        dir.join("Driver.java"),
        format!(
            "package nts.gen;
             public class Driver {{ public static void main(String[] args) {{
                Program.publish();
                {host}
             }} }}"
        ),
    )
    .unwrap();
    let compiled = nts_codegen_jvm::toolchain::command(&javac)
        .args(["-cp", ".:nts-runtime.jar", "-d", ".", "Driver.java"])
        .current_dir(dir)
        .output()
        .unwrap();
    assert!(
        compiled.status.success(),
        "{}",
        String::from_utf8_lossy(&compiled.stderr)
    );
    let ran = nts_codegen_jvm::toolchain::command(&java)
        .args(["-Xverify:all", "-cp", ".:nts-runtime.jar", "nts.gen.Driver"])
        .current_dir(dir)
        .output()
        .unwrap();
    assert!(
        ran.status.success(),
        "{}",
        String::from_utf8_lossy(&ran.stderr)
    );
    assert_eq!(ran.stdout, expected);
}
