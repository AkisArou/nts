//! How a native program's C and LLVM IR are optimized: one list, read by
//! `nts build` and by `nts-bench`. And the warning policy emitted C is held
//! to in the gate and the benchmarks ([`warnings`]), which `nts build` does
//! not apply.
//!
//! # Why one list
//!
//! The two had their own, and drifted: the benchmark compiled with `-flto`
//! and `nts build` did not, so a runtime helper only LTO inlines was inlined
//! in every row and in no shipped program. The study that found it measured
//! LLVM's `awfy-permute` 2.99x slower as `nts build` makes it than as the
//! table reported (`~/.cache/nts-scratch/primitives/numbers-control/`, 2026-10-22).
//! A benchmark is a claim about what ships, so it reads what ships.

use nts_core::hir::Memory;

/// The optimization flags for nts's own C and LLVM IR and for the runtime it
/// links, on every native target.
///
/// - `-O2`.
/// - `-ffp-contract=off`: JavaScript arithmetic is one IEEE-754 operation at
///   a time, and fusing a multiply into an add (an FMA) rounds once where the
///   program rounds twice. clang contracts by default wherever the target has
///   FMA; nts's program code escaped only because it writes one operation per
///   C statement, and the runtime's expressions did not. With AVX2 enabled,
///   the C++ references for `awfy-mandelbrot` and `awfy-nbody` failed their own
///   verification, which is the same fault in code that does not escape it.
/// - `-fno-math-errno`: no JavaScript program can read `errno`, and while
///   `sqrt` may set it clang cannot inline it. Measured as noise on 20 rows.
///
/// Tuning for one architecture is not here: see [`X86_64_LOOPS`].
pub const OPTIMIZE: &[&str] = &["-O2", "-ffp-contract=off", "-fno-math-errno"];

/// What tells the runtime which memory provider the program was lowered for,
/// for every C unit of the program, since `nts_runtime.h` reads it too.
///
/// Lowering for counting inserts every retain and release; a runtime compiled
/// without this define takes them all and frees nothing, silently. So whoever
/// compiles the runtime, or prints how to, reads the answer here.
#[must_use]
pub fn provider(memory: Memory) -> &'static [&'static str] {
    match memory {
        Memory::ReferenceCounting => &["-DNTS_PROVIDER_RC"],
        Memory::NoGc | Memory::HostGc => &[],
    }
}

/// Every loop of an x86-64 program starts on a 32-byte boundary, at whatever
/// CPU level it is built for; [`X86_64_LOOPS_AT_LINK`] says the same where an
/// LTO link generates the code.
///
/// **x86-64 only.** What was measured is an x86 front end's fetch window, and
/// it was in [`OPTIMIZE`], which every target reads, for one day: clang's
/// ARM64 Windows backend cannot size a function whose loops are padded, and
/// stopped (`fatal error: error in backend: Failed to evaluate function length
/// in SEH unwind info`, clang 23.1.3, `tests/interop/windows-hello` for
/// aarch64-w64-windows-gnu). Another architecture's alignment is that
/// architecture's measurement.
///
/// - Where a hot loop lands decided whole rows: C and LLVM disagreed on the
///   same prepared program by up to 2.7x while executing the same instructions
///   per iteration, with one lane's loop straddling what the front end fetches
///   in one go (C's `dispatch` took 321M decoded-stream misses where LLVM's
///   took 0.8M). Aligned, the two lanes agree. One sitting each way, nts-bench
///   on CPU 4, µs (C / LLVM), 2026-10-22:
///
///   | row        | plain         | aligned 32    | aligned 64    |
///   |------------|---------------|---------------|---------------|
///   | awfy-list  | 9.92 / 10.06  | 7.27 / 7.27   | 7.66 / 7.50   |
///   | dispatch   | 27.61 / 10.29 | 22.41 / 21.40 | 22.10 / 22.11 |
///   | awfy-sieve | 6.23 / 6.15   | 5.69 / 5.69   |               |
///   | substrings | 1.46 / 2.28   | 1.42 / 1.43   |               |
///   | fib        | 565.9 / 566.8 | 520.9 / 521.1 |               |
///   | loop       | 673.7 / 665.3 | 650.2 / 650.0 |               |
///
///   `arrays` and `bigint`, which straddle nothing, held level. **One cell
///   loses**: LLVM's `dispatch` goes from 10.29 to 21.40 µs. Its interpreter
///   loop is the same instructions as C's, and it had landed, by accident of
///   placement, where the front end serves it best; aligning takes that accident
///   away, and no alignment tried gives it back (64 is no better). C's
///   `dispatch` gains 19%, and every lane now runs at the speed the code earns
///   rather than the speed its address happens to give it.
pub const X86_64_LOOPS: &[&str] = &["-falign-loops=32"];

/// [`X86_64_LOOPS`] for a link with [`LTO`], where code is generated at the
/// link and a compile-time code-generation flag has no effect.
pub const X86_64_LOOPS_AT_LINK: &[&str] = &["-Wl,-plugin-opt=-align-loops=32"];

/// Link-time optimization, at compile and at link, wherever the toolchain is
/// clang: thin LTO, the user's decision of 2026-10-22 ("the benchmarks build
/// exactly as `nts build` does, with `ThinLTO` by default").
///
/// It is what makes a runtime helper inline into the program that calls it --
/// a per-element typed-array read, `nts_check`, the small string helpers --
/// across the boundary between the program's object and the runtime's. Without
/// it `nts build` shipped LLVM's `awfy-permute` at 2.99x the benchmark's time.
/// Thin rather than full: the same inlining across units at a fraction of the
/// link's memory and time, and an incremental cache the object cache can sit
/// beside.
pub const LTO: &[&str] = &["-flto=thin"];

/// The CPU an x86-64 program is built for, unless its target says
/// `cpu: "baseline"`: x86-64-v3 -- AVX2, BMI2 and FMA, Intel from Haswell
/// (2013) and AMD from Zen (2017). The user's decision of 2026-10-22, to take
/// the vector instructions V8 already uses at run time on any CPU that has
/// them.
///
/// Measured against `-O2 -flto` by the numbers study, nts-bench on CPU 4:
/// `exceptions` 0.31x, LLVM `dispatch` 0.35x, `logical-assignment` 0.67x, LLVM
/// `user-iterable` 0.72x, C `accumulate` 0.77x -- and `elementwise` *slower*
/// until array elements started on a 32-byte boundary
/// (`NTS_ELEMENT_ALIGN` in the runtime). FMA comes with it, and
/// [`OPTIMIZE`]'s `-ffp-contract=off` is what keeps it out of JavaScript's
/// arithmetic. On an older CPU the program stops with a sentence saying so
/// (`nts_require_the_cpu_it_was_built_for` in the runtime).
pub const X86_64_V3: &[&str] = &["-march=x86-64-v3"];

/// One ISA selection for a native build. Loop alignment is passed in the
/// spelling each phase understands.
#[derive(Clone, Copy, Debug, Default)]
pub struct NativeCpu {
    /// Driver arguments shared by translation-unit compiles and the LTO link.
    pub isa: &'static [&'static str],
    /// Loop alignment for a translation-unit compile.
    pub compile_loops: &'static [&'static str],
    /// Loop alignment for the code generation at an LTO link.
    pub link_loops: &'static [&'static str],
}

impl NativeCpu {
    /// Select x86-64-v3 for x86-64 unless baseline was requested, and keep the
    /// driver's target defaults on other architectures.
    #[must_use]
    pub fn for_target(arch: &str, baseline: bool) -> Self {
        if arch == "x86_64" {
            Self {
                isa: if baseline { &[] } else { X86_64_V3 },
                compile_loops: X86_64_LOOPS,
                link_loops: X86_64_LOOPS_AT_LINK,
            }
        } else {
            Self::default()
        }
    }

    /// x86-64-v3 has scalar LZCNT and no vector leading-zero count.
    #[must_use]
    pub fn scalar_lzcnt(self) -> bool {
        self.isa == X86_64_V3
    }
}

/// The warning policy emitted C is held to: `-Wall -Wextra -Werror`, read
/// from `c-warnings.txt`.
///
/// **A warning in emitted C is an emitter defect.** The program unit is
/// written by the backend, not by a person, so a warning there is a construct
/// the emitter should not have produced: an adapter nothing calls (#1418's
/// `__nts_dispatch_N`), a closure thunk for a layout nothing makes (#1789).
/// Its readers: `nts-bench`, `tooling/bench/compile-producer.ts` (which reads
/// the file itself, being TypeScript), and the differential's syntax check
/// and program build.
///
/// **`nts build` does not read it, by design.** A user's build must not stop
/// on a warning in C the user did not write; the gate is where an emitter
/// warning fails, before it can reach one. A gate route that still compiles
/// emitted C under its own flags reads this policy once a census of its
/// population comes out clean (`docs/foundations/numbers.md`).
pub fn warnings() -> impl Iterator<Item = &'static str> {
    include_str!("c-warnings.txt").split_ascii_whitespace()
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_warning_policy_is_the_file_s_three_flags() {
        assert_eq!(
            super::warnings().collect::<Vec<_>>(),
            ["-Wall", "-Wextra", "-Werror"]
        );
    }
}
