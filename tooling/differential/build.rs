use std::collections::BTreeSet;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::{env, fs};

#[path = "oracle-recipe-paths.rs"]
mod oracle_recipe_paths;
use oracle_recipe_paths::{SOURCE, inputs};

fn main() {
    let root = PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").expect("Cargo package directory"));
    let output = PathBuf::from(env::var_os("OUT_DIR").expect("Cargo build output directory"));
    let source = fs::read_to_string(root.join(SOURCE)).expect("read oracle-runtime.ts");
    let mut paths = BTreeSet::new();
    let execution = inputs(&root, &source, "EXECUTION_INPUTS", '[', ']', &mut paths);
    let recipe = inputs(&root, &source, "RECIPE_INPUTS", '{', '}', &mut paths);

    let mut rust = String::from("pub(super) const EXECUTION_FILES: &[(&str, &[u8])] = &[\n");
    for (_, asset) in execution {
        writeln!(rust, "    {},", embedded(asset)).expect("write Rust source");
    }
    rust.push_str("];\n");
    for (role, asset) in &recipe {
        writeln!(
            rust,
            "pub(super) const {role}: (&str, &[u8]) = {};",
            embedded(asset)
        )
        .expect("write Rust source");
    }
    rust.push_str("pub(super) const RECIPE_FILES: &[(&str, &[u8])] = &[\n");
    for (role, _) in recipe {
        writeln!(rust, "    {role},").expect("write Rust source");
    }
    rust.push_str("];\n");
    paths.insert(SOURCE);
    for path in paths {
        println!("cargo:rerun-if-changed={path}");
    }

    // The code that runs node for a plan. The plan names it by this text, so an
    // answer kept from another build is taken only where that code is the same.
    let mut sources = BTreeSet::new();
    rust_sources(&root.join("src"), &mut sources);
    rust.push_str("pub(super) const SUPERVISOR_FILES: &[(&str, &[u8])] = &[\n");
    for path in sources {
        let asset = path.strip_prefix(&root).expect("a source of this package");
        let asset = asset.to_str().expect("a source path in UTF-8");
        writeln!(rust, "    {},", embedded(asset)).expect("write Rust source");
    }
    rust.push_str("];\n");
    println!("cargo:rerun-if-changed=src");
    fs::write(output.join("oracle_inputs.rs"), rust).expect("write generated oracle inputs");
}

fn rust_sources(directory: &Path, found: &mut BTreeSet<PathBuf>) {
    for entry in fs::read_dir(directory).expect("list this package's sources") {
        let path = entry.expect("list this package's sources").path();
        if path.is_dir() {
            rust_sources(&path, found);
        } else {
            found.insert(path);
        }
    }
}

fn embedded(asset: &str) -> String {
    format!("({asset:?}, include_bytes!(concat!(env!(\"CARGO_MANIFEST_DIR\"), \"/{asset}\")))")
}
