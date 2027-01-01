//! The second backend: textual LLVM IR.
//!
//! # Why textual, and why a second backend at all
//!
//! Textual `.ll` fed to `clang -x ir` rather than a linked `llvm-sys`. Reading
//! `program.c` diagnosed three separate bugs in one week — a struct cast to a
//! double named an unreachable narrowing on sight, and a `module__init` visibly
//! not assigning a global exposed an initializer that had been silently
//! dropped. That legibility is a working instrument, not a nicety, and it is
//! worth keeping in the backend that is meant to become primary. It also avoids
//! pinning an LLVM version into the build.
//!
//! The C backend does not go away when this one grows up. It is the *oracle*:
//! one HIR, two renderers, and the differential already knows how to ask
//! whether a compiled program agrees with node. A disagreement between the two
//! backends is a backend bug by construction, which is the only cheap way to
//! find one. scriptc gave this up — their C backend cannot express coroutines,
//! so it is debug-only — and they gave it up because their suspension lives in
//! the backend. Ours lives in `hir::suspend`, which is what makes two real
//! backends possible at all.
//!
//! # What it maps
//!
//! HIR is already backend-neutral: `Convert` is a representation change that
//! specialization decided, `frame` is a placement decision from escape
//! analysis, `checked` is a bounds proof. Each renders differently here and
//! means the same thing.
//!
//! The one structural difference is *block parameters*. HIR is SSA with
//! arguments on edges, the way MLIR and Swift's SIL are; LLVM puts the join in
//! the successor as a `phi` listing one value per predecessor. The two carry
//! the same information and the translation is mechanical — which is the whole
//! reason the lowering chose block parameters rather than phis in the first
//! place.
//!
//! # What it does not do yet
//!
//! This is the scalar slice: numbers, integers and booleans, arithmetic,
//! comparison, calls between lowered functions, and control flow. Anything
//! managed is refused by name rather than half-emitted. A backend that emits
//! *something* for every input is a backend nobody can trust the output of.

mod aggregate;
mod array_slots;
mod closed_pair;
mod com;
mod concat;
mod entry_parameters;
mod frames;
mod gobject;
/// Product support declarations checked by the runtime-call constructor.
pub use gobject::SUPPORT_SIGNATURES as GOBJECT_SUPPORT_SIGNATURES;
mod indirect;
mod key_names;
mod literal_data;
mod native;
mod nested_indices;
mod objc;
mod optional;
mod regexp;
mod runtime_call;
mod target_abi;
/// How many sixteen-byte arguments a Win64 runtime call can pass; see `indirect`.
pub use indirect::SLOTS as WIN64_INDIRECT_SLOTS;
pub mod signatures;

/// Whether the C runtime provides `helper`, as C and LLVM programs link it: its
/// header, which [`signatures`] lists whole (generated from it and checked
/// against it). The answer to a `typeof` of an intrinsic on both backends
/// (`nts_core::hir::features`).
#[must_use]
pub fn provides(helper: &str) -> bool {
    !helper.starts_with("nts_census_") && signatures::signature(helper).is_some()
}
pub mod signatures_arm64;
pub mod signatures_arm64_linux;
pub mod signatures_arm64_windows;
pub mod signatures_win64;

use nts_codegen_common::constructors as priority;
use nts_codegen_common::literals::Pool as LiteralPool;
pub use nts_codegen_common::product::Product;
use nts_codegen_common::release::Action;
use nts_codegen_common::string_concat::ColdCopies;
use nts_core::hir::JsText;
use std::collections::BTreeMap;
use std::fmt::Write as _;

use nts_codegen_common::publication::{
    ConstructionEntry, claim_construction_entries, construction_entries,
};
use nts_core::hir::array_storage::{record_layouts, record_name};
use nts_core::hir::native::NativeAbi;
use nts_core::hir::{
    ArrayFill, BinOp, BlockId, Callee, Digits, Func, FunctionName, HirType, OpKind, Printed,
    Program, StringFormat, Terminator, UnOp, ValueId,
};
use nts_diagnostics::Diagnostic;
use runtime_call::{Called, DirectCallee, Operand, Site};
use target_abi::RuntimeAbi;

/// What the backend produced, and what it declined to.
#[derive(Debug)]
pub struct Emitted {
    pub text: String,
    pub diagnostics: Vec<Diagnostic>,
}

/// The target a module is emitted for, as far as its text depends on it.
///
/// **Three facts, because none decides the others.** `abi` is the C data
/// model, which decides every native size and offset. `arch` decides with it
/// the calling convention: how a record or an erased value crosses a call.
/// `x86_64` Linux and arm64 macOS share a data model and not a convention.
/// `darwin` is Apple's, whose arm64 convention (clang's `DarwinPCS`) is not
/// AAPCS64 though the data model and the arch say nothing to tell them apart.
/// A native build also supplies its ISA selection with [`Platform::for_cpu`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Platform {
    pub abi: NativeAbi,
    pub arch: Arch,
    pub darwin: bool,
    /// The driver targets scalar LZCNT without a vector equivalent.
    pub scalar_lzcnt: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Arch {
    X86_64,
    Aarch64,
}

impl Platform {
    /// `x86_64` System V: Linux and the other ELF targets.
    pub const SYSV_X86_64: Self = Self {
        abi: NativeAbi::LP64,
        arch: Arch::X86_64,
        darwin: false,
        scalar_lzcnt: false,
    };
    /// `x86_64` Windows, mingw and MSVC alike.
    pub const WIN64_X86_64: Self = Self {
        abi: NativeAbi::LLP64,
        arch: Arch::X86_64,
        darwin: false,
        scalar_lzcnt: false,
    };
    /// arm64 macOS and iOS: Apple's data model and convention.
    pub const APPLE_ARM64: Self = Self {
        abi: NativeAbi::LP64,
        arch: Arch::Aarch64,
        darwin: true,
        scalar_lzcnt: false,
    };
    /// arm64 Linux and Android: AAPCS64, with an unsigned `char`.
    pub const LINUX_ARM64: Self = Self {
        abi: NativeAbi::LP64_UNSIGNED_CHAR,
        arch: Arch::Aarch64,
        darwin: false,
        scalar_lzcnt: false,
    };
    /// arm64 Windows.
    pub const WINDOWS_ARM64: Self = Self {
        abi: NativeAbi::LLP64,
        arch: Arch::Aarch64,
        darwin: false,
        scalar_lzcnt: false,
    };

    /// Use the same ISA as the native driver that will assemble this module.
    #[must_use]
    pub fn for_cpu(self, cpu: nts_codegen_common::compile_flags::NativeCpu) -> Self {
        Self {
            scalar_lzcnt: self.arch == Arch::X86_64 && cpu.scalar_lzcnt(),
            ..self
        }
    }

    /// The attribute a value of `ty` crosses a C call with -- `signext`,
    /// `zeroext`, or nothing -- on either side of it, a parameter or a result:
    /// whether this platform's C widens it to 32 bits, so that the other side
    /// may rely on the upper bits.
    ///
    /// **clang's rule, and the one place it is written.** A `_Bool` and an
    /// integer narrower than 32 bits are widened -- by the caller for an
    /// argument, by the callee for a result -- on `x86_64` System V
    /// (`X86_64ABIInfo`) and on Apple's arm64 (`AArch64ABIInfo` under
    /// `DarwinPCS`, which extends a promotable integer on both sides). `x86_64`
    /// Windows widens only a `_Bool` (`WinX86_64ABIInfo`); AAPCS64 Linux and
    /// arm64 Windows widen nothing, and the upper bits of a narrow value are
    /// unspecified. Measured against clang 23's IR for the same prototypes on
    /// each of these targets (`tests/native/narrow_extension.rs`).
    ///
    /// An attribute where C does not widen tells LLVM something C never did --
    /// that a C caller cleaned an argument's upper bits, or a C callee its
    /// result's -- and LLVM may read them.
    #[must_use]
    pub const fn extension(self, ty: &HirType) -> &'static str {
        let (integers, booleans) = match RuntimeAbi::of(self) {
            RuntimeAbi::SysVX86_64 | RuntimeAbi::AppleArm64 => (true, true),
            RuntimeAbi::WindowsX86_64 => (false, true),
            RuntimeAbi::LinuxArm64 | RuntimeAbi::WindowsArm64 => (false, false),
        };
        match ty {
            HirType::Int {
                bits: 8 | 16,
                signed: true,
            } if integers => "signext ",
            // A `_Bool` and an unsigned narrow integer are the same case:
            // neither has a sign bit to carry into the upper half.
            HirType::Int {
                bits: 8 | 16,
                signed: false,
            } if integers => "zeroext ",
            HirType::Bool if booleans => "zeroext ",
            _ => "",
        }
    }
}

struct Emission<'a> {
    source: &'a Program,
    identities: nts_core::hir::ClassLayouts<'a>,
    callback_abi: nts_codegen_common::callback_abi::Callbacks<'a>,
    entry_parameters: nts_codegen_common::entry_parameters::EntryParameters<'a>,
    source_symbols: std::rc::Rc<nts_codegen_common::source_symbols::SourceSymbols<'a>>,
    native_symbols: nts_codegen_common::native_symbols::NativeSymbols<'a>,
    regexps: nts_codegen_common::regexp::Pool<'a>,
    /// Which objects and arrays can be in a cycle, decided once: every
    /// descriptor and allocation must name the answer the collector acts on.
    cycle_graph: nts_core::hir::Cycles,
    /// Which layouts' objects die through a release specialized by type.
    typed: nts_codegen_common::release::TypedReleases,
    /// Whether this module is emitted for a counting build: its typed
    /// releases count their arrival, and it defines the counting guard.
    counting: nts_codegen_common::release::Counting,
    census: Option<&'a nts_core::hir::memory::EmissionSites>,
    /// What the module is built into: a library's exports are host entries.
    product: Product,
}

impl<'program> Emission<'program> {
    fn new(
        source: &'program Program,
        source_symbols: std::rc::Rc<nts_codegen_common::source_symbols::SourceSymbols<'program>>,
        counting: nts_codegen_common::release::Counting,
    ) -> Self {
        let cycle_graph = source.cycles();
        let typed = nts_codegen_common::release::TypedReleases::plan(source, &cycle_graph);
        Self {
            source,
            identities: nts_core::hir::ClassLayouts::new(source),
            callback_abi: nts_codegen_common::callback_abi::Callbacks::new(source),
            entry_parameters: nts_codegen_common::entry_parameters::EntryParameters::new(source),
            source_symbols,
            native_symbols: nts_codegen_common::native_symbols::NativeSymbols::new(source),
            regexps: nts_codegen_common::regexp::Pool::new(source),
            cycle_graph,
            typed,
            counting,
            census: None,
            product: Product::Program,
        }
    }

    fn source_function(&self, name: &str) -> String {
        global(&self.source_symbols.function(name))
    }
    fn source_global(&self, at: usize) -> String {
        global(&self.source_symbols.global(at))
    }

    fn native_name<'a>(&'a self, target: &'a nts_core::hir::native::Function) -> &'a str {
        self.native_symbols.function(target)
    }
    fn class_gtype(&self, class: &str) -> Option<&str> {
        self.native_symbols.class_gtype(class)
    }
    fn gtype_name<'a>(&'a self, gtype: &'a nts_core::hir::native::GType) -> Option<&'a str> {
        self.native_symbols.gtype(gtype)
    }
}

impl std::ops::Deref for Emission<'_> {
    type Target = Program;
    fn deref(&self) -> &Program {
        self.source
    }
}

/// Render a whole program as textual LLVM IR.
///
/// A function this cannot render is *absent* and reported, exactly as the C
/// backend does: a caller that still calls it fails at the linker with a name,
/// which is a better failure than a body that silently means something else.
///
/// **For a target whose C ABI is `abi`**, which decides a `long`'s width and
/// every native size and offset. HIR is the same for every target, so this is
/// the first place the answer exists, and it is required so that no caller
/// gets the host's by omission.
///
/// An ordinary build: nothing in it counts
/// ([`nts_codegen_common::release::Counting::Off`]).
#[must_use]
pub fn emit(program: &Program, platform: Platform) -> Emitted {
    emit_with_source_symbols(
        program,
        platform,
        std::rc::Rc::new(nts_codegen_common::source_symbols::SourceSymbols::new(
            program,
        )),
        nts_codegen_common::release::Counting::Off,
    )
}

/// Render using the same frozen source ABI as the C header and publication
/// list, for an ordinary or a counting build
/// ([`nts_codegen_common::release::Counting`]).
#[must_use]
pub fn emit_with_source_symbols<'a>(
    program: &'a Program,
    platform: Platform,
    symbols: std::rc::Rc<nts_codegen_common::source_symbols::SourceSymbols<'a>>,
    counting: nts_codegen_common::release::Counting,
) -> Emitted {
    emit_for_census(program, platform, symbols, counting, None, Product::Program)
}

/// Render with an explicitly requested memory census, for a module built into
/// `product`. A library's evaluation runs at load from the module's one
/// constructor list (`nts_auto_init`, at
/// `nts_codegen_common::constructors::EVALUATION`, after the runtime's own
/// constructors and the module's class registrars, since the evaluation can
/// construct a registered class), and every function it exports enters
/// through the product's start first, when it has not run
/// (`nts_codegen_common::product::START`).
#[must_use]
#[expect(clippy::too_many_lines, reason = "over 100 lines once formatted")]
pub fn emit_for_census<'a>(
    program: &'a Program,
    platform: Platform,
    symbols: std::rc::Rc<nts_codegen_common::source_symbols::SourceSymbols<'a>>,
    counting: nts_codegen_common::release::Counting,
    census: Option<&'a nts_core::hir::memory::EmissionSites>,
    product: Product,
) -> Emitted {
    let mut text = String::new();
    let mut diagnostics = Vec::new();
    if let Err(why) = nts_codegen_common::native::layouts(program)
        && let Some(func) = program.funcs.first()
    {
        return Emitted {
            text,
            diagnostics: vec![refuse(func, &why)],
        };
    }
    let mut refusals = nts_codegen_common::abi::unrepresentable_constants(program, platform.abi);
    refusals.extend(nts_codegen_common::abi::unavailable_scalars(
        program,
        platform.abi,
    ));
    if !refusals.is_empty() {
        return Emitted {
            text,
            diagnostics: refusals,
        };
    }
    let mut emission = Emission::new(program, symbols, counting);
    emission.census = census;
    emission.product = product;
    let program = &emission;
    let public_errors = program.source_symbols.reserved_public_names();
    if !public_errors.is_empty() {
        return Emitted {
            text,
            diagnostics: public_errors,
        };
    }
    // The factories a host constructs published classes through, from the one
    // publication record C reads too. They share the functions' namespace.
    let constructions = construction_entries(program);
    let mut claimed: std::collections::HashMap<String, String> = program
        .native_funcs()
        .map(|func| {
            (
                program.source_symbols.function(&func.name),
                func.name.clone(),
            )
        })
        .collect();
    let collisions =
        claim_construction_entries(&constructions, &mut claimed, dispatch_location(program));
    if !collisions.is_empty() {
        return Emitted {
            text,
            diagnostics: collisions,
        };
    }
    let native = match native::declarations(program, platform) {
        Ok(lines) => lines,
        Err(diagnostics) => return Emitted { text, diagnostics },
    };
    let _ = writeln!(text, "; Generated by nts. Do not edit.");
    let pool = LiteralPool::default();
    if let Err(diagnostic) = regexp::emit(
        &mut text,
        &program.regexps,
        &pool,
        platform,
        runtime_call::Site::synthetic(program, "RegExp literal matchers"),
    ) {
        return Emitted {
            text,
            diagnostics: vec![diagnostic],
        };
    }
    if let Some(census) = census {
        let _ = writeln!(
            text,
            "@nts_census_program_site_count = constant i32 {}",
            census.census.sites.len()
        );
        for helper in [
            "nts_census_site",
            "nts_census_frame",
            "nts_census_native_alloc",
            "nts_census_native_free",
        ] {
            if let Some(line) = declaration(helper, platform, true) {
                let _ = writeln!(text, "{line}");
            }
        }
    }
    if program.counting == nts_codegen_common::release::Counting::Operations {
        // What the counting harness checks (`Counting`): this module was
        // emitted for the build it is measured in.
        let _ = writeln!(
            text,
            "@{} = weak constant i8 1",
            nts_codegen_common::release::COUNTING_GUARD
        );
    }
    if program
        .funcs
        .iter()
        .flat_map(|f| &f.values)
        .any(|op| matches!(&op.ty,HirType::PossiblyUndefined(payload) if payload.is_managed()))
    {
        let _ = writeln!(
            text,
            "@nts_undefined_reference = external constant [{} x i8]",
            nts_core::hir::layout::HEADER.size
        );
    }
    for line in native {
        let _ = writeln!(text, "{line}");
    }
    for helpers in [
        native_memory::helpers(program, platform),
        objc::module(program, platform, program.census.is_some()),
        com::delegates(program, platform),
    ] {
        match helpers {
            Ok(helpers) => text.push_str(&helpers),
            Err(diagnostic) => {
                diagnostics.push(diagnostic);
                return Emitted {
                    text: String::new(),
                    diagnostics,
                };
            }
        }
    }
    match counting_declarations(program, platform) {
        Ok(counting) => text.push_str(&counting),
        Err(diagnostic) => {
            diagnostics.push(diagnostic);
            return Emitted {
                text: String::new(),
                diagnostics,
            };
        }
    }
    match open_chains(program, platform) {
        Ok(chains) => text.push_str(&chains),
        Err(diagnostic) => {
            diagnostics.push(diagnostic);
            return Emitted {
                text: String::new(),
                diagnostics,
            };
        }
    }
    // What the runtime offers this backend, declared up front.
    //
    // `nts_to_int32` is `static inline` in the C header, which is right for C
    // and unreadable to anything else: a header is not a contract another code
    // generator can read. The runtime exposes a linkable form beside the inline
    // for exactly this, and these two are the first things to cross the C-to-
    // LLVM boundary -- a double in, an `i32` out, the simplest ABI there is to
    // get wrong.
    // Everything the backend may reach for, declared from the same table the
    // program's own calls use -- one source of signatures, and the attributes
    // come with them.
    for helper in ALWAYS_DECLARED {
        if let Some(line) = declaration(helper, platform, census.is_some()) {
            let _ = writeln!(text, "{line}");
        }
    }
    // The two intrinsics, which are LLVM's own and in no C header.
    let _ = writeln!(text, "declare double @llvm.fabs.f64(double) nounwind");
    let _ = writeln!(text, "declare double @llvm.sqrt.f64(double) nounwind");
    // Integer magnitude. The second argument says whether `INT_MIN` is poison;
    // it is not, because `hir` widens the operand before asking -- `Math.abs`
    // of an `i32` does not fit one, and the HIR types the result `i64`.
    let _ = writeln!(text, "declare i64 @llvm.abs.i64(i64, i1) nounwind");
    let _ = writeln!(text, "declare i32 @llvm.abs.i32(i32, i1) nounwind");
    for op in ["sadd", "ssub", "smul"] {
        let _ = writeln!(
            text,
            "declare {{ i128, i1 }} @llvm.{op}.with.overflow.i128(i128, i128) nounwind"
        );
    }
    // Rounding toward each infinity and toward zero. `Math.round` is *not*
    // among them -- see `nts_round_fn`, which the runtime offers because
    // JavaScript rounds a half the other way from C.
    let _ = writeln!(text, "declare double @llvm.floor.f64(double) nounwind");
    let _ = writeln!(text, "declare double @llvm.ceil.f64(double) nounwind");
    let _ = writeln!(text, "declare double @llvm.trunc.f64(double) nounwind");
    let _ = writeln!(text, "@nts_desc_ref = external constant %NtsDescriptor");
    let _ = writeln!(
        text,
        "@nts_desc_ref_acyclic = external constant %NtsDescriptor"
    );
    match native_column(
        program,
        nts_core::hir::closure_call_slot(program),
        dispatch_location(program),
    ) {
        Ok(slot) => {
            // Declared inside the runtime header's symbol region and defined
            // here, so this definition is the one that states it: at default
            // visibility an addon published it beside its Node-API entry
            // points (#977). The region is empty on COFF.
            let visibility = if platform.abi == NativeAbi::LLP64 {
                ""
            } else {
                "hidden "
            };
            let _ = writeln!(
                text,
                "@nts_closure_call_slot = {visibility}constant i32 {slot}"
            );
        }
        Err(diagnostic) => diagnostics.push(diagnostic),
    }
    for line in externals(program, platform) {
        let _ = writeln!(text, "{line}");
    }
    let _ = write!(text, "{}", cell_name_globals(program));
    // Module-scope storage. `internal` unless the program exports it, for the
    // same reason the C backend makes it `static`: a name outside the program
    // is a name something outside can collide with.
    // `ty_of` takes a function only to word a refusal, which a global drops;
    // a program whose every function lowering refused has none to give it,
    // and nothing left to read its globals either.
    let context = program.funcs.first();
    for (at, global) in program.globals.iter().enumerate() {
        let Some(ty) = context.and_then(|func| ty_of(&global.ty, func).ok()) else {
            continue;
        };
        let linkage = if global.exported { "" } else { "internal " };
        // A native handle starts null, as a reference does.
        let zero = if matches!(global.ty, HirType::Managed(_) | HirType::NativePointer(_)) {
            "null".to_owned()
        } else if matches!(global.ty, HirType::Erased) {
            // An erased global is a tag beside a payload -- an aggregate, and
            // `0` is not a value one can have. `undefined` is the tag zero and
            // the payload zero together, which is what `zeroinitializer` is.
            //
            // Nothing reached this until `let held;` could be a global: an
            // evolving `any` has no annotation to refuse it by, so the slot is
            // erased and the module has one. clang's answer was "integer
            // constant must have integer type", which is the right complaint
            // about the wrong thing.
            "zeroinitializer".to_owned()
        } else if matches!(global.ty, HirType::Float { .. }) {
            float_literal(global.initial)
        } else {
            // A global's recorded initial value is a double whatever the
            // slot's width is, and an integer slot's is a whole number by
            // construction -- `Global::initial` is what the lowering folded,
            // not an arbitrary value.
            #[allow(
                clippy::cast_possible_truncation,
                reason = "an integer global's initial value is whole by construction"
            )]
            let whole = global.initial as i64;
            format!("{whole}")
        };
        let _ = writeln!(
            text,
            "{} = {linkage}global {ty} {zero}",
            program.source_global(at)
        );
    }
    let templates = nts_core::hir::templates::present(program);
    // Whether the product calls the runtime, which decides whether its
    // exports enter through its start and whether it has one.
    let uses_runtime_helper = nts_core::hir::runtime::uses_runtime_helper(program);
    let enters = product.enters(uses_runtime_helper);
    let mut bodies = String::new();
    let mut kept = std::collections::BTreeSet::new();
    let mut literal_trees = false;
    for func in program.native_funcs() {
        let body_pool = pool.for_body(&func.name);
        match function(program, func, platform, templates, enters, &body_pool) {
            Ok((rendered, uses_literal_trees)) => {
                literal_trees |= uses_literal_trees;
                kept.insert(func.name.as_str());
                let _ = writeln!(bodies, "\n{rendered}");
            }
            Err(diagnostic) => {
                diagnostics.push(diagnostic);
                // A refused function is absent, and a module that *calls* an
                // absent function is not a module: clang rejects the whole
                // thing, which turns a clean refusal into a broken build. Seven
                // benchmarks failed exactly that way -- the caller rendered,
                // the callee did not, and `@Benchmark__innerBenchmarkLoop` was
                // a name with nothing behind it.
                //
                // Declaring it makes the module valid and moves the failure to
                // the linker, which is where the C backend already puts it: C
                // emits a prototype for everything and lets `ld` say what is
                // missing. A refusal should look like a refusal.
                if let Some(line) = refused_declaration(program, func, platform) {
                    let _ = writeln!(text, "{line}");
                }
            }
        }
    }
    if literal_trees && let Some(line) = declaration("nts_literal_tree", platform, false) {
        let _ = writeln!(text, "{line}");
    }
    callback_adapters(&mut text, program, &kept, platform, &mut diagnostics);
    if let Err(diagnostic) = entry_parameters::printers(program, &kept, platform, &mut text) {
        diagnostics.push(diagnostic);
    }
    let descriptors = descriptors(program, &pool, platform, &constructions, &mut diagnostics);
    let _ = writeln!(text, "{descriptors}");
    let (literal_text, literal_count) = literals(program, &pool, &kept, platform, &mut diagnostics);
    let _ = writeln!(text, "{literal_text}");
    if let Err(diagnostic) = array_slots::emit(&mut text, program, platform) {
        diagnostics.push(diagnostic);
    }
    // Only an evaluation this module defines runs at load: a declined one is
    // reported above, and a constructor naming it would be an undefined
    // symbol at the link instead.
    let at_load = product == Product::Library && kept.contains(nts_core::hir::lower::MODULE_INIT);
    if enters {
        // What every export's entry reads (`product_entry`): the runtime's,
        // which its once-only start makes ready last.
        let _ = writeln!(
            text,
            "@{} = external global i8",
            nts_codegen_common::product::STATE
        );
    }
    // The expected ready of that entry, and the expected own string of an
    // export's adoption (`adopt`).
    if enters || adopts(program) {
        let _ = writeln!(text, "declare i1 @llvm.expect.i1(i1, i1)");
    }
    text.push_str(&entry_points(
        program,
        platform,
        Constructed {
            literal_count,
            starts: product.starts(literal_count, uses_runtime_helper),
            at_load,
        },
        &mut diagnostics,
    ));
    text.push_str(&bodies);
    let _ = writeln!(text, "\n{}", tbaa_tree(platform));
    Emitted { text, diagnostics }
}

/// The actual body symbol and convention, shared by definitions and native
/// callback adapters. Public C entries can differ from their internal bodies.
fn definition(
    program: &Emission<'_>,
    func: &Func,
    platform: Platform,
) -> (&'static str, String, bool) {
    let public = program.source_symbols.is_public(&func.name);
    let extra = program.entry_parameters.extra(func);
    if optional::active_func(func)
        || extra
            .iter()
            .any(|ty| matches!(ty, HirType::PossiblyUndefined(_)))
    {
        (
            if public { "" } else { "internal " },
            program.source_function(&func.name),
            false,
        )
    } else {
        indirect::definition(
            func,
            platform,
            (program.source_function(&func.name), public),
            extra,
        )
    }
}

fn callback_adapters(
    text: &mut String,
    program: &Emission<'_>,
    kept: &std::collections::BTreeSet<&str>,
    platform: Platform,
    diagnostics: &mut Vec<Diagnostic>,
) {
    for (origin, reason) in program.callback_abi.errors() {
        diagnostics.push(Diagnostic::error("NTS3006", reason, origin.location));
    }
    for adapter in program.callback_abi.adapters() {
        let function = adapter.function;
        if !kept.contains(function.name.as_str()) {
            continue;
        }
        let mut args = vec!["ptr %receiver".to_owned()];
        if adapter.uniform {
            for _ in function.params.iter().skip(1) {
                args.extend(["i32 0".to_owned(), "i64 0".to_owned()]);
            }
        }
        let mut frame =
            frames::Frame::new(Site::function(function), platform, program.census.is_some());
        match DirectCallee::global(
            Site::function(function),
            platform,
            definition(program, function, platform).1,
        )
        .and_then(|callee| {
            let lines = optional::discard_result(
                function,
                &callee,
                args,
                platform,
                adapter.release,
                &mut frame,
            )?;
            let scratch = indirect::scratch(platform, &mut frame, &lines.iter())?;
            Ok((scratch, lines, frame.leave()?))
        }) {
            Ok((scratch, lines, left)) => {
                let _ = writeln!(
                    text,
                    "define internal void {}(ptr %receiver) nounwind {{",
                    global(&adapter.name)
                );
                for line in scratch.iter().chain(&lines).chain(&left) {
                    let _ = writeln!(text, "  {line}");
                }
                let _ = writeln!(text, "  ret void\n}}");
            }
            Err(diagnostic) => diagnostics.push(diagnostic),
        }
    }
}

/// What may alias what, which C tells clang and a module has to say for itself.
///
/// # Why this is here at all
///
/// The generated C gets this free. `xs[i] = ...` writes a `double` and
/// `xs.length` reads a `uint32_t`, and C's rule -- two accesses of different
/// types do not alias -- lets clang hoist the length and the element block out
/// of a loop that only writes doubles. A module carries no types at all once it
/// is written: `store double` and `load i32` are both just bytes, so every
/// store forces every later load to be done again.
///
/// Measured on `xs[i] = xs[i] * k; total += xs[i]` over four thousand doubles,
/// four hundred thousand rounds: **0.85s without this and 0.78s with it** --
/// which is exactly the C backend's 0.78s. The gap was never to clang; it was
/// to our own oracle, and this closes it.
///
/// # Why this is clang's tree and not one of ours
///
/// The first version invented a root, `!{!"nts"}`. The worry was that this
/// would be *unsound* under `-flto` -- which `tooling/bench` uses -- because
/// two trees would make claims about the same memory. It is the opposite, and
/// the experiment is worth keeping: given a loop that loads a `double` and
/// stores an `int` through an unrelated pointer, LLVM hoists the load out
/// entirely when both tags sit under clang's root, and moves *nothing* when the
/// store's tag has a root of its own. Tags from unrelated roots are treated as
/// possibly aliasing, which is the conservative answer.
///
/// So an invented root is safe and **useless across a translation unit**. Every
/// tag the runtime carries would have been opaque to every tag we emit, and
/// under LTO -- where the runtime's body is finally visible and there is most
/// to gain -- we would have gained nothing.
///
/// Metadata nodes are uniqued by content, so spelling the tree exactly as clang
/// spells it makes our `double` node *be* the runtime's `double` node. The
/// names are read off clang rather than guessed, and they are not obvious:
/// `int8_t` and `uint8_t` are character types and get the omnipotent char;
/// signed and unsigned share one node, so `uint32_t` is `"int"`; `int64_t` and
/// `uintptr_t` are both `"long"`; `_Bool` keeps its underscore.
///
/// # Why it is types, and not fields, but for one struct
///
/// Clang additionally emits struct-path tags, which say `Point.x` and `Point.y`
/// do not alias. Scalar tags are strictly weaker, so mixing ours with the
/// runtime's paths is safe, and the plain type rule already recovered the whole
/// measured difference for a program's own fields. `NtsValue` is the exception,
/// below.
///
/// # What makes this sound here
///
/// Every field is accessed at exactly one LLVM type: the type comes from
/// `field_at`, off the field's HIR type, and it is the same type `emit.rs`
/// would have written in C -- so the tag agrees with the runtime's by
/// construction rather than by coincidence.
///
/// # Erased values: the one struct path
///
/// An erased value is `NtsValue`, `{ uint32_t tag; uint64_t payload; }`, and
/// is read and written as its two scalars, each with the struct-path tag clang
/// gives `value->tag` and `value->payload` (`erased_load`, `erased_store`).
/// A scalar tag would not do: the payload's `"long"` is also the header's
/// count word (`uintptr_t reserved`), and the tag's `"int"` its `flags`, so an
/// inlined `nts_retain` between two reads of one payload would force the second.
/// Under `NtsValue`'s path the two are different bases, and neither contains
/// the other.
///
/// The struct node has to be clang's node, operand for operand, or it is a
/// different `NtsValue` that LTO believes aliases nothing of the runtime's. Its
/// payload member is the target's `uint64_t`, so the tree is the target's
/// (`tbaa_tree`), and `tests/tbaa_tree.rs` asks clang for the runtime header's
/// node on every platform and compares.
///
/// Measured: the old-value read in `TaskControlBlock`'s constructor (an erased
/// field set right after the object was zeroed) crossed the stores of an
/// inlined `nts_retain` under the char node, and kept its release branch;
/// under this path the zero is forwarded and the branch is gone
/// (awfy-richards, #1503).
const SCALAR_TREE: &str = "!0 = !{!\"Simple C/C++ TBAA\"}
!1 = !{!\"omnipotent char\", !0, i64 0}
!2 = !{!\"any pointer\", !1, i64 0}
!3 = !{!\"double\", !1, i64 0}
!4 = !{!\"float\", !1, i64 0}
!5 = !{!\"_Bool\", !1, i64 0}
!6 = !{!\"short\", !1, i64 0}
!7 = !{!\"int\", !1, i64 0}
!8 = !{!\"long\", !1, i64 0}
!9 = !{!\"__int128\", !1, i64 0}
!10 = !{!1, !1, i64 0}
!11 = !{!2, !2, i64 0}
!12 = !{!3, !3, i64 0}
!13 = !{!4, !4, i64 0}
!14 = !{!5, !5, i64 0}
!15 = !{!6, !6, i64 0}
!16 = !{!7, !7, i64 0}
!17 = !{!8, !8, i64 0}
!18 = !{!9, !9, i64 0}
!19 = !{!\"long long\", !1, i64 0}";

/// The module's whole alias tree for `platform`, as clang spells the
/// runtime's: the scalar nodes, then `NtsValue`'s struct node (`!20`) and its
/// two access tags (`!21`, `!22`).
///
/// Only `NtsValue` depends on the target so far. Its payload is a `uint64_t`,
/// which is `unsigned long` where `long` is 64 bits and the C library is not
/// Apple's, and `unsigned long long` on Darwin and Windows. The scalar nodes
/// make the same distinction for `int64_t` and `uintptr_t` and do not yet
/// (#1634).
#[must_use]
pub fn tbaa_tree(platform: Platform) -> String {
    let payload = if platform.abi.long_bits == 64 && !platform.darwin {
        "!8"
    } else {
        "!19"
    };
    format!(
        "{SCALAR_TREE}\n\
         !20 = !{{!\"NtsValue\", !7, i64 0, {payload}, i64 8}}\n\
         !21 = !{{!20, !7, i64 0}}\n\
         !22 = !{{!20, {payload}, i64 8}}"
    )
}

/// `NtsValue.tag`'s and `NtsValue.payload`'s access tags.
const ERASED_TAG_TBAA: &str = ", !tbaa !21";
const ERASED_PAYLOAD_TBAA: &str = ", !tbaa !22";

/// A load of `ty` from `at` into `out`, tagged as C would tag it.
///
/// Every memory read of a value goes through here or `erased_load`, so no
/// erased value is read whole under the char node.
fn typed_load(out: &str, ty: &str, at: &str) -> String {
    if ty == ERASED_TYPE {
        erased_load(out, at)
    } else {
        format!("{out} = load {ty}, ptr {at}{}", tbaa(ty))
    }
}

/// A store of `value`, of type `ty`, to `at`, tagged as C would tag it.
/// An erased store names its locals after `local`, which must be a local name.
fn typed_store(ty: &str, value: &str, at: &str, local: &str) -> String {
    if ty == ERASED_TYPE {
        erased_store(value, at, local)
    } else {
        format!("store {ty} {value}, ptr {at}{}", tbaa(ty))
    }
}

/// An `NtsValue` read as `nts_value_load` reads it: the tag, then the payload,
/// each under its own field's tag. The names are `out`'s, suffixed.
fn erased_load(out: &str, at: &str) -> String {
    format!(
        "{out}.vt = load i32, ptr {at}, align 8{ERASED_TAG_TBAA}\n  \
         {out}.vp.at = getelementptr inbounds i8, ptr {at}, i64 8\n  \
         {out}.vp = load i64, ptr {out}.vp.at, align 8{ERASED_PAYLOAD_TBAA}\n  \
         {out}.vh = insertvalue {ERASED_TYPE} undef, i32 {out}.vt, 0\n  \
         {out} = insertvalue {ERASED_TYPE} {out}.vh, i64 {out}.vp, 1"
    )
}

/// An `NtsValue` written field by field, as C's assignment of one is. The
/// names are `local`'s, suffixed.
fn erased_store(value: &str, at: &str, local: &str) -> String {
    format!(
        "{local}.vt = extractvalue {ERASED_TYPE} {value}, 0\n  \
         {local}.vp = extractvalue {ERASED_TYPE} {value}, 1\n  \
         store i32 {local}.vt, ptr {at}, align 8{ERASED_TAG_TBAA}\n  \
         {local}.vp.at = getelementptr inbounds i8, ptr {at}, i64 8\n  \
         store i64 {local}.vp, ptr {local}.vp.at, align 8{ERASED_PAYLOAD_TBAA}"
    )
}

/// The access tag for a load or store at this LLVM type, as a suffix.
///
/// The mapping is C's, because the memory is shared with C: `i32` is `"int"`
/// whether the field was signed or not, `i64` is `"long"` because that is what
/// `int64_t` and `uintptr_t` are here, and `i8` is the omnipotent char, which
/// aliases everything.
///
/// Anything unrecognised falls to the char node too: a type this does not know
/// is a type whose memory it cannot reason about, and the conservative answer
/// is the one that is never wrong.
fn tbaa(ty: &str) -> &'static str {
    match ty {
        "ptr" => ", !tbaa !11",
        "double" => ", !tbaa !12",
        "float" => ", !tbaa !13",
        "i1" => ", !tbaa !14",
        "i16" => ", !tbaa !15",
        "i32" => ", !tbaa !16",
        "i64" => ", !tbaa !17",
        "i128" => ", !tbaa !18",
        // `i8` included: a character type aliases everything in C. An erased
        // value never arrives here; `typed_load` splits it into its fields.
        _ => ", !tbaa !10",
    }
}

/// What an array holds, taken from the *array*.
///
/// Not from the value being stored, and not from the slot being filled. The
/// element type is what the descriptor was built from, so it is the only one
/// that describes the memory. `ArraySet` used the stored value's type instead:
/// a `number[]` whose descriptor says eight-byte doubles took `store i64`.
/// The width matched, so nothing crashed and nothing was diagnosed -- and every
/// later read of that element was an integer's bits read as a double.
/// `erasure-stored-typed` answered 1.3186118021857029e-314 where node answered
/// 2668900000, which is exactly the one reinterpreted as the other.
///
/// The C backend cannot make this mistake. It writes `elements[i] = value`
/// through a `double *` and C converts on the way in. Here it is written down.
fn array_element(func: &Func, array: ValueId) -> Result<&HirType, Diagnostic> {
    match &func.values[array.0 as usize].ty {
        HirType::Managed(nts_core::hir::ManagedType::View(kind)) => Ok(kind.storage_type()),
        HirType::Managed(nts_core::hir::ManagedType::Template) => {
            Ok(&HirType::Managed(nts_core::hir::ManagedType::String))
        }
        ty => ty
            .indexed_element()
            .ok_or_else(|| refuse(func, "an element access on something that is not an array")),
    }
}

/// One operand of a runtime helper, at the type the runtime declares for it.
///
/// C converts at the call and says nothing. Here every conversion has to be
/// written down -- and at *every* call, not only the ones `call` renders. The
/// signature table existed and exactly one code path consulted it, so a length
/// specialization had narrowed to an `i32` was handed to `nts_array_new(ptr,
/// double)` as an `i32`, an index narrowed the other way was handed to
/// `nts_unit_fn(ptr, i32)` as a `double`, and neither module assembled.
///
/// Any conversion lines go into `before`, because they have to be emitted
/// ahead of the call rather than inside its argument list.
fn helper_operand(
    func: &Func,
    out: &str,
    target: &str,
    at: usize,
    value: ValueId,
    before: &mut Vec<String>,
) -> Result<Operand<'static>, Diagnostic> {
    let have = ty_of(&func.values[value.0 as usize].ty, func)?;
    let want = signatures::signature(target)
        .and_then(|known| known.params.get(at))
        .map_or(have, |spec| spec.split_whitespace().next().unwrap_or(spec));
    if want == have {
        return Ok(Operand::new(have, name(value)));
    }
    let slot = format!("{out}.a{}", value.0);
    before.push(converted(&slot, have, want, &name(value), func)?);
    Ok(Operand::new(want, slot))
}

/// `declare` for a function this backend could not render.
///
/// Types only and no `internal`: LLVM has no such thing as an internal
/// declaration, and external is what makes the link fail with the function's
/// name in the message rather than the module fail to parse.
fn refused_declaration(program: &Emission<'_>, func: &Func, platform: Platform) -> Option<String> {
    // Only the signature's types: the slots it would declare go unused.
    let mut frame = frames::Frame::new(Site::function(func), platform, false);
    if let Some(signature) = optional::signature(func, platform, &mut frame).ok()? {
        return Some(format!(
            "declare {}{} {}({}) nounwind",
            platform.extension(&func.return_type),
            signature.returns,
            program.source_function(&func.name),
            signature.parameters.join(", ")
        ));
    }
    let returns = return_ty_of(&func.return_type, func).ok()?;
    let mut params = Vec::new();
    for param in &func.params {
        if param.ty == HirType::Erased {
            // Two scalars, the same split `function` makes for a definition.
            params.push("i32".to_owned());
            params.push("i64".to_owned());
        } else {
            // A parameter's extension follows its type; a result's precedes.
            let ty = ty_of(&param.ty, func).ok()?;
            params.push(
                format!("{ty} {}", platform.extension(&param.ty))
                    .trim_end()
                    .to_owned(),
            );
        }
    }
    Some(format!(
        "declare {}{returns} {}({}) nounwind",
        platform.extension(&func.return_type),
        program.source_function(&func.name),
        params.join(", ")
    ))
}

/// An erased value: the tag, and the union's eightbyte as an integer.
const ERASED_TYPE: &str = "{ i32, i64 }";

/// An erased value handed to a runtime helper as operand `at` of one call:
/// its two scalars on System V, where clang splits sixteen bytes into two
/// registers, a pointer to its copy on Win64 (`indirect`), and on arm64 the
/// two words AAPCS64 passes a sixteen-byte struct in, `[2 x i64]` -- the tag
/// in the low half of the first, the payload the second.
fn erased_argument(
    platform: Platform,
    value: &str,
    out: &str,
    at: usize,
    lines: &mut Vec<String>,
) -> Vec<Operand<'static>> {
    if indirect::applies(platform) {
        return vec![indirect::argument(ERASED_TYPE, value, at, lines)];
    }
    if platform.arch == Arch::Aarch64 {
        lines.push(format!(
            "{out}.t{at} = extractvalue {ERASED_TYPE} {value}, 0"
        ));
        lines.push(format!("{out}.w{at} = zext i32 {out}.t{at} to i64"));
        lines.push(format!(
            "{out}.p{at} = extractvalue {ERASED_TYPE} {value}, 1"
        ));
        lines.push(format!(
            "{out}.h{at} = insertvalue [2 x i64] undef, i64 {out}.w{at}, 0"
        ));
        lines.push(format!(
            "{out}.a{at} = insertvalue [2 x i64] {out}.h{at}, i64 {out}.p{at}, 1"
        ));
        return vec![Operand::new("[2 x i64]", format!("{out}.a{at}"))];
    }
    lines.push(format!(
        "{out}.t{at} = extractvalue {ERASED_TYPE} {value}, 0"
    ));
    lines.push(format!(
        "{out}.p{at} = extractvalue {ERASED_TYPE} {value}, 1"
    ));
    vec![
        Operand::new("i32", format!("{out}.t{at}")),
        Operand::new("i64", format!("{out}.p{at}")),
    ]
}

/// A runtime helper's call when the platform answers its sixteen-byte result
/// other than as the value: Win64 through a hidden pointer or XMM0
/// (`indirect`), arm64 as two words. `None` where the result is the value.
fn wide_result(
    func: &Func,
    platform: Platform,
    ty: &HirType,
    out: &str,
    helper: &str,
    arguments: &[Operand<'_>],
) -> Result<Option<String>, Diagnostic> {
    if indirect::applies(platform) && indirect::is_indirect(ty) {
        return indirect::call_returning(
            Site::function(func),
            platform,
            out,
            helper,
            arguments,
            ty,
        )
        .map(Some);
    }
    if platform.arch == Arch::Aarch64 && *ty == HirType::Erased {
        return two_word_result(func, platform, out, helper, arguments).map(Some);
    }
    Ok(None)
}

/// A runtime helper's erased result on arm64: AAPCS64 answers sixteen bytes
/// in two registers, `[2 x i64]`, the tag the low half of the first -- the
/// inverse of `erased_argument`'s spelling.
fn two_word_result(
    func: &Func,
    platform: Platform,
    out: &str,
    helper: &str,
    arguments: &[Operand<'_>],
) -> Result<String, Diagnostic> {
    let call = runtime_call::call(Site::function(func), platform, helper, arguments)?;
    Ok([
        format!("{out}.a = {call}"),
        format!("{out}.w = extractvalue [2 x i64] {out}.a, 0"),
        format!("{out}.t = trunc i64 {out}.w to i32"),
        format!("{out}.p = extractvalue [2 x i64] {out}.a, 1"),
        format!("{out}.h = insertvalue {ERASED_TYPE} undef, i32 {out}.t, 0"),
        format!("{out} = insertvalue {ERASED_TYPE} {out}.h, i64 {out}.p, 1"),
    ]
    .join("\n  "))
}

/// The tags, which are `typeof`'s answers in `typeof`'s order.
///
/// Read from the middle end rather than restated: `hir::tags` is where the
/// order is decided, and the order is load-bearing -- `"object"` is the range
/// test `tag >= OBJECT`, which is why `FUNCTION` sits below it.
fn tag_of(ty: &HirType) -> Option<u32> {
    use nts_core::hir::tags;
    Some(match ty {
        HirType::Bool => tags::BOOLEAN,
        HirType::Float { .. } | HirType::Int { .. } => tags::NUMBER,
        HirType::Managed(nts_core::hir::ManagedType::String) => tags::STRING,
        // A closure answers `"function"` to `typeof`, so it carries its own
        // tag -- told apart by the id rather than by the layout, because that
        // is all this sees. The C backend has had this case since closures
        // became values; here they fell into `OBJECT` below, and
        // `tests/programs/absent` read 42 where node reads 45.
        HirType::Managed(nts_core::hir::ManagedType::Object(ty))
            if nts_core::hir::is_closure_type(*ty) =>
        {
            tags::FUNCTION
        }
        // And a symbol answers `"symbol"`, for the same reason and with the
        // same failure mode: it fell into `OBJECT` below, `tests/programs/symbol-values`
        // disagreed with node on this lane and agreed on the C one, and the
        // comment above about closures had already described the shape. The
        // second time a wildcard over `Managed` has answered for a newcomer
        // here.
        HirType::Managed(nts_core::hir::ManagedType::Symbol) => tags::SYMBOL,
        HirType::Managed(nts_core::hir::ManagedType::BoxedBigInt) => tags::BIGINT,
        HirType::Managed(_) => tags::OBJECT,
        HirType::Void => tags::UNDEFINED,
        // A counted C library's object: its family's tag in the handle block,
        // from the one table the C backend reads too.
        HirType::NativePointer(pointee) => tags::erased_handle_tag(pointee)?,
        _ => return None,
    })
}

/// `NtsHeader`, as LLVM's own struct type: the same fields in the same order,
/// so it is laid out the way clang lays out the C one.
const HEADER_TYPE: &str = "%NtsHeader = type { ptr, i64, i32, i32 }";

/// The string data actually referenced by kept LLVM output.
///
/// A literal is static storage with an immortal count, so nothing ever tries to
/// free it. Emitted as code *units* rather than as an LLVM string constant for
/// the reason the C backend gives: an escape rule that is not JavaScript's is a
/// different string, and a wide literal is not bytes at all.
///
/// Returns the text and how many literals it defines, each with a word in
/// `@nts_static_hashes` after the runtime's own.
fn literals(
    program: &Program,
    pool: &LiteralPool,
    kept: &std::collections::BTreeSet<&str>,
    platform: Platform,
    diagnostics: &mut Vec<Diagnostic>,
) -> (String, usize) {
    // The %NtsHeader, pointer, and i32 hash precede the typed unit array.
    const _: () = assert!(nts_core::hir::layout::STRING_UNITS.is_multiple_of(2));
    let mut out = String::new();
    let _ = writeln!(out, "{HEADER_TYPE}");
    // What to run, how to drop it unrun, and the frame both act on. Named
    // `%struct.NtsTask` because that is what the runtime's own signature says
    // it passes `byval`, and the two have to agree.
    let _ = writeln!(out, "%struct.NtsTask = type {{ ptr, ptr, ptr }}");
    let _ = writeln!(out, "@nts_desc_string1 = external constant %NtsDescriptor");
    let _ = writeln!(out, "@nts_desc_string2 = external constant %NtsDescriptor");
    // The `function_name` of a bound function whose target is a value.
    let _ = writeln!(
        out,
        "@nts_bound_function_name = external constant %NtsHeader"
    );
    // What a string-building helper answers past the language's limit: a
    // string's header, data pointer and hash, which a part's measure reads.
    // Named by the limit the program is built for, and, in a program that
    // builds strings, referenced from a retained constant, so that only a
    // runtime compiled for the same limit links (`NTS_STRING_LIMIT_IS`); the
    // reference costs no instruction. A program that builds no string cannot
    // tell one limit from another, and may link without the runtime at all.
    let refused = concat::refused_string(program.string_limit);
    let _ = writeln!(
        out,
        "{refused} = external constant {{ %NtsHeader, ptr, i32 }}"
    );
    if nts_core::hir::string_limit::builds_strings(program) {
        let _ = writeln!(
            out,
            "@nts_string_limit_witness = internal constant ptr {refused}\n\
             @llvm.used = appending global [1 x ptr] [ptr @nts_string_limit_witness], section \"llvm.metadata\""
        );
    }
    let templates = template_data(program, pool, &pool.templates(kept));
    let definitions = pool.definitions(kept);
    let first = nts_core::hir::layout::RUNTIME_STATIC_STRINGS as usize;
    for (at, (index, text)) in definitions.iter().enumerate() {
        let slot = first + at;
        let units: Vec<u16> = text.encode_utf16().collect();
        let wide = nts_core::hir::layout::string_literal_wide(&units);
        let (element, descriptor, width_flag) = if wide {
            ("i16", "@nts_desc_string2", 1)
        } else {
            ("i8", "@nts_desc_string1", 0)
        };
        // Constant, so that LLVM folds work over the text; the hash word
        // holds the literal's index into the static-string hash table,
        // whose word the runtime fills under the process key the first time
        // the literal is hashed (the C backend's `emit_literals`).
        let flags = width_flag | nts_core::hir::layout::string_literal_flags(&units);
        // One more unit than the string holds, kept at zero, so a narrow one
        // can be handed to C directly.
        let mut data: Vec<String> = units
            .iter()
            .map(|unit| format!("{element} {unit}"))
            .collect();
        data.push(format!("{element} 0"));
        let shape = format!("{{ %NtsHeader, ptr, i32, [{} x {element}] }}", data.len());
        let _ = writeln!(
            out,
            "@nts_str_{index} = internal constant {shape} \
             {{ %NtsHeader {{ ptr {descriptor}, i64 {immortal}, i32 {flags}, i32 {length} }}, \
             ptr getelementptr inbounds ({shape}, ptr @nts_str_{index}, i32 0, i32 3, i32 0), \
             i32 {slot}, [{count} x {element}] [{}] }}",
            data.join(", "),
            count = data.len(),
            immortal = nts_core::hir::layout::IMMORTAL,
            length = units.len(),
        );
    }
    if !definitions.is_empty() {
        // The runtime's words and one per literal, which `entry_points`
        // hands to the runtime.
        let _ = writeln!(
            out,
            "@nts_static_hashes = internal global [{} x i32] zeroinitializer",
            first + definitions.len()
        );
    }
    out.push_str(&templates);
    let site = runtime_call::Site::synthetic(program, "computed field lookup");
    match key_names::data(pool, kept, &definitions, (site, platform)) {
        Ok(key_names) => out.push_str(&key_names),
        Err(diagnostic) => diagnostics.push(diagnostic),
    }

    (out, definitions.len())
}

fn template_data(
    program: &Program,
    pool: &LiteralPool,
    needed: &std::collections::BTreeSet<u32>,
) -> String {
    let mut out = String::new();
    for object in nts_core::hir::templates::objects(program) {
        if !needed.contains(&object.site) {
            continue;
        }
        let pieces: Vec<String> = object
            .cooked
            .iter()
            .map(|text| {
                let index = pool.string(text);
                format!("ptr @nts_str_{index}")
            })
            .collect();
        let site = object.site;
        let count = pieces.len();
        let _ = writeln!(
            out,
            "@__nts_template_{site}_items = internal constant [{count} x ptr] [{}]",
            pieces.join(", ")
        );
        let _ = writeln!(
            out,
            "@__nts_template_{site} = internal constant {{ %NtsHeader, i32, ptr, [2 x i32] }} {{ %NtsHeader {{ ptr @nts_desc_ref, i64 {}, i32 {}, i32 {count} }}, i32 {count}, ptr @__nts_template_{site}_items, [2 x i32] zeroinitializer }}",
            nts_core::hir::layout::IMMORTAL,
            nts_core::hir::layout::TEMPLATE_IMMUTABLE
        );
    }

    out
}

/// `NtsDescriptor`, as LLVM's own struct type.
///
/// The field *types* in the runtime's order, not hand-computed offsets. LLVM
/// lays a struct out with the same rules clang does, so declaring the same
/// fields in the same order matches by construction -- which is the whole
/// difference between this and deriving an ABI, and it is why there is nothing
/// here to get wrong by four bytes.
///
/// **It was four bytes short**, which that sentence did not notice: the C
/// struct ends in `element`, which this type left out, so an array descriptor
/// this backend emitted had its element kind read from whatever followed it.
/// Zero there refuses, which is how it went unseen. The type now carries every
/// field, `foreign` and `foreign_slots` after `element` as in the runtime.
///
/// And `to_string`, how an object of the type prints (`Program::printed`), and
/// `function_name`, what a function of it is called (`Program::function_names`),
/// the owned managed-edge release/trace callbacks, the fixed string-message
/// offset, and `release_foreign`, last: the runtime's walk for a layout with an
/// erased or a foreign slot, and null for one that can hold nothing foreign.
const DESCRIPTOR_TYPE: &str = "%NtsDescriptor = type { i32, i32, i32, i32, ptr, ptr, ptr, i32, \
     ptr, i32, i32, ptr, ptr, ptr, ptr, ptr, i32, i32, ptr }";

/// `NTS_KIND_OBJECT`. The other kinds belong to the runtime's own types.
const KIND_OBJECT: u32 = 2;

/// `NTS_KIND_TUPLE`, which is not one of those: a tuple is laid out here and
/// the runtime never allocates one. It exists so `Array.isArray` can answer for
/// a heterogeneous tuple, which the language calls an Array and which this
/// compiler lays out as a struct.
const KIND_TUPLE: u32 = 6;

/// One global per class that shares a shape.
///
/// Identical in every field a descriptor holds and differing in its **address**,
/// which is what `nts_is_class` compares, and in the name it reports as its own.
/// See `descriptor_for`; the C backend emits the same pair and
/// `tests/programs/two-classes-one-descriptor` holds both lanes to it.
/// A descriptor's fields after its name, for the shape (`None`) or for one
/// class sharing it: they differ in how the object prints.
type DescriptorTail<'a> =
    &'a dyn Fn(Option<&nts_core::hir::ClassIdentity>) -> (String, Option<String>);

/// How an object of `layout`, or of one class sharing it, prints
/// (`Program::printing`), as the descriptor's `to_string` slot. Null where
/// nothing says, which the runtime refuses by name.
fn to_string_slot(
    program: &Emission<'_>,
    layout: &nts_core::hir::Layout,
    class: Option<&nts_core::hir::ClassIdentity>,
) -> String {
    match program.printing(layout, class) {
        Some(Printed::By(function)) => program
            .source_symbols
            .declaration(&Callee::Direct(function.clone()))
            .and_then(|f| program.entry_parameters.printer_adapter(f))
            .map_or_else(
                || format!("ptr {}", program.source_function(function)),
                |name| format!("ptr @{name}"),
            ),
        Some(Printed::Object) => "ptr @nts_object_to_string".to_owned(),
        Some(Printed::Function) => "ptr @nts_function_to_string".to_owned(),
        Some(Printed::BoundFunction) => "ptr @nts_bound_function_to_string".to_owned(),
        Some(Printed::Refused) | None => "ptr null".to_owned(),
    }
}

fn primitive_descriptors(
    out: &mut String,
    program: &Emission<'_>,
    layout: &nts_core::hir::Layout,
    emitted: &mut std::collections::BTreeSet<String>,
    platform: Platform,
    diagnostics: &mut Vec<Diagnostic>,
) -> BTreeMap<Option<u32>, String> {
    let mut tables = BTreeMap::new();
    let sharing = program.identities.at(layout);
    for class in std::iter::once(None).chain(sharing.distinct().iter().copied().map(Some)) {
        let Some(methods) = program.primitive_methods(layout, class) else {
            continue;
        };
        let mut entry = |function: Option<&str>| {
            let Some(function) = function else {
                return String::from("ptr null");
            };
            let adapter = global(&format!(
                "{}.primitive",
                program.source_symbols.function(function)
            ));
            if !emitted.contains(&adapter) {
                let site = Site::synthetic(program, function);
                let callee = match DirectCallee::compiled(site, platform, program, function) {
                    Ok(callee) => callee,
                    Err(diagnostic) => {
                        diagnostics.push(diagnostic);
                        return String::from("ptr null");
                    }
                };
                let call = runtime_call::direct("{ i32, i64 }", &callee, "ptr %object");
                let _ = writeln!(
                    out,
                    "define internal void {adapter}(ptr %object, ptr %result) {{\nentry:\n  %value = {call}\n  store {{ i32, i64 }} %value, ptr %result, align 8\n  ret void\n}}"
                );
                emitted.insert(adapter.clone());
            }
            format!("ptr {adapter}")
        };
        let value_of = entry(methods.value_of.as_deref());
        let to_string = entry(methods.to_string.as_deref());
        let printer = to_string_slot(program, layout, class);
        tables.insert(
            class.map(|class| class.symbol),
            format!("{{ {value_of}, {to_string}, {printer}, i8 0 }}"),
        );
    }
    tables
}

fn descriptor_constant(
    out: &mut String,
    spelling: &str,
    body: &str,
    methods: Option<&str>,
    probe: Option<&str>,
) {
    if let Some(probe) = probe {
        let (types, values) = methods.map_or_else(
            || (String::new(), String::new()),
            |methods| {
                let ty = "{ ptr, ptr, ptr, i8 }";
                (format!(", {ty}"), format!(", {ty} {methods}"))
            },
        );
        let _ = writeln!(
            out,
            "@nts_desc_{spelling} = internal constant {{ %NtsDescriptor{types}, ptr }} \
             {{ %NtsDescriptor {{ {body} }}{values}, ptr @{probe} }}"
        );
    } else if let Some(methods) = methods {
        let ty = "{ ptr, ptr, ptr, i8 }";
        let _ = writeln!(
            out,
            "@nts_desc_{spelling} = internal constant {{ %NtsDescriptor, {ty} }} \
             {{ %NtsDescriptor {{ {body} }}, {ty} {methods} }}"
        );
    } else {
        let _ = writeln!(
            out,
            "@nts_desc_{spelling} = internal constant %NtsDescriptor {{ {body} }}"
        );
    }
}

fn class_descriptors(
    out: &mut String,
    program: &Emission<'_>,
    layout: &nts_core::hir::Layout,
    tag: &str,
    body: (&str, DescriptorTail<'_>, Option<&str>),
) {
    let (head, tail, probe) = body;
    let sharing = program.identities.at(layout);
    // Each class its own tail, which carries how it prints.
    for class in sharing.distinct() {
        let spelling = format!("{tag}__{}", identity_suffix(sharing, class));
        name_constant(out, &spelling, &class.name);
        let (fields, methods) = tail(Some(class));
        let body = format!("{head}, ptr @nts_name_{spelling}, {fields}");
        descriptor_constant(out, &spelling, &body, methods.as_deref(), probe);
    }
}

/// The construction entry of each published class laid out as `layout`: the
/// one symbol the Node-API layer needs from the program besides its
/// functions. It allocates with the class's own descriptor, chosen by the
/// constructor's receiver as the C backend's construction hole chooses it,
/// and hands back the header, so nothing outside reads a field without a
/// method. Written only after the layout's descriptor, which it names.
fn construction_factories<'e>(
    out: &mut String,
    program: &Emission<'_>,
    platform: Platform,
    layout: &nts_core::hir::Layout,
    entries: impl Iterator<Item = &'e ConstructionEntry<'e>>,
    diagnostics: &mut Vec<Diagnostic>,
) {
    for entry in entries {
        let descriptor = descriptor_for(program, layout, Some(entry.class.receiver));
        match runtime_call::call(
            Site::synthetic(program, entry.class.emitted),
            platform,
            "nts_object_new",
            &[Operand::new("ptr", format!("@nts_desc_{descriptor}"))],
        ) {
            Ok(allocate) => {
                let _ = writeln!(
                    out,
                    "define ptr {}() nounwind {{\nentry:\n  %made = {allocate}\n  ret ptr %made\n}}",
                    global(&entry.symbol())
                );
            }
            Err(diagnostic) => diagnostics.push(diagnostic),
        }
    }
}

/// A layout's name as a C string constant, terminator and all: the runtime
/// prints it, so the NUL is part of the data rather than an artefact.
fn name_constant(out: &mut String, tag: &str, name: &str) {
    let bytes = name.len() + 1;
    let _ = writeln!(
        out,
        "@nts_name_{tag} = internal constant [{bytes} x i8] c\"{name}\\00\""
    );
}

/// Which of the two an emitted layout carries.
///
/// A function rather than four lines inside `descriptors`, which is already at
/// its length limit -- and the better shape anyway: the question is about a
/// layout and not about the loop that happens to be walking them.
fn descriptor_kind(name: &str) -> u32 {
    if nts_core::hir::is_tuple_layout_name(name) {
        KIND_TUPLE
    } else {
        KIND_OBJECT
    }
}

/// Every descriptor the program needs, with the tables they point at.
///
/// What goes *in* one is already shared: `cyclic_layouts` and
/// `reference_fields` are `nts_core::hir`'s, and the offsets are the layout
/// engine's. Only the rendering is the backend's, which is what a backend is.
fn dispatch_location(program: &Program) -> nts_diagnostics::Location {
    program.funcs.first().map_or(
        nts_diagnostics::Location {
            file: nts_diagnostics::SourceId(0),
            span: nts_diagnostics::Span::new(0, 0),
        },
        |func| func.origin.location,
    )
}

fn native_column(
    program: &Program,
    selector: u32,
    location: nts_diagnostics::Location,
) -> Result<u32, Diagnostic> {
    program.native_column(selector).ok_or_else(|| {
        Diagnostic::error(
            "NTS5001",
            format!("logical selector {selector} has no native dispatch column"),
            location,
        )
    })
}

#[expect(
    clippy::too_many_lines,
    reason = "writes one descriptor from the layout and its publication plans"
)]
fn descriptors(
    program: &Emission<'_>,
    pool: &LiteralPool,
    platform: Platform,
    constructions: &[ConstructionEntry<'_>],
    diagnostics: &mut Vec<Diagnostic>,
) -> String {
    let mut out = String::new();
    let _ = writeln!(out, "{DESCRIPTOR_TYPE}");
    let cyclic = &program.cycle_graph.cyclic;
    let mut emitted_rows = std::collections::BTreeSet::new();
    no_methods_row(&mut out, program);
    let mut primitive_adapters = std::collections::BTreeSet::new();
    for (index, layout) in program.layouts.iter().enumerate() {
        let Some(placed) = nts_core::hir::layout::place(&layout.fields) else {
            continue;
        };
        let tag = descriptor_name(layout);
        let mut offsets = |which: &str, wanted: &[u32]| -> String {
            if wanted.is_empty() {
                return "ptr null".to_owned();
            }
            let entries: Vec<String> = wanted.iter().map(|at| format!("i32 {at}")).collect();
            let _ = writeln!(
                out,
                "@nts_{which}_{tag} = internal constant [{} x i32] [{}]",
                wanted.len(),
                entries.join(", ")
            );
            format!("ptr @nts_{which}_{tag}")
        };
        // The *pointer* slots, not every slot that may hold a reference: an
        // erased one belongs in the table below and in this one it would be
        // read as a pointer. See `HirType::holds_a_pointer`.
        let release = nts_codegen_common::release::Fields::of(layout);
        let references: Vec<u32> = release
            .managed
            .iter()
            .filter_map(|at| placed.offsets.get(*at).copied())
            .collect();
        let erased: Vec<u32> = release
            .erased
            .iter()
            .filter_map(|at| placed.offsets.get(*at).copied())
            .collect();
        let reference_table = offsets("refs", &references);
        let erased_table = offsets("erased", &erased);
        let (foreign, foreign_table) = foreign_slots(&mut out, layout, &placed.offsets, &tag);
        let fields = (&tag[..], &references[..], &erased[..]);
        // Each pointer field's release: its static type's typed release where
        // that layout has one, which still checks the object it is given.
        let children: Vec<Option<String>> = release
            .managed
            .iter()
            .filter(|at| placed.offsets.get(**at).is_some())
            .map(|at| {
                program
                    .typed
                    .for_type(&layout.fields[*at].ty)
                    .map(|child| typed_release_symbol(&program.layouts[child]))
            })
            .collect();
        let release_fields = match reference_fields(
            &mut out,
            (program.source, platform),
            fields,
            (Action::Release, &children),
        ) {
            Ok(fields) => fields,
            Err(diagnostic) => {
                diagnostics.push(diagnostic);
                continue;
            }
        };
        let trace_fields = if program.provider == nts_core::hir::Memory::ReferenceCounting {
            match reference_fields(
                &mut out,
                (program.source, platform),
                fields,
                (Action::Trace, &[]),
            ) {
                Ok(fields) => fields,
                Err(diagnostic) => {
                    diagnostics.push(diagnostic);
                    continue;
                }
            }
        } else {
            "ptr null".to_owned()
        };
        // The class's dispatch table, where the hierarchy has one. A slot the
        // class does not implement is null, which is unreachable: a call only
        // uses a slot the receiver's static type declares, and every class at
        // or below that type fills it.
        let methods = match vtable(&mut out, program, layout, &tag, &mut emitted_rows) {
            Ok(table) => table,
            Err(why) => {
                diagnostics.push(Diagnostic::error(
                    "NTS5001",
                    why,
                    dispatch_location(program),
                ));
                continue;
            }
        };
        // A named function used as a value is one object, so it is emitted
        // rather than allocated: nothing in it but the header, and immortal.
        // `NTS_IMMORTAL` in the count word is what keeps reference counting
        // away from storage that was never allocated and must never be freed.
        if wants_a_static_instance(program, layout) {
            let storage = if layout.is_intrinsic(program) {
                "constant"
            } else {
                "global"
            };
            // The header spelled out rather than named: `%NtsHeader` is
            // declared further down the module, and a named struct type has to
            // exist before an initializer uses it.
            let _ = writeln!(
                out,
                "@{} = internal {storage} {{ ptr, i64, i32, i32 }} \
                 {{ ptr @nts_desc_{tag}, i64 {}, i32 0, i32 0 }}",
                static_closure_name(layout),
                nts_core::hir::layout::IMMORTAL
            );
        }
        name_constant(&mut out, &tag, &layout.name);
        let probe = closed_pair::write(&mut out, program, index);
        let is_cyclic = if probe.is_some() {
            nts_codegen_common::release::CYCLIC_CLOSED_PAIR
        } else {
            u32::from(cyclic.get(index).copied().unwrap_or(true))
        };
        // Everything that does not depend on *which* class, so the shape's
        // global and the per-class ones cannot drift apart.
        let head = format!(
            "i32 {}, i32 {}, i32 {}, i32 {is_cyclic}, {reference_table}, {methods}",
            descriptor_kind(&layout.name),
            placed.size,
            references.len()
        );
        // `element` is `NTS_ARRAY_UNKNOWN` for an object, as in C. How it
        // prints (`Program::printed`) and what a function of it is called
        // (`Program::function_names`) last, null where nothing says, which the
        // runtime refuses by name.
        let function_name = match program.function_names.get(&layout.name) {
            Some(FunctionName::Is(text)) => {
                let index = pool.string(&JsText::from(text));
                format!("ptr @nts_str_{index}")
            }
            Some(FunctionName::Bound) => "ptr @nts_bound_function_name".to_owned(),
            None => "ptr null".to_owned(),
        };
        let message_offset = layout
            .message_field()
            .map_or(0, |field| placed.offsets[field as usize]);
        // How its foreign contents are given up: the runtime's walk where it
        // has an erased or a foreign slot, and nothing where it can hold none
        // (the C backend's `emit_descriptors` says why).
        let release_foreign = if erased.is_empty() && foreign == 0 {
            "ptr null"
        } else {
            "ptr @nts_release_foreign"
        };
        let tables = primitive_descriptors(
            &mut out,
            program,
            layout,
            &mut primitive_adapters,
            platform,
            diagnostics,
        );
        let tail = |class: Option<&nts_core::hir::ClassIdentity>| {
            let methods = tables.get(&class.map(|class| class.symbol));
            let printer = if program
                .primitive_methods(layout, class)
                .is_some_and(|methods| methods.to_string.is_some())
            {
                "ptr @nts_coercing_object_to_string".to_owned()
            } else {
                to_string_slot(program, layout, class)
            };
            let flags = i32::from(methods.is_some());
            let fields = format!(
                "i32 {}, {erased_table}, i32 0, i32 {foreign}, {foreign_table}, \
                 {printer}, {function_name}, {release_fields}, {trace_fields}, \
                 i32 {message_offset}, i32 {flags}, {release_foreign}",
                erased.len(),
            );
            (fields, methods.cloned())
        };
        let (fields, methods) = tail(None);
        let body = format!("{head}, ptr @nts_name_{tag}, {fields}");
        descriptor_constant(&mut out, &tag, &body, methods.as_deref(), probe.as_deref());
        class_descriptors(
            &mut out,
            program,
            layout,
            &tag,
            (&head, &tail, probe.as_deref()),
        );
        let entries = constructions.iter().filter(|entry| entry.layout == index);
        construction_factories(&mut out, program, platform, layout, entries, diagnostics);
    }
    array_descriptors(&mut out, program);
    record_array_descriptors(&mut out, program);
    view_class_descriptors(&mut out, program);
    if let Err(diagnostic) = typed_releases(&mut out, program, platform) {
        diagnostics.push(diagnostic);
    }
    if let Err(diagnostic) = typed_array_descriptors(&mut out, program, platform) {
        diagnostics.push(diagnostic);
    }
    out
}

/// A layout's release specialized by type (`nts_runtime.h`, "A release
/// specialized by type"), as the C backend names its own.
fn typed_release_symbol(layout: &nts_core::hir::Layout) -> String {
    format!("@__nts_typed_release_{}", descriptor_name(layout))
}

/// Every typed release, from the shared plan: the same tests and the same
/// fields, in the same order, as the C backend's `emit_typed_releases`.
fn typed_releases(
    out: &mut String,
    program: &Emission<'_>,
    platform: Platform,
) -> Result<(), Diagnostic> {
    use nts_codegen_common::release::{ARRIVAL_COUNT, Counting};
    use nts_core::hir::layout::{DYING, IMMORTAL};
    let site = || Site::synthetic(program, "typed releases");
    let counted = program.counting == Counting::Operations;
    for (at, layout) in program.layouts.iter().enumerate() {
        let Some(plan) = program.typed.of(at) else {
            continue;
        };
        let Some(placed) = nts_core::hir::layout::place(&layout.fields) else {
            continue;
        };
        let tag = descriptor_name(layout);
        let mut text = String::new();
        let _ = writeln!(
            text,
            "define internal void {}(ptr %object) {{\nentry:",
            typed_release_symbol(layout)
        );
        let _ = writeln!(text, "  %null = icmp eq ptr %object, null");
        let _ = writeln!(text, "  br i1 %null, label %other, label %check\ncheck:");
        let _ = writeln!(text, "  %descriptor = load ptr, ptr %object");
        // Every descriptor an object of this layout can carry: the shape's,
        // and one per class sharing it (`class_descriptors`).
        let sharing = program.identities.at(layout);
        let mut symbols = vec![format!("@nts_desc_{tag}")];
        symbols.extend(
            sharing
                .distinct()
                .iter()
                .map(|class| format!("@nts_desc_{tag}__{}", identity_suffix(sharing, class))),
        );
        let mut mine = String::from("false");
        for (index, symbol) in symbols.iter().enumerate() {
            let _ = writeln!(text, "  %is{index} = icmp eq ptr %descriptor, {symbol}");
            let _ = writeln!(text, "  %mine{index} = or i1 {mine}, %is{index}");
            mine = format!("%mine{index}");
        }
        let _ = writeln!(text, "  br i1 {mine}, label %mine, label %other\nother:");
        let _ = writeln!(
            text,
            "  {}",
            runtime_call::call(
                site(),
                platform,
                "nts_release",
                &[Operand::new("ptr", "%object")]
            )?
        );
        let _ = writeln!(text, "  ret void\nmine:");
        // Its arrival, where `nts_release` would have counted it: only in a
        // counting build, so an ordinary one carries no hook at all.
        if counted {
            let _ = writeln!(
                text,
                "  {}",
                runtime_call::call(site(), platform, ARRIVAL_COUNT, &[])?
            );
        }
        let _ = writeln!(
            text,
            "  %count.at = getelementptr inbounds i8, ptr %object, i64 8"
        );
        let _ = writeln!(
            text,
            "  %flags.at = getelementptr inbounds i8, ptr %object, i64 16"
        );
        let _ = writeln!(text, "  %count = load i64, ptr %count.at");
        let _ = writeln!(text, "  %flags = load i32, ptr %flags.at");
        let _ = writeln!(text, "  %last = icmp eq i64 %count, 1");
        let _ = writeln!(text, "  br i1 %last, label %dies, label %lives\ndies:");
        let _ = writeln!(text, "  store i64 0, ptr %count.at");
        let _ = writeln!(text, "  %dying = or i32 %flags, {DYING}");
        let _ = writeln!(text, "  store i32 %dying, ptr %flags.at");
        typed_release_fields(&mut text, program, platform, (layout, &placed, plan))?;
        let _ = writeln!(
            text,
            "  {}",
            runtime_call::call(
                site(),
                platform,
                "nts_object_reclaim",
                &[Operand::new("ptr", "%object")]
            )?
        );
        let _ = writeln!(text, "  ret void\nlives:");
        let _ = writeln!(text, "  %immortal = icmp eq i64 %count, {IMMORTAL}");
        let _ = writeln!(text, "  %marked = and i32 %flags, {DYING}");
        let _ = writeln!(text, "  %dead = icmp ne i32 %marked, 0");
        let _ = writeln!(text, "  %kept = or i1 %immortal, %dead");
        let _ = writeln!(text, "  br i1 %kept, label %done, label %less\nless:");
        let _ = writeln!(text, "  %fewer = sub i64 %count, 1");
        let _ = writeln!(text, "  store i64 %fewer, ptr %count.at");
        let _ = writeln!(text, "  br label %done\ndone:");
        let _ = writeln!(text, "  ret void\n}}");
        out.push_str(&text);
    }
    Ok(())
}

/// A typed release's fields, given up in order: each through its static
/// type's typed release where the plan names one, else `nts_release`.
fn typed_release_fields(
    text: &mut String,
    program: &Emission<'_>,
    platform: Platform,
    (layout, placed, plan): (
        &nts_core::hir::Layout,
        &nts_core::hir::layout::Placement,
        &nts_codegen_common::release::TypedRelease,
    ),
) -> Result<(), Diagnostic> {
    let site = || Site::synthetic(program, "typed releases");
    let fields = nts_codegen_common::release::Fields::of(layout);
    for (index, (field, child)) in fields.managed.iter().zip(&plan.children).enumerate() {
        let Some(offset) = placed.offsets.get(*field) else {
            return Err(site().refuse("a typed release of a field with no placement"));
        };
        let _ = writeln!(
            text,
            "  %f{index}.at = getelementptr inbounds i8, ptr %object, i64 {offset}"
        );
        let _ = writeln!(text, "  %f{index} = load ptr, ptr %f{index}.at");
        let _ = writeln!(text, "  %f{index}.live = icmp ne ptr %f{index}, null");
        let _ = writeln!(
            text,
            "  br i1 %f{index}.live, label %f{index}.release, label %f{index}.next\nf{index}.release:"
        );
        let call = match child {
            Some(child) => runtime_call::direct(
                "void",
                &DirectCallee::global(
                    site(),
                    platform,
                    typed_release_symbol(&program.layouts[*child]),
                )?,
                Operand::new("ptr", format!("%f{index}")),
            ),
            None => runtime_call::call(
                site(),
                platform,
                "nts_release",
                &[Operand::new("ptr", format!("%f{index}"))],
            )?,
        };
        let _ = writeln!(text, "  {call}");
        let _ = writeln!(text, "  br label %f{index}.next\nf{index}.next:");
    }
    Ok(())
}

/// The element layouts whose arrays get a typed array descriptor: the
/// answer `ArrayNew` gives for an acyclic array of a typed-release layout.
fn typed_array_element(program: &Emission<'_>, element: &HirType) -> Option<usize> {
    program
        .typed
        .for_type(element)
        .filter(|_| !program.cycle_graph.array(element))
}

fn typed_array_descriptor(layout: &nts_core::hir::Layout) -> String {
    format!("@__nts_typed_array_{}", descriptor_name(layout))
}

/// `nts_desc_ref_acyclic` in every field but its contents callback, which
/// releases each slot through the element's typed release, as the C
/// backend's `emit_typed_array_descriptors`. One per element layout an
/// `ArrayNew` names.
fn typed_array_descriptors(
    out: &mut String,
    program: &Emission<'_>,
    platform: Platform,
) -> Result<(), Diagnostic> {
    let mut wanted = std::collections::BTreeMap::new();
    for func in program.native_funcs() {
        for op in &func.values {
            if let (
                OpKind::ArrayNew { fill, .. },
                HirType::Managed(nts_core::hir::ManagedType::Array(element)),
            ) = (&op.kind, &op.ty)
                && !matches!(fill, ArrayFill::Record(_))
                && let Some(at) = typed_array_element(program, element)
            {
                wanted
                    .entry(at)
                    .or_insert_with(|| nts_codegen_common::counting::array_element(element));
            }
        }
    }
    if wanted.is_empty() {
        return Ok(());
    }
    let _ = writeln!(
        out,
        "@__nts_typed_array.name = internal constant [10 x i8] c\"reference\\00\""
    );
    for (at, element) in wanted {
        let layout = &program.layouts[at];
        let tag = descriptor_name(layout);
        let release = runtime_call::direct(
            "void",
            &DirectCallee::global(
                Site::synthetic(program, "typed array descriptors"),
                platform,
                typed_release_symbol(layout),
            )?,
            Operand::new("ptr", "%child"),
        );
        let length = nts_core::hir::layout::LENGTH_OFFSET;
        let items = nts_core::hir::layout::ELEMENTS_OFFSET;
        // The loop enters only for a nonempty array and stops at its length.
        let address = element_address("%slot", "ptr", "%items", "%index", true, false);
        let _ = writeln!(
            out,
            "define internal void @__nts_typed_slots_{tag}(ptr %object) {{\nentry:\n\
             \x20 %length.at = getelementptr inbounds i8, ptr %object, i64 {length}\n\
             \x20 %length = load i32, ptr %length.at\n\
             \x20 %items.at = getelementptr inbounds i8, ptr %object, i64 {items}\n\
             \x20 %items = load ptr, ptr %items.at\n\
             \x20 %empty = icmp eq i32 %length, 0\n\
             \x20 br i1 %empty, label %done, label %loop\nloop:\n\
             \x20 %index = phi i32 [ 0, %entry ], [ %next, %step ]\n\
             \x20 {address}\n\
             \x20 %child = load ptr, ptr %slot\n\
             \x20 %live = icmp ne ptr %child, null\n\
             \x20 br i1 %live, label %release, label %step\nrelease:\n\
             \x20 {release}\n\
             \x20 br label %step\nstep:\n\
             \x20 %next = add nuw i32 %index, 1\n\
             \x20 %more = icmp ult i32 %next, %length\n\
             \x20 br i1 %more, label %loop, label %done\ndone:\n\
             \x20 ret void\n}}"
        );
        let _ = writeln!(
            out,
            "{} = internal constant %NtsDescriptor {{ i32 0, i32 8, i32 1, i32 0, ptr null, ptr null, \
             ptr @__nts_typed_array.name, i32 0, ptr null, i32 {}, i32 0, ptr null, ptr @nts_array_to_string, \
             ptr null, ptr @__nts_typed_slots_{tag}, ptr null, i32 0, i32 0, ptr null }}",
            typed_array_descriptor(layout),
            element
        );
    }
    Ok(())
}

/// `NTS_KIND_VIEW`: a typed array's view, whose descriptor is an
/// `NtsViewDescriptor`.
const KIND_VIEW: u32 = 9;

/// `sizeof(NtsView)` and `offsetof(NtsView, buffer)` on every target this
/// backend emits for, each 64-bit: a 24-byte header, then the buffer. The C
/// backend writes them with `sizeof` and `offsetof`; this one cannot, and
/// `the_view_constants_are_the_headers` holds the two to the header.
pub const VIEW_SIZE: u32 = 56;
pub const VIEW_BUFFER_OFFSET: u32 = 24;

/// One descriptor per class extending a typed array that the program makes or
/// tests ([`nts_core::hir::ViewClass`]), as the C backend emits: the runtime
/// view's in everything but its name, and no species of its own.
fn view_class_descriptors(out: &mut String, program: &Emission<'_>) {
    let mut wanted = std::collections::BTreeSet::new();
    for func in program.native_funcs() {
        for op in func
            .blocks
            .iter()
            .flat_map(|block| block.ops.iter())
            .map(|id| func.value(*id))
        {
            wanted.extend(nts_core::hir::described_classes(op));
        }
    }
    let views: Vec<_> = program
        .view_classes
        .iter()
        .filter(|view| wanted.contains(&view.class))
        .collect();
    if views.is_empty() {
        return;
    }
    let _ = writeln!(
        out,
        "@nts_view_refs = internal constant [1 x i32] [i32 {VIEW_BUFFER_OFFSET}]"
    );
    if views.iter().any(|view| view.element.is_bigint()) {
        out.push_str("declare ptr @nts_bigint_view_to_string(ptr)\n");
    }
    for view in views {
        let tag = format!("view_{}", view_tag(view));
        name_constant(out, &tag, &view.name);
        let (printer, extension, erased_read) = if view.element.is_bigint() {
            (
                "nts_bigint_view_to_string",
                ", ptr",
                ", ptr @nts_bigint_view_element",
            )
        } else {
            ("nts_view_to_string", "", "")
        };
        let _ = writeln!(
            out,
            "@nts_view_desc_{} = internal constant {{ %NtsDescriptor, ptr{extension} }} \
             {{ %NtsDescriptor {{ i32 {KIND_VIEW}, i32 {VIEW_SIZE}, i32 1, i32 1, \
             ptr @nts_view_refs, ptr null, ptr @nts_name_{tag}, i32 0, ptr null, i32 0, \
             i32 0, ptr null, ptr @{printer}, ptr null, ptr null, ptr null, i32 0, i32 0, ptr null }}, \
             ptr null{erased_read} }}",
            view_tag(view)
        );
    }
}

/// A view class's part of its descriptor's name.
fn view_tag(view: &nts_core::hir::ViewClass) -> String {
    nts_codegen_common::symbols::c_identifier(&view.name)
}

/// A view just made, given its class: the runtime writes the class's
/// descriptor into it unless the allocation failed.
fn view_of_class(
    platform: Platform,
    program: &Emission<'_>,
    func: &Func,
    view: ValueId,
    class: nts_core::hir::ClassId,
) -> Result<String, Diagnostic> {
    let Some(descriptor) = view_descriptor(program, class) else {
        return Err(refuse(
            func,
            "a view made as a class this program has no descriptor for",
        ));
    };
    runtime_call::call(
        Site::function(func),
        platform,
        "nts_view_make_instance",
        &[
            Operand::new("ptr", name(view)),
            Operand::new("ptr", descriptor.as_str()),
        ],
    )
}

/// A view class's descriptor, by class, where the program has one.
fn view_descriptor(program: &Program, class: nts_core::hir::ClassId) -> Option<String> {
    program
        .view_classes
        .get(class)
        .map(|view| format!("@nts_view_desc_{}", view_tag(view)))
}

/// Render the same managed-edge and tag tests for release and trace actions.
/// The runtime owns collection, the dying drain and foreign finalization.
fn reference_fields(
    out: &mut String,
    (program, platform): (&Program, Platform),
    (tag, managed, erased): (&str, &[u32], &[u32]),
    (action, children): (nts_codegen_common::release::Action, &[Option<String>]),
) -> Result<String, Diagnostic> {
    // Release calls the runtime's checked `nts_release`, or a pointer field's
    // typed release; trace calls the collector's visitor, an SSA value. The
    // pointer fields are visited first and in order, then the erased slots.
    let mut visited = 0;
    let visit = |field: String| match action {
        nts_codegen_common::release::Action::Release => {
            let child = children.get(visited).cloned().flatten();
            visited += 1;
            match child {
                Some(symbol) => Ok(runtime_call::direct(
                    "void",
                    &DirectCallee::global(
                        Site::synthetic(program, "descriptors"),
                        platform,
                        symbol,
                    )?,
                    Operand::new("ptr", field),
                )),
                None => runtime_call::call(
                    Site::synthetic(program, "descriptors"),
                    platform,
                    "nts_release",
                    &[Operand::new("ptr", field)],
                ),
            }
        }
        nts_codegen_common::release::Action::Trace => Ok(runtime_call::direct(
            "void",
            &runtime_call::DirectCallee::value("%visit"),
            Operand::new("ptr", field),
        )),
    };
    render_reference_fields(out, (tag, managed, erased), action, visit)
}

/// Commit a descriptor function only after every field's call was accepted.
fn render_reference_fields(
    output: &mut String,
    (tag, managed, erased): (&str, &[u32], &[u32]),
    action: nts_codegen_common::release::Action,
    mut visit: impl FnMut(String) -> Result<String, Diagnostic>,
) -> Result<String, Diagnostic> {
    use nts_core::hir::tags;
    if managed.is_empty() && erased.is_empty() {
        return Ok("ptr null".to_owned());
    }
    let callback = format!("{}_{tag}", action.symbol_prefix());
    let parameters = match action {
        nts_codegen_common::release::Action::Release => "ptr %object",
        nts_codegen_common::release::Action::Trace => "ptr %object, ptr %visit",
    };
    let mut out = String::new();
    let _ = writeln!(
        out,
        "define internal void @{callback}({parameters}) {{\nentry:"
    );
    for (at, offset) in managed.iter().enumerate() {
        let _ = writeln!(
            out,
            "  %m{at}.at = getelementptr i8, ptr %object, i64 {offset}"
        );
        let _ = writeln!(
            out,
            "  {}",
            typed_load(&format!("%m{at}"), "ptr", &format!("%m{at}.at"))
        );
        let _ = writeln!(out, "  %m{at}.live = icmp ne ptr %m{at}, null");
        let _ = writeln!(
            out,
            "  br i1 %m{at}.live, label %m{at}.release, label %m{at}.next\nm{at}.release:"
        );
        let _ = writeln!(out, "  {}", visit(format!("%m{at}"))?);
        let _ = writeln!(out, "  br label %m{at}.next\nm{at}.next:");
    }
    for (at, offset) in erased.iter().enumerate() {
        let _ = writeln!(
            out,
            "  %e{at}.at = getelementptr i8, ptr %object, i64 {offset}"
        );
        let _ = writeln!(
            out,
            "  {}",
            erased_load(&format!("%e{at}"), &format!("%e{at}.at"))
        );
        let _ = writeln!(out, "  %t{at} = extractvalue {ERASED_TYPE} %e{at}, 0");
        let _ = writeln!(out, "  %lo{at} = icmp uge i32 %t{at}, {}", tags::STRING);
        let _ = writeln!(out, "  %hi{at} = icmp ule i32 %t{at}, {}", tags::OBJECT);
        let _ = writeln!(out, "  %range{at} = and i1 %lo{at}, %hi{at}");
        let _ = writeln!(out, "  %big{at} = icmp eq i32 %t{at}, {}", tags::BIGINT);
        let _ = writeln!(out, "  %managed{at} = or i1 %range{at}, %big{at}");
        let _ = writeln!(out, "  %bits{at} = extractvalue {ERASED_TYPE} %e{at}, 1");
        let _ = writeln!(out, "  %live{at} = icmp ne i64 %bits{at}, 0");
        let _ = writeln!(out, "  %owned{at} = and i1 %managed{at}, %live{at}");
        let _ = writeln!(
            out,
            "  br i1 %owned{at}, label %release{at}, label %next{at}\nrelease{at}:"
        );
        let _ = writeln!(out, "  %p{at} = inttoptr i64 %bits{at} to ptr");
        let _ = writeln!(out, "  {}", visit(format!("%p{at}"))?);
        let _ = writeln!(out, "  br label %next{at}\nnext{at}:");
    }
    let _ = writeln!(out, "  ret void\n}}");
    output.push_str(&out);
    Ok(format!("ptr @{callback}"))
}

/// One descriptor per scalar element type an array is made of. An array of
/// references uses the runtime's `nts_desc_ref`, declared above.
fn array_descriptors(out: &mut String, program: &Program) {
    // An array of a family's objects: its one foreign slot names the family,
    // which the collector reads for holders, and the family's operations,
    // which `counting_declarations` wrote. `size` is a pointer's, as the C
    // backend's `sizeof(void *)`.
    for (counting, family) in nts_codegen_common::counting::array_families(program) {
        let descriptor = nts_codegen_common::counting::array_descriptor_name(&counting);
        let ops = nts_codegen_common::counting::ops_name(&counting);
        let name = format!("{}[]", family.name());
        let _ = writeln!(
            *out,
            "@{descriptor}.name = internal constant [{} x i8] c\"{name}\\00\"",
            name.len() + 1
        );
        let _ = writeln!(
            *out,
            "@{descriptor}.slot = internal constant [1 x {{ i32, i32, ptr }}] [{{ i32, i32, ptr }} {{ i32 0, i32 {}, ptr @{ops} }}]",
            family.runtime_id()
        );
        let size = nts_core::hir::layout::shape_of(&HirType::NativePointer(
            nts_core::hir::native::Pointee::Void,
        ))
        .map_or(8, |shape| shape.size);
        let _ = writeln!(
            *out,
            "@{descriptor} = internal constant %NtsDescriptor {{ i32 0, i32 {size}, i32 0, i32 {}, ptr null, ptr null, \
             ptr @{descriptor}.name, i32 0, ptr null, i32 {}, i32 1, ptr @{descriptor}.slot, ptr null, \
             ptr null, ptr null, ptr null, i32 0, i32 0, ptr @nts_release_foreign }}",
            u32::from(family.holds_closures()),
            nts_codegen_common::counting::ARRAY_FOREIGN
        );
    }
    let mut seen: Vec<String> = Vec::new();
    for func in program.native_funcs() {
        for op in &func.values {
            if !matches!(op.kind, OpKind::ArrayNew { .. }) {
                continue;
            }
            let HirType::Managed(nts_core::hir::ManagedType::Array(element)) = &op.ty else {
                continue;
            };
            // An array of foreign objects has its family's descriptor, which
            // `counting_declarations` writes beside the family's operations.
            if element.is_managed()
                || nts_codegen_common::counting::counted_element(element).is_some()
            {
                continue;
            }
            let Some(shape) = nts_core::hir::layout::shape_of(element) else {
                continue;
            };
            let tag = element_tag(element);
            if seen.contains(&tag) {
                continue;
            }
            seen.push(tag.clone());
            let _ = writeln!(
                *out,
                "@nts_name_arr_{tag} = internal constant [{} x i8] c\"{tag}[]\\00\"",
                tag.len() + 3
            );
            // For an array, `erased` is a fact about *every* element rather
            // than a table of offsets, exactly as `references` is. One that
            // said zero would never be walked, and a string held in it
            // would be released while something still pointed at it.
            //
            // And `cyclic` with it: an erased element can be any object, the
            // array itself included, and the C backend's `emit_descriptors`
            // says why a cycle among containers needs the array to say so.
            let erased = u32::from(**element == HirType::Erased);
            let _ = writeln!(
                *out,
                "@nts_desc_arr_{tag} = internal constant %NtsDescriptor {{ i32 0, i32 {}, \
                 i32 0, i32 {erased}, ptr null, ptr null, ptr @nts_name_arr_{tag}, i32 {erased}, \
                 ptr null, i32 {}, i32 0, ptr null, ptr @nts_array_to_string, ptr null, ptr null, ptr null, i32 0, i32 0, {} }}",
                shape.size,
                nts_codegen_common::counting::array_element(element),
                // Erased elements can be handles, which the walk gives back.
                if erased == 1 {
                    "ptr @nts_release_foreign"
                } else {
                    "ptr null"
                }
            );
        }
    }
}

fn record_array_descriptors(out: &mut String, program: &Program) {
    let Some(func) = program.native_funcs().next() else {
        return;
    };
    for layout in record_layouts(program) {
        let name = record_name(layout);
        let types = program.layouts[layout]
            .fields
            .iter()
            .map(|field| ty_of(&field.ty, func).expect("record array field type"))
            .collect::<Vec<_>>()
            .join(", ");
        let _ = writeln!(
            out,
            "%{name} = type {{ {types} }}\n\
             @{name}.name = internal constant [9 x i8] c\"record[]\\00\"\n\
             @{name}_desc = internal constant %NtsDescriptor {{ i32 0, \
             i32 ptrtoint (ptr getelementptr (%{name}, ptr null, i32 1) to i32), \
             i32 0, i32 0, ptr null, ptr null, ptr @{name}.name, i32 0, ptr null, \
             i32 0, i32 0, ptr null, ptr null, ptr null, ptr null, ptr null, i32 0, i32 0, ptr null }}"
        );
    }
}

/// A layout's foreign slots: the fields holding a counted foreign object, each
/// with its family and its family's `NtsFamilyOps`, whose release `nts_free`
/// calls when the object dies.
/// Answers how many, and the table's operand (`ptr null` for none).
fn foreign_slots(
    out: &mut String,
    layout: &nts_core::hir::Layout,
    offsets: &[u32],
    tag: &str,
) -> (usize, String) {
    let slots: Vec<String> = layout
        .fields
        .iter()
        .enumerate()
        .filter_map(|(at, field)| {
            let ops = nts_codegen_common::counting::ops_name(&field.ty.counting()?);
            let family = field
                .ty
                .counted_family()
                .map_or(0, nts_core::hir::native::Family::runtime_id);
            Some(format!(
                "{{ i32, i32, ptr }} {{ i32 {}, i32 {family}, ptr @{ops} }}",
                offsets.get(at)?
            ))
        })
        .collect();
    if slots.is_empty() {
        return (0, "ptr null".to_owned());
    }
    let _ = writeln!(
        out,
        "@__nts_foreign_{tag} = internal constant [{} x {{ i32, i32, ptr }}] [{}]",
        slots.len(),
        slots.join(", ")
    );
    (slots.len(), format!("ptr @__nts_foreign_{tag}"))
}

/// The bounds helpers that take their index as a word, whose call this backend
/// makes a guard: **the slot is the index**, and the call's result goes unused.
///
/// Each returns only with the slot its index names. Out of range it stops the
/// program; a growing one appends only at `index == length` (`nts_append_slot`
/// stops on any other index) and returns that old length. So the index is what
/// the call would return, on every path it returns from.
///
/// Taking the slot from the call hid that from LLVM until the link inlined the
/// helper. A checked read and an access `hir::bounds` proved after it (the same
/// slot, `read_slots`), or the write a counted store splits into a guard and a
/// store (`hir::rc`), named two different slots in the module LLVM optimized
/// first, and it chose loops and inlining around the difference (#1321:
/// str-compare 141962 -> 147737 instructions an operation when a proof removed
/// a check). C reads the same fact out of `nts_check`'s `static inline` body.
/// The call keeps its effects: it can stop the program or grow the array.
///
/// The helpers that take a double (`nts_index_fn`, `nts_slot_or_grow_fn`,
/// `nts_view_index_fn`) keep their result as the slot. Their call did the
/// conversion already, and converting the double again after it keeps the
/// double live across a call that saves no vector register: json-parse-builtin
/// spilled it on every `jsonRead32` element, +7.28 bp. A proven access after
/// such a read converts the same double with `fptoui`, which LLVM folds to the
/// read's slot only once the helper is inlined at the link.
const BOUNDS_GUARDS: [&str; 3] = ["nts_check_fn", "nts_check_or_grow_fn", "nts_view_check_fn"];

/// The slot a word bounds helper returns, from the index operand it was handed
/// (`BOUNDS_GUARDS`).
fn guarded_slot(helper: &str, operands: &[Operand<'_>]) -> Option<String> {
    let [_, index] = operands else {
        return None;
    };
    (BOUNDS_GUARDS.contains(&helper) && &*index.ty == "i32")
        .then(|| format!("add i32 {}, 0", index.value))
}

/// Address an unsigned runtime slot at pointer width. LLVM sign-extends a
/// narrow GEP index, which gives the wrong offset for a slot with bit 31 set
/// and costs extensions in loops even over small arrays.
fn element_address(
    at: &str,
    element: &str,
    base: &str,
    slot: &str,
    inbounds: bool,
    nonnegative: bool,
) -> String {
    let bounds = if inbounds { " inbounds" } else { "" };
    let nonnegative = if nonnegative { " nneg" } else { "" };
    format!(
        "{at}.wide = zext{nonnegative} i32 {slot} to i64\n  \
         {at} = getelementptr{bounds} {element}, ptr {base}, i64 {at}.wide"
    )
}

/// Local arrays whose allocated extent stays fixed below the slot's sign bit.
fn small_fixed_arrays(func: &Func) -> Vec<bool> {
    let readers = nts_core::hir::ArrayReaders::new();
    func.values
        .iter()
        .enumerate()
        .map(|(index, op)| {
            let OpKind::ArrayNew { length, .. } = op.kind else {
                return false;
            };
            let extent = func.value(length);
            let small = match (&extent.kind, &extent.ty) {
                (OpKind::ConstInt(length), _) => (0..=i128::from(i32::MAX)).contains(length),
                (OpKind::ConstFloat(length), HirType::Float { bits: 64 }) => {
                    (0.0..=f64::from(i32::MAX)).contains(length)
                }
                (_, HirType::Int { bits: 1..=31, .. }) => true,
                _ => false,
            };
            small
                && nts_core::hir::allocated_length_is_exact(
                    func,
                    &readers,
                    ValueId(u32::try_from(index).expect("HIR value index fits u32")),
                    true,
                )
        })
        .collect()
}

/// The address of an array's element block, and the index into it.
///
/// Leaves `%out.block` holding the element base and `%out.i` holding the
/// unsigned 32-bit slot.
fn index_lines(
    platform: Platform,
    func: &Func,
    out: &str,
    (array, index, checked, growing): (ValueId, ValueId, bool, bool),
    storage: Option<&str>,
) -> Result<Vec<String>, Diagnostic> {
    // An array's elements sit at a fixed offset inside its header; a view's are
    // in a buffer somewhere else, so the block is a call rather than an offset.
    // The helper is pure, so repeated accesses in one function fold to one.
    let view = matches!(
        func.values[array.0 as usize].ty,
        HirType::Managed(nts_core::hir::ManagedType::View(_))
    );
    //
    // Both branches leave `%out.block` holding the *elements* pointer, so the
    // callers index it the same way. An array's `elements` is a field, so its
    // address is an offset and the pointer is loaded out of it; a view's bytes
    // are what `nts_view_bytes` already returns, and loading from that would
    // read the first eight bytes of the data as an address.
    // A view's storage, loaded before the loop (`hir::array_storage`), is
    // the elements pointer already: the block names it, and LLVM folds the
    // zero offset away.
    let block = if let Some(base) = storage {
        vec![format!("{out}.block = getelementptr i8, ptr {base}, i64 0")]
    } else if view {
        vec![format!(
            "{out}.block = {runtime_0}",
            runtime_0 = runtime_call::call(
                Site::function(func),
                platform,
                "nts_view_bytes",
                &[Operand::new("ptr", name(array))]
            )?
        )]
    } else {
        vec![
            format!(
                "{out}.blk = getelementptr i8, ptr {}, i64 {}",
                name(array),
                nts_core::hir::layout::ELEMENTS_OFFSET
            ),
            format!("{out}.block = load ptr, ptr {out}.blk{}", tbaa("ptr")),
        ]
    };
    // **The index first, then the block**, and the order is load-bearing for a
    // growing store: `nts_slot_or_grow_fn` may reallocate the elements, so a
    // pointer loaded before it can be to freed memory. The two do not depend on
    // each other, so the safe order is also always a valid one -- which is why
    // it is unconditional rather than a second shape for the growing case.
    let mut lines = Vec::with_capacity(block.len() + 3);
    let held = &func.values[index.0 as usize].ty;
    let integral = matches!(held, HirType::Int { .. });
    if checked {
        // The index at the width the check declares. `matches!(Int { .. })` is
        // true of an `i64` as well, and this used to hand one straight to
        // `nts_check_fn(ptr, uint32_t)` as an `i32` -- an index wide enough to
        // need narrowing is exactly the one where saying `i32` and meaning
        // `i64` is wrong. Found by a benchmark whose counter is bounded by a
        // length rather than a constant.
        let word = if growing {
            nts_core::hir::array_index_fits_word(held)
        } else {
            integral
        };
        let helper = match (view, word, growing) {
            (true, true, _) => "nts_view_check_fn",
            (true, false, _) => "nts_view_index_fn",
            (false, true, false) => "nts_check_fn",
            (false, true, true) => "nts_check_or_grow_fn",
            (false, false, false) => "nts_index_fn",
            (false, false, true) => "nts_slot_or_grow_fn",
        };
        let at = helper_operand(func, out, helper, 1, index, &mut lines)?;
        let call = runtime_call::call(
            Site::function(func),
            platform,
            helper,
            &[Operand::new("ptr", name(array)), at],
        )?;
        if !word {
            // A double's helper returns the slot it converted, and the read
            // keeps it. Not a guard on purpose: converting the double again
            // after the call keeps it live across a call that saves no vector
            // register, a spill per access (json-parse-builtin +7.28 bp, #1321).
            // `BOUNDS_GUARDS` lists the helpers that take a word only.
            lines.push(format!("{out}.i = {call}"));
            lines.extend(block);
            return Ok(lines);
        }
        // The check is a guard and the slot is the index: see `BOUNDS_GUARDS`.
        lines.push(format!("{out}.guard = {call}"));
    }
    if integral {
        let have = ty_of(held, func)?;
        lines.push(if have == "i32" {
            format!("{out}.i = add i32 {}, 0", name(index))
        } else {
            converted(&format!("{out}.i"), have, "i32", &name(index), func)?
        });
    } else {
        // Proven in range, so the conversion is exact whichever representation
        // it arrived in.
        lines.push(format!("{out}.i = fptoui double {} to i32", name(index)));
    }
    lines.extend(block);
    Ok(lines)
}

/// A name for a scalar element type, for the descriptor it needs.
fn element_tag(ty: &HirType) -> String {
    match ty {
        HirType::Bool => "bool".to_owned(),
        HirType::Erased => "value".to_owned(),
        HirType::Float { bits } => format!("f{bits}"),
        HirType::Int { bits, signed: true } => format!("i{bits}"),
        HirType::Int {
            bits,
            signed: false,
        } => format!("u{bits}"),
        other => format!("{other:?}"),
    }
}

fn array_descriptor(
    program: &Emission<'_>,
    cycles: &nts_core::hir::Cycles,
    element: &HirType,
) -> String {
    if let Some(at) = typed_array_element(program, element) {
        typed_array_descriptor(&program.layouts[at])
    } else if element.is_managed() {
        // The acyclic twin is never buffered. See `Cycles::array`.
        if cycles.array(element) {
            "@nts_desc_ref".to_owned()
        } else {
            "@nts_desc_ref_acyclic".to_owned()
        }
    } else if let Some(counting) = nts_codegen_common::counting::counted_element(element) {
        format!(
            "@{}",
            nts_codegen_common::counting::array_descriptor_name(&counting)
        )
    } else {
        format!("@nts_desc_arr_{}", element_tag(element))
    }
}

/// A layout's descriptor symbol, with anything LLVM dislikes replaced.
/// The three operations a suspended function is made of.
///
/// `hir::suspend` turns a function that awaits into a state machine in the
/// middle end, so a backend never sees `await` -- it sees the machine. What is
/// left is subscribing the rest of the function to a promise, and checking that
/// a cell was written before it is read.
#[expect(clippy::too_many_lines, reason = "over 100 lines once formatted")]
fn suspension(
    program: &Emission<'_>,
    func: &Func,
    value: ValueId,
    out: &str,
    platform: Platform,
) -> Result<String, Diagnostic> {
    let op = &func.values[value.0 as usize];
    let out = out.to_owned();
    Ok(match &op.kind {
        // A cell read before its initializer ran. The check is a load and a
        // branch rather than a call, because the answer is yes on every
        // execution but the broken one -- so this is the one place the emitter
        // writes basic blocks of its own.
        OpKind::CellReady { cell, name: what } => {
            let held = &func.values[cell.0 as usize].ty;
            let HirType::Managed(nts_core::hir::ManagedType::Object(id)) = held else {
                return Err(refuse(
                    func,
                    "a readiness check on something that is not a cell",
                ));
            };
            let layout = program
                .layouts
                .iter()
                .find(|layout| layout.types.contains(id))
                .ok_or_else(|| refuse(func, "a cell whose type has no layout"))?;
            let placed = nts_core::hir::layout::place(&layout.fields)
                .ok_or_else(|| refuse(func, "a cell whose fields cannot be placed"))?;
            let at = layout
                .fields
                .iter()
                .position(|field| field.name.is_name("ready"))
                .and_then(|at| placed.offsets.get(at).copied())
                .ok_or_else(|| refuse(func, "a cell with no `ready` field"))?;
            let text = format!(
                "@nts_cellname_{}",
                cell_names(program)
                    .iter()
                    .position(|known| known == what)
                    .unwrap_or(0)
            );
            [
                format!("{out}.at = getelementptr i8, ptr {}, i64 {at}", name(*cell)),
                format!("{out}.ready = load i8, ptr {out}.at{}", tbaa("i8")),
                format!("{out}.is = icmp ne i8 {out}.ready, 0"),
                // `out` already carries its `%`, and the label definitions below
                // strip it. Adding one here made `label %%v2.ok`, which is not a
                // token clang accepts -- the emitter was unreachable *and* could
                // never have produced a valid module.
                format!("br i1 {out}.is, label {out}.ok, label {out}.no"),
                format!("{}.no:", out.trim_start_matches('%')),
                format!(
                    "  {runtime_0}",
                    runtime_0 = runtime_call::call(
                        Site::function(func),
                        platform,
                        "nts_cell_unready",
                        &[Operand::new("ptr", text.as_str())]
                    )?
                ),
                format!("  br label {out}.ok"),
                format!("{}.ok:", out.trim_start_matches('%')),
            ]
            .join("\n  ")
        }
        // `await` is not a code generation concept. `hir::suspend` turns a
        // function that awaits into a state machine and leaves `Suspend`
        // behind; one reaching here means that pass did not run.
        OpKind::Await { .. } => {
            return Err(refuse(
                func,
                "an `await`, which the suspension pass should have removed",
            ));
        }
        // Subscribing the rest of this function to a promise. `NtsTask` is
        // three pointers -- what to run, how to drop it unrun, and the frame
        // both act on -- and every platform passes it in memory, each its own
        // way: System V copies it into the argument area (`byval`), Win64 and
        // AAPCS64 hand over a pointer to a copy the caller made. The spelling
        // is the platform's table's, not written here: `byval` on AArch64 is a
        // stack copy where the callee reads a pointer from a register, and ran
        // into a segfault in the first arm64 program to `await`.
        OpKind::Suspend {
            promise,
            frame,
            resume,
            ..
        } => {
            // With a promise, a subscription; without one, the resumption is
            // queued at once -- the one job a subscription to a fulfilled
            // promise would have queued (`hir::settled`).
            let helper = if promise.is_some() {
                "nts_promise_subscribe"
            } else {
                "nts_enqueue_microtask"
            };
            let task = runtime_call::pointer_parameter(
                format!("{out}.task"),
                signatures::signature_on(helper, platform)
                    .and_then(|known| known.params.last())
                    .ok_or_else(|| {
                        refuse(
                            func,
                            &format!("`{helper}` is missing from this platform's table"),
                        )
                    })?,
            );
            let operands: Vec<Operand> = match promise {
                Some(promise) => vec![Operand::new("ptr", name(*promise)), task],
                None => vec![task],
            };
            [
                format!(
                    "store ptr {}, ptr {out}.task{}",
                    program.source_function(resume),
                    tbaa("ptr")
                ),
                format!("{out}.drop = getelementptr %struct.NtsTask, ptr {out}.task, i32 0, i32 1"),
                format!("store ptr null, ptr {out}.drop{}", tbaa("ptr")),
                format!(
                    "{out}.state = getelementptr %struct.NtsTask, ptr {out}.task, i32 0, i32 2"
                ),
                format!("store ptr {}, ptr {out}.state{}", name(*frame), tbaa("ptr")),
                runtime_call::call(Site::function(func), platform, helper, &operands)?,
            ]
            .join("\n  ")
        }
        // **The task is filled by the runtime, not rebuilt here.** `nts_callback_task`
        // allocates the callback entry and takes the reference, which its own
        // documentation calls ownership-critical code where "a second copy of it that
        // has to stay in step is worse than a function". So this allocas the struct and
        // lets the helper write it, which is what its `sret` parameter is for -- and then
        // passes it exactly as the `Suspend` arm above does, by the table's spelling
        // rather than by a guess about this platform's ABI.
        //
        // `repeating` is **false**: a reaction runs once and gives its reference back by
        // running. The same doc warns that releasing on every round "frees the callback
        // under the timer that is about to call it, which is a use-after-free that leaves
        // the trace right, the totals balanced, and AddressSanitizer silent".
        OpKind::PromiseSubscribe {
            promise,
            reaction,
            slot,
        } => {
            let slot = program.callback_abi.column(*slot).ok_or_else(|| {
                refuse(
                    func,
                    "a reaction has no compatible native callback ABI column",
                )
            })?;
            let made =
                signatures::signature_on("nts_callback_task", platform).ok_or_else(|| {
                    refuse(
                        func,
                        "`nts_callback_task` is missing from this platform's table",
                    )
                })?;
            let returned = made
                .params
                .first()
                .ok_or_else(|| refuse(func, "`nts_callback_task` with no result parameter"))?;
            let taken = signatures::signature_on("nts_promise_subscribe", platform)
                .and_then(|known| known.params.get(1).copied())
                .ok_or_else(|| {
                    refuse(
                        func,
                        "`nts_promise_subscribe` is missing from this platform's table",
                    )
                })?;
            [
                runtime_call::call(
                    Site::function(func),
                    platform,
                    "nts_callback_task",
                    &[
                        runtime_call::pointer_parameter(format!("{out}.task"), returned),
                        Operand::new("ptr", name(*reaction)),
                        Operand::new("double", format!("{slot}.0")),
                        Operand::with_attributes("i1", "false", platform.extension(&HirType::Bool)),
                    ],
                )?,
                runtime_call::call(
                    Site::function(func),
                    platform,
                    "nts_promise_subscribe",
                    &[
                        Operand::new("ptr", name(*promise)),
                        runtime_call::pointer_parameter(format!("{out}.task"), taken),
                    ],
                )?,
            ]
            .join("\n  ")
        }
        other => {
            return Err(refuse(
                func,
                &format!("the operation {other:?}, which is not a suspension"),
            ));
        }
    })
}

/// Every name a readiness check can report, in a stable order.
///
/// The runtime prints it, so it is a C string rather than an `NtsString`, and
/// the emitter cannot add a global from inside an operation -- so they are
/// collected up front the way string literals are.
fn cell_names(program: &Program) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    for func in program.native_funcs() {
        for op in &func.values {
            if let OpKind::CellReady { name, .. } = &op.kind
                && !names.contains(name)
            {
                names.push(name.clone());
            }
        }
    }
    names
}

/// One `private constant` per name, NUL terminated for C.
fn cell_name_globals(program: &Program) -> String {
    let mut out = String::new();
    for (at, name) in cell_names(program).iter().enumerate() {
        let bytes: String = name
            .bytes()
            .map(|byte| {
                if byte.is_ascii_graphic() && byte != b'"' && byte != b'\\' {
                    (byte as char).to_string()
                } else {
                    format!("\\{byte:02X}")
                }
            })
            .collect();
        let _ = writeln!(
            out,
            "@nts_cellname_{at} = private unnamed_addr constant [{} x i8] c\"{bytes}\\00\"",
            name.len() + 1
        );
    }
    out
}

/// The row an interface field's dispatch reads through when the receiver's
/// class has no table: see `family_pointer`. Wide enough for every column a
/// default stands behind, and absent from a program with none.
fn no_methods_row(out: &mut String, program: &Program) {
    if let Some(widest) = program
        .interface_access
        .defaults()
        .filter_map(|(slot, _)| program.native_column(slot))
        .max()
    {
        let _ = writeln!(
            out,
            "@nts.no.methods = internal constant [{} x ptr] zeroinitializer",
            widest + 1
        );
    }
}

/// The class's dispatch table, where the hierarchy has one.
///
/// A slot the class does not implement is null, which is unreachable: a call
/// only uses a slot the receiver's static type declares, and every class at or
/// below that type fills it.
fn vtable(
    out: &mut String,
    program: &Emission<'_>,
    layout: &nts_core::hir::Layout,
    tag: &str,
    emitted_rows: &mut std::collections::BTreeSet<String>,
) -> Result<String, String> {
    let methods = program.native_methods(layout)?;
    let mut entries: Vec<_> = methods
        .into_iter()
        .map(|method| method.map(|name| format!("ptr {}", program.source_function(name))))
        .collect();
    let callbacks = &program.callback_abi;
    callbacks.fill_row(layout, &mut entries, |function, adapter| {
        let symbol = adapter.map_or_else(
            || program.source_function(&function.name),
            |at| global(&callbacks.adapters()[at].name),
        );
        Some(format!("ptr {symbol}"))
    });
    if entries.iter().all(Option::is_none) {
        return Ok("ptr null".to_owned());
    }
    let table = if callbacks.has_columns() {
        let at = callbacks
            .row_index(layout)
            .ok_or("a callback row has no planned identity")?;
        format!("__nts_abi_vtable_{at}")
    } else {
        program.native_table_index(layout)?.map_or_else(
            || format!("__nts_vtable_{tag}"),
            |index| format!("__nts_vtable_shared_{index}"),
        )
    };
    if emitted_rows.insert(table.clone()) {
        let _ = writeln!(
            out,
            "@{table} = internal constant [{} x ptr] [{}]",
            entries.len(),
            entries
                .iter()
                .map(|entry| entry.as_deref().unwrap_or("ptr null"))
                .collect::<Vec<_>>()
                .join(", ")
        );
    }
    Ok(format!("ptr @{table}"))
}

/// Whether anything in the program refers to this layout's single instance.
///
/// Asked of the IR rather than tracked alongside it: `ClosureStatic` is the
/// only thing that reads one, so the ops that read it are the whole answer.
fn wants_a_static_instance(program: &Program, layout: &nts_core::hir::Layout) -> bool {
    program.native_funcs().any(|func| {
        func.values.iter().any(|op| {
            matches!(op.kind, OpKind::ClosureStatic)
                && matches!(&op.ty, HirType::Managed(nts_core::hir::ManagedType::Object(ty))
                    if layout.types.contains(ty))
        })
    })
}

/// What a bridge calls: the compiled function by name, or the one in the
/// receiver's table at `dispatched`, whose loads go on the end of `body`.
fn bridge_callee(
    (program, platform): (&Emission<'_>, Platform),
    compiled: &Func,
    dispatched: Option<u32>,
    receiver: &str,
    body: &mut String,
) -> Result<DirectCallee<'static>, Diagnostic> {
    let Some(slot) = dispatched else {
        return DirectCallee::compiled(Site::function(compiled), platform, program, &compiled.name);
    };
    let mut loads = Vec::new();
    let pointer = method_pointer("%d", receiver, slot, &mut loads);
    for load in loads {
        let _ = writeln!(body, "  {load}");
    }
    Ok(DirectCallee::value(pointer))
}

/// The one instance of a closure class that captures nothing.
/// The callback bridges this program needs, as LLVM definitions.
///
/// A real function with the foreign signature that calls the compiled one. It
/// has to exist in each backend separately: the C backend's bridge is C, and a
/// program compiled here links against the same consumer, so the symbol and the
/// behaviour must match while the text cannot.
///
/// The receiver is the static closure's global. Only a closure with no captures
/// is bridged, so one immortal instance is the whole of its state.
#[expect(clippy::too_many_lines, reason = "over 100 lines once formatted")]
fn bridges(program: &Emission<'_>, platform: Platform) -> Result<String, Diagnostic> {
    let mut out = String::new();
    let mut seen: std::collections::BTreeSet<String> = std::collections::BTreeSet::new();
    let mut types: std::collections::BTreeSet<String> = std::collections::BTreeSet::new();
    let mut declared = false;
    for func in program.native_funcs() {
        for op in func
            .blocks
            .iter()
            .flat_map(|block| &block.ops)
            .map(|value| func.value(*value))
        {
            let OpKind::NativeBridge {
                closure,
                signature,
                context,
                once,
                bridging,
            } = &op.kind
            else {
                continue;
            };
            let layout = closure_layout(program, func, *closure)?;
            let target = layout.closure_call().ok_or_else(|| {
                refuse(
                    func,
                    "a callback bridge whose closure publishes no function",
                )
            })?;
            let name = nts_codegen_common::symbols::bridge_name(target, signature, *once, bridging);
            if !seen.insert(name.clone()) {
                continue;
            }
            if !declared {
                declared = true;
                out.push_str("declare void @nts_callback_enter()\n");
                out.push_str("declare void @nts_callback_leave()\n");
            }
            declare_types(program, bridging, &mut types, &mut out);
            let compiled = program
                .funcs
                .iter()
                .find(|candidate| candidate.name == target)
                .ok_or_else(|| {
                    refuse(
                        func,
                        "a callback bridge naming a function this program does not define",
                    )
                })?;
            // With a context, the foreign signature's last parameter is the
            // receiver -- the closure C was lent and hands back -- so the two
            // counts agree instead of differing by one. Both are `ptr`, so it
            // is passed on as it arrives.
            // And the compiled function may take fewer than C passes -- `() =>
            // count++` handles a signal that passes the instance -- so C's
            // extra trailing arguments are accepted and dropped. More is the
            // mismatch.
            // An array's length is not one of them: it rides into its array.
            let foreign = signature.parameters.len() - usize::from(*context);
            let foreign = (0..foreign).filter_map(|at| bridging.parameter(at)).count();
            if compiled.params.is_empty() || compiled.params.len() - 1 > foreign {
                return Err(refuse(
                    func,
                    "a callback bridge whose foreign signature and compiled function disagree about arity",
                ));
            }
            let dispatched = nts_core::hir::bridged_through_table(program, layout)
                .map(|slot| native_column(program, slot, compiled.origin.location))
                .transpose()?;
            if dispatched.is_some() && !*context {
                return Err(refuse(
                    func,
                    "a callback bridge with no context whose closure is not known here",
                ));
            }
            let last = signature.parameters.len().saturating_sub(1);
            let mut parameters = Vec::new();
            let mut arguments = if *context {
                vec![format!("ptr %a{last}")]
            } else {
                vec![format!("ptr @{}", static_closure_name(layout))]
            };
            let mut body = String::new();
            let mut releases = String::new();
            for (at, foreign) in signature.parameters.iter().enumerate() {
                let from = foreign.abi(platform.abi);
                parameters.push(format!("{} %a{at}", ty_of(&from, compiled)?));
                // The context, which became the receiver; an array's length,
                // which its array reads; and any argument C passes that the
                // compiled function does not take.
                let Some(parameter) = bridging.parameter(at).filter(|_| !(*context && at == last))
                else {
                    continue;
                };
                if parameter + 1 >= compiled.params.len() {
                    continue;
                }
                let counted = program.provider == nts_core::hir::Memory::ReferenceCounting;
                let length = bridging.array(at).map(|array| {
                    let at = array.length_at as usize;
                    (at, signature.parameters[at].abi(platform.abi))
                });
                let passed = bridge_argument(
                    platform,
                    program,
                    compiled,
                    (at, parameter, foreign, from),
                    (bridging.boxed(at), length, counted, bridging.converted(at)),
                    (&mut body, &mut releases),
                )?;
                arguments.push(passed);
            }
            let want = signature.result.abi(platform.abi);
            let have = compiled.return_type.clone();
            // `symbol` already carries the sigil; a second one is `@@f`, which
            // the assembler reports as "expected value token" pointing at the
            // call and not at the name.
            // Raised around the conversions and the call, so a `throw` in
            // either stops at this boundary instead of jumping past the C
            // frames that called us. Same two calls the C bridge makes, in the
            // same places, because the policy lives in the runtime and not in
            // either backend's text.
            let enter = format!(
                "  {}",
                runtime_call::call(
                    Site::function(compiled),
                    platform,
                    "nts_callback_enter",
                    &[]
                )?
            );
            // A once-bridge gives the closure back after its one call, before
            // leaving, as the C bridge does.
            let leave = if *once {
                format!(
                    "{releases}  {runtime_0}\n  {runtime_1}",
                    runtime_0 = runtime_call::call(
                        Site::function(compiled),
                        platform,
                        "nts_closure_unlend_once",
                        &[Operand::new("ptr", format!("%a{last}"))]
                    )?,
                    runtime_1 = runtime_call::call(
                        Site::function(compiled),
                        platform,
                        "nts_callback_leave",
                        &[]
                    )?
                )
            } else {
                format!(
                    "{releases}  {runtime_0}",
                    runtime_0 = runtime_call::call(
                        Site::function(compiled),
                        platform,
                        "nts_callback_leave",
                        &[]
                    )?
                )
            };
            let callee = bridge_callee(
                (program, platform),
                compiled,
                dispatched,
                &format!("%a{last}"),
                &mut body,
            )?;
            let call = runtime_call::direct(
                return_ty_of(&have, compiled)?,
                &callee,
                arguments.join(", "),
            );
            let parameters = parameters.join(", ");
            if want == HirType::Void {
                let _ = writeln!(
                    out,
                    "define internal void {}({parameters}) nounwind {{",
                    global(&name)
                );
                let _ = writeln!(out, "{enter}");
                out.push_str(&body);
                let _ = writeln!(out, "  {call}\n{leave}\n  ret void\n}}");
            } else {
                let want_ty = ty_of(&want, compiled)?;
                let _ = writeln!(
                    out,
                    "define internal {want_ty} {}({parameters}) nounwind {{",
                    global(&name)
                );
                let _ = writeln!(out, "{enter}");
                out.push_str(&body);
                let _ = writeln!(out, "  %r = {call}");
                bridge_answer(
                    platform,
                    &mut out,
                    compiled,
                    (&have, &want),
                    (&signature.result, &leave),
                    program.provider,
                )?;
            }
        }
    }
    Ok(out)
}

/// What a bridge does with the compiled function's answer `%r`, leaving the
/// callback and returning C's value: `%r` as C's type -- or, for a string C
/// takes over (`native::owned_string`), a copy of its own, as the C bridge
/// answers one, and the function's answer given back under counting.
fn bridge_answer(
    platform: Platform,
    out: &mut String,
    compiled: &Func,
    (have, want): (&HirType, &HirType),
    (foreign, leave): (&nts_core::hir::native::Type, &str),
    provider: nts_core::hir::Memory,
) -> Result<(), Diagnostic> {
    if nts_core::hir::native::owned_string(foreign, have) {
        let _ = writeln!(
            out,
            "  %c = {runtime_0}",
            runtime_0 = runtime_call::call(
                Site::function(compiled),
                platform,
                "nts_string_to_owned_cstring",
                &[Operand::new("ptr", "%r")]
            )?
        );
        if provider == nts_core::hir::Memory::ReferenceCounting {
            let _ = writeln!(
                out,
                "  {runtime_0}",
                runtime_0 = runtime_call::call(
                    Site::function(compiled),
                    platform,
                    "nts_release",
                    &[Operand::new("ptr", "%r")]
                )?
            );
        }
        let _ = writeln!(out, "{leave}\n  ret ptr %c\n}}");
        return Ok(());
    }
    let want_ty = ty_of(want, compiled)?;
    let _ = writeln!(out, "{leave}");
    if passes_as_is(have, want) {
        let _ = writeln!(out, "  ret {want_ty} %r\n}}");
    } else {
        let instruction = conversion(have, want, compiled)?;
        let _ = writeln!(
            out,
            "  %c = {instruction} {} %r to {want_ty}",
            ty_of(have, compiled)?
        );
        let _ = writeln!(out, "  ret {want_ty} %c\n}}");
    }
    Ok(())
}

/// Argument `at` of a callback bridge, as the compiled function takes it:
/// C's value converted, a string C lends copied in, or a boxed record C lends
/// boxed. What the conversion needs goes into `body`, what gives it back after
/// the call into `releases`.
/// Each boxed parameter's `GType` function, once, unless the program declares
/// it by calling it: LLVM refuses a second.
fn declare_types(
    program: &Program,
    bridging: &nts_core::hir::Bridging,
    types: &mut std::collections::BTreeSet<String>,
    out: &mut String,
) {
    for parameter in &bridging.boxed {
        let called = program.native_funcs().flat_map(|f| &f.values).any(|op| {
            matches!(&op.kind, OpKind::Call { callee: Callee::Native(t), .. } if t.name == parameter.get_type)
        });
        if !called && types.insert(parameter.get_type.clone()) {
            let _ = writeln!(out, "declare i64 @{}()", parameter.get_type);
        }
    }
}

/// What a bridge argument is converted by: the boxed record, the array's
/// length, whether the program counts, and the function lowering made for it.
type Conversions<'a> = (
    Option<&'a nts_core::hir::BoxedParameter>,
    Option<(usize, HirType)>,
    bool,
    Option<&'a nts_core::hir::ConvertedParameter>,
);

#[expect(
    clippy::too_many_lines,
    reason = "one foreign argument's conversion, copying and release schedule"
)]
fn bridge_argument(
    platform: Platform,
    program: &Emission<'_>,
    compiled: &Func,
    (at, parameter, foreign, from): (usize, usize, &nts_core::hir::native::Type, HirType),
    (boxing, length, counted, converted): Conversions<'_>,
    (body, releases): (&mut String, &mut String),
) -> Result<String, Diagnostic> {
    let to = compiled.params[parameter + 1].ty.clone();
    let (from_ty, to_ty) = (ty_of(&from, compiled)?, ty_of(&to, compiled)?);
    // A boxed record C lends, in a box of the program's: a copy by its
    // `GType`, as the C bridge makes. Under reference counting the bridge owns
    // the copy and releases it after the call; anything that keeps the box
    // counts it, so one kept past the call outlives this release. Without
    // counting nothing is given back (see the C bridge).
    // An argument the function lowering made for it converts
    // (`Bridging::converted`) -- a sequence made an array, a 64-bit integer
    // read exactly as a number -- and a managed result given back after the
    // call under counting, as a boxed copy is.
    if let Some(converted) = converted {
        let _ = writeln!(
            body,
            "  %q{at} = {}",
            runtime_call::direct(
                to_ty,
                &DirectCallee::compiled(
                    Site::function(compiled),
                    platform,
                    program,
                    &converted.function
                )?,
                format!("{from_ty} %a{at}")
            )
        );
        if counted && matches!(to, HirType::Managed(_)) {
            let _ = writeln!(
                releases,
                "  {runtime_0}",
                runtime_0 = runtime_call::call(
                    Site::function(compiled),
                    platform,
                    "nts_release",
                    &[Operand::new("ptr", format!("%q{at}"))]
                )?
            );
        }
        return Ok(format!("{to_ty} %q{at}"));
    }
    if let Some(boxing) = boxing {
        let _ = writeln!(
            body,
            "  %g{at} = {}",
            runtime_call::external(
                Site::function(compiled),
                platform,
                &boxing.get_type,
                "i64",
                &[]
            )?
        );
        let _ = writeln!(
            body,
            "  %b{at} = {runtime_0}",
            runtime_0 = runtime_call::call(
                Site::function(compiled),
                platform,
                "nts_gobject_boxed_copy",
                &[
                    Operand::new("ptr", format!("%a{at}")),
                    Operand::new("i64", format!("%g{at}"))
                ]
            )?
        );
        if counted {
            let _ = writeln!(
                releases,
                "  {runtime_0}",
                runtime_0 = runtime_call::call(
                    Site::function(compiled),
                    platform,
                    "nts_release",
                    &[Operand::new("ptr", format!("%b{at}"))]
                )?
            );
        }
        return Ok(format!("ptr %b{at}"));
    }
    // C's array of objects and its length, as one array of the program's, as
    // the C bridge makes it; given back after the call under counting.
    if let Some((length_at, length_ty)) = length {
        let HirType::Managed(nts_core::hir::ManagedType::Array(element)) = &to else {
            return Err(Diagnostic::error(
                "NTS2006",
                "a callback's array of objects taken as something else",
                compiled.origin.location,
            ));
        };
        let counting = nts_codegen_common::counting::counted_element(element).ok_or_else(|| {
            Diagnostic::error(
                "NTS2006",
                "a callback's array of objects whose elements are not counted",
                compiled.origin.location,
            )
        })?;
        let descriptor = nts_codegen_common::counting::array_descriptor_name(&counting);
        let wide = ty_of(&length_ty, compiled)?;
        let count = if wide == "i32" {
            format!("%a{length_at}")
        } else {
            let _ = writeln!(body, "  %n{at} = trunc {wide} %a{length_at} to i32");
            format!("%n{at}")
        };
        let _ = writeln!(
            body,
            "  %h{at} = {runtime_0}",
            runtime_0 = runtime_call::call(
                Site::function(compiled),
                platform,
                "nts_array_from_handles",
                &[
                    Operand::new("ptr", format!("%a{at}")),
                    Operand::new("i32", count.as_str()),
                    Operand::new("ptr", format!("@{descriptor}"))
                ]
            )?
        );
        if counted {
            let _ = writeln!(
                releases,
                "  {runtime_0}",
                runtime_0 = runtime_call::call(
                    Site::function(compiled),
                    platform,
                    "nts_release",
                    &[Operand::new("ptr", format!("%h{at}"))]
                )?
            );
        }
        return Ok(format!("ptr %h{at}"));
    }
    // A string C lends: copied in for the call, given back after it, as the C
    // bridge does.
    if nts_core::hir::native::lent_string(foreign, &to) {
        let _ = writeln!(
            body,
            "  %s{at} = {runtime_0}",
            runtime_0 = runtime_call::call(
                Site::function(compiled),
                platform,
                "nts_string_from_cstring",
                &[Operand::new("ptr", format!("%a{at}"))]
            )?
        );
        let _ = writeln!(
            releases,
            "  {runtime_0}",
            runtime_0 = runtime_call::call(
                Site::function(compiled),
                platform,
                "nts_release",
                &[Operand::new("ptr", format!("%s{at}"))]
            )?
        );
        return Ok(format!("ptr %s{at}"));
    }
    // An `NSString` a block is given: its text, copied in the same way.
    if nts_core::hir::native::lent_ns_string(foreign, &to) {
        let _ = writeln!(
            body,
            "  %s{at} = {runtime_0}",
            runtime_0 = runtime_call::call(
                Site::function(compiled),
                platform,
                "nts_string_of_nsstring",
                &[Operand::new("ptr", format!("%a{at}"))]
            )?
        );
        let _ = writeln!(
            releases,
            "  {runtime_0}",
            runtime_0 = runtime_call::call(
                Site::function(compiled),
                platform,
                "nts_release",
                &[Operand::new("ptr", format!("%s{at}"))]
            )?
        );
        return Ok(format!("ptr %s{at}"));
    }
    if passes_as_is(&from, &to) {
        return Ok(format!("{to_ty} %a{at}"));
    }
    if to == HirType::Bool {
        // A `gboolean` C passes, read as C reads it: any non-zero is true, as
        // `Convert` reads one -- a `trunc` to `i1` would read 2 as false.
        let _ = writeln!(
            body,
            "  {}",
            is_not_zero(&format!("%p{at}"), &from, from_ty, &format!("%a{at}"))
        );
        return Ok(format!("{to_ty} %p{at}"));
    }
    let instruction = conversion(&from, &to, compiled)?;
    let _ = writeln!(body, "  %p{at} = {instruction} {from_ty} %a{at} to {to_ty}");
    Ok(format!("{to_ty} %p{at}"))
}

/// What the module's constructor list runs besides its registrars.
struct Constructed {
    /// The program's literals, whose hash table a constructor installs.
    literal_count: usize,
    /// Whether the product has a start
    /// ([`nts_codegen_common::product::Product::starts`]).
    starts: bool,
    /// Whether the module runs its own evaluation when it loads
    /// (a [`Product::Library`]'s), having defined it.
    at_load: bool,
}

/// The constructors the module defines for itself, each a `void ()` around
/// one call, written into `text`: the program's start, the census's runtime
/// check, and a library's load-time evaluation.
fn own_constructors(
    program: &Emission<'_>,
    platform: Platform,
    Constructed {
        literal_count,
        starts,
        at_load,
    }: Constructed,
    text: &mut String,
    diagnostics: &mut Vec<Diagnostic>,
) -> Vec<(u32, &'static str)> {
    let mut constructors: Vec<(u32, &'static str)> = Vec::new();
    // The product's start, first of its constructors and before any of its
    // code, when it has one (`Product::starts`): a call to the runtime, which
    // establishes the process key and the static-string hash table, or the
    // runtime's own when it has no literals, once however many threads ask.
    // Drawing the key there covers what a priority cannot: Mach-O orders
    // priorities only within one object. A library's exports call it too
    // (`product_entry`), so it stays out of line. The C backend's start is the
    // same function.
    if starts {
        let (table, count) = if literal_count > 0 {
            let count = nts_core::hir::layout::RUNTIME_STATIC_STRINGS as usize + literal_count;
            ("@nts_static_hashes", count)
        } else {
            ("null", 0)
        };
        let name = nts_codegen_common::product::START;
        match runtime_call::call(
            Site::synthetic(program, name),
            platform,
            "nts_program_start",
            &[
                Operand::new("ptr", table),
                Operand::new("i32", count.to_string()),
            ],
        ) {
            Ok(call) => {
                let _ = writeln!(
                    text,
                    "define internal void @{name}() cold noinline {{\n  {call}\n  ret void\n}}"
                );
                constructors.push((priority::PRODUCT_START, name));
            }
            Err(diagnostic) => diagnostics.push(diagnostic),
        }
    }
    if program.census.is_some() {
        let name = "__nts_census_require_runtime";
        match runtime_call::call(
            Site::synthetic(program, name),
            platform,
            "nts_census_site",
            &[Operand::new("i64", "0")],
        ) {
            Ok(call) => {
                let _ = writeln!(
                    text,
                    "define internal void @{name}() {{\n  {call}\n  ret void\n}}"
                );
                constructors.push((priority::EVALUATION, name));
            }
            Err(diagnostic) => diagnostics.push(diagnostic),
        }
    }
    if at_load {
        // A library's module evaluation, before any consumer code: appended
        // to the module that defines every exported function, so a consumer
        // that links any of them links this too (`nts build`'s library path).
        // Last, after the registrars, since it can construct their classes:
        // its own priority says so, as list order cannot. The evaluation is
        // one of the library's exports, so it enters through the product's
        // entry like the others.
        let name = "nts_auto_init";
        let evaluation = nts_core::hir::lower::MODULE_INIT;
        match DirectCallee::compiled(
            Site::synthetic(program, name),
            platform,
            program,
            evaluation,
        ) {
            Ok(callee) => {
                let _ = writeln!(
                    text,
                    "; Runs module evaluation when the library loads.\n\
                     define internal void @{name}() {{\n  {}\n  ret void\n}}",
                    runtime_call::direct("void", &callee, "")
                );
                constructors.push((priority::EVALUATION, name));
            }
            Err(diagnostic) => diagnostics.push(diagnostic),
        }
    }
    constructors
}

/// The functions foreign code calls into: the callback bridges, and the
/// methods of the Objective-C classes the program declares, which share the
/// two runtime calls around a callback and declare them once. And the
/// module's one constructor list, which runs everything else before `main`.
fn entry_points(
    program: &Emission<'_>,
    platform: Platform,
    constructed: Constructed,
    diagnostics: &mut Vec<Diagnostic>,
) -> String {
    let mut text = String::new();
    let bridged = match bridges(program, platform) {
        Ok(text_for_bridges) => {
            let declared = text_for_bridges.contains("declare void @nts_callback_enter()");
            text.push_str(&text_for_bridges);
            declared
        }
        Err(diagnostic) => {
            diagnostics.push(diagnostic);
            false
        }
    };
    let mut declared = bridged;
    // Each family that registers its classes before `main` does so from one
    // constructor, and a module has one `llvm.global_ctors` to list them in.
    // The contract: a family returns its text and the name of a `void ()`
    // registrar, or `None` when the program has no class of it. Every
    // registrar runs before `main` at `priority::REGISTRARS`, **in an order
    // LLVM leaves undefined** -- so no registrar may depend on another
    // family's having run -- and before a library's module evaluation, which
    // can construct a registered class. A family that comes to need an order
    // gets its own priority, not a place in this list.
    let mut constructors = own_constructors(program, platform, constructed, &mut text, diagnostics);
    for family in [objc_classes, com::classes] {
        match family(program, platform, &mut declared) {
            Ok((classes, constructor)) => {
                text.push_str(&classes);
                constructors.extend(constructor.map(|name| (priority::REGISTRARS, name)));
            }
            Err(diagnostic) => diagnostics.push(diagnostic),
        }
    }
    // A GObject class registers itself the first time one is made, as its
    // `get_type` does, so it lists no constructor.
    match gobject::classes(program, platform, declared) {
        Ok(classes) => text.push_str(&classes),
        Err(diagnostic) => diagnostics.push(diagnostic),
    }
    if !constructors.is_empty() {
        let entries: Vec<String> = constructors
            .iter()
            .map(|(priority, name)| {
                format!("{{ i32, ptr, ptr }} {{ i32 {priority}, ptr @{name}, ptr null }}")
            })
            .collect();
        // LLVM allows one `llvm.global_ctors` per module, so every
        // constructor is in this one.
        let _ = writeln!(
            text,
            "@llvm.global_ctors = appending global [{} x {{ i32, ptr, ptr }}] [{}]",
            entries.len(),
            entries.join(", ")
        );
    }
    text
}

/// The Objective-C classes the program writes over a binding's, as the C
/// backend's `emit/objc.rs` writes them: an entry point per method -- `self`
/// and `_cmd`, then the arguments converted to what the compiled method takes
/// -- a table per class, and one constructor in `llvm.global_ctors`
/// registering them all, base class first, before `main`. Returns the text
/// and that constructor's name.
fn objc_classes(
    program: &Emission<'_>,
    platform: Platform,
    callbacks_declared: &mut bool,
) -> Result<(String, Option<&'static str>), Diagnostic> {
    let classes = nts_codegen_common::objc::classes_in_order(program);
    let mut out = String::new();
    if classes.is_empty() {
        return Ok((out, None));
    }
    declare_callbacks(&mut out, callbacks_declared);
    out.push_str("declare void @nts_objc_register_class(ptr, ptr, ptr, i32, ptr)\n");
    if classes.iter().any(|class| !class.protocols.is_empty()) {
        out.push_str("declare void @nts_objc_adopt(ptr, ptr)\n");
    }
    let mut registrations = Vec::new();
    for class in &classes {
        let table = nts_codegen_common::objc::methods_symbol(&class.name);
        let mut rows = Vec::new();
        for (at, method) in class.methods.iter().enumerate() {
            let Some(compiled) = program
                .funcs
                .iter()
                .find(|func| func.name == method.function)
            else {
                let missing =
                    "an Objective-C method whose compiled function this program does not define";
                // A method is one of the program's functions, so there is one
                // to name the refusal by.
                return match program.funcs.first() {
                    Some(func) => Err(refuse(func, missing)),
                    None => Ok((String::new(), None)),
                };
            };
            rows.push(imp(
                program,
                &mut out,
                (
                    platform,
                    program.provider == nts_core::hir::Memory::ReferenceCounting,
                ),
                &class.name,
                at,
                method,
                compiled,
            )?);
        }
        let _ = writeln!(
            out,
            "@{table} = internal constant [{} x {{ ptr, ptr, ptr }}] [{}]",
            rows.len(),
            rows.join(", ")
        );
        text_constant(&mut out, &format!("{table}.name"), &class.name);
        text_constant(
            &mut out,
            &format!("{table}.super"),
            &class.superclass.symbol(),
        );
        let state = match state_maker(platform, program, class, &mut out) {
            Ok(Some(maker)) => Operand::new("ptr", format!("@{maker}")),
            Ok(None) => Operand::new("ptr", "null"),
            Err(Some(refused)) => return Err(refused),
            Err(None) => return Ok((String::new(), None)),
        };
        registrations.push(format!(
            "  {}",
            runtime_call::call(
                Site::synthetic(program, &class.name),
                platform,
                "nts_objc_register_class",
                &[
                    Operand::new("ptr", format!("@{table}.name")),
                    Operand::new("ptr", format!("@{table}.super")),
                    Operand::new("ptr", format!("@{table}")),
                    Operand::new("i32", class.methods.len().to_string()),
                    state
                ]
            )?
        ));
        for (at, protocol) in class.protocols.iter().enumerate() {
            text_constant(&mut out, &format!("{table}.protocol{at}"), protocol);
            registrations.push(format!(
                "  {runtime_0}",
                runtime_0 = runtime_call::call(
                    Site::synthetic(program, "Objective-C class registration"),
                    platform,
                    "nts_objc_adopt",
                    &[
                        Operand::new("ptr", format!("@{table}.name")),
                        Operand::new("ptr", format!("@{table}.protocol{at}"))
                    ]
                )?
            ));
        }
    }
    let _ = writeln!(
        out,
        "define internal void @__nts_objc_register_classes() {{\n{}\n  ret void\n}}",
        registrations.join("\n")
    );
    Ok((out, Some("__nts_objc_register_classes")))
}

/// The two runtime calls around a callback, declared once per module.
fn declare_callbacks(out: &mut String, declared: &mut bool) {
    if !*declared {
        out.push_str("declare void @nts_callback_enter()\ndeclare void @nts_callback_leave()\n");
        *declared = true;
    }
}

/// A private NUL-terminated string constant, `@name`.
fn text_constant(out: &mut String, name: &str, value: &str) {
    let _ = writeln!(
        out,
        "@{name} = private unnamed_addr constant [{} x i8] c\"{value}\\00\"",
        value.len() + 1
    );
}

/// A synthesized function's frame left before a return, as lines of text.
fn left(frame: &frames::Frame<'_>) -> Result<String, Diagnostic> {
    Ok(frames::indented(&frame.leave()?))
}

/// One method's entry point, `__nts_imp_<Class>_<at>`: the runtime's arguments
/// -- `self`, `_cmd`, then the method's, a record by value by the platform's
/// convention -- converted to the compiled method's, and its result back.
/// Returns the method table's row for it.
#[expect(clippy::too_many_lines, reason = "over 100 lines once formatted")]
fn imp(
    program: &Emission<'_>,
    out: &mut String,
    (platform, program_counts): (Platform, bool),
    class: &str,
    at: usize,
    method: &nts_core::hir::ForeignMethod,
    compiled: &Func,
) -> Result<String, Diagnostic> {
    // A record result is written through an address the entry point passes
    // the compiled method last.
    let record_out = matches!(
        *method.signature.result,
        nts_core::hir::native::Type::Record(_)
    );
    if compiled.params.len() + 1 != method.signature.parameters.len() + usize::from(record_out) {
        return Err(refuse(
            compiled,
            "an Objective-C method whose entry point and compiled function disagree about arity",
        ));
    }
    let imp = nts_codegen_common::objc::imp_symbol(class, at);
    let mut parameters = Vec::new();
    let mut arguments = Vec::new();
    let mut body = String::new();
    // The storage the entry point's conversions take, left before each return.
    let mut frame =
        frames::Frame::new(Site::function(compiled), platform, program.census.is_some());
    // An `NSString` argument copied into the program's string once the call
    // has been entered, and given back before it is left.
    let (mut copies, mut releases) = (String::new(), String::new());
    // How each argument arrives: a record by value by the platform's
    // convention, the rest as themselves.
    let Some(plan) = aggregate::plan(
        0,
        &method.signature.parameters,
        &method.signature.result,
        platform,
    ) else {
        return Err(refuse(
            compiled,
            "an Objective-C method of the program's whose record arguments this platform's convention cannot place here; the C backend builds it",
        ));
    };
    for (slot, foreign) in method.signature.parameters.iter().enumerate() {
        if let (
            nts_core::hir::native::Type::Record(record),
            Some(aggregate::Crossing::Record(passing)),
        ) = (foreign, plan.arguments.get(slot))
        {
            let mut stores = Vec::new();
            let Some((received, address)) = aggregate::receive(
                passing,
                record,
                platform,
                &format!("%a{slot}"),
                (&mut frame, &mut stores),
            )?
            else {
                return Err(refuse(
                    compiled,
                    "an Objective-C method of the program's taking a record this backend cannot place",
                ));
            };
            parameters.extend(received);
            for line in stores {
                let _ = writeln!(body, "  {line}");
            }
            arguments.push(format!("ptr {address}"));
            continue;
        }
        let from = foreign.abi(platform.abi);
        let from_ty = ty_of(&from, compiled)?;
        parameters.push(format!("{from_ty} %a{slot}"));
        // `_cmd` is the runtime's; the compiled method never reads it.
        if slot == 1 {
            continue;
        }
        let to = compiled.params[if slot == 0 { 0 } else { slot - 1 }]
            .ty
            .clone();
        let to_ty = ty_of(&to, compiled)?;
        if nts_core::hir::native::lent_ns_string(foreign, &to) {
            let _ = writeln!(
                copies,
                "  %s{slot} = {runtime_0}",
                runtime_0 = runtime_call::call(
                    Site::function(compiled),
                    platform,
                    "nts_string_of_nsstring",
                    &[Operand::new("ptr", format!("%a{slot}"))]
                )?
            );
            let _ = writeln!(
                releases,
                "  {runtime_0}",
                runtime_0 = runtime_call::call(
                    Site::function(compiled),
                    platform,
                    "nts_release",
                    &[Operand::new("ptr", format!("%s{slot}"))]
                )?
            );
            arguments.push(format!("ptr %s{slot}"));
        } else if passes_as_is(&from, &to) {
            arguments.push(format!("{to_ty} %a{slot}"));
        } else if to == HirType::Bool {
            let _ = writeln!(
                body,
                "  {}",
                is_not_zero(&format!("%p{slot}"), &from, from_ty, &format!("%a{slot}"))
            );
            arguments.push(format!("{to_ty} %p{slot}"));
        } else {
            let instruction = conversion(&from, &to, compiled)?;
            let _ = writeln!(
                body,
                "  %p{slot} = {instruction} {from_ty} %a{slot} to {to_ty}"
            );
            arguments.push(format!("{to_ty} %p{slot}"));
        }
    }
    // The record goes back as the convention says: through the `sret`
    // pointer the caller passed, which the compiled method writes directly,
    // or loaded from a slot of the entry point's in its registers' types.
    if record_out && !copies.is_empty() {
        return Err(refuse(
            compiled,
            "an Objective-C method answering a record by value and taking a string, which the C backend builds",
        ));
    }
    if let (true, Some(passing)) = (record_out, &plan.result) {
        let nts_core::hir::native::Type::Record(record) = &*method.signature.result else {
            unreachable!()
        };
        let (size, align) = aggregate::extent_of(record, platform).ok_or_else(|| {
            refuse(
                compiled,
                "an Objective-C method returning a record this backend cannot place",
            )
        })?;
        let callee =
            DirectCallee::compiled(Site::function(compiled), platform, program, &compiled.name)?;
        let call_args = |slot: &str| {
            let mut all = arguments.clone();
            all.push(format!("ptr {slot}"));
            all.join(", ")
        };
        if let Some(hidden) = aggregate::sret(passing, "%ret") {
            let _ = writeln!(
                out,
                "define internal void @{imp}({}) nounwind {{",
                std::iter::once(hidden.to_string())
                    .chain(parameters.iter().cloned())
                    .collect::<Vec<_>>()
                    .join(", ")
            );
            out.push_str(&body);
            let _ = writeln!(
                out,
                "  {runtime_0}\n  {0}\n  {runtime_1}\n{left}  ret void\n}}",
                runtime_call::direct("void", &callee, call_args("%ret")),
                left = left(&frame)?,
                runtime_0 = runtime_call::call(
                    Site::function(compiled),
                    platform,
                    "nts_callback_enter",
                    &[]
                )?,
                runtime_1 = runtime_call::call(
                    Site::function(compiled),
                    platform,
                    "nts_callback_leave",
                    &[]
                )?
            );
        } else {
            let spelled = aggregate::result_type(passing);
            let _ = writeln!(
                out,
                "define internal {spelled} @{imp}({}) nounwind {{",
                parameters.join(", ")
            );
            out.push_str(&body);
            for line in frame.abi("%slot", &format!("[{size} x i8]"), Some(align))? {
                let _ = writeln!(out, "  {line}");
            }
            let _ = writeln!(
                out,
                "  {runtime_0}\n  {0}\n  {runtime_1}",
                runtime_call::direct("void", &callee, call_args("%slot")),
                runtime_0 = runtime_call::call(
                    Site::function(compiled),
                    platform,
                    "nts_callback_enter",
                    &[]
                )?,
                runtime_1 = runtime_call::call(
                    Site::function(compiled),
                    platform,
                    "nts_callback_leave",
                    &[]
                )?
            );
            let _ = writeln!(
                out,
                "  %r = load {spelled}, ptr %slot, align {}\n{}  ret {spelled} %r\n}}",
                align.min(8),
                left(&frame)?
            );
        }
        text_constant(out, &format!("{imp}.sel"), method.selector());
        text_constant(
            out,
            &format!("{imp}.types"),
            &nts_codegen_common::objc::method_encoding(&method.signature),
        );
        return Ok(format!(
            "{{ ptr, ptr, ptr }} {{ ptr @{imp}.sel, ptr @{imp}, ptr @{imp}.types }}"
        ));
    }
    entry_parameters::pad(
        program,
        compiled,
        &mut arguments,
        platform,
        &mut frame,
        &mut body,
    )?;
    let want = method.signature.result.abi(platform.abi);
    let have = compiled.return_type.clone();
    let call = runtime_call::direct(
        ty_of(&have, compiled)?,
        &DirectCallee::compiled(Site::function(compiled), platform, program, &compiled.name)?,
        arguments.join(", "),
    );
    if want == HirType::Void {
        let _ = writeln!(
            out,
            "define internal void @{imp}({}) nounwind {{",
            parameters.join(", ")
        );
        out.push_str(&body);
        let _ = writeln!(
            out,
            "  {runtime_0}\n{copies}  {call}\n{releases}  {runtime_1}\n{left}  ret void\n}}",
            left = left(&frame)?,
            runtime_0 = runtime_call::call(
                Site::function(compiled),
                platform,
                "nts_callback_enter",
                &[]
            )?,
            runtime_1 = runtime_call::call(
                Site::function(compiled),
                platform,
                "nts_callback_leave",
                &[]
            )?
        );
    } else {
        let want_ty = ty_of(&want, compiled)?;
        let _ = writeln!(
            out,
            "define internal {want_ty} @{imp}({}) nounwind {{",
            parameters.join(", ")
        );
        out.push_str(&body);
        // A string answered as the `NSString` Swift's `String` result is:
        // made of the method's inside the bracket, which is given back.
        let answers_string =
            nts_core::hir::native::answered_ns_string(&method.signature.result, &have);
        let (made, reply) = if answers_string {
            (
                format!(
                    "  %made = {}\n  {}\n",
                    runtime_call::call(
                        Site::function(compiled),
                        platform,
                        "nts_nsstring_of",
                        &[Operand::new("ptr", "%r")]
                    )?,
                    runtime_call::call(
                        Site::function(compiled),
                        platform,
                        "nts_release",
                        &[Operand::new("ptr", "%r")]
                    )?
                ),
                "%made",
            )
        } else {
            (String::new(), "%r")
        };
        let _ = writeln!(
            out,
            "  {runtime_0}\n{copies}  %r = {call}\n{releases}{made}  {runtime_1}",
            runtime_0 = runtime_call::call(
                Site::function(compiled),
                platform,
                "nts_callback_enter",
                &[]
            )?,
            runtime_1 = runtime_call::call(
                Site::function(compiled),
                platform,
                "nts_callback_leave",
                &[]
            )?
        );
        answer(
            out,
            (method, compiled),
            (&have, &want, want_ty),
            (reply, program_counts),
            &left(&frame)?,
        )?;
    }
    text_constant(out, &format!("{imp}.sel"), method.selector());
    text_constant(
        out,
        &format!("{imp}.types"),
        &nts_codegen_common::objc::method_encoding(&method.signature),
    );
    Ok(format!(
        "{{ ptr, ptr, ptr }} {{ ptr @{imp}.sel, ptr @{imp}, ptr @{imp}.types }}"
    ))
}
/// How an entry point answers once the compiled method has returned `%r`,
/// its `NSString` made into `reply` where the result is a string
/// (`answered_ns_string`): an object at +0 where the program counts -- as a
/// message that is no `new` or `copy` answers under ARC, the compiled
/// method's own count going to the pool (`objc::module` declares the call);
/// without counting it owns nothing to give -- and anything else as the
/// runtime's type.
fn answer(
    out: &mut String,
    (method, compiled): (&nts_core::hir::ForeignMethod, &Func),
    (have, want, want_ty): (&HirType, &HirType, &str),
    (reply, program_counts): (&str, bool),
    left: &str,
) -> Result<(), Diagnostic> {
    let object = objc::returns_object(&method.signature.result);
    if program_counts && object && (reply == "%made" || passes_as_is(have, want)) {
        let _ = writeln!(
            out,
            "{left}  %given = call ptr @objc_autoreleaseReturnValue(ptr {reply})\n  ret {want_ty} %given\n}}"
        );
    } else if reply == "%made" || passes_as_is(have, want) {
        let _ = writeln!(out, "{left}  ret {want_ty} {reply}\n}}");
    } else {
        let instruction = conversion(have, want, compiled)?;
        let _ = writeln!(
            out,
            "  %c = {instruction} {} %r to {want_ty}\n{left}  ret {want_ty} %c\n}}",
            ty_of(have, compiled)?
        );
    }
    Ok(())
}

/// The fields' maker of `class`, where it has fields: the compiled
/// `{Class}#state` entered as an entry point is, because the runtime calls it
/// from the `init` it adds, on whatever stack sent `init`. `Err(None)` for a
/// program with no function to name a refusal by.
fn state_maker(
    platform: Platform,
    program: &Emission<'_>,
    class: &nts_core::hir::ForeignClass,
    out: &mut String,
) -> Result<Option<String>, Option<Diagnostic>> {
    let Some(state) = &class.state else {
        return Ok(None);
    };
    let Some(compiled) = program.funcs.iter().find(|func| &func.name == state) else {
        let missing = "an Objective-C class whose fields' maker this program does not define";
        return Err(program.funcs.first().map(|func| refuse(func, missing)));
    };
    let maker = nts_codegen_common::objc::state_symbol(&class.name);
    let _ = writeln!(
        out,
        "define internal ptr @{maker}() nounwind {{\n  {runtime_0}\n  %made = {0}\n  {runtime_1}\n  ret ptr %made\n}}",
        runtime_call::direct(
            "ptr",
            &DirectCallee::compiled(Site::function(compiled), platform, program, &compiled.name)
                .map_err(Some)?,
            ""
        ),
        runtime_0 = runtime_call::call(
            Site::function(compiled),
            platform,
            "nts_callback_enter",
            &[]
        )
        .map_err(Some)?,
        runtime_1 = runtime_call::call(
            Site::function(compiled),
            platform,
            "nts_callback_leave",
            &[]
        )
        .map_err(Some)?
    );
    Ok(Some(maker))
}

/// The layout of the closure a bridge names.
fn closure_layout<'p>(
    program: &'p Program,
    func: &Func,
    closure: nts_core::hir::ValueId,
) -> Result<&'p nts_core::hir::Layout, Diagnostic> {
    let HirType::Managed(nts_core::hir::ManagedType::Object(id)) = &func.value(closure).ty else {
        return Err(refuse(
            func,
            "a callback bridge whose operand is not a closure",
        ));
    };
    program
        .layouts
        .iter()
        .find(|layout| layout.types.contains(id))
        .ok_or_else(|| refuse(func, "a callback bridge whose closure type has no layout"))
}

/// The symbol of the bridge for one function reached through one signature.
///
/// The same name the C backend derives, because the two must not disagree: a
/// program compiled by one and linked against a consumer built for the other
/// would otherwise differ in a symbol nobody looked at.
fn static_closure_name(layout: &nts_core::hir::Layout) -> String {
    format!("__nts_fnval_{}", descriptor_name(layout))
}

/// `x instanceof C`, as one test per class that satisfies it, or'd together.
///
/// The set is closed when the program is built, so there is no chain to walk.
/// A class with no layout was never laid out here, so nothing can be an
/// instance of it and it contributes nothing.
///
/// **The operand's type picks the form** (`OpKind::InstanceOf`). An object is
/// one that is there, so its descriptor is loaded once and compared. An erased
/// value goes through `nts_is_class`: the tag has to rule out the values with
/// no class before a descriptor is read, and this backend cannot short-circuit
/// that load without branching.
fn instance_of(
    func: &Func,
    program: &Emission<'_>,
    out: &str,
    operand: nts_core::hir::ValueId,
    classes: &[nts_core::hir::ClassId],
    platform: Platform,
) -> Result<String, Diagnostic> {
    let subject = name(operand);
    // System V takes the two scalars, extracted once for every class; Win64 a
    // copy, stored again before each call because the callee owns it.
    let win64 = indirect::applies(platform);
    let there = func.value(operand).ty != HirType::Erased;
    let mut lines = Vec::new();
    let shared = if win64 || there {
        Vec::new()
    } else {
        erased_argument(platform, &subject, out, 0, &mut lines)
    };
    let mut answers: Vec<String> = Vec::new();
    for class in classes {
        // A layout's descriptor, or a view class's, which has no layout.
        let descriptor = match program
            .layouts
            .iter()
            .find(|layout| layout.types.contains(class))
        {
            Some(layout) => format!(
                "@nts_desc_{}",
                descriptor_for(program, layout, Some(*class))
            ),
            None => match view_descriptor(program, *class) {
                Some(descriptor) => descriptor,
                None => continue,
            },
        };
        let at = format!("{out}.c{}", answers.len());
        if there {
            if answers.is_empty() {
                lines.push(format!(
                    "{out}.desc = load ptr, ptr {subject}{}",
                    tbaa("ptr")
                ));
            }
            lines.push(format!("{at} = icmp eq ptr {out}.desc, {descriptor}"));
            answers.push(at);
            continue;
        }
        let mut argument = if win64 {
            vec![indirect::argument(ERASED_TYPE, &subject, 0, &mut lines)]
        } else {
            shared.clone()
        };
        argument.push(Operand::new("ptr", descriptor));
        lines.push(format!(
            "{at} = {}",
            runtime_call::call(Site::function(func), platform, "nts_is_class", &argument)?
        ));
        answers.push(at);
    }
    let Some((first, rest)) = answers.split_first() else {
        // Nothing to compare against, so nothing is one.
        return Ok(format!("{out} = add i1 false, 0"));
    };
    let mut running = first.clone();
    for (step, next) in rest.iter().enumerate() {
        let joined = format!("{out}.or{step}");
        lines.push(format!("{joined} = or i1 {running}, {next}"));
        running = joined;
    }
    lines.push(format!("{out} = add i1 {running}, 0"));
    Ok(lines.join("\n  "))
}

/// One class's spelling within its shape, with the symbol where two classes of
/// one name share a layout.
fn identity_suffix(
    sharing: &nts_core::hir::LayoutClasses<'_>,
    class: &nts_core::hir::ClassIdentity,
) -> String {
    let spelling = nts_codegen_common::symbols::ascii_identifier(&class.name);
    if sharing.shares_name(class) {
        return format!("{spelling}_{}", class.symbol);
    }
    spelling
}

/// The descriptor a value of this type carries.
///
/// The layout's own where nothing shares it. Where two classes share a shape
/// they get one global each -- same size, same reference map, same table --
/// differing in the **address**, which is what `nts_is_class` compares. The C
/// backend does the same thing and `tests/programs/two-classes-one-descriptor` holds
/// both lanes to it.
fn descriptor_for(
    program: &Emission<'_>,
    layout: &nts_core::hir::Layout,
    ty: Option<nts_core::hir::ClassId>,
) -> String {
    let shape = descriptor_name(layout);
    let sharing = program.identities.at(layout);
    match ty.and_then(|ty| sharing.distinct_for(ty)) {
        Some(class) => format!("{shape}__{}", identity_suffix(sharing, class)),
        None => shape,
    }
}

fn descriptor_name(layout: &nts_core::hir::Layout) -> String {
    nts_codegen_common::symbols::ascii_identifier(&layout.name)
}

/// Runtime helpers this backend emits calls to without the program naming them.
///
/// A bounds check, a retain, an allocation: the lowering does not put these in
/// `Callee::External`, the backend reaches for them. Declared from the same
/// table as everything else so there is one place a signature comes from.
pub const ALWAYS_DECLARED: &[&str] = &[
    // How an object prints: named by descriptors (`Program::printed`), never
    // called by the program, so `externals` cannot see them.
    "nts_object_to_string",
    "nts_function_to_string",
    "nts_bound_function_to_string",
    "nts_array_to_string",
    "nts_view_to_string",
    // How a layout's foreign contents are given up: named by the descriptor
    // of every layout with an erased or a foreign slot, never called.
    "nts_release_foreign",
    // Gives a view just made its class (`OpKind::ViewOfClass`), named by the
    // backend rather than by the program.
    "nts_view_make_instance",
    // The no-match arm of an open field chain. Declared always, because the
    // chain is emitted wherever a slot has several layouts and a call with no
    // declaration is an invalid module rather than a refusal.
    "nts_no_arm",
    // Starts the runtime for the program, from a constructor the backend
    // writes rather than from a call in the program.
    "nts_program_start",
    "nts_array_new",
    // The forms that name a cohort's region (`OpKind::ArrayNew`'s `region`).
    "nts_array_new_in",
    "nts_array_new_uninitialized_in",
    // Length of erased array storage is emitted directly from the operation.
    "nts_array_length",
    // The view trio. Emitted as raw IR from `index_lines` rather than as HIR
    // calls, so `externals` -- which reads `OpKind::Call` -- cannot see them
    // and would leave every element access referring to an undeclared symbol.
    "nts_view_bytes",
    "nts_view_length",
    "nts_view_check_fn",
    "nts_view_index_fn",
    "nts_array_new_uninitialized",
    "nts_bigint_shl",
    "nts_bigint_shr",
    "nts_bigint_overflow",
    "nts_cell_unready",
    "nts_check_fn",
    // A handle read back out of an erased value is checked in raw IR
    // (`Unerase`), for the same reason as the rest of this list.
    // A boxed record a callback's bridge boxes (`bridge_argument`), in raw IR.
    "nts_gobject_boxed_copy",
    // And an array of objects it makes from C's, likewise.
    "nts_array_from_handles",
    "nts_handle_check",
    "nts_array_writable",
    "nts_array_with_slots",
    // The growing pair, here for the reason the view trio is: `index_lines`
    // writes the call as raw IR, so `externals` -- which reads `OpKind::Call` --
    // never sees it, and the module referred to an undefined symbol.
    "nts_check_or_grow_fn",
    "nts_slot_or_grow_fn",
    "nts_concat",
    // A reaction's task, filled through `sret` by the raw IR `PromiseSubscribe`
    // writes -- so no `OpKind::Call` names it and `externals` never would.
    "nts_callback_task",
    "nts_promise_subscribe",
    // And the resumption an `await` of a value in hand queues directly, by
    // the raw IR `Suspend` writes when it has no promise.
    "nts_enqueue_microtask",
    "nts_index_fn",
    "nts_is_class",
    "nts_object_new",
    "nts_object_new_in",
    // The end of a typed release's death (`typed_releases`).
    "nts_object_reclaim",
    "nts_max_fn",
    "nts_min_fn",
    "nts_release",
    "nts_release_inline_string",
    "nts_retain",
    "nts_round_fn",
    "nts_str_char_code_at_fn",
    "nts_str_char_code_at_int_fn",
    "nts_inline_char_code_at_fn",
    "nts_inline_char_code_at_int_fn",
    "nts_inline_unit_fn",
    // A unit read through a string's view (`string_units`).
    "nts_units_at_fn",
    "nts_units_char_code_at_fn",
    "nts_units_char_code_at_int_fn",
    "nts_string_cmp",
    "nts_string_cmp_storage",
    "nts_string_eq",
    "nts_string_eq_storage",
    // A string a callback's bridge copies from C (`bridges`), in raw IR.
    "nts_string_from_cstring",
    // A template read at run time, lent to GTK by `class_init`
    // (`gobject::template`), in raw IR.
    "nts_string_to_cstring",
    "nts_cstring_release",
    // A string a callback's bridge answers C (`bridges`), in raw IR.
    "nts_string_to_owned_cstring",
    "nts_string_truthy",
    "nts_to_int32_fn",
    "nts_to_uint32_fn",
    "nts_unit_fn",
    "nts_value_eq_boolean_fn",
    "nts_value_eq_number_fn",
    "nts_value_eq_reference",
    "nts_value_eq_string",
    "nts_value_release",
    "nts_value_retain",
    "nts_value_strict_eq",
    "nts_value_truthy_fn",
];

/// `a === b` on two strings, which compares by contents.
///
/// See the arm that reaches this for why it exists and why it must come after
/// the absent-reference test.
fn string_equality(
    func: &Func,
    out: &str,
    bin: BinOp,
    lhs: ValueId,
    rhs: ValueId,
    platform: Platform,
    inline_operands: u32,
) -> Result<String, Diagnostic> {
    let same = format!("{out}.eq");
    let call = format!(
        "{same} = {runtime_0}",
        runtime_0 = string_compare_call(func, platform, (lhs, rhs), inline_operands, false,)?
    );
    let answer = if matches!(bin, BinOp::Ne) {
        format!("{out} = xor i1 {same}, true")
    } else {
        format!("{out} = add i1 {same}, 0")
    };
    Ok(format!("{call}\n  {answer}"))
}
/// The two rules for a binary operator on strings, which share a guard.
///
/// `None` where the operands are not two present strings, which is the caller's
/// signal to fall through to the ordinary arithmetic path. The absent test has
/// to come first for the reason `absent_reference` gives: `s === null` asks
/// about the pointer, and reading contents through it would be reading through
/// the null one.
fn string_binary(
    func: &Func,
    out: &str,
    bin: BinOp,
    lhs: ValueId,
    rhs: ValueId,
    platform: Platform,
    inline_operands: u32,
) -> Result<Option<String>, Diagnostic> {
    if func.values[lhs.0 as usize].ty != HirType::Managed(nts_core::hir::ManagedType::String)
        || absent(func, lhs)
        || absent(func, rhs)
    {
        return Ok(None);
    }
    Ok(match bin {
        BinOp::Eq | BinOp::Ne => Some(string_equality(
            func,
            out,
            bin,
            lhs,
            rhs,
            platform,
            inline_operands,
        )?),
        BinOp::Lt | BinOp::Le | BinOp::Gt | BinOp::Ge => Some(string_ordering(
            platform,
            func,
            out,
            bin,
            lhs,
            rhs,
            inline_operands,
        )?),
        _ => None,
    })
}

/// `a < b` and its three siblings on two strings, which order by code unit.
///
/// The C operator here would compare the two *addresses*, which is what both
/// backends did until the sweep grew a cell for it. See the runtime's
/// `nts_string_cmp` for why the answer is neither `strcmp` nor `memcmp`: the
/// two sides may be different widths, and the language orders by UTF-16 code
/// unit rather than by code point.
fn string_ordering(
    platform: Platform,
    func: &Func,
    out: &str,
    bin: BinOp,
    lhs: ValueId,
    rhs: ValueId,
    inline_operands: u32,
) -> Result<String, Diagnostic> {
    let order = format!("{out}.cmp");
    let call = format!(
        "{order} = {runtime_0}",
        runtime_0 = string_compare_call(func, platform, (lhs, rhs), inline_operands, true,)?
    );
    // Signed, because the runtime answers like `memcmp`: negative, zero or
    // positive rather than a three-valued enumeration.
    let predicate = match bin {
        BinOp::Lt => "slt",
        BinOp::Le => "sle",
        BinOp::Gt => "sgt",
        _ => "sge",
    };
    Ok(format!("{call}\n  {out} = icmp {predicate} i32 {order}, 0"))
}

fn string_compare_call(
    func: &Func,
    platform: Platform,
    (lhs, rhs): (ValueId, ValueId),
    inline_operands: u32,
    order: bool,
) -> Result<String, Diagnostic> {
    let args = [
        Operand::new("ptr", name(lhs)),
        Operand::new("ptr", name(rhs)),
        Operand::new("i32", inline_operands.to_string()),
    ];
    let (helper, args) = match (order, inline_operands == 0) {
        (true, true) => ("nts_string_cmp", &args[..2]),
        (true, false) => ("nts_string_cmp_storage", args.as_slice()),
        (false, true) => ("nts_string_eq", &args[..2]),
        (false, false) => ("nts_string_eq_storage", args.as_slice()),
    };
    runtime_call::call(Site::function(func), platform, helper, args)
}
/// Whether a value is the absent reference, written as a constant.
///
/// `s === null` is a question about the pointer and not about the text, so it
/// has to be answered *before* the string rule: reading through the pointer to
/// compare contents is reading through the null one. The C backend orders its
/// two rules this way and says so; this is the same order spelled as a guard,
/// because here the string rule is a match arm rather than a function that can
/// decline.
///
/// Fifteen crashes in `tests/programs/optional-access` were this, and the arm shipped
/// without it for one build.
///
/// The refused string is a pointer question too (`hir::string_limit`): the
/// runtime's one immortal string, which no string the program built can be.
fn absent(func: &Func, value: ValueId) -> bool {
    matches!(
        func.values[value.0 as usize].kind,
        OpKind::ConstNull | OpKind::ConstUndefined | OpKind::RefusedString
    )
}

/// The frame bound on a call whose result the escape analysis kept off the heap.
///
/// `benchmarks/substrings` is a parser's shape -- one `substring` per word -- and
/// without this the second backend allocated for every token while the first
/// allocated for none. It ran 2.25x slower for exactly that reason.
fn frame_units(func: &Func, value: ValueId) -> Option<u32> {
    match &func.values[value.0 as usize].kind {
        OpKind::Call {
            frame: Some(units), ..
        } => Some(*units),
        _ => None,
    }
}

/// Stack storage for the strings the escape analysis kept out of the heap.
///
/// Every one of them, in the **entry block**. An `alloca` runs where it is
/// written, so one emitted beside its call sits inside whatever loop the call
/// is in and takes another 186 bytes of stack every iteration -- and
/// `benchmarks/substrings` slices a word at a time, sixty-four rounds deep. The C
/// backend declares this storage with the function's other locals and says why:
/// one slot per allocation *site* rather than one per execution of it, which is
/// correct precisely because nothing outlives the iteration that made it.
///
/// `NTS_FRAME_STRING(units)`: header, data pointer, hash and `units + 1` code units, a
/// *bound* rather than a length -- what the compiler knows is that a slice
/// cannot exceed the string it came from, and how long it actually is only
/// running finds out.
///
/// An **object** placed in the frame is here for the same reason and was not,
/// for as long as this backend has placed one. Its `alloca` sat where the
/// allocation was written, so an object made in a loop took another `sizeof`
/// bytes of stack every iteration and gave none of them back until the function
/// returned. `tests/programs/cycles` builds one `Node` per round and asks for as many
/// rounds as the caller likes: it ran off the end of the stack and died of
/// signal 11, and it took a change that placed *more* objects in frames to
/// reach it.
/// Where an object type's fields sit, for the two places that need it.
fn object_placement(program: &Program, ty: &HirType) -> Option<nts_core::hir::layout::Placement> {
    let HirType::Managed(nts_core::hir::ManagedType::Object(id)) = ty else {
        return None;
    };
    let layout = program
        .layouts
        .iter()
        .find(|layout| layout.types.contains(id))?;
    nts_core::hir::layout::place(&layout.fields)
}

fn string_frame_bytes(units: u32) -> u64 {
    u64::from(nts_core::hir::layout::STRING_UNITS) + 2 * (u64::from(units) + 1)
}

/// The name this backend can actually call.
///
/// A helper the lowering names may be `static inline` in the header, which is
/// right for C and invisible here -- there is no symbol. The runtime puts a
/// linkable companion beside each one, spelled `_fn`, and this prefers the
/// original so that C keeps its inline and only the second backend pays a call
/// that `-flto` removes anyway.
///
/// `nts_to_uint8` is why: `x | 0` on a `Uint8Array` element lowers to it, and
/// `benchmarks/cases/bytes` was refused outright for want of one symbol.
fn linkable(target: &str) -> String {
    if signatures::signature(target).is_some() {
        return target.to_owned();
    }
    let companion = format!("{target}_fn");
    if signatures::signature(&companion).is_some() {
        companion
    } else {
        target.to_owned()
    }
}

/// The name of a helper's frame-placed form.
///
/// `nts_str_slice_into` is a real function; `nts_str_substring_into` is a
/// `static inline` fast path with a linkable companion beside it, the same
/// arrangement `nts_to_int32_fn` has. Preferring the plain `_into` and falling
/// back to `_into_fn` means the fast one is used wherever it is linkable.
fn into_form(target: &str) -> String {
    let into = format!("{target}_into");
    if signatures::signature(&into).is_some() {
        into
    } else {
        format!("{into}_fn")
    }
}

/// One `declare` line for a runtime helper, from the generated table.
fn declaration(name: &str, platform: Platform, census: bool) -> Option<String> {
    let known = signatures::signature_on(name, platform)?;
    // Nothing in this language unwinds -- there is no exception mechanism to
    // unwind *with* -- so every call is `nounwind` whatever else it is. Saying
    // so lets LLVM stop reasoning about paths that cannot exist.
    let mut carried: Vec<&str> = known.attributes.to_vec();
    // A runtime reader can update census counters for its temporary storage.
    if census {
        carried.retain(|attribute| *attribute != "memory(read)");
    }
    if !carried.contains(&"nounwind") {
        carried.insert(0, "nounwind");
    }
    let attributes = carried.join(" ");
    Some(format!(
        "declare {} {}({}) {attributes}",
        known.returns,
        symbol(name),
        known.params.join(", ")
    ))
}

/// One `declare` per runtime helper the program calls, from `signatures`.
///
/// Read off the *call site* at first, which is sound only where the lowering's
/// types and the runtime's already agree -- and they do not. `nts_tag_name`
/// takes a `uint32_t` and the lowering hands it a double, because C converts
/// implicitly at the call and the C backend never had to notice. The declared
/// double went into an SSE register, the callee read an integer one, and
/// `typeof v` answered "undefined" for a number. Found by the cross-backend
/// test, which is the only thing that could have.
fn externals(program: &Emission<'_>, platform: Platform) -> Vec<String> {
    let mut seen: Vec<String> = ALWAYS_DECLARED
        .iter()
        .map(|name| (*name).to_owned())
        .collect();
    // A foreign family's pair, which `counting_declarations` declared -- and
    // which a program may also call by name: a COM object handed to a call is
    // released with `nts_com_release`, the family's own release.
    for counting in
        nts_codegen_common::counting::foreign_with(program, program.callback_abi.foreign_counters())
    {
        seen.extend([counting.retain.to_owned(), counting.release.to_owned()]);
    }
    let mut lines = Vec::new();
    if program
        .primitive_descriptors
        .values()
        .any(|methods| methods.to_string.is_some())
    {
        lines.extend(declaration(
            "nts_coercing_object_to_string",
            platform,
            false,
        ));
    }

    let mut declared_ctlz = false;
    for func in program.native_funcs() {
        for op in &func.values {
            let (target, frame) = match &op.kind {
                OpKind::Call {
                    callee: Callee::External(target),
                    frame,
                    ..
                } => (target, frame),
                OpKind::Call {
                    callee: Callee::Native(target),
                    frame,
                    ..
                } if signatures::signature(&target.name).is_some() => (&target.name, frame),
                OpKind::Unary {
                    op: UnOp::CountLeadingZeros,
                    ..
                } if !platform.scalar_lzcnt && !declared_ctlz => {
                    lines.push("declare i32 @llvm.ctlz.i32(i32, i1 immarg) nounwind".to_owned());
                    declared_ctlz = true;
                    continue;
                }
                _ => continue,
            };
            // A frame-placed call goes to the `_into` form, so that is the name
            // that has to be declared -- not the one the operation carries.
            let target = if frame.is_some() {
                into_form(target)
            } else {
                linkable(target)
            };
            if seen.contains(&target) {
                continue;
            }
            let Some(line) = declaration(&target, platform, program.census.is_some()) else {
                continue;
            };
            seen.push(target);
            lines.push(line);
        }
    }
    for helper in unnamed_helpers(program) {
        let helper = helper.to_owned();
        if !seen.contains(&helper)
            && let Some(line) = declaration(&helper, platform, program.census.is_some())
        {
            seen.push(helper);
            lines.push(line);
        }
    }
    lines
}

/// The runtime helpers this module's generated code calls that no operation
/// names, in declaration order: [`externals`] declares each once.
fn unnamed_helpers(program: &Emission<'_>) -> Vec<&'static str> {
    let mut helpers = Vec::new();
    for op in program.native_funcs().flat_map(|func| {
        func.blocks
            .iter()
            .flat_map(|block| &block.ops)
            .map(|&id| func.value(id))
    }) {
        let names: &[&str] = match op.kind {
            // A cold copy formats an int32 as a number (`ColdNumber::I32`).
            OpKind::StringFragment {
                format: StringFormat::Int32(_),
                ..
            } => &[
                StringFormat::Int32(Digits::ANY).helper(),
                StringFormat::Number.helper(),
            ],
            OpKind::StringFragment { format, .. } => &[format.helper()],
            OpKind::ConcatParts(_) => &[
                "nts_str_concat_alloc",
                "nts_str_concat_write_part",
                "nts_str_concat_write_u32",
            ],
            // An erasure of an array says what its null slots mean.
            OpKind::Erase {
                slots: nts_core::hir::Absent::Null,
                ..
            } => &["nts_array_mark_null_slots"],
            OpKind::KeyIndex { .. } => &["nts_key_index"],
            _ if nts_core::hir::described_classes(op).any(|class| {
                program
                    .view_classes
                    .iter()
                    .any(|view| view.class == class && view.element.is_bigint())
            }) =>
            {
                &["nts_bigint_view_element"]
            }
            _ => continue,
        };
        for &name in names {
            if !helpers.contains(&name) {
                helpers.push(name);
            }
        }
    }
    // A once-bridge calls `nts_closure_unlend_once` from its own body, which
    // no operation above names -- the bridges are emitted from the operations
    // that create them, not from calls.
    if program
        .native_funcs()
        .flat_map(|func| &func.values)
        .any(|op| matches!(op.kind, OpKind::NativeBridge { once: true, .. }))
    {
        helpers.push("nts_closure_unlend_once");
    }
    // A block's copy and dispose helpers lend and give back its closure, on
    // the owning thread only (`objc::module`), and no operation names them.
    // A delegate's `Invoke` adapter tests the thread and carries an off-thread
    // call (`com::delegates`), and no operation names either.
    if !nts_codegen_common::com::delegate_signatures(program).is_empty() {
        helpers.extend(["nts_is_owner_thread", "nts_com_carry"]);
    }
    // An Objective-C entry point copies an `NSString` argument into the
    // program's string and gives it back after the call (`imp`), and no
    // operation names either.
    let ns_string = |ty: &nts_core::hir::native::Type| matches!(ty, nts_core::hir::native::Type::Pointer(nts_core::hir::native::Pointee::Opaque(handle)) if *handle == nts_core::hir::native::Handle::ns_string());
    // And answers the `NSString` it makes of a `string` result.
    let crosses_ns_strings = program
        .foreign_classes
        .iter()
        .flat_map(|class| &class.methods)
        .any(|method| method.signature.parameters.iter().any(ns_string) || ns_string(&method.signature.result))
        // And takes one a block is given (`native::block_role`).
        || nts_codegen_common::objc::block_signatures(program).iter().any(|signature| signature.parameters.iter().any(ns_string));
    if crosses_ns_strings {
        helpers.extend(["nts_string_of_nsstring", "nts_nsstring_of", "nts_release"]);
    }
    // A counting build's typed releases count their arrival
    // (`typed_releases`), and no operation names the hook.
    if program.counting == nts_codegen_common::release::Counting::Operations
        && (0..program.layouts.len()).any(|at| program.typed.of(at).is_some())
    {
        helpers.push(nts_codegen_common::release::ARRIVAL_COUNT);
    }
    // A library's export adopts each string a host hands it and releases the
    // copy on every way out (`adopt`), and no operation names either.
    if adopts(program) {
        helpers.extend([nts_codegen_common::product::ADOPT_FOREIGN, "nts_release"]);
    }
    if !nts_codegen_common::objc::block_signatures(program).is_empty() {
        helpers.extend([
            "nts_is_owner_thread",
            "nts_closure_lend",
            "nts_closure_unlend",
            "nts_block_carry",
            "nts_block_unlend",
        ]);
    }
    helpers
}

/// The LLVM type a function returning `ty` is declared with: `void` for
/// `never`, as the C backend's `return_c_type` spells it and for its reason --
/// the function never returns, and nothing reads a value it does not produce.
fn return_ty_of(ty: &HirType, func: &Func) -> Result<&'static str, Diagnostic> {
    if matches!(ty, HirType::Never) {
        return Ok("void");
    }
    ty_of(ty, func)
}

/// The LLVM type a value of this HIR type lives in.
fn ty_of(ty: &HirType, func: &Func) -> Result<&'static str, Diagnostic> {
    Ok(match ty {
        HirType::PossiblyUndefined(payload) => optional::ty(payload)
            .ok_or_else(|| refuse(func, "an optional payload with no native representation"))?,
        HirType::NativePointer(name) => {
            if let nts_core::hir::native::Pointee::Opaque(name) = name
                && !nts_codegen_common::symbols::is_native_c_identifier(name)
            {
                return Err(refuse(
                    func,
                    "an opaque pointee that is not an available C struct tag",
                ));
            }
            "ptr"
        }
        HirType::Void => "void",
        HirType::Bool => "i1",
        HirType::Float { bits: 32 } => "float",
        HirType::Float { .. } => "double",
        HirType::Int { bits: 8, .. } => "i8",
        HirType::Int { bits: 16, .. } => "i16",
        HirType::Int { bits: 32, .. } => "i32",
        HirType::Int { bits: 64, .. } => "i64",
        // Exact, and 128 bits rather than arbitrary precision -- the same
        // promise the C backend makes with `__int128`, which is where LLVM's
        // `i128` is what clang lowers that to anyway.
        HirType::BigInt => "i128",
        // One opaque pointer, whatever it points at. LLVM has had no other
        // kind since 17, and it is the same fact the C backend leans on when a
        // field's type has no layout: every managed value is a pointer.
        HirType::Managed(_) => "ptr",
        // `NtsValue`: a tag beside a union of a double, a bool and a pointer.
        //
        // The *type* is easy and the **ABI** is not, which is why this was
        // refused until clang was asked. `clang -S -emit-llvm` on a function
        // taking one prints `define { i32, i64 } @f(i32 %0, i64 %1)`: System V
        // classifies the sixteen bytes as two eightbytes, and the second is
        // `i64` rather than `double` because the union holds a pointer. So an
        // erased value is this aggregate inside a function and *two scalars*
        // across a call, which `function` and the call arm below arrange.
        HirType::Erased => ERASED_TYPE,
        other => {
            return Err(refuse(
                func,
                &format!("a value of type {other:?}, which this backend does not render yet"),
            ));
        }
    })
}

/// The instruction that widens a narrower C slot to the value HIR holds, where
/// the two differ: a `c_long` read under Win64 is an `i32` becoming an `i64`,
/// by `sext` or `zext` as the slot's signedness says. `None` where they agree.
///
/// **One place decides it**, for returns, loads and callback arguments, so the
/// three cannot disagree about sign extension.
fn widening(slot: &HirType, value: &HirType) -> Option<&'static str> {
    match (slot, value) {
        (
            HirType::Int {
                bits: narrow,
                signed,
            },
            HirType::Int { bits: wide, .. },
        ) if narrow < wide => Some(if *signed { "sext" } else { "zext" }),
        _ => None,
    }
}

fn refuse(func: &Func, what: &str) -> Diagnostic {
    Diagnostic::error(
        "NTS3001",
        format!(
            "{what} (in `{}`)",
            nts_core::hir::own::source_name(&func.name)
        ),
        func.origin.location,
    )
}

/// A value's name in the emitted IR.
///
/// `%v12` for every value, including block parameters: SSA names are unique
/// per function and the HIR's are already numbered, so nothing has to be
/// invented or tracked.
fn name(value: ValueId) -> String {
    format!("%v{}", value.0)
}

/// View `at`'s three registers: the string's data pointer, length and flags.
///
/// The flags word, not a width bit: the helpers test the bit themselves. A
/// width passed as an `i1` made LLVM lay a unit loop out worse than the read
/// through the string it replaced (json-quote: 48,608 instructions per call
/// against 47,347, and 47,345 with the flags word).
fn units(at: usize) -> (String, String, String) {
    (
        format!("%units{at}.data"),
        format!("%units{at}.length"),
        format!("%units{at}.flags"),
    )
}

/// Load view `at` of `views` (`hir::string_units`): the string's data
/// pointer, length and flags, once for every read the view serves. A string
/// stored inline has its units right after its header, which is an address
/// and not a load.
fn load_units(
    program: &Program,
    func: &Func,
    views: &nts_core::hir::string_units::FuncViews,
    at: usize,
) -> String {
    use nts_core::hir::layout::{FLAGS_OFFSET, LENGTH_OFFSET, STRING_DATA, STRING_UNITS};
    let string = views.views[at].string;
    let receiver = name(string);
    let (data, length, flags) = units(at);
    let mut lines = Vec::new();
    if program.inline_strings.contains(func, string) {
        lines.push(format!(
            "{data} = getelementptr i8, ptr {receiver}, i64 {STRING_UNITS}"
        ));
    } else {
        lines.push(format!(
            "{data}.at = getelementptr i8, ptr {receiver}, i64 {STRING_DATA}"
        ));
        lines.push(format!("{data} = load ptr, ptr {data}.at"));
    }
    lines.push(format!(
        "{length}.at = getelementptr i8, ptr {receiver}, i64 {LENGTH_OFFSET}"
    ));
    lines.push(format!(
        "{length} = load i32, ptr {length}.at{}",
        tbaa("i32")
    ));
    lines.push(format!(
        "{flags}.at = getelementptr i8, ptr {receiver}, i64 {FLAGS_OFFSET}"
    ));
    lines.push(format!("{flags} = load i32, ptr {flags}.at{}", tbaa("i32")));
    lines.join("\n  ")
}

/// The register holding array view `at`'s element storage
/// (`hir::array_storage`).
fn storage(at: usize) -> String {
    format!("%storage{at}")
}

/// Load array view `at`'s element storage, at the end of the block entering
/// its loop: the elements pointer out of the array's header, once for every
/// access the view serves. A view rooted at a slot read reads the slot once
/// more, as the read itself does: nothing in the loop stores it. Emitted once
/// outside the loop, so the loads need no metadata to stay out of it.
fn load_storage(
    program: &Emission<'_>,
    small_fixed_arrays: &[bool],
    func: &Func,
    view: &nts_core::hir::array_storage::View,
    at: usize,
    platform: Platform,
) -> Result<String, Diagnostic> {
    use nts_core::hir::array_storage::Root;
    let base = storage(at);
    let mut lines = Vec::new();
    let array = match view.root {
        Root::Value(array) => name(array),
        Root::Read(read) => {
            let root = format!("{base}.root");
            lines.push(memory_operation(
                program,
                small_fixed_arrays,
                func,
                read,
                &root,
                platform,
            )?);
            root
        }
    };
    lines.push(format!(
        "{base}.blk = getelementptr i8, ptr {array}, i64 {}",
        nts_core::hir::layout::ELEMENTS_OFFSET
    ));
    lines.push(format!("{base} = load ptr, ptr {base}.blk{}", tbaa("ptr")));
    Ok(lines.join("\n  "))
}

fn label(block: BlockId) -> String {
    format!("b{}", block.0)
}

/// A function's symbol, mangled the way the C backend mangles it.
///
/// Not LLVM's quoted form, which was the first answer and the wrong one. An
/// exported name is an ABI a human links against, so it cannot depend on which
/// backend produced the object -- and `module#init` became `module__init` in
/// one output and `@"module#init"` in the other, so a driver could link against
/// exactly one of them. The rule lives in `nts_codegen_common::symbols` now and
/// both backends read it.
fn symbol(raw: &str) -> String {
    global(&nts_codegen_common::symbols::c_identifier(raw))
}

/// `@name` as LLVM IR spells a global: bare when every character is one an
/// unquoted name allows (`[-a-zA-Z$._][-a-zA-Z$._0-9]*`), and otherwise quoted
/// with every other byte as `\XX`. The name that links is the same bytes either
/// way, so a symbol C spells `сложить` is `@"\D1\81..."` here and links as one.
fn global(name: &str) -> String {
    let identifier = global_spelling(name);
    assert!(
        valid_global_spelling(&identifier),
        "invalid emitted LLVM identifier {identifier:?} from {name:?}"
    );
    identifier
}

fn valid_global_spelling(name: &str) -> bool {
    let Some(name) = name.strip_prefix('@') else {
        return false;
    };
    let bare = |c: u8| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'$' | b'.' | b'_');
    if let Some(quoted) = name
        .strip_prefix('"')
        .and_then(|name| name.strip_suffix('"'))
    {
        let mut bytes = quoted.bytes();
        while let Some(byte) = bytes.next() {
            if byte == b'\\' {
                if !bytes.next().is_some_and(|b| b.is_ascii_hexdigit())
                    || !bytes.next().is_some_and(|b| b.is_ascii_hexdigit())
                {
                    return false;
                }
            } else if !bare(byte) {
                return false;
            }
        }
        true
    } else {
        !name.is_empty()
            && !name.starts_with(|c: char| c.is_ascii_digit())
            && name.bytes().all(bare)
    }
}

fn global_spelling(name: &str) -> String {
    let bare = |b: u8| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'$' | b'.' | b'_');
    if name.bytes().all(bare) && !name.starts_with(|c: char| c.is_ascii_digit()) && !name.is_empty()
    {
        return format!("@{name}");
    }
    let mut quoted = String::from("@\"");
    for byte in name.bytes() {
        if bare(byte) {
            quoted.push(char::from(byte));
        } else {
            let _ = write!(quoted, "\\{byte:02X}");
        }
    }
    quoted.push('"');
    quoted
}

/// The loop nests whose array accesses emission indexes from the element block's end.
#[must_use]
pub fn end_relative_loop_count(program: &Program, func: &Func) -> usize {
    nested_indices::Plan::new(func, program.array_views.of(func)).count()
}

#[expect(clippy::too_many_lines, reason = "over 100 lines once formatted")]
fn function(
    program: &Emission<'_>,
    func: &Func,
    platform: Platform,
    templates: bool,
    enters: bool,
    pool: &LiteralPool,
) -> Result<(String, bool), Diagnostic> {
    let physical = entry_parameters::physical(program, func);
    let func = physical.as_ref();
    let nested = if program.census.is_none() {
        nested_indices::Plan::new(func, program.array_views.of(func))
    } else {
        nested_indices::Plan::default()
    };
    let rebased = nested.rewrite(func);
    let func = rebased.as_ref();
    let mut out = String::new();
    let literal_data = if program.census.is_none() {
        nts_core::hir::literal_data::Plans::native(program.source, func)
    } else {
        nts_core::hir::literal_data::Plans::default()
    };
    for plan in &literal_data.sites {
        literal_data::builder(&mut out, program, func, platform, plan)?;
    }
    for plan in &literal_data.trees {
        literal_data::tree(&mut out, program, func, pool, plan)?;
    }
    let mut returns = return_ty_of(&func.return_type, func)?.to_owned();
    let mut params = Vec::new();
    // An erased parameter arrives as two scalars and is put back together at
    // the top of the entry block, which is what clang does for the same C.
    let mut prologue: Vec<String> = Vec::new();
    // Every slot the function's lowering asks for, entered here and left at
    // each return.
    let mut frame = frames::Frame::new(Site::function(func), platform, program.census.is_some());
    let optional_signature = optional::signature(func, platform, &mut frame)?;
    let uses_optional_abi = optional_signature.is_some();
    let optional_return = optional_signature.as_ref().and_then(|s| s.result.clone());
    if let Some(signature) = optional_signature {
        returns = signature.returns;
        params = signature.parameters;
        prologue = signature.prologue;
    } else {
        for (at, param) in func.params.iter().enumerate() {
            let ty = ty_of(&param.ty, func)?;
            // A parameter's *value* is whichever op is `Param(at)`, which is how
            // the rest of the function names it.
            let value = func
                .values
                .iter()
                .position(|op| matches!(op.kind, OpKind::Param(slot) if slot as usize == at))
                .map_or_else(
                    || format!("%unused{at}"),
                    |index| name(ValueId(u32::try_from(index).unwrap_or(0))),
                );
            if param.ty == HirType::Erased {
                params.push(format!("i32 {value}.tag"));
                params.push(format!("i64 {value}.bits"));
                prologue.push(format!(
                    "{value}.half = insertvalue {ERASED_TYPE} undef, i32 {value}.tag, 0"
                ));
                prologue.push(format!(
                    "{value} = insertvalue {ERASED_TYPE} {value}.half, i64 {value}.bits, 1"
                ));
            } else {
                params.push(format!("{ty} {}{value}", platform.extension(&param.ty)));
            }
        }
    }
    optional::scratch(func, platform, &mut frame, &mut prologue)?;
    let cold_copies = ColdCopies::new(func);
    for slot in frames::prologue(program, func, &cold_copies) {
        prologue.extend(frame.hold(slot)?);
    }
    native::stack_arguments(func, platform, &mut frame, &mut prologue)?;
    objc::super_storage(func, &mut frame, &mut prologue)?;
    for slot in frames::native_storage(program, func, platform) {
        prologue.extend(frame.hold(slot)?);
    }
    // Win64's scratch goes here once the body has said which of it is used.
    let scratch_at = prologue.len();
    if program.census.is_some() {
        prologue.push(format!(
            "%census.scope = {}",
            census_scope(func, platform, "0")?
        ));
    }
    let public = program.source_symbols.is_public(&func.name);
    if !uses_optional_abi {
        indirect::unexportable(func, platform, public)
            .map_or(Ok(()), |why| Err(refuse(func, why)))?;
    }
    let (linkage, defined, entry) = definition(program, func, platform);
    // A library's export is a host's entry: the host can call it before any
    // constructor of the library or the runtime has run, on any thread.
    let host_entry = (enters && public).then(product_entry);
    // And a host can hand it a string another library's runtime made, which
    // it makes its own runtime's (`Product::adopted`).
    let adopted = program.product.adopted(func, public);
    let entered = host_entry
        .as_ref()
        .map_or_else(|| label(BlockId(0)), |_| HOST_ENTERED.to_owned());
    let (adoption, adopted_at) = adopt(func, platform, &adopted, &mut params, entered)?;
    let source = program.source_symbols.function(&func.name);
    concat::emit_wrappers(
        &mut out,
        func,
        program.source.string_limit,
        &source,
        platform,
        &cold_copies,
        program.census.is_some(),
    )?;
    // A function `cold_regions` made of throw-only blocks stays out of its
    // caller, whose machine code is then the hot code alone.
    let cold = if program.outlined.contains_key(&func.name) {
        " cold noinline"
    } else {
        ""
    };
    // `nounwind` on everything this compiler defines, for the reason above: the
    // language has no exceptions, so no frame here can be unwound through.
    //
    // Deliberately *not* `willreturn` or `mustprogress`. C guarantees forward
    // progress and JavaScript does not -- `while (true) {}` is a program the
    // checker accepts and this compiler compiles, and telling LLVM otherwise
    // would licence it to delete the loop.
    let _ = writeln!(
        out,
        "define {linkage}{}{returns} {defined}({}) nounwind{cold} {{",
        platform.extension(&func.return_type),
        params.join(", ")
    );

    // **Render every block's operations before writing any `phi`.**
    //
    // A `phi`'s incoming label has to be the block the edge actually leaves
    // from, and that is not always the block's own label: a guarded cell read
    // opens `<v>.no` and `<v>.ok` inline, so the terminator after one sits in
    // `<v>.ok` while `label(id)` still names the block. LLVM rejects the
    // module outright -- `PHI node entries do not match predecessors` -- so it
    // is a hard failure rather than a wrong answer, but it is reachable today
    // by a closure that reads a forward-captured `const` inside a `?:`, and
    // `tests/programs/a-guarded-cell-read-in-a-branch` is that program.
    //
    // Rendering first is what makes the answer available: a successor may be
    // emitted before its predecessor (any back edge), so the exit label cannot
    // be discovered while writing in order.
    let small_fixed_arrays = small_fixed_arrays(func);
    let mut rendered = Vec::with_capacity(func.blocks.len());
    let views = program.string_views.of(func);
    for (index, (block, &cold)) in func.blocks.iter().zip(&cold_copies.blocks).enumerate() {
        let mut lines = Vec::new();
        let mut suspension_slots = Vec::new();
        for &value in &block.ops {
            if literal_data.omitted(value) {
                continue;
            }
            if let Some(tree) = literal_data.tree(value) {
                let call = literal_data::construct(program, func, platform, tree)?;
                lines.push(format!("{} = {call}", name(value)));
                continue;
            }
            if literal_data.root(value).is_some() {
                let callee = DirectCallee::global(
                    Site::function(func),
                    platform,
                    literal_data::symbol(program, func, value),
                )?;
                let call = runtime_call::direct("ptr", &callee, "");
                lines.push(format!("{} = {call}", name(value)));
                continue;
            }
            let line = if let Some(line) = nested.operation(func, value) {
                line?
            } else {
                match &func.value(value).kind {
                    OpKind::StringFragment { .. } if cold_copies.moved(value) => continue,
                    OpKind::ConcatParts(parts) if cold => concat::cold_call(
                        Site::function(func),
                        platform,
                        &source,
                        value,
                        parts,
                        &cold_copies,
                    )?,
                    _ => operation(
                        program,
                        &small_fixed_arrays,
                        func,
                        value,
                        platform,
                        templates,
                        pool,
                    )?,
                }
            };
            if !line.is_empty() {
                let sites = program
                    .census
                    .map_or(0, |census| census.operation(func, value).packed());
                if sites != 0 {
                    lines.push(census_scope(func, platform, &sites.to_string())?);
                }
                if matches!(func.value(value).kind, OpKind::Suspend { .. }) {
                    let slot = frames::Slot::task(value, program.census.is_some());
                    slot.declare(func, platform, &mut lines)?;
                    suspension_slots.push(slot);
                }
                lines.push(line);
                if sites != 0 {
                    lines.push(census_scope(func, platform, "0")?);
                }
            }
        }
        if let Some(views) = views {
            for &at in views.at_end(BlockId(u32::try_from(index).unwrap_or(u32::MAX))) {
                lines.push(load_units(program, func, views, at));
            }
        }
        if let Some(views) = program.array_views.of(func) {
            for &at in views.at_end(BlockId(u32::try_from(index).unwrap_or(u32::MAX))) {
                lines.push(load_storage(
                    program,
                    &small_fixed_arrays,
                    func,
                    &views.views[at],
                    at,
                    platform,
                )?);
            }
        }
        if let Some(line) =
            nested.loop_end(func, BlockId(u32::try_from(index).unwrap_or(u32::MAX)))?
        {
            lines.push(line);
        }
        if program.census.is_some()
            && !suspension_slots.is_empty()
            && !matches!(block.terminator, Terminator::Return(_))
        {
            return Err(refuse(
                func,
                "a suspension task must leave its frame at a return",
            ));
        }
        rendered.push((lines, suspension_slots));
    }
    let exits: Vec<String> = func
        .blocks
        .iter()
        .enumerate()
        .map(|(index, _)| {
            let id = BlockId(u32::try_from(index).unwrap_or(0));
            rendered[index]
                .0
                .iter()
                .flat_map(|line| line.split('\n'))
                .filter_map(|line| {
                    let line = line.trim();
                    line.strip_suffix(':').filter(|name| {
                        !name.is_empty()
                            && name
                                .chars()
                                .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '_')
                    })
                })
                .next_back()
                .map_or_else(
                    // The entry block's own operations follow the host entry
                    // and the adoption, in whose last label they are.
                    || {
                        if index == 0 {
                            adopted_at.clone()
                        } else {
                            label(id)
                        }
                    },
                    str::to_owned,
                )
        })
        .collect();

    // What each block writes after its operations, rendered before any of
    // it is written, so the prologue can see the whole body first. A refusal
    // is reported where the block is written, in the order it always was.
    let tails: Vec<_> = func
        .blocks
        .iter()
        .enumerate()
        .map(|(index, block)| {
            let id = BlockId(u32::try_from(index).unwrap_or(0));
            let mut before = if matches!(block.terminator, Terminator::Return(_)) {
                release_adopted(func, platform, &adopted, id)?
            } else {
                Vec::new()
            };
            let last = match optional::returned(
                func,
                &block.terminator,
                id,
                optional_return.as_ref(),
                &mut before,
            )? {
                Some(returned) => returned,
                None => terminator(func, &block.terminator)?,
            };
            Ok((before, last))
        })
        .collect();
    // Win64's scratch, only where the body calls through it: the census
    // counts what the function holds.
    let body = rendered
        .iter()
        .flat_map(|(lines, _)| lines)
        .chain(host_entry.iter().flatten())
        .chain(&adoption)
        .chain(
            tails
                .iter()
                .flatten()
                .flat_map(|(before, last): &(Vec<String>, String)| before.iter().chain([last])),
        );
    let scratch = indirect::scratch(platform, &mut frame, &body)?;
    prologue.splice(scratch_at..scratch_at, scratch);
    let left = frame.leave()?;

    for (index, block) in func.blocks.iter().enumerate() {
        let id = BlockId(u32::try_from(index).unwrap_or(0));
        let _ = writeln!(out, "{}:", label(id));
        if index == 0 {
            for line in &prologue {
                let _ = writeln!(out, "  {line}");
            }
            if let Some(lines) = &host_entry {
                for line in lines {
                    if line.ends_with(':') {
                        let _ = writeln!(out, "{line}");
                    } else {
                        let _ = writeln!(out, "  {line}");
                    }
                }
            }
            for line in &adoption {
                if line.ends_with(':') {
                    let _ = writeln!(out, "{line}");
                } else {
                    let _ = writeln!(out, "  {line}");
                }
            }
        }
        // Block parameters become `phi`, one incoming per predecessor edge.
        for (slot, param) in block.params.iter().enumerate() {
            let ty = ty_of(&func.values[param.0 as usize].ty, func)?;
            let incoming = incoming_for(func, id, slot, &exits);
            if incoming.is_empty() {
                return Err(refuse(
                    func,
                    &format!("a block parameter no edge supplies, in {}", label(id)),
                ));
            }
            let _ = writeln!(out, "  {} = phi {ty} {}", name(*param), incoming.join(", "));
        }
        let (lines, suspension_slots) = &rendered[index];
        for line in lines {
            let _ = writeln!(out, "  {line}");
        }
        let (before, last) = tails[index].as_ref().map_err(Clone::clone)?;
        for line in before {
            if line.ends_with(':') {
                let _ = writeln!(out, "{line}");
            } else {
                let _ = writeln!(out, "  {line}");
            }
        }
        // Keep the frame live through the return ABI conversion, including
        // its loads from the coercion slot.
        if program.census.is_some() && matches!(block.terminator, Terminator::Return(_)) {
            for slot in suspension_slots {
                if let Some(line) = slot.release(func, platform)? {
                    let _ = writeln!(out, "  {line}");
                }
            }
            for line in &left {
                let _ = writeln!(out, "  {line}");
            }
            let _ = writeln!(out, "  {}", census_scope(func, platform, "%census.scope")?);
        }
        let _ = writeln!(out, "  {last}");
    }
    let _ = writeln!(out, "}}");
    if entry {
        out.push_str(&c_entry(program, func, &returns, platform)?);
    }
    Ok((out, !literal_data.trees.is_empty()))
}

/// Whether any export of `program` adopts a string parameter
/// (`nts_codegen_common::product::Product::adopted`).
fn adopts(program: &Emission<'_>) -> bool {
    program.native_funcs().any(|func| {
        !program
            .product
            .adopted(func, program.source_symbols.is_public(&func.name))
            .is_empty()
    })
}

/// The label a library's export continues at once its host entry has passed.
const HOST_ENTERED: &str = "host.entered";

/// The entry of an export that adopts its string parameters
/// (`nts_codegen_common::product::Product::adopted`): each arrives as
/// `<value>.host`, and the value the body names is the runtime's copy
/// (`<value>.adopted`) when the runtime made one, the host's string when it
/// is already the runtime's own. Renames each in `params`.
///
/// The C header's inline `nts_string_adopt`, spelled here: a null test and
/// the descriptor against the runtime's two string descriptors, expected to
/// match, so that the export's own string takes no call. Only another
/// runtime's string calls the cold copy
/// (`nts_codegen_common::product::ADOPT_FOREIGN`). Starts in block `entered`
/// and answers the lines and the label the entry block goes on in.
fn adopt(
    func: &Func,
    platform: Platform,
    adopted: &[ValueId],
    params: &mut [String],
    entered: String,
) -> Result<(Vec<String>, String), Diagnostic> {
    let mut lines = Vec::new();
    let mut from = entered;
    for &value in adopted {
        let value = name(value);
        let bare = &value[1..];
        let host = format!("{value}.host");
        let param = params
            .iter_mut()
            .find(|param| **param == format!("ptr {value}"))
            .ok_or_else(|| {
                refuse(
                    func,
                    "an export's string parameter is not passed as a pointer",
                )
            })?;
        *param = format!("ptr {host}");
        let copy = runtime_call::call(
            Site::function(func),
            platform,
            nts_codegen_common::product::ADOPT_FOREIGN,
            &[Operand::new("ptr", host.as_str())],
        )?;
        lines.extend([
            format!("{value}.null = icmp eq ptr {host}, null"),
            format!("br i1 {value}.null, label %{bare}.own, label %{bare}.test"),
            format!("{bare}.test:"),
            format!("{value}.descriptor = load ptr, ptr {host}, align 8"),
            format!("{value}.narrow = icmp eq ptr {value}.descriptor, @nts_desc_string1"),
            format!("{value}.wide = icmp eq ptr {value}.descriptor, @nts_desc_string2"),
            format!("{value}.mine = or i1 {value}.narrow, {value}.wide"),
            format!("{value}.expected = call i1 @llvm.expect.i1(i1 {value}.mine, i1 true)"),
            format!("br i1 {value}.expected, label %{bare}.own, label %{bare}.foreign"),
            format!("{bare}.foreign:"),
            format!("{value}.copy = {copy}"),
            format!("br label %{bare}.own"),
            format!("{bare}.own:"),
            format!(
                "{value}.adopted = phi ptr [ null, %{from} ], [ null, %{bare}.test ], \
                 [ {value}.copy, %{bare}.foreign ]"
            ),
            format!(
                "{value} = phi ptr [ {host}, %{from} ], [ {host}, %{bare}.test ], \
                 [ {value}.copy, %{bare}.foreign ]"
            ),
        ]);
        from = format!("{bare}.own");
    }
    Ok((lines, from))
}

/// Before a return of an export: the release of each copy it adopted
/// ([`adopt`]), past a branch for the string that was already its own. A
/// throw leaves through a return too, with the throw pending.
fn release_adopted(
    func: &Func,
    platform: Platform,
    adopted: &[ValueId],
    block: BlockId,
) -> Result<Vec<String>, Diagnostic> {
    let mut lines = Vec::new();
    for &value in adopted {
        let value = name(value);
        let label = format!("{}.release.{}", &value[1..], block.0);
        let release = runtime_call::call(
            Site::function(func),
            platform,
            "nts_release",
            &[Operand::new("ptr", format!("{value}.adopted"))],
        )?;
        lines.push(format!(
            "%{label}.copied = icmp ne ptr {value}.adopted, null"
        ));
        lines.push(format!(
            "%{label}.expected = call i1 @llvm.expect.i1(i1 %{label}.copied, i1 false)"
        ));
        lines.push(format!(
            "br i1 %{label}.expected, label %{label}, label %{label}.done"
        ));
        lines.push(format!("{label}:"));
        lines.push(release);
        lines.push(format!("br label %{label}.done"));
        lines.push(format!("{label}.done:"));
    }
    Ok(lines)
}

/// A library's export enters through its product's entry: an acquire load of
/// the runtime's product state (`nts_codegen_common::product::STATE`), a
/// branch expected ready, and the product's start when it is not, whose runtime
/// call establishes the key and the literal table once, however many threads
/// enter at once. The acquire pairs with the runtime's release store, so a
/// thread that finds it ready reads that whole state. After the entry block's allocas,
/// which stay where LLVM promotes them; [`HOST_ENTERED`] is where the block's
/// operations go on. The C backend's `__nts_product_entry`.
fn product_entry() -> Vec<String> {
    let state = nts_codegen_common::product::STATE;
    let ready = nts_codegen_common::product::READY;
    // The product's start (`nts_codegen_common::product::START`) by its
    // name, which the call audit reads as the module's own callee rather than
    // an unchecked runtime helper.
    vec![
        format!("%host.state = load atomic i8, ptr @{state} acquire, align 1"),
        format!("%host.ready = icmp eq i8 %host.state, {ready}"),
        "%host.expected = call i1 @llvm.expect.i1(i1 %host.ready, i1 true)".to_owned(),
        format!("br i1 %host.expected, label %{HOST_ENTERED}, label %host.start"),
        "host.start:".to_owned(),
        "call void @__nts_product_start()".to_owned(),
        format!("br label %{HOST_ENTERED}"),
        format!("{HOST_ENTERED}:"),
    ]
}

fn census_scope(func: &Func, platform: Platform, value: &str) -> Result<String, Diagnostic> {
    runtime_call::call(
        Site::function(func),
        platform,
        "nts_census_site",
        &[Operand::new("i64", value)],
    )
}

/// The entry C calls an exported function through where C passes one of its
/// values otherwise than the body takes it (`indirect::behind_entry`), as
/// clang defines the same C function. Under Win64 each sixteen-byte argument
/// is a pointer to C's copy, loaded and split as the body takes it; an
/// erased result is written through the hidden pointer C passes first, and
/// an `i128` returned in XMM0 as `<2 x i64>`. On arm64 an erased value is
/// `[2 x i64]` both ways, the tag in the low half of the first word.
/// Everything else passes through as it is.
fn c_entry(
    program: &Emission<'_>,
    func: &Func,
    returns: &str,
    platform: Platform,
) -> Result<String, Diagnostic> {
    let win64 = indirect::applies(platform);
    let exported = program.source_function(&func.name);
    let body = DirectCallee::global(
        Site::function(func),
        platform,
        indirect::body_symbol(&exported),
    )?;
    let mut params = Vec::new();
    let mut lines = Vec::new();
    let mut arguments = Vec::new();
    if win64 && func.return_type == HirType::Erased {
        params.push(format!("ptr sret({ERASED_TYPE}) align 8 %result"));
    }
    for (at, param) in func.params.iter().enumerate() {
        match &param.ty {
            HirType::Erased if !win64 => {
                params.push(format!("[2 x i64] %a{at}"));
                lines.push(format!("%a{at}.lo = extractvalue [2 x i64] %a{at}, 0"));
                lines.push(format!("%a{at}.tag = trunc i64 %a{at}.lo to i32"));
                lines.push(format!("%a{at}.bits = extractvalue [2 x i64] %a{at}, 1"));
                arguments.push(format!("i32 %a{at}.tag"));
                arguments.push(format!("i64 %a{at}.bits"));
            }
            HirType::Erased => {
                params.push(format!("ptr %a{at}"));
                lines.push(format!(
                    "%a{at}.v = load {ERASED_TYPE}, ptr %a{at}, align 8"
                ));
                lines.push(format!(
                    "%a{at}.tag = extractvalue {ERASED_TYPE} %a{at}.v, 0"
                ));
                lines.push(format!(
                    "%a{at}.bits = extractvalue {ERASED_TYPE} %a{at}.v, 1"
                ));
                arguments.push(format!("i32 %a{at}.tag"));
                arguments.push(format!("i64 %a{at}.bits"));
            }
            HirType::BigInt if win64 => {
                params.push(format!("ptr %a{at}"));
                lines.push(format!("%a{at}.v = load i128, ptr %a{at}, align 16"));
                arguments.push(format!("i128 %a{at}.v"));
            }
            ty => {
                let spelled = format!("{} {}%a{at}", ty_of(ty, func)?, platform.extension(ty));
                params.push(spelled.clone());
                arguments.push(spelled);
            }
        }
    }
    let arguments = arguments.join(", ");
    let call = |returns: &str| runtime_call::direct(returns, &body, &arguments);
    let (result, finish) = match &func.return_type {
        HirType::Erased if !win64 => (
            "[2 x i64]".to_owned(),
            vec![
                format!("%r = {}", call(ERASED_TYPE)),
                format!("%r.tag = extractvalue {ERASED_TYPE} %r, 0"),
                format!("%r.bits = extractvalue {ERASED_TYPE} %r, 1"),
                "%r.lo = zext i32 %r.tag to i64".to_owned(),
                "%r.1 = insertvalue [2 x i64] undef, i64 %r.lo, 0".to_owned(),
                "%r.2 = insertvalue [2 x i64] %r.1, i64 %r.bits, 1".to_owned(),
                "ret [2 x i64] %r.2".to_owned(),
            ],
        ),
        HirType::Erased => (
            "void".to_owned(),
            vec![
                format!("%r = {}", call(ERASED_TYPE)),
                format!("store {ERASED_TYPE} %r, ptr %result, align 8"),
                "ret void".to_owned(),
            ],
        ),
        HirType::BigInt if win64 => (
            "<2 x i64>".to_owned(),
            vec![
                format!("%r = {}", call("i128")),
                "%r.v = bitcast i128 %r to <2 x i64>".to_owned(),
                "ret <2 x i64> %r.v".to_owned(),
            ],
        ),
        _ if returns == "void" => ("void".to_owned(), vec![call("void"), "ret void".to_owned()]),
        other => (
            format!("{}{returns}", platform.extension(other)),
            vec![
                format!("%r = {}", call(returns)),
                format!("ret {returns} %r"),
            ],
        ),
    };
    let mut out = format!(
        "define {result} {exported}({}) nounwind {{\nentry:\n",
        params.join(", ")
    );
    for line in lines.iter().chain(&finish) {
        let _ = writeln!(out, "  {line}");
    }
    let _ = writeln!(out, "}}");
    Ok(out)
}

/// The name an edge supplies for one block parameter, and the conversion it
/// needs to get there.
///
/// The verifier's `compatible` treats **any scalar as compatible with any
/// other**: an `i32` may flow along an edge into an `f64` block parameter. That
/// is sound for the C backend, which writes `v7 = v0;` and lets C convert, and
/// it is not sound here -- a `phi double` taking an `i32` is not a module.
///
/// So the conversion is written out, in the *predecessor*, because that is
/// where a phi's incoming value has to be available. It is the same thing C was
/// doing silently, and the IR being under-specified about it is a real finding:
/// nothing but a second backend could have noticed, because the first one's
/// language happened to fill the gap.
/// The value an edge supplies to a block parameter.
///
/// Just the name. It used to convert: `verify::compatible` called any scalar
/// compatible with any other, so specialization could send an `i32` along an
/// edge into an `f64` block parameter, and a `phi double` taking an `i32` is
/// not a module. The C backend wrote `v7 = v0;` and let C convert.
///
/// `verify` requires them to agree now and `specialize::reconcile_edges` makes
/// them, in the predecessor, which is where the conversion had to go anyway.
fn edge_value(value: ValueId) -> String {
    name(value)
}

/// Every predecessor's contribution to one block parameter, as a phi's
/// incoming list.
///
/// A block parameter is a phi read from the other side: the parameter says what
/// it holds and each predecessor says what it sends, and this collects the
/// second into the first.
fn incoming_for(func: &Func, target: BlockId, slot: usize, exits: &[String]) -> Vec<String> {
    let mut pairs = Vec::new();
    for (index, block) in func.blocks.iter().enumerate() {
        // `exits[index]`, not `label(from)`: the label the edge actually
        // leaves from, which a guarded cell read moves off the block's own.
        let from = exits
            .get(index)
            .cloned()
            .unwrap_or_else(|| label(BlockId(u32::try_from(index).unwrap_or(0))));
        let mut add = |to: BlockId, args: &[ValueId]| {
            if to == target
                && let Some(value) = args.get(slot)
            {
                pairs.push(format!("[ {}, %{} ]", edge_value(*value), from));
            }
        };
        match &block.terminator {
            Terminator::Jump { target: to, args } => add(*to, args),
            Terminator::Branch {
                then_target,
                then_args,
                else_target,
                else_args,
                ..
            } => {
                add(*then_target, then_args);
                add(*else_target, else_args);
            }
            _ => {}
        }
    }
    pairs
}

fn terminator(func: &Func, term: &Terminator) -> Result<String, Diagnostic> {
    Ok(match term {
        Terminator::Return(Some(value)) => {
            let ty = ty_of(&func.values[value.0 as usize].ty, func)?;
            format!("ret {ty} {}", name(*value))
        }
        Terminator::Return(None) => "ret void".to_owned(),
        Terminator::Jump { target, .. } => format!("br label %{}", label(*target)),
        Terminator::Branch {
            cond,
            then_target,
            else_target,
            ..
        } => format!(
            "br i1 {}, label %{}, label %{}",
            name(*cond),
            label(*then_target),
            label(*else_target)
        ),
        // A claim the compiler is making, and LLVM has the same word for it.
        Terminator::Unreachable => "unreachable".to_owned(),
        // Not a claim, an absence -- and the C backend's note explains what
        // rendering it as a licence cost once. Refused rather than rendered.
        Terminator::FellThrough => {
            return Err(refuse(
                func,
                "a block that falls out of the end of a function",
            ));
        }
    })
}

/// Where a field sits, and what it holds.
///
/// The offset comes from the layout engine and the *type* from the operation
/// rather than from the layout: a field whose own type has no layout is a
/// pointer here exactly as it is in the C backend, and the operation says so.
fn field_at(
    program: &Program,
    func: &Func,
    object: ValueId,
    field: u32,
    ty: &HirType,
) -> Result<(u32, &'static str), Diagnostic> {
    let HirType::Managed(nts_core::hir::ManagedType::Object(id)) =
        &func.values[object.0 as usize].ty
    else {
        return Err(refuse(func, "a field of something that is not an object"));
    };
    let layout = program
        .layouts
        .iter()
        .find(|layout| layout.types.contains(id))
        .ok_or_else(|| refuse(func, "a field of a type with no layout"))?;
    let placed = nts_core::hir::layout::place(&layout.fields)
        .ok_or_else(|| refuse(func, "an object whose fields cannot be placed"))?;
    let offset = *placed
        .offsets
        .get(field as usize)
        .ok_or_else(|| refuse(func, "a field index outside its layout"))?;
    Ok((offset, ty_of(ty, func)?))
}

fn dispatch_constant(
    program: &Program,
    slot: u32,
    location: nts_diagnostics::Location,
    out: &str,
) -> Result<String, Diagnostic> {
    Ok(format!(
        "{out} = fsub double {}, 0.0",
        float_literal(f64::from(native_column(program, slot, location)?))
    ))
}

#[expect(
    clippy::too_many_lines,
    reason = "the complete operation dispatch retains its refusal context"
)]
fn operation(
    program: &Emission<'_>,
    small_fixed_arrays: &[bool],
    func: &Func,
    value: ValueId,
    platform: Platform,
    templates: bool,
    pool: &LiteralPool,
) -> Result<String, Diagnostic> {
    let op = &func.values[value.0 as usize];
    let out = name(value);
    Ok(match &op.kind {
        OpKind::StringFragment { input, format } => concat::fragment(
            func,
            &out,
            &name(*input),
            &func.value(*input).ty,
            *format,
            platform,
        )?,
        OpKind::ConcatParts(parts) => concat::copy(
            func,
            program.source.string_limit,
            value,
            &out,
            parts,
            program.string_views.of(func),
            platform,
        )?,
        OpKind::Optional { .. } | OpKind::OptionalDefined(_) | OpKind::OptionalPayload(_) => {
            optional::operation(func, value)?
        }
        OpKind::ConstUndefined if matches!(op.ty, HirType::PossiblyUndefined(_)) => {
            optional::operation(func, value)?
        }
        // Already named by the signature.
        OpKind::Param(_) | OpKind::BlockParam(_) => String::new(),
        OpKind::ConstFloat(number) => {
            // LLVM reads a float literal as a C double, and prints one back
            // exactly when it is written in full. A value that is not
            // representable is written as its bits so nothing is lost in the
            // spelling.
            //
            // `x - 0.0` rather than `0.0 + x`, and the difference is one value:
            // `0.0 + -0.0` is `+0.0`, because a sum of opposite signs that is
            // exactly zero is positive under round-to-nearest. Subtraction has
            // no such case -- `-0.0 - 0.0` is `-0.0 + -0.0`, like signs, so the
            // sign survives -- and `x - 0.0` is exact for every other double
            // too. Nothing produces a `-0` literal today, since `-0` lowers as
            // a negation of zero; this is so that a constant-folding pass in
            // the middle end cannot quietly turn `1 / -0` from `-Infinity` into
            // `Infinity` later.
            //
            // An instruction at all is a wart: a constant has no SSA name in
            // LLVM and should be substituted at its uses, which needs `name` to
            // tell a definition from a use and it currently cannot. The
            // optimizer folds this away at -O1, so it costs spelling rather
            // than speed.
            let (ty, number) = if op.ty == (HirType::Float { bits: 32 }) {
                // LLVM spells a hexadecimal float as the double encoding of
                // the already rounded float value.
                #[expect(
                    clippy::cast_possible_truncation,
                    reason = "an IEEE binary32 constant rounds to binary32"
                )]
                let rounded = *number as f32;
                ("float", f64::from(rounded))
            } else {
                ("double", *number)
            };
            format!("{out} = fsub {ty} {}, 0.0", float_literal(number))
        }
        OpKind::DispatchSlot(slot) => dispatch_constant(program, *slot, op.origin.location, &out)?,
        // The cached, required lookup a class send makes (`objc::module`).
        OpKind::ObjcClass { name, .. } => format!(
            "{out} = {}",
            runtime_call::external(
                Site::function(func),
                platform,
                &nts_codegen_common::objc::class_symbol(name),
                "ptr",
                &[]
            )?
        ),
        OpKind::ObjcSelector { name } => format!(
            "{out} = {}",
            runtime_call::external(
                Site::function(func),
                platform,
                &nts_codegen_common::objc::selector_symbol(name),
                "ptr",
                &[]
            )?
        ),
        // The size is this target's, so it is resolved here and not in HIR,
        // and spelled as the constant it is.
        OpKind::NativeSizeOf(storage) => {
            let shape = nts_core::hir::layout::native_shape(storage, platform.abi)
                .ok_or_else(|| refuse(func, "sizeof needs a complete native layout"))?;
            format!(
                "{out} = fsub double {}, 0.0",
                float_literal(f64::from(shape.size))
            )
        }
        OpKind::ConstInt(number) => format!("{out} = add {} 0, {number}", ty_of(&op.ty, func)?),
        OpKind::ConstHandle(bits) => format!("{out} = inttoptr i64 {bits} to ptr"),
        // The address of the static storage, which is what a string value is.
        OpKind::ConstString(text) => string_literal_address(pool, text, &out),
        OpKind::KeyIndex { key, names } => {
            key_names::lookup(func, platform, pool, (*key, names), &out)?
        }
        OpKind::RegExpMatcher(matcher) => {
            let id = program.regexps.index(matcher);
            format!("{out} = getelementptr i8, ptr @__nts_regexp_{id}, i64 0")
        }
        OpKind::ConstTemplate { site, .. } => {
            pool.template(*site);
            format!("{out} = getelementptr i8, ptr @__nts_template_{site}, i64 0")
        }
        OpKind::ConstBool(flag) => format!("{out} = add i1 0, {}", u8::from(*flag)),
        OpKind::Erase { .. } | OpKind::Unerase { .. } | OpKind::TagOf { .. } => {
            return tagging(program, func, value, &out, platform, templates);
        }
        // See `instance_of`, which is where the reasoning is.
        OpKind::InstanceOf {
            value: operand,
            classes,
            ..
        } => {
            return instance_of(func, program, &out, *operand, classes, platform);
        }
        OpKind::ViewOfClass { view, class } => {
            view_of_class(platform, program, func, *view, *class)?
        }
        // A string-building operation's refusal test (`hir::string_limit`)
        // asks its result's length, not its address: the refused string is
        // the one string longer than the limit. The C backend says why the
        // address costs more.
        OpKind::Binary { .. }
            if let Some(built) = nts_core::hir::string_limit::refused(func, op) =>
        {
            let offset = nts_core::hir::layout::LENGTH_OFFSET;
            [
                format!(
                    "{out}.at = getelementptr i8, ptr {}, i64 {offset}",
                    name(built)
                ),
                format!("{out}.length = load i32, ptr {out}.at{}", tbaa("i32")),
                format!(
                    "{out} = icmp ugt i32 {out}.length, {}",
                    program.source.string_limit.units()
                ),
            ]
            .join("\n  ")
        }
        // Before the general binary arm, because it *is* a binary and the
        // general one would match it first -- and an `icmp` on a sixteen-byte
        // aggregate is not an instruction.
        // Either side, not just the left one. `3 === x` is the same question as
        // `x === 3` and reaches here written either way round; guarding on the
        // left alone sent the mirrored spelling to `arithmetic`, which compared
        // an aggregate with `fcmp`.
        OpKind::Binary {
            op: BinOp::Eq | BinOp::Ne,
            lhs,
            rhs,
        } if func.values[lhs.0 as usize].ty == HirType::Erased
            || func.values[rhs.0 as usize].ty == HirType::Erased =>
        {
            return tagging(program, func, value, &out, platform, templates);
        }
        // And before it again, for the same reason one step over: two strings
        // are equal when their *contents* are, and `icmp eq` compares the
        // pointers they arrive in.
        //
        // This was a wrong answer rather than a missing one, and it had been
        // there as long as the backend. `ext.charAt(0) === "."` is `false`
        // however the string reads, because `charAt` allocates and the literal
        // did not -- so every `s[i] === c` and every `s.charAt(i) === c` was
        // false. Nothing caught it because the examples compared literals
        // against literals, where two equal strings genuinely are one pointer
        // and the test accidentally agrees.
        //
        // The C backend has had `nts_string_eq` here since it had strings; this
        // is the second half of that rule, arriving late.
        // Both string rules share one precondition, so they are one arm and
        // one helper: a managed operand, and neither side the absent
        // reference. Splitting them was what pushed `operation` over its line
        // limit, and the guard was written twice to do it.
        OpKind::Binary { op: bin, lhs, rhs } => {
            let fast = match integral_remainder(func, op, &out) {
                Some(code) => Some(code),
                None => string_binary(
                    func,
                    &out,
                    *bin,
                    *lhs,
                    *rhs,
                    platform,
                    program.inline_strings.comparison_mask(func, *lhs, *rhs),
                )?,
            };
            fast.map_or_else(|| arithmetic(func, &out, *bin, *lhs, *rhs, platform), Ok)?
        }
        OpKind::Unary { op: un, operand } => unary(func, &out, value, *un, *operand, platform)?,
        // A representation change specialization decided on. The C backend
        // spells it as a cast; LLVM makes the direction explicit, which is the
        // same instruction and a better record of what was meant.
        //
        // Out-of-range float to integer is undefined in C and poison here --
        // the same hazard by the same argument, and specialization only emits
        // one where the interval analysis proved the value fits. A string
        // view is the string's own `ptr`, read as the view's.
        OpKind::Convert(operand)
        | OpKind::FieldView { value: operand, .. }
        | OpKind::NativeStringView { string: operand } => {
            return representation_change(platform, func, value, *operand, &out);
        }
        OpKind::Call { .. } => return call(program, func, value, &out, platform),
        // A null pointer, which is what an absent reference is: the one spare
        // value a pointer has, and the whole reason `T | null` costs nothing.
        OpKind::ConstNull | OpKind::ConstUndefined
            if matches!(op.ty, HirType::Managed(_) | HirType::NativePointer(_)) =>
        {
            format!("{out} = inttoptr i64 0 to ptr")
        }
        // What a string-building helper answers past the language's limit
        // (`hir::string_limit`): the runtime's immortal refused string.
        OpKind::RefusedString => {
            format!(
                "{out} = getelementptr i8, ptr {}, i64 0",
                concat::refused_string(program.source.string_limit)
            )
        }
        // Where there are *two* absences the value is erased and each has a tag
        // of its own, which is the whole reason that union is not a pointer.
        // The payload is zero rather than undefined: a program that reads it
        // through a wrong narrowing then gets a zero rather than whatever was
        // in the register, which is the same choice `nts_value_of_undefined`
        // makes.
        OpKind::ConstNull | OpKind::ConstUndefined if op.ty == HirType::Erased => {
            let tag = if matches!(op.kind, OpKind::ConstNull) {
                nts_core::hir::tags::NULL
            } else {
                nts_core::hir::tags::UNDEFINED
            };
            format!(
                "{out}.half = insertvalue {ERASED_TYPE} undef, i32 {tag}, 0\n  \
                 {out} = insertvalue {ERASED_TYPE} {out}.half, i64 0, 1"
            )
        }
        // An absence that reached a *scalar* slot, which happens where the
        // lowering proved the receiver present and left the other arm behind:
        // `o?.level` on a fresh object tests it against null, and the branch
        // that would produce the absence is unreachable.
        //
        // Zero rather than NaN, which is what `undefined` coerces to, because
        // the C backend writes `(TYPE)0` here and a value neither backend can
        // observe is the worst possible place for them to disagree. If the
        // invariant ever breaks, the differential against node is what says so
        // -- and it says it about both backends at once rather than reporting a
        // checksum mismatch between them.
        OpKind::ConstNull | OpKind::ConstUndefined => {
            let ty = ty_of(&op.ty, func)?;
            let zero = if matches!(op.ty, HirType::Float { .. }) {
                "0.0"
            } else {
                "0"
            };
            format!(
                "{out} = {} {ty} {zero}, {zero}",
                if matches!(op.ty, HirType::Float { .. }) {
                    "fadd"
                } else {
                    "add"
                }
            )
        }
        _ => return memory_operation(program, small_fixed_arrays, func, value, &out, platform),
    })
}

fn representation_change(
    platform: Platform,
    func: &Func,
    value: ValueId,
    operand: ValueId,
    out: &str,
) -> Result<String, Diagnostic> {
    let op = &func.values[value.0 as usize];
    Ok({
        let from = &func.values[operand.0 as usize].ty;
        let to = &op.ty;
        if matches!(from, HirType::Managed(nts_core::hir::ManagedType::Template))
            && matches!(to, HirType::Managed(nts_core::hir::ManagedType::Array(_)))
        {
            return Ok(format!(
                "{out} = {runtime_0}",
                runtime_0 = runtime_call::call(
                    Site::function(func),
                    platform,
                    "nts_array_writable",
                    &[Operand::new("ptr", name(operand))]
                )?
            ));
        }
        let (from_ty, to_ty) = (ty_of(from, func)?, ty_of(to, func)?);
        // `int32_t` to `uint32_t` is a conversion in C and nothing at all
        // in LLVM: same width, same bits, and signedness is a property of
        // the *operation* here rather than of the type. Falling through to
        // the width comparison produced `zext i32 %v to i32`, which is not
        // an instruction -- two benchmarks failed to assemble on it.
        //
        // There is no no-op cast, so this is the same `add x, 0` the
        // backend already uses to give a constant a name.
        if from_ty == to_ty {
            // `add ptr %v, 0` is not an instruction -- `add` wants an
            // integer. A pointer's no-op is a zero-offset `getelementptr`,
            // which is what a `T *` to `void *` conversion is here: the
            // address does not change, and under opaque pointers the type
            // does not either. C spells the same thing `(void *)p`.
            if matches!(to, HirType::NativePointer(_) | HirType::Managed(_)) {
                format!(
                    "{out} = getelementptr i8, {from_ty} {}, i64 0",
                    name(operand)
                )
            } else if matches!(to, HirType::Int { .. } | HirType::Bool) {
                format!("{out} = add {from_ty} {}, 0", name(operand))
            } else {
                format!(
                    "{out} = select i1 true, {from_ty} {}, {from_ty} poison",
                    name(operand)
                )
            }
        } else if matches!(to, HirType::Bool) && !matches!(from, HirType::Bool) {
            is_not_zero(out, from, from_ty, &name(operand))
        } else {
            let instruction = conversion(from, to, func)?;
            format!(
                "{out} = {instruction} {from_ty} {} to {to_ty}",
                name(operand)
            )
        }
    })
}

/// The two operations that make an object.
///
/// Both need a descriptor, which is the piece of the runtime a backend has to
/// *build* rather than call: it is data the collector reads, so it is emitted
/// here and everything in it comes from the middle end.
///
/// On the heap that is the allocator handed the descriptor; in the frame it is
/// an `alloca` and the header written out, which is what the C backend's
/// `v_frame.header.descriptor = ...` compiles to and one of the reasons escape
/// analysis is worth having.
#[expect(clippy::too_many_lines, reason = "over 100 lines once formatted")]
fn allocation(
    program: &Emission<'_>,
    cycles: &nts_core::hir::Cycles,
    func: &Func,
    value: ValueId,
    out: &str,
    platform: Platform,
) -> Result<String, Diagnostic> {
    let op = &func.values[value.0 as usize];
    let out = out.to_owned();
    Ok(match &op.kind {
        OpKind::ArrayNew {
            length,
            fill,
            region,
        } => {
            let HirType::Managed(nts_core::hir::ManagedType::Array(element)) = &op.ty else {
                return Err(refuse(func, "an array of something with no element type"));
            };
            // Two entry points rather than a flag, so the branch is taken here
            // rather than once per allocation at run time; each with a form
            // that names the cohort region it allocates in.
            let allocate = match (fill.zeroed(), region.is_some()) {
                (true, false) => "@nts_array_new",
                (false, false) => "@nts_array_new_uninitialized",
                (true, true) => "@nts_array_new_in",
                (false, true) => "@nts_array_new_uninitialized_in",
            };
            let descriptor = match fill {
                ArrayFill::Record(layout) => format!("@{}_desc", record_name(*layout)),
                _ => array_descriptor(program, cycles, element),
            };
            let mut before = Vec::new();
            let mut operands: Vec<Operand<'_>> = region
                .iter()
                .map(|region| Operand::new("ptr", name(*region)))
                .collect();
            operands.push(Operand::new("ptr", descriptor));
            let count = helper_operand(
                func,
                &out,
                allocate.trim_start_matches('@'),
                operands.len(),
                *length,
                &mut before,
            )?;
            operands.push(count);
            before.push(format!(
                "{out} = {}",
                runtime_call::call(
                    Site::function(func),
                    platform,
                    allocate.trim_start_matches('@'),
                    &operands
                )?
            ));
            before.join("\n  ")
        }
        // The address of the static instance emitted beside its descriptor.
        // No allocation and no counting: it is immortal and there is nothing
        // in it.
        // A bridge's address is its symbol. `getelementptr i8, ptr @f, i64 0` for
        // the same reason the static closure below uses one: a value needs a
        // name, and there is no no-op cast between two `ptr`s.
        OpKind::NativeBridge {
            closure,
            signature,
            once,
            bridging,
            ..
        } => {
            let layout = closure_layout(program, func, *closure)?;
            let target = layout.closure_call().ok_or_else(|| {
                refuse(
                    func,
                    "a callback bridge whose closure publishes no function",
                )
            })?;
            format!(
                "{out} = getelementptr i8, ptr {}, i64 0",
                global(&nts_codegen_common::symbols::bridge_name(
                    target, signature, *once, bridging
                ))
            )
        }
        OpKind::NativeBlock {
            invoke,
            context,
            signature,
        } => objc::block(&out, *invoke, *context, signature),
        OpKind::DelegateInvoke { signature } => {
            format!(
                "{out} = getelementptr i8, ptr @{}, i64 0",
                nts_codegen_common::com::delegate_invoke_symbol(signature)
            )
        }
        OpKind::ClosureStatic => {
            let HirType::Managed(nts_core::hir::ManagedType::Object(id)) = &op.ty else {
                return Err(refuse(func, "a closure value that is not an object"));
            };
            let layout = program
                .layouts
                .iter()
                .find(|layout| layout.types.contains(id))
                .ok_or_else(|| refuse(func, "a closure value whose type has no layout"))?;
            format!(
                "{out} = getelementptr i8, ptr @{}, i64 0",
                static_closure_name(layout)
            )
        }
        OpKind::CellReady { .. }
        | OpKind::Await { .. }
        | OpKind::Suspend { .. }
        | OpKind::PromiseSubscribe { .. } => {
            return suspension(program, func, value, &out, platform);
        }
        OpKind::ObjectNew { frame, region } => {
            let HirType::Managed(nts_core::hir::ManagedType::Object(id)) = &op.ty else {
                return Err(refuse(
                    func,
                    "an allocation of something that is not an object",
                ));
            };
            let layout = program
                .layouts
                .iter()
                .find(|layout| layout.types.contains(id))
                .ok_or_else(|| refuse(func, "an allocation of a type with no layout"))?;
            let placed = nts_core::hir::layout::place(&layout.fields)
                .ok_or_else(|| refuse(func, "an object whose fields cannot be placed"))?;
            // The class being constructed, not the shape it shares.
            let tag = descriptor_for(program, layout, Some(*id));
            let descriptor = Operand::new("ptr", format!("@nts_desc_{tag}"));
            match region {
                _ if *frame => frame_object(func, layout, &placed, &tag, &out)?,
                Some(region) => format!(
                    "{out} = {}",
                    runtime_call::call(
                        Site::function(func),
                        platform,
                        "nts_object_new_in",
                        &[Operand::new("ptr", name(*region)), descriptor]
                    )?
                ),
                None => format!(
                    "{out} = {}",
                    runtime_call::call(
                        Site::function(func),
                        platform,
                        "nts_object_new",
                        &[descriptor]
                    )?
                ),
            }
        }
        other => {
            return Err(refuse(
                func,
                &format!("the operation {other:?}, which does not allocate"),
            ));
        }
    })
}

/// An object that lives in the frame, made out of storage the entry block owns.
fn frame_object(
    func: &Func,
    layout: &nts_core::hir::Layout,
    placed: &nts_core::hir::layout::Placement,
    tag: &str,
    out: &str,
) -> Result<String, Diagnostic> {
    // The storage is in the entry block -- see `frame_storage` --
    // and this is where it becomes an object: a name for it, the
    // descriptor, `NTS_IMMORTAL` in the count word so the counting
    // pass's release is a no-op on storage that was never
    // allocated. Every field is initialized as `nts_object_new` initializes
    // a heap object, including scalar fields and the meaningful header members.
    // Typed stores let LLVM remove defaults overwritten by constructors without
    // a memset spanning neighboring fields and padding.
    //
    // That last one is not decoration. `nts_object_new` hands back
    // memory that is already zero and the whole compiler is built
    // on it: a store over a zero disconnects nothing, so it needs
    // no release, which is what `own::still_zero` proves and what
    // lets a list be built without counting. An `alloca` is
    // whatever the last frame left there. The first store to a
    // reference field would have released it.
    let mut lines = vec![
        format!("{out} = getelementptr i8, ptr {out}.frame, i64 0"),
        format!("store ptr @nts_desc_{tag}, ptr {out}{}", tbaa("ptr")),
        format!("{out}.rc = getelementptr i8, ptr {out}, i64 8"),
        format!(
            "store i64 {}, ptr {out}.rc{}",
            nts_core::hir::layout::IMMORTAL,
            tbaa("i64")
        ),
        format!("{out}.flags = getelementptr i8, ptr {out}, i64 16"),
        format!("store i32 0, ptr {out}.flags{}", tbaa("i32")),
    ];
    for (at, (field, offset)) in layout.fields.iter().zip(&placed.offsets).enumerate() {
        let slot = format!("{out}.f{at}");
        let ty = ty_of(&field.ty, func)?;
        // Erased values use undefined's zero tag; pointers use null.
        let zero = if ty == "ptr" {
            "null"
        } else {
            "zeroinitializer"
        };
        lines.push(format!(
            "{slot} = getelementptr i8, ptr {out}, i64 {offset}"
        ));
        lines.push(typed_store(ty, zero, &slot, &slot));
    }
    Ok(lines.join("\n  "))
}

#[cfg(test)]
mod frame_tests {
    use super::*;
    use nts_core::hir::{Field, Layout};
    use nts_diagnostics::{Location, SourceId, Span};
    use nts_semantic_schema::Origin;

    #[test]
    fn frame_objects_initialize_scalar_and_boolean_fields() {
        let layout = Layout {
            name: "Cell0".to_owned(),
            types: Vec::new(),
            fields: [
                (
                    "value",
                    HirType::Int {
                        bits: 32,
                        signed: true,
                    },
                ),
                ("ready", HirType::Bool),
            ]
            .into_iter()
            .map(|(name, ty)| Field {
                name: name.to_owned().into(),
                ty,
                written: None,
                declared_by: None,
                readonly: false,
            })
            .collect(),
            methods: std::collections::BTreeMap::new(),
            interfaces: Vec::new(),
            base: None,
        };
        let func = Func {
            name: "read".to_owned(),
            params: Vec::new(),
            return_type: HirType::Void,
            written_return: None,
            result_absent: nts_core::hir::Absent::Impossible,
            validation: None,
            written_return_elements: Vec::new(),
            values: Vec::new(),
            blocks: Vec::new(),
            origin: Origin::source(Location {
                file: SourceId(0),
                span: Span::new(0, 1),
            }),
            exported: false,
            raises: false,
            initializes_receiver: false,
            abstract_declaration: false,
            async_result: None,
            frame: None,
            obligations: Vec::new(),
            exact: nts_core::hir::ExactArithmetic::default(),
        };
        let Some(placed) = nts_core::hir::layout::place(&layout.fields) else {
            panic!("the cell's scalar fields should have a layout");
        };
        let Ok(text) = frame_object(&func, &layout, &placed, "Cell0", "%cell") else {
            panic!("a frame cell should emit without a diagnostic");
        };
        // Both members need defaults even though neither is a counted field.
        assert!(
            text.contains("store i32 zeroinitializer, ptr %cell.f0"),
            "{text}"
        );
        assert!(
            text.contains("store i1 zeroinitializer, ptr %cell.f1"),
            "{text}"
        );
    }
}

/// Reading and writing an array's elements.
///
/// The block is a separate allocation -- which is what lets an array grow
/// without the object moving -- so this is a load of the block pointer and then
/// an index into it. An access a storage view serves (`hir::array_storage`)
/// indexes the pointer the view loaded before its loop instead.
fn element_access(
    program: &Emission<'_>,
    platform: Platform,
    func: &Func,
    value: ValueId,
    out: &str,
    small_fixed_arrays: &[bool],
) -> Result<String, Diagnostic> {
    let viewed = program
        .array_views
        .access(func, value)
        .map(|(at, _)| storage(at));
    let storage = viewed.as_deref();
    let (array, index, checked, stored) = match func.value(value).kind {
        OpKind::ArrayGet {
            array,
            index,
            checked,
        } => (array, index, checked, None),
        OpKind::ArraySet {
            array,
            index,
            value,
            checked,
        } => (array, index, checked, Some(value)),
        ref other => {
            return Err(refuse(
                func,
                &format!("the operation {other:?}, which is not an element access"),
            ));
        }
    };
    // The descriptor describes memory with the array's element type. HIR
    // verification makes both the load and the store agree with it.
    let slot = array_element(func, array)?;
    let element = ty_of(slot, func)?;
    let growing = stored.is_some() && checked && nts_core::hir::array_write_may_grow(func, array);
    let mut lines = index_lines(
        platform,
        func,
        out,
        (array, index, checked, growing),
        storage,
    )?;
    // A successful check or HIR proof names an element in the current array
    // allocation. index_lines loads its base after any growth. A view's bytes
    // can point into its backing buffer, so leave that GEP plain.
    let inbounds = matches!(
        func.value(array).ty,
        HirType::Managed(nts_core::hir::ManagedType::Array(_))
    );
    // The check or HIR proof bounds the slot by the current extent. For a
    // small fixed allocation that extent is known below 2^31, so the slot
    // cannot have its sign bit set. LLVM can keep the signed induction that
    // produced it, as in the paired reads of the arrays benchmark.
    let nonnegative = inbounds && small_fixed_arrays[array.0 as usize];
    lines.push(element_address(
        &format!("{out}.at"),
        element,
        &format!("{out}.block"),
        &format!("{out}.i"),
        inbounds,
        nonnegative,
    ));
    let at = format!("{out}.at");
    let bigint = matches!(
        func.value(array).ty,
        HirType::Managed(nts_core::hir::ManagedType::View(kind)) if kind.is_bigint()
    );
    lines.push(if bigint {
        bigint_view_slot_access(func, value, stored, slot, out, &at)
    } else {
        match stored {
            Some(value) => typed_store(element, &name(value), &at, &at),
            None => typed_load(out, element, &at),
        }
    });
    Ok(lines.join("\n  "))
}

fn bigint_view_slot_access(
    func: &Func,
    read: ValueId,
    stored: Option<ValueId>,
    slot: &HirType,
    out: &str,
    at: &str,
) -> String {
    // The buffer can also be viewed through a float or byte array.
    match stored {
        Some(value) if func.value(value).ty == HirType::BigInt => {
            let narrowed = format!("{out}.low");
            format!(
                "{narrowed} = trunc i128 {} to i64\n  store i64 {narrowed}, ptr {at}",
                name(value)
            )
        }
        Some(value) => format!("store i64 {}, ptr {at}", name(value)),
        None if func.value(read).ty == HirType::BigInt => {
            let low = format!("{out}.low");
            let extend = if matches!(slot, HirType::Int { signed: true, .. }) {
                "sext"
            } else {
                "zext"
            };
            format!("{low} = load i64, ptr {at}\n  {out} = {extend} i64 {low} to i128")
        }
        None => format!("{out} = load i64, ptr {at}"),
    }
}

fn record_access(
    program: &Program,
    platform: Platform,
    func: &Func,
    value: ValueId,
    out: &str,
) -> Result<String, Diagnostic> {
    let op = func.value(value);
    match op.kind {
        OpKind::RecordSlot {
            array,
            index,
            layout,
            checked,
            grow,
        } => {
            let mut lines = index_lines(platform, func, out, (array, index, checked, grow), None)?;
            lines.push(element_address(
                out,
                &format!("%{}", record_name(layout)),
                &format!("{out}.block"),
                &format!("{out}.i"),
                true,
                false,
            ));
            Ok(lines.join("\n  "))
        }
        OpKind::RecordField {
            slot,
            field,
            stored,
            ..
        } => {
            let OpKind::RecordSlot { layout, .. } = func.value(slot).kind else {
                unreachable!()
            };
            let ty = ty_of(&program.layouts[layout].fields[field as usize].ty, func)?;
            let at = format!("{out}.at");
            let address = format!(
                "{at} = getelementptr inbounds %{}, ptr {}, i32 0, i32 {field}",
                record_name(layout),
                name(slot)
            );
            let access = match stored {
                Some(value) => typed_store(ty, &name(value), &at, out),
                None => typed_load(out, ty, &at),
            };
            Ok(format!("{address}\n  {access}"))
        }
        _ => unreachable!(),
    }
}

/// Counting, and module-scope storage.
///
/// The counting pass decides where a retain and a release go and both backends
/// emit one call each; under `NoGC` there are none, because the pass that would
/// have inserted them did not run. A global is `internal` unless the program
/// exports it, for the same reason the C backend makes it `static`.
fn counting_or_global(
    program: &Emission<'_>,
    func: &Func,
    value: ValueId,
    out: &str,
    platform: Platform,
) -> Result<String, Diagnostic> {
    let op = &func.values[value.0 as usize];
    let out = out.to_owned();
    Ok(match &op.kind {
        // Counting, which the memory provider decides and both backends emit
        // the same way: one call each, and nothing under NoGC because the pass
        // that would have inserted them did not run.
        // A tagged value is not a pointer, and which of its sixteen bytes is a
        // reference is a question about its tag -- so the runtime answers it,
        // and the C backend calls the same pair for the same reason. Passing
        // the value straight to `nts_release` produced a module that did not
        // compile, and nothing noticed because no gate step runs the second
        // backend under reference counting.
        OpKind::Retain(object) | OpKind::Release(object)
            if func.values[object.0 as usize].ty == HirType::Erased =>
        {
            let helper = if matches!(op.kind, OpKind::Retain(_)) {
                "nts_value_retain"
            } else {
                "nts_value_release"
            };
            // Passed as every erased argument to C is on this platform: two
            // scalars on System V, a pointer to a copy on Win64. Spelled here
            // as the System V split, it crashed the first Windows program to
            // count one -- a `throw` inside a delegate, under `--rc`.
            let mut lines = Vec::new();
            let argument = erased_argument(platform, &name(*object), &out, 0, &mut lines);
            lines.push(runtime_call::call(
                Site::function(func),
                platform,
                helper,
                &argument,
            )?);
            lines.join("\n  ")
        }
        OpKind::Retain(object) | OpKind::Release(object) => {
            use nts_codegen_common::counting::{Counter, counter};
            let retain = matches!(op.kind, OpKind::Retain(_));
            let operand = name(*object);
            match counter(&func.values[object.0 as usize].ty).map_err(|why| refuse(func, why))? {
                Counter::Foreign(counting) if retain => runtime_call::external(
                    Site::function(func),
                    platform,
                    &counting.called(true),
                    "ptr",
                    &[Operand::new("ptr", operand)],
                )?,
                Counter::Foreign(counting) => runtime_call::external(
                    Site::function(func),
                    platform,
                    &counting.called(false),
                    "void",
                    &[Operand::new("ptr", operand)],
                )?,
                _ if retain => runtime_call::call(
                    Site::function(func),
                    platform,
                    "nts_retain",
                    &[Operand::new("ptr", operand.as_str())],
                )?,
                _ if program.inline_strings.contains(func, *object) => runtime_call::call(
                    Site::function(func),
                    platform,
                    "nts_release_inline_string",
                    &[Operand::new("ptr", operand.as_str())],
                )?,
                _ => match program.typed.for_type(&func.values[object.0 as usize].ty) {
                    Some(at) => runtime_call::direct(
                        "void",
                        &DirectCallee::global(
                            Site::function(func),
                            platform,
                            typed_release_symbol(&program.layouts[at]),
                        )?,
                        Operand::new("ptr", operand.as_str()),
                    ),
                    None => runtime_call::call(
                        Site::function(func),
                        platform,
                        "nts_release",
                        &[Operand::new("ptr", operand.as_str())],
                    )?,
                },
            }
        }
        OpKind::GlobalGet(global) => {
            let ty = ty_of(&op.ty, func)?;
            typed_load(&out, ty, &program.source_global(*global as usize))
        }
        OpKind::GlobalSet { global, value } => {
            let ty = ty_of(&func.values[value.0 as usize].ty, func)?;
            typed_store(
                ty,
                &name(*value),
                &program.source_global(*global as usize),
                &out,
            )
        }
        other => {
            return Err(refuse(
                func,
                &format!("the operation {other:?}, which is neither counting nor a global"),
            ));
        }
    })
}

/// Reading a length, and reading a code unit.
///
/// Both are a load through a header, and both differ from an array's rule in
/// the same direction: a string is immutable and cannot grow, so its count is
/// the header's own and an index out of range answers NaN rather than trapping.
#[expect(
    clippy::too_many_lines,
    reason = "one dispatch for string and array reads with declared runtime calls"
)]
fn text_operation(
    program: &Emission<'_>,
    func: &Func,
    value: ValueId,
    out: &str,
    platform: Platform,
) -> Result<String, Diagnostic> {
    let op = &func.values[value.0 as usize];
    let out = out.to_owned();
    Ok(match &op.kind {
        // The count is the last four bytes of the header, whatever it belongs
        // to: an array reaches through its header because it can grow, and a
        // string *is* one.
        // A code unit. Checked goes through the runtime, which answers NaN out
        // of range rather than trapping -- a string's rule, and the opposite of
        // an array's.
        OpKind::StringUnitAt {
            string,
            index,
            checked,
        } => {
            // Both the index and the result are whatever specialization
            // decided, not whatever the runtime happens to declare. This used
            // to write `double` for both, so a narrowed index was handed to
            // `nts_unit_fn(ptr, i32)` as a `double` and a narrowed *result* was
            // produced as a `double` that every later reader then disagreed
            // with -- one bad type propagating to every use of it. `Length`
            // next door had it right all along.
            let returns = ty_of(&op.ty, func)?;
            let inline = program.inline_strings.contains(func, *string);
            let integral = func.value(*index).ty.is_scalar()
                && !matches!(func.value(*index).ty, HirType::Float { .. });
            // Through the string's view, when one serves this read: its
            // registers rather than the string (`hir::string_units`).
            let viewed = program
                .string_views
                .read(func, value)
                .map(|(at, _)| units(at));
            let helper = match (viewed.is_some(), *checked, inline, integral) {
                (true, true, _, true) => "nts_units_char_code_at_int_fn",
                (true, true, _, false) => "nts_units_char_code_at_fn",
                (true, false, _, _) => "nts_units_at_fn",
                (false, true, true, true) => "nts_inline_char_code_at_int_fn",
                (false, true, true, false) => "nts_inline_char_code_at_fn",
                (false, true, false, true) => "nts_str_char_code_at_int_fn",
                (false, true, false, false) => "nts_str_char_code_at_fn",
                (false, false, true, _) => "nts_inline_unit_fn",
                (false, false, false, _) => "nts_unit_fn",
            };
            // What the helper hands back, from the platform's table rather
            // than from memory: one is a `double` and the other a `uint16_t`,
            // which carries `zeroext` where the platform's C widens it.
            let known = signatures::signature_on(helper, platform)
                .ok_or_else(|| refuse(func, "a string read with no declared helper"))?;
            let produced = known
                .returns
                .split_whitespace()
                .last()
                .unwrap_or(known.returns);
            let mut lines = Vec::new();
            let mut operands = match viewed {
                Some((data, length, flags)) if *checked => vec![
                    Operand::new("ptr", data),
                    Operand::new("i32", length),
                    Operand::new("i32", flags),
                ],
                Some((data, _, flags)) => {
                    vec![Operand::new("ptr", data), Operand::new("i32", flags)]
                }
                None => vec![Operand::new("ptr", name(*string))],
            };
            let at = helper_operand(func, &out, helper, operands.len(), *index, &mut lines)?;
            operands.push(at);
            let call = runtime_call::call(Site::function(func), platform, helper, &operands)?;
            if produced == returns {
                lines.push(format!("{out} = {call}"));
            } else {
                let raw = format!("{out}.u");
                lines.push(format!("{raw} = {call}"));
                lines.push(converted(&out, produced, returns, &raw, func)?);
            }
            lines.join("\n  ")
        }
        OpKind::Length(of) => {
            let returns = ty_of(&op.ty, func)?;
            if let OpKind::StringFragment { format, .. } = func.value(*of).kind {
                let raw = format!("{out}.raw");
                let mut lines = vec![if let nts_core::hir::StringFormat::Int32(_) = format {
                    concat::int32_length(&out, &name(*of))
                } else {
                    concat::length(&out, &name(*of))
                }];
                lines.push(if returns == "i32" {
                    format!("{out} = add i32 {raw}, 0")
                } else {
                    converted(&out, "i32", returns, &raw, func)?
                });
                return Ok(lines.join("\n  "));
            }
            if func.values[of.0 as usize].ty == HirType::Erased {
                // The shape guard proves array identity. A tuple also has that
                // identity, so the descriptor must supply the storage count.
                let mut lines = Vec::new();
                let args = runtime_arguments(func, &out, &[*of], &mut lines, platform)?;
                let raw = format!("{out}.count");
                lines.push(format!(
                    "{raw} = {}",
                    runtime_call::call(Site::function(func), platform, "nts_array_length", &args)?
                ));
                lines.push(if returns == "i32" {
                    format!("{out} = add i32 {raw}, 0")
                } else {
                    converted(&out, "i32", returns, &raw, func)?
                });
                return Ok(lines.join("\n  "));
            }
            let at = format!("{out}.at");
            let raw = format!("{out}.raw");
            // A view's length is computed rather than stored -- one built
            // without a count follows its buffer through `resize` -- so there
            // is no field at `LENGTH_OFFSET` to load.
            if matches!(
                func.values[of.0 as usize].ty,
                HirType::Managed(nts_core::hir::ManagedType::View(_))
            ) {
                let counted = format!("{out}.n");
                let mut lines = vec![format!(
                    "{counted} = {runtime_0}",
                    runtime_0 = runtime_call::call(
                        Site::function(func),
                        platform,
                        "nts_view_length",
                        &[Operand::new("ptr", name(*of))]
                    )?
                )];
                // `converted` refuses a conversion to the type it already
                // has, which is right for it and means the common case here --
                // a length used as a number -- has to be a move.
                lines.push(if returns == "double" {
                    format!("{out} = fadd double {counted}, 0.0")
                } else {
                    converted(&out, "double", returns, &counted, func)?
                });
                return Ok(lines.join("\n  "));
            }
            // The view's length, loaded once for every read it serves.
            if let Some((at, _)) = program.string_views.read(func, value) {
                let (_, length, _) = units(at);
                return Ok(if returns == "i32" {
                    format!("{out} = add i32 {length}, 0")
                } else {
                    converted(&out, "i32", returns, &length, func)?
                });
            }
            let offset = nts_core::hir::layout::LENGTH_OFFSET;
            // A statically represented aggregate supplies its header count.
            let mut lines = Vec::new();
            let receiver = name(*of);
            lines.push(format!(
                "{at} = getelementptr i8, ptr {receiver}, i64 {offset}"
            ));
            lines.push(format!("{raw} = load i32, ptr {at}{}", tbaa("i32")));
            // A length is a `uint32_t`, so widening it is `zext` and turning
            // it into a float is `uitofp` -- and the difference is not
            // cosmetic: `uitofp i32 ... to i64` is not an instruction. This
            // wrote `uitofp` for everything that was not `i32`, which nothing
            // noticed while a length was only ever compared against a double.
            // Specializing it made `i64` reachable and the module stopped
            // verifying.
            lines.push(if returns == "i32" {
                format!("{out} = add i32 {raw}, 0")
            } else {
                converted(&out, "i32", returns, &raw, func)?
            });
            lines.join("\n  ")
        }
        other => {
            return Err(refuse(
                func,
                &format!("the operation {other:?}, which reads no length"),
            ));
        }
    })
}

/// `x === 3` where `x` is erased and `3` is not: the tag decides, and the
/// runtime has a helper per shape of the other side.
///
/// Equality is symmetric, so `erased` is whichever side carried the tag however
/// it was written. The C backend picks among the same four.
fn mixed_equality(
    func: &Func,
    out: &str,
    same: &str,
    erased: ValueId,
    against: ValueId,
    other: &HirType,
    platform: Platform,
) -> Result<Vec<String>, Diagnostic> {
    let mut lines = Vec::new();
    // A handle, compared here rather than by a helper: its family's tag, and
    // the same address.
    if let HirType::NativePointer(_) = other {
        let tag = tag_of(other).ok_or_else(|| {
            refuse(
                func,
                "an equality between an erased value and a C pointer of a family no value holds",
            )
        })?;
        lines.push(format!(
            "{out}.ht = extractvalue {ERASED_TYPE} {}, 0",
            name(erased)
        ));
        lines.push(format!(
            "{out}.hb = extractvalue {ERASED_TYPE} {}, 1",
            name(erased)
        ));
        lines.push(format!("{out}.hp = ptrtoint ptr {} to i64", name(against)));
        lines.push(format!("{out}.htag = icmp eq i32 {out}.ht, {tag}"));
        lines.push(format!("{out}.hptr = icmp eq i64 {out}.hb, {out}.hp"));
        lines.push(format!("{same} = and i1 {out}.htag, {out}.hptr"));
        return Ok(lines);
    }
    let mut receiver = erased_argument(platform, &name(erased), out, 0, &mut lines);
    // An integer is compared as the number it is, which is what the erased side
    // holds: the tag says `number` and the payload is a double whatever width
    // the other side was proved into.
    let (helper, argument) = match other {
        HirType::Float { .. } => (
            "nts_value_eq_number_fn",
            Operand::new("double", name(against)),
        ),
        HirType::Int { .. } => {
            let wide = format!("{out}.n");
            lines.push(format!(
                "{wide} = sitofp {} {} to double",
                ty_of(other, func)?,
                name(against)
            ));
            ("nts_value_eq_number_fn", Operand::new("double", wide))
        }
        HirType::Bool => (
            "nts_value_eq_boolean_fn",
            Operand::with_attributes("i1", name(against), platform.extension(&HirType::Bool)),
        ),
        HirType::Managed(nts_core::hir::ManagedType::String) => {
            ("nts_value_eq_string", Operand::new("ptr", name(against)))
        }
        HirType::Managed(_) => ("nts_value_eq_reference", Operand::new("ptr", name(against))),
        _ => {
            return Err(refuse(
                func,
                "an equality between an erased value and a type with no comparison",
            ));
        }
    };
    receiver.push(argument);
    lines.push(format!(
        "{same} = {}",
        runtime_call::call(Site::function(func), platform, helper, &receiver)?
    ));
    Ok(lines)
}

/// Putting a value in a tagged one, taking it back out, and comparing two.
///
/// The whole of what a tag is *for*: `1 == true` and `[1] == 1` are questions
/// only a tag can answer, and the runtime answers them. The payload eightbyte
/// holds the union's first member, the `double`, so an integer is converted
/// before it is stored -- the same conversion `nts_value_of_number(x)` makes.
#[expect(clippy::too_many_lines, reason = "over 100 lines once formatted")]
fn tagging(
    program: &Program,
    func: &Func,
    value: ValueId,
    out: &str,
    platform: Platform,
    templates: bool,
) -> Result<String, Diagnostic> {
    let op = &func.values[value.0 as usize];
    let out = out.to_owned();
    Ok(match &op.kind {
        // Comparing two tagged values, which is the one thing carrying a tag is
        // *for*: `1 == true` and `[1] == 1` are questions only a tag can
        // answer, and the runtime answers them. Four scalars, because each
        // sixteen-byte value is two.
        OpKind::Binary {
            op: bin @ (BinOp::Eq | BinOp::Ne),
            lhs,
            rhs,
        } => {
            let left = &func.values[lhs.0 as usize].ty;
            let right = &func.values[rhs.0 as usize].ty;
            // One of each, in either order: equality is symmetric, so the
            // erased side becomes the receiver whichever side it was written
            // on. The C backend picks among the same four helpers.
            let mixed = match (left, right) {
                (HirType::Erased, HirType::Erased) => None,
                (HirType::Erased, other) => Some((*lhs, *rhs, other)),
                (other, HirType::Erased) => Some((*rhs, *lhs, other)),
                _ => None,
            };
            let same = format!("{out}.eq");
            let mut lines = Vec::new();
            if let Some((erased, against, other)) = mixed {
                lines.extend(mixed_equality(
                    func, &out, &same, erased, against, other, platform,
                )?);
            } else {
                let mut args = erased_argument(platform, &name(*lhs), &out, 0, &mut lines);
                args.extend(erased_argument(platform, &name(*rhs), &out, 1, &mut lines));
                lines.push(format!(
                    "{same} = {}",
                    runtime_call::call(
                        Site::function(func),
                        platform,
                        "nts_value_strict_eq",
                        &args
                    )?
                ));
            }
            lines.push(if matches!(bin, BinOp::Ne) {
                format!("{out} = xor i1 {same}, true")
            } else {
                format!("{out} = add i1 {same}, 0")
            });
            lines.join("\n  ")
        }
        // Putting a value in a tagged one. The payload eightbyte holds the
        // union's first member, which is the `double` -- so an *integer* is
        // converted before it is stored, exactly as the C backend's
        // `nts_value_of_number(x)` converts it, and a bool and a pointer are
        // widened to the same eightbyte.
        OpKind::Erase {
            value,
            absent,
            slots,
        } => {
            use nts_core::hir::{Absent, tags};
            let from = &func.values[value.0 as usize].ty;
            let tag = tag_of(from)
                .ok_or_else(|| refuse(func, &format!("erasing a value of type {from:?}")))?;
            // A function value held at its signature's type is still a
            // function to `typeof`; see `tags::of_prepared`.
            let tag = if tag == tags::OBJECT {
                tags::of_prepared(program, from)
                    .ok_or_else(|| refuse(func, "an erased value without a fixed source tag"))?
            } else {
                tag
            };
            let bits = format!("{out}.bits");
            let widen = payload_from(func, &out, &bits, from, *value)?;
            // **A null reference is not an object**, and which absence it is
            // cannot be read off the operand's type: `ptr` is `T`, `T | null`
            // and `T | undefined` alike. The op carries that one fact; without
            // it `t?.mid?.leaf === null` answered `false` where node answers
            // `true`.
            //
            // A `select` and not a branch, because a branch here would put two
            // basic blocks in the middle of a HIR block and leave control
            // arriving at a label no successor's `phi` names -- the hazard
            // `open_chains` is written out for. `Absent::Impossible` emits
            // neither, which is every erase of a reference the program can show
            // is there.
            let (test, chosen) = match absent {
                Absent::Impossible => (String::new(), tag.to_string()),
                Absent::Null | Absent::Undefined => {
                    let empty = if *absent == Absent::Null {
                        tags::NULL
                    } else {
                        tags::UNDEFINED
                    };
                    (
                        format!(
                            "{out}.gone = icmp eq i64 {bits}, 0\n  \
                             {out}.tag = select i1 {out}.gone, i32 {empty}, i32 {tag}\n  "
                        ),
                        format!("{out}.tag"),
                    )
                }
            };
            // What the array's null slots mean, said by the array object
            // itself (`OpKind::Erase`'s `slots`). The helper ignores a null
            // operand, so this needs no branch either.
            let mark = if *slots == Absent::Null {
                format!(
                    "{runtime_0}\n  ",
                    runtime_0 = runtime_call::call(
                        Site::function(func),
                        platform,
                        "nts_array_mark_null_slots",
                        &[Operand::new("ptr", name(*value))]
                    )?
                )
            } else {
                String::new()
            };
            format!(
                "{widen}\n  {mark}{test}{out}.half = insertvalue {ERASED_TYPE} undef, i32 {chosen}, 0\n  \
                 {out} = insertvalue {ERASED_TYPE} {out}.half, i64 {bits}, 1"
            )
        }
        // Reading the payload back, at the type the checker narrowed to.
        // Unchecked by construction, exactly as the C backend's union read is:
        // the licence comes from the narrowing and from nothing else.
        OpKind::Unerase { value, .. } => {
            let bits = format!("{out}.bits");
            let read = format!("{bits} = extractvalue {ERASED_TYPE} {}, 1", name(*value));
            // A handle is checked, unconditionally, as the C backend's is: its
            // family's tag, or an absence, whose payload is zero and so reads
            // back as the null pointer; anything else aborts in the runtime.
            if let HirType::NativePointer(_) = &op.ty {
                let wanted = tag_of(&op.ty).ok_or_else(|| {
                    refuse(func, "reading back a C pointer of a family no value holds")
                })?;
                return Ok(format!(
                    "{read}\n  {out}.found = extractvalue {ERASED_TYPE} {0}, 0\n  \
                     {runtime_0}\n  \
                     {out} = inttoptr i64 {bits} to ptr",
                    name(*value),
                    runtime_0 = runtime_call::call(
                        Site::function(func),
                        platform,
                        "nts_handle_check",
                        &[
                            Operand::new("i32", format!("{out}.found")),
                            Operand::new("i32", wanted.to_string())
                        ]
                    )?
                ));
            }
            let slots = nts_codegen_common::counting::checked_slots(&op.kind, &op.ty);
            let writable = templates
                && matches!(
                    op.ty,
                    HirType::Managed(nts_core::hir::ManagedType::Array(_))
                );
            if slots.is_some() || writable {
                let mut text = format!("{read}\n  {out}.reference = inttoptr i64 {bits} to ptr");
                let mut reference = format!("{out}.reference");
                if let Some(slots) = slots {
                    let checked = if writable {
                        format!("{out}.checked")
                    } else {
                        out.clone()
                    };
                    let _ = write!(
                        text,
                        "\n  {}",
                        array_slots::read(
                            Site::function(func),
                            platform,
                            &checked,
                            &reference,
                            slots,
                        )?
                    );
                    reference = checked;
                }
                if writable {
                    let _ = write!(
                        text,
                        "\n  {out} = {}",
                        runtime_call::call(
                            Site::function(func),
                            platform,
                            "nts_array_writable",
                            &[Operand::new("ptr", reference.as_str())]
                        )?
                    );
                }
                return Ok(text);
            }
            let narrow = payload_into(func, &out, &bits, &op.ty)?;
            format!("{read}\n  {narrow}")
        }
        OpKind::TagOf { value } => {
            format!("{out} = extractvalue {ERASED_TYPE} {}, 0", name(*value))
        }
        other => {
            return Err(refuse(
                func,
                &format!("the operation {other:?}, which reads no tag"),
            ));
        }
    })
}

/// The implementation to call, three loads down from the receiver.
///
/// `args[0]` is the receiver and its descriptor is where the table lives, so
/// this is the descriptor, then the table, then the slot. The table stores
/// untyped pointers, which is why the call spells its own signature.
/// An erased value as a pointer: the reference out of the tagged pair.
///
/// **Two ops need it and only one spelled it.** `SharedFieldGet`'s receiver is
/// erased by definition, and `Length` is handed an erased array by a narrowing --
/// `if (Array.isArray(v)) { v.length }` leaves `v` erased in the HIR, because the
/// narrowing is the checker's and the value is still the pair. The second read
/// `name(of)` straight into a `getelementptr`, so the module stopped assembling:
/// "'%v0' defined with type '{ i32, i64 }' but expected 'ptr'".
///
/// One function, so the two cannot drift about **which field of the pair the
/// reference is** -- a disagreement that would not fail to assemble, because
/// field 0 is an `i32` tag and reading it as a pointer is well-typed IR and the
/// wrong address.
///
/// Returns the instructions and the name they define, rather than taking a
/// buffer, because one caller builds a single `format!` and the other a `Vec`.
fn erased_reference(out: &str, value: &str) -> (String, String) {
    (
        format!(
            "{out}.p = extractvalue {ERASED_TYPE} {value}, 1\n  \
             {out}.ref = inttoptr i64 {out}.p to ptr"
        ),
        format!("{out}.ref"),
    )
}

/// A call's receiver, `args[0]`.
fn receiver_name(args: &[ValueId]) -> String {
    args.first()
        .map_or_else(|| "null".to_owned(), |value| name(*value))
}

fn method_pointer(out: &str, receiver: &str, slot: u32, before: &mut Vec<String>) -> String {
    before.push(format!(
        "{out}.desc = load ptr, ptr {receiver}{}",
        tbaa("ptr")
    ));
    before.push(format!(
        "{out}.tab.at = getelementptr %NtsDescriptor, ptr {out}.desc, i32 0, i32 5"
    ));
    before.push(format!(
        "{out}.tab = load ptr, ptr {out}.tab.at{}",
        tbaa("ptr")
    ));
    before.push(format!(
        "{out}.fn.at = getelementptr ptr, ptr {out}.tab, i32 {slot}"
    ));
    before.push(format!(
        "{out}.fn = load ptr, ptr {out}.fn.at{}",
        tbaa("ptr")
    ));
    format!("{out}.fn")
}

/// An interface field's dispatch: the receiver's row, or the family's default
/// where its class has none -- the same choice `nts_family_row` makes for C.
///
/// Two selects and no branch. A class with no table at all has a null table
/// pointer, so the slot is read from `@nts.no.methods` instead, a row of nulls,
/// and a null entry chooses the default.
fn family_pointer(
    out: &str,
    receiver: &str,
    (slot, default): (u32, &str),
    before: &mut Vec<String>,
) -> String {
    before.push(format!(
        "{out}.desc = load ptr, ptr {receiver}{}",
        tbaa("ptr")
    ));
    before.push(format!(
        "{out}.tab.at = getelementptr %NtsDescriptor, ptr {out}.desc, i32 0, i32 5"
    ));
    before.push(format!(
        "{out}.tab = load ptr, ptr {out}.tab.at{}",
        tbaa("ptr")
    ));
    before.push(format!("{out}.has = icmp ne ptr {out}.tab, null"));
    before.push(format!(
        "{out}.row = select i1 {out}.has, ptr {out}.tab, ptr @nts.no.methods"
    ));
    before.push(format!(
        "{out}.raw.at = getelementptr ptr, ptr {out}.row, i32 {slot}"
    ));
    before.push(format!(
        "{out}.raw = load ptr, ptr {out}.raw.at{}",
        tbaa("ptr")
    ));
    before.push(format!("{out}.none = icmp eq ptr {out}.raw, null"));
    before.push(format!(
        "{out}.fn = select i1 {out}.none, ptr {default}, ptr {out}.raw"
    ));
    format!("{out}.fn")
}

/// Every argument to a call, at the type the callee declares.
///
/// Two things happen here that C does silently. An erased argument becomes
/// *two* scalars, because that is how the platform passes a sixteen-byte
/// struct. And an argument whose type is not the one the *runtime* declares is
/// converted -- C does that at the call and says nothing, which is how
/// `nts_tag_name(uint32_t)` came to be handed a double.
///
/// Only the runtime needs the second. A call inside this program is checked by
/// `verify` to match the parameter it fills, so there is nothing left to
/// decide; the runtime's signatures are C's and fixed, and adapting to them is
/// not a decision either backend gets to make differently.
fn arguments(
    func: &Func,
    out: &str,
    args: &[ValueId],
    before: &mut Vec<String>,
    platform: Platform,
) -> Result<Vec<Operand<'static>>, Diagnostic> {
    let mut rendered = Vec::new();
    for (at, arg) in args.iter().enumerate() {
        let arg_ty = &func.value(*arg).ty;
        if *arg_ty == HirType::Erased {
            let tag = format!("{}.a{}", out, arg.0);
            let bits = format!("{}.b{}", out, arg.0);
            // Reusing one value twice extracts it once, retaining SSA names.
            if !args[..at].contains(arg) {
                before.push(format!(
                    "{tag} = extractvalue {ERASED_TYPE} {}, 0",
                    name(*arg)
                ));
                before.push(format!(
                    "{bits} = extractvalue {ERASED_TYPE} {}, 1",
                    name(*arg)
                ));
            }
            rendered.push(Operand::new("i32", tag));
            rendered.push(Operand::new("i64", bits));
        } else {
            rendered.push(Operand::with_attributes(
                ty_of(arg_ty, func)?,
                name(*arg),
                platform.extension(arg_ty),
            ));
        }
    }
    Ok(rendered)
}

/// The arguments of a call into the C runtime: [`arguments`]' spelling,
/// except that under Win64 an erased value or an `i128` is a pointer to its
/// copy (`indirect`), which is how that platform's C takes sixteen bytes.
fn runtime_arguments(
    func: &Func,
    out: &str,
    args: &[ValueId],
    before: &mut Vec<String>,
    platform: Platform,
) -> Result<Vec<Operand<'static>>, Diagnostic> {
    if platform.arch == Arch::Aarch64 {
        let mut rendered = Vec::new();
        for (at, arg) in args.iter().enumerate() {
            if func.value(*arg).ty == HirType::Erased {
                rendered.extend(erased_argument(platform, &name(*arg), out, at, before));
            } else {
                rendered.extend(arguments(func, out, &[*arg], before, platform)?);
            }
        }
        return Ok(rendered);
    }
    if !indirect::applies(platform) {
        return arguments(func, out, args, before, platform);
    }
    let mut rendered = Vec::new();
    let mut slot = 0;
    for arg in args {
        let ty = &func.value(*arg).ty;
        if indirect::is_indirect(ty) {
            if slot == indirect::SLOTS {
                return Err(refuse(
                    func,
                    "a runtime call passing more sixteen-byte values than Win64's scratch slots hold",
                ));
            }
            rendered.push(indirect::argument(
                ty_of(ty, func)?,
                &name(*arg),
                slot,
                before,
            ));
            slot += 1;
        } else {
            rendered.extend(arguments(func, out, &[*arg], before, platform)?);
        }
    }
    Ok(rendered)
}

/// A declared result split into the extension a call site repeats and the
/// type: `zeroext i1` is `("zeroext ", "i1")`, `{ i32, i64 }` is all type.
/// `noalias` and `nonnull` stay on the declaration, where they already say
/// what they say.
///
/// A runtime helper is called at the result its declaration says, with the
/// extension its platform's C promises: Win64 widens no narrow result for its
/// caller, so an `i8` there carries no `signext`. A result the program does not
/// use is still called for at its type and dropped -- a `void` call to a
/// function returning `ptr` is undefined, which `opt -passes=lint` reports.
fn declared_result(returns: &str) -> (String, &str) {
    let mut attribute = String::new();
    let mut rest = returns;
    while let Some((word, after)) = rest.split_once(' ') {
        match word {
            "zeroext" | "signext" => {
                attribute.push_str(word);
                attribute.push(' ');
            }
            "noalias" | "nonnull" => {}
            _ => break,
        }
        rest = after;
    }
    (attribute, rest)
}

/// A call, direct or into the runtime.
///
/// Two things happen here that C does silently. An erased argument becomes
/// *two* scalars, because that is how the platform passes a sixteen-byte
/// struct. And an argument whose type is not the one the runtime declares is
/// converted -- C does that at the call and says nothing, which is how
/// `nts_tag_name(uint32_t)` came to be handed a double.
#[expect(clippy::too_many_lines, reason = "over 100 lines once formatted")]
fn call(
    program: &Emission<'_>,
    func: &Func,
    value: ValueId,
    out: &str,
    platform: Platform,
) -> Result<String, Diagnostic> {
    let op = &func.values[value.0 as usize];
    if let OpKind::Call {
        callee: Callee::Native(target),
        args,
        frame,
    } = &op.kind
    {
        if frame.is_some() {
            return Err(refuse(func, "a frame-placed native call"));
        }
        if let Some(send) = &target.send {
            return objc::send(func, target, send, args, &op.ty, out, platform);
        }
        return native::call(
            func,
            target,
            args,
            &op.ty,
            out,
            platform,
            program.native_name(target),
        );
    }
    let out = out.to_owned();
    Ok(match &op.kind {
        OpKind::Call { callee, args, .. } => {
            // **`return_ty_of` rather than `ty_of`, because a call to a function
            // that never returns produces no value.** `never` is `void` in a
            // *return* position and has no value spelling at all, so asking
            // `ty_of` refused the call outright -- "a value of type Never, which
            // this backend does not render yet" -- even where nothing reads it.
            // The C backend declares the same call `void` for the same reason and
            // emits it happily, so one backend rendered `if (bad) fail(msg);` and
            // the other declined it.
            //
            // Nothing else changes: the void case below already emits the call
            // without binding a name, which is exactly what a call producing no
            // value needs. The React lane found it on fourteen functions --
            // `throwOnInvalidObjectType` and the hydration claimers -- where it
            // was the only thing between their native build and an LLVM one.
            let returns = return_ty_of(&op.ty, func)?;
            // A dispatch through the receiver's method table: one load for the
            // descriptor, one for the table, one for the slot, and an indirect
            // call. That is what dispatch costs when the compiler knows the
            // whole hierarchy -- and the table stores untyped pointers, so the
            // call spells the signature it is making.
            let dispatched = match callee {
                Callee::Virtual { slot, .. } | Callee::Closure { slot } => {
                    Some(native_column(program, *slot, op.origin.location)?)
                }
                _ => None,
            };
            let empty = String::new();
            let target = match callee {
                Callee::Direct(target) | Callee::External(target) => target,
                Callee::Native(_) => unreachable!("native calls are emitted above"),
                Callee::Virtual { .. } | Callee::Closure { .. } => &empty,
            };
            let framed = frame_units(func, value);
            // The `_into` form of the same helper, handed the storage above.
            // `nts_str_substring_into` is `static inline`, so what this calls
            // is the linkable companion beside it -- the same distinction
            // `nts_to_int32_fn` exists for.
            let called = match callee {
                Callee::External(_) if framed.is_some() => into_form(target),
                Callee::External(_) => linkable(target),
                _ => target.to_owned(),
            };
            if framed.is_some() && signatures::signature_on(&called, platform).is_none() {
                return Err(refuse(
                    func,
                    &format!("a frame-placed {target}, which has no linkable `_into` form"),
                ));
            }
            let mut rendered = Vec::new();
            let mut before: Vec<String> = Vec::new();
            if framed.is_some() {
                // The storage itself is declared in the entry block, not here.
                // See `frame_storage`.
                rendered.push(Operand::new("ptr", format!("{out}.frame")));
            }
            // Into C for a runtime helper, which follows the platform's
            // convention; between two of this program's functions, which
            // follow this backend's.
            let into_c = matches!(callee, Callee::External(_));
            let optional_call = optional::has_call(func, value, platform);
            if !optional_call {
                rendered.extend(if into_c {
                    runtime_arguments(func, &out, args, &mut before, platform)?
                } else {
                    arguments(func, &out, args, &mut before, platform)?
                });
            }
            if let Some(at) = nts_codegen_common::callback_abi::slot_argument(callee)
                && let Some(argument) = args.get(at)
                && let OpKind::DispatchSlot(slot) = func.value(*argument).kind
            {
                let column = program.callback_abi.column(slot).ok_or_else(|| {
                    refuse(
                        func,
                        "a runtime callback has no compatible native ABI column",
                    )
                })?;
                rendered[at] = Operand::new("double", format!("{column}.0"));
            }
            // A helper the table does not carry is one this backend cannot
            // call. `nts_to_uint8` is `static inline` in the header, so there
            // is no symbol to link against and no signature to read -- and
            // emitting the call anyway produced a module that referenced a name
            // nothing defined. That is not a refusal, it is a broken build.
            //
            // The same distinction the `_fn` companions exist for: a `static
            // inline` is not a contract another code generator can read.
            match callee {
                Callee::External(_) if signatures::signature_on(&called, platform).is_none() => {
                    let target = &called;
                    return Err(refuse(
                        func,
                        &format!(
                            "a call to {target}, which the runtime declares only as a \
                             `static inline` and so exposes no symbol for"
                        ),
                    ));
                }
                _ => {}
            }
            // The type the *callee* returns, which is not always the type the
            // rest of the function wants: C converts a `double` result into an
            // `int64_t` slot without a word, and the op carries the slot's type.
            // The type the call is *written* at is the type the operation
            // carries: `hir::runtime` reconciled it with what the runtime
            // declares, the same way it did the arguments.
            let call_returns = returns;
            // The function to call: a name, or three loads down from the
            // receiver. `args[0]` is the receiver, and its descriptor is where
            // the table lives.
            let callable = match dispatched {
                None if into_c => Called::Runtime(&called),
                None => Called::Direct(DirectCallee::compiled(
                    Site::function(func),
                    platform,
                    program,
                    &called,
                )?),
                Some(slot) => Called::Direct(DirectCallee::value({
                    let default = match callee {
                        Callee::Virtual { slot: selector, .. } => {
                            program.interface_access.default_for(*selector)
                        }
                        _ => None,
                    };
                    if let Some(default) = default {
                        let default = program.source_function(default);
                        family_pointer(&out, &receiver_name(args), (slot, &default), &mut before)
                    } else {
                        method_pointer(&out, &receiver_name(args), slot, &mut before)
                    }
                })),
            };
            if optional_call {
                if framed.is_some() {
                    return Err(refuse(
                        func,
                        "an optional call through a legacy frame adapter",
                    ));
                }
                return optional::call(func, value, &callable, platform, before);
            }
            // A runtime helper is called at its declared result (`declared_result`).
            let declared = if into_c {
                signatures::signature_on(&called, platform)
            } else {
                None
            };
            if declared.is_some()
                && let Some(call) = wide_result(func, platform, &op.ty, &out, &called, &rendered)?
            {
                before.push(call);
                return Ok(before.join("\n  "));
            }
            let (attribute, call_returns) = declared.map_or_else(
                || (platform.extension(&op.ty).to_owned(), call_returns),
                |known| declared_result(known.returns),
            );
            let call = match &callable {
                Called::Runtime(helper) => {
                    runtime_call::call(Site::function(func), platform, helper, &rendered)?
                }
                Called::Direct(direct) => runtime_call::direct(
                    format_args!("{attribute}{call_returns}"),
                    direct,
                    runtime_call::operands_text(&rendered),
                ),
            };
            let guarded = (into_c && returns == "i32" && call_returns == "i32")
                .then(|| guarded_slot(&called, &rendered))
                .flatten();
            let call = if let Some(slot) = guarded {
                format!("{out}.guard = {call}\n  {out} = {slot}")
            } else if returns == "void" && call_returns != "void" {
                format!("{out}.unused = {call}")
            } else if returns == "void" {
                call
            } else if call_returns == returns {
                format!("{out} = {call}")
            } else {
                let raw = format!("{out}.r");
                let fix = converted(&out, call_returns, returns, &raw, func)?;
                format!("{raw} = {call}\n  {fix}")
            };
            if before.is_empty() {
                call
            } else {
                before.push(call);
                before.join("\n  ")
            }
        }
        other => {
            return Err(refuse(
                func,
                &format!("the operation {other:?}, which is not a call"),
            ));
        }
    })
}

/// A concrete value, widened into the payload eightbyte.
///
/// The union's first member is the `double`, so an integer is converted to one
/// before its bits are stored -- the same conversion `nts_value_of_number(x)`
/// performs when C passes it an `int`. A bool and a pointer widen directly.
fn payload_from(
    func: &Func,
    out: &str,
    bits: &str,
    from: &HirType,
    value: ValueId,
) -> Result<String, Diagnostic> {
    Ok(match from {
        HirType::Float { .. } => format!("{bits} = bitcast double {} to i64", name(value)),
        HirType::Int { signed, .. } => {
            let wide = format!("{out}.d");
            let widen = if *signed { "sitofp" } else { "uitofp" };
            format!(
                "{wide} = {widen} {} {} to double\n  {bits} = bitcast double {wide} to i64",
                ty_of(from, func)?,
                name(value)
            )
        }
        HirType::Bool => format!("{bits} = zext i1 {} to i64", name(value)),
        HirType::Managed(_) | HirType::NativePointer(_) => {
            format!("{bits} = ptrtoint ptr {} to i64", name(value))
        }
        other => return Err(refuse(func, &format!("erasing a value of type {other:?}"))),
    })
}

/// The payload eightbyte, read back at the type the checker narrowed to.
///
/// Unchecked by construction, exactly as the C backend's union read is: the
/// licence comes from the narrowing and from nothing else.
fn payload_into(func: &Func, out: &str, bits: &str, want: &HirType) -> Result<String, Diagnostic> {
    Ok(match want {
        HirType::Float { .. } => format!("{out} = bitcast i64 {bits} to double"),
        HirType::Int { signed, .. } => {
            let wide = format!("{out}.d");
            let narrow = if *signed { "fptosi" } else { "fptoui" };
            format!(
                "{wide} = bitcast i64 {bits} to double\n  \
                 {out} = {narrow} double {wide} to {}",
                ty_of(want, func)?
            )
        }
        HirType::Bool => format!("{out} = trunc i64 {bits} to i1"),
        HirType::Managed(_) => format!("{out} = inttoptr i64 {bits} to ptr"),
        other => return Err(refuse(func, &format!("reading back a {other:?}"))),
    })
}

/// The operations that read or write memory.
///
/// Split from the rest because this is the half of the backend that depends on
/// `nts_core::hir::layout` -- every one of these needs to know where
/// something sits, and none of the arithmetic does.
fn memory_operation(
    program: &Emission<'_>,
    small_fixed_arrays: &[bool],
    func: &Func,
    value: ValueId,
    out: &str,
    platform: Platform,
) -> Result<String, Diagnostic> {
    let op = &func.values[value.0 as usize];
    let out = out.to_owned();
    Ok(match &op.kind {
        // Making one is next door: an allocation needs a descriptor, which is
        // data rather than code and the one piece of the runtime a backend has
        // to build.
        OpKind::ObjectNew { .. }
        | OpKind::ArrayNew { .. }
        | OpKind::ClosureStatic
        // A bridge's address is a symbol rather than an allocation, but it is
        // rendered beside the static closure it is derived from, which is where
        // the layout lookup already lives.
        | OpKind::NativeBridge { .. }
        | OpKind::NativeBlock { .. }
        | OpKind::DelegateInvoke { .. }
        | OpKind::Await { .. }
        // `CellReady` belongs with the other two halves of the suspension
        // machine, and was the one kind missing from this list -- so it fell
        // through to "does not render yet" while `suspension` implemented it
        // in full, four functions of `tests/programs/captured-by-reference` away.
        // An implementation nothing routes to reads exactly like one that was
        // never written.
        | OpKind::CellReady { .. }
        | OpKind::Suspend { .. }
        // Routed here as well, and the comment above is why it is said twice: an
        // implementation nothing routes to reads exactly like one that was never
        // written, and this file has had that happen with `Suspend` itself.
        | OpKind::PromiseSubscribe { .. } => {
            return allocation(program, &program.cycle_graph, func, value, &out, platform);
        }
        OpKind::ArrayGet { .. } | OpKind::ArraySet { .. } => {
            return element_access(program, platform, func, value, &out, small_fixed_arrays);
        }
        OpKind::RecordSlot { .. } | OpKind::RecordField { .. } => {
            return record_access(program, platform, func, value, &out);
        }
        OpKind::NativeLocal { .. } | OpKind::NativeMalloc { .. } | OpKind::NativeFree { .. }
        | OpKind::NativePointerBits { .. }
        | OpKind::NativeLoad { .. } | OpKind::NativeStore { .. }
        | OpKind::NativeIndexAddress { .. } | OpKind::NativeFieldAddress { .. }
        | OpKind::NativeBitLoad { .. } | OpKind::NativeBitStore { .. }
        | OpKind::NativeCopy { .. } => {
            return native_memory::operation(func, &op.kind, &op.ty, &out, platform, program.census.is_some());
        }
        OpKind::Length(_) | OpKind::StringUnitAt { .. } => {
            return text_operation(program, func, value, &out, platform);
        }
        OpKind::Retain(_)
        | OpKind::Release(_)
        | OpKind::GlobalGet(_)
        | OpKind::GlobalSet { .. } => {
            return counting_or_global(program, func, value, &out, platform);
        }
        // A field, at the offset this compiler computed.
        //
        // The C backend writes `p->x` and lets clang place it; there is no
        // `p->x` here, so `nts_core::hir::layout` is not merely checked by
        // the `_Static_assert`s it emits -- it is the only thing that knows
        // where the field is. That is the whole reason the placement moved out
        // of the backend.
        //
        // `getelementptr i8` and a byte offset rather than an indexed GEP into
        // a named struct: opaque pointers mean the type is not carried by the
        // value, and a byte offset is exactly what the descriptor's reference
        // map already holds.
        //
        // Two instructions rather than one, because a *constant*
        // `getelementptr` may not name a function-local value and the object
        // always is one. The address gets a name of its own, derived from the
        // value it serves so nothing has to be counted.
        OpKind::FieldGet { object, field } => {
            let (offset, ty) = field_at(program, func, *object, *field, &op.ty)?;
            let at = format!("{out}.at");
            format!(
                "{at} = getelementptr i8, ptr {}, i64 {offset}\n  {}",
                name(*object),
                typed_load(&out, ty, &at)
            )
        }
        // A field every arm of an erased union puts in the same place.
        //
        // **The same load `FieldGet` emits**, with two instructions in front of
        // it to get the pointer out of the erased pair. No arm is tested: the
        // op's precondition is that the arms agree about this field's name,
        // index and representation, so the offset is the same through any of
        // them and the first is as good as the rest. A backend that cannot
        // reinterpret a pointer reads `arms` and emits a test chain instead;
        // see `hir::OpKind::SharedFieldGet`.
        OpKind::SharedFieldGet { value, arms, field } => {
            let first = arms
                .first()
                .ok_or_else(|| refuse(func, "a shared field read over no arms"))?;
            let layout = program
                .layouts
                .iter()
                .find(|layout| layout.types.contains(first))
                .ok_or_else(|| refuse(func, "a shared field read over a type with no layout"))?;
            let placed = nts_core::hir::layout::place(&layout.fields)
                .ok_or_else(|| refuse(func, "an object whose fields cannot be placed"))?;
            let offset = *placed
                .offsets
                .get(*field as usize)
                .ok_or_else(|| refuse(func, "a shared field index outside its layout"))?;
            let ty = ty_of(&op.ty, func)?;
            let (prelude, receiver) = erased_reference(&out, &name(*value));
            format!(
                "{prelude}\n  \
                 {out}.at = getelementptr i8, ptr {receiver}, i64 {offset}\n  \
                 {0}",
                typed_load(&out, ty, &format!("{out}.at"))
            )
        }
        // A field whose index depends on which layout arrived: the chain, called
        // rather than written here. `open_chains` says why it is a call.
        OpKind::OpenFieldGet { .. } | OpKind::OpenFieldSet { .. } => {
            open_chain_op(program, func, op, &out, platform)?
        }
        OpKind::FieldSet {
            object,
            field,
            value,
        } => {
            let stored = func.values[value.0 as usize].ty.clone();
            let (offset, ty) = field_at(program, func, *object, *field, &stored)?;
            let at = format!("{out}.at");
            format!(
                "{at} = getelementptr i8, ptr {}, i64 {offset}\n  {}",
                name(*object),
                typed_store(ty, &name(*value), &at, &at)
            )
        }
        // Everything that touches memory is next door: it is the half of this
        // backend that depends on the layout engine, and keeping it together
        // is what makes that dependency visible.
        other => {
            return Err(refuse(
                func,
                &format!("the operation {other:?}, which this backend does not render yet"),
            ));
        }
    })
}

/// A double, written so that reading it back gives the same value.
///
/// LLVM accepts a decimal literal only when it is exactly representable, and
/// hexadecimal bits otherwise. Writing the bits always would be correct and
/// unreadable; writing decimal always would be wrong. So: decimal for the
/// whole numbers a program is mostly made of, bits for the rest.
fn float_literal(number: f64) -> String {
    if number.is_finite() && number.fract() == 0.0 && number.abs() < 1e15 {
        format!("{number:.1}")
    } else {
        format!("0x{:016X}", number.to_bits())
    }
}

/// Whether overflow of this type wraps rather than being undefined.
///
/// The distinction is C's, and this backend inherits it rather than inventing
/// it: `int32_t` overflow is undefined and `uint32_t` overflow wraps, so the C
/// backend has *always* been compiled under the stronger assumption. Saying so
/// here is what makes the two backends agree; staying silent made this one
/// strictly more conservative than its own oracle, which is a divergence in the
/// direction nobody wants -- the primary backend giving up an optimization the
/// reference implementation already takes.
///
/// Bigint arithmetic is checked separately: its exact result must fit signed
/// 128 bits, and overflow calls the runtime refusal rather than producing
/// poison or a wrapped value. `BigInt` remains signed here because `binary`
/// also uses this predicate to choose signed comparisons.
fn wraps(ty: &HirType) -> bool {
    !matches!(ty, HirType::Int { signed: true, .. } | HirType::BigInt)
}

/// The instruction, and the overflow flag where the type licenses one.
///
/// Which operations carry `nsw` is taken from clang rather than from the
/// standard: `+`, `-`, `*` and unary `-` on a signed type, and nothing else. In
/// particular `<<` does not, even on a signed operand, and `/` and `>>` do not.
/// Reading it off a compiler beats reading it off C11 6.5 and getting one case
/// subtly wrong, for the same reason the signature table is generated.
///
/// There is no `nuw` anywhere, and its absence is the point: unsigned overflow
/// in C is *defined* to wrap, so claiming otherwise would be the one place this
/// backend promised more than the oracle does.
/// A binary operator, and the three that are not one instruction.
///
/// Concatenation and the two extrema are calls; a `bigint` shift is a call
/// because JavaScript's rule is not the machine's. Everything else takes its
/// type from an operand and is trusted: `verify` requires both operands and the
/// result to agree, so there is nothing here to decide -- which is the point.
/// This used to carry C's usual arithmetic conversions, because the IR allowed
/// a `double` and an `i64` to reach one `+` and somebody had to pick. That
/// somebody is the middle end now.
fn arithmetic(
    func: &Func,
    out: &str,
    op: BinOp,
    lhs: ValueId,
    rhs: ValueId,
    platform: Platform,
) -> Result<String, Diagnostic> {
    // Two operators wear the `+` token and this is the other one. The lowering
    // already decided which, from the result type.
    if matches!(op, BinOp::Concat) {
        return Ok(format!(
            "{out} = {runtime_0}",
            runtime_0 = runtime_call::call(
                Site::function(func),
                platform,
                "nts_concat",
                &[
                    Operand::new("ptr", name(lhs)),
                    Operand::new("ptr", name(rhs))
                ]
            )?
        ));
    }
    if matches!(op, BinOp::Shl | BinOp::Shr) && func.values[lhs.0 as usize].ty == HirType::BigInt {
        return wide_shift(func, out, op, lhs, rhs, platform);
    }
    if func.values[lhs.0 as usize].ty == HirType::BigInt
        && let Some(text) = checked_bigint(func, platform, out, op, &name(lhs), &name(rhs))?
    {
        return Ok(text);
    }
    if matches!(op, BinOp::Min | BinOp::Max) {
        return extremum(platform, func, out, op, lhs, rhs);
    }
    let float = matches!(func.values[lhs.0 as usize].ty, HirType::Float { .. });
    if float
        && matches!(
            op,
            BinOp::BitAnd | BinOp::BitOr | BinOp::BitXor | BinOp::Shl | BinOp::Shr | BinOp::UShr
        )
    {
        return float_bitwise(func, platform, out, op, lhs, rhs);
    }
    let ty = ty_of(&func.values[lhs.0 as usize].ty, func)?;
    let unsigned = wraps(&func.values[lhs.0 as usize].ty);
    let instruction = binary(op, float, unsigned, func)?;
    if matches!(op, BinOp::Shl | BinOp::Shr | BinOp::UShr) {
        return Ok(int32_shift(out, instruction, ty, unsigned, lhs, rhs));
    }
    Ok(format!(
        "{out} = {instruction} {ty} {}, {}",
        name(lhs),
        name(rhs)
    ))
}

/// JavaScript's shifts on an integer, at the width they are defined at.
///
/// `<<`, `>>` and `>>>` take their left operand as 32 bits and their count
/// modulo 32, whatever holds them, and C's `nts_shl`, `nts_shr` and `nts_ushr`
/// say so by taking `int32_t` and masking. This emitted the bare instruction at
/// the operand's width instead, and LLVM's shift by the width or more is
/// poison: `4294967295 >>> -32.1` arrives as `lshr i64 4294967295, -32`, which
/// is 4294967295 in node. So both operands become 32 bits -- truncated from
/// wider, extended by their own signedness from narrower -- the count is
/// masked, and the result goes back to the slot: sign-extended where it is
/// `<<`'s and `>>`'s int32, zero-extended where it is `>>>`'s uint32.
fn int32_shift(
    out: &str,
    instruction: &str,
    ty: &str,
    unsigned: bool,
    lhs: ValueId,
    rhs: ValueId,
) -> String {
    let bits: u32 = ty.trim_start_matches('i').parse().unwrap_or(32);
    let to32 = |value: String, tag: &str, text: &mut String| -> String {
        if bits == 32 {
            return value;
        }
        let conversion = if bits > 32 {
            "trunc"
        } else if unsigned {
            "zext"
        } else {
            "sext"
        };
        let _ = write!(text, "{out}.{tag} = {conversion} {ty} {value} to i32\n  ");
        format!("{out}.{tag}")
    };
    let mut text = String::new();
    let left = to32(name(lhs), "a", &mut text);
    let count = to32(name(rhs), "b", &mut text);
    let _ = write!(text, "{out}.n = and i32 {count}, 31\n  ");
    if bits == 32 {
        let _ = write!(text, "{out} = {instruction} i32 {left}, {out}.n");
        return text;
    }
    let back = if bits < 32 {
        "trunc"
    } else if instruction == "lshr" {
        "zext"
    } else {
        "sext"
    };
    let _ = write!(
        text,
        "{out}.r = {instruction} i32 {left}, {out}.n\n  {out} = {back} i32 {out}.r to {ty}"
    );
    text
}

/// Branch to the one runtime owner of the bigint overflow refusal. These
/// inline labels are also read by `function` when it derives phi predecessors.
fn bigint_overflow_guard(
    func: &Func,
    platform: Platform,
    out: &str,
    condition: &str,
) -> Result<String, Diagnostic> {
    let label = out.trim_start_matches('%');
    Ok(format!(
        "br i1 {condition}, label {out}.no, label {out}.ok\n\
         {label}.no:\n  {runtime_0}\n  unreachable\n\
         {label}.ok:",
        runtime_0 = runtime_call::call(Site::function(func), platform, "nts_bigint_overflow", &[])?
    ))
}
/// Signed checked arithmetic, with no runtime call on the ordinary path.
fn checked_bigint(
    func: &Func,
    platform: Platform,
    out: &str,
    op: BinOp,
    left: &str,
    right: &str,
) -> Result<Option<String>, Diagnostic> {
    let intrinsic = match op {
        BinOp::Add => "sadd",
        BinOp::Sub => "ssub",
        BinOp::Mul => "smul",
        BinOp::Div | BinOp::Rem => {
            let check = format!(
                "{out}.min = icmp eq i128 {left}, {}\n  \
                 {out}.minusone = icmp eq i128 {right}, -1\n  \
                 {out}.overflow = and i1 {out}.min, {out}.minusone\n  ",
                i128::MIN
            );
            return Ok(Some(if op == BinOp::Rem {
                // min % -1 is exactly zero. Substituting 1 for that divisor
                // makes the operation defined before computing the result.
                format!(
                    "{check}{out}.divisor = select i1 {out}.overflow, i128 1, i128 {right}\n  \
                     {out} = srem i128 {left}, {out}.divisor"
                )
            } else {
                format!(
                    "{check}{}\n  {out} = sdiv i128 {left}, {right}",
                    bigint_overflow_guard(func, platform, out, &format!("{out}.overflow"))?
                )
            }));
        }
        _ => return Ok(None),
    };
    Ok(Some(format!(
        "{out}.checked = call {{ i128, i1 }} @llvm.{intrinsic}.with.overflow.i128(i128 {left}, i128 {right})\n  \
         {out} = extractvalue {{ i128, i1 }} {out}.checked, 0\n  \
         {out}.overflow = extractvalue {{ i128, i1 }} {out}.checked, 1\n  {}",
        bigint_overflow_guard(func, platform, out, &format!("{out}.overflow"))?
    )))
}

/// A bitwise operator whose operands are held as doubles.
///
/// `x | 0` is an integer operation on a value the *representation* left in a
/// double, which happens whenever the surrounding expression stayed floating
/// point -- `n === 0 ? 0 / 0 : n | 0` is the shape, because the other arm can be
/// NaN so the join is a double.
///
/// The C backend has spelled this since it was written: `(double)((int32_t)a |
/// (int32_t)b)`. This one refused it, so a program the C lane compiled was
/// declined here with "the operator `BitOr` on this representation" -- found by
/// `tests/programs/module-numbers`, which is the first example to put a `| 0` in a
/// branch beside a NaN.
///
/// **Not `fptosi`.** This used to say "`fptosi` is exact here for the same
/// reason C's cast is: JavaScript's `|` applies `ToInt32` to both operands
/// first, so what reaches this is an integral value widened to a double".
/// Integral it is; in range it is not. `4294967295.0` reaches here from
/// `ToUint32`, and `fptosi` of a value outside `i32` is **poison** in LLVM,
/// exactly as C's cast is undefined and the JVM's `d2i` saturates. All three
/// backends carried the same argument, each citing another, and C and the JVM
/// answered `0` and `134217727` where node says `268435455`.
///
/// `nts_to_int32_fn` is ECMAScript's conversion --- wrap modulo 2^32 --- and it
/// is a real call rather than an instruction precisely because no target has
/// this as one.
///
/// **Shifts arrive too, and used to be declined.** `NTS3001 the operator UShr
/// on this representation` was honest and meant a program the other two lanes
/// compiled did not render here. They are spelled inline rather than through a
/// helper: JavaScript masks the count to five bits, which is an `and i32 …, 31`
/// and removes the poison LLVM's `shl` has past the width. `>>>` answers a
/// `uint32`, so it widens with `uitofp` where the others use `sitofp`.
fn float_bitwise(
    func: &Func,
    platform: Platform,
    out: &str,
    op: BinOp,
    lhs: ValueId,
    rhs: ValueId,
) -> Result<String, Diagnostic> {
    let instruction = match op {
        BinOp::BitAnd => "and",
        BinOp::BitOr => "or",
        BinOp::BitXor => "xor",
        BinOp::Shl => "shl",
        BinOp::Shr => "ashr",
        _ => "lshr",
    };
    let shift = matches!(op, BinOp::Shl | BinOp::Shr | BinOp::UShr);
    let count = if shift {
        format!("{out}.c = and i32 {out}.r, 31\n  ")
    } else {
        String::new()
    };
    let right = if shift {
        format!("{out}.c")
    } else {
        format!("{out}.r")
    };
    // `>>>` is the one bitwise result that is a `uint32` rather than an `int32`.
    let widen = if matches!(op, BinOp::UShr) {
        "uitofp"
    } else {
        "sitofp"
    };
    Ok(format!(
        "{out}.l = {runtime_0}\n  \
         {out}.r = {runtime_1}\n  \
         {count}{out}.v = {instruction} i32 {out}.l, {right}\n  \
         {out} = {widen} i32 {out}.v to double",
        runtime_0 = runtime_call::call(
            Site::function(func),
            platform,
            "nts_to_int32_fn",
            &[Operand::new("double", name(lhs))]
        )?,
        runtime_1 = runtime_call::call(
            Site::function(func),
            platform,
            "nts_to_int32_fn",
            &[Operand::new("double", name(rhs))]
        )?
    ))
}
/// A `bigint` shift, which is not a machine shift.
///
/// JavaScript reverses the direction for a negative count and saturates for one
/// at or past the width, where LLVM's `shl` and `ashr` are *poison*. So the
/// runtime spells the rule and both backends call it -- emitting the
/// instruction rendered a module that compiled and then disagreed with node on
/// 28 cases of `tests/programs/bigint`.
///
/// `>>>` has no `bigint` form: JavaScript throws for it, so there is nothing
/// here to route.
fn wide_shift(
    func: &Func,
    out: &str,
    op: BinOp,
    lhs: ValueId,
    rhs: ValueId,
    platform: Platform,
) -> Result<String, Diagnostic> {
    let helper = if matches!(op, BinOp::Shl) {
        "nts_bigint_shl"
    } else {
        "nts_bigint_shr"
    };
    if indirect::applies(platform) {
        // Win64's C takes each `__int128` as a pointer to a copy and hands one
        // back in XMM0.
        let mut lines = Vec::new();
        let left = indirect::argument("i128", &name(lhs), 0, &mut lines);
        let right = indirect::argument("i128", &name(rhs), 1, &mut lines);
        lines.push(format!(
            "{out}.v = {}",
            runtime_call::call(Site::function(func), platform, helper, &[left, right])?
        ));
        lines.push(format!("{out} = bitcast <2 x i64> {out}.v to i128"));
        return Ok(lines.join("\n  "));
    }
    Ok(format!(
        "{out} = {}",
        runtime_call::call(
            Site::function(func),
            platform,
            helper,
            &[
                Operand::new("i128", name(lhs)),
                Operand::new("i128", name(rhs))
            ]
        )?
    ))
}

/// `Math.min` and `Math.max`, which are not one instruction in either backend.
///
/// Two integers cannot be NaN and have no second zero, so the whole reason the
/// helper exists is absent and a comparison will do -- the same split the C
/// backend makes, and the same reason it makes it. Anything else is a call,
/// because `llvm.minnum` returns the operand that is *not* NaN where JavaScript
/// propagates it, and is free to ignore the sign of a zero where `1 / -0` is
/// still not `1 / 0`.
fn extremum(
    platform: Platform,
    func: &Func,
    out: &str,
    op: BinOp,
    lhs: ValueId,
    rhs: ValueId,
) -> Result<String, Diagnostic> {
    let ty = ty_of(&func.values[lhs.0 as usize].ty, func)?;
    let smallest = matches!(op, BinOp::Min);
    let integers = matches!(func.values[lhs.0 as usize].ty, HirType::Int { .. })
        && matches!(func.values[rhs.0 as usize].ty, HirType::Int { .. });
    if !integers {
        let helper = if smallest { "nts_min_fn" } else { "nts_max_fn" };
        return Ok(format!(
            "{out} = {}",
            runtime_call::call(
                Site::function(func),
                platform,
                helper,
                &[
                    Operand::new("double", name(lhs)),
                    Operand::new("double", name(rhs))
                ]
            )?
        ));
    }
    let signed = matches!(
        func.values[lhs.0 as usize].ty,
        HirType::Int { signed: true, .. }
    );
    let test = match (smallest, signed) {
        (true, true) => "slt",
        (true, false) => "ult",
        (false, true) => "sgt",
        (false, false) => "ugt",
    };
    Ok(format!(
        "{out}.c = icmp {test} {ty} {0}, {1}\n  {out} = select i1 {out}.c, {ty} {0}, {ty} {1}",
        name(lhs),
        name(rhs)
    ))
}

/// A floating-point `%` over two `i32`s, as their integer remainder: the rule
/// [`nts_core::hir::specialize::integral_remainder`] states and the C runtime's
/// `nts_rem_i32` spells, here without a branch. A divisor of 0 or -1 divides by
/// 1 instead -- `srem` by zero is undefined, and so is `i32::MIN` by -1 -- and
/// the selects put NaN back for the zero and `-0` for a zero remainder of a
/// negative dividend.
fn integral_remainder(func: &Func, op: &nts_core::hir::Op, out: &str) -> Option<String> {
    let (a, b) = nts_core::hir::specialize::integral_remainder(func, op)?;
    let (a, b) = (name(a), name(b));
    Some(format!(
        "{out}.z = icmp eq i32 {b}, 0\n  \
         {out}.m = icmp eq i32 {b}, -1\n  \
         {out}.g = or i1 {out}.z, {out}.m\n  \
         {out}.d = select i1 {out}.g, i32 1, i32 {b}\n  \
         {out}.r = srem i32 {a}, {out}.d\n  \
         {out}.f = sitofp i32 {out}.r to double\n  \
         {out}.e = icmp eq i32 {out}.r, 0\n  \
         {out}.n = icmp slt i32 {a}, 0\n  \
         {out}.s = and i1 {out}.e, {out}.n\n  \
         {out}.v = select i1 {out}.s, double {negative_zero}, double {out}.f\n  \
         {out} = select i1 {out}.z, double {nan}, double {out}.v",
        negative_zero = float_literal(-0.0),
        nan = float_literal(f64::NAN),
    ))
}

fn binary(op: BinOp, float: bool, unsigned: bool, func: &Func) -> Result<&'static str, Diagnostic> {
    Ok(match (op, float) {
        // **Integer `+`, `-` and `*` wrap, signed or not**, as the C backend's
        // `wrapping_arithmetic` writes them. These carried `nsw` for every
        // signed type, a promise that they never overflow, and the program
        // does not keep it: `narrow::narrow_truncated` computes a `| 0` chain
        // at 32 bits precisely because it is meant to wrap. clang kept the
        // promise -- `icmp sgt (add nsw h, 1), h` folded to `true` -- and
        // `tests/outcomes/a-wrapping-add-compared-with-its-operand-llvm` counted
        // 10 where node and C count 9. Where an operation provably cannot
        // overflow is a fact core has to state, for both backends at once.
        (BinOp::Add, true) => "fadd",
        (BinOp::Add, false) => "add",
        (BinOp::Sub, true) => "fsub",
        (BinOp::Sub, false) => "sub",
        (BinOp::Mul, true) => "fmul",
        (BinOp::Mul, false) => "mul",
        (BinOp::Div, true) => "fdiv",
        // LLVM's integer types carry no sign, so the *instruction* is where the
        // signedness has to be said -- and these six said "signed" whatever the
        // IR held. `bytes` computes `(a + data[i]) % 65521` on a `u32` and got
        // `srem`, which clang cannot turn into the multiply-and-shift an
        // unsigned remainder by a constant becomes: 686us against the C
        // backend's 423us on the same HIR.
        //
        // The slowness is the cheap half. `srem` and `urem` *disagree* above
        // 2^31, as do `slt` and `ult`, so this was a wrong answer waiting for a
        // program that reached one. Nothing in the corpus does, which is why
        // nothing caught it.
        (BinOp::Div, false) if unsigned => "udiv",
        (BinOp::Div, false) => "sdiv",
        (BinOp::Rem, true) => "frem",
        (BinOp::Rem, false) if unsigned => "urem",
        (BinOp::Rem, false) => "srem",
        // `ordered` comparisons, which answer false when either side is NaN --
        // which is what JavaScript's relational operators do.
        (BinOp::Lt, true) => "fcmp olt",
        (BinOp::Le, true) => "fcmp ole",
        (BinOp::Gt, true) => "fcmp ogt",
        (BinOp::Ge, true) => "fcmp oge",
        (BinOp::Eq, true) => "fcmp oeq",
        (BinOp::Ne, true) => "fcmp une",
        // And the same for the relations. `i1` makes it plainest: `slt` reads a
        // `true` as -1, so an unsigned comparison is not an optimization here
        // but the only correct spelling.
        (BinOp::Lt, false) if unsigned => "icmp ult",
        (BinOp::Lt, false) => "icmp slt",
        (BinOp::Le, false) if unsigned => "icmp ule",
        (BinOp::Le, false) => "icmp sle",
        (BinOp::Gt, false) if unsigned => "icmp ugt",
        (BinOp::Gt, false) => "icmp sgt",
        (BinOp::Ge, false) if unsigned => "icmp uge",
        (BinOp::Ge, false) => "icmp sge",
        (BinOp::Eq, false) => "icmp eq",
        (BinOp::Ne, false) => "icmp ne",
        (BinOp::BitAnd, false) => "and",
        (BinOp::BitOr, false) => "or",
        (BinOp::BitXor, false) => "xor",
        (BinOp::Shl, false) => "shl",
        (BinOp::Shr, false) => "ashr",
        (BinOp::UShr, false) => "lshr",
        _ => {
            return Err(refuse(
                func,
                &format!("the operator {op:?} on this representation"),
            ));
        }
    })
}

/// One argument, at the type the runtime declares for it.
///
/// The conversions C performs silently at a call, written out. Only the pairs
/// that actually occur: a tag handed over as a double and wanted as a
/// `uint32_t`, a length the other way, an index narrowed. Anything else is
/// refused, because a silent conversion is what caused this.
fn converted(
    into: &str,
    have: &str,
    want: &str,
    from: &str,
    func: &Func,
) -> Result<String, Diagnostic> {
    let instruction = match (have, want) {
        ("double", "i32" | "i64" | "i16" | "i8") => "fptoui",
        ("i32" | "i64" | "i16" | "i8", "double") => "uitofp",
        ("i64", "i32") | ("i32" | "i64", "i16" | "i8") | ("i16", "i8") => "trunc",
        // A narrower unsigned value into a wider slot, `i1` included: a bool is
        // one unsigned bit and widens the way an unsigned integer does. A code
        // unit is a `uint16_t` and widens the same way, which is what a string
        // read needs when specialization has narrowed its result.
        ("i32" | "i1" | "i16" | "i8", "i64") | ("i1" | "i16" | "i8", "i32") | ("i8", "i16") => {
            "zext"
        }
        _ => {
            return Err(refuse(
                func,
                &format!("an argument of {have} where the runtime declares {want}"),
            ));
        }
    };
    Ok(format!("{into} = {instruction} {have} {from} to {want}"))
}

/// The instruction that turns one representation into another.
///
/// Named per direction rather than derived, because getting one of these
/// backwards is a wrong answer that compiles: `sitofp` where `uitofp` belongs
/// reads 4294967295 as -1.
/// Whether a value crosses a bridge between C and a compiled function as it
/// is: the same type, or one pointer as another -- the same address, as C's
/// cast says (a `GListStore *` a callback makes, where C declared the
/// `GListModel *` it implements). Every bridge asks this one question, in
/// both directions, so an argument and an answer cannot disagree on it.
///
/// It answers for *native* pointers only, whose pointee C has no opinion
/// on. A managed value is not one address under two names -- an
/// `NtsString *` where the other side declares an `NtsValue` is a pointer
/// against a tagged pair -- so a managed arm here would pass one as the
/// other, and so would asking this anywhere but at a bridge.
fn passes_as_is(from: &HirType, to: &HirType) -> bool {
    from == to
        || matches!(
            (from, to),
            (HirType::NativePointer(_), HirType::NativePointer(_))
        )
}

/// A conversion **to** `bool`, which is a comparison rather than a cast.
///
/// Every other conversion is one instruction with a `to` clause, so this one
/// cannot go in [`conversion`]'s table at all. The C backend writes `(bool)v`,
/// which the standard defines as `v != 0`; this is the same conversion spelled
/// the way LLVM spells it rather than a second opinion about what it means.
///
/// `une` and not `one`, so `NaN` is true, because `NaN != 0` is true in C and
/// the backend that already worked is the one to agree with. Nothing reaches
/// here with a `NaN` in practice — the conversion arises where a promise whose
/// payload is a `boolean` round-trips through its frame slot, which holds `0.0`
/// or `1.0` — but two backends have to answer alike for the value that does
/// arrive *and* the one that could.
fn is_not_zero(out: &str, from: &HirType, from_ty: &str, operand: &str) -> String {
    let (compare, zero) = if matches!(from, HirType::Float { .. }) {
        ("fcmp une", "0.0")
    } else {
        ("icmp ne", "0")
    };
    format!("{out} = {compare} {from_ty} {operand}, {zero}")
}

fn conversion(from: &HirType, to: &HirType, func: &Func) -> Result<&'static str, Diagnostic> {
    Ok(match (from, to) {
        (HirType::Int { signed: true, .. } | HirType::BigInt, HirType::Float { .. }) => "sitofp",
        // A bool is one unsigned bit, so it converts the way an unsigned
        // integer does -- the same instruction for the same reason, not two
        // cases that happen to agree.
        (HirType::Int { signed: false, .. } | HirType::Bool, HirType::Float { .. }) => "uitofp",
        // `BigInt` is `__int128` and signed, and it is *not* `HirType::Int`, so
        // it has to be named here or the conversion is refused outright. The C
        // backend writes `(__int128)x`, which truncates toward zero exactly as
        // `fptosi` does.
        (HirType::Float { .. }, HirType::Int { signed: true, .. } | HirType::BigInt) => "fptosi",
        (HirType::Float { .. }, HirType::Int { signed: false, .. }) => "fptoui",
        (HirType::Float { bits: 32 }, HirType::Float { bits: 64 }) => "fpext",
        (HirType::Float { bits: 64 }, HirType::Float { bits: 32 }) => "fptrunc",
        // A bool widens into a `bigint` the same way and for the same reason it
        // widens into any integer: it is one unsigned bit, so `BigInt(true)` is
        // `1n`. Named separately only because `BigInt` is its own `HirType`
        // rather than a wide `Int` -- which is what keeps `1n << 40n` from
        // masking its shift count to five.
        (HirType::Bool, HirType::Int { .. } | HirType::BigInt) => "zext",
        // Widening reads the *source's* signedness, not the destination's. A
        // `uint8_t` becoming an `int32_t` is `zext`: bytes 128..255 are 128..255
        // and not negatives, however the slot they land in is spelled.
        //
        // This asked the destination, which was unreachable while every integer
        // conversion went through `f64` on its way -- and wrong the moment
        // `simplify` learned to collapse that detour. `benchmarks/cases/bytes`
        // answered -131008 where node answered 1090394752.
        (
            HirType::Int {
                bits: from,
                signed: from_signed,
            },
            HirType::Int { bits: to, .. },
        ) => {
            if from > to {
                "trunc"
            } else if *from_signed {
                "sext"
            } else {
                "zext"
            }
        }
        // A native 64-bit integer and the bigint a program holds it in. The ABI
        // stays `i64`; `BigInt` is the wider `i128` the source value lives in,
        // so one direction widens and the other truncates.
        //
        // **Widening reads the source's signedness**, which is the whole point:
        // `UINT64_MAX` must become 18446744073709551615, not -1. `zext` for an
        // unsigned source, `sext` for a signed one -- the same rule the integer
        // arm above states, and the reason this is not folded into it is that
        // `BigInt` is its own `HirType` rather than a wide `Int`.
        (
            HirType::Int {
                signed: from_signed,
                ..
            },
            HirType::BigInt,
        ) => {
            if *from_signed {
                "sext"
            } else {
                "zext"
            }
        }
        // And back: the low 64 bits, which is `BigInt.asIntN(64, x)` for a
        // signed destination and `asUintN` for an unsigned one. Both are the
        // same instruction -- what differs is how the bits are read afterwards,
        // and that is the destination's business.
        (HirType::BigInt, HirType::Int { .. }) => "trunc",
        _ => {
            return Err(refuse(
                func,
                &format!("a conversion from {from:?} to {to:?}"),
            ));
        }
    })
}

/// `ToInt32` and `ToUint32`, which are a reduction and then a widening.
///
/// Lifted out of `unary` for its length rather than for its shape: the two
/// steps are one operation and splitting them further would separate the
/// coercion from the sign it establishes.
fn coercion(
    platform: Platform,
    func: &Func,
    out: &str,
    value: ValueId,
    op: UnOp,
    operand: ValueId,
) -> Result<String, Diagnostic> {
    let ty = ty_of(&func.value(operand).ty, func)?;
    let float = matches!(func.value(operand).ty, HirType::Float { .. });
    Ok({
        // LLVM's integer types carry no sign, so both coercions land in
        // `i32` and only the *widening* differs: `sext` keeps a negative
        // number negative, `zext` does not.
        let signed = matches!(op, UnOp::ToInt32);
        let want = ty_of(&func.values[value.0 as usize].ty, func)?;
        // The coercion *is* a reduction to thirty-two bits, so that happens
        // first -- and then the result goes into whatever slot the middle
        // end gave it, which is not always a thirty-two bit one.
        //
        // Producing `i32` and calling it the result's type made a value
        // whose emitted width disagreed with its recorded one. Nothing
        // complained at the definition; every later reader converted from
        // the width the HIR claimed, and `%v22`, an `i32`, was truncated
        // from `i64`. One hardcoded type, and the module stopped verifying
        // several instructions away from the cause.
        let reduced = if want == "i32" {
            out.to_owned()
        } else {
            format!("{out}.n")
        };
        let reduce = if float {
            // A genuine double: the ten-instruction reduction the runtime
            // spells out, called rather than reproduced. Inlining it here
            // would be a second implementation of ToInt32 to keep in step
            // with the first, and the differential would only find the
            // difference after it shipped.
            let helper = if signed {
                "nts_to_int32_fn"
            } else {
                "nts_to_uint32_fn"
            };
            format!(
                "{reduced} = {}",
                runtime_call::call(
                    Site::function(func),
                    platform,
                    helper,
                    &[Operand::new("double", name(operand))]
                )?
            )
        } else {
            let HirType::Int { bits, .. } = func.values[operand.0 as usize].ty else {
                return Err(refuse(func, "a width-changing coercion of a non-integer"));
            };
            match bits.cmp(&32) {
                std::cmp::Ordering::Greater => {
                    format!("{reduced} = trunc {ty} {} to i32", name(operand))
                }
                // Already thirty-two bits: the reinterpretation is free and
                // LLVM's types carry no sign, so there is nothing to emit.
                std::cmp::Ordering::Equal => {
                    format!("{reduced} = add {ty} {}, 0", name(operand))
                }
                std::cmp::Ordering::Less if signed => {
                    format!("{reduced} = sext {ty} {} to i32", name(operand))
                }
                std::cmp::Ordering::Less => {
                    format!("{reduced} = zext {ty} {} to i32", name(operand))
                }
            }
        };
        if want == "i32" {
            reduce
        } else {
            // The widening keeps the sign the coercion just established:
            // a `ToInt32` result is signed and a `ToUint32` result is not.
            // Backwards here reads 4294967295 as -1.
            let land = match want {
                "i64" if signed => "sext",
                "i64" => "zext",
                "i16" | "i8" => "trunc",
                "double" if signed => "sitofp",
                "double" => "uitofp",
                _ => {
                    return Err(refuse(
                        func,
                        &format!("a thirty-two bit coercion landing in {want}"),
                    ));
                }
            };
            format!("{reduce}\n  {out} = {land} i32 {reduced} to {want}")
        }
    })
}

/// Rounding an integer, which changes nothing — at *which* type.
///
/// The result may be a `double` where the operand is an `i32`:
/// `Math.trunc(n).toString(16)` on a whole `n` gives the parameter an `i32`
/// signature, and the HIR still types the rounded value `f64` because that is
/// what `nts_number_to_string_radix` takes. An `add i32` identity there kept the
/// integer type and the call read it as a double — `'%v1' defined with type
/// 'i32' but expected 'double'`, which clang rejects.
///
/// **The `Float` arm of [`unary`] is this same fact from the other side**, and
/// says so: the *result* may be an integer even where the operand is not. Both
/// directions need the conversion written down, and only one of them had it. The
/// C backend needs neither, because assigning to a declared local is the
/// conversion there.
fn rounding_identity(
    func: &Func,
    value: ValueId,
    operand: ValueId,
    out: &str,
    ty: &str,
) -> Result<String, Diagnostic> {
    let from = &func.values[operand.0 as usize].ty;
    let to = &func.values[value.0 as usize].ty;
    let want = ty_of(to, func)?;
    if ty == want {
        return Ok(format!("{out} = add {ty} {}, 0", name(operand)));
    }
    // Specialization can change the integer width too. Its source's
    // signedness selects extension, exactly as for an explicit Convert.
    let instruction = conversion(from, to, func)?;
    Ok(format!(
        "{out} = {instruction} {ty} {} to {want}",
        name(operand)
    ))
}

#[expect(
    clippy::too_many_lines,
    reason = "one dispatch for unary operations with their checked runtime calls"
)]
fn unary(
    func: &Func,
    out: &str,
    value: ValueId,
    op: UnOp,
    operand: ValueId,
    platform: Platform,
) -> Result<String, Diagnostic> {
    let ty = ty_of(&func.values[operand.0 as usize].ty, func)?;
    let float = matches!(func.values[operand.0 as usize].ty, HirType::Float { .. });
    Ok(match op {
        UnOp::Neg if float => format!("{out} = fneg {ty} {}", name(operand)),
        UnOp::Neg if func.values[operand.0 as usize].ty == HirType::BigInt => {
            checked_bigint(func, platform, out, BinOp::Sub, "0", &name(operand))?
                .unwrap_or_else(|| unreachable!("subtraction has a checked bigint form"))
        }
        // `sub nsw 0, x` on a signed type, which is what clang emits for
        // `-a` -- and it is a real promise rather than a formality, because
        // negating `INT32_MIN` is exactly the case it excludes.
        UnOp::Neg => {
            let flag = if wraps(&func.values[operand.0 as usize].ty) {
                ""
            } else {
                " nsw"
            };
            format!("{out} = sub{flag} {ty} 0, {}", name(operand))
        }
        UnOp::Not => format!("{out} = xor i1 {}, true", name(operand)),
        // An integer, a `bigint` and a reference are all "not the zero value".
        // A double additionally has to exclude NaN, which is falsy and which a
        // plain inequality would call true, since every comparison with a NaN
        // is false -- `fcmp one` is *ordered* and not equal, which is exactly
        // both conditions. And a string is falsy when absent *or* empty, which
        // is a short circuit and so a call.
        UnOp::Truthy => match &func.values[operand.0 as usize].ty {
            HirType::Managed(nts_core::hir::ManagedType::String) => format!(
                "{out} = {runtime_0}",
                runtime_0 = runtime_call::call(
                    Site::function(func),
                    platform,
                    "nts_string_truthy",
                    &[Operand::new("ptr", name(operand))]
                )?
            ),
            HirType::Managed(_) | HirType::NativePointer(_) => {
                format!("{out} = icmp ne ptr {}, null", name(operand))
            }
            HirType::Int { .. } | HirType::BigInt => {
                format!("{out} = icmp ne {ty} {}, 0", name(operand))
            }
            HirType::Bool => format!("{out} = add i1 {}, 0", name(operand)),
            // An erased value carries which of those it is, so the rule is a
            // switch on the tag rather than a comparison -- and it lives in the
            // runtime, because spelling the whole of JavaScript truthiness at
            // every site that tests one is what the C backend also declines to
            // do.
            //
            // Without this arm the fall-through emitted `fcmp one { i32, i64 }
            // %v, 0.0`, which is a floating-point comparison of a struct
            // against a float. clang said "floating point constant invalid for
            // type", and three examples could not be built through this
            // backend.
            HirType::Erased => {
                let mut lines = Vec::new();
                let argument = erased_argument(platform, &name(operand), out, 0, &mut lines);
                lines.push(format!(
                    "{out} = {}",
                    runtime_call::call(
                        Site::function(func),
                        platform,
                        "nts_value_truthy_fn",
                        &argument
                    )?
                ));
                lines.join("\n  ")
            }
            _ => format!("{out} = fcmp one {ty} {}, 0.0", name(operand)),
        },
        // The *result* may be an integer even where the operand is not, as the
        // rounding arm below says: specialization proves the magnitude whole
        // and in range and types it so, and `fabs` still answers a double. The
        // conversion is written down here as it is there. Reached once a
        // comparison stopped joining constants (`hir::specialize`), which let
        // `Math.abs(digits) > 0` in `tests/programs/a-tofixed-digit-count-is-truncated`
        // specialize: "defined with type 'double' but expected 'i32'".
        UnOp::Abs if float => {
            // The arm64 runtime tables declare this intrinsic, so the call is
            // checked against that declaration wherever one exists.
            let fabs = runtime_call::external(
                Site::function(func),
                platform,
                "llvm.fabs.f64",
                "double",
                &[Operand::new(ty, name(operand))],
            )?;
            match &func.values[value.0 as usize].ty {
                HirType::Int { bits, signed } => {
                    let convert = if *signed { "fptosi" } else { "fptoui" };
                    format!("{out}.a = {fabs}\n  {out} = {convert} double {out}.a to i{bits}")
                }
                _ => format!("{out} = {fabs}"),
            }
        }
        // The same ones the C backend answers without a library call: an
        // integer is already rounded, and its magnitude is an intrinsic rather
        // than a `fabs` around two conversions.
        //
        // At the *result's* width, not the operand's. `Math.abs` of an `i32`
        // does not fit one -- the middle end knows that and gives the result a
        // wider slot -- so taking the magnitude at the operand's width and
        // calling the answer the result is the mistake `ToInt32` documents
        // below, and it fails several instructions away from here.
        UnOp::Abs => {
            let want = ty_of(&func.values[value.0 as usize].ty, func)?;
            if want == ty {
                format!(
                    "{out} = call {ty} @llvm.abs.{ty}({ty} {}, i1 false)",
                    name(operand)
                )
            } else {
                let signed = matches!(
                    func.values[operand.0 as usize].ty,
                    HirType::Int { signed: true, .. }
                );
                let ext = if signed { "sext" } else { "zext" };
                format!(
                    "{out}.w = {ext} {ty} {} to {want}\n  {out} = call {want} @llvm.abs.{want}({want} {out}.w, i1 false)",
                    name(operand)
                )
            }
        }
        UnOp::Floor | UnOp::Ceil | UnOp::Trunc | UnOp::Round
            if matches!(func.values[operand.0 as usize].ty, HirType::Int { .. }) =>
        {
            // Rounding an integer changes nothing, so this is an identity --
            // but an identity **at which type**. The result may be a `double`
            // where the operand is an `i32`: `Math.trunc(n).toString(16)` on a
            // whole `n` gives the parameter an `i32` signature, and the HIR
            // still types the rounded value `f64` because that is what
            // `nts_number_to_string_radix` takes. `add i32` kept the integer
            // type and the call read it as a double -- `'%v1' defined with
            // type 'i32' but expected 'double'`, which clang rejects.
            //
            // **The arm below is this same fact from the other side**, and says
            // so: "the *result* may be an integer even where the operand is
            // not". Both directions need the conversion written down and only
            // one of them had it. The C backend needs neither, because
            // assigning to a declared local is the conversion there.
            rounding_identity(func, value, operand, out, ty)?
        }
        // A genuine double. Three are intrinsics; `Math.round` is a call,
        // because JavaScript rounds a half toward positive infinity and C
        // rounds it away from zero -- and because the runtime's definition
        // also settles a value already integral near 2^53 and the negative
        // zero that [-0.5, 0) produces. Reproducing that here would be a
        // second implementation to keep in step with the first.
        // The conversion truncates by itself.
        UnOp::Trunc if matches!(func.value(value).ty, HirType::Int { .. }) => {
            return representation_change(platform, func, value, operand, out);
        }
        UnOp::Floor | UnOp::Ceil | UnOp::Trunc | UnOp::Round => {
            let intrinsic = match op {
                UnOp::Floor => "@llvm.floor.f64",
                UnOp::Ceil => "@llvm.ceil.f64",
                UnOp::Trunc => "@llvm.trunc.f64",
                _ => "@nts_round_fn",
            };
            // The *result* may be an integer even where the operand is not:
            // specialization proves a rounded value fits one and types it so.
            // The intrinsic still answers a double, so the conversion has to be
            // written down -- the C backend gets it from assigning to an
            // `int32_t` and there is no such thing here.
            //
            // Without it `Math.floor(x / 65536)` emitted a `double` and the
            // next instruction read it as an `i32`: "defined with type 'double'
            // but expected 'i32'", and `tests/programs/mathops` could not be built
            // through this backend at all.
            let rounded_call = runtime_call::external(
                Site::function(func),
                platform,
                intrinsic.trim_start_matches('@'),
                "double",
                &[Operand::new("double", name(operand))],
            )?;
            if let HirType::Int { bits, .. } = &func.values[value.0 as usize].ty {
                let rounded = format!("{out}.r");
                format!("{rounded} = {rounded_call}\n  {out} = fptosi double {rounded} to i{bits}")
            } else {
                format!("{out} = {rounded_call}")
            }
        }
        UnOp::Sqrt => format!(
            "{out} = call double @llvm.sqrt.f64(double {})",
            name(operand)
        ),
        // On this ISA the vectorizer synthesizes a more expensive sequence
        // than the scalar instruction, which also handles zero. The asm reads
        // no memory, so surrounding invariant loads can still be hoisted.
        UnOp::CountLeadingZeros if platform.scalar_lzcnt => format!(
            "{out} = call i32 asm \"lzcntl $1, $0\", \"=r,r,~{{cc}}\"(i32 {}) nounwind memory(none)",
            name(operand)
        ),
        UnOp::CountLeadingZeros => format!(
            "{out} = call i32 @llvm.ctlz.i32(i32 {}, i1 false)",
            name(operand)
        ),
        // ToInt32 and ToUint32 on something already an integer, which is the
        // case specialization exists to produce: reduce modulo 2^32 and
        // reinterpret. The C backend writes `(int32_t)(uint32_t)x` for exactly
        // this and calls the runtime only for a genuine double -- which this
        // slice has no runtime to call, so it says so.
        // A genuine double: the ten-instruction reduction the runtime spells
        // out, called rather than reproduced. Inlining it here would be a
        // second implementation of ToInt32 to keep in step with the first, and
        // the differential would only find the difference after it shipped.
        UnOp::ToInt32 | UnOp::ToUint32 => coercion(platform, func, out, value, op, operand)?,
    })
}

mod native_memory;

/// The foreign counting pairs the program calls, declared -- and for a pair
/// that does not take NULL quietly, the guard every count goes through
/// (`Counting::called`).
/// One `alwaysinline` function per distinct open-field chain in the program.
///
/// **A function rather than instructions in place, and the reason is `phi`.** A
/// block parameter is emitted as a `phi` naming its predecessors' *labels*, and
/// those labels are the HIR block ids. A chain written inline would split its
/// HIR block into several LLVM blocks, so control would leave from a label no
/// successor's `phi` names -- an invalid module, and not one the op could be
/// blamed for. Calling out keeps the chain's branching inside a function of its
/// own, and `alwaysinline` puts the same instructions back where they would
/// have been. The null-guarded counting pairs above are emitted this way for
/// the same reason.
///
/// The name **is** the key: arms, indices and result type, sanitised. Two
/// identical chains in one program therefore share one definition without a
/// table for anyone to keep in step, and two runs of one compiler on one input
/// emit the same names.
/// The call an open field access becomes.
fn open_chain_op(
    program: &Emission<'_>,
    func: &Func,
    op: &nts_core::hir::Op,
    out: &str,
    platform: Platform,
) -> Result<String, Diagnostic> {
    match &op.kind {
        OpKind::OpenFieldGet { object, arms } => {
            let ty = ty_of(&op.ty, func)?;
            open_chain_call(program, func, arms, ty, false, platform)?;
            Ok(format!(
                "{out} = {}",
                runtime_call::external_quoted(
                    Site::function(func),
                    platform,
                    &open_chain_name(arms, ty, false),
                    ty,
                    &[Operand::new(ERASED_TYPE, name(*object))]
                )?
            ))
        }
        OpKind::OpenFieldSet {
            object,
            arms,
            value,
        } => {
            let ty = ty_of(&func.values[value.0 as usize].ty, func)?;
            open_chain_call(program, func, arms, ty, true, platform)?;
            runtime_call::external_quoted(
                Site::function(func),
                platform,
                &open_chain_name(arms, ty, true),
                "void",
                &[
                    Operand::new(ERASED_TYPE, name(*object)),
                    Operand::new(ty, name(*value)),
                ],
            )
        }
        _ => Err(refuse(
            func,
            "an open field access this dispatch did not recognise",
        )),
    }
}

/// Refuse a call whose definition `open_chains` could not build.
///
/// The two ask the same questions -- every arm has a layout, every index is
/// inside it -- and this is the half that can say so by name. Without it a
/// missing definition would be a call to an undefined symbol: a link error a
/// long way from the op, where a refusal names the operation and the function.
fn open_chain_call(
    program: &Emission<'_>,
    func: &Func,
    arms: &[nts_core::hir::FieldArm],
    ty: &str,
    stored: bool,
    platform: Platform,
) -> Result<(), Diagnostic> {
    if arms.is_empty() {
        return Err(refuse(func, "an open field access over no arms"));
    }
    if open_chain_body(
        program,
        &open_chain_name(arms, ty, stored),
        arms,
        ty,
        stored,
        platform,
    )?
    .is_none()
    {
        return Err(refuse(
            func,
            "an open field access over an arm with no layout, or an index outside one",
        ));
    }
    Ok(())
}

fn open_chains(program: &Emission<'_>, platform: Platform) -> Result<String, Diagnostic> {
    let mut seen: std::collections::BTreeSet<String> = std::collections::BTreeSet::new();
    let mut text = String::new();
    for func in program.native_funcs() {
        for op in &func.values {
            let (arms, stored) = match &op.kind {
                OpKind::OpenFieldGet { arms, .. } => (arms, None),
                OpKind::OpenFieldSet { arms, value, .. } => {
                    (arms, Some(&func.values[value.0 as usize].ty))
                }
                _ => continue,
            };
            let carried = stored.unwrap_or(&op.ty);
            let Ok(ty) = ty_of(carried, func) else {
                continue;
            };
            let name = open_chain_name(arms, ty, stored.is_some());
            if !seen.insert(name.clone()) {
                continue;
            }
            if let Some(body) =
                open_chain_body(program, &name, arms, ty, stored.is_some(), platform)?
            {
                text.push_str(&body);
            }
        }
    }
    Ok(text)
}

/// The symbol a chain gets, which is its content spelled out.
fn open_chain_name(arms: &[nts_core::hir::FieldArm], ty: &str, stored: bool) -> String {
    let kind = if stored { "s" } else { "g" };
    let sanitised = nts_codegen_common::symbols::ascii_identifier(ty);
    let list = arms
        .iter()
        .map(|arm| format!("{}_{}", arm.ty.0, arm.field))
        .collect::<Vec<_>>()
        .join(".");
    format!("nts.open.{kind}.{sanitised}.{list}")
}

/// The definition: one `nts_is_class` per arm, that arm's offset on a hit, and
/// a named abort on the fall-through.
///
/// `None` when an arm has no layout or an index is outside one. The op's own
/// emission asks the same questions and refuses by name, so a chain missing
/// here is a call to an undefined symbol only if that refusal is skipped --
/// which is why both ask rather than one trusting the other.
fn open_chain_body(
    program: &Emission<'_>,
    symbol: &str,
    arms: &[nts_core::hir::FieldArm],
    ty: &str,
    stored: bool,
    platform: Platform,
) -> Result<Option<String>, Diagnostic> {
    let result = if stored { "void" } else { ty };
    let params = if stored {
        format!("{ERASED_TYPE} %v, {ty} %stored")
    } else {
        format!("{ERASED_TYPE} %v")
    };
    let mut text =
        format!("define internal {result} @\"{symbol}\"({params}) alwaysinline {{\nentry:\n");
    let _ = writeln!(text, "  %t = extractvalue {ERASED_TYPE} %v, 0");
    let _ = writeln!(text, "  %p = extractvalue {ERASED_TYPE} %v, 1");
    let _ = writeln!(text, "  %ref = inttoptr i64 %p to ptr");
    let _ = writeln!(text, "  br label %arm0");

    let mut hits: Vec<String> = Vec::new();
    let mut member = String::new();
    for (at, arm) in arms.iter().enumerate() {
        let Some(layout) = program
            .layouts
            .iter()
            .find(|layout| layout.types.contains(&arm.ty))
        else {
            return Ok(None);
        };
        let Some(placed) = nts_core::hir::layout::place(&layout.fields) else {
            return Ok(None);
        };
        let Some(offset) = placed.offsets.get(arm.field as usize) else {
            return Ok(None);
        };
        if at == 0 {
            let Some(field) = layout.fields.get(arm.field as usize) else {
                return Ok(None);
            };
            member = field.name.to_string();
        }
        let next = if at + 1 == arms.len() {
            "miss".to_owned()
        } else {
            format!("arm{}", at + 1)
        };
        let _ = writeln!(text, "arm{at}:");
        let _ = writeln!(
            text,
            "  %c{at} = {runtime_0}",
            runtime_0 = runtime_call::call(
                Site::synthetic(program, symbol),
                platform,
                "nts_is_class",
                &[
                    Operand::new("i32", "%t"),
                    Operand::new("i64", "%p"),
                    Operand::new(
                        "ptr",
                        format!(
                            "@nts_desc_{0}",
                            descriptor_for(program, layout, Some(arm.ty))
                        )
                    )
                ]
            )?
        );
        let _ = writeln!(text, "  br i1 %c{at}, label %hit{at}, label %{next}");
        let _ = writeln!(text, "hit{at}:");
        let _ = writeln!(text, "  %at{at} = getelementptr i8, ptr %ref, i64 {offset}");
        let slot = format!("%at{at}");
        let access = if stored {
            typed_store(ty, "%stored", &slot, &slot)
        } else {
            hits.push(format!("[ %r{at}, %hit{at} ]"));
            typed_load(&format!("%r{at}"), ty, &slot)
        };
        let _ = writeln!(text, "  {access}");
        let _ = writeln!(text, "  br label %done");
    }

    // Unreachable in a program whose arm set over-approximates its inhabitants,
    // which is the op's precondition and not something this can check. Named
    // rather than `unreachable` alone, because a wrong set announcing itself is
    // the whole reason to test the arms instead of casting the pointer.
    let _ = writeln!(text, "miss:");
    let _ = writeln!(
        text,
        "  {runtime_0}",
        runtime_0 = runtime_call::call(
            Site::synthetic(program, symbol),
            platform,
            "nts_no_arm",
            &[Operand::new("ptr", format!("@\"{symbol}.member\""))]
        )?
    );
    let _ = writeln!(text, "  unreachable");
    let _ = writeln!(text, "done:");
    if stored {
        let _ = writeln!(text, "  ret void");
    } else {
        let _ = writeln!(text, "  %out = phi {ty} {}", hits.join(", "));
        let _ = writeln!(text, "  ret {ty} %out");
    }
    let _ = writeln!(text, "}}");
    let bytes = member.len() + 1;
    Ok(Some(format!(
        "@\"{symbol}.member\" = private unnamed_addr constant [{bytes} x i8] c\"{member}\\00\"\n{text}"
    )))
}

fn counting_declarations(program: &Emission<'_>, platform: Platform) -> Result<String, Diagnostic> {
    let mut text = String::new();
    let held = nts_codegen_common::counting::held(program);
    for counting in
        nts_codegen_common::counting::foreign_with(program, program.callback_abi.foreign_counters())
    {
        let _ = writeln!(text, "declare ptr @{}(ptr)", counting.retain);
        let _ = writeln!(text, "declare void @{}(ptr)", counting.release);
        // A pair that does not take NULL quietly, guarded once here.
        if !counting.null_safe {
            let retain = nts_core::hir::native::Counting::guarded(counting.retain);
            let release = nts_core::hir::native::Counting::guarded(counting.release);
            let _ = writeln!(
                text,
                "define internal ptr @{retain}(ptr %object) alwaysinline {{\nentry:\n  %null = icmp eq ptr %object, null\n  br i1 %null, label %done, label %count\ncount:\n  %counted = {count_call}\n  br label %done\ndone:\n  %result = phi ptr [ %object, %entry ], [ %counted, %count ]\n  ret ptr %result\n}}",
                count_call = runtime_call::external(
                    Site::synthetic(program, &retain),
                    platform,
                    counting.retain,
                    "ptr",
                    &[Operand::new("ptr", "%object")]
                )?
            );
            let _ = writeln!(
                text,
                "define internal void @{release}(ptr %object) alwaysinline {{\nentry:\n  %null = icmp eq ptr %object, null\n  br i1 %null, label %done, label %count\ncount:\n  {count_call}\n  br label %done\ndone:\n  ret void\n}}",
                count_call = runtime_call::external(
                    Site::synthetic(program, &release),
                    platform,
                    counting.release,
                    "void",
                    &[Operand::new("ptr", "%object")]
                )?
            );
        }
        // How the runtime counts one of these where it holds it: a field
        // being freed, an array's elements. Both functions take NULL.
        if !held.contains(&counting) {
            continue;
        }
        let ops = nts_codegen_common::counting::ops_name(&counting);
        let _ = writeln!(
            text,
            "@{ops} = internal constant {{ ptr, ptr }} {{ ptr @{}, ptr @{} }}",
            counting.called(true),
            counting.called(false)
        );
    }
    Ok(text)
}

#[cfg(test)]
mod emitted_name_guards {
    #[test]
    fn a_refused_descriptor_function_leaves_no_partial_definition() {
        use nts_codegen_common::release::Action;
        for action in [Action::Release, Action::Trace] {
            // Fail in each walk, after at least one field was rendered.
            for (managed, erased) in [(&[24, 32][..], &[][..]), (&[24][..], &[32][..])] {
                for refuse in [false, true] {
                    let mut output = "existing module\n".to_owned();
                    let mut visits = Vec::new();
                    let result = super::render_reference_fields(
                        &mut output,
                        ("control", managed, erased),
                        action,
                        |field| {
                            visits.push(field.clone());
                            if refuse && visits.len() == 2 {
                                return Err(nts_diagnostics::Diagnostic::error(
                                    "NTS3001",
                                    "manufactured second-field refusal",
                                    nts_diagnostics::Location {
                                        file: nts_diagnostics::SourceId(0),
                                        span: nts_diagnostics::Span::new(0, 0),
                                    },
                                ));
                            }
                            Ok(super::runtime_call::direct(
                                "void",
                                &super::DirectCallee::value("%visit"),
                                super::Operand::new("ptr", field),
                            ))
                        },
                    );
                    assert_eq!(
                        visits,
                        ["%m0", if erased.is_empty() { "%m1" } else { "%p0" }]
                    );
                    if refuse {
                        assert_eq!(
                            result.expect_err("the second field refuses").message,
                            "manufactured second-field refusal"
                        );
                        assert_eq!(output, "existing module\n");
                    } else {
                        let callback = format!("{}_control", action.symbol_prefix());
                        assert_eq!(
                            result.expect("every field's call was accepted"),
                            format!("ptr @{callback}")
                        );
                        assert_eq!(output.matches("define internal void").count(), 1);
                        assert!(output.contains(&format!("define internal void @{callback}(")));
                        assert!(output.ends_with("  ret void\n}\n"));
                        assert_eq!(output.matches("call void %visit(").count(), 2);
                    }
                }
            }
        }
    }

    #[test]
    fn quoted_names_allow_escaped_display_characters_but_never_raw_delimiters() {
        for name in ["normal", "anonymous class", "a\"b", "сложить", "a\\b"] {
            assert!(super::valid_global_spelling(&super::global(name)));
        }
        assert!(!super::valid_global_spelling("@anonymous class"));
        assert!(!super::valid_global_spelling("@\"a\\Q0\""));
    }
}

fn string_literal_address(pool: &LiteralPool, text: &JsText, out: &str) -> String {
    let index = pool.string(text);
    format!("{out} = getelementptr i8, ptr @nts_str_{index}, i64 0")
}
