use crate::scratch::ScratchDir;
use camino::Utf8Path;
use nts_frontend_ts::Frontend;
use std::fmt::Write as _;
use std::process::Command;

pub(super) fn project(control: Option<usize>) -> ScratchDir {
    let root = Utf8Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../..")
        .canonicalize_utf8()
        .expect("workspace root");
    let dir = ScratchDir::in_target("literal-array");
    let mut source = String::from(
        "let seen = 0;\nfunction mark(n: number) { seen++; return n; }\n\
         export function matrix(): number[][] { return [\n",
    );
    for row in 0..270 {
        let last = if control == Some(row) {
            format!("mark({row})")
        } else {
            row.to_string()
        };
        let _ = writeln!(source, "[{row},-0,NaN,9007199254740993,{last}],");
    }
    source.push_str(
        "]; }\nexport function work(n: number): number {\n\
         const first = matrix();\nconst second = matrix();\nfirst[n][0] = 77;\n\
         const zero = 1 / second[n][1] === -Infinity;\n\
         const nan = Number.isNaN(second[n][2]);\n\
         const wide = second[n][3] === 9007199254740992;\n\
         return first[n][0] + second[n][0] + second[269][4] + 1000 * seen\n\
             + (zero && nan && wide ? 1 : 0);\n}\n",
    );
    std::fs::write(dir.join("main.ts"), source).expect("fixture source");
    std::fs::write(
        dir.join("tsconfig.json"),
        format!(r#"{{"extends":"{root}/tsconfig.fixtures.json","files":["main.ts"]}}"#),
    )
    .expect("fixture config");
    std::fs::write(
        dir.join("drive.mjs"),
        "import {work} from './main.ts'; console.log(work(2));\n",
    )
    .expect("node driver");
    dir
}

pub(super) fn frontend() -> Frontend {
    Frontend::new(env!("CARGO_MANIFEST_DIR")).with_checkers(std::num::NonZeroU16::MIN)
}

pub(super) fn oracle(dir: &ScratchDir) -> Vec<u8> {
    let output = Command::new("node")
        .arg(dir.join("drive.mjs"))
        .output()
        .expect("node oracle");
    assert!(output.status.success(), "{output:?}");
    output.stdout
}
