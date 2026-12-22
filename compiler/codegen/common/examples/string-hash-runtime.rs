//! Regenerate the private C hash primitives from their shared definition.
use nts_codegen_common::string_hash::{BEGIN, END, runtime_source};
use std::{fs, path::Path};

#[path = "../../c/src/emit/support/runtime_files.rs"]
mod runtime_files;

fn main() {
    let [(name, _)] = runtime_files::TOPICS
        .iter()
        .filter(|(_, source)| source.contains(BEGIN))
        .copied()
        .collect::<Vec<_>>()[..]
    else {
        panic!("one runtime fragment must own the generated hash block");
    };
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../../runtime/c")
        .join(name);
    let mut source = fs::read_to_string(&path).expect("read C runtime");
    let begin = source.find(BEGIN).expect("generated hash block begins");
    let end = source.find(END).expect("generated hash block ends") + END.len() + 1;
    source.replace_range(begin..end, &runtime_source());
    fs::write(&path, source).expect("write C runtime");
}
