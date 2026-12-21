//! The native harness's one window loop, checked in each binary it links.
//!
//! `benchmarks/common/main.cpp` runs the workload only through
//! `run_window`: the checksum, the warmup, the timed trials, calibration and
//! every counted window. Under LTO the workload inlines into whatever loop
//! calls it, and each such loop is a copy compiled under its own register
//! pressure, so a count taken in one copy does not measure the code another
//! copy times. `run_window` is out of line and its count opaque, so it is the
//! only copy; this check holds a linked binary to that: exactly one function
//! named `run_window`, neither inlined away nor cloned for a caller's
//! constant.

use anyhow::{Context, Result, bail, ensure};
use camino::Utf8Path;

/// The harness's window loop, as main.cpp names it.
const WINDOW_LOOP: &str = "run_window";

/// Fails unless `binary` defines exactly one `run_window` function, under its
/// own name (a thin LTO promotion suffix, `.llvm.<digits>`, is the same
/// function renamed; any other suffix is a clone).
pub(crate) fn one_window_loop(binary: &Utf8Path) -> Result<()> {
    let bytes = std::fs::read(binary).with_context(|| format!("reading {binary}"))?;
    let copies: Vec<String> = function_symbols(&bytes)
        .with_context(|| format!("reading the symbol table of {binary}"))?
        .into_iter()
        .filter(|name| name.contains(WINDOW_LOOP))
        .collect();
    match copies.as_slice() {
        [] => bail!(
            "{binary} defines no {WINDOW_LOOP}: the harness's window loop was inlined, so each \
             path that runs the workload compiled its own copy of it, and a count would not \
             measure the code the timed loop runs"
        ),
        [one] if !promoted(one).contains('.') => Ok(()),
        _ => bail!(
            "{binary} defines {} copies of the harness's window loop ({}): a clone is a second \
             copy of the workload, so a count would not measure the code the timed loop runs",
            copies.len(),
            copies.join(", ")
        ),
    }
}

/// A symbol's name without thin LTO's promotion suffix.
fn promoted(name: &str) -> &str {
    match name.rsplit_once(".llvm.") {
        Some((base, hash)) if !hash.is_empty() && hash.bytes().all(|b| b.is_ascii_digit()) => base,
        _ => name,
    }
}

/// The names of the functions an ELF64 little-endian file's symbol table
/// defines.
fn function_symbols(elf: &[u8]) -> Result<Vec<String>> {
    ensure!(
        elf.get(..6) == Some(&[0x7f, b'E', b'L', b'F', 2, 1][..]),
        "not a little-endian ELF64 file"
    );
    let section_offset = usize::try_from(read_u64(elf, 0x28)?)?;
    let section_size = usize::from(read_u16(elf, 0x3a)?);
    let sections = usize::from(read_u16(elf, 0x3c)?);
    let header = |index: usize| -> Result<usize> {
        index
            .checked_mul(section_size)
            .and_then(|at| at.checked_add(section_offset))
            .context("section header out of range")
    };
    for index in 0..sections {
        let at = header(index)?;
        // SHT_SYMTAB: the full table, locals included, which a function an
        // LTO link internalized lives in.
        if read_u32(elf, at + 4)? != 2 {
            continue;
        }
        let (table, size) = (read_u64(elf, at + 0x18)?, read_u64(elf, at + 0x20)?);
        let entry = usize::try_from(read_u64(elf, at + 0x38)?)?;
        ensure!(entry >= 24, "symbol entries of {entry} bytes");
        let strings = header(usize::try_from(read_u32(elf, at + 0x28)?)?)?;
        let names = usize::try_from(read_u64(elf, strings + 0x18)?)?;
        let names_end = names
            .checked_add(usize::try_from(read_u64(elf, strings + 0x20)?)?)
            .context("string table out of range")?;
        let names = elf
            .get(names..names_end)
            .context("string table out of range")?;
        let (table, size) = (usize::try_from(table)?, usize::try_from(size)?);
        let mut functions = Vec::new();
        let end = table
            .checked_add(size)
            .context("symbol table out of range")?;
        for symbol in (table..end).step_by(entry) {
            let info = *elf.get(symbol + 4).context("symbol out of range")?;
            let defined = read_u16(elf, symbol + 6)? != 0;
            if info & 0xf != 2 || !defined {
                continue;
            }
            let name = usize::try_from(read_u32(elf, symbol)?)?;
            let text = names.get(name..).context("symbol name out of range")?;
            let end = text
                .iter()
                .position(|&b| b == 0)
                .context("unterminated symbol name")?;
            functions.push(String::from_utf8_lossy(&text[..end]).into_owned());
        }
        return Ok(functions);
    }
    bail!("no symbol table (a stripped binary cannot show its window loop)")
}

fn read_u16(bytes: &[u8], at: usize) -> Result<u16> {
    Ok(u16::from_le_bytes(field(bytes, at)?))
}

fn read_u32(bytes: &[u8], at: usize) -> Result<u32> {
    Ok(u32::from_le_bytes(field(bytes, at)?))
}

fn read_u64(bytes: &[u8], at: usize) -> Result<u64> {
    Ok(u64::from_le_bytes(field(bytes, at)?))
}

fn field<const N: usize>(bytes: &[u8], at: usize) -> Result<[u8; N]> {
    bytes
        .get(at..at + N)
        .and_then(|slice| slice.try_into().ok())
        .context("ELF field out of range")
}

#[cfg(test)]
mod tests {
    use super::one_window_loop;
    use camino::Utf8PathBuf;

    /// A workload small enough that LTO inlines it into any loop that calls
    /// it, as the closures reference is.
    const WORKLOAD: &str = "#include \"harness.h\"\n\
        static int mix(int x, int step) { return (int)((unsigned)x * 2654435761u ^ ((unsigned)x >> 3)) + step; }\n\
        double bench_run(void) { volatile int seed = 5; int total = 0;\n\
        for (int i = 0; i < 4096; i++) total ^= mix(i, seed); return (double)total; }\n";

    fn build(dir: &camino::Utf8Path, harness: &str, name: &str) -> Utf8PathBuf {
        let common = Utf8PathBuf::from(
            crate::repo_input::directory("benchmarks/common")
                .as_path()
                .to_str()
                .expect("utf-8 path"),
        );
        let source = dir.join(format!("{name}.cpp"));
        std::fs::write(&source, harness).expect("harness copy");
        let workload = dir.join("workload.cpp");
        std::fs::write(&workload, WORKLOAD).expect("workload");
        let binary = dir.join(name);
        let status = std::process::Command::new("clang++")
            .args(["-std=c++20", "-O2", "-march=x86-64-v3", "-flto=thin", "-I"])
            .arg(&common)
            .arg(&workload)
            .arg(&source)
            .arg("-o")
            .arg(&binary)
            .status()
            .expect("running clang++");
        assert!(status.success(), "clang++ built {name}");
        binary
    }

    /// The harness as committed keeps one window loop; the same harness with
    /// the loop inlined into its callers compiles one copy of the workload per
    /// path, and the check refuses it by name.
    #[test]
    fn a_native_binary_runs_its_workload_through_one_window_loop() {
        let dir = crate::scratch::ScratchDir::in_target("one-window-loop");
        let harness =
            std::fs::read_to_string(crate::repo_input::file("benchmarks/common/main.cpp"))
                .expect("main.cpp");
        one_window_loop(&build(&dir, &harness, "shared")).expect("one window loop");

        let inlined = harness.replace(
            "[[gnu::noinline]] static",
            "[[gnu::always_inline]] static inline",
        );
        assert_ne!(inlined, harness, "the sabotage must inline the loop");
        let error = one_window_loop(&build(&dir, &inlined, "inlined"))
            .expect_err("an inlined window loop is refused")
            .to_string();
        assert!(error.contains("defines no run_window"), "{error}");
    }

    /// Each harness calls the workload in exactly one place, its window loop,
    /// so the loop is the only code that runs it; main.cpp's loop is never
    /// inlined, which the binary check above cannot see for a loop inlined
    /// into some callers and kept for others.
    #[test]
    fn every_harness_calls_its_workload_only_from_its_window_loop() {
        let cpp = std::fs::read_to_string(crate::repo_input::file("benchmarks/common/main.cpp"))
            .expect("main.cpp");
        assert!(
            cpp.contains("[[gnu::noinline]] static void run_window(long long reps, Window *out)"),
            "main.cpp's window loop must stay out of line"
        );
        // bench.mjs spells its loop twice, once with each call awaited.
        for (path, call, owner, loops) in [
            (
                crate::repo_input::file("benchmarks/common/main.cpp"),
                "bench_run()",
                "run_window(long long reps, Window *out)",
                1,
            ),
            (
                crate::repo_input::file("benchmarks/common/bench.mjs"),
                "run()",
                "function runWindow(run, reps)",
                2,
            ),
            (
                crate::repo_input::file("benchmarks/common/Bench.java"),
                "work.run()",
                "runWindow(Work work, long reps)",
                1,
            ),
        ] {
            let text = std::fs::read_to_string(&path).expect("harness");
            let path = path.display();
            let code: Vec<&str> = text
                .lines()
                .filter(|line| {
                    !line.trim_start().starts_with("//") && !line.trim_start().starts_with('*')
                })
                .collect();
            let calls: Vec<usize> = code
                .iter()
                .enumerate()
                .filter(|(_, line)| line.contains(call))
                .map(|(index, _)| index)
                .collect();
            assert_eq!(
                calls.len(),
                loops,
                "{path} calls {call} outside its window loop: {calls:?}"
            );
            // The call is the loop's body: within its first lines.
            let name = owner.split('(').next().unwrap_or(owner);
            assert!(
                calls
                    .iter()
                    .all(|&at| (1..=6).any(|back| at >= back && code[at - back].contains(name))),
                "{path}: {call} sits outside {owner}, at code lines {calls:?}"
            );
        }
    }
}
