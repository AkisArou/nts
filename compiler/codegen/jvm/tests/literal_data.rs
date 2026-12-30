use crate::common;
use std::fmt::Write as _;

#[path = "../../common/test-support/literal_data.rs"]
mod fixture;

#[test]
fn large_constant_array_construction_verifies_and_keeps_fresh_children() {
    for control in [None, Some(269)] {
        check(&fixture::project(control), "matrix", control.is_none());
    }
}

#[test]
fn large_constant_records_verify_and_keep_their_own_keys() {
    for control in [false, true] {
        check(&fixture::record_project(control), "records", !control);
    }
}

#[test]
fn large_constant_array_can_exceed_a_constant_pool_of_doubles() {
    for length in [32, 33_000] {
        let mut source = String::from("export function values(): number[] { return [\n");
        for value in 0..length {
            let _ = write!(source, "{value}.25,");
        }
        let _ = writeln!(
            source,
            "]; }}\nexport function work(n: number): number {{\n\
             const data = values();\nreturn data[n] + data[{}] - 0.5;\n}}",
            length - 1
        );
        check(
            &fixture::write_project("literal-pool", &source),
            "values",
            length > 32,
        );
    }
}

fn check(dir: &crate::scratch::ScratchDir, site: &str, compact: bool) {
    let snapshot = fixture::frontend()
        .snapshot(&dir.join("tsconfig.json"))
        .expect("capture");
    assert!(!snapshot.has_errors(), "{:?}", snapshot.diagnostics);
    let prepared = common::prepare(&snapshot).expect("prepare");
    assert!(
        prepared.diagnostics.is_empty(),
        "{:?}",
        prepared.diagnostics
    );
    let result = nts_codegen_jvm::emit(&prepared.program);
    assert!(result.is_complete(), "{:?}", result.diagnostics);
    assert_eq!(
        result
            .classes
            .iter()
            .any(|class| class.path().contains(&format!("/Program-literal${site}$"))),
        compact,
    );
    for class in result.classes {
        let path = dir.join(class.path());
        std::fs::create_dir_all(path.parent().expect("class directory"))
            .expect("create class directory");
        std::fs::write(path, class.bytes).expect("write class");
    }
    let jar = dir.join(nts_codegen_jvm::RUNTIME_JAR_NAME);
    std::fs::write(&jar, nts_codegen_jvm::runtime_jar().as_ref()).expect("write runtime");
    let classpath = format!("{dir}:{jar}");
    std::fs::write(
        dir.join("Drive.java"),
        r"
class Drive {
    public static void main(String[] args) {
        System.out.println((long)nts.gen.Program.work(2));
    }
}
",
    )
    .expect("write driver");
    let java = common::tool("java").expect("JDK required");
    let output = nts_codegen_jvm::toolchain::command(java)
        .args(["-Xverify:all", "-cp", &classpath])
        .arg(dir.join("Drive.java"))
        .output()
        .expect("Java driver");
    assert!(output.status.success(), "{output:?}");
    assert_eq!(output.stdout, fixture::oracle(dir));
}
