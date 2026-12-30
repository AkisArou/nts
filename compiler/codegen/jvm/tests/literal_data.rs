use crate::common;

#[path = "../../common/test-support/literal_data.rs"]
mod fixture;

#[test]
fn large_constant_array_construction_verifies_and_keeps_fresh_children() {
    for control in [None, Some(269)] {
        check(control);
    }
}

fn check(control: Option<usize>) {
    let dir = fixture::project(control);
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
            .any(|class| class.path().contains("/literal/Builder$matrix$")),
        control.is_none(),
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
        r#"
class Drive {
    public static void main(String[] args) {
        System.out.println((long)nts.gen.Program.work(2));
    }
}
"#,
    )
    .expect("write driver");
    let java = common::tool("java").expect("JDK required");
    let output = nts_codegen_jvm::toolchain::command(java)
        .args(["-Xverify:all", "-cp", &classpath])
        .arg(dir.join("Drive.java"))
        .output()
        .expect("Java driver");
    assert!(output.status.success(), "{output:?}");
    assert_eq!(output.stdout, fixture::oracle(&dir));
}
