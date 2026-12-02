//! The callback ABI, which is written in two places and must be one.
//!
//! `types::CALLBACKS` maps a descriptor to the `nts.rt` interface a generated
//! class of that shape implements; the interfaces themselves are Java. Nothing
//! but this makes the two agree, and the disagreement is silent in the worst
//! way: an interface with the wrong parameter list still compiles, still
//! verifies, and still *loads* -- because the JVM checks conformance at the
//! call rather than at the boundary -- so the first symptom is an
//! `AbstractMethodError` from inside a provider, at run time, on whichever
//! platform ran first.
//!
//! Reads the Java sources rather than the jar, so it runs without a JDK: what
//! is being checked is a claim two files make about each other.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::path::Path;

fn source(interface: &str) -> String {
    let file = interface.rsplit('/').next().unwrap();
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../../runtime/jvm/src/nts/rt")
        .join(format!("{file}.java"));
    std::fs::read_to_string(&path).unwrap_or_else(|_| {
        panic!(
            "{} is named by \
         `types::CALLBACKS` and does not exist -- the table is the ABI, so an \
         entry with no interface behind it is a call that will not link",
            path.display()
        )
    })
}

/// The JVM descriptor of a Java parameter list, in the small vocabulary these
/// interfaces are allowed to use.
///
/// Deliberately not a Java parser. It handles exactly the types a callback
/// parameter may have and *panics* on anything else, so a future interface
/// taking a type this does not know fails here -- where the message says the
/// vocabulary needs extending -- rather than being skipped and silently
/// unchecked, which is how a drift test becomes decoration.
fn descriptor_of(declaration: &str) -> String {
    let mut spelled = String::from("(");
    let inside = declaration
        .split_once('(')
        .and_then(|(_, rest)| rest.split_once(')'))
        .expect("a `call` declaration")
        .0;
    for parameter in inside.split(',').map(str::trim).filter(|p| !p.is_empty()) {
        let ty = parameter
            .split_whitespace()
            .next()
            .expect("a parameter type");
        spelled.push_str(match ty {
            "double" => "D",
            "int" => "I",
            "boolean" => "Z",
            "byte[]" => "[B",
            "String" => "Ljava/lang/String;",
            "NtsValue" => "Lnts/rt/NtsValue;",
            other => panic!(
                "`{other}` is not in the vocabulary this test knows how to spell; \
                 add it here rather than leaving the entry unchecked"
            ),
        });
    }
    spelled.push(')');
    spelled.push_str(if declaration.contains("void call") {
        "V"
    } else {
        "?"
    });
    spelled
}

#[test]
fn every_callback_interface_has_the_shape_the_table_claims() {
    for &(descriptor, interface) in nts_codegen_jvm::types::CALLBACKS {
        let java = source(interface);
        assert!(
            java.contains(&format!(
                "public interface {}",
                interface.rsplit('/').next().unwrap()
            )),
            "{interface} is named by the callback table and is not an interface -- a \
             generated class can extend only one base, so a callback shape that is a \
             class can never be attached to a closure that already has one"
        );
        let declarations: Vec<&str> = java
            .lines()
            .map(str::trim)
            .filter(|line| line.contains(" call("))
            .collect();
        assert_eq!(
            declarations.len(),
            1,
            "{interface} declares {} methods named `call`; the ABI is one shape per \
             interface, and an overload would make the descriptor ambiguous at exactly \
             the place the table says it is not",
            declarations.len()
        );
        assert_eq!(
            descriptor_of(declarations[0]),
            descriptor,
            "{interface} declares `{}`, which is not the descriptor the table gives it",
            declarations[0]
        );
    }
}

#[test]
fn the_table_is_a_function_in_both_directions() {
    let mut shapes: Vec<&str> = nts_codegen_jvm::types::CALLBACKS
        .iter()
        .map(|&(s, _)| s)
        .collect();
    let before = shapes.len();
    shapes.sort_unstable();
    shapes.dedup();
    assert_eq!(before, shapes.len(), "two interfaces claim one descriptor");
    let mut names: Vec<&str> = nts_codegen_jvm::types::CALLBACKS
        .iter()
        .map(|&(_, n)| n)
        .collect();
    names.sort_unstable();
    names.dedup();
    assert_eq!(
        before,
        names.len(),
        "one interface is claimed for two descriptors, so a class implementing it \
         would have to declare both and the second would be an overload the ABI \
         cannot resolve"
    );
    // The predicate the call site uses to decide whether an argument may be
    // coerced, asked about every entry it is supposed to accept. Written twice
    // -- once as a table and once as a string test -- so this is where they
    // are held together.
    for &(_, interface) in nts_codegen_jvm::types::CALLBACKS {
        assert!(
            nts_codegen_jvm::types::is_callback_interface(&format!("L{interface};")),
            "{interface} is in the table and `is_callback_interface` says it is not, so \
             an argument declared as it would be pushed uncoerced"
        );
    }
    assert!(!nts_codegen_jvm::types::is_callback_interface(
        "Ljava/lang/Object;"
    ));
    assert!(!nts_codegen_jvm::types::is_callback_interface(
        "Lnts/rt/NtsResumable;"
    ));
}

#[test]
fn a_java_callback_reads_its_fixed_arguments_from_a_supplied_spread() {
    let dir = crate::scratch::ScratchDir::in_target("callback-supplied-spread");
    let fixture_config = crate::repo_input::file("tsconfig.fixtures.json");
    std::fs::write(
        dir.join("main.ts"),
        r"
type Fixed = (x: number) => void;
type Variadic = (...xs: number[]) => void;
function observe(...xs: number[]): void { console.log(xs.length); }
export function drive(callback: Fixed, value: number): void {
  const handlers: Variadic[] = [callback, observe];
  const args = [value];
  handlers[0](...args);
  handlers[1](...args);
}
export function driveFixed(callback: Fixed, value: number): void {
  callback(value);
}
",
    )
    .unwrap();
    // A bare "tsconfig.json" literal here names compiler/codegen/jvm/tsconfig.json.
    let config = dir.join("supplied-spread.tsconfig.json");
    std::fs::write(
        &config,
        format!(
            "{{\"extends\":\"{}\",\"files\":[\"main.ts\"]}}",
            fixture_config.display()
        ),
    )
    .unwrap();
    let snapshot = nts_frontend_ts::Frontend::new(dir.as_path())
        .with_checkers(std::num::NonZeroU16::MIN)
        .snapshot(&config)
        .unwrap();
    assert!(!snapshot.has_errors(), "{:?}", snapshot.diagnostics);
    let prepared = crate::common::prepare(&snapshot).unwrap();
    let emitted = nts_codegen_jvm::emit(&prepared.program);
    assert!(emitted.is_complete(), "{:?}", emitted.diagnostics);
    for class in emitted.classes {
        let path = dir.join(class.path());
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, class.bytes).unwrap();
    }
    std::fs::write(dir.join("nts-runtime.jar"), nts_codegen_jvm::runtime_jar()).unwrap();
    std::fs::write(
        dir.join("Driver.java"),
        r#"public class Driver {
             public static void main(String[] args) {
               nts.gen.Program.driveFixed(x -> System.out.println("fixed=" + x), 3);
               nts.gen.Program.drive(x -> System.out.println("spread=" + x), 3);
             }
           }"#,
    )
    .unwrap();
    for (tool, args) in [
        ("javac", vec!["-cp", ".:nts-runtime.jar", "Driver.java"]),
        (
            "java",
            vec!["-Xverify:all", "-cp", ".:nts-runtime.jar", "Driver"],
        ),
    ] {
        let result = nts_codegen_jvm::toolchain::command(crate::common::tool(tool).unwrap())
            .args(args)
            .current_dir(&dir)
            .output()
            .unwrap();
        assert!(
            result.status.success(),
            "{tool}: {}",
            String::from_utf8_lossy(&result.stderr)
        );
        if tool == "java" {
            assert_eq!(result.stdout, b"fixed=3.0\nspread=3.0\n1\n");
        }
    }
}
