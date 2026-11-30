use std::collections::{BTreeSet, HashSet};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::{env, fs};

const SOURCE: &str = "oracle-runtime.ts";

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
    fs::write(output.join("oracle_inputs.rs"), rust).expect("write generated oracle inputs");
}

fn embedded(asset: &str) -> String {
    format!("({asset:?}, include_bytes!(concat!(env!(\"CARGO_MANIFEST_DIR\"), \"/{asset}\")))")
}

// These two declaration blocks use one literal reader per line. Refuse any
// other form so a new TypeScript declaration cannot silently lose its seal.
fn inputs<'a>(
    root: &Path,
    source: &'a str,
    name: &str,
    open: char,
    close: char,
    paths: &mut BTreeSet<&'a str>,
) -> Vec<(String, &'a str)> {
    let declaration = format!("const {name}");
    let start = format!("{declaration}={open}");
    let end = format!("{close} as const;");
    let lines = || source.lines().map(str::trim).enumerate();
    let mut blocks = lines().filter(|&(_, line)| line.starts_with(&declaration));
    let (first, opening) = blocks.next().unwrap_or_else(|| {
        panic!(
            "{SOURCE}:{}: missing {name} declaration",
            source.lines().count() + 1
        )
    });
    assert_eq!(
        opening,
        start,
        "{SOURCE}:{}: invalid {name} opening",
        first + 1
    );
    if let Some((line, _)) = blocks.next() {
        panic!("{SOURCE}:{}: duplicate {name} declaration", line + 1);
    }

    let mut files = Vec::new();
    let mut roles = HashSet::new();
    for (index, line) in lines().skip(first + 1) {
        let number = index + 1;
        if line == end {
            assert!(!files.is_empty(), "{SOURCE}:{number}: empty {name}");
            return files;
        }
        let invalid = || -> ! { panic!("{SOURCE}:{number}: invalid {name} entry: {line}") };
        let (role, url) = if open == '{' {
            let (key, url) = line.split_once(':').unwrap_or_else(|| invalid());
            assert!(
                !key.is_empty() && key.bytes().all(|byte| byte.is_ascii_alphabetic()),
                "{SOURCE}:{number}: invalid recipe key: {key}"
            );
            let mut role = String::from("RECIPE");
            for (index, byte) in key.bytes().enumerate() {
                if index == 0 || byte.is_ascii_uppercase() {
                    role.push('_');
                }
                role.push(char::from(byte.to_ascii_uppercase()));
            }
            assert!(
                roles.insert(role.clone()),
                "{SOURCE}:{number}: duplicate recipe key: {key}"
            );
            (role, url)
        } else {
            (String::new(), line)
        };
        let asset = url
            .strip_prefix("new URL('./")
            .and_then(|url| url.strip_suffix("',import.meta.url),"))
            .unwrap_or_else(|| invalid());
        assert!(
            asset.split('/').all(|part| !matches!(part, "" | "." | "..")
                && part
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || b"._-".contains(&byte))),
            "{SOURCE}:{number}: invalid asset path: {asset}"
        );
        assert!(
            paths.insert(asset),
            "{SOURCE}:{number}: duplicate oracle input: {asset}"
        );
        assert!(
            root.join(asset).is_file(),
            "{SOURCE}:{number}: missing oracle input: {asset}"
        );
        files.push((role, asset));
    }
    panic!(
        "{SOURCE}:{}: missing {name} closing {end}",
        source.lines().count() + 1
    );
}
