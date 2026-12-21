//! Emitting C from HIR.
//!
//! # A printer, not a decision-maker
//!
//! Block order and the copies a block-parameter edge implies are decided in
//! `nts-codegen-common`, so nothing here chooses anything a JVM emitter would
//! have to choose again. What is left is spelling.
//!
//! # Refused, not approximated
//!
//! A function this backend cannot spell is refused with a diagnostic and named
//! in `Emitted::refused`, and every body that calls it directly is dropped with
//! it (`drop_orphaned_bodies`). Rather than emit plausible C and pretend, the
//! failure has to be visible.

pub use nts_codegen_common::product::Product;
use nts_codegen_common::publication::{
    ConstructionEntry, claim_construction_entries, construction_entries,
};
pub use nts_codegen_common::publication::{class_instance_name, object_type_name};
pub use nts_codegen_common::symbols::{c_global, c_identifier, c_member};
use nts_codegen_common::{
    CodeWriter, Copy, block_order, destruct,
    release::{Action, TypedReleases},
};
use nts_core::hir::native::NativeAbi;
use nts_core::hir::{
    BinOp, BlockId, Callee, Func, FunctionName, HirType, ManagedType, OpKind, Printed, Program,
    Terminator, UnOp, ValueId,
};
use nts_diagnostics::Diagnostic;
use nts_semantic_schema::{JsText, Origin};
use rustc_hash::FxHashSet;
use std::cell::RefCell;

mod concat;
mod dispatch_abi;
/// The C ABI of program-owned entry points, also read by native consumers.
pub use dispatch_abi::{PhysicalEntry, PhysicalValue, Plan as EntryAbi, PublishedEntries};
mod header;
use nts_codegen_common::literals::Pool as Literals;
use nts_codegen_common::string_concat::ColdCopies;
mod normalize_tables;
mod notices;
mod regexp;
mod unicode_tables;

/// The C runtime, as source.
///
/// Real C compiled as its own translation unit rather than text pasted into
/// every generated file. It lives under `runtime/c/` and is included here, so
/// it can be read, edited and reviewed as C -- and so an unused external
/// function is not a warning, which is what let the whole "work out which
/// helpers this program reaches" apparatus be deleted.
pub const RUNTIME_HEADER_NAME: &str = "nts_runtime.h";
pub const RUNTIME_HEADER: &str = include_str!("../../../../runtime/c/nts_runtime.h");
/// The shortest-decimal algorithm, zmij, vendored unedited as a `zmij/`
/// subdirectory and included by `nts_runtime.c`.
///
/// Included rather than a translation unit: the several places that build a
/// program name their `.c` files, and a second one would need all of them to
/// agree. The subdirectory mirrors the repository, so `#include "zmij/zmij.c"`
/// resolves the same from `runtime/c` and from a directory this emitted.
pub const ZMIJ_HEADER_NAME: &str = "zmij/zmij-c.h";
pub const ZMIJ_HEADER: &str = include_str!("../../../../runtime/c/zmij/zmij-c.h");
pub const ZMIJ_SOURCE_NAME: &str = "zmij/zmij.c";
pub const ZMIJ_SOURCE: &str = include_str!("../../../../runtime/c/zmij/zmij.c");
/// Decimal text to the nearest double, `ffc.h` (a C99 port of `fast_float`),
/// vendored unedited as an `ffc/` subdirectory and included by
/// `nts_runtime.c`, for the reason zmij is.
pub const FFC_HEADER_NAME: &str = "ffc/ffc.h";
pub const FFC_HEADER: &str = include_str!("../../../../runtime/c/ffc/ffc.h");
/// `StringView`'s C half, included by the runtime header and shipped beside it
/// so a foreign C or C++ file can read a lent string without that header.
pub const STRING_VIEW_HEADER_NAME: &str = "nts_string_view.h";
pub const STRING_VIEW_HEADER: &str = include_str!("../../../../runtime/c/nts_string_view.h");
pub const RUNTIME_SOURCE_NAME: &str = "nts_runtime.c";
/// Where this program's claims about foreign declarations are written, for a
/// consumer to `#include` after the headers that really declare them.
/// A `.c` and not a `.h`: the witness is a complete translation unit that
/// includes the headers its bindings name, so it is compiled, not included.
/// While it was a fragment, what it compared against was chosen by whoever
/// wrote the enclosing file -- and that choice decides the answer.
pub const NATIVE_WITNESS_NAME: &str = "native_witness.c";
pub const RUNTIME_SOURCE: &str = include_str!("../../../../runtime/c/nts_runtime.c");

/// The libuv host, for a standalone program.
///
/// Separate from the runtime because it is a *choice*: an embedder with its
/// own loop supplies its own host and links none of this, and a library
/// product has no loop at all. Written beside the program only when one is
/// asked for.
pub const UV_HOST_HEADER_NAME: &str = "nts_uv_host.h";
pub const UV_HOST_HEADER: &str = include_str!("../../../../runtime/c/nts_uv_host.h");
pub const UV_HOST_SOURCE_NAME: &str = "nts_uv_host.c";
pub const UV_HOST_SOURCE: &str = include_str!("../../../../runtime/c/nts_uv_host.c");
pub const GLIB_HOST_HEADER_NAME: &str = "nts_glib_host.h";
pub const GLIB_HOST_HEADER: &str = include_str!("../../../../runtime/c/nts_glib_host.h");
pub const GLIB_HOST_SOURCE_NAME: &str = "nts_glib_host.c";
pub const GLIB_HOST_SOURCE: &str = include_str!("../../../../runtime/c/nts_glib_host.c");
/// What a program that connects a signal needs of `GObject`: the connection
/// the collector can see through (`nts_gobject_connect`). Only for such a
/// program, which is what brings libgobject into the link.
pub const GOBJECT_HEADER_NAME: &str = "nts_gobject.h";
pub const GOBJECT_HEADER: &str = include_str!("../../../../runtime/c/nts_gobject.h");
pub const GOBJECT_SOURCE_NAME: &str = "nts_gobject.c";
pub const GOBJECT_SOURCE: &str = include_str!("../../../../runtime/c/nts_gobject.c");
/// What a program's `GObject` classes need of GTK itself -- a class built from a
/// template -- apart from `nts_gobject.c`, so a program using `GObject` without
/// GTK links none of it. Compiled where the program calls it (`nts_gtk_`).
pub const GTK_HEADER_NAME: &str = "nts_gtk.h";
pub const GTK_HEADER: &str = include_str!("../../../../runtime/c/nts_gtk.h");
pub const GTK_SOURCE_NAME: &str = "nts_gtk.c";
pub const GTK_SOURCE: &str = include_str!("../../../../runtime/c/nts_gtk.c");
/// A typed `JSON.parse`'s scan and reads (`nts_json_*` in the runtime
/// header), a translation unit of its own so that only a program that parses
/// links it -- [`reaches_json`] says which.
pub const JSON_SOURCE_NAME: &str = "nts_json.c";
pub const JSON_SOURCE: &str = include_str!("../../../../runtime/c/nts_json.c");

/// Whether a program's emitted text parses JSON, and so links
/// [`JSON_SOURCE`]. Asked of the text because the text is what is compiled,
/// by every place that builds one (`Emitted::support_files`, the benchmark
/// harness): one answer, not one per builder. `nts_json_number` is
/// `nts_runtime.c`'s and needs nothing more.
#[must_use]
pub fn reaches_json(text: &str) -> bool {
    text.contains("nts_json_tape(")
}

/// The Windows Runtime at the boundary: HSTRING, COM counts, activation.
pub const WINRT_SOURCE_NAME: &str = "nts_winrt.c";
pub const WINRT_SOURCE: &str = include_str!("../../../../runtime/c/nts_winrt.c");
pub const CF_HOST_HEADER_NAME: &str = "nts_cf_host.h";
pub const CF_HOST_HEADER: &str = include_str!("../../../../runtime/c/nts_cf_host.h");
pub const CF_HOST_SOURCE_NAME: &str = "nts_cf_host.c";
pub const CF_HOST_SOURCE: &str = include_str!("../../../../runtime/c/nts_cf_host.c");
pub const WIN_HOST_HEADER_NAME: &str = "nts_win_host.h";
pub const WIN_HOST_HEADER: &str = include_str!("../../../../runtime/c/nts_win_host.h");
pub const WIN_HOST_SOURCE_NAME: &str = "nts_win_host.c";
pub const WIN_HOST_SOURCE: &str = include_str!("../../../../runtime/c/nts_win_host.c");

/// Whose loop turns a standalone program's libuv.
///
/// libuv's own, unless the program runs a platform loop from inside module
/// evaluation: `g_application_run` for a GTK program, `[NSApp run]` or
/// `CFRunLoopRun` for a Cocoa one, a `GetMessageW` loop for a Win32 one. Then an adapter attaches libuv to that
/// loop, and a callback returning to it is a checkpoint.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum LoopHost {
    #[default]
    Libuv,
    /// `GLib`'s default main context: `nts_glib_host`.
    Glib,
    /// The main thread's `CFRunLoop`: `nts_cf_host`.
    CoreFoundation,
    /// The thread's Win32 message queue: `nts_win_host`.
    Win32,
}

impl LoopHost {
    /// The adapter's header and source, as `(name, text)` pairs.
    #[must_use]
    pub const fn files(self) -> Option<[(&'static str, &'static str); 2]> {
        match self {
            Self::Libuv => None,
            Self::Glib => Some([
                (GLIB_HOST_HEADER_NAME, GLIB_HOST_HEADER),
                (GLIB_HOST_SOURCE_NAME, GLIB_HOST_SOURCE),
            ]),
            Self::CoreFoundation => Some([
                (CF_HOST_HEADER_NAME, CF_HOST_HEADER),
                (CF_HOST_SOURCE_NAME, CF_HOST_SOURCE),
            ]),
            Self::Win32 => Some([
                (WIN_HOST_HEADER_NAME, WIN_HOST_HEADER),
                (WIN_HOST_SOURCE_NAME, WIN_HOST_SOURCE),
            ]),
        }
    }

    /// The translation unit to compile, when there is an adapter.
    #[must_use]
    pub const fn source(self) -> Option<&'static str> {
        match self.files() {
            Some([_, (name, _)]) => Some(name),
            None => None,
        }
    }

    /// The host a program gets, given the one its target offers.
    ///
    /// - **CoreFoundation:** only a program that uses Apple's frameworks (it
    ///   sends messages, or calls a framework's C functions such as
    ///   `CFRunLoopRun`) can start the main `CFRunLoop`. Any other keeps
    ///   libuv's own and links no CoreFoundation.
    /// - **Win32:** every program, and not only one seen to pump the thread's
    ///   message queue. A rule over function names fails in the worst
    ///   direction: a program pumping through a wrapper or another spelling
    ///   would get plain libuv, and a timer started outside a pump would never
    ///   fire, with nothing said. Attaching costs one message-only window and
    ///   one parked thread -- 0.36 ms at the median over 100 interleaved runs
    ///   of `windows-hello` on Windows 11, inside process start's own spread
    ///   (15.5 ms, p10 to p90 12-20 ms) -- and a program that never pumps
    ///   parks the watcher after one wake, because only a pump re-arms it.
    /// - **`GLib`:** decided from the link, where a GTK program always has it.
    #[must_use]
    pub fn for_program(self, program: &Program) -> Self {
        match self {
            Self::CoreFoundation if !program.objc && program.native_frameworks.is_empty() => {
                Self::Libuv
            }
            other => other,
        }
    }

    /// Whether a callback returning to this host's loop is a checkpoint
    /// (`nts_checkpoint_after_callbacks`, which `main_for` turns on with the
    /// adapter): the fact lowering reads as `callbacks_checkpoint`, decided
    /// here and nowhere else. `GLib` and Win32 attach for every program.
    /// CoreFoundation answers no: whether a program keeps it is decided after
    /// lowering, from what it calls (`for_program`), and a program that does
    /// not runs libuv's loop, which no callback returns to.
    #[must_use]
    pub const fn checkpoints_after_callbacks(self) -> bool {
        matches!(self, Self::Glib | Self::Win32)
    }

    /// The adapter's prefix: `nts_glib_host` or `nts_cf_host`.
    const fn prefix(self) -> Option<&'static str> {
        match self {
            Self::Libuv => None,
            Self::Glib => Some("nts_glib_host"),
            Self::CoreFoundation => Some("nts_cf_host"),
            Self::Win32 => Some("nts_win_host"),
        }
    }

    /// What turns the loop once module evaluation returns. `GLib`'s context,
    /// where it hosts: a GIO operation started without an application's loop
    /// is in flight there, and libuv's loop alone would end the program
    /// before its callback.
    const fn run(self) -> &'static str {
        match self {
            Self::Glib => "nts_glib_host_run()",
            Self::Libuv | Self::CoreFoundation | Self::Win32 => "nts_uv_host_run()",
        }
    }
}

/// Unicode case conversion, which is a table rather than an algorithm.
///
/// # Why it is not part of the runtime
///
/// The tables are data most programs never read, and linking them takes
/// `tests/programs/hello` from 81 KB to 162 KB -- so they are emitted only
/// for a program that calls one of the methods, the same way the libuv host is
/// written only when a loop is asked for. [`UnicodeNeeds`] says which.
///
/// The tables themselves are generated at emission from the compiler's
/// Unicode model ([`unicode_tables::header`]): UCD 17.0 data, about 28 KB of
/// linked tables for both directions where quickjs-ng shipped about 8 KB of
/// 15.0 -- more data, bought with direct indexing instead of a search. The
/// algorithm is `nts_unicode.c`, beside them.
pub const UNICODE_HEADER_NAME: &str = "nts_unicode.h";
pub const UNICODE_HEADER: &str = include_str!("../../../../runtime/c/nts_unicode.h");
pub const UNICODE_SOURCE_NAME: &str = "nts_unicode.c";
pub const UNICODE_SOURCE: &str = include_str!("../../../../runtime/c/nts_unicode.c");
/// Normalization (`String.prototype.normalize`), emitted beside the runtime
/// only for a program that calls it, with its generated tables
/// ([`normalize_tables::header`]).
pub const NORMALIZE_SOURCE_NAME: &str = "nts_normalize.c";
pub const NORMALIZE_SOURCE: &str = include_str!("../../../../runtime/c/nts_normalize.c");

/// One file a program needs beside `program.c`.
///
/// `compiled` is what separates a translation unit from a header: the caller
/// puts those on the command line and merely writes the rest. Saying it here
/// rather than letting each caller match on `.c` means the several places that
/// build a program cannot disagree about it -- and there is nothing to get
/// wrong when a helper arrives with a new file.
#[derive(Debug)]
pub struct Support<'a> {
    pub name: &'static str,
    pub contents: &'a str,
    pub compiled: bool,
}

impl Support<'_> {
    /// Write this file under `out`, making its subdirectory (`zmij/`,
    /// `ffc/`) if the name asks for one.
    ///
    /// A shared helper because a name with a directory in it is easy to write
    /// with `fs::write` and have fail at run time, in each of the several
    /// places that write these.
    ///
    /// # Errors
    ///
    /// If the directory cannot be made or the file cannot be written.
    pub fn write(&self, out: &std::path::Path) -> std::io::Result<std::path::PathBuf> {
        let path = out.join(self.name);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(&path, self.contents)?;
        Ok(path)
    }
}

/// The helpers `nts_winrt.c` defines, any one of which a program calling it
/// names in its C. A class over a composable class names `nts_com_register(`
/// where it is registered, whether or not the program `new`s it.
const WINRT_HELPERS: [&str; 18] = [
    "nts_string_to_hstring(",
    "nts_winrt_is(",
    "nts_winrt_box(",
    "nts_winrt_unbox(",
    // A removal names only its own, and makes no delegate.
    "nts_winrt_listen(",
    "nts_winrt_unlisten(",
    "nts_hstring_release(",
    "nts_string_from_hstring(",
    "nts_com_take(",
    "nts_com_addref(",
    "nts_com_release(",
    "nts_winrt_factory(",
    "nts_hresult_message(",
    "nts_com_delegate(",
    "nts_com_register(",
    "nts_com_compose_named(",
    "nts_string_copy_hstring(",
    // A COM object erased into a value, which the family this file
    // registers counts.
    "NTS_TAG_HANDLE_COM",
];

/// Every file [`Emitted::support_files`] can write beside `program.c`, for any
/// program, by name: no file's contents are rendered, so the generated
/// Unicode tables cost nothing to a program that never reaches them. A
/// reused output directory is cleared of these before a program
/// writes its own set, so a source an earlier program needed (the
/// normalization tables, say) is never compiled into one that does not, and
/// no notice outlives the component it covers.
#[must_use]
pub fn every_support_name() -> Vec<&'static str> {
    let mut names: Vec<&'static str> = notices::every_name().collect();
    names.extend([
        GOBJECT_HEADER_NAME,
        GOBJECT_SOURCE_NAME,
        GTK_HEADER_NAME,
        GTK_SOURCE_NAME,
        WINRT_SOURCE_NAME,
        JSON_SOURCE_NAME,
        "program.h",
        NATIVE_WITNESS_NAME,
    ]);
    names
}

/// Sources and full notices for exactly the runtime components this program links.
/// Unicode sources and their notices are selected together when it converts
/// case or normalizes; `RegExp` property sets, printed into the program itself,
/// bring the notice alone.
#[must_use]
pub fn support_files(needs: UnicodeNeeds) -> Vec<Support<'static>> {
    notices::support_files(needs)
}

/// The `main` of a standalone program.
///
/// What an executable *is*, in one function: evaluate the module, then run the
/// loop until nothing is left, then shut down. That is what node does with
/// `node main.js`, and it is why the module's top-level code is the program
/// rather than some exported entry point being one.
///
/// `initializes` is whether the program has any top-level code. A program that
/// is only declarations has nothing to evaluate, and calling a function that
/// was never emitted is a link error.
#[must_use]
pub fn standalone_main(initializes: bool) -> String {
    main_for(MainShape {
        initializes,
        ..MainShape::default()
    })
}

/// [`standalone_main`] for a program that runs `GLib`'s main loop itself --
/// every GTK application, whose `g_application_run` blocks inside module
/// evaluation until it quits.
///
/// Two lines differ. The libuv host is attached to `GLib`'s default context, so
/// that loop turns this one while it runs (`nts_glib_host.h`); and a callback
/// returning to it is made a checkpoint, so a promise settled in a signal
/// handler runs its reactions before the next event rather than after the
/// window closes (`nts_checkpoint_after_callbacks`). Both before module
/// evaluation, because the flag must never change after it starts.
#[must_use]
pub fn standalone_main_in_glib(initializes: bool) -> String {
    main_for(MainShape {
        initializes,
        host: LoopHost::Glib,
        ..MainShape::default()
    })
}

/// What a standalone program's `main` has to do besides run the loop.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct MainShape {
    /// The program has top-level code, so `module__init` exists and runs.
    pub initializes: bool,
    /// Whose loop turns libuv's: see [`LoopHost`].
    pub host: LoopHost,
    /// The program sends Objective-C messages, so an autorelease pool is in
    /// place for the whole run.
    ///
    /// A message returning an object it does not hand over (+0) autoreleases
    /// it. With no pool in place that object leaks, and the runtime says so on
    /// stderr (`autoreleased with no pool in place - just leaking`). One pool
    /// around the program makes every such object live until exit. Draining
    /// once per host task is the run-loop host's job, which a Cocoa
    /// application gets from `NSApplication` and a command-line one gets when
    /// the CF host lands.
    pub autorelease_pool: bool,
}

/// The `main` a standalone program is linked with.
#[must_use]
pub fn main_for(shape: MainShape) -> String {
    let MainShape {
        initializes,
        host,
        autorelease_pool,
    } = shape;
    let run = host.run();
    // Platform adapters attach to an existing loop. A program driving libuv
    // itself asks for the default loop only when it first schedules work.
    let loop_argument = if host == LoopHost::Libuv {
        "NULL"
    } else {
        "uv_default_loop()"
    };
    // The adapter attaches after libuv is installed and before module
    // evaluation, which is where a program starts the platform's loop, and
    // makes a callback returning to that loop a checkpoint. The flag must
    // never change once evaluation starts.
    let (include, attach, detach) = match host.prefix() {
        Some(prefix) => (
            format!("#include \"{prefix}.h\"\n"),
            format!("    {prefix}_attach();\n    nts_checkpoint_after_callbacks(true);\n"),
            format!("    {prefix}_detach();\n"),
        ),
        None => (String::new(), String::new(), String::new()),
    };
    let declare = if initializes {
        "/* Emitted only when the program has top-level code to evaluate. */\nvoid module__init(void);\n\n"
    } else {
        ""
    };
    // Declared rather than included: libobjc exports these and no public
    // header declares them. They are the calls clang's `@autoreleasepool` makes.
    let (pool_declare, push, pop) = if autorelease_pool {
        (
            "void *objc_autoreleasePoolPush(void);\nvoid objc_autoreleasePoolPop(void *__nts_pool);\n\n",
            "    void *__nts_autorelease_pool = objc_autoreleasePoolPush();\n",
            "    objc_autoreleasePoolPop(__nts_autorelease_pool);\n",
        )
    } else {
        ("", "", "")
    };
    let evaluate = if initializes {
        "    module__init();\n    /* Module evaluation is itself a job, so what it queued is drained\n     * here rather than at the first thing the loop runs. */\n    nts_enter();\n    nts_leave();\n"
    } else {
        "    /* No top-level code, so nothing to evaluate. */\n"
    };
    format!(
        "/* Before any header: libuv's Unix header names POSIX types that a\n\
         \x20* strict `-std=c11` translation unit cannot see, and a feature-test\n\
         \x20* macro set after the first system header has no effect. */\n\
         #if defined(__linux__) && !defined(_GNU_SOURCE)\n\
         #define _GNU_SOURCE\n\
         #endif\n\
         \n\
         #include \"nts_runtime.h\"\n\
         #include \"nts_uv_host.h\"\n\
         {include}\
         \n\
         {declare}\
         {pool_declare}\
         /* `wmain` on Windows, node's own entry there: the C runtime's wide\n\
         \x20* `argv`, where the narrow one is in the ANSI code page. The link\n\
         \x20* passes `-municode` so the runtime starts it. */\n\
         #if defined(_WIN32)\n\
         int wmain(int argc, wchar_t **argv) {{\n\
         #else\n\
         int main(int argc, char **argv) {{\n\
         #endif\n\
         \x20   nts_process_start();\n\
         \x20   /* `process.argv`'s source: node's single-executable rule, in\n\
         \x20    * `nts_command_line_capture`. */\n\
         \x20   nts_command_line_capture(argc, argv);\n\
         {push}\
         \x20   nts_uv_host_install({loop_argument});\n\
         {attach}\
         {evaluate}\
         \x20   /* Until nothing is runnable, no timer is pending, and no\n\
         \x20    * foreign completion is in flight. */\n\
         \x20   {run};\n\
         {detach}\
         \x20   /* Closes every handle and drops whatever is still queued: a\n\
         \x20    * task owns a reference, and the contract is that whoever\n\
         \x20    * holds it either runs it or gives it back. */\n\
         \x20   nts_uv_host_shutdown();\n\
         {pop}\
         \x20   return 0;\n\
         }}\n"
    )
}

/// The operands a value reads *in C*.
///
/// Everything `operands_of` says, less what the C answers without reading.
/// Counting one of those would declare a local that is assigned and never
/// read, which is `-Wunused-but-set-variable` and an error under the flags this
/// file is compiled with. Two of them:
///
/// - **A bridge's closure.** A bridge is emitted as the name of a generated
///   function, so nothing reads the closure at run time -- but it is a real
///   operand in the HIR, where it is what identifies the function and what
///   keeps the body reachable.
/// - **A remainder's converts, when it is over two `i32`s.** `float_remainder`
///   answers it from the integers beneath them
///   ([`nts_core::hir::specialize::integral_remainder`]), and the HIR keeps the
///   converts as its operands so the analyses read it unchanged. Counted, they
///   were two locals assigned and never read, and `event-state` stopped
///   compiling.
/// - **A refusal test's refused string.** The test reads the built string's
///   length (`binary_text`), so the refused string it is compared with in the
///   HIR is not read.
fn operands_in_c(func: &Func, op: &nts_core::hir::Op) -> Vec<ValueId> {
    if let Some(built) = nts_core::hir::string_limit::refused(func, op) {
        return vec![built];
    }
    match &op.kind {
        OpKind::NativeBridge { .. } => Vec::new(),
        OpKind::Call { callee, args, .. }
            if dispatch_abi::slot_argument(callee)
                .and_then(|at| args.get(at))
                .is_some_and(|value| {
                    matches!(func.value(*value).kind, OpKind::DispatchSlot(_))
                }) =>
        {
            let slot = dispatch_abi::slot_argument(callee);
            args.iter()
                .enumerate()
                .filter_map(|(at, value)| (Some(at) != slot).then_some(*value))
                .collect()
        }
        other => nts_core::hir::specialize::integral_remainder(func, op).map_or_else(
            || nts_core::hir::operands_of(other),
            |(dividend, divisor)| vec![dividend, divisor],
        ),
    }
}

/// Every value some operation or terminator in a function reads, in C.
fn values_read(func: &Func) -> rustc_hash::FxHashSet<ValueId> {
    let mut read = rustc_hash::FxHashSet::default();
    for block in &func.blocks {
        read.extend(nts_core::hir::operands_of_terminator(&block.terminator));
        for value in &block.ops {
            read.extend(operands_in_c(func, &func.values[value.0 as usize]));
        }
    }
    read
}

#[derive(Clone, Copy)]
enum HelperName {
    Object,
    Receiver,
    Visitor,
    Slot,
    Bytes,
    Minimum,
    Argument,
    Out,
}

/// File-scope names, allocated once in stable HIR order. Public entry points
/// keep their published ABI; private names retain source text for perf/gdb.
///
/// The private image is injective: its final decimal ordinal identifies the
/// source owner, even if two readable source spellings coincide. Function and
/// global prefixes are distinct from each other and every other generated
/// family. Their implementation-reserved prefix is disjoint from C keywords
/// and conforming included-header/libc names, including macros. Source text
/// cannot impersonate that identity by spelling a reserved prefix itself.
///
/// Published ABI spellings are deliberately outside that private image. They
/// remain the author's boundary contract; a conflicting native declaration is
/// refused rather than silently merged with the published definition. Every
/// public `__nts_` spelling is refused independently of today's generated names.
/// Reserved-looking private source names use `c_private_source`'s reversible
/// escape; HIR/diagnostics retain their original source names.
pub(super) struct Emission<'a> {
    source: &'a Program,
    dispatch_abi: dispatch_abi::Plan<'a>,
    source_symbols: std::rc::Rc<nts_codegen_common::source_symbols::SourceSymbols<'a>>,
    helper_names: [String; 8],
    native_symbols: std::rc::Rc<nts_codegen_common::native_symbols::NativeSymbols<'a>>,
    regexps: nts_codegen_common::regexp::Pool<'a>,
    census: Option<&'a nts_core::hir::memory::EmissionSites>,
    /// The globals emitted code names ([`declared_globals`]).
    declared_globals: rustc_hash::FxHashSet<u32>,
    /// What the program is built into: a library's exports are host entries.
    product: Product,
}

impl<'a> Emission<'a> {
    #[cfg(test)]
    fn new(source: &'a Program) -> Self {
        Self::planned(&EntryAbi::new(source))
    }

    fn planned(plan: &EntryAbi<'a>) -> Self {
        let helper_names = [
            "object", "self", "visit", "slot", "bytes", "minimum", "a", "out",
        ]
        .map(|label| format!("__nts_{label}"));
        Self {
            source: plan.program(),
            dispatch_abi: plan.clone(),
            source_symbols: std::rc::Rc::clone(&plan.source_symbols),
            helper_names,
            native_symbols: std::rc::Rc::clone(&plan.native_symbols),
            regexps: nts_codegen_common::regexp::Pool::new(plan.program()),
            census: None,
            declared_globals: declared_globals(plan.program()),
            product: Product::Program,
        }
    }

    fn native_name<'b>(&'b self, target: &'b nts_core::hir::native::Function) -> &'b str {
        self.native_symbols.function(target)
    }

    fn class_gtype(&self, class: &str) -> Option<&str> {
        self.native_symbols.class_gtype(class)
    }

    fn gtype_name<'b>(&'b self, gtype: &'b nts_core::hir::native::GType) -> Option<&'b str> {
        self.native_symbols.gtype(gtype)
    }

    /// One ordered table per helper scope. A declaration and its uses capture
    /// the same entry; neither reconstructs a parameter's C spelling.
    fn helper_scope<const N: usize>(&self, labels: [HelperName; N]) -> [&str; N] {
        labels.map(|label| self.helper_names[label as usize].as_str())
    }

    fn argument_names(&self, length: usize) -> Vec<String> {
        let [prefix] = self.helper_scope([HelperName::Argument]);
        (0..length).map(|at| format!("{prefix}{at}")).collect()
    }

    fn reserved_public_names(&self) -> Vec<Diagnostic> {
        self.source_symbols.reserved_public_names()
    }

    fn declaration(&self, callee: &Callee) -> Option<&Func> {
        self.source_symbols.declaration(callee)
    }

    fn function(&self, name: &str) -> String {
        self.source_symbols.function(name)
    }

    fn direct_arguments(
        &self,
        function: &Func,
        arguments: &mut Vec<String>,
    ) -> Result<(), Diagnostic> {
        self.dispatch_abi.direct_arguments(function, arguments);
        self.pad_arguments(function, arguments)
    }

    fn pad_arguments(
        &self,
        function: &Func,
        arguments: &mut Vec<String>,
    ) -> Result<(), Diagnostic> {
        let supplied = arguments.len().saturating_sub(function.params.len());
        for ty in self
            .dispatch_abi
            .parameters
            .extra(function)
            .iter()
            .skip(supplied)
        {
            let ty = dispatch_abi::channel_type(self, ty, false, &function.origin)?;
            arguments.push(format!("({ty}){{0}}"));
        }
        Ok(())
    }

    fn receiver_type(&self, function: &Func) -> Option<&'static str> {
        self.dispatch_abi.receiver_type(function)
    }
}

impl std::ops::Deref for Emission<'_> {
    type Target = Program;
    fn deref(&self) -> &Program {
        self.source
    }
}

/// What an emitter needs beyond the function it is emitting.
///
/// Layouts come from the program because a field's name and position are a
/// property of its *type*, not of the function reading it; literals come from
/// the program because two functions naming the same string must reach the same
/// static.
struct Context<'a> {
    program: &'a Emission<'a>,
    /// Object aliases have one physical C struct, independent of contracts.
    layouts: &'a nts_core::hir::fields::LayoutIndex,
    /// Which arrays of references can be in a cycle, decided once for the
    /// program: the descriptor an allocation names is the answer the collector
    /// acts on, so every allocation has to ask the same one.
    cycles: &'a nts_core::hir::Cycles,
    /// Which layouts' objects die through a release specialized by type.
    typed: &'a TypedReleases,
    /// The target's C ABI, which decides every size and offset emitted.
    abi: NativeAbi,
    literals: &'a Literals,
    templates: bool,
    /// Whether the product's exports enter through its start
    /// ([`nts_codegen_common::product::Product::enters`]).
    enters: bool,
    /// Values something in this function reads.
    ///
    /// A call whose result nobody wants still has to happen, so dead-code
    /// elimination keeps it — but assigning it to a local nobody reads is
    /// `-Wunused-but-set-variable`, which is an error under the flags the
    /// generated file is compiled with. `c.advance();` as a statement is
    /// exactly that.
    read: rustc_hash::FxHashSet<ValueId>,
    uses: RefCell<BodyUses>,
}

impl Context<'_> {
    /// Record only an external helper after its call is known writable.
    fn record_unicode_call(&self, callee: &Callee) {
        if let Callee::External(name) = callee {
            self.uses.borrow_mut().unicode.record(name);
        }
    }

    /// Exact C object-type equality, without granting an assignability edge.
    fn same_object_type(&self, left: &HirType, right: &HirType) -> bool {
        self.layouts
            .of(left)
            .is_some_and(|layout| self.layouts.of(right) == Some(layout))
    }
}

/// References recorded as each body is written, discarded with refused bodies.
#[derive(Default)]
struct BodyUses {
    unicode: UnicodeNeeds,
    dispatch: FxHashSet<usize>,
}

/// Which Unicode data a program reaches: the case-conversion directions and
/// the normalization tables, recorded as emission writes each call
/// ([`call_text`]) and unioned over the bodies emission kept, and the `RegExp`
/// property sets its matchers print.
///
/// Typed rather than one boolean because each part is separate data: a
/// program that only lowercases ships the lowercase tables, and the
/// uppercase half -- the larger one, with the expansions -- is compiled out
/// of the runtime with it. Normalization is a level ([`Normalization`]).
/// Carried on [`Emitted`] so every consumer (the C link, the LLVM link
/// through the same support list, the bench) answers from the one recording.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct UnicodeNeeds {
    pub lower: bool,
    pub upper: bool,
    pub normalization: Normalization,
    /// `RegExp` sets generated from the UCD (`\p{…}`), printed into the
    /// program's own matcher tables: they link no runtime file, and owe only
    /// the Unicode data notice.
    pub regexp_sets: bool,
}

/// The normalization tables a program reads, each level including the one
/// below it: the canonical tables (classes, decompositions, compositions)
/// serve every form; the compatibility tables only NFKC, NFKD and a form
/// chosen at run time.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Ord, PartialOrd)]
pub enum Normalization {
    #[default]
    None,
    Canonical,
    Compatibility,
}

impl UnicodeNeeds {
    pub const NONE: Self = Self {
        lower: false,
        upper: false,
        normalization: Normalization::None,
        regexp_sets: false,
    };
    pub const ALL: Self = Self {
        lower: true,
        upper: true,
        normalization: Normalization::Compatibility,
        regexp_sets: true,
    };

    /// Whether the program carries any UCD-derived data, and so its notice.
    #[must_use]
    pub const fn any(self) -> bool {
        self.helpers() || self.regexp_sets
    }

    /// Whether a Unicode runtime helper is called, so `nts_unicode.h` is
    /// included.
    #[must_use]
    pub const fn helpers(self) -> bool {
        self.case() || self.normalization()
    }

    /// Whether case conversion (`nts_unicode.c`) is linked.
    #[must_use]
    pub const fn case(self) -> bool {
        self.lower || self.upper
    }

    /// Whether normalization (`nts_normalize.c`) is linked.
    #[must_use]
    pub const fn normalization(self) -> bool {
        !matches!(self.normalization, Normalization::None)
    }

    fn union(self, other: Self) -> Self {
        Self {
            lower: self.lower || other.lower,
            upper: self.upper || other.upper,
            normalization: self.normalization.max(other.normalization),
            regexp_sets: self.regexp_sets || other.regexp_sets,
        }
    }

    /// Every helper that reaches the tables, with what it needs of them.
    const HELPERS: [(&'static str, Self); 10] = {
        let lower = Self {
            lower: true,
            ..Self::NONE
        };
        let upper = Self {
            upper: true,
            ..Self::NONE
        };
        let canonical = Self {
            normalization: Normalization::Canonical,
            ..Self::NONE
        };
        let both = Self {
            normalization: Normalization::Compatibility,
            ..Self::NONE
        };
        [
            ("nts_str_to_lower_case", lower),
            ("nts_str_to_lower_case_changed", lower),
            ("nts_str_to_upper_case", upper),
            ("nts_str_to_upper_case_changed", upper),
            ("nts_str_normalize_nfc", canonical),
            ("nts_str_normalize_nfd", canonical),
            ("nts_str_normalization_form", canonical),
            ("nts_str_normalize_nfkc", both),
            ("nts_str_normalize_nfkd", both),
            ("nts_str_normalize", both),
        ]
    };

    /// Note one helper name a written call names.
    fn record(&mut self, name: &str) {
        if let Some((_, needs)) = Self::HELPERS.iter().find(|(helper, _)| *helper == name) {
            *self = self.union(*needs);
        }
    }

    /// What a program's emitted text calls, for a builder that holds the text
    /// rather than the [`Emitted`] that recorded it (the benchmark harness).
    /// The same helper list as the recording, read as written calls.
    #[must_use]
    pub fn of_text(text: &str) -> Self {
        Self::HELPERS
            .iter()
            .filter(|(helper, _)| text.contains(&format!("{helper}(")))
            .fold(Self::NONE, |all, (_, needs)| all.union(*needs))
    }
}

/// C for one program, and what could not be emitted.
#[derive(Debug)]
pub struct Emitted {
    publication: dispatch_abi::Published,
    pub writer: CodeWriter,
    /// C declarations and stable object aliases for the entry modules' exports.
    pub header: String,
    pub diagnostics: Vec<Diagnostic>,
    /// Which case-conversion directions the emitted bodies call, recorded as
    /// their calls were written, and whether the matchers print UCD sets:
    /// decides the `#include`, which generated tables ship and the notice.
    pub(crate) unicode_needs: UnicodeNeeds,
    /// The functions whose bodies this backend declined to emit.
    ///
    /// A *name* list rather than the diagnostics, because the consumer is the
    /// Node-API wrapper and it needs to answer "did the body get emitted" per
    /// function. It has no other way to ask: `emit` reports what went wrong and
    /// not who it happened to, so the wrapper published a name whose symbol the
    /// backend had refused, and the link failed with an undefined symbol.
    ///
    /// That is a correct report and a poor one. `no addon built` reads as the
    /// module being far away when it is one function's body, and the honest
    /// version is a decline naming the function before the link is attempted.
    pub refused: Vec<String>,
    /// The C symbols an artifact built from this program should export, for a
    /// linker version script.
    ///
    /// **A published *name* is not a symbol**, and the difference has been
    /// invisible because nothing looked. A version script built from
    /// `public_api` named `Counter` for an exported class; no symbol answers to
    /// that, so `nm` on the `.so` found neither `Counter` nor the construction
    /// hole -- the hole is emitted, marked `local` by a script looking for a
    /// differently-named symbol, and removed. `construction_hole`'s own doc
    /// calls it "the only symbol among these that leaves the translation unit",
    /// which described an intention rather than the artifact.
    pub exported_symbols: Vec<String>,
    /// Published names that contribute no exported symbol at all.
    ///
    /// A class is the case. Its methods take `NtsObj_X *`, a layout the
    /// consumer does not have and this boundary deliberately does not hand out,
    /// and the construction hole returns an opaque `NtsHeader *` -- so a C
    /// caller can allocate one and call nothing on it. The hole exists for a
    /// *wrapper* linked into the same artifact, which is why it has external
    /// linkage and is still not part of the published ABI.
    ///
    /// Reported rather than silently dropped: a product that publishes a class
    /// into a shared library is asking for something this boundary does not do,
    /// and a version script that quietly names nothing is how that went
    /// unnoticed.
    pub published_without_a_symbol: Vec<String>,
    /// Assertions about foreign types and functions, for a translation unit
    /// that includes the real headers to accept or refuse. Empty when the
    /// program names no foreign declaration, and then no file is written:
    /// an empty witness reads as "checked" and has checked nothing.
    pub witness: String,
}

impl Emitted {
    /// The backend's surviving entries, authenticated by the exact shared plan
    /// that emitted them. An independently rebuilt plan is not this proof.
    #[must_use]
    pub fn published_entries<'e, 'p>(
        &'e self,
        plan: &'e EntryAbi<'p>,
    ) -> Option<PublishedEntries<'e, 'p>> {
        self.publication.view(plan, &self.refused)
    }

    #[must_use]
    pub fn is_complete(&self) -> bool {
        self.diagnostics.is_empty()
    }

    /// Which case-conversion directions this program's emitted bodies call,
    /// as recorded at emission. One answer, from the recording: the bodies
    /// exist before the translation unit is assembled, so there is no second
    /// text scan to disagree with it.
    #[must_use]
    pub fn unicode_needs(&self) -> UnicodeNeeds {
        self.unicode_needs
    }

    /// The files to write beside `program.c`, this program's set.
    #[must_use]
    pub fn support_files(&self) -> Vec<Support<'_>> {
        let mut files = support_files(self.unicode_needs);
        // The header wherever a binding names it, which the witness then
        // includes; the source only where a signal is connected, since that is
        // what brings libgobject into the link.
        // Or registers a class of its own over one (`emit/gobject.rs`), or
        // holds a boxed record (`nts_gobject_boxed`, `_copy`, `_new`), or asks
        // whether a value is one (`nts_gobject_is_boxed`).
        let text = self.writer.text();
        // Or erases a `GObject` handle into a value (`NTS_TAG_HANDLE_GOBJECT`),
        // which the family's registration in that file is what counts. Or,
        // never-free, keeps a `GObject` a call handed it (`nts_gobject_made`,
        // `hir::floating`): a program that makes a widget and connects nothing
        // failed to link without this.
        // A template's class registers through `nts_gobject.c` too, and a
        // construction given construct-only properties builds through it
        // (`nts_gobject_with_builder_new`).
        let connects = text.contains("nts_gtk_")
            || text.contains("nts_gobject_with_builder_")
            || text.contains("nts_gobject_connect(")
            || text.contains("nts_gobject_register(")
            || text.contains("nts_gobject_boxed")
            || text.contains("nts_gobject_is_boxed(")
            || text.contains("NTS_TAG_HANDLE_GOBJECT")
            || text.contains("nts_gobject_made(");
        if connects || self.witness.contains(GOBJECT_HEADER_NAME) {
            files.push(Support {
                name: GOBJECT_HEADER_NAME,
                contents: GOBJECT_HEADER,
                compiled: false,
            });
        }
        if connects {
            files.push(Support {
                name: GOBJECT_SOURCE_NAME,
                contents: GOBJECT_SOURCE,
                compiled: true,
            });
        }
        // The GTK support file includes its header, and a binding that
        // declares one of its functions names the header to the witness.
        if text.contains("nts_gtk_") || self.witness.contains(GTK_HEADER_NAME) {
            files.push(Support {
                name: GTK_HEADER_NAME,
                contents: GTK_HEADER,
                compiled: false,
            });
        }
        if text.contains("nts_gtk_") {
            files.push(Support {
                name: GTK_SOURCE_NAME,
                contents: GTK_SOURCE,
                compiled: true,
            });
        }
        // Where the program calls the Windows Runtime's helpers, whichever
        // backend renders it: both lower the same calls.
        if WINRT_HELPERS
            .iter()
            .any(|helper| self.writer.text().contains(helper))
        {
            files.push(Support {
                name: WINRT_SOURCE_NAME,
                contents: WINRT_SOURCE,
                compiled: true,
            });
        }
        if reaches_json(text) {
            files.push(Support {
                name: JSON_SOURCE_NAME,
                contents: JSON_SOURCE,
                compiled: true,
            });
        }
        files.push(Support {
            name: "program.h",
            contents: &self.header,
            compiled: false,
        });
        if !self.witness.is_empty() {
            files.push(Support {
                name: NATIVE_WITNESS_NAME,
                contents: &self.witness,
                compiled: false,
            });
        }
        files
    }
}

/// Emit a whole program as one translation unit.
/// Drop every body that calls a function this backend refused, to a fixed point.
///
/// `drop_callers_of_refused` does this for a *lowering* refusal, and it runs
/// before any backend sees the program, so it cannot see one made here. The
/// result was a translation unit that called a symbol nothing defines: node's
/// `punycode` refused `error(type): never` and emitted its eight call sites
/// anyway. A refusal that leaves its callers behind is not a refusal, it is a
/// link error with a diagnostic attached -- and the only reason it was not
/// silent is that C wants a definition at link time.
///
/// A loop rather than one pass: dropping a caller can orphan its own caller,
/// and the fixed point is what `drop_callers_of_refused` computes for the same
/// reason.
///
/// Direct calls only. A dropped function that a dispatch table names used to be
/// left as a dangling symbol on the argument that a null slot is worse than a
/// link error -- true while nothing checked the slot. It is not true now:
/// `emit_object_descriptors` takes the surviving names, writes null for a slot
/// whose body is gone, and refuses the one case where null is reachable, which
/// is a closure. So the table agrees with the bodies, and the case that would
/// have been a silent crash is a diagnostic instead.
///
/// **What it drops goes into `refused`**, and that omission is what made this
/// comment's own story happen a second time. `Emitted::refused` is what the
/// napi wrapper consults before writing a call, and it held only the *direct*
/// declines -- so a body dropped here as a cascade was invisible to it. The
/// addon then declared `module__init`, called it from `NAPI_MODULE_INIT`, and
/// nothing defined it.
///
/// That artefact **links**: a shared object resolves undefined symbols at load,
/// so `clang` is content, `emit-c` exits 0 and prints `wrote program.c`, and
/// `node` fails at `require` with `undefined symbol: module__init`. The whole
/// pipeline green and the artefact unloadable.
///
/// `process` read **92 failed** in the compiled axis on one load failure
/// counted 92 times, and it was the Node lane bracketing two pinned compilers
/// that found it -- from their end it is a module that fails every test.
fn drop_orphaned_bodies(
    program: &Emission<'_>,
    bodies: &mut Vec<(String, CodeWriter, &Func, BodyUses)>,
    diagnostics: &mut Vec<Diagnostic>,
    refused: &mut Vec<String>,
) {
    loop {
        let defined: rustc_hash::FxHashSet<&str> = bodies
            .iter()
            .map(|(_, _, func, _)| func.name.as_str())
            .collect();
        // The ops each block still *holds*, not every value the function ever
        // made. A `ValueId` is an index -- so is a field and so is a block --
        // which means a pass cannot renumber and taking an op out of the
        // control flow leaves it behind in the value list. Scanning that list
        // reports a call nothing will emit, and this is the third place tonight
        // that made the same mistake: `hir::drop_callers_of_refused` looped
        // forever re-finding an excised call, `verify::check_calls` refused to
        // emit `os` over one, and this dropped `module#init` after
        // `excise_from_initializer` had removed exactly the call it names --
        // which the addon still calls, so the module linked and died at
        // `dlopen` with an undefined symbol.
        let orphan = bodies.iter().enumerate().find_map(|(at, (_, _, func, _))| {
            func.blocks
                .iter()
                .flat_map(|block| block.ops.iter())
                .find_map(|value| match &func.values[value.0 as usize].kind {
                    OpKind::Call {
                        callee: Callee::Direct(name),
                        ..
                    } if !defined.contains(name.as_str()) => Some((
                        at,
                        name.clone(),
                        func.values[value.0 as usize].origin.clone(),
                        "calls",
                    )),
                    // **Taking a function value is a use of its `#call`**, and
                    // this looked only for calls. A captureless closure emits as
                    // the address of one immortal instance, and nothing checked
                    // that the instance's table has anything in it -- so a body
                    // that *hands the value on* rather than calling it survived
                    // while its `#call` was dropped, and the program jumped
                    // through a null table at whatever eventually called it.
                    //
                    // The React lane found it and it cost them days: `main_`
                    // stores `&__nts_fnval_NtsObj_Closure3117` into React's jsx
                    // slot, `Closure3117#call` was refused for a reason inside
                    // `useState`, `main` was **not** refused, the program built,
                    // and `callComponent` called `descriptor->methods[35]` on a
                    // descriptor whose methods pointer is `0`. Every line of the
                    // cascade was true and none of them named `main`.
                    //
                    // `bridge_text` eight hundred lines down already asks this of
                    // a *bridge* -- "a callback bridge whose closure publishes no
                    // function" -- so the sibling that publishes a value to
                    // compiled code was the one not asking. One of two paths
                    // asking is the shape this file has now been fixed for four
                    // times in a day.
                    OpKind::ClosureStatic => {
                        let op = &func.values[value.0 as usize];
                        let call = layout_of(program, &op.ty, &op.origin)
                            .ok()
                            .and_then(nts_core::hir::Layout::closure_call)?;
                        // **"holds a value of", not "calls"**, because this body
                        // does neither a call nor anything a reader would look
                        // for one at: it takes the function's address. Saying
                        // "calls" would send them to a call site that is not
                        // there, which is the class of wrongness the three
                        // reasons below exist to avoid.
                        (!defined.contains(call))
                            .then(|| (at, call.to_owned(), op.origin.clone(), "holds a value of"))
                    }
                    _ => None,
                })
        });
        let Some((at, missing, origin, how)) = orphan else {
            return;
        };
        let orphaned = bodies[at].2.name.clone();
        // **Which of the three reasons it is**, because "refused above" is a
        // claim about the output and it was false in two of them.
        //
        // The React lane spent a while on an abstract method no class
        // implements: NTS2009 named `Maker#make`, nothing above named it, and
        // every line of the cascade pointed at a refusal that did not exist. A
        // cause with no line of its own is worse than a missing message -- it
        // reads as evidence, and the reader goes looking for the refusal rather
        // than for the absence.
        //
        // The three are genuinely different and only the first is this
        // backend's: a name this pass dropped a moment ago, a name *lowering*
        // declined (whose reason is recorded and can be quoted), and a name
        // nothing in the program ever defined -- which is what an abstract
        // member with no implementer is, and is not a refusal by anybody.
        let why = if refused.contains(&missing) {
            "which this backend refused above".to_owned()
        } else if let Some((_, reason)) = program
            .uncompiled
            .iter()
            .map(|entry| (&entry.name, &entry.reason))
            .find(|(name, _)| **name == missing)
        {
            format!("which this lowering declined: {reason}")
        } else {
            "which nothing in this program defines -- a member declared and never \
             implemented has no function to call"
                .to_owned()
        };
        diagnostics.push(Diagnostic::error(
            "NTS2009",
            format!(
                "`{}` cannot be emitted because it {how} `{}`, {why}",
                nts_core::hir::own::source_name(&orphaned),
                nts_core::hir::own::source_name(&missing)
            ),
            origin.location,
        ));
        refused.push(orphaned);
        bodies.remove(at);
    }
}

impl Emitted {
    /// A program with no functions at all: nothing to emit and nothing to
    /// export, but still a well-formed answer rather than an error.
    fn empty(
        writer: CodeWriter,
        diagnostics: Vec<Diagnostic>,
        refused: Vec<String>,
        plan: &EntryAbi<'_>,
    ) -> Self {
        Self {
            publication: dispatch_abi::Published::empty(plan, &diagnostics),
            writer,
            header: header::empty(),
            diagnostics,
            unicode_needs: UnicodeNeeds::NONE,
            refused,
            exported_symbols: Vec::new(),
            published_without_a_symbol: Vec::new(),
            witness: String::new(),
        }
    }
}

/// The C symbols an artifact exports, and the published names that have none.
///
/// A published name is not a symbol. A function's is its mangled name and a
/// value export's is its global; a **class has neither**, and a version script
/// built from `public_api` named `Counter` for one -- a symbol nothing answers
/// to, which the linker then used to mark the real ones local.
fn published_symbols(program: &Emission<'_>) -> (Vec<String>, Vec<String>) {
    let mut symbols = Vec::new();
    let mut without = Vec::new();
    for (emitted, published) in &program.public_api {
        if program.native_funcs().any(|func| func.name == *emitted) {
            symbols.push(program.function(emitted));
        } else if let Some(at) = program
            .globals
            .iter()
            .position(|global| global.name == *emitted)
        {
            symbols.push(program.source_symbols.global(at));
        } else if !refused_by_lowering(program, emitted) {
            without.push(published.clone());
        }
    }
    (symbols, without)
}

/// Whether lowering declined this name, as opposed to compiling it to nothing.
///
/// **Two different absences, and only one of them is news.** A refused export
/// has no symbol because it was never compiled -- `Wrote::refused` counts it and
/// the build already prints the diagnostic. A *class* has no symbol although
/// everything about it compiled. Folding them together would report every
/// refusal twice under a sentence about layouts, and would leave nothing that
/// means what `published_without_a_symbol` is for.
fn refused_by_lowering(program: &Emission<'_>, emitted: &str) -> bool {
    program
        .uncompiled
        .iter()
        .map(|entry| (&entry.name, &entry.reason))
        .any(|(name, _)| {
            // **Both separators, because a member's key carries the one its emitted
            // name does**: `Owner#member` for an instance method, `Owner.member` for a
            // static. Only `#` was tested here, and it answered for a static only
            // because the *bare* member name happened to be recorded beside it -- so
            // when `note_uncompiled` stopped publishing a member under its bare name,
            // a class whose only refusal was a static would have started reporting
            // "published without a symbol" about a name lowering had declined.
            name == emitted
                || name
                    .split_once(['#', '.'])
                    .is_some_and(|(owner, _)| owner == emitted)
        })
}

/// C for `program`, laid out for a target whose C ABI is `abi`.
///
/// HIR is the same for every target. Everything that depends on the target
/// (a `long`'s width, the offsets after it, a `sizeof`) is resolved here from
/// `abi`, which is required rather than defaulted so that no caller gets the
/// host's answer by omission.
#[must_use]
pub fn emit(input: &Program, abi: NativeAbi) -> Emitted {
    emit_planned(&EntryAbi::new(input), abi)
}

/// Emit using the caller's shared, immutable entry ABI plan. The returned C
/// owns its output; only a later publication view borrows the plan's Program.
#[must_use]
pub fn emit_planned(plan: &EntryAbi<'_>, abi: NativeAbi) -> Emitted {
    emit_planned_for_census(plan, abi, None, Product::Program)
}

/// Render with an explicitly requested memory census.
#[must_use]
#[expect(
    clippy::too_many_lines,
    reason = "assembles the translation unit in dependency order"
)]
pub fn emit_planned_for_census<'p>(
    plan: &EntryAbi<'p>,
    abi: NativeAbi,
    census: Option<&'p nts_core::hir::memory::EmissionSites>,
    product: Product,
) -> Emitted {
    let mut emission = Emission::planned(plan);
    emission.census = census;
    emission.product = product;
    let program = &emission;
    let mut writer = CodeWriter::new();
    let mut diagnostics = program.reserved_public_names();

    let mut refused = Vec::new();
    let Some(first) = program.funcs.first() else {
        return Emitted::empty(writer, diagnostics, refused, plan);
    };
    let origin = first.origin.clone();

    // Each function is emitted speculatively and kept only if it succeeded. A
    // half-emitted function is worse than an absent one: it declares a signature
    // and a body that does not return, which compiles into a callable shell.
    // Two different TypeScript names can mangle to one C name — `double` and
    // `double_` both become `double_`. Emitting both would produce a redefinition
    // error far from its cause, so it is caught here where the cause is known.
    let mut claimed: rustc_hash::FxHashMap<String, String> = rustc_hash::FxHashMap::default();
    for func in program.native_funcs() {
        let c_name = program.function(&func.name);
        if let Some(previous) = claimed.insert(c_name.clone(), func.name.clone())
            && previous != func.name
        {
            diagnostics.push(Diagnostic::error(
                "NTS2004",
                format!(
                    "`{}` and `{previous}` both need the C name `{c_name}`",
                    func.name
                ),
                func.origin.location,
            ));
        }
    }

    // Factories share C's ordinary identifier namespace with native functions.
    // Check complete emitted names, including every prefix and identity suffix.
    diagnostics.extend(claim_construction_entries(
        &construction_entries(program),
        &mut claimed,
        origin.location,
    ));

    // Bodies intern at actual use. Their request scopes are retained only if
    // the body survives backend refusal and orphan pruning.
    let literals = Literals::default();

    let cycles = program.cycles();
    let typed = TypedReleases::plan(program, &cycles);
    // Whether the product calls the runtime, which decides whether its
    // exports enter through its start and whether it has one.
    let uses_runtime_helper = nts_core::hir::runtime::uses_runtime_helper(program);
    let mut bodies = emit_bodies(
        program,
        abi,
        (&cycles, &typed),
        (&literals, program.product.enters(uses_runtime_helper)),
        &mut diagnostics,
        &mut refused,
    );
    drop_orphaned_bodies(program, &mut bodies, &mut diagnostics, &mut refused);
    // Recorded now, from the bodies that survived, and so before the
    // translation unit below is assembled: the `#include` and the shipped
    // tables both read this one recording.
    let unicode_needs = recorded_unicode_needs(&bodies).union(UnicodeNeeds {
        regexp_sets: program.regexps.prints_unicode_data(),
        ..UnicodeNeeds::NONE
    });
    // The C names of the functions this translation unit will actually define,
    // after the backend's own refusals have taken their callers with them.
    // `program.funcs` is the wrong list: it still holds the bodies dropped just
    // above, and a dispatch table built from it names them.
    let defined: rustc_hash::FxHashSet<String> = bodies
        .iter()
        .map(|(_, _, func, _)| program.function(&func.name))
        .collect();

    let mut object_types = CodeWriter::new();
    emit_object_types(&mut object_types, &origin, program, abi, &mut diagnostics);
    let header = header::emit(
        program,
        &defined,
        &origin,
        object_types.text(),
        &mut diagnostics,
    );

    let descriptors = descriptors_reached(&bodies);
    let demand = Demand::of(program, &bodies);

    writer.line(&origin, "/* Generated by nts. Do not edit. */");
    // Whatever a native binding names, when a struct here is that header's and
    // not ours -- see `header::bindings`, which emits the same block for
    // `program.h`. Unlike there the macros are *defined* rather than required:
    // this is a file whose first line we own, which is the only place a
    // feature-test macro can still decide anything.
    native_preamble(&mut writer, &origin, program);
    // The runtime, and otherwise nothing a binding did not ask for -- notably
    // not <stdlib.h>, which declares `div`, a name a TypeScript program is
    // entitled to use.
    writer.line(&origin, format!("#include \"{RUNTIME_HEADER_NAME}\""));
    // The limit the program is built for, which the runtime it links against
    // must be built for too: a compile-time check of this unit's header and a
    // link-time one of the runtime's (`NTS_STRING_LIMIT_IS`). A program that
    // builds no string cannot tell one limit from another, and may link
    // without the runtime at all.
    if nts_core::hir::string_limit::builds_strings(program) {
        writer.line(
            &origin,
            format!("NTS_STRING_LIMIT_IS({});", program.string_limit.units()),
        );
    }
    for line in regexp::emit(&program.regexps).lines() {
        writer.line(&origin, line);
    }
    if let Some(census) = census {
        writer.line(
            &origin,
            format!(
                "const uint32_t nts_census_program_site_count = {};",
                census.census.sites.len()
            ),
        );
        writer.line(
            &origin,
            "__attribute__((constructor)) static void __nts_census_require_runtime(void) { (void)nts_census_site(UINT64_C(0)); }",
        );
    }
    // A counting build says so, for the counting harness to check
    // (`nts_codegen_common::release::Counting`): under the macro the typed
    // releases below count under, so C's program and its hooks agree.
    let guard = nts_codegen_common::release::COUNTING_GUARD;
    writer.line(&origin, "#ifdef NTS_COUNT_OPERATIONS");
    writer.line(&origin, format!("extern const char {guard};"));
    writer.line(
        &origin,
        format!("__attribute__((weak)) const char {guard} = 1;"),
    );
    writer.line(&origin, "#endif");
    // The Unicode header, where the program reaches one of its helpers.
    //
    // Its helpers are declared there and defined in `nts_unicode.c`, which is
    // already compiled and linked -- only the prototype was ever missing. The
    // emitter used to supply one from the *call's* argument types, which
    // differed from the header by a `const` and made the two impossible to see
    // at once: `conflicting types for 'nts_str_to_lower_case'` the moment
    // anything included both.
    //
    // Including it here rather than force-including it at the build is what
    // makes the file self-describing: a generated translation unit names the
    // headers it needs, and every caller of `emit-c` gets the same answer
    // without a flag. `runtime/node/build.sh` had to revert exactly that flag
    // because of the conflict, and now needs no flag at all.
    if unicode_needs.helpers() {
        writer.line(&origin, format!("#include \"{UNICODE_HEADER_NAME}\""));
    }
    writer.append(object_types);
    native_memory::helpers(&mut writer, &origin, program);
    objc::declarations(&mut writer, &origin, program);
    objc::blocks(&mut writer, &origin, program);
    com::delegates(&mut writer, &origin, program);
    // A foreign object system's retain and release, declared with the shape
    // every such pair has (the object in, and for retain, the object back),
    // for exactly the pairs this program calls.
    counting_declarations(&mut writer, &origin, program);

    // Forward declarations, so a call does not depend on definition order — and
    // only for functions that actually have a definition. Before the
    // descriptors, because a dispatch table takes the address of a function and
    // C wants that declared.
    for (signature, _, _, _) in &bodies {
        writer.line(&origin, format!("{signature};"));
    }
    // And for the functions it calls and does *not* define. A
    // `declare function` is a promise that a symbol exists at link time, and
    // without a prototype the call is an implicit declaration -- which C99
    // removed and clang rejects.
    // Collected rather than aborted. One binding this cannot declare used to
    // discard **every** prototype in the program, so a single unspellable
    // return turned into an implicit declaration for every other binding the
    // module calls -- a much larger failure than the one being reported, and
    // reported as something else entirely.
    match external_prototypes(program, abi) {
        Ok(prototypes) => {
            for prototype in prototypes {
                writer.line(&origin, prototype);
            }
        }
        Err((prototypes, refusals)) => {
            for prototype in prototypes {
                writer.line(&origin, prototype);
            }
            diagnostics.extend(refusals);
        }
    }
    writer.blank(&origin);

    let kept = bodies
        .iter()
        .map(|(_, _, func, _)| func.name.as_str())
        .collect();
    let mut data = CodeWriter::new();
    let typed_arrays = typed_array_elements(&bodies, &typed, &cycles);
    let mut dispatch = emit_object_descriptors(
        &mut data,
        &origin,
        program,
        (&cycles, &typed, &typed_arrays),
        (&defined, &demand),
        &literals,
        &mut diagnostics,
    );
    dispatch.entries.extend(
        bodies
            .iter()
            .flat_map(|(_, _, _, uses)| uses.dispatch.iter().copied())
            .filter(|&at| defined.contains(&program.function(&program.funcs[at].name))),
    );
    let entries_available =
        match program
            .dispatch_abi
            .emit_adapters(&mut writer, program, &defined, &dispatch)
        {
            Ok(()) => true,
            Err(diagnostic) => {
                diagnostics.push(diagnostic);
                false
            }
        };
    emit_descriptors(&mut data, &origin, &descriptors);
    emit_templates(&mut data, program, &literals, &literals.templates(&kept));
    emit_literals(
        &mut writer,
        &origin,
        &literals.definitions(&kept),
        (program.product, uses_runtime_helper),
    );
    writer.append(data);
    let mut published_values = rustc_hash::FxHashMap::default();
    if let Err(diagnostic) = emit_globals(&mut writer, program, &mut published_values) {
        diagnostics.push(diagnostic);
    }
    if let Err(diagnostic) = emit_closure_call_slot(&mut writer, &origin, program) {
        diagnostics.push(diagnostic);
    }

    emit_bridges(&mut writer, &origin, program, &mut diagnostics);

    for (_, body, _, _) in bodies {
        writer.append(body);
    }

    let witness = witness_file(program, abi, &origin, &mut diagnostics);

    let (exported_symbols, published_without_a_symbol) = published_symbols(program);
    let publication = dispatch_abi::Published::new(
        plan,
        &defined,
        dispatch,
        published_values,
        entries_available,
        &diagnostics,
    );
    Emitted {
        publication,
        writer,
        header,
        diagnostics,
        unicode_needs,
        refused,
        exported_symbols,
        published_without_a_symbol,
        witness,
    }
}

/// Prototypes for every function this program calls and does not define.
///
/// Authored native declarations supply their ABI directly. Compiler runtime
/// calls must be declared by a runtime header. Neither path invents a prototype
/// from argument representations: specialization cannot change a callee's ABI.
type Prototypes = Result<Vec<String>, (Vec<String>, Vec<Diagnostic>)>;

/// The callback bridges, after every prototype and before every body.
///
/// That position is the requirement: a bridge is a *definition* that calls a
/// compiled function, so the function must already be declared, and nothing in
/// a body refers to a bridge except by the name written here.
fn emit_bridges(
    writer: &mut CodeWriter,
    origin: &Origin,
    program: &Emission<'_>,
    diagnostics: &mut Vec<Diagnostic>,
) {
    match native_memory::bridges(writer, origin, program) {
        Ok(true) => writer.blank(origin),
        Ok(false) => {}
        Err(diagnostic) => diagnostics.push(diagnostic),
    }
    // A method the runtime calls is an entry point of the same kind: after
    // every prototype, before every body.
    if let Err(diagnostic) = objc::classes(writer, origin, program) {
        diagnostics.push(diagnostic);
    }
    if let Err(diagnostic) = gobject::classes(writer, origin, program) {
        diagnostics.push(diagnostic);
    }
    // And one a COM interface's table calls, of the same kind again.
    if let Err(diagnostic) = com::classes(writer, origin, program) {
        diagnostics.push(diagnostic);
    }
}

/// The claims this program makes about foreign declarations, as a file.
///
/// Separate from the program's own `CodeWriter`: this is not part of the
/// program. It is a set of claims *about* it, for a translation unit that sees
/// the real headers -- which `program.c`, defining those structs itself, never
/// can.
///
/// Empty when the program names no foreign declaration. No file is then
/// written, because an empty witness reads as "checked" and has checked
/// nothing.
fn witness_file(
    program: &Emission<'_>,
    abi: NativeAbi,
    origin: &Origin,
    diagnostics: &mut Vec<Diagnostic>,
) -> String {
    let mut claims = CodeWriter::new();
    // And the class struct slots the program fills, asked of the same headers
    // (`gobject::slot_claims`): the witness writes them, and knows nothing of
    // what they are.
    let filled = native_memory::witness(&mut claims, origin, program, abi).map(|wrote| {
        let slots = gobject::slot_claims(program);
        for claim in &slots {
            claims.line(origin, claim.clone());
        }
        wrote || !slots.is_empty()
    });
    match filled {
        Ok(true) => {
            let mut file = CodeWriter::new();
            file.line(origin, "/* Generated by nts. Do not edit.");
            file.line(
                origin,
                "   Compile this on its own -- it defines no symbol and emits no code.",
            );
            file.line(
                origin,
                "   It compares what nts believes against what the real headers say,",
            );
            file.line(
                origin,
                "   which program.c, defining those structs itself, never can. */",
            );
            // Before every include, which is the only position in which a
            // feature-test macro does anything: glibc reads `_GNU_SOURCE` in
            // `features.h`, which the first system header pulls in, and a
            // definition after that point is simply late.
            for define in &program.native_defines {
                match define.split_once('=') {
                    Some((name, value)) => file.line(origin, format!("#define {name} {value}")),
                    None => file.line(origin, format!("#define {define} 1")),
                }
            }
            let mut included: Vec<&str> = Vec::new();
            for header in &program.native_headers {
                // Kept as authored. `<x.h>` and `"x.h"` differ in where the
                // preprocessor looks, and a project header on the quoted path
                // is not the system one that happens to share its name.
                let spelled = if header.starts_with('<') || header.starts_with('"') {
                    header.clone()
                } else {
                    format!("<{header}>")
                };
                included.push(header.trim_matches(['<', '>', '"']));
                file.line(origin, format!("#include {spelled}"));
            }
            // `offsetof` is the assertion mechanism, and `uint8_t` and friends
            // are how a scalar is spelled here -- neither asserts anything
            // about the consumer's target, and both are needed to say what
            // does. A binding naming no fixed-width type pays an unused
            // include; one naming one and missing it does not compile.
            //
            // `bool` likewise: a `boolean` is spelled `bool`, which C11 has
            // only through `<stdbool.h>`. It worked for as long as each
            // binding's own header happened to include it, and
            // `objc_registerClassPair`'s neighbour `class_addMethod`, bound
            // with no header of its own, was the first that did not.
            for mechanism in ["stddef.h", "stdint.h", "stdbool.h"] {
                if !included.contains(&mechanism) {
                    file.line(origin, format!("#include <{mechanism}>"));
                }
            }
            file.blank(origin);
            file.append(claims);
            file.into_text()
        }
        Ok(false) => String::new(),
        Err(diagnostic) => {
            diagnostics.push(diagnostic);
            String::new()
        }
    }
}

/// The C spelling of one authored foreign declaration.
///
/// One function because two callers need the *same* text: `program.c` declares
/// the symbol with it, and the witness re-declares the symbol with it beside
/// the real header. If those two were built separately they could drift, and a
/// witness that agrees with a prototype nobody emitted checks nothing.
/// Which spelling of a type the caller can use.
///
/// The one thing the two consumers legitimately differ on. `program.c` defines
/// the function-pointer typedefs and should name them; the witness includes the
/// real headers instead of `program.h` and so has none of them in scope. Every
/// other part of the prototype -- order, arity, the `void` for an empty list --
/// is produced once for both, which is the point of sharing this function.
#[derive(Clone, Copy)]
pub(crate) enum Spelling {
    /// `__nts_fn_int_int`, defined in `program.h`.
    Typedef,
    /// `int (*)(int)`, which needs nothing defined anywhere.
    Expanded,
}

impl Spelling {
    fn of(self, ty: &nts_core::hir::native::Type) -> String {
        match self {
            Self::Typedef => ty.c_type().into_owned(),
            Self::Expanded => ty.c_type_expanded(),
        }
    }
}

/// Whatever a native binding named, for `program.c`.
///
/// `header::bindings` emits the same headers for `program.h` and *requires* the
/// macros there rather than defining them; here they are defined, because this
/// is a file whose first line we own -- the only place a feature-test macro can
/// still decide anything.
fn native_preamble(writer: &mut CodeWriter, origin: &Origin, program: &Emission<'_>) {
    if !native_memory::needs_headers(program) {
        return;
    }
    for define in &program.native_defines {
        match define.split_once('=') {
            Some((name, value)) => writer.line(origin, format!("#define {name} {value}")),
            None => writer.line(origin, format!("#define {define} 1")),
        }
    }
    header::include_headers(writer, origin, program);
    // Every name this file is about to define, released from whatever macro a
    // header just bound it to.
    //
    // A header's macros are the preprocessor's one global namespace, and a
    // TypeScript program is entitled to a `const EPOLL_CTL_ADD` -- which
    // <sys/epoll.h> defines as `1`, so the declaration came out as
    // `static int32_t 1 = ...`. That is this hazard's whole shape: not a
    // conflicting declaration, which C reports plainly, but a name replaced
    // before the compiler ever sees it.
    //
    // `#undef` of a name that is not a macro is defined to do nothing (C11
    // 6.10.3.5), so this is unconditional rather than conditional on knowing
    // which of them a header took -- knowing that needs the preprocessor, and
    // the answer would only be used to skip lines that already cost nothing.
    //
    // It does not touch a collision with a real *declaration*: a program
    // exporting `read` while binding <unistd.h>'s still has two incompatible
    // declarations of one symbol, which is a true conflict and is reported.
    for name in program
        .funcs
        .iter()
        .map(|f| program.function(&f.name))
        .chain(
            program
                .globals
                .iter()
                .enumerate()
                .map(|(at, _)| program.source_symbols.global(at)),
        )
    {
        writer.line(origin, format!("#undef {name}"));
    }
}

fn native_prototype(
    name: &str,
    target: &nts_core::hir::native::Function,
    spelling: Spelling,
) -> String {
    // A variable is declared as the variable it is, and read by name.
    if target.convention == nts_core::hir::native::Convention::Variable {
        return format!("extern {} {name};", spelling.of(&target.result));
    }
    format!(
        "{} {name}({});",
        spelling.of(&target.result),
        native_parameters(target, spelling)
    )
}

/// The C function type a binding declares, with no name: `int (const char *)`.
///
/// What the witness compares against the header's own declaration, through
/// `__typeof__`, rather than re-declaring the function. A function pointer
/// result is spelled through its typedef, so the type never needs a declarator
/// wrapped around it.
pub(super) fn native_function_type(
    target: &nts_core::hir::native::Function,
    spelling: Spelling,
) -> String {
    if target.convention == nts_core::hir::native::Convention::Variable {
        return spelling.of(&target.result);
    }
    format!(
        "{} ({})",
        spelling.of(&target.result),
        native_parameters(target, spelling)
    )
}

fn native_parameters(target: &nts_core::hir::native::Function, spelling: Spelling) -> String {
    let mut parameters: Vec<String> = target.parameters.iter().map(|ty| spelling.of(ty)).collect();
    // `...` and nothing else: the tail's element type is this binding's claim
    // about what it passes, and C's prototype has no place to record it. The
    // *call* carries it -- each argument is converted to that type before it
    // gets here -- which is where C looks anyway.
    //
    // `(...)` alone is not C11: a variadic prototype needs at least one named
    // parameter. A declaration with none is refused where it is read.
    if target.variadic.is_some() {
        parameters.push("...".to_owned());
    }
    if parameters.is_empty() {
        "void".to_owned()
    } else {
        parameters.join(", ")
    }
}

/// Whether this diagnostic means the emitted C is **not a program to build**.
///
/// Most of what this emitter reports is a *decline*: a type it has no layout
/// for, say, which the node profile produces 199 of and which still leaves a
/// program that tree builds and runs. Those behave like a lowering refusal --
/// something is missing, and what remains is consistent.
///
/// `NTS2004` names two definitions needing the same C identifier. Neither can
/// be silently merged or dropped, so the emitted program must not be built.
/// `NTS2007` is the foreign-declaration kind, and every case has the same shape: a
/// foreign symbol this program *calls* is not correctly declared. The call
/// stays in the body either way, so the emitted C either declares that symbol
/// wrongly or not at all. A conflicting pair of declarations is the worst of
/// them -- one prototype wins, and the other function calls through it.
///
/// Codes and not severity, because declines are errors too and these codes
/// identify the ones that make the output unusable. The first version checked
/// `any error at all` and turned sixteen node modules into regressed builds --
/// measured on `tests/programs/`, which was the wrong population: the modules are
/// built through `tooling/conformance/build.sh`, and every one of them reports
/// declines.
#[must_use]
pub fn leaves_the_program_inconsistent(diagnostic: &Diagnostic) -> bool {
    matches!(diagnostic.code.as_str(), "NTS2004" | "NTS2007")
}

/// The C data model this program was emitted for, asserted where the C
/// compiler can check it: the first line of every program that calls native
/// code. If the emitter and the compiler's target ever disagree about `long`,
/// the build fails here rather than truncating at run time.
/// The row's facts, asserted against the compiler that builds `program.c`:
/// a table that disagrees with the real C stops the build rather than
/// misreading a value -- a `char` of 200 read as -56, a `long` cut in half.
fn data_model_assertion(abi: NativeAbi) -> String {
    let (char_sign, signedness) = if abi.char_signed {
        ("(char)-1 < 0", "a signed")
    } else {
        ("(char)-1 > 0", "an unsigned")
    };
    let model = if abi.long_bits == 64 { "LP64" } else { "LLP64" };
    format!(
        "_Static_assert(sizeof(int) == 4 && sizeof(long) == {} && sizeof(size_t) == 8 && sizeof(ptrdiff_t) == 8 && {char_sign}, \"native calls require the {model} ABI with {signedness} char\");",
        abi.long_bits / 8
    )
}

fn external_prototypes(program: &Emission<'_>, abi: NativeAbi) -> Prototypes {
    let mut seen: rustc_hash::FxHashMap<&str, (&nts_core::hir::native::Function, String)> =
        rustc_hash::FxHashMap::default();
    let mut prototypes = Vec::new();
    let mut refusals = Vec::new();
    // Whether `native_preamble` includes the bindings' headers in this file. A
    // program naming no header-defined struct includes none, and then every
    // function it calls is declared here or nowhere.
    let headers_included = native_memory::needs_headers(program);
    for func in program.native_funcs() {
        for op in func
            .blocks
            .iter()
            .flat_map(|block| &block.ops)
            .map(|value| &func.values[value.0 as usize])
        {
            let OpKind::Call { callee, .. } = &op.kind else {
                continue;
            };
            let target = match callee {
                // A message has no symbol of its own to declare: its call is a
                // cast of `objc_msgSend`, which `objc::declarations` declares.
                Callee::Native(target) if target.send.is_some() => continue,
                // Nor does a COM method: its call is through the receiver's
                // table.
                Callee::Native(target) if target.vtable.is_some() => continue,
                Callee::Native(target) => target,
                Callee::External(name) if !runtime_declares(name) => {
                    refusals.push(Diagnostic::error(
                        "NTS2007",
                        format!("runtime call `{name}` has no declared C ABI"),
                        op.origin.location,
                    ));
                    continue;
                }
                _ => continue,
            };
            let name = program.native_name(target);
            if (runtime_declares(name) && target.convention == nts_core::hir::native::Convention::C)
                || program
                    .native_funcs()
                    .any(|f| program.function(&f.name) == name)
            {
                refusals.push(Diagnostic::error(
                    "NTS2007",
                    format!("foreign symbol `{name}` collides with a runtime or compiled function"),
                    op.origin.location,
                ));
                continue;
            }
            if !nts_codegen_common::symbols::is_native_c_identifier(name) {
                refusals.push(Diagnostic::error(
                    "NTS2007",
                    format!("foreign symbol `{name}` is not an available C identifier"),
                    op.origin.location,
                ));
                continue;
            }
            let prototype = native_prototype(name, target, Spelling::Typedef);
            match seen.get(name) {
                Some((existing_abi, existing)) if !existing_abi.same_abi(target) => {
                    refusals.push(Diagnostic::error("NTS2007",
                        format!("foreign symbol `{name}` has conflicting ABI declarations: `{existing}` and `{prototype}`"), op.origin.location));
                }
                Some(_) => {}
                None => {
                    seen.insert(name, (target, prototype.clone()));
                    // **Called through the header's declaration** when the
                    // witness compares that declaration with the binding: the
                    // header is included above, and a second, attribute-less
                    // declaration here would be the one the calls use. On
                    // Windows that demoted every Win32 call from
                    // `call *__imp_F` to a jump through an import thunk, and
                    // warned `-Winconsistent-dllimport` eleven times.
                    //
                    // **Both conditions, and the first was missed once.** A
                    // function the witness does not check keeps its prototype,
                    // so a wrong header is still a compile error rather than a
                    // call C converts silently. And a header this file does
                    // not include declares nothing here: `windows-hello` binds
                    // one function and no struct, so `program.c` included no
                    // header, and without its prototype `report` was an
                    // undeclared function.
                    if !(headers_included && native_memory::witnessed_against_a_header(target)) {
                        prototypes.push(prototype);
                    }
                }
            }
        }
    }
    // The other ABI refusals: a constant too wide for the slot C reads.
    refusals.extend(nts_codegen_common::abi::unrepresentable_constants(
        program, abi,
    ));
    refusals.extend(nts_codegen_common::abi::unavailable_scalars(program, abi));
    prototypes.sort();
    if !seen.is_empty() {
        prototypes.insert(0, data_model_assertion(abi));
    }
    if refusals.is_empty() {
        Ok(prototypes)
    } else {
        Err((prototypes, refusals))
    }
}

/// The union of the directions surviving bodies recorded as their calls
/// were written. Bodies emission dropped -- refused, and callers dropped
/// with them -- are gone before this runs, so their recorded needs go with
/// them.
fn recorded_unicode_needs(bodies: &[(String, CodeWriter, &Func, BodyUses)]) -> UnicodeNeeds {
    bodies
        .iter()
        .fold(UnicodeNeeds::NONE, |needs, (_, _, _, uses)| {
            needs.union(uses.unicode)
        })
}

fn runtime_declares(name: &str) -> bool {
    // All headers supplied with generated C participate in collision checks.
    // They already declare compiler runtime calls; authored native declarations
    // cannot redefine those symbols. The former call-site prototype inference
    // emitted a second nts_str_to_lower_case declaration without const, which
    // disagreed as soon as the Unicode header was included. Native prototypes
    // now come from authored ABI types, never specialized argument types.
    [
        RUNTIME_HEADER,
        UNICODE_HEADER,
        ZMIJ_HEADER,
        FFC_HEADER,
        STRING_VIEW_HEADER,
    ]
    .iter()
    .any(|header| declares_the_name(header, name))
}

/// Whether a header declares exactly this name, on a word boundary, as a
/// function.
///
/// Three conditions and each one is load-bearing.
///
/// **A word boundary**, because substring alone answers yes for `nts_str_at`
/// inside `nts_str_at_into`, which is a different helper with a different
/// signature.
///
/// **Followed by `(`**, because a header is mostly prose and a name that
/// appears in a comment is not a declaration.
///
/// **Prefixed `nts_`**, because these headers are searched for names taken from
/// the *program*, and a program may name anything. `declare function f(...)` in
/// TypeScript is an ambient function called `f`, and a bare `f` occurs in any
/// large C file -- so the search concluded a header had declared it, emitted no
/// prototype, and produced `call to undeclared function 'f'`. The corpus found
/// that within an hour of the search widening from one header to three; on one
/// header it had been latent for as long as this existed.
fn declares_the_name(header: &str, name: &str) -> bool {
    if !name.starts_with("nts_") {
        return false;
    }
    header.match_indices(name).any(|(at, _)| {
        let before = header[..at].chars().next_back();
        let rest = &header[at + name.len()..];
        let boundary = |c: Option<char>| !c.is_some_and(|c| c.is_alphanumeric() || c == '_');
        boundary(before) && rest.trim_start().starts_with('(')
    })
}

/// The C name of a string literal's static data.
fn literal_name(literals: &Literals, text: &JsText) -> String {
    format!("__nts_str_{}", literals.string(text))
}

/// Whether a runtime helper takes a managed reference of any class here.
///
/// The header spells that `NtsHeader *`, which C will not accept a
/// `NtsObj_Error *` for without being told -- and every managed object in a
/// program is one of those. A *string* is a `NtsHeader` by typedef, so a
/// `Promise<string>` worked and a `Promise<SomeClass>` did not, which is the
/// kind of gap that shows up as one payload type failing and the rest passing.
/// Whether a value crosses to a hand-written binding as its header pointer.
///
/// A binding is C somebody wrote, in a file that cannot include the generated
/// header: `NtsObj_Closure14` is a name this compilation invented and the next
/// one will invent a different one. So a class instance and a closure cross as
/// `NtsHeader *`, which every managed object begins with, and the binding casts
/// back if it needs to.
///
/// This is why `nts_node.h` declares `void nts_node_enqueue_microtask(NtsHeader
/// *callback)` and why its comment says naming the parameter otherwise "is what
/// produced the incompatible-pointer clang error in three modules". The header
/// was right and the emitter was generating a prototype from the *call's*
/// argument types, so the two disagreed and neither could be changed to match
/// the other: the binding cannot name the struct and the call cannot know the
/// binding.
///
/// A string, an array, a map and a view are **not** here. Their C types are the
/// runtime's own -- `NtsString *`, `NtsArray *` -- so a binding can name them,
/// and `runtime/node`'s bindings do.
/// Every function this translation unit will define, and the refusals that took
/// the rest.
///
/// Split from [`emit`] for the length limit, and it is the natural seam: above
/// it is what the file needs before any function can be written, below it is
/// what the file does with the functions it got.
fn emit_bodies<'a>(
    program: &'a Emission<'a>,
    abi: NativeAbi,
    (cycles, typed): (&nts_core::hir::Cycles, &TypedReleases),
    (literals, enters): (&Literals, bool),
    diagnostics: &mut Vec<Diagnostic>,
    refused: &mut Vec<String>,
) -> Vec<(String, CodeWriter, &'a Func, BodyUses)> {
    let mut bodies = Vec::new();
    let templates = nts_core::hir::templates::present(program);
    let layouts = nts_core::hir::fields::LayoutIndex::build(program);
    for func in program.native_funcs() {
        // An `abstract` method is a signature and no body. It is in `funcs` so
        // that a call through the slot can take its function-pointer type from
        // it; nothing calls it and no vtable names it, because an abstract
        // class is never instantiated. Emitting the stub gave clang an
        // `unused function 'Shape__area'` under `-Werror`, which only the
        // benchmark build turns on -- so `tests/programs/abstract-methods` passed and
        // `benchmarks/cases/upcast` did not.
        if func.abstract_declaration {
            continue;
        }
        let mut body = CodeWriter::new();
        let body_literals = literals.for_body(&func.name);
        let context = Context {
            program,
            layouts: &layouts,
            cycles,
            typed,
            abi,
            literals: &body_literals,
            templates,
            enters,
            read: values_read(func),
            uses: RefCell::default(),
        };
        match emit_func(&mut body, func, &context) {
            Ok(signature) => bodies.push((signature, body, func, context.uses.into_inner())),
            Err(diagnostic) => {
                diagnostics.push(diagnostic);
                refused.push(func.name.clone());
            }
        }
    }

    bodies
}

/// Every parameter the runtime declares as `NtsHeader *`, by helper and
/// position.
///
/// The runtime stores one reference slot for every payload, so a helper that
/// takes *any* managed value names the base header and the caller supplies the
/// class. Our value has the class -- `NtsArray *`, `NtsObj_Foo *` -- and C
/// rejects the narrowing on the way in, so the cast is written here.
///
/// This was a hand-kept list of the four positions someone had hit, and it went
/// stale three times: `nts_promise_fulfill_tagged` is the same helper as
/// `nts_promise_fulfill_reference` with a tag, one line below it in the header,
/// and an `async` function returning an array is the most ordinary program that
/// reaches it. So it is no longer kept by hand. The header is the authority,
/// every position it declares is here, and `the_erasures_still_match_the_header`
/// reads it back out of clang.
///
/// Listing a position the emitter never reaches costs nothing: a cast to
/// `NtsHeader *` on a value that is already one is a cast to its own type.
// nts_access_key_description and nts_table_membership take NtsValue, so they
// need no erased-class row.
const ERASES_CLASS: &[(&str, usize)] = &[
    ("nts_array_to_string", 0),
    ("nts_bound_function_to_string", 0),
    ("nts_callback_task", 0),
    ("nts_closure_lend", 0),
    ("nts_closure_lend_once", 0),
    ("nts_concat_into", 0),
    ("nts_enqueue_job", 0),
    ("nts_environment_install_platform", 0),
    ("nts_function_to_string", 0),
    ("nts_node_timer_arm", 0),
    ("nts_number_to_string_into", 0),
    ("nts_object_reclaim", 0),
    ("nts_object_to_string", 0),
    ("nts_presence_clear", 0),
    ("nts_presence_clear_fn", 0),
    ("nts_presence_has", 0),
    ("nts_presence_has_fn", 0),
    ("nts_presence_init", 0),
    ("nts_presence_init_fn", 0),
    ("nts_presence_set", 0),
    ("nts_presence_set_fn", 0),
    ("nts_promise_fulfill_reference", 1),
    ("nts_promise_fulfill_tagged", 1),
    ("nts_promise_reject", 1),
    ("nts_region_detach", 0),
    ("nts_region_end_call", 0),
    ("nts_region_hold", 0),
    ("nts_region_keep", 0),
    ("nts_region_keep", 1),
    ("nts_release", 0),
    ("nts_release_foreign", 0),
    ("nts_release_inline_string", 0),
    ("nts_retain", 0),
    ("nts_set_timeout", 0),
    ("nts_str_at_into", 0),
    ("nts_str_char_at_into", 0),
    ("nts_str_slice_into", 0),
    ("nts_str_substring_general", 0),
    ("nts_str_substring_into", 0),
    ("nts_str_substring_into_fn", 0),
    ("nts_string_from_char_code_into", 0),
    ("nts_string_from_code_point_into", 0),
    ("nts_tag_of_reference", 0),
    ("nts_value_eq_reference", 1),
    ("nts_value_of_reference", 0),
    ("nts_view_to_string", 0),
];

fn erases_class(callee: &Callee, at: usize) -> bool {
    matches!(callee, Callee::External(name) if ERASES_CLASS.binary_search(&(name.as_str(), at)).is_ok())
}

/// Whether a runtime helper *returns* a managed reference of any class.
///
/// The mirror of [`erases_class`], and it needs the same treatment for the
/// same reason: the runtime stores one reference slot for every payload, so it
/// hands back `NtsHeader *` and the caller supplies the class. The caller can,
/// because the payload's representation is in the type -- that is what
/// `ManagedType::Promise` carries it for.
///
/// A string and an object both went unnoticed here, because assigning to a
/// `NtsString *` from a `NtsHeader *` is the typedef and C allows it. An array
/// payload is the first one C objects to, which is a warning about how narrow
/// the accident of a passing test can be.
fn erases_result(callee: &Callee) -> bool {
    matches!(callee, Callee::External(name) if matches!(name.as_str(), "nts_promise_reference" | "nts_environment_platform" | "nts_region_detach"))
}

fn callee_name(callee: &Callee) -> &str {
    match callee {
        Callee::Direct(target)
        | Callee::External(target)
        | Callee::Virtual {
            declared: target, ..
        } => target.as_str(),
        Callee::Native(target) => &target.name,
        Callee::Closure { .. } => "",
    }
}

/// The function a dispatch through `slot` reaches on `receiver`.
///
/// An interface field's selector falls back to its family's default where the
/// receiver's class has no row: see `nts_family_row`.
fn dispatched_entry(
    context: &Context<'_>,
    slot: u32,
    receiver: &str,
    origin: &Origin,
) -> Result<String, Diagnostic> {
    let program = context.program;
    let default = program.interface_access.default_for(slot);
    let column = native_column(program, slot, origin)?;
    Ok(default.map_or_else(
        || format!("{receiver}->header.descriptor->methods[{column}]"),
        |default| {
            format!(
                "nts_family_row({receiver}->header.descriptor, {column}u, (void *){})",
                program.dispatch_abi.reference(
                    program,
                    default,
                    &mut context.uses.borrow_mut().dispatch,
                )
            )
        },
    ))
}

/// A call: static, external, or through the receiver's dispatch table.
fn call_text(
    func: &Func,
    name: &str,
    value: ValueId,
    callee: &Callee,
    args: &[ValueId],
    context: &Context<'_>,
    origin: &Origin,
) -> Result<String, Diagnostic> {
    // A virtual call names the implementation the receiver's *static* type would
    // reach. That is not the one that runs -- the table decides that -- but it
    // gives the call its logical signature; the shared entry plan appends
    // any unused physical tail that this selector requires.
    //
    // A *closure* call has no such declaration -- every closure of a type has
    // its own implementation -- so its signature comes from the call site
    // instead, which knows the argument types and the result type exactly.
    let target = callee_name(callee);

    // A derived object passed where a base is expected. The layout is base
    // first, so the two agree on every field the base has and the cast is a
    // no-op -- but C will not take one pointer for the other without being told,
    // and `super(...)` does exactly this.
    //
    // Only an *up*cast is reachable here: TypeScript checked assignability
    // before any of this ran, so an argument that is not the parameter's type is
    // a subtype of it.
    let declared = context.program.declaration(callee);
    let arguments = abi_arguments(func, callee, args, context, origin, declared)?;
    let call_name = match callee {
        Callee::Direct(target) => context.program.function(target),
        Callee::External(name) if name == "nts_check_or_grow_fn" => "nts_check_or_grow".to_owned(),
        Callee::External(name) if name == "nts_slot_or_grow_fn" => "nts_slot_or_grow".to_owned(),
        _ => target.to_owned(),
    };

    // The class a runtime or native helper hands its result back without:
    // a conversion of the *value*, so it belongs to the assignment below and
    // not to the call, which a discarded result still makes.
    let mut handed_back = None;
    let call = if let Callee::Closure { slot } = callee {
        let signature = closure_signature(func, value, args, context.program, origin)?;
        let slot = native_column(context.program, *slot, origin)?;
        let receiver = args
            .first()
            .map_or_else(|| "0".to_owned(), |value| value_name(*value));
        format!(
            "(({signature}){receiver}->header.descriptor->methods[{slot}])({})",
            arguments.join(", ")
        )
    } else if let Callee::Virtual { slot, .. } = callee {
        // The table stores untyped pointers, so the call spells the signature it
        // is making. `args[0]` is the receiver, and its descriptor is where the
        // table lives -- one load and one indirect call, which is what dispatch
        // costs when the compiler knows the whole hierarchy.
        let signature = virtual_signature(context.program, target, origin)?;
        let receiver = args
            .first()
            .map_or_else(|| "0".to_owned(), |value| value_name(*value));
        let entry = dispatched_entry(context, *slot, &receiver, origin)?;
        format!("(({signature}){entry})({})", arguments.join(", "))
    } else if let Callee::Native(native) = callee {
        let (call, managed) = native_call_expression(
            native,
            &arguments,
            context.program,
            &func.values[value.0 as usize].ty,
            origin,
        )?;
        handed_back = managed;
        call
    } else if matches!(callee, Callee::External(_))
        && matches!(
            func.values[value.0 as usize].kind,
            OpKind::Call { frame: Some(_), .. }
        )
    {
        // The `_into` form of the same helper, handed the storage declared
        // above. The frame is where the result lives; everything else about the
        // call is unchanged, which is the point of doing it this way rather than
        // with a second operation.
        format!(
            "{}_into(&{name}_frame.header, {})",
            call_name,
            arguments.join(", ")
        )
    } else if erases_result(callee) {
        // The runtime header returns a header pointer; the expression carries
        // the concrete managed type supplied by lowering.
        handed_back = Some(c_type_of(
            context.program,
            &func.values[value.0 as usize].ty,
            origin,
        )?);
        format!("{}({})", call_name, arguments.join(", "))
    } else {
        format!("{}({})", call_name, arguments.join(", "))
    };

    // A table entry is typed with the declared class's header; the value is
    // the static type's object.
    let wanted = &func.values[value.0 as usize].ty;
    let dispatched = if matches!(callee, Callee::Closure { .. } | Callee::Virtual { .. })
        && matches!(wanted, HirType::Managed(ManagedType::Object(_)))
    {
        Some(c_type_of(context.program, wanted, origin)?)
    } else {
        None
    };
    let cast = call_result_cast(declared, wanted, context, origin)?;

    // The recording this type exists for, at the one place a named call is
    // actually spelled: every later step just writes the returned text.
    // Recorded only once the call is known writable (the cast above is the
    // last thing that can refuse), and only for an external callee -- a
    // program function that happens to share a helper's name is spelled
    // through its own mangled C name, not the helper's.
    context.record_unicode_call(callee);

    // Every conversion above is of the result, so each is spelled only where
    // the result is assigned. A discarded result is a bare call statement:
    // converting a value nobody reads is an expression whose result is unused.
    // Nothing is owed for it here: a result that must be given back has its
    // release, which reads it, so it is assigned.
    Ok(if context.read.contains(&value) {
        let call = match handed_back {
            Some(ty) => format!("({ty}){call}"),
            None => call,
        };
        let call = match dispatched {
            Some(ty) => format!("({ty})({call})"),
            None => call,
        };
        match cast {
            Some(ty) => format!("{name} = ({ty}){call};"),
            None => format!("{name} = {call};"),
        }
    } else {
        // The call still happens; only its result is unwanted.
        format!("{call};")
    })
}

fn abi_arguments(
    func: &Func,
    callee: &Callee,
    args: &[ValueId],
    context: &Context<'_>,
    origin: &Origin,
    declared: Option<&Func>,
) -> Result<Vec<String>, Diagnostic> {
    let mut arguments = call_arguments(func, callee, args, context, origin, declared);
    if matches!(callee, Callee::Closure { .. } | Callee::Virtual { .. }) {
        for (at, argument) in args.iter().enumerate() {
            let ty = &func.value(*argument).ty;
            if at == 0 || matches!(ty, HirType::Managed(ManagedType::Object(_))) {
                arguments[at] = format!("(NtsHeader *){}", value_name(*argument));
            }
        }
    } else if let Some(declared) = declared {
        context.program.direct_arguments(declared, &mut arguments)?;
    }
    if matches!(callee, Callee::Virtual { .. })
        && let Some(declared) = declared
    {
        context.program.pad_arguments(declared, &mut arguments)?;
    }
    if let Some(at) = dispatch_abi::slot_argument(callee)
        && let Some(value) = args.get(at)
        && let OpKind::DispatchSlot(selector) = func.value(*value).kind
    {
        let column = context
            .program
            .dispatch_abi
            .callbacks
            .column(selector)
            .ok_or_else(|| {
                Diagnostic::error(
                    "NTS2006",
                    "a runtime callback has no compatible C ABI column",
                    origin.location,
                )
            })?;
        arguments[at] = format!("{column}u");
    }
    Ok(arguments)
}

fn call_arguments(
    func: &Func,
    callee: &Callee,
    args: &[ValueId],
    context: &Context<'_>,
    origin: &Origin,
    declared: Option<&Func>,
) -> Vec<String> {
    args.iter()
        .enumerate()
        .map(|(at, argument)| {
            if let Callee::Native(native) = callee
                && let Some(nts_core::hir::native::Type::Managed(_)) = native.parameters.get(at)
            {
                return format!(
                    "({}){}",
                    native.parameters[at].c_type(),
                    value_name(*argument)
                );
            }
            // A runtime helper that takes a managed reference of *any* class
            // is declared in the header as `NtsHeader *`, and the emitter has
            // no signature for it -- `declared` only covers functions the
            // program itself defines. A string is already an `NtsHeader`, so
            // this went unnoticed until an object payload reached one.
            if erases_class(callee, at) {
                return format!("(NtsHeader *){}", value_name(*argument));
            }
            let wanted = declared.and_then(|func| func.params.get(at)).map(|p| &p.ty);
            let actual = &func.values[argument.0 as usize].ty;
            match wanted {
                Some(wanted)
                    if wanted != actual
                        && wanted.is_managed()
                        && !context.same_object_type(wanted, actual) =>
                {
                    match c_type_of(context.program, wanted, origin) {
                        Ok(ty) => format!("({ty}){}", value_name(*argument)),
                        Err(_) => value_name(*argument),
                    }
                }
                _ => value_name(*argument),
            }
        })
        .collect()
}

/// A result used at a different C object type than the callee declares.
///
/// `bump(): this` on a base class returns the base pointer, and a subclass
/// caller's `this` needs its own pointer spelling. Exact layout aliases need
/// none. Scalar conversions belong to specialization.
fn call_result_cast(
    declared: Option<&Func>,
    wanted: &HirType,
    context: &Context<'_>,
    origin: &Origin,
) -> Result<Option<String>, Diagnostic> {
    declared
        .filter(|declared| {
            declared.return_type != *wanted
                && wanted.is_managed()
                && !context.same_object_type(&declared.return_type, wanted)
        })
        .map(|_| c_type_of(context.program, wanted, origin))
        .transpose()
}

/// A native call, and the managed class its result converts to where it is
/// read: the caller spells that conversion only on an assignment.
fn native_call_expression(
    target: &nts_core::hir::native::Function,
    arguments: &[String],
    program: &Emission<'_>,
    result: &HirType,
    origin: &Origin,
) -> Result<(String, Option<String>), Diagnostic> {
    // A record crosses by value: each one read from the storage its argument
    // points at, and a record result assigned through the destination.
    let (arguments, destination) = by_value_arguments(target, arguments);
    let arguments = arguments.as_slice();
    // A send is refused a managed ABI where it is read, so the conversion
    // below is the whole of it.
    let mut managed = None;
    let call = if target.convention == nts_core::hir::native::Convention::Variable {
        // A constant: the variable itself, read where the value is used.
        program.native_name(target).to_owned()
    } else if let Some(send) = &target.send {
        objc::send_expression(target, send, arguments)
    } else if let Some(vtable) = &target.vtable {
        com::vtable_expression(target, vtable, arguments)
    } else {
        if matches!(target.result, nts_core::hir::native::Type::Managed(_)) {
            managed = Some(c_type_of(program, result, origin)?);
        }
        format!("{}({})", program.native_name(target), arguments.join(", "))
    };
    // A record result (the destination) and a managed one are exclusive.
    let call = match destination {
        Some(destination) => format!("*{destination} = {call}"),
        None => call,
    };
    Ok((call, managed))
}

/// The C arguments of a call through which records cross by value: `*vN` for
/// each record argument, and the destination -- the last HIR argument of a
/// call returning one -- taken off to be assigned through.
fn by_value_arguments(
    target: &nts_core::hir::native::Function,
    arguments: &[String],
) -> (Vec<String>, Option<String>) {
    use nts_core::hir::native::Type;
    let mut arguments: Vec<String> = arguments
        .iter()
        .enumerate()
        .map(|(at, argument)| match target.parameters.get(at) {
            Some(Type::Record(_)) => format!("*{argument}"),
            _ => argument.clone(),
        })
        .collect();
    let destination = target.destination().and_then(|_| arguments.pop());
    (arguments, destination)
}

/// Which layouts some `ObjectNew` in the program actually creates.
///
/// Layouts a *published class* is constructed through, which this program may
/// never construct itself.
///
/// `string_decoder` exports `StringDecoder` and writes no `new StringDecoder`
/// anywhere: every construction is one the host performs through the addon. So
/// the whole-program scan below correctly finds nothing, and the descriptor the
/// wrapper needs in order to allocate does not exist.
///
/// The descriptor stays `static` -- `program.c` keeping its own is the rule
/// that refuses object *parameters* at the boundary, and it is a good rule.
/// What is added is one narrow, deliberate hole per published class: a factory
/// that allocates and returns the header, so the wrapper can construct without
/// being handed a layout it could then misread.
/// The operations a function's blocks hold, which are the ones its body
/// emits. The value arena also keeps every operation a fold, `dce` or
/// `scalarize` took out of the blocks -- a `ValueId` is an index, so nothing
/// renumbers -- and a declaration only such an operation named is one no
/// emitted line reads.
fn placed(func: &Func) -> impl Iterator<Item = &nts_core::hir::Op> {
    func.blocks
        .iter()
        .flat_map(|block| block.ops.iter())
        .map(|id| func.value(*id))
}

/// What the bodies this translation unit keeps name, read from the
/// operations they place, after the backend's refusals and orphan pruning
/// have decided which bodies those are.
///
/// Every declaration a body can name is emitted from this, so a declaration
/// exists exactly when emitted code names it: a descriptor nothing allocates
/// or tests is a `static const` nothing reads, and an error under `-Werror`.
struct Demand {
    /// Every class an operation of a kept body makes or tests
    /// ([`nts_core::hir::described_classes`]), and every class a host
    /// constructs through its published factory.
    classes: FxHashSet<nts_core::hir::ClassId>,
    /// The types a kept body allocates or tests by their descriptor
    /// ([`nts_core::hir::identity_uses`]): what keeps a shape's own.
    identities: FxHashSet<nts_core::hir::ClassId>,
    /// The layouts that have descriptors ([`layouts_needing_descriptors`]).
    layouts: FxHashSet<usize>,
}

impl Demand {
    fn of(program: &Emission<'_>, bodies: &[(String, CodeWriter, &Func, BodyUses)]) -> Self {
        let mut classes: FxHashSet<nts_core::hir::ClassId> = construction_entries(program)
            .iter()
            .map(|entry| entry.class.receiver)
            .collect();
        let mut identities = FxHashSet::default();
        for (_, _, func, _) in bodies {
            for op in placed(func) {
                classes.extend(nts_core::hir::described_classes(op));
                identities.extend(nts_core::hir::identity_uses(op));
            }
        }
        let layouts = layouts_needing_descriptors(program, &classes);
        Self {
            classes,
            identities,
            layouts,
        }
    }

    /// Whether emitted code names this class's own descriptor: something
    /// makes, tests or constructs an instance of it.
    fn names(&self, class: &nts_core::hir::ClassIdentity) -> bool {
        class.types.iter().any(|ty| self.classes.contains(ty))
    }

    /// Every descriptor this translation unit defines for the layout at
    /// `at`, with the class each describes (`None` for the shape's own): the
    /// one list `emit_layout_descriptors` writes and a typed release compares
    /// against, so neither names a constant the other does not.
    ///
    /// None for a layout without descriptors, whatever a body this unit does
    /// not emit made: a refused body's allocation is no instance. The shape
    /// has one only while a kept body uses its identity; a named class alone
    /// on it does not keep an unread static alive. Each class its own, only
    /// while emitted code names it; the suffix is still chosen among every
    /// class sharing the shape, so a name does not depend on which of them
    /// this program happens to make.
    fn descriptors<'e>(
        &self,
        program: &'e Emission<'_>,
        at: usize,
        layout: &nts_core::hir::Layout,
    ) -> Vec<(String, Option<&'e nts_core::hir::ClassIdentity>)> {
        if !self.layouts.contains(&at) {
            return Vec::new();
        }
        let shape = object_type_name(layout);
        let sharing = program.distinct_identities(layout);
        let mut found = Vec::new();
        if program.uses_layout_identity_among(layout, &self.identities) {
            found.push((format!("__nts_desc_{shape}"), None));
        }
        for class in sharing.iter().filter(|class| self.names(class)) {
            found.push((
                format!("__nts_desc_{shape}__{}", identity_suffix(&sharing, class)),
                Some(*class),
            ));
        }
        found
    }
}

fn published_class_layouts(program: &Emission<'_>) -> rustc_hash::FxHashSet<usize> {
    construction_entries(program)
        .iter()
        .map(|entry| entry.layout)
        .collect()
}

/// Layouts allocated, published for construction, or named by a descriptor test.
/// A closed field chain tests every arm even when this program allocates none
/// of that arm's type, just as `instanceof` names unallocated classes.
///
/// An `instanceof` names one descriptor per class in its closed set, and that
/// set is every class extending the one written -- so a class this program
/// declares, tests against, and never constructs still needs its descriptor
/// to exist. It did not, once: `instance_of` emitted `&nts_desc_X` for any
/// class with a *layout* while this admitted only classes something
/// *allocates*, so a module declaring twenty error subclasses whose
/// constructors were refused produced C that referenced twenty descriptors and
/// defined none. Defined rather than dropped from the test: resting a
/// correctness property on this being complete is a worse trade than a
/// descriptor per tested class.
///
/// A static closure instance is not allocated, but it *is* an object: it
/// carries a header, and a header needs a descriptor to point at. Reference
/// counting reads that descriptor before it reads `NTS_IMMORTAL` and stops.
///
/// The list is core's (`hir::described_classes`), because reachability keeps
/// a class's printer by the same answer: the descriptor is the only thing that
/// names it. Read from the kept bodies' placed operations ([`Demand`]): a
/// descriptor only a removed `object.new` named is a `static const` nothing
/// reads -- an error under `-Werror`, the first time a pass removed the last
/// allocation of a class (`benchmarks/cases/user-iterable`'s `Steps`).
fn layouts_needing_descriptors(
    program: &Emission<'_>,
    classes: &FxHashSet<nts_core::hir::ClassId>,
) -> rustc_hash::FxHashSet<usize> {
    let mut found: rustc_hash::FxHashSet<usize> = published_class_layouts(program);
    for class in classes {
        if let Some(at) = program
            .layouts
            .iter()
            .position(|layout| layout.types.contains(class))
        {
            found.insert(at);
        }
    }
    found
}

/// `a === b` on two strings, which compares by value.
///
/// `"a" + "b" === "ab"` is true in JavaScript, and those are two different
/// allocations -- so pointer equality is the wrong answer rather than an
/// approximation of it.
fn string_comparison(
    func: &Func,
    name: &str,
    bin: BinOp,
    lhs: ValueId,
    rhs: ValueId,
    inline_operands: u32,
) -> Option<String> {
    if !matches!(
        func.values[lhs.0 as usize].ty,
        HirType::Managed(ManagedType::String)
    ) {
        return None;
    }
    // `===` stops at the first difference and never has to order anything, so
    // it stays its own call.
    let compare = |helper: &str| {
        let lhs = value_name(lhs);
        let rhs = value_name(rhs);
        if inline_operands == 0 {
            format!("{helper}({lhs}, {rhs})")
        } else {
            format!("{helper}_storage({lhs}, {rhs}, {inline_operands}u)")
        }
    };
    if matches!(bin, BinOp::Eq | BinOp::Ne) {
        let negate = if matches!(bin, BinOp::Ne) { "!" } else { "" };
        return Some(format!("{name} = {negate}{};", compare("nts_string_eq")));
    }
    // The four relational operators are one code-unit comparison against zero.
    //
    // This half of the rule was missing. `===` went through `nts_string_eq`
    // and `<` fell through to the C operator, which compared the two
    // *addresses* -- so `"a" < "b"` answered whatever the allocator had done
    // that run, and `("a" + "b") <= "ab"` was false for two strings the
    // language calls equal. The same shape as the `icmp eq` on pointers in
    // record 0044: one half written, the other never.
    let operator = match bin {
        BinOp::Lt => "<",
        BinOp::Le => "<=",
        BinOp::Gt => ">",
        BinOp::Ge => ">=",
        _ => return None,
    };
    Some(format!(
        "{name} = {} {operator} 0;",
        compare("nts_string_cmp")
    ))
}

/// `===` and `!==` where one side is an erased value.
///
/// A tag has to be tested before a payload can be read, so this is a call
/// rather than a C operator. Reached by `x === 5` on a `number | undefined`,
/// which is what a `Map#get` produces -- and which emitted `(double)v` on a
/// sixteen-byte struct before this existed: uncompilable C from a function the
/// lowering reported as complete.
///
/// Deliberately not the table's key comparison. That one is `SameValueZero`, so
/// it answers true for `NaN` against `NaN`, and `===` answers false.
fn erased_comparison(
    func: &Func,
    name: &str,
    bin: BinOp,
    lhs: ValueId,
    rhs: ValueId,
) -> Option<String> {
    if !matches!(bin, BinOp::Eq | BinOp::Ne) {
        return None;
    }
    let left = &func.values[lhs.0 as usize].ty;
    let right = &func.values[rhs.0 as usize].ty;
    let negate = if matches!(bin, BinOp::Ne) { "!" } else { "" };
    if left == &HirType::Erased && right == &HirType::Erased {
        return Some(format!(
            "{name} = {negate}nts_value_strict_eq({}, {});",
            value_name(lhs),
            value_name(rhs)
        ));
    }
    // One of each, in either order: equality is symmetric, so the erased side
    // becomes the receiver whichever side it was written on.
    let (value, against, other) = match (left, right) {
        (HirType::Erased, _) => (lhs, rhs, right),
        (_, HirType::Erased) => (rhs, lhs, left),
        _ => return None,
    };
    let helper = match other {
        HirType::Float { .. } | HirType::Int { .. } => "nts_value_eq_number",
        HirType::Bool => "nts_value_eq_boolean",
        HirType::Managed(ManagedType::String) => "nts_value_eq_string",
        // Every other managed value is a pointer and compares by identity,
        // which is what `===` means for one.
        HirType::Managed(_) => "nts_value_eq_reference",
        // A counted handle, by its family's tag and its address: identity,
        // with the family deciding what "the same object" can mean.
        HirType::NativePointer(_) => {
            let (tag, _) = erased_tag(other)?;
            return Some(format!(
                "{name} = {negate}nts_value_eq_handle({}, (const void *){}, {tag});",
                value_name(value),
                value_name(against)
            ));
        }
        // `void` and `never` have no value to compare, and a comparison
        // against the absent reference was answered before this ran.
        _ => return None,
    };
    // Through `const NtsHeader *`, which is what the reference helper takes.
    // Every managed pointer is a header first -- that is what makes identity
    // comparable at all -- but C does not know it, and an object whose layout
    // is a *class* reaches here as `NtsObj_Point *`. It had never been an error
    // because the only managed values compared this way were strings, arrays
    // and maps, whose C types are the runtime's own; a class used as a value
    // gave the first `NtsObj_*` and five `-Wincompatible-pointer-types`.
    let cast = if helper == "nts_value_eq_reference" {
        "(const NtsHeader *)"
    } else {
        ""
    };
    Some(format!(
        "{name} = {negate}{helper}({}, {cast}{});",
        value_name(value),
        value_name(against)
    ))
}

/// `a === b` between two references whose classes differ, as one address
/// against another.
///
/// `===` on two references is identity, and identity does not care which class
/// either side was declared as: base-first layout puts a derived object and its
/// base at the same address, which is what makes the question answerable at
/// all. C does care -- the two pointers have different struct types -- so both
/// sides are spelled as the header they both begin with.
///
/// Found as `candidate === entry` in a linear scan over `interface MemoryEntry
/// extends HttpCacheEntry`, which is the plainest way anyone writes that loop.
/// It had been reaching the numeric fallback and emitting `(double)v3` on a
/// pointer; the middle end no longer offers a width for it, and this is the
/// other half.
///
/// Ordinary string comparisons go through the value comparison first.
/// `null_comparison` also uses this for differently typed pointers.
fn reference_comparison(
    func: &Func,
    name: &str,
    bin: BinOp,
    lhs: ValueId,
    rhs: ValueId,
) -> Option<String> {
    let left = &func.values[lhs.0 as usize].ty;
    let right = &func.values[rhs.0 as usize].ty;
    if !matches!(bin, BinOp::Eq | BinOp::Ne) {
        return None;
    }
    // Same type on both sides is already valid C, and saying so plainly reads
    // better than two casts that change nothing.
    if left == right {
        return None;
    }
    // A host's handles are native pointers to its own structs: a `Node` and an
    // `Element` are `struct NtsDomNode *` and `struct NtsDomElement *`, and `==`
    // between distinct struct pointer types is a constraint violation (C11
    // 6.5.9p2) that clang only warns about. The addresses are the identity, as
    // LLVM's `ptr` comparison already says.
    let common = match (left, right) {
        _ if left.is_managed() && right.is_managed() => "const NtsHeader *",
        (HirType::NativePointer(_), HirType::NativePointer(_)) => "const void *",
        _ => return None,
    };
    let operator = if matches!(bin, BinOp::Ne) { "!=" } else { "==" };
    Some(format!(
        "{name} = ({common}){} {operator} ({common}){};",
        value_name(lhs),
        value_name(rhs)
    ))
}

/// A string-building operation's refusal test (`hir::string_limit`), which
/// asks its answer's length rather than its address. The refused string is
/// the one string longer than the limit, so the two answers agree, and the
/// length is in the header the operation wrote. Comparing with the refused
/// string's address kept that address in a register across the whole run
/// (`str-concat-pair`).
fn refusal_test(func: &Func, op: &nts_core::hir::Op, name: &str) -> Option<String> {
    let built = nts_core::hir::string_limit::refused(func, op)?;
    Some(format!(
        "{name} = {}->length > NTS_STRING_LIMIT;",
        value_name(built)
    ))
}

/// `x === null` and `x !== null`, as a comparison of addresses, and a
/// refusal test, which is not one ([`refusal_test`]).
fn null_comparison(
    func: &Func,
    op: &nts_core::hir::Op,
    name: &str,
    (bin, lhs, rhs): (BinOp, ValueId, ValueId),
) -> Option<String> {
    if let Some(text) = refusal_test(func, op, name) {
        return Some(text);
    }
    // The refused string is an address too: the runtime's one immortal string
    // (`nts_string_refused`), which no string the program built can be.
    let absent = |value: ValueId| {
        matches!(
            func.values[value.0 as usize].kind,
            OpKind::ConstNull | OpKind::ConstUndefined | OpKind::RefusedString
        )
    };
    if !matches!(bin, BinOp::Eq | BinOp::Ne) || !(absent(lhs) || absent(rhs)) {
        return None;
    }
    // Addresses, so both sides have to *be* addresses. An erased operand is a
    // struct: `==` on it is not C, and its absence is a tag rather than a null
    // anyway. Guarded here rather than relied on from the lowering, because
    // this function cannot see what routed the comparison to it.
    if matches!(func.values[lhs.0 as usize].ty, HirType::Erased)
        || matches!(func.values[rhs.0 as usize].ty, HirType::Erased)
    {
        return None;
    }
    if let Some(text) = reference_comparison(func, name, bin, lhs, rhs) {
        return Some(text);
    }
    let operator = if matches!(bin, BinOp::Ne) { "!=" } else { "==" };
    Some(format!(
        "{name} = {} {operator} {};",
        value_name(lhs),
        value_name(rhs)
    ))
}

/// `obj.f = v`, with the truncation spelled where there is one.
///
/// A field narrowed to an integer by `hir::fields` is stored into from a double
/// the analysis proved whole and in range, so the cast is the identity on every
/// value the program can produce -- but C should be told rather than left to
/// convert implicitly.
/// Reading a field whose slot is wider than the value read out of it.
///
/// `field_store` has coerced *to* the slot for as long as it has existed and
/// the read never coerced *from* it, so a capture stored erased and read back
/// concrete emitted `v2 = v0->callback;`
/// with `callback` an `NtsValue` and `v2` an `NtsObj_Fn675__3 *`. clang rejects
/// assigning a struct to a pointer, and this was the one error `process` had
/// left after everything else in this file was fixed.
///
/// The read is the one [`OpKind::Unerase`] emits, and it is unchecked for the
/// same reason that one is: the lowering decided this value's type when it
/// typed the read, and reading the union member is what the program means by
/// it. **Why the slot is wider than the read in the first place is a lowering
/// question and is not answered here** -- a `FieldGet` typed from its use
/// rather than from its slot is a disagreement the emitter can only paper over,
/// and this papers over it in the one direction that is sound today.
/// A field every arm of an erased union puts in the same place.
///
/// **The pointer read, unchanged**, which is the whole reason this backend
/// wanted the op to exist rather than the op being a cost to it. A cast between
/// two structs with a common initial sequence lands at the same offset whichever
/// arm is there -- the same fact base-first layout relies on for every subclass
/// -- so no arm is tested and nothing branches.
///
/// The first arm is the one the cast names, and any arm would do: the op's
/// precondition is that they agree about this field's name, index and
/// representation, so the offset and the load are the same through any of them.
/// A backend that *cannot* do this reads `arms` and emits a test chain; see
/// [`nts_core::hir::OpKind::SharedFieldGet`].
/// A field access through a slot several layouts reach, as a test chain.
///
/// One `nts_is_class` per arm, then that arm's member at that arm's index --
/// which is the difference from [`shared_field_load`], where one index serves
/// every arm and no test is needed at all.
///
/// **The test is exact, so the arm set has to be closed under subclassing.**
/// `nts_is_class` compares descriptor pointers and a subclass has its own, so an
/// arm that named only the base would not recognise a derived value. The set
/// lowering builds is closed for free -- a subclass's member names are a
/// superset of its base's -- but nothing here can check it, which is the other
/// half of why the fall-through aborts by name.
///
/// Written through the writer rather than returned as text: this is several
/// statements and the writer maps each line to an origin.
fn open_field_chain(
    writer: &mut CodeWriter,
    func: &Func,
    value: ValueId,
    object: ValueId,
    arms: &[nts_core::hir::FieldArm],
    // The value being stored, or `None` for a read -- which is also what decides
    // whether the emitted statement assigns into the place or out of it, so the
    // two are one parameter rather than a flag beside a name.
    stored: Option<ValueId>,
    context: &Context<'_>,
) -> Result<(), Diagnostic> {
    let name = value_name(value);
    let op = func.value(value);
    let Some(first) = arms.first() else {
        return Err(Diagnostic::error(
            "NTS2006",
            "a field access over no arms at all",
            op.origin.location,
        ));
    };
    let member = layout_of(
        context.program,
        &HirType::Managed(nts_core::hir::ManagedType::Object(first.ty)),
        &op.origin,
    )?
    .fields
    .get(first.field as usize)
    .ok_or_else(|| {
        Diagnostic::error(
            "NTS2006",
            "an arm index outside its layout",
            op.origin.location,
        )
    })?
    .name
    .clone();

    let subject = value_name(object);
    for (at, arm) in arms.iter().enumerate() {
        let ty = HirType::Managed(nts_core::hir::ManagedType::Object(arm.ty));
        let layout = layout_of(context.program, &ty, &op.origin)?;
        let Some(slot) = layout.fields.get(arm.field as usize) else {
            return Err(Diagnostic::error(
                "NTS2006",
                "an arm index outside its layout",
                op.origin.location,
            ));
        };
        // The arms may disagree about *where* and never about *what*: checked in
        // `hir::verify`, and checked again here because the alternative to saying
        // so is a load at the wrong width.
        let wanted = stored.map_or_else(
            || op.ty.clone(),
            |value| func.values[value.0 as usize].ty.clone(),
        );
        if slot.ty != wanted {
            return Err(Diagnostic::error(
                "NTS2006",
                "an open field access at a type one of its arms does not declare",
                op.origin.location,
            ));
        }
        let cast = c_type_of(context.program, &ty, &op.origin)?;
        let place = format!(
            "(({cast})nts_value_reference({subject}))->{}",
            c_member_at(layout, arm.field as usize)
        );
        let opener = if at == 0 { "if" } else { "} else if" };
        writer.line(
            &op.origin,
            format!(
                "{opener} (nts_is_class({subject}, &{})) {{",
                descriptor_for(context.program, layout, Some(arm.ty))
            ),
        );
        if let Some(value) = stored {
            writer.line(&op.origin, format!("  {place} = {};", value_name(value)));
        } else {
            let read = slot_load(place, slot.ty == HirType::Erased);
            writer.line(&op.origin, format!("  {name} = {read};"));
        }
    }
    writer.line(&op.origin, "} else {");
    writer.line(&op.origin, format!("  nts_no_arm(\"{member}\");"));
    writer.line(&op.origin, "}");
    Ok(())
}

fn shared_field_load(
    op: &nts_core::hir::Op,
    value: ValueId,
    arms: &[nts_semantic_schema::TypeId],
    field: u32,
    name: &str,
    context: &Context<'_>,
) -> Result<String, Diagnostic> {
    let first = arms.first().ok_or_else(|| {
        Diagnostic::error(
            "NTS2006",
            "a shared field read over no arms",
            op.origin.location,
        )
    })?;
    let ty = HirType::Managed(nts_core::hir::ManagedType::Object(*first));
    let layout = layout_of(context.program, &ty, &op.origin)?;
    let declared = layout.fields.get(field as usize).ok_or_else(|| {
        Diagnostic::error(
            "NTS2006",
            "a shared field index outside its layout",
            op.origin.location,
        )
    })?;
    // The op's precondition says the arms agree about this field's
    // representation, so the read's type is the slot's. Checked rather than
    // assumed: a disagreement here means lowering established the precondition
    // wrongly, and the alternative to saying so is a load at the wrong width.
    if declared.ty != op.ty {
        return Err(Diagnostic::error(
            "NTS2006",
            "a shared field read at a type its arms do not declare",
            op.origin.location,
        ));
    }
    let cast = c_type_of(context.program, &ty, &op.origin)?;
    let place = format!(
        "(({cast})nts_value_reference({}))->{}",
        value_name(value),
        c_member_at(layout, field as usize)
    );
    let read = slot_load(place, declared.ty == HirType::Erased);
    Ok(format!("{name} = {read};"))
}

/// Load an erased slot through its fields so Clang keeps their alias types.
fn slot_load(place: String, erased: bool) -> String {
    if erased {
        format!("nts_value_load(&{place})")
    } else {
        place
    }
}

fn field_load(
    func: &Func,
    op: &nts_core::hir::Op,
    object: ValueId,
    field: u32,
    name: &str,
    context: &Context<'_>,
) -> Result<String, Diagnostic> {
    let layout = layout_of(
        context.program,
        &func.values[object.0 as usize].ty,
        &op.origin,
    )?;
    let declared = layout.fields.get(field as usize).ok_or_else(|| {
        Diagnostic::error(
            "NTS2006",
            "a field index outside its layout",
            op.origin.location,
        )
    })?;
    // `c_member_at`, which both this and `field_store` now go through. They
    // used to spell the same slot two ways -- `c_member` here and
    // `c_identifier` there -- agreeing on every name in the corpus by luck. A
    // field named `header` would have parted them, and a shadowed `#` name
    // parts them for certain, so the luck was spent.
    let read = format!(
        "{}->{}",
        value_name(object),
        c_member_at(layout, field as usize)
    );
    let read = slot_load(read, declared.ty == HirType::Erased);
    if declared.ty == op.ty || !matches!(declared.ty, HirType::Erased) {
        return Ok(format!("{name} = {read};"));
    }
    let widened = match erased_tag(&op.ty) {
        Some((_, "reference")) => {
            let ty = c_type_of(context.program, &op.ty, &op.origin)?;
            format!("({ty})nts_value_reference({read})")
        }
        Some((_, "boolean")) => format!("nts_value_boolean({read})"),
        Some((_, "number")) => format!("nts_value_number({read})"),
        // A type this cannot read back out of an erased slot. Named rather
        // than assigned, which is what produced the clang error above.
        _ => {
            return Err(Diagnostic::error(
                "NTS2011",
                format!(
                    "a field held as an erased value is read back as a type this backend \
                     cannot narrow it to: `{}`",
                    declared.name
                ),
                op.origin.location,
            ));
        }
    };
    Ok(format!("{name} = {widened};"))
}

/// The C spelling of the field at `at`, which is not a function of its name.
///
/// **A C struct has one namespace and a JavaScript class has one per class.**
/// `class Base { #count }` and `class Derived extends Base { #count }` declare
/// two fields, and base-first layout puts both in `NtsObj_Derived` -- so the
/// obvious spelling emits `duplicate member '__count'` and clang refuses the
/// whole program. Every other backend addresses a slot by index and never sees
/// this; C is the one that has to name it.
///
/// The first of a name keeps the plain spelling and each later one takes its
/// index. The index is unique within the layout by construction, and stable
/// because a layout's field order is fixed before any of this runs -- so the
/// same slot gets the same spelling in the struct, in its `_Static_assert`, in
/// the reference tables and at every load and store, which is the only property
/// that matters. A layout with no shadowing is spelled exactly as before, which
/// is every layout in the corpus but one.
#[must_use]
pub fn object_field_name(layout: &nts_core::hir::Layout, at: usize) -> String {
    c_member_at(layout, at)
}

fn c_member_at(layout: &nts_core::hir::Layout, at: usize) -> String {
    let Some(field) = layout.fields.get(at) else {
        return String::new();
    };
    let spelled = typed_member_spelling(&field.name);
    // **Compared after escaping, not before.** Two fields collide in C when
    // their *spellings* match, which is a weaker condition than their names
    // matching once the escape below can map several characters to one shape.
    let public = matches!(field.name, nts_semantic_schema::PropertyKey::Name(_));
    if layout.fields.iter().enumerate().any(|(index, other)| {
        let other_public = matches!(other.name, nts_semantic_schema::PropertyKey::Name(_));
        let preferred = if public {
            other_public && index < at
        } else {
            other_public || index < at
        };
        preferred && typed_member_spelling(&other.name) == spelled
    }) {
        format!("{spelled}_{at}")
    } else {
        spelled
    }
}

// Plain fields are also the public C header's members. Preserve their written
// spelling; private and symbol keys keep their typed identity encoding. The
// layout's post-escape collision check above applies across all key variants.
fn typed_member_spelling(key: &nts_semantic_schema::PropertyKey) -> String {
    match key {
        nts_semantic_schema::PropertyKey::Name(name) => c_member_escaped(name),
        nts_semantic_schema::PropertyKey::Private(_)
        | nts_semantic_schema::PropertyKey::Symbol(_) => c_member_escaped(&key.storage_name()),
    }
}

/// A `_Static_assert` message holding `text`. The message is an *unevaluated*
/// string literal, where C forbids a numeric escape, so it cannot be
/// [`c_string`]'s: `"` and `\` take their simple escapes, a control character
/// becomes `?`, and everything else -- a name outside ASCII among it -- is
/// written as itself, in the UTF-8 the source already is.
fn c_message(text: &str) -> String {
    let mut out = String::from("\"");
    for c in text.chars() {
        match c {
            '"' | '\\' => {
                out.push('\\');
                out.push(c);
            }
            c if c.is_control() => out.push('?'),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// A C string literal holding `text`: TypeScript names (a signal's, a
/// property's) may hold anything a C literal must escape, `"` and `\` among
/// them.
fn c_string(text: &str) -> String {
    use std::fmt::Write as _;
    let mut out = String::from("\"");
    for byte in text.bytes() {
        match byte {
            b'"' | b'\\' => {
                out.push('\\');
                out.push(char::from(byte));
            }
            b' '..=b'~' => out.push(char::from(byte)),
            _ => {
                let _ = write!(out, "\\{byte:03o}");
            }
        }
    }
    out.push('"');
    out
}

/// A property name as a C identifier, for any name a JavaScript object can have.
///
/// `c_member` handles the punctuation this compiler puts in a name itself. What
/// it cannot handle is punctuation the *program* put there, and an object
/// literal's key is an arbitrary string:
///
/// ```text
/// { 100: "Continue", 101: "Switching Protocols", ... }
/// ```
///
/// is `http`'s status table, and `struct { NtsString * 100; }` is not C.
/// `{ "content-type": ... }` is the same thing with a different character.
///
/// This was refused rather than escaped, and **the refusal emitted invalid C
/// anyway**: the struct was skipped and the descriptor and reference tables for
/// the same layout were not, so the program said `offsetof(NtsObj_Type11376,
/// 100)` for a struct that does not exist. A guard that skips one of two things
/// that must agree is the defect it was written to prevent, which the comment
/// fifty lines below it describes arriving through a different door.
///
/// Escape the complete semantic storage namespace before checking it as a C
/// identifier. Public, private and symbol keys already have disjoint prefixes;
/// punctuation uses the common ASCII escape, with a leading `_` for a digit.
/// Node-API calls this same spelling authority for its struct declarations.
fn c_member_escaped(name: &str) -> String {
    let mut escaped = nts_codegen_common::symbols::ascii_identifier(name);
    if escaped.starts_with(|c: char| c.is_ascii_digit()) {
        escaped.insert(0, '_');
    }
    c_member(&escaped)
}

fn field_store(
    func: &Func,
    op: &nts_core::hir::Op,
    object: ValueId,
    field: u32,
    stored: ValueId,
    context: &Context<'_>,
) -> Result<String, Diagnostic> {
    let layout = layout_of(
        context.program,
        &func.values[object.0 as usize].ty,
        &op.origin,
    )?;
    let declared = layout.fields.get(field as usize).ok_or_else(|| {
        Diagnostic::error(
            "NTS2006",
            "a field index outside its layout",
            op.origin.location,
        )
    })?;
    let actual = &func.values[stored.0 as usize].ty;
    let cast = if declared.ty == *actual || context.same_object_type(&declared.ty, actual) {
        String::new()
    } else {
        c_type_of(context.program, &declared.ty, &op.origin)
            .map_or_else(|_| String::new(), |ty| format!("({ty})"))
    };
    Ok(format!(
        "{}->{} = {cast}{};",
        value_name(object),
        c_member_at(layout, field as usize),
        value_name(stored)
    ))
}

/// The cast an upcast needs, or nothing where the types already agree.
///
/// TypeScript checked assignability before any of this ran, so a reference
/// whose type is not the one wanted is a *subtype* of it -- and base-first
/// layout makes the two pointers equal. The cast carries no instruction; it
/// tells C that the two spellings mean one address.
fn upcast(func: &Func, context: &Context<'_>, wanted: &HirType, value: ValueId) -> String {
    let actual = &func.values[value.0 as usize].ty;
    if !wanted.is_managed() || wanted == actual || context.same_object_type(wanted, actual) {
        return String::new();
    }
    let origin = &func.values[value.0 as usize].origin;
    c_type_of(context.program, wanted, origin)
        .map_or_else(|_| String::new(), |ty| format!("({ty})"))
}

/// A function-pointer type for calling a closure, taken from the call itself.
///
/// The receiver is the closure object, whose static type is the *function*
/// type -- an empty layout that every closure of that type has as its base. So
/// the pointer the table entry is called with is the same address the
/// implementation wants, and only the spelling differs.
fn closure_signature(
    func: &Func,
    value: ValueId,
    args: &[ValueId],
    program: &Emission<'_>,
    origin: &Origin,
) -> Result<String, Diagnostic> {
    dispatch_abi::pointer_type(
        program,
        &func.value(value).ty,
        args.iter().map(|arg| &func.value(*arg).ty),
        "NtsHeader *",
        origin,
    )
}

/// A function-pointer type for calling one implementation of a virtual method.
pub(super) fn virtual_signature(
    program: &Emission<'_>,
    target: &str,
    origin: &Origin,
) -> Result<String, Diagnostic> {
    let Some(func) = program.dispatch_abi.function_named(target) else {
        return Err(Diagnostic::error(
            "NTS2006",
            format!("no declaration for `{target}` to take a signature from"),
            origin.location,
        ));
    };
    dispatch_abi::pointer_type(
        program,
        &func.return_type,
        program.dispatch_abi.parameter_types(func),
        program.dispatch_abi.dispatch_receiver(func),
        origin,
    )
}

/// The C name of a module-scope variable.
fn global_name(program: &Emission<'_>, global: u32) -> String {
    program.globals.get(global as usize).map_or_else(
        || format!("__nts_global_missing_{global}"),
        |_| program.source_symbols.global(global as usize),
    )
}

/// Module-scope variables, as file-scope storage.
///
/// `static` unless exported, so a name a program keeps to itself does not become
/// part of the artifact's ABI -- and so the linker can drop one nothing reads,
/// which is the same reachability argument `--gc-sections` makes for functions.
/// Where a closure's `call` sits in a descriptor's method table, published so
/// that hand-written C can reach it.
///
/// The compiler decides this number and nothing else can. `hir` puts a
/// closure's method *after* every named method in the program --
/// `closure_slot = hierarchy.slots.len()` -- so it is 0 only in a program that
/// declares no methods at all, and `nts_callback_call` indexes the table with
/// it directly: it casts `descriptor->methods[entry->slot]` to the callback's
/// signature and calls it, with no check that the entry is filled.
///
/// A binding that wants to post a compiled closure as a task has to pass that
/// slot to `nts_callback_task`, and neither it nor the runtime can work it out:
/// a descriptor's method table carries no count to scan for the one filled
/// entry. Measured across the built profile before this existed --
/// `async_hooks` 8, `diagnostics_channel` 5, `buffer` 5, `punycode` 0 -- which
/// is the worst possible distribution for a hardcoded constant, because the
/// module anyone tries first is the one where 0 happens to be right and the
/// three that matter dereference a null.
///
/// Each actual native reader checks the column independently of the planner.
fn native_column(
    program: &Emission<'_>,
    selector: u32,
    origin: &Origin,
) -> Result<u32, Diagnostic> {
    program.native_column(selector).ok_or_else(|| {
        Diagnostic::error(
            "NTS2006",
            format!("logical selector {selector} has no native dispatch column"),
            origin.location,
        )
    })
}

/// Emitted unconditionally. A program with no closures has nothing to call, so
/// the value is unused rather than wrong, and a declaration in `nts_runtime.h`
/// that some translation unit references must resolve in every link.
fn emit_closure_call_slot(
    writer: &mut CodeWriter,
    origin: &Origin,
    program: &Emission<'_>,
) -> Result<(), Diagnostic> {
    let slot = native_column(program, nts_core::hir::closure_call_slot(program), origin)?;
    writer.line(
        origin,
        format!("const uint32_t nts_closure_call_slot = {slot}u;"),
    );
    writer.blank(origin);
    Ok(())
}

/// The globals emitted code names: a read or a write some emitted body
/// places, or external linkage. One that nothing names needs no storage, and
/// emitting one is not merely wasteful, it is a **build failure**: `benches`
/// compiles with `-Werror`, where an unread `static` is `-Wunused-variable`
/// and, since clang 23, one that is only ever written is
/// `-Wunused-but-set-global`.
///
/// A global written and never read is not written: preparation removes a
/// store no placed read observes (`drop_unread_global_stores`), before
/// ownership is assigned, so the value it would have kept is counted as one
/// nothing stores. A store this backend dropped instead would drop the
/// reference counting handed it, and under `--rc` leak what it held.
/// External linkage ([`Program::external_globals`]) is a reader no operation
/// shows.
///
/// **Placed operations, not the value arena.** A fold takes a read out of
/// its block and leaves it in the arena, where nothing emits it. Asked once,
/// of the program as the backend receives it.
fn declared_globals(program: &Program) -> rustc_hash::FxHashSet<u32> {
    let mut declared = program.external_globals();
    for func in program
        .native_funcs()
        .filter(|func| !func.abstract_declaration)
    {
        for op in placed(func) {
            if let OpKind::GlobalGet(global) | OpKind::GlobalSet { global, .. } = op.kind {
                declared.insert(global);
            }
        }
    }
    declared
}

fn emit_globals(
    writer: &mut CodeWriter,
    program: &Emission<'_>,
    published: &mut rustc_hash::FxHashMap<usize, dispatch_abi::ValueReader>,
) -> Result<(), Diagnostic> {
    for (at, global) in program.globals.iter().enumerate() {
        // Not `continue`-ing on an exported one: external linkage *is* a
        // reader, and the whole point of publishing a constant is that
        // something outside this translation unit names it.
        if !program
            .declared_globals
            .contains(&u32::try_from(at).unwrap_or(u32::MAX))
        {
            continue;
        }
        // `c_type_of` rather than `c_type`: an object type is named per
        // program, so a global holding one cannot be spelled without it.
        let ty = c_type_of(program, &global.ty, &global.origin)?;
        let visibility =
            if global.exported || program.source_symbols.is_public(global.name.as_str()) {
                ""
            } else {
                "static "
            };
        writer.line(
            &global.origin,
            format!(
                "{visibility}{ty} {} = {};",
                program.source_symbols.global(at),
                match global.ty {
                    HirType::Bool => (global.initial != 0.0).to_string(),
                    // A global's `initial` is one `f64`, which cannot spell a
                    // tag beside a payload. It does not have to: an erased
                    // global starts as `undefined`, and whatever the source
                    // wrote is assigned by `module#init` -- which is where
                    // every module-scope initializer that is not a constant
                    // already runs.
                    //
                    // The macro rather than the accessor, because this is a
                    // static's initializer and C wants a constant expression
                    // there. The call compiled everywhere else and not here.
                    HirType::Erased => "NTS_VALUE_UNDEFINED".to_owned(),
                    // A reference global starts null, and `module#init`
                    // assigns whatever the source wrote -- the same place every
                    // non-constant module-scope initializer already runs.
                    // `initial` is one `f64` and cannot spell a pointer, so
                    // emitting it here would declare `NtsString *s = 0.0;`.
                    ref ty if ty.may_hold_a_reference() => "0".to_owned(),
                    // A native handle starts null for the same reason.
                    HirType::NativePointer(_) => "0".to_owned(),
                    _ => float_literal(global.initial),
                }
            ),
        );
        if program.dispatch_abi.value_readers && visibility.is_empty() {
            let result = dispatch_abi::channel_type(program, &global.ty, false, &global.origin)?;
            let symbol = format!("__nts_value_reader_{at}");
            let value = program.source_symbols.global(at);
            let value = if matches!(global.ty, HirType::Managed(ManagedType::Object(_))) {
                format!("(NtsHeader *)({value})")
            } else {
                value
            };
            writer.line(
                &global.origin,
                format!("{result} {symbol}(void) {{ return {value}; }}"),
            );
            published.insert(at, dispatch_abi::ValueReader { symbol, result });
        }
    }
    if !program.globals.is_empty() {
        writer.blank(&program.globals[0].origin);
    }
    Ok(())
}

/// A double as a C expression.
///
/// Rust prints the three non-finite doubles as `inf`, `-inf` and `NaN`, none of
/// which is C. They reach here because `Infinity` and `NaN` are ordinary
/// constants in a TypeScript program and because the constant folder produces
/// them: dividing by zero is not an error in JavaScript, it is a value.
fn float_literal(value: f64) -> String {
    if value.is_nan() {
        // The sign and payload of a NaN are not observable from JavaScript, so
        // any NaN will do and `NAN` is the one `math.h` names.
        return "(double)NAN".to_owned();
    }
    if value.is_infinite() {
        return if value.is_sign_negative() {
            "-(double)INFINITY".to_owned()
        } else {
            "(double)INFINITY".to_owned()
        };
    }
    // `{:?}` round-trips: it prints the shortest decimal that reads back as the
    // same double, and always with a decimal point so C reads it as one.
    format!("{value:?}")
}

/// String literals, as static data.
///
/// Emitted as numeric code units rather than as C string literals: a C literal
/// would need escaping rules that do not match JavaScript's, and would carry
/// its own idea of what a byte means.
///
/// Constant, so that the C compiler folds work over a literal's text. A
/// literal's hash word holds its index into the static-string hash table,
/// whose words after the runtime's own (`RUNTIME_STATIC_STRINGS`) are the
/// program's literals, in this order: `.bss` words that the runtime fills
/// under the process key the first time each literal is hashed
/// (`nts_hash_string`). The product's start installs the table, after the
/// key is drawn and before any program code runs. Nothing is hashed at compile
/// time. An index rather than a pointer, which would cost each literal a load
/// relocation and eight bytes.
fn emit_literals(
    writer: &mut CodeWriter,
    origin: &Origin,
    literals: &[(usize, JsText)],
    (product, uses_runtime_helper): (Product, bool),
) {
    let first = nts_core::hir::layout::RUNTIME_STATIC_STRINGS as usize;
    for (at, (index, text)) in literals.iter().enumerate() {
        let slot = first + at;
        let units: Vec<u16> = text.encode_utf16().collect();
        let name = format!("__nts_str_{index}");
        // One byte per code unit whenever every one fits, which for ordinary
        // program text is always. The trailing zero is what makes a one-byte
        // string usable as a C string without copying.
        let wide = units.iter().any(|unit| *unit > 0xFF);
        let (element, descriptor, width_flag) = if wide {
            ("uint16_t", "nts_desc_string2", "NTS_TWO_BYTE | ")
        } else {
            ("unsigned char", "nts_desc_string1", "")
        };
        let facts = nts_core::hir::layout::string_literal_flags(&units);
        let data: Vec<String> = units
            .iter()
            .map(std::string::ToString::to_string)
            .chain(std::iter::once("0".to_owned()))
            .collect();
        writer.line(
            origin,
            format!(
                "static const struct {{ NtsHeader __nts_header; const void *__nts_units; uint32_t __nts_hash; {element} __nts_data[{}]; }} \
                 {name} = {{ {{ &{descriptor}, NTS_IMMORTAL, {width_flag}{facts}u, {} }}, {name}.__nts_data, {slot}u, {{ {} }} }};",
                data.len(),
                units.len(),
                data.join(", ")
            ),
        );
        writer.line(
            origin,
            format!(
                "_Static_assert(offsetof(__typeof__({name}), __nts_data) == NTS_STRING_UNITS && NTS_STRING_UNITS % _Alignof({element}) == 0, \"literal unit layout differs\");"
            ),
        );
    }
    // The product's start, first of its constructors and before any of its
    // code, when it has one (`Product::starts`): a call to the runtime, which
    // establishes the process key and the static-string hash table, or keeps
    // the runtime's own when it has no literals, once however many threads
    // ask. A library's exports call it too, through `__nts_product_entry`:
    // an acquire load of the runtime's product state, which pairs with the
    // release store that makes it ready, and a branch predicted ready, the
    // start out of line. The LLVM backend's start and entry are the same.
    if !product.starts(literals.len(), uses_runtime_helper) {
        return;
    }
    let start = nts_codegen_common::product::START;
    let priority = nts_codegen_common::constructors::PRODUCT_START;
    let install = if literals.is_empty() {
        "nts_program_start(NULL, 0u);".to_owned()
    } else {
        let count = first + literals.len();
        writer.line(
            origin,
            format!("static uint32_t __nts_static_hashes[{count}];"),
        );
        format!("nts_program_start(__nts_static_hashes, {count}u);")
    };
    writer.line(
        origin,
        format!(
            "__attribute__((constructor({priority}), cold, noinline)) static void {start}(void) {{ {install} }}"
        ),
    );
    if product.enters(uses_runtime_helper) {
        let state = nts_codegen_common::product::STATE;
        let ready = nts_codegen_common::product::READY;
        writer.line(
            origin,
            format!(
                "_Static_assert(NTS_PRODUCT_READY == {ready}u, \"the runtime's ready product differs\");"
            ),
        );
        writer.line(
            origin,
            format!(
                "static inline void __nts_product_entry(void) {{ \
                 if (__builtin_expect(__atomic_load_n(&{state}, __ATOMIC_ACQUIRE) != {ready}u, 0)) {start}(); }}"
            ),
        );
    }
    writer.blank(origin);
}

/// Immutable arrays are static data. Their identity is the source site rather
/// than their contents; ordinary arrays retain their existing storage and ABI.
fn emit_templates(
    writer: &mut CodeWriter,
    program: &Emission<'_>,
    literals: &Literals,
    needed: &std::collections::BTreeSet<u32>,
) {
    for object in nts_core::hir::templates::objects(program) {
        if !needed.contains(&object.site) {
            continue;
        }
        let site = object.site;
        let pieces: Vec<String> = object
            .cooked
            .iter()
            .map(|text| format!("(NtsString *)(void *)&{}", literal_name(literals, text)))
            .collect();
        writer.line(
            object.origin,
            format!(
                "static NtsString *const __nts_template_{site}_items[] = {{ {} }};",
                pieces.join(", ")
            ),
        );
        writer.line(object.origin, format!(
            "static const NtsArray __nts_template_{site} = {{ {{ &nts_desc_ref, NTS_IMMORTAL, NTS_ARRAY_IMMUTABLE, {} }}, {}, (void *)__nts_template_{site}_items, {{ 0, 0 }} }};",
            pieces.len(), pieces.len()));
    }
}

/// A 128-bit integer as C source, always of a signed type.
///
/// C has no literal wider than `long long`, so a `bigint` past 64 bits cannot
/// be written as digits: clang rejects `170141183460469231731687303715884105727`
/// with "integer literal is too large to be represented in any integer type",
/// which is what every `bigint` literal above 2^63 emitted.
///
/// A value that fits int64 is written in decimal, except int64's minimum. C
/// reads a negative literal as the negation of its magnitude, and
/// `9223372036854775808` does not fit int64, so `-9223372036854775808` is an
/// unsigned literal negated (`-Wimplicitly-unsigned-literal`). `INT64_MIN` is
/// the same value with type `int64_t`.
///
/// A wider value is built from its halves, which every C compiler accepts and
/// constant-folds away. They are put together as `unsigned __int128`: a high
/// half with its top bit set, which every value below int64's minimum has,
/// would overflow a signed shift into the sign bit, which C leaves undefined
/// (`-Wshift-sign-overflow`). The one conversion to `__int128` at the end
/// keeps the bits, as clang and GCC define it.
// Both casts reinterpret rather than convert, which is the whole job: the sign
// is carried by the top bit of the high half and the halves are put back
// together by the shift below.
#[allow(clippy::cast_sign_loss, clippy::cast_possible_truncation)]
fn integer_literal(value: i128) -> String {
    if value == i128::from(i64::MIN) {
        return "INT64_MIN".to_owned();
    }
    if let Ok(narrow) = i64::try_from(value) {
        return format!("{narrow}");
    }
    let bits = value as u128;
    let high = (bits >> 64) as u64;
    let low = bits as u64;
    format!("((__int128)(((unsigned __int128)0x{high:x}ULL << 64) | 0x{low:x}ULL))")
}

/// The name of the single instance a named function's closure has.
/// The address of the one immortal instance of a closure with no captures.
fn static_closure_text(
    op: &nts_core::hir::Op,
    name: &str,
    context: &Context<'_>,
) -> Result<String, Diagnostic> {
    let layout = layout_of(context.program, &op.ty, &op.origin)?;
    Ok(format!("{name} = &{};", static_closure_name(layout)))
}

/// The bridge's own name, as a value.
///
/// A function designator decays to a pointer to it, so there is no `&` and
/// nothing taken at run time: this is a link-time constant. Which bridge it is
/// comes from the closure's layout, the same route a virtual call takes.
fn bridge_text(
    func: &Func,
    op: &nts_core::hir::Op,
    closure: ValueId,
    (signature, bridging): (&nts_core::hir::native::FnPointer, &nts_core::hir::Bridging),
    once: bool,
    name: &str,
    context: &Context<'_>,
) -> Result<String, Diagnostic> {
    let layout = layout_of(context.program, &func.value(closure).ty, &op.origin)?;
    let target = layout.closure_call().ok_or_else(|| {
        Diagnostic::error(
            "NTS2006",
            "a callback bridge whose closure publishes no function",
            op.origin.location,
        )
    })?;
    Ok(format!(
        "{name} = {};",
        nts_codegen_common::symbols::bridge_name(target, signature, once, bridging)
    ))
}

fn static_closure_name(layout: &nts_core::hir::Layout) -> String {
    format!("__nts_fnval_{}", object_type_name(layout))
}

/// The numbers both backends write into headers, each checked against the
/// runtime's macro, so a backend that disagrees fails to compile.
fn emit_header_constants(writer: &mut CodeWriter, origin: &Origin) {
    // One number both backends write into a count word, checked against the
    // macro that defines it. A backend that got this wrong would produce
    // storage the collector believes it may free.
    writer.line(
        origin,
        format!(
            "_Static_assert(NTS_IMMORTAL == {}u, \"NTS_IMMORTAL is not what nts writes\");",
            nts_core::hir::layout::IMMORTAL
        ),
    );
    writer.line(
        origin,
        format!(
            "_Static_assert(NTS_DYING == {}u, \"NTS_DYING is not what nts writes\");",
            nts_core::hir::layout::DYING
        ),
    );
    writer.line(
        origin,
        format!(
            "_Static_assert(NTS_ARRAY_IMMUTABLE == {}u, \"template immutability flag differs\");",
            nts_core::hir::layout::TEMPLATE_IMMUTABLE
        ),
    );
    // The string prefix and inline tail are shared with LLVM and frame sizing.
    writer.line(
        origin,
        format!(
            "_Static_assert(offsetof(NtsInlineString, data) == {}u && NTS_STRING_UNITS == {}u, \"native string layout differs\");",
            nts_core::hir::layout::STRING_DATA,
            nts_core::hir::layout::STRING_UNITS
        ),
    );
    writer.line(
        origin,
        format!(
            "_Static_assert(NTS_CONCAT_WIDE == {}u && sizeof(NtsConcatPart) == {}u && offsetof(NtsConcatPart, length) == sizeof(void *) && offsetof(NtsConcatPart, kind) == sizeof(void *) + 4 && sizeof(NtsStringFragment) == {}u, \"string part layout differs\");",
            nts_core::hir::layout::STRING_WIDE,
            nts_core::hir::layout::STRING_PART_BYTES,
            nts_core::hir::layout::STRING_FRAGMENT_BYTES,
        ),
    );
    for (flag, value) in [
        ("NTS_STRING_ASCII", nts_core::hir::layout::STRING_ASCII),
        (
            "NTS_STRING_JSON_CLEAN",
            nts_core::hir::layout::STRING_JSON_CLEAN,
        ),
        (
            "NTS_STRING_WELL_FORMED",
            nts_core::hir::layout::STRING_WELL_FORMED,
        ),
        (
            "NTS_STRING_TERMINATED",
            nts_core::hir::layout::STRING_TERMINATED,
        ),
        ("NTS_STRING_STATIC", nts_core::hir::layout::STRING_STATIC),
        (
            "NTS_STRING_NUL_FREE",
            nts_core::hir::layout::STRING_NUL_FREE,
        ),
    ] {
        writer.line(
            origin,
            format!("_Static_assert({flag} == {value}u, \"literal string flag differs\");"),
        );
    }
    // Where a literal's word of the static-string hash table starts.
    writer.line(
        origin,
        format!(
            "_Static_assert(NTS_RUNTIME_STATIC_STRINGS == {}u, \"the runtime's static strings differ\");",
            nts_core::hir::layout::RUNTIME_STATIC_STRINGS
        ),
    );
}

/// A C struct per object type, and its descriptor.
///
/// A real struct rather than manual offsets, so the C compiler decides padding
/// and alignment and the emitted field access is `p->x` — which is both faster
/// to read and impossible to get wrong by an offset.
fn emit_object_types(
    writer: &mut CodeWriter,
    origin: &Origin,
    program: &Emission<'_>,
    abi: NativeAbi,
    diagnostics: &mut Vec<Diagnostic>,
) {
    // Typedefs first: a record may hold a function pointer, and its own
    // definition then names the typedef. Emitted after, `struct ops { int
    // code; __nts_fn_int_int run; };` referred to a name no line had declared yet.
    native_memory::function_pointer_types(writer, origin, program);
    if let Err(diagnostic) = native_memory::types(writer, origin, program, abi) {
        diagnostics.push(diagnostic);
    }
    // Every object type is forward-declared first, so a field may point at a
    // type declared later -- or at its own, which a linked structure does.
    let mut spelled: std::collections::HashMap<String, &str> = std::collections::HashMap::new();
    for layout in &program.layouts {
        let name = object_type_name(layout);
        if let Some(previous) = spelled.insert(name.clone(), &layout.name) {
            diagnostics.push(Diagnostic::error(
                "NTS2004",
                format!(
                    "`{}` and `{previous}` both need the C name `{name}`",
                    layout.name
                ),
                origin.location,
            ));
            continue;
        }
        writer.line(origin, format!("typedef struct {name} {name};"));
    }
    if !program.layouts.is_empty() {
        writer.blank(origin);
    }

    emit_header_constants(writer, origin);
    for layout in &program.layouts {
        // A property name C cannot spell, which stops the *whole* struct.
        //
        //     class Holder { "a b": number = 1 }
        //     ->  int32_t a b;
        //     program.c:8:14: error: expected ';' at end of declaration list
        //
        // Skipping the field alone is not enough and was tried: the
        // `_Static_assert(offsetof(...))` lines are emitted from `layout.fields`
        // further down, so the struct came out missing two members with two
        // asserts still naming them. That is the exact failure the comment
        // fifty lines below this one is about -- "a struct missing a field the
        // reference map still points at is not a smaller object, it is a wrong
        // one" -- arriving through a different door.
        //
        // Found by the JVM lane, who had the identical defect in
        // `jvm_member_name` and fixed it the same way after a hand-listed
        // `match` of six characters turned out to be short by twenty-two.
        // No field is refused here any more; `c_member_escaped` spells every
        // name a program can write. The check that used to stand here skipped
        // the struct and left the descriptor and reference tables pointing into
        // it, which is invalid C rather than a smaller program -- see that
        // function for what it cost and why escaping is the answer instead.
        let name = object_type_name(layout);
        writer.line(origin, format!("struct {name} {{"));
        // The header first, so every managed object starts the same way and a
        // provider can read the descriptor without knowing the type.
        writer.line(origin, "    NtsHeader header;");
        for (at, field) in layout.fields.iter().enumerate() {
            // A field whose C type cannot be computed used to be *dropped
            // from the struct*, silently, while the descriptor beside it kept
            // taking an `offsetof` into it. Ninety-three of them across the
            // node profile, and not obscure ones: a cell's `value`, a closure's
            // captured `callback`, `Agent.requests`. A struct missing a field
            // the reference map still points at is not a smaller object, it is
            // a wrong one.
            //
            // Named instead. The layout is the thing that is unrepresentable,
            // so the diagnostic is about the layout rather than about whichever
            // function happened to touch it first.
            // A field whose type has no layout is still a *pointer*, and that
            // is the whole of what this struct needs from it.
            //
            // `materialize_within` walks containers and deliberately not
            // fields: demanding a layout for every field type refused a class
            // for holding a `Map` it never touches, at 81 profile functions to
            // fix nothing. What it did instead was silently *drop* the field --
            // ninety-three of them, including a cell's `value` and a closure's
            // captured `callback` -- while `reference_fields` kept the name in
            // the descriptor's map and the emitter kept taking an `offsetof`
            // into it. A struct missing a field the reference map points at is
            // not a smaller object, it is a wrong one.
            //
            // Neither horn was necessary. Every managed object is one pointer
            // whatever its layout, the reference map wants an offset and a
            // pointer has one, and nothing here can dereference it: reading
            // through the field would have called `layout_of` and there would
            // be a layout. So it is emitted opaque.
            //
            // Which is also where LLVM already is -- it has had none but opaque
            // pointers since 17 -- so this is the C backend agreeing with the
            // one that comes next rather than a concession.
            let ty = match c_type_of(program, &field.ty, origin) {
                Ok(ty) => ty,
                Err(problem) if field.ty.is_managed() => {
                    let _ = problem;
                    "void *".to_owned()
                }
                Err(problem) => {
                    diagnostics.push(problem);
                    continue;
                }
            };
            // `readonly` is semantic, not syntactic — `Readonly<T>` counts — but
            // it is deliberately *not* emitted as `const` on the member.
            //
            // It used to be, to let clang hoist loads across calls, and the
            // construction store wrote through the qualifier with a cast. That
            // is defined for heap storage, which has no declared type, and
            // undefined the moment the same struct is declared in a frame --
            // which is now something the compiler does whenever an object does
            // not escape. One of the two had to go, and an object that never
            // reaches the allocator is worth an order of magnitude more than a
            // qualifier on storage whose declared type does not exist.
            //
            // The fact is not lost: `readonly` stays in the HIR, where a field
            // load that cannot change is something this compiler can common up
            // itself. That is strictly more than the C qualifier was buying.
            writer.line(origin, format!("    {ty} {};", c_member_at(layout, at)));
        }
        // Read through other structs' pointers, which C does not allow between
        // struct types unless told: see `NTS_OBJECT_STRUCT`.
        writer.line(origin, "} NTS_OBJECT_STRUCT;");
        // What this compiler believes about the struct clang just laid out.
        //
        // Descriptors take `offsetof` on the principle that whoever laid the
        // struct out says where its fields are. That is right while C owns the
        // layout and unavailable the moment a second backend does not have an
        // `offsetof` to ask -- so the placement is computed in
        // `nts_core::hir::layout` and this is where clang checks it, on
        // every build, per field.
        //
        // The claim and the oracle, side by side, until the claim has gone long
        // enough without being wrong to become the authority. A `_Static_assert`
        // costs nothing at run time and fails at compile time with the field's
        // name in the message.
        if let Some(placed) = nts_core::hir::layout::place(&layout.fields) {
            writer.line(
                origin,
                format!(
                    "_Static_assert(sizeof({name}) == {}u, \"{name} is not the size nts computed\");",
                    placed.size
                ),
            );
            for (at, (field, offset)) in layout.fields.iter().zip(&placed.offsets).enumerate() {
                writer.line(
                    origin,
                    format!(
                        "_Static_assert(offsetof({name}, {}) == {offset}u, {});",
                        c_member_at(layout, at),
                        c_message(&format!("{name}.{} is not where nts computed", field.name))
                    ),
                );
            }
        }
        // The box a boxed record lives in is laid out twice -- here, from the
        // compiler's field list, and by the runtime as `NtsBoxed`, which makes
        // and frees every one -- and the program reads `boxed` at the
        // compiler's offset. Compared where both are visible.
        if layout
            .types
            .iter()
            .any(|ty| ty.0 == nts_core::hir::BOXED_RECORD)
        {
            writer.line(
                origin,
                format!(
                    "_Static_assert(sizeof({name}) == sizeof(NtsBoxed) && offsetof({name}, {}) == offsetof(NtsBoxed, boxed), \"the compiler's box is not the runtime's NtsBoxed\");",
                    c_member_at(layout, 0)
                ),
            );
        }
        writer.blank(origin);
    }
}

/// Per-type data: the reference map, the dispatch table, and the descriptor.
///
/// Separate from the structs because a dispatch table takes the address of a
/// function, and a function has to be declared before that is legal. The structs
/// come first because a declaration's parameter types need them.
/// Whether one of this layout's objects reaches somewhere that could call it.
///
/// Two conditions, and both are needed.
///
/// **Live.** Over the ops each block still holds, not over `func.values`: a
/// value list keeps everything the lowering ever made, including what a pass has
/// since taken out of the control flow. A value that is in no block cannot run.
///
/// **Handed to something outside.** A closure with no method is only a defect
/// if something calls it, and the only caller this translation unit cannot
/// answer for is a native one. `runtime/node/timers` hands its two to
/// `nts_timers_install`, which invokes them from C, and that is the case worth
/// stopping.
///
/// Deliberately *not* a store. A store is not a call, and reading one as an
/// escape refused two examples that are right: `tests/programs/absent` builds five
/// closures purely to ask `typeof` of them, and `tests/programs/library` puts seven
/// exported `const` arrows into globals. Neither calls one, the pruner
/// correctly drops each `#call` as unreachable, and a descriptor nothing reads
/// is a static struct. The narrower rule is also the honest one -- what makes
/// the timers case unanswerable is precisely that the caller is on the other
/// side of the ABI.
///
/// Through an `Erase` on the way, because a closure crossing into a native
/// binding is usually erased first.
fn escapes_uncalled(
    program: &Emission<'_>,
    defined: &rustc_hash::FxHashSet<String>,
    layout: &nts_core::hir::Layout,
) -> bool {
    program
        .funcs
        .iter()
        .filter(|func| defined.contains(&program.function(&func.name)))
        .any(|func| {
            let live: Vec<ValueId> = func
                .blocks
                .iter()
                .flat_map(|block| block.ops.iter().copied())
                .collect();
            let is_one = |value: ValueId| {
                let op = &func.values[value.0 as usize];
                matches!(op.kind, OpKind::ObjectNew { .. } | OpKind::ClosureStatic)
                    && matches!(&op.ty, HirType::Managed(ManagedType::Object(ty))
                        if layout.types.contains(ty))
            };
            let carries = |value: ValueId| match &func.values[value.0 as usize].kind {
                OpKind::Erase { value, .. } => is_one(*value),
                _ => is_one(value),
            };
            // Every operand the runtime is handed, because any of them can be the
            // callback -- and asked of `hir::reachable`, which is the one place that
            // knows what the runtime calls back. This had its own copy of that
            // question, external calls only, and a `.then` reaction was invisible
            // to it.
            live.iter().any(|value| {
                nts_core::hir::reachable::called_back(&func.values[value.0 as usize].kind)
                    .iter()
                    .copied()
                    .any(carries)
            })
        })
}

/// A closure class whose dispatch table would be null, which is a defect.
///
/// The comment in `emit_object_descriptors` is right about an ordinary class: a
/// slot it does not implement is null and unreachable, because a call only uses
/// a slot the receiver's static type declares. A closure is the opposite -- its
/// class exists *for* its one method, every call through it reads
/// `descriptor->methods[nts_closure_call_slot]`, and a null table there is a
/// null dereference on the first call rather than dead weight.
///
/// `runtime/node/timers` emitted exactly that: two closures passed to one call,
/// one losing its body -- which clang caught -- and the other losing its whole
/// table, which clang accepted. The one that compiled was the dangerous one: it
/// loads, and `setTimeout` crashes three layers from the cause. Refusing here
/// turns a latent crash into a build failure, whatever the cause turns out to
/// be.
///
/// A constructor token and a provided error class both answer yes to
/// `is_closure_type` and both mean to -- `typeof TypeError` is `"function"` --
/// and neither has a method, because nothing calls a class value: it exists to
/// have an address. `has_a_closure_body` is the narrower question, asked by the
/// band rather than by the name. A name test on `Ctor_` refused twelve examples
/// for holding a `RangeError`, which is spelled exactly as a user class is.
fn a_closure_with_nothing_to_call(
    program: &Emission<'_>,
    defined: &rustc_hash::FxHashSet<String>,
    layout: &nts_core::hir::Layout,
    origin: &Origin,
) -> Option<Diagnostic> {
    let is_a_closure = layout
        .types
        .iter()
        .any(|ty| nts_core::hir::has_a_closure_body(*ty));
    // Empty and naming-something-absent are the same condition here: both leave
    // the table with nothing to dispatch to. They were two separate bugs in one
    // program -- `Closure55` had no slot and `Closure54` had a slot pointing at
    // a body that was never emitted -- and only the second was loud.
    let callable = layout
        .methods
        .values()
        .any(|name| defined.contains(&program.function(name)));
    if !is_a_closure || callable {
        return None;
    }
    // Only where the value still escapes to something that could call it. The
    // middle end excises the statements that held one when the method was
    // refused, so a test or a printer can still describe the layout after its
    // last holder is gone. A refusal nothing earns is a module that will not
    // build.
    escapes_uncalled(program, defined, layout).then(|| {
        Diagnostic::error(
            "NTS2006",
            format!(
                "closure class `{}` reached code generation with no method to call",
                layout.name
            ),
            origin.location,
        )
    })
}

/// Every layout's descriptor. After the literals, because a descriptor points
/// at its function's name (`Program::function_names`), which is one.
#[expect(clippy::too_many_lines, reason = "over 100 lines once formatted")]
fn emit_object_descriptors(
    writer: &mut CodeWriter,
    origin: &Origin,
    program: &Emission<'_>,
    (cycles, typed, typed_arrays): (&nts_core::hir::Cycles, &TypedReleases, &[usize]),
    (defined, demand): (&rustc_hash::FxHashSet<String>, &Demand),
    literals: &Literals,
    diagnostics: &mut Vec<Diagnostic>,
) -> dispatch_abi::DispatchUses {
    let mut uses = dispatch_abi::DispatchUses::default();
    let cyclic_layouts = &cycles.cyclic;
    emit_typed_release_prototypes(writer, origin, program, typed);
    let needed = &demand.layouts;
    let published = published_class_layouts(program);
    let mut emitted_rows = rustc_hash::FxHashSet::default();
    for (index, layout) in program.layouts.iter().enumerate() {
        // A layout nothing allocates *and* nothing tests against needs no
        // descriptor. It still needs its struct, because something is declared
        // as a pointer to it -- a closure's signature type is exactly that:
        // every value of it is really a closure, and the closure's own
        // descriptor is the one at runtime.
        //
        // "And nothing tests against" is the second half, and it was missing.
        // See `layouts_needing_descriptors`.
        if !needed.contains(&index) {
            continue;
        }
        let name = object_type_name(layout);
        // The reference map: where this object's references are, as byte
        // offsets. Written with `offsetof` so the compiler that laid the struct
        // out is the one that says where its fields are -- padding, alignment
        // and field order are its business, and duplicating its arithmetic here
        // would be a second source of truth that agrees until it does not.
        //
        // Nothing reads this under NoGC, where a reference field is a pointer
        // and costs nothing. It is emitted anyway, because it is a fact about
        // the layout.
        // The class's dispatch table, where the hierarchy has one. A slot the
        // class does not implement is null, which is unreachable: a call only
        // uses a slot the receiver's static type declares, and every class at or
        // below that type fills it.
        diagnostics.extend(a_closure_with_nothing_to_call(
            program, defined, layout, origin,
        ));
        // A slot naming a function this program does not define is written as
        // null rather than as its address. The middle end drops a body long
        // after the layout that named it was built -- a refusal, then pruning,
        // then reshaping -- and nothing goes back to clear the slot, so the
        // descriptor took the address of a symbol nothing declares. Two in
        // `fs`, one in `timers`, and each one stopped the whole module.
        //
        // Null is what the slot already means when a class does not implement
        // it, and it is unreachable for the same reason: a call uses a slot the
        // receiver's static type declares, and a class whose method was refused
        // is one no surviving call can reach. A *closure* is the exception, and
        // is refused above rather than nulled here.
        let projected = match program.dispatch_abi.row(layout) {
            Ok(row) => row,
            Err(why) => {
                diagnostics.push(Diagnostic::error("NTS2006", why, origin.location));
                continue;
            }
        };
        let mut row_uses = FxHashSet::default();
        let entry = |method: Option<&str>| {
            method
                .filter(|name| defined.contains(&program.function(name)))
                .map(|name| {
                    let symbol = program.dispatch_abi.reference(program, name, &mut row_uses);
                    format!("(void *){symbol}")
                })
        };
        let mut entries: Vec<Option<String>> = projected.iter().copied().map(entry).collect();
        dispatch_abi::fill_callback_row(
            &program.dispatch_abi.callbacks,
            program,
            layout,
            defined,
            &mut entries,
        );
        let methods = if entries.iter().all(Option::is_none) {
            "0".to_owned()
        } else {
            let table = if program.dispatch_abi.callbacks.has_columns() {
                let at = program
                    .dispatch_abi
                    .callbacks
                    .row_index(layout)
                    .unwrap_or(index);
                format!("__nts_abi_vtable_{at}")
            } else {
                match program.native_table_index(layout) {
                    Ok(Some(index)) => format!("__nts_vtable_shared_{index}"),
                    Ok(None) => format!("__nts_vtable_{name}"),
                    Err(why) => {
                        diagnostics.push(Diagnostic::error("NTS2006", why, origin.location));
                        continue;
                    }
                }
            };
            if emitted_rows.insert(table.clone()) {
                uses.entries.extend(row_uses);
                writer.line(
                    origin,
                    format!(
                        "static void *const {table}[] = {{ {} }};",
                        entries
                            .iter()
                            .map(|entry| entry.as_deref().unwrap_or("0"))
                            .collect::<Vec<_>>()
                            .join(", ")
                    ),
                );
            }
            table
        };

        // The *pointer* slots, not every slot that may hold a reference: an
        // erased one belongs in the table below and in this one it would be
        // read as a pointer. See `HirType::holds_a_pointer`.
        let release = nts_codegen_common::release::Fields::of(layout);
        let references = &release.managed;
        let offsets = if references.is_empty() {
            // No table, and no `static const uint32_t x[] = {};` either: a
            // zero-length array is not C.
            "0".to_owned()
        } else {
            let entries: Vec<String> = references
                .iter()
                .map(|at| format!("offsetof({name}, {})", c_member_at(layout, *at)))
                .collect();
            writer.line(
                origin,
                format!(
                    "static const uint32_t __nts_refs_{name}[] = {{ {} }};",
                    entries.join(", ")
                ),
            );
            format!("__nts_refs_{name}")
        };
        // Slots holding an erased value, which is a reference only when its tag
        // says so. Emitted the same way and for the same reason as the
        // reference table above: `offsetof`, so the compiler that laid the
        // struct out is the one that says where its fields are.
        let erased = &release.erased;
        let erased_offsets = if erased.is_empty() {
            "0".to_owned()
        } else {
            let entries: Vec<String> = erased
                .iter()
                .map(|at| format!("offsetof({name}, {})", c_member_at(layout, *at)))
                .collect();
            writer.line(
                origin,
                format!(
                    "static const uint32_t __nts_erased_{name}[] = {{ {} }};",
                    entries.join(", ")
                ),
            );
            format!("__nts_erased_{name}")
        };
        // Whether an object of this type could be in a reference cycle. The
        // collector reads it to stay away from the programs that have none,
        // which is nearly all of them.
        let cyclic = u32::from(cyclic_layouts.get(index).copied().unwrap_or(true));
        // A tuple gets its own kind, and only so that `Array.isArray` can
        // answer for one that reached an `unknown`. It manages no storage and
        // behaves as an object at every site that switches on a kind.
        let kind = if nts_core::hir::is_tuple_layout_name(&layout.name) {
            "NTS_KIND_TUPLE"
        } else {
            "NTS_KIND_OBJECT"
        };
        let shared = format!(
            "{kind}, sizeof({name}), {}u, {cyclic}u, {offsets}, {methods}",
            references.len()
        );
        let (foreign, foreign_slots) = foreign_slot_table(writer, origin, layout, &name);
        let release_fields = emit_reference_fields(
            writer,
            origin,
            program,
            (layout, typed),
            &name,
            &release,
            Action::Release,
        );
        let trace_fields = if program.provider == nts_core::hir::Memory::ReferenceCounting {
            emit_reference_fields(
                writer,
                origin,
                program,
                (layout, typed),
                &name,
                &release,
                Action::Trace,
            )
        } else {
            "NULL".to_owned()
        };
        // How an object of this layout, or of one class sharing it, prints
        // (`Program::printing`), which the runtime reads off the descriptor. A
        // function this program does not define is null, as a table entry is,
        // and null is a refusal by name.
        let to_string =
            |class: Option<&nts_core::hir::ClassIdentity>| match program.printing(layout, class) {
                Some(Printed::By(function)) => {
                    if defined.contains(&program.function(function)) {
                        program.dispatch_abi.printer_symbol(program, function)
                    } else {
                        "NULL".to_owned()
                    }
                }
                Some(Printed::Object) => "nts_object_to_string".to_owned(),
                Some(Printed::Function) => "nts_function_to_string".to_owned(),
                Some(Printed::BoundFunction) => "nts_bound_function_to_string".to_owned(),
                Some(Printed::Refused) | None => "NULL".to_owned(),
            };
        // And what a function of it is called (`Program::function_names`): a
        // literal, or the runtime's marker for a bound function that reads
        // its target's. Null refuses by name.
        let function_name = match program.function_names.get(&layout.name) {
            Some(FunctionName::Is(text)) => {
                format!(
                    "(const NtsHeader *)&{}",
                    literal_name(literals, &JsText::from(text))
                )
            }
            Some(FunctionName::Bound) => "&nts_bound_function_name".to_owned(),
            None => "NULL".to_owned(),
        };
        let message_offset = layout.message_field().map_or_else(
            || "0u".to_owned(),
            |field| format!("offsetof({name}, {})", c_member_at(layout, field as usize)),
        );
        // How its foreign contents are given up: the runtime's walk where it
        // has an erased or a foreign slot, and nothing where it can hold none,
        // which is what spares every free of such an object the walk's tests.
        let release_foreign = if erased.is_empty() && foreign == 0 {
            "NULL"
        } else {
            "nts_release_foreign"
        };
        let tail = |class: Option<&nts_core::hir::ClassIdentity>| {
            format!(
                "{}u, {erased_offsets}, NTS_ARRAY_UNKNOWN, {foreign}u, {foreign_slots}, {}, \
                 {function_name}, {release_fields}, {trace_fields}, {message_offset}, \
                 {release_foreign}",
                erased.len(),
                to_string(class)
            )
        };
        emit_layout_descriptors(
            writer,
            origin,
            (program, demand),
            (index, layout),
            (&shared, &tail),
        );
        uses.layouts.insert(index);
        if published.contains(&index) {
            // One hole per semantic class, even when their storage is shared.
            // The constructor receiver chooses an instantiated layout; the
            // class type chooses the descriptor carrying its own identity.
            for entry in construction_entries(program) {
                if entry.layout == index {
                    let descriptor = descriptor_for(program, layout, Some(entry.class.receiver));
                    writer.line(origin, construction_hole(&entry, &descriptor));
                }
            }
        }

        // A named function used as a value is one object, so it is emitted
        // rather than allocated: static, immortal, and nothing in it but the
        // header. `NTS_IMMORTAL` is what keeps reference counting away from
        // storage that was never allocated and must never be freed.
        if wants_a_static_instance(program, layout) {
            writer.line(
                origin,
                format!(
                    "static {name} {} = {{{{&__nts_desc_{name}, NTS_IMMORTAL, 0, 0}}}};",
                    static_closure_name(layout)
                ),
            );
        }
        writer.blank(origin);
    }
    emit_view_class_descriptors(writer, origin, program, demand);
    emit_typed_releases(writer, origin, (program, demand), typed);
    emit_typed_array_descriptors(writer, origin, program, typed_arrays);
    uses
}

/// One descriptor per class extending a typed array that the program makes or
/// tests ([`nts_core::hir::ViewClass`]): the runtime view's in everything but
/// its name, so its instances are read, printed and released as views, and
/// `instanceof` compares it as it compares any class's descriptor. Chosen by
/// the same answer as a layout's (`hir::described_classes`), so a class
/// nothing makes or tests has none to be unused.
fn emit_view_class_descriptors(
    writer: &mut CodeWriter,
    origin: &Origin,
    program: &Emission<'_>,
    demand: &Demand,
) {
    for view in &program.view_classes {
        if !demand.classes.contains(&view.class) {
            continue;
        }
        writer.line(
            origin,
            format!(
                "static const NtsViewDescriptor {} = {{{{NTS_KIND_VIEW, (uint32_t)sizeof(NtsView), \
                 1u, 1u, (const uint32_t[]){{(uint32_t)offsetof(NtsView, buffer)}}, 0, {}, 0u, 0, \
                 NTS_ARRAY_UNKNOWN, 0u, NULL, nts_view_to_string, NULL, NULL, NULL, 0u, NULL}}, NULL}};",
                view_descriptor_name(view),
                c_string(&view.name)
            ),
        );
    }
}

/// The C name of a view class's descriptor, an `NtsViewDescriptor`.
fn view_descriptor_name(view: &nts_core::hir::ViewClass) -> String {
    format!(
        "__nts_view_desc_{}",
        nts_codegen_common::symbols::c_identifier(&view.name)
    )
}

/// The construction hole for a published class, and the only symbol among these
/// that leaves the translation unit.
///
/// It hands back a header rather than the typed pointer, so nothing outside can
/// reach a field without going through a method: the descriptor stays private,
/// and a caller holding one of these can allocate and nothing else. That keeps
/// the rule which refuses object *parameters* at the boundary -- `program.c`
/// keeps its own layouts -- while letting a wrapper build the one thing it must.
fn construction_hole(entry: &ConstructionEntry<'_>, descriptor: &str) -> String {
    format!(
        "NtsHeader *{}(void) {{ return nts_object_new(&{descriptor}); }}",
        entry.symbol()
    )
}

/// Managed edges only: foreign values retain the runtime's separate,
/// clear-before-release finalization order, including those in erased slots.
fn emit_reference_fields(
    writer: &mut CodeWriter,
    origin: &Origin,
    program: &Emission<'_>,
    (layout, typed): (&nts_core::hir::Layout, &TypedReleases),
    name: &str,
    fields: &nts_codegen_common::release::Fields,
    action: nts_codegen_common::release::Action,
) -> String {
    if fields.is_empty() {
        return "NULL".to_owned();
    }
    let callback = format!("{}_{name}", action.symbol_prefix());
    let [object, receiver, visitor, slot_prefix] = program.helper_scope([
        HelperName::Object,
        HelperName::Receiver,
        HelperName::Visitor,
        HelperName::Slot,
    ]);
    let (parameters, visit) = match action {
        Action::Release => (format!("NtsHeader *{object}"), "nts_release"),
        Action::Trace => (
            format!("NtsHeader *{object}, void (*{visitor})(NtsHeader *)"),
            visitor,
        ),
    };
    writer.line(origin, format!("static void {callback}({parameters}) {{"));
    writer.line(
        origin,
        format!("    {name} *{receiver} = ({name} *){object};"),
    );
    for at in &fields.managed {
        let field = c_member_at(layout, *at);
        // A field whose static type has a typed release gives its object up
        // through it; the release itself checks the object's layout.
        let visit = match action {
            Action::Release => typed.for_type(&layout.fields[*at].ty).map_or_else(
                || visit.to_owned(),
                |child| typed_release_name(program, child),
            ),
            Action::Trace => visit.to_owned(),
        };
        writer.line(
            origin,
            format!("    if ({receiver}->{field}) {visit}((NtsHeader *){receiver}->{field});"),
        );
    }
    for at in &fields.erased {
        let field = c_member_at(layout, *at);
        let slot = format!("{slot_prefix}_{at}");
        writer.line(
            origin,
            format!("    NtsValue {slot} = nts_value_load(&{receiver}->{field});"),
        );
        writer.line(origin, format!("    if (NTS_TAG_IS_MANAGED(nts_value_tag({slot})) && nts_value_reference({slot})) {{"));
        writer.line(
            origin,
            format!("        {visit}(nts_value_reference({slot}));"),
        );
        writer.line(origin, "    }");
    }
    writer.line(origin, "}");
    callback
}

/// A layout's release specialized by type (`nts_runtime.h`, "A release
/// specialized by type").
fn typed_release_name(program: &Emission<'_>, layout: usize) -> String {
    format!(
        "__nts_typed_release_{}",
        object_type_name(&program.layouts[layout])
    )
}

/// The release a value of this static type is given up with: its layout's
/// typed release, or the runtime's.
fn release_for(program: &Emission<'_>, typed: &TypedReleases, ty: &HirType) -> String {
    typed.for_type(ty).map_or_else(
        || "nts_release".to_owned(),
        |at| typed_release_name(program, at),
    )
}

/// Declared before every descriptor, so a contents callback and a body can
/// call any of them. `NTS_MAYBE_UNUSED`: one per eligible layout, and a
/// program need not reach every one.
fn emit_typed_release_prototypes(
    writer: &mut CodeWriter,
    origin: &Origin,
    program: &Emission<'_>,
    typed: &TypedReleases,
) {
    let [object] = program.helper_scope([HelperName::Object]);
    for at in 0..program.layouts.len() {
        if typed.of(at).is_some() {
            writer.line(
                origin,
                format!(
                    "NTS_MAYBE_UNUSED static inline void {}(NtsHeader *{object});",
                    typed_release_name(program, at)
                ),
            );
        }
    }
}

/// The typed releases themselves, after every descriptor they compare.
fn emit_typed_releases(
    writer: &mut CodeWriter,
    origin: &Origin,
    (program, demand): (&Emission<'_>, &Demand),
    typed: &TypedReleases,
) {
    let [object, receiver] = program.helper_scope([HelperName::Object, HelperName::Receiver]);
    for (at, layout) in program.layouts.iter().enumerate() {
        let Some(plan) = typed.of(at) else {
            continue;
        };
        let shape = object_type_name(layout);
        let name = typed_release_name(program, at);
        let mine: Vec<String> = demand
            .descriptors(program, at, layout)
            .iter()
            .map(|(symbol, _)| format!("{object}->descriptor != &{symbol}"))
            .collect();
        writer.line(
            origin,
            format!("static inline void {name}(NtsHeader *{object}) {{"),
        );
        // Another layout, null included, is the runtime's to release.
        let other = if mine.is_empty() {
            "1".to_owned()
        } else {
            mine.join(" && ")
        };
        writer.line(origin, format!("    if (!{object} || ({other})) {{"));
        writer.line(origin, format!("        nts_release({object});"));
        writer.line(origin, "        return;");
        writer.line(origin, "    }");
        writer.line(origin, "#ifdef NTS_COUNT_OPERATIONS");
        writer.line(
            origin,
            format!("    {}();", nts_codegen_common::release::ARRIVAL_COUNT),
        );
        writer.line(origin, "#endif");
        writer.line(origin, format!("    if ({object}->reserved == 1u) {{"));
        writer.line(origin, format!("        {object}->reserved = 0;"));
        writer.line(origin, format!("        {object}->flags |= NTS_DYING;"));
        let fields = nts_codegen_common::release::Fields::of(layout);
        if !fields.managed.is_empty() {
            writer.line(
                origin,
                format!("        {shape} *{receiver} = ({shape} *){object};"),
            );
        }
        for (field, child) in fields.managed.iter().zip(&plan.children) {
            let member = c_member_at(layout, *field);
            let release = child.map_or_else(
                || "nts_release".to_owned(),
                |child| typed_release_name(program, child),
            );
            writer.line(
                origin,
                format!(
                    "        if ({receiver}->{member}) {release}((NtsHeader *){receiver}->{member});"
                ),
            );
        }
        writer.line(origin, format!("        nts_object_reclaim({object});"));
        writer.line(origin, "        return;");
        writer.line(origin, "    }");
        writer.line(
            origin,
            format!(
                "    if ({object}->reserved == NTS_IMMORTAL || ({object}->flags & NTS_DYING)) return;"
            ),
        );
        writer.line(origin, format!("    {object}->reserved--;"));
        writer.line(origin, "}");
    }
}

/// The element layouts whose arrays this program allocates with a typed
/// array descriptor, from the bodies that survived: `element_descriptor`'s
/// answer for each `ArrayNew` they run.
fn typed_array_elements(
    bodies: &[(String, CodeWriter, &Func, BodyUses)],
    typed: &TypedReleases,
    cycles: &nts_core::hir::Cycles,
) -> Vec<usize> {
    let mut found = Vec::new();
    for func in bodies.iter().map(|(_, _, func, _)| *func) {
        for op in placed(func) {
            if let (OpKind::ArrayNew { .. }, HirType::Managed(ManagedType::Array(element))) =
                (&op.kind, &op.ty)
                && let Some(at) = typed_array_element(typed, cycles, element)
                && !found.contains(&at)
            {
                found.push(at);
            }
        }
    }
    found.sort_unstable();
    found
}

/// An array of references whose element type has a typed release, where the
/// array is proved acyclic: the runtime's `nts_desc_ref_acyclic` in every
/// field but its contents callback, which releases each slot through the
/// element's typed release. Nothing compares an array's descriptor by
/// identity, and each slot's object is still checked before it is assumed.
fn typed_array_element(
    typed: &TypedReleases,
    cycles: &nts_core::hir::Cycles,
    element: &HirType,
) -> Option<usize> {
    typed.for_type(element).filter(|_| !cycles.array(element))
}

fn typed_array_descriptor_name(program: &Emission<'_>, element: usize) -> String {
    format!(
        "__nts_typed_array_{}",
        object_type_name(&program.layouts[element])
    )
}

fn emit_typed_array_descriptors(
    writer: &mut CodeWriter,
    origin: &Origin,
    program: &Emission<'_>,
    elements: &[usize],
) {
    let [object, slot, out] =
        program.helper_scope([HelperName::Object, HelperName::Slot, HelperName::Out]);
    for &element in elements {
        let shape = object_type_name(&program.layouts[element]);
        let callback = format!("__nts_typed_slots_{shape}");
        writer.line(
            origin,
            format!("static void {callback}(NtsHeader *{object}) {{"),
        );
        writer.line(
            origin,
            format!("    NtsHeader **{slot} = NTS_ITEMS((NtsArray *){object}, NtsHeader *);"),
        );
        writer.line(
            origin,
            format!("    NtsHeader **{out} = {slot} + {object}->length;"),
        );
        writer.line(
            origin,
            format!(
                "    for (; {slot} != {out}; {slot}++) if (*{slot}) {}(*{slot});",
                typed_release_name(program, element)
            ),
        );
        writer.line(origin, "}");
        writer.line(
            origin,
            format!(
                "static const NtsDescriptor {} = {{ NTS_KIND_ARRAY, sizeof(void *), 1u, 0u, 0, 0, \"reference\", 0u, 0, NTS_ARRAY_REFERENCE, 0u, 0, nts_array_to_string, NULL, {callback}, NULL, 0u, NULL }};",
                typed_array_descriptor_name(program, element)
            ),
        );
    }
}

/// A layout's foreign slots: the fields holding a counted foreign object, each
/// with its family (`NTS_FAMILY_*`) and its family's `NtsFamilyOps`, whose
/// release `nts_free` calls when the object dies. Answers how many, and the table's name (`0` for
/// none).
fn foreign_slot_table(
    writer: &mut CodeWriter,
    origin: &Origin,
    layout: &nts_core::hir::Layout,
    name: &str,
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
                "{{ offsetof({name}, {}), {family}u, &{ops} }}",
                c_member_at(layout, at)
            ))
        })
        .collect();
    if slots.is_empty() {
        return (0, "0".to_owned());
    }
    writer.line(
        origin,
        format!(
            "static const NtsForeignSlot __nts_foreign_{name}[] = {{ {} }};",
            slots.join(", ")
        ),
    );
    (slots.len(), format!("__nts_foreign_{name}"))
}

/// Whether anything in the program refers to this layout's single instance.
///
/// Asked of the IR rather than tracked alongside it: `ClosureStatic` is the
/// only thing that reads one, so the ops that read it are the whole answer.
fn wants_a_static_instance(program: &Emission<'_>, layout: &nts_core::hir::Layout) -> bool {
    program.native_funcs().any(|func| {
        func.values.iter().any(|op| {
            matches!(op.kind, OpKind::ClosureStatic)
                && matches!(&op.ty, HirType::Managed(ManagedType::Object(ty))
                    if layout.types.contains(ty))
        })
    })
}

/// The per-program data: a descriptor per element type this program allocates.
///
/// The runtime itself is [`RUNTIME_HEADER`] and [`RUNTIME_SOURCE`] -- real C,
/// compiled separately -- so none of it is generated. What is generated is what
/// depends on the program.
fn emit_descriptors(writer: &mut CodeWriter, origin: &Origin, descriptors: &[&'static str]) {
    for element in descriptors {
        // For an array, `erased` is a fact about every element rather than a
        // table of offsets -- exactly as `references` is. An array of erased
        // values whose descriptor said `0` would never be walked, so a string
        // held in one would be released while something still pointed at it.
        //
        // And `cyclic` with it. An erased element can be any object, the array
        // itself included (`xs.push(xs)` on an `unknown[]`), and a cycle among
        // containers alone passes through no layout for `cyclic_layouts` to
        // find (`Cycles::array`). The collector walks the elements already;
        // a `cyclic` of 0 only kept it from ever starting at one, so every
        // such cycle leaked under counting.
        let erased = u32::from(**element == *"NtsValue");
        writer.line(
            origin,
            format!(
                "static const NtsDescriptor {} = \
                 {{ NTS_KIND_ARRAY, sizeof({element}), 0, {erased}, 0, 0, \"{element}[]\", {erased}, 0, {}, 0u, 0, nts_array_to_string, NULL, NULL, NULL, 0u, {} }};",
                descriptor_name(element),
                array_element_kind(element),
                // Erased elements can be handles, which the walk gives back.
                if erased == 1 { "nts_release_foreign" } else { "NULL" },
            ),
        );
    }
    if !descriptors.is_empty() {
        writer.blank(origin);
    }
}

/// The element types the emitted functions actually allocate.
///
/// One descriptor per element type rather than per array: a descriptor is
/// immutable and describes the shape, not any particular array's contents.
fn descriptors_reached(bodies: &[(String, CodeWriter, &Func, BodyUses)]) -> Vec<&'static str> {
    let mut found: Vec<&'static str> = Vec::new();
    for func in bodies.iter().map(|(_, _, func, _)| *func) {
        for op in placed(func) {
            if !matches!(op.kind, OpKind::ArrayNew { .. }) {
                continue;
            }
            let HirType::Managed(ManagedType::Array(element)) = &op.ty else {
                continue;
            };
            // Arrays of references share the runtime's own descriptor: every
            // reference is a pointer, so they are all the same shape.
            // An array of foreign objects has its family's descriptor, which
            // `counting_declarations` writes beside the family's operations.
            if element.is_managed()
                || nts_codegen_common::counting::counted_element(element).is_some()
            {
                continue;
            }
            if let Ok(spelling) = c_type(element, &op.origin)
                && !found.contains(&spelling)
            {
                found.push(spelling);
            }
        }
    }
    found
}

/// The C spelling of a type, including the object types this program declares.
fn c_type_of(program: &Emission<'_>, ty: &HirType, origin: &Origin) -> Result<String, Diagnostic> {
    if let HirType::NativePointer(name) = ty {
        return Ok(name.pointer_type());
    }
    if let HirType::Managed(ManagedType::Object(_)) = ty {
        let layout = layout_of(program, ty, origin)?;
        return Ok(format!("{} *", object_type_name(layout)));
    }
    Ok(c_type(ty, origin)?.to_owned())
}

/// The C spelling of a function's RETURN type, which is not quite the spelling
/// of a value's.
///
/// `never` is the difference and it is the whole reason this exists separately.
/// A value of type `never` is control reaching somewhere the type system said
/// it could not, and `c_type` refuses it in those words. A *return* type of
/// `never` says something else entirely and is perfectly ordinary: the function
/// does not return. `function error(type: ErrorType): never` throws on every
/// path, node's own `punycode` has one, and every call to it was emitted with
/// no definition anywhere because the signature could not be spelled.
///
/// `void`, not `_Noreturn void`. The attribute would be true and it would let
/// clang delete the code after a call -- which is code this backend has already
/// decided is unreachable, so the attribute buys nothing and would be a second
/// place that has to stay right about it.
fn return_c_type(
    program: &Emission<'_>,
    ty: &HirType,
    origin: &Origin,
) -> Result<String, Diagnostic> {
    if matches!(ty, HirType::Never) {
        return Ok("void".to_owned());
    }
    c_type_of(program, ty, origin)
}

/// The layout an object-typed value refers to.
fn layout_of<'a>(
    program: &'a Emission<'a>,
    ty: &HirType,
    origin: &Origin,
) -> Result<&'a nts_core::hir::Layout, Diagnostic> {
    let HirType::Managed(ManagedType::Object(id)) = ty else {
        return Err(Diagnostic::error(
            "NTS2006",
            "a field operation on something that is not an object",
            origin.location,
        ));
    };
    program.layout(*id).ok_or_else(|| {
        // Naming the type, because the message alone is not an identifier.
        // 199 of these in the node profile carried nothing at all, so every one
        // was indistinguishable from every other in any output -- 199 rows a
        // reader cannot group, cannot count by cause, and cannot tell has moved.
        //
        // The id rather than a name: this backend holds a `Program`, and a
        // program that has no layout for a type has no name for it either.
        // `nts types` and `nts layouts` both print the id, so it is the handle
        // that resolves.
        Diagnostic::error(
            "NTS2006",
            format!("an object type with no layout: type {}", id.0),
            origin.location,
        )
    })
}

/// The C name of an object type.
///
/// Prefixed so it cannot collide with anything the program declares, and named
/// after the source type so the emitted C is readable.
/// `x instanceof C`, as one call per class that satisfies it.
///
/// The set is closed when the program is built -- `C` and everything extending
/// it, which is usually just `C` -- so there is no chain to walk.
///
/// A class with no layout was never laid out here, which means this program
/// never builds one, so nothing can be an instance of it and it contributes
/// nothing: `instanceof Error` names all four provided error classes, and a
/// program that throws only `TypeError` has a layout for one of them.
///
/// Through `nts_is_class` rather than an inline comparison, because the LLVM
/// backend cannot short-circuit the load without branching and one question
/// should not have two spellings. The helper also rules out the values with no
/// class at all -- a number, and `null`. A *string* passes that test and then
/// compares its own descriptor, which is never a class's, so `"x" instanceof C`
/// is false by the same comparison rather than by a case of its own.
fn instance_of(
    name: &str,
    operand: ValueId,
    classes: &[nts_core::hir::ClassId],
    context: &Context<'_>,
) -> String {
    let subject = value_name(operand);
    // The class is carried alongside its layout, because the descriptor now
    // depends on *which* class is being asked about and not only on the shape
    // it shares. See `descriptor_for`.
    let tests: Vec<String> = classes
        .iter()
        .filter_map(|class| {
            context
                .program
                .layouts
                .iter()
                .find(|layout| layout.types.contains(class))
                .map(|layout| (layout, *class))
        })
        .map(|(layout, class)| {
            format!(
                "nts_is_class({subject}, &{})",
                descriptor_for(context.program, layout, Some(class))
            )
        })
        // A class extending a typed array has no layout and a descriptor of
        // its own, the view's but for its name.
        .chain(classes.iter().filter_map(|class| {
            context.program.view_classes.get(*class).map(|view| {
                format!(
                    "nts_is_class({subject}, &{}.descriptor)",
                    view_descriptor_name(view)
                )
            })
        }))
        .collect();
    if tests.is_empty() {
        return format!("{name} = false;");
    }
    format!("{name} = ({});", tests.join(" || "))
}

/// **One constant per class needing its own identity or reported name.**
///
/// Identical in every field a descriptor holds -- kind, size, references,
/// offsets, cyclic, table -- and differing in their **address**, which is what
/// `nts_is_class` compares, and in the name each reports as its own.
///
/// An ordinary class whose layout already has its name needs no extra constant.
/// A lone class on an interface-named layout still needs its declared name.
/// A descriptor's fields after its name, for the shape (`None`) or for one
/// class sharing it: they differ in how the object prints.
type DescriptorTail<'a> = &'a dyn Fn(Option<&nts_core::hir::ClassIdentity>) -> String;

fn emit_layout_descriptors(
    writer: &mut CodeWriter,
    origin: &Origin,
    (program, demand): (&Emission<'_>, &Demand),
    (at, layout): (usize, &nts_core::hir::Layout),
    body: (&str, DescriptorTail<'_>),
) {
    let (shared, tail) = body;
    // Each class its own tail: it prints as that class does, which two
    // classes of one shape need not agree on (`Program::printed_classes`).
    for (symbol, class) in demand.descriptors(program, at, layout) {
        writer.line(
            origin,
            format!(
                "static const NtsDescriptor {symbol} = {{ {shared}, \"{}\", {} }};",
                class.map_or(layout.name.as_str(), |class| class.name.as_str()),
                tail(class),
            ),
        );
    }
}

/// `new C(...)`, on the heap or in the frame.
///
/// **The descriptor is the class being constructed, not the shape it shares.**
/// The two differ only where several classes have one layout, and there the
/// shape's descriptor would make every one of them answer to the first class's
/// name -- which is what made `new B() instanceof A` true.
fn allocate_object(
    writer: &mut CodeWriter,
    op: &nts_core::hir::Op,
    name: &str,
    frame: bool,
    context: &Context<'_>,
) -> Result<String, Diagnostic> {
    let layout = layout_of(context.program, &op.ty, &op.origin)?;
    let type_name = object_type_name(layout);
    let descriptor = match &op.ty {
        HirType::Managed(ManagedType::Object(ty)) => {
            descriptor_for(context.program, layout, Some(*ty))
        }
        _ => descriptor_for(context.program, layout, None),
    };
    if frame {
        start_frame_object(writer, &op.origin, name, &descriptor, layout);
        return Ok(format!("{name} = &{name}_frame;"));
    }
    Ok(format!(
        "{name} = ({type_name} *)nts_object_new(&{descriptor});"
    ))
}

/// The spelling of one class's descriptor within its shape.
///
/// The declared name, and the **symbol** as well when two classes of one name
/// share a layout -- two modules may each declare a `ProtocolError`, and
/// without this they emit one C symbol twice: `redefinition of
/// 'nts_desc_NtsObj_RangeError__ProtocolError'`. The same rule
/// `unshared_layout_name` uses for a layout, applied one level down.
///
/// Used by both the definition and every reference, so the two cannot drift.
fn identity_suffix(
    sharing: &[&nts_core::hir::ClassIdentity],
    class: &nts_core::hir::ClassIdentity,
) -> String {
    let spelling = c_identifier(&class.name);
    if sharing
        .iter()
        .filter(|other| other.name == class.name)
        .count()
        > 1
    {
        return format!("{spelling}_{}", class.symbol);
    }
    spelling
}

/// The descriptor a value of this type carries.
///
/// The layout's own when nothing shares it, which is almost everything and
/// costs nothing. Where two classes share the shape they get one constant each,
/// pointing at the same struct and the same table and differing in the one
/// thing `nts_is_class` reads: their **address**. That is the whole fix --
/// `new B() instanceof A` compared one descriptor with itself and answered
/// `true`.
fn descriptor_for(
    program: &Emission<'_>,
    layout: &nts_core::hir::Layout,
    ty: Option<nts_core::hir::ClassId>,
) -> String {
    let shape = object_type_name(layout);
    let sharing = program.distinct_identities(layout);
    if sharing.is_empty() {
        return format!("__nts_desc_{shape}");
    }
    let Some(ty) = ty else {
        return format!("__nts_desc_{shape}");
    };
    match sharing.iter().find(|class| class.types.contains(&ty)) {
        Some(class) => format!("__nts_desc_{shape}__{}", identity_suffix(&sharing, class)),
        // A type in a shared layout that is not one of the classes -- an
        // interface or a literal's anonymous type. It has no identity of its
        // own and the shape's descriptor is the honest answer.
        None => format!("__nts_desc_{shape}"),
    }
}

/// The C spelling of an array's element type.
/// Which addressing an element access uses.
///
/// An array's elements sit inline after its header; a view's are in a buffer
/// somewhere else. The two macros differ only in how they find the base.
fn items_macro(receiver: &HirType) -> &'static str {
    match receiver {
        HirType::Managed(ManagedType::View(_)) => "NTS_VIEW_ITEMS",
        _ => "NTS_ITEMS",
    }
}

/// Where a value's length comes from.
///
/// A string *is* a header, so its length is a direct member. An array, a map
/// and a set have one as their first field and reach through it. A view has
/// neither: its length is **computed**, because one built without an explicit
/// count follows its buffer through `resize` -- so there is no field to read,
/// which is the point of it.
fn length_expression(ty: &HirType, value: ValueId) -> String {
    match ty {
        HirType::Managed(ManagedType::View(_)) => {
            format!("nts_view_length({})", value_name(value))
        }
        HirType::Managed(
            ManagedType::Array(_)
            | ManagedType::Template
            | ManagedType::Map(_, _)
            | ManagedType::Table(_, _)
            | ManagedType::Set(_),
        ) => format!("{}->header.length", value_name(value)),
        // Array identity includes tuples; only the actual indexed storage
        // contract supplies a live count.
        HirType::Erased => format!("nts_array_length({})", value_name(value)),
        _ => format!("{}->length", value_name(value)),
    }
}

/// The element type an array or view holds, as an `HirType`.
///
/// [`element_type`] answers the same question in C, which is what the store
/// needs to *write*; this is what it needs to *compare*, because two managed
/// types can differ and share a spelling only by accident.
fn element_declared(array: &HirType) -> Option<HirType> {
    match array {
        HirType::Managed(ManagedType::Template) => Some(HirType::Managed(ManagedType::String)),
        HirType::Managed(ManagedType::Array(element) | ManagedType::View(element)) => {
            Some((**element).clone())
        }
        _ => None,
    }
}

fn element_type(
    program: &Emission<'_>,
    array: &HirType,
    origin: &Origin,
) -> Result<String, Diagnostic> {
    let element = element_declared(array).ok_or_else(|| {
        Diagnostic::error(
            "NTS2005",
            "an array operation on something that is not an array",
            origin.location,
        )
    })?;
    c_type_of(program, &element, origin)
}

fn element_descriptor(
    array: &HirType,
    origin: &Origin,
    context: &Context<'_>,
) -> Result<String, Diagnostic> {
    let HirType::Managed(ManagedType::Array(element)) = array else {
        return Err(Diagnostic::error(
            "NTS2005",
            "an array operation on something that is not an array",
            origin.location,
        ));
    };
    if let Some(at) = typed_array_element(context.typed, context.cycles, element) {
        return Ok(typed_array_descriptor_name(context.program, at));
    }
    if element.is_managed() {
        // The acyclic twin is never buffered as a candidate. See `Cycles::array`.
        return Ok(if context.cycles.array(element) {
            "nts_desc_ref"
        } else {
            "nts_desc_ref_acyclic"
        }
        .to_owned());
    }
    if let Some(counting) = nts_codegen_common::counting::counted_element(element) {
        return Ok(nts_codegen_common::counting::array_descriptor_name(
            &counting,
        ));
    }
    Ok(descriptor_name(c_type(element, origin)?))
}

/// The descriptor a given element type uses. One per element type, not per
/// array: the descriptor is immutable and says nothing about a particular
/// array's contents.
/// What `nts_array_element` should read out of a slot of this C type.
///
/// The descriptor already carries `size` and `references`, which is enough to
/// *find* an element and not to read one: eight bytes is a `double` or an
/// `int64_t`, and eight bytes is what element narrowing picks for an array that
/// leaves the `i32` range and stays inside the safe integers. So the ambiguity
/// is on the default path rather than an exotic one.
///
/// Every spelling `c_type` can produce for a scalar element is answered here,
/// including the ones narrowing does not currently choose. An unlisted spelling
/// would fall to `NTS_ARRAY_UNKNOWN`, and unknown means the read refuses -- a
/// correct outcome for a runtime that was never taught, and a wrong one for a
/// type this backend can spell perfectly well. Failing to list one would look
/// exactly like the honest case.
fn array_element_kind(element: &str) -> &'static str {
    match element {
        "__int128" => "NTS_ARRAY_BIGINT",
        "NtsValue" => "NTS_ARRAY_VALUE",
        "bool" => "NTS_ARRAY_BOOL",
        "float" | "double" => "NTS_ARRAY_FLOAT",
        "int8_t" | "int16_t" | "int32_t" | "int64_t" => "NTS_ARRAY_INT",
        "uint8_t" | "uint16_t" | "uint32_t" | "uint64_t" => "NTS_ARRAY_UINT",
        _ => "NTS_ARRAY_UNKNOWN",
    }
}

fn descriptor_name(element: &str) -> String {
    format!("__nts_desc_{}", element.replace(' ', "_"))
}

/// The subscript for an element access, with or without a bounds test.
///
/// An unsigned comparison catches a negative index in the same instruction as
/// a too-large one, since a negative wraps to something enormous. Where the
/// analysis proved the index in range, there is no test at all.
fn index_expression(func: &Func, array: ValueId, index: ValueId, checked: bool) -> String {
    slot_expression(func, array, index, checked, false)
}

/// The same, for a **write**, which may extend the array by one.
///
/// `growing` picks `nts_slot_or_grow` over `nts_index`: the same two
/// comparisons inline, and an out-of-line append where they fail by exactly
/// one. `hir::array_write_may_grow` decides when that is asked for, in one
/// place for all three backends.
fn write_slot_expression(func: &Func, array: ValueId, index: ValueId, checked: bool) -> String {
    let growing = checked && nts_core::hir::array_write_may_grow(func, array);
    slot_expression(func, array, index, checked, growing)
}

fn slot_expression(
    func: &Func,
    array: ValueId,
    index: ValueId,
    checked: bool,
    growing: bool,
) -> String {
    if !checked {
        // Proven in range, so the cast is exact whichever representation it
        // arrived in.
        return format!("(uint32_t){}", value_name(index));
    }
    // A view's bound is computed rather than stored, so it has its own pair of
    // helpers. The choice is the receiver's type, exactly as the addressing is.
    let view = matches!(
        func.values[array.0 as usize].ty,
        HirType::Managed(ManagedType::View(_))
    );
    let index_type = &func.value(index).ty;
    let word = if growing {
        nts_core::hir::array_index_fits_word(index_type)
    } else {
        matches!(index_type, HirType::Int { .. })
    };
    if word {
        let helper = match (view, growing) {
            (true, _) => "nts_view_check",
            (false, true) => "nts_check_or_grow",
            (false, false) => "nts_check",
        };
        format!(
            "{helper}({}, (uint32_t){})",
            value_name(array),
            value_name(index)
        )
    } else {
        let helper = match (view, growing) {
            (true, _) => "nts_view_index",
            (false, true) => "nts_slot_or_grow",
            (false, false) => "nts_index",
        };
        format!("{helper}({}, {})", value_name(array), value_name(index))
    }
}

/// Whether a coercion is a no-op because its operand already has that shape.
fn coercion_is_free(func: &Func, coercion: UnOp, operand: ValueId) -> bool {
    let source = &func.values[operand.0 as usize].ty;
    match coercion {
        UnOp::ToInt32 => {
            *source
                == HirType::Int {
                    bits: 32,
                    signed: true,
                }
        }
        UnOp::ToUint32 => {
            *source
                == HirType::Int {
                    bits: 32,
                    signed: false,
                }
        }
        _ => false,
    }
}

/// `Erase` and `Unerase`, which are a tag-and-store and a load.
///
/// Both fail the same way and for the same reason, so they answer together:
/// there is no tag for a reference yet, in either direction.
fn erased_conversion(
    func: &Func,
    op: &nts_core::hir::Op,
    name: &str,
    kind: &OpKind,
    context: &Context<'_>,
) -> Result<String, Diagnostic> {
    let refuse = |ty: &HirType, direction: &str| {
        Diagnostic::error(
            "NTS2008",
            format!(
                "a value of type {ty:?} cannot be {direction} yet; a reference payload needs \
                 retain and release that switch on the tag, and getting that subtly wrong is \
                 silent"
            ),
            op.origin.location,
        )
    };
    match kind {
        OpKind::Erase {
            value,
            absent,
            slots,
        } => {
            let from = &func.value(*value).ty;
            let (tag, field) = erased_tag(from).ok_or_else(|| refuse(from, "erased"))?;
            // A function value held at its signature's type is no closure's own
            // type, so `erased_tag` sees an object; `tags::of_prepared` knows the
            // program's signature faces and answers "function", as `typeof` does.
            let tag = if tag == "NTS_TAG_OBJECT"
                && nts_core::hir::tags::of_prepared(context.program, from)
                    == Some(nts_core::hir::tags::FUNCTION)
            {
                "NTS_TAG_FUNCTION"
            } else {
                tag
            };
            // The payload is one `NtsHeader *` for every reference, because
            // that is what retain, release and the tracer all take. The cast is
            // the same one `nts_retain` needs and for the same reason: a class
            // instance is a header followed by its fields, so the two point at
            // the same address.
            // Through the runtime's constructors rather than a struct literal:
            // the representation is sixteen bytes of tag-beside-payload today
            // and eight NaN-boxed ones tomorrow, and the emitter should not be
            // the second place that has to know which.
            let built = match field {
                // **A null reference is not an object**, and which absence it
                // is cannot be read off the operand's type: `managed<obj>` is
                // the representation of `T`, `T | null` and `T | undefined`
                // alike. `Absent` is the one fact that survives the erasure, and
                // without the test `t?.mid?.leaf === null` answered `false`.
                //
                // `Absent::Impossible` emits no test at all, which is every
                // erase of a reference the program can show is there.
                "reference" if *absent != nts_core::hir::Absent::Impossible => {
                    let empty = if *absent == nts_core::hir::Absent::Null {
                        "nts_value_of_null()"
                    } else {
                        "nts_value_of_undefined()"
                    };
                    format!(
                        "({0} == NULL) ? {empty} : nts_value_of_reference((NtsHeader *){0}, {tag})",
                        value_name(*value)
                    )
                }
                "reference" => format!(
                    "nts_value_of_reference((NtsHeader *){}, {tag})",
                    value_name(*value)
                ),
                // A handle, whose absence is the same question a reference's is.
                "native" if *absent != nts_core::hir::Absent::Impossible => {
                    let empty = if *absent == nts_core::hir::Absent::Null {
                        "nts_value_of_null()"
                    } else {
                        "nts_value_of_undefined()"
                    };
                    format!(
                        "({0} == NULL) ? {empty} : nts_value_of_handle((void *){0}, {tag})",
                        value_name(*value)
                    )
                }
                "native" => format!("nts_value_of_handle((void *){}, {tag})", value_name(*value)),
                "boolean" => format!("nts_value_of_boolean({})", value_name(*value)),
                _ if tag == "NTS_TAG_UNDEFINED" => "nts_value_of_undefined()".to_owned(),
                _ => format!("nts_value_of_number({})", value_name(*value)),
            };
            // What the array's null slots mean, said by the array object
            // itself now that the type that knew is about to be gone. See
            // `OpKind::Erase`'s `slots`.
            // `NULL` is the helper's to ignore, an absent array having no
            // slots, so `absent` needs no test here.
            if *slots == nts_core::hir::Absent::Null {
                return Ok(format!(
                    "nts_array_mark_null_slots((NtsArray *){}); {name} = {built};",
                    value_name(*value)
                ));
            }
            Ok(format!("{name} = {built};"))
        }
        OpKind::Unerase { value, .. } => {
            let (tag, field) = erased_tag(&op.ty).ok_or_else(|| refuse(&op.ty, "read back"))?;
            let read = match field {
                // Checked, unconditionally: a value of another family here is
                // a compiler bug that would hand one object system's pointer to
                // another's release.
                "native" => {
                    let ty = c_type_of(context.program, &op.ty, &op.origin)?;
                    format!("({ty})nts_value_handle({}, {tag})", value_name(*value))
                }
                "reference" => {
                    let ty = c_type_of(context.program, &op.ty, &op.origin)?;
                    let mut reference = format!("nts_value_reference({})", value_name(*value));
                    // An `unknown` holding an array can hold one of any element
                    // kind, so an array of erased values is checked to be one.
                    if op.ty == HirType::Managed(ManagedType::Array(Box::new(HirType::Erased))) {
                        reference = format!("nts_array_of_values((NtsArray *){reference})");
                    }
                    if context.templates && matches!(op.ty, HirType::Managed(ManagedType::Array(_)))
                    {
                        format!("({ty})nts_array_writable((NtsArray *){reference})")
                    } else {
                        format!("({ty}){reference}")
                    }
                }
                "boolean" => format!("nts_value_boolean({})", value_name(*value)),
                _ => format!("nts_value_number({})", value_name(*value)),
            };
            Ok(format!("{name} = {read};"))
        }
        _ => unreachable!("only the two conversions reach here"),
    }
}

/// The tag and union member an erased value uses for a concrete type.
///
/// `None` for anything this cannot erase yet, which today is every reference:
/// a payload that is sometimes a pointer needs retain and release that switch
/// on the tag, and reference counting that is subtly wrong does not announce
/// itself. Refused by name rather than stored and hoped for.
fn erased_tag(ty: &HirType) -> Option<(&'static str, &'static str)> {
    match ty {
        HirType::Float { .. } | HirType::Int { .. } => Some(("NTS_TAG_NUMBER", "number")),
        HirType::Bool => Some(("NTS_TAG_BOOLEAN", "boolean")),
        HirType::Void => Some(("NTS_TAG_UNDEFINED", "number")),
        HirType::Managed(ManagedType::BoxedBigInt) => Some(("NTS_TAG_BIGINT", "reference")),
        HirType::Managed(ManagedType::String) => Some(("NTS_TAG_STRING", "reference")),
        // A symbol answers `"symbol"` to `typeof`, so it carries its own tag --
        // the same reason a closure does, and the reason both sit below the
        // object range rather than inside it.
        HirType::Managed(ManagedType::Symbol) => Some(("NTS_TAG_SYMBOL", "reference")),
        // Every object shares one tag. `typeof` cannot tell two classes apart
        // -- it answers "object" for both -- and which class it is comes from
        // the header the payload points at, which is where the collector and
        // dispatch already look.
        // An array answers "object" to `typeof`, like any other object, and it
        // carries the same header -- so the collector and the refcount reach it
        // through the payload exactly as they reach a class instance.
        // A closure answers `"function"` to `typeof`, so it carries its own
        // tag. Told apart by the id rather than by the layout, because that is
        // all this sees -- see `hir::is_closure_type` for why the synthetic id
        // space is partitioned to make the question answerable here.
        HirType::Managed(ManagedType::Object(ty)) if nts_core::hir::is_closure_type(*ty) => {
            Some(("NTS_TAG_FUNCTION", "reference"))
        }
        // A date and an array buffer answer `"object"` too, and carry the same
        // header, so they join the arm rather than repeat it. Below the
        // closure guard because that one is narrower.
        //
        // A typed array is here for the same reason and arrived late: it was
        // `ManagedType::Array` when this arm was written, so it was covered by
        // accident, and became uncovered the moment it got a variant of its
        // own. `Array.isArray` of a `Uint8Array` in an `unknown` is what found
        // it -- which is to say, nothing found it until a feature needed the
        // one conversion it no longer had.
        HirType::Managed(
            ManagedType::Object(_)
            | ManagedType::Array(_)
            | ManagedType::Template
            | ManagedType::View(_)
            // And a view whose element the declaration did not name, which is
            // the same runtime object with the same tag. Leaving it out would
            // have refused `unknown` of an `ArrayBufferView` -- exactly how the
            // typed view above came to be missing, which is a mistake worth
            // making once.
            | ManagedType::AnyView
            | ManagedType::Date
            | ManagedType::RegExp
            | ManagedType::Buffer
            | ManagedType::DataView
            // A promise too. Its settled value lives in the descriptor's
            // *erased* table, which is what lets the collector follow it only
            // when the tag says there is something to follow -- and none of
            // that is disturbed by a reference to the promise itself being
            // erased, which is an ordinary pointer like the rest of this arm.
            | ManagedType::Promise(_)
            // A `Map` and a `Set` are one struct and one descriptor, told apart
            // by a field rather than by a tag -- so from here they are the same
            // ordinary reference everything else in this arm is.
            | ManagedType::Map(_, _)
            // A table is a map at run time -- one struct, one descriptor, told
            // apart from a `Map` by the compiler and not by anything here.
            | ManagedType::Table(_, _)
            | ManagedType::Set(_),
        ) => Some(("NTS_TAG_OBJECT", "reference")),
        // A counted C library's object: its family's tag in the handle block,
        // which the runtime counts through the family's registration. A C
        // pointer nothing counts has no tag, and stays refused.
        HirType::NativePointer(pointee) => match nts_core::hir::tags::erased_handle_tag(pointee)? {
            nts_core::hir::tags::HANDLE_GOBJECT => Some(("NTS_TAG_HANDLE_GOBJECT", "native")),
            nts_core::hir::tags::HANDLE_OBJC => Some(("NTS_TAG_HANDLE_OBJC", "native")),
            nts_core::hir::tags::HANDLE_COM => Some(("NTS_TAG_HANDLE_COM", "native")),
            nts_core::hir::tags::HANDLE_HOST => Some(("NTS_TAG_HANDLE_HOST", "native")),
            _ => None,
        },
        _ => None,
    }
}

fn c_type(ty: &HirType, origin: &Origin) -> Result<&'static str, Diagnostic> {
    Ok(match ty {
        HirType::PossiblyUndefined(payload) => {
            nts_core::hir::possibly_undefined::Payload::new((**payload).clone())
                .map_err(|_| {
                    Diagnostic::error(
                        "NTS2006",
                        "an optional payload with no native representation",
                        origin.location,
                    )
                })?
                .native_name()
        }
        // `void *` is the one native pointer with a fixed spelling, so it fits a
        // `&'static str` where a named pointee does not: those are built from
        // the layout's own tag and go through `pointer_type`.
        HirType::NativePointer(nts_core::hir::native::Pointee::Void) => "void *",
        // A counted foreign object, stored in an array's slot
        // (`NTS_ARRAY_FOREIGN`): one width for every family, and a read
        // converts to the handle's own pointer type as C does implicitly.
        counted @ HirType::NativePointer(_) if counted.counting().is_some() => "void *",
        HirType::NativePointer(_) => {
            return Err(Diagnostic::error(
                "NTS2006",
                "an opaque pointer needs its declared C pointee name",
                origin.location,
            ));
        }
        HirType::Void => "void",
        HirType::Bool => "bool",
        HirType::Erased => "NtsValue",
        HirType::Float { bits: 32 } => "float",
        HirType::Float { .. } => "double",
        HirType::Int {
            bits: 8,
            signed: true,
        } => "int8_t",
        HirType::Int {
            bits: 8,
            signed: false,
        } => "uint8_t",
        HirType::Int {
            bits: 16,
            signed: true,
        } => "int16_t",
        HirType::Int {
            bits: 16,
            signed: false,
        } => "uint16_t",
        HirType::Int {
            bits: 32,
            signed: true,
        } => "int32_t",
        HirType::Int {
            bits: 32,
            signed: false,
        } => "uint32_t",
        // `bigint`. `__int128` is a clang extension rather than a C type, which
        // is fine here: this backend emits for clang and the runtime is built
        // with it.
        //
        // 128 bits is not arbitrary precision, and the difference is a
        // deliberate, visible boundary rather than a silent one -- a literal
        // that does not fit is refused where it is written. See `lower_bigint`
        // for the whole argument.
        HirType::BigInt => "__int128",
        HirType::Int { signed: true, .. } => "int64_t",
        HirType::Int { signed: false, .. } => "uint64_t",
        // `never` reaching a value position means control got somewhere the type
        // system said it could not.
        HirType::Never => {
            return Err(Diagnostic::error(
                "NTS2002",
                "a value of type `never` reached code generation",
                origin.location,
            ));
        }
        // An array is a pointer to its header; the elements follow it. The
        // element type is not in the C type, because every access already knows
        // it from the HIR and spelling it here would need a struct per element
        // type for no benefit.
        HirType::Managed(ManagedType::Array(_)) => "NtsArray *",
        HirType::Managed(ManagedType::Template) => "const NtsArray *",
        HirType::Managed(ManagedType::String) => "NtsString *",
        HirType::Managed(ManagedType::BoxedBigInt) => "NtsBigIntBox *",
        HirType::Managed(ManagedType::Symbol) => "NtsSymbol *",
        HirType::Managed(ManagedType::Date) => "NtsDate *",
        HirType::Managed(ManagedType::RegExp) => "NtsRegExp *",
        HirType::Managed(ManagedType::Region) => "NtsHeader *",
        HirType::Managed(ManagedType::Buffer) => "NtsBuffer *",
        // One C type for both, because it is one runtime object: `NtsView`
        // carries its element kind in its descriptor, so a declaration that does
        // not name one still points at something that knows. What the missing
        // element costs is the *operations* -- an indexed read has no width to
        // emit -- and those are refused where they are lowered rather than here.
        HirType::Managed(ManagedType::View(_) | ManagedType::AnyView) => "NtsView *",
        HirType::Managed(ManagedType::DataView) => "NtsDataView *",
        // One runtime type whatever it carries. The payload's representation is
        // in the HIR type for the compiler's sake -- it says which
        // `nts_promise_fulfill_*` to emit -- and the C sees a tagged union, so
        // there is nothing per payload to name here.
        HirType::Managed(ManagedType::Promise(_)) => "NtsPromise *",
        // Likewise one runtime type for both, and for both type arguments. The
        // table stores `NtsValue`s whatever the key and value represent as, so
        // a `Map<string, number>` and a `Map<Socket, Buffer>` are the same C
        // type -- what differs is the hash it was built with, which is an
        // argument to the constructor rather than part of the type.
        // One C type for all three: the storage is the same `NtsMap` and a
        // table differs from a map only at a boundary.
        HirType::Managed(
            ManagedType::Map(_, _) | ManagedType::Table(_, _) | ManagedType::Set(_),
        ) => "NtsMap *",
        // An object type is named per program, so it has no `&'static str`
        // spelling. `c_type_of` answers for those; reaching here means a caller
        // asked the question that cannot be answered without the program.
        HirType::Managed(ManagedType::Object(_)) => {
            return Err(Diagnostic::error(
                "NTS2006",
                "an object type needs the program to be named",
                origin.location,
            ));
        }
    })
}

/// One function's signature, used for both its definition and its prototype.
///
/// `static` unless exported, which the globals next door have always been and
/// functions never were. Same argument: a name a program keeps to itself should
/// not become part of the artifact's ABI, and the linker can drop one nothing
/// reads.
///
/// Not a speed change, and it was pursued as one. `accumulate` runs faster
/// through the LLVM backend, which emits `internal` for the same function, so
/// external linkage looked like the reason. It is not -- `tooling/bench` builds
/// with `-flto`, where clang internalizes what nothing outside needs, so this
/// was already happening. Measured before and after: 1.81us and 1.82us.
fn signature(program: &Emission<'_>, func: &Func) -> Result<String, Diagnostic> {
    let returns = return_c_type(program, &func.return_type, &func.origin)?;
    let public = program.source_symbols.is_public(func.name.as_str());
    let mut params = Vec::new();
    for (index, (param, value)) in func.params.iter().zip(parameter_values(func)?).enumerate() {
        let (ty, name) = if index == 0
            && let Some(ty) = program.dispatch_abi.receiver_type(func)
        {
            (ty.to_owned(), "__nts_receiver".to_owned())
        } else {
            (
                c_type_of(program, &param.ty, &param.origin)?,
                parameter_name(index, value),
            )
        };
        params.push(format!("{ty} {name}"));
    }
    for (at, ty) in program
        .dispatch_abi
        .parameters
        .extra(func)
        .iter()
        .enumerate()
    {
        params.push(format!(
            "{} __nts_ignored{at}",
            dispatch_abi::channel_type(program, ty, false, &func.origin)?
        ));
    }
    let signature = format_signature(&program.function(&func.name), &returns, &params, public);
    // Throw-only blocks moved out of a hot function (`cold_regions`): kept
    // out of every caller, so its blocks never rejoin the caller's machine
    // function, and weighed as never run.
    Ok(if program.outlined.contains_key(&func.name) {
        format!("__attribute__((cold, noinline)) {signature}")
    } else {
        signature
    })
}

/// Argument positions locate actual parameter definitions, not arena indices.
/// A binding pattern can emit extraction operations before the next argument.
/// Dead definitions remain in the arena, so unused arguments keep their names.
fn parameter_values(func: &Func) -> Result<Vec<Option<ValueId>>, Diagnostic> {
    func.parameter_values().ok_or_else(|| {
        Diagnostic::error(
            "NTS2006",
            "a parameter has no unique value definition",
            func.origin.location,
        )
    })
}

/// A parameter's C name: its definition's, or -- for one nothing reads, which
/// has no `Param` op -- a name of its own that no value can take.
fn parameter_name(index: usize, value: Option<ValueId>) -> String {
    value.map_or_else(|| format!("__nts_unread{index}"), value_name)
}

fn format_signature(name: &str, returns: &str, params: &[String], public: bool) -> String {
    let visibility = if public { "" } else { "static " };
    let params = if params.is_empty() {
        "void".to_owned()
    } else {
        params.join(", ")
    };
    format!("{visibility}{returns} {name}({params})")
}

/// The C name of a value.
///
/// A parameter definition is the C parameter itself. Its name uses its actual
/// arena index, just like every other value; argument position is independent.
fn value_name(value: ValueId) -> String {
    format!("__nts_v{}", value.0)
}

fn block_label(block: BlockId) -> String {
    format!("__nts_b{}", block.0)
}

/// The string parameters `func` adopts on entry, a library's export's
/// (`nts_codegen_common::product::Product::adopted`).
fn adopted(func: &Func, context: &Context<'_>) -> Vec<ValueId> {
    let public = context.program.source_symbols.is_public(func.name.as_str());
    context.program.product.adopted(func, public)
}

/// The copy an export made of string parameter `value`, NULL when the
/// string was already its runtime's own.
fn adopted_name(value: ValueId) -> String {
    format!("__nts_adopted{}", value.0)
}

/// Emit one function, returning its signature so a declaration can be written.
fn emit_func(
    writer: &mut CodeWriter,
    func: &Func,
    context: &Context<'_>,
) -> Result<String, Diagnostic> {
    let signature = signature(context.program, func)?;
    let cold_copies = ColdCopies::new(func);
    concat::emit_wrappers(writer, func, context, &cold_copies);
    writer.line(&func.origin, format!("{signature} {{"));
    // A library's export is a host's entry: the host can call it before any
    // constructor of the library or the runtime has run, on any thread.
    writer.indent();
    if context.enters && context.program.source_symbols.is_public(func.name.as_str()) {
        writer.line(&func.origin, "__nts_product_entry();");
    }
    // And a host can hand it a string another library's runtime made, which
    // it makes its own runtime's (`Product::adopted`). The test is the
    // runtime's inline `nts_string_adopt`: no call for its own string.
    let adopted = adopted(func, context);
    for &value in &adopted {
        let (name, copy) = (value_name(value), adopted_name(value));
        let adopt = nts_codegen_common::product::ADOPT;
        writer.line(
            &func.origin,
            format!("NtsString *{copy} = {adopt}({name});"),
        );
        writer.line(
            &func.origin,
            format!("if (__builtin_expect({copy} != NULL, 0)) {name} = {copy};"),
        );
    }
    writer.dedent();
    emit_body(writer, func, context, (&cold_copies, &adopted))?;
    writer.line(&func.origin, "}");
    writer.blank(&func.origin);
    Ok(signature)
}

#[expect(clippy::too_many_lines, reason = "over 100 lines once formatted")]
fn emit_body(
    writer: &mut CodeWriter,
    func: &Func,
    context: &Context<'_>,
    (cold_copies, adopted): (&ColdCopies, &[ValueId]),
) -> Result<(), Diagnostic> {
    let order = block_order(func);

    // Every value except the parameters becomes a local. C scoping would not let
    // a value defined in one block be read in another, so they are all declared
    // at the top — where SSA guarantees each is assigned before any use.
    //
    // Declared from the block contents rather than from the value arena, so that
    // a value dead-code elimination dropped does not leave an unused local
    // behind. The arena keeps dead entries on purpose: a `ValueId` is an index
    // into it, and compacting would invalidate every reference in the function.
    let mut declared = rustc_hash::FxHashSet::default();
    for block in &func.blocks {
        declared.extend(block.params.iter().copied());
        declared.extend(block.ops.iter().copied());
    }
    let read = values_read(func);

    // A call whose result nobody reads is emitted as a bare statement, so it has
    // nothing to declare. `c.advance();` written for its effect is exactly that,
    // and a local assigned by nobody is `-Wunused-variable`. A convert nobody
    // reads in C is not emitted at all (`operands_in_c`).
    declared.retain(|value| {
        read.contains(value)
            || !matches!(
                func.values[value.0 as usize].kind,
                OpKind::ClosureStatic
                    | OpKind::DispatchSlot(_)
                    | OpKind::Call { .. }
                    | OpKind::NativeMalloc { .. }
                    | OpKind::ArrayGet { .. }
                    | OpKind::Convert(_)
                    | OpKind::NativeStringView { .. }
                    | OpKind::RefusedString
            )
    });

    // A parameter nothing reads is an error under -Werror, and constant folding
    // produces them for real: `fixed(scale: 8) { return scale * scale }` folds
    // to `64` and stops looking at its argument. The signature still has to
    // match, so the parameter stays and is discarded explicitly.
    writer.indent();
    for (index, (param, id)) in func.params.iter().zip(parameter_values(func)?).enumerate() {
        if index == 0
            && let Some(receiver) = context.program.dispatch_abi.receiver_type(func)
        {
            if let Some(id) = id.filter(|id| read.contains(id)) {
                let ty = c_type_of(context.program, &param.ty, &param.origin)?;
                writer.line(
                    &param.origin,
                    format!("{ty} {} = ({ty})__nts_receiver;", value_name(id)),
                );
            } else {
                writer.line(&param.origin, format!("(void)({receiver})__nts_receiver;"));
            }
        } else if id.is_none_or(|id| !read.contains(&id)) {
            writer.line(
                &param.origin,
                format!("(void){};", parameter_name(index, id)),
            );
        }
    }
    for (at, _) in context
        .program
        .dispatch_abi
        .parameters
        .extra(func)
        .iter()
        .enumerate()
    {
        writer.line(&func.origin, format!("(void)__nts_ignored{at};"));
    }
    writer.dedent();

    writer.indent();
    // The operations a block holds: the arena keeps the ones a fold pruned
    // with their block, and nothing names their storage.
    let held: rustc_hash::FxHashSet<ValueId> = func
        .blocks
        .iter()
        .flat_map(|block| block.ops.iter().copied())
        .collect();
    let census = context.program.census;
    let mut frames = FrameSlots::default();
    for (index, op) in func.values.iter().enumerate() {
        let value = ValueId(u32::try_from(index).unwrap_or(0));
        let name = value_name(value);
        // A parameter is already declared by the signature, a value nothing
        // reads was dropped by dead-code elimination, and an operation that
        // produces nothing has nothing to hold — `void v4;` is not a variable.
        // A string built in the frame needs room for its code units, and the
        // statement names that room whether or not anything reads the result --
        // so the storage is declared on the strength of the *frame* rather than
        // of the value, above the skip below.
        //
        // Reachable since `for (const c of s)` existed: constant folding turns
        // `c.length` on a literal into a number, the slice becomes a call
        // nobody reads, and the assignment is dropped while the frame it writes
        // into is still named.
        //
        // **Only for a call a block holds.** A call in an arm a fold pruned --
        // the TypeScript side of a `Provided` question the target answers with
        // its kernel, as `String#json`'s escape loop is on C -- is never
        // emitted, and its frame was an unused variable `-Werror` refused.
        if let OpKind::Call {
            frame: Some(units), ..
        } = op.kind
            && held.contains(&value)
        {
            frames.declare(
                writer,
                &op.origin,
                format!("{name}_frame"),
                format!("NTS_FRAME_STRING({units}) {name}_frame;"),
                census.map(|sites| sites.operation(func, value).result),
            );
        }
        if census.is_some()
            && held.contains(&value)
            && matches!(op.kind, OpKind::PromiseSubscribe { .. })
        {
            frames.declare(
                writer,
                &op.origin,
                format!("{name}_task"),
                format!("NtsTask {name}_task;"),
                Some(0),
            );
        }
        if matches!(op.kind, OpKind::Param(_))
            || matches!(op.ty, HirType::Void)
            || !declared.contains(&value)
            || cold_copies.number(value).is_some()
        {
            continue;
        }
        let ty = c_type_of(context.program, &op.ty, &op.origin)?;
        if let OpKind::NativeLocal { count } = op.kind
            && let HirType::NativePointer(element) = &op.ty
        {
            frames.declare(
                writer,
                &op.origin,
                format!("{name}_storage"),
                format!("{} {name}_storage[{count}];", element.c_type()),
                census.map(|_| 0),
            );
        }
        if matches!(op.kind, OpKind::StringFragment { .. }) {
            frames.declare(
                writer,
                &op.origin,
                format!("{name}_storage"),
                format!("NtsStringFragment {name}_storage;"),
                census.map(|_| 0),
            );
        }
        // An object that does not escape lives here rather than on the heap, so
        // it needs storage as well as a pointer to it. Declared with the other
        // locals, which means one slot per allocation site rather than one per
        // execution of it -- correct precisely because nothing outlives the
        // iteration that made it.
        // A block's frame slot, beside the frame objects: see
        // `OpKind::NativeBlock`.
        if let OpKind::NativeBlock { .. } = op.kind {
            frames.declare(
                writer,
                &op.origin,
                format!("{name}_block"),
                format!("struct __nts_block {name}_block;"),
                census.map(|_| 0),
            );
        }
        if let OpKind::ObjectNew { frame: true } = op.kind {
            let layout = layout_of(context.program, &op.ty, &op.origin)?;
            frames.declare(
                writer,
                &op.origin,
                format!("{name}_frame"),
                format!("{} {name}_frame;", object_type_name(layout)),
                census.map(|sites| sites.operation(func, value).result),
            );
        }
        writer.line(&op.origin, format!("{ty} {name};"));
    }

    declare_scratches(writer, func, context)?;
    // A string's header, loaded once before a loop for the loop's reads of it
    // (`hir::string_units`).
    if let Some(views) = context.program.string_views.of(func) {
        for at in 0..views.views.len() {
            writer.line(&func.origin, format!("NtsUnits {};", units_name(at)));
        }
    }
    if census.is_some() {
        writer.line(
            &func.origin,
            "uint64_t __nts_census_scope = nts_census_site(UINT64_C(0));",
        );
    }
    writer.dedent();

    // Only blocks something actually jumps to need a label, and an unreferenced
    // label is a warning in every C compiler worth using. "Actually" is the load-
    // bearing word: a jump to the next block in this order emits no `goto`, so
    // the successor edge exists in the HIR and no label is needed for it. This
    // has to mirror the rule in `emit_terminator` exactly or the two disagree.
    let mut targeted = rustc_hash::FxHashSet::default();
    for (position, block) in order.iter().enumerate() {
        let next = order.get(position + 1).copied();
        match &func.blocks[block.0 as usize].terminator {
            Terminator::Jump { target, .. } if next == Some(*target) => {}
            terminator => targeted.extend(terminator.successors()),
        }
    }

    for (position, block) in order.iter().enumerate() {
        let next = order.get(position + 1).copied();
        emit_block(
            writer,
            func,
            *block,
            next,
            (targeted.contains(block), cold_copies, adopted),
            context,
            &frames,
        )?;
    }
    Ok(())
}

fn emit_block(
    writer: &mut CodeWriter,
    func: &Func,
    block: BlockId,
    next: Option<BlockId>,
    (labelled, cold_copies, adopted): (bool, &ColdCopies, &[ValueId]),
    context: &Context<'_>,
    frames: &FrameSlots<'_>,
) -> Result<(), Diagnostic> {
    let record = &func.blocks[block.0 as usize];
    let cold = cold_copies.blocks[block.0 as usize].then_some(cold_copies);
    let origin = func
        .values
        .get(record.ops.first().map_or(0, |v| v.0 as usize))
        .map_or_else(|| func.origin.clone(), |op| op.origin.clone());

    if labelled {
        writer.line(&origin, format!("{}:;", block_label(block)));
    }
    writer.indent();

    let mut suspension_slots = FrameSlots::default();
    for &value in &record.ops {
        if cold_copies.number(value).is_some() {
            continue;
        }
        let op = func.value(value);
        let sites = context
            .program
            .census
            .map_or(0, |census| census.operation(func, value).packed());
        if sites != 0 {
            writer.line(
                &op.origin,
                format!("(void)nts_census_site(UINT64_C({sites}));"),
            );
        }
        if context.program.census.is_some()
            && let OpKind::Suspend { frame, resume, .. } = &op.kind
        {
            let slot = format!("{}_task", value_name(value));
            let resume = context.program.function(resume);
            let frame = value_name(*frame);
            suspension_slots.declare(
                writer,
                &op.origin,
                slot.clone(),
                format!("NtsTask {slot} = {{ &{resume}, 0, {frame} }};"),
                Some(0),
            );
        }
        emit_op(writer, func, value, context, cold)?;
        if sites != 0 {
            writer.line(&op.origin, "(void)nts_census_site(UINT64_C(0));");
        }
    }
    if let Some(views) = context.program.string_views.of(func) {
        for &at in views.at_end(block) {
            load_units(writer, func, context, views, at);
        }
    }
    if matches!(record.terminator, Terminator::Return(_)) {
        // Every way out of an export releases what it adopted on entry; a
        // throw leaves through a return too, with the throw pending.
        for &value in adopted {
            let copy = adopted_name(value);
            writer.line(
                &origin,
                format!(
                    "if (__builtin_expect({copy} != NULL, 0)) nts_release((NtsHeader *){copy});"
                ),
            );
        }
    }
    if context.program.census.is_some() && matches!(record.terminator, Terminator::Return(_)) {
        suspension_slots.release(writer);
        frames.release(writer);
        writer.line(&origin, "(void)nts_census_site(__nts_census_scope);");
    } else if !suspension_slots.0.is_empty() {
        return Err(Diagnostic::error(
            "NTS2007",
            "a suspension task must leave its frame at a return",
            origin.location,
        ));
    }
    emit_terminator(writer, func, block, next, &origin, context);

    writer.dedent();
    Ok(())
}

/// The local holding view `at`'s loads.
fn units_name(at: usize) -> String {
    format!("__nts_units{at}")
}

/// Load view `at` of `views`: the string's data pointer, length and width.
/// A string stored inline has its units right after its header, which is an
/// address and not a load.
fn load_units(
    writer: &mut CodeWriter,
    func: &Func,
    context: &Context<'_>,
    views: &nts_core::hir::string_units::FuncViews,
    at: usize,
) {
    let string = views.views[at].string;
    let helper = if context.program.inline_strings.contains(func, string) {
        "nts_inline_units"
    } else {
        "nts_units"
    };
    writer.line(
        &func.values[string.0 as usize].origin,
        format!("{} = {helper}({});", units_name(at), value_name(string)),
    );
}

#[derive(Default)]
struct FrameSlots<'a>(Vec<FrameSlot<'a>>);

struct FrameSlot<'a> {
    name: String,
    origin: &'a Origin,
    site: u32,
}

impl<'a> FrameSlots<'a> {
    fn declare(
        &mut self,
        writer: &mut CodeWriter,
        origin: &'a Origin,
        name: String,
        declaration: String,
        site: Option<u32>,
    ) {
        writer.line(origin, declaration);
        if let Some(site) = site {
            let slot = FrameSlot { name, origin, site };
            slot.hook(writer, true);
            self.0.push(slot);
        }
    }

    fn release(&self, writer: &mut CodeWriter) {
        for slot in &self.0 {
            slot.hook(writer, false);
        }
    }
}

impl FrameSlot<'_> {
    fn hook(&self, writer: &mut CodeWriter, entering: bool) {
        let Self { name, origin, site } = self;
        writer.line(
            origin,
            format!(
                "nts_census_frame(&{name}, {site}, sizeof {name}, {});",
                u32::from(entering)
            ),
        );
    }
}

/// The C spelling of a binary operation.
fn binary_text(
    func: &Func,
    op: &nts_core::hir::Op,
    name: &str,
    bin: BinOp,
    lhs: ValueId,
    rhs: ValueId,
    (exact, inline_operands): (bool, u32),
) -> String {
    // A bitwise operator's operands are always coercion results — the lowering
    // guarantees it — so they hold int32 values whatever their representation
    // says. When specialization did not give them an integer type, the
    // arithmetic still has to happen in integers, so it is spelled with casts
    // around it. Those casts are exactly the cost the analysis removes.
    //
    // A `bigint` is the exception at both ends. It is already exact, and it is
    // 128 bits wide: narrowing it to `int32_t` or returning it through a
    // `double` would each throw away most of it. So it counts as integral here,
    // and the cast below leaves it alone.
    let integral = holds_an_integer(&op.ty);
    // Cast decided per *operand*, from its own type. Deciding it from the
    // result's would emit `v14 | v15` with `v15` a double, which is not C.
    // **`(int32_t)x` on a double is not `ToInt32(x)`.**
    //
    // Every bitwise operator here --- `&`, `|`, `^` and the three shifts ---
    // takes its operands as `int32_t`, and JavaScript defines them through
    // `ToInt32`/`ToUint32`, which wrap modulo 2^32. C's conversion is
    // *undefined* for a double outside the `int32_t` range, so
    //
    //     "".codePointAt(0) ?? (-1 >>> 4)
    //
    // answered 0 where node says 268435455: the shift's operand had reached
    // here as a double holding 4294967295, and `(int32_t)4294967295.0` is not a
    // number C promises anything about.
    //
    // `nts_to_uint32` is ECMAScript's own conversion, and casting its
    // `uint32_t` to `int32_t` gives the bits the helpers want --- ToInt32 and
    // ToUint32 differ in signedness alone and agree bit for bit.
    //
    // An operand already narrowed to `i32` is passed through, which is why this
    // was so hard to see: `-1 >>> 4` on its own is folded to a constant, and
    // giving the specializer a *second* site that computes it is enough to
    // narrow the first --- so the bug disappeared whenever the reduction added
    // a direct shift to check the arithmetic.
    //
    // **A `bool` is passed through too.** It is already 0 or 1, which is what
    // ToInt32 makes of `false` and `true`; sent to `nts_to_uint32` it was
    // promoted to a double and converted back, twice per `or` of two tests --
    // `?? 1` over a call's absence is one -- and with the loop's other
    // conversions gone that round trip was what `optional-chain`'s loop
    // waited on (an integer accumulator alone 2.1x, both together 4.8x, on
    // the emitted C hand-edited).
    let cast = |value: ValueId| {
        if matches!(
            func.values[value.0 as usize].ty,
            HirType::Int { .. } | HirType::BigInt | HirType::Bool
        ) {
            value_name(value)
        } else {
            format!("(int32_t)nts_to_uint32({})", value_name(value))
        }
    };
    let wrap = |text: String| {
        if integral {
            format!("{name} = {text};")
        } else {
            format!("{name} = (double)({text});")
        }
    };

    // Shifts are not C operators here. JavaScript masks the count to five bits,
    // where C leaves a shift by 32 or more undefined; `<<` on a negative signed
    // operand is undefined in C and defined in JavaScript. Each goes through a
    // helper that spells the real rule.
    // The shift helpers spell JavaScript's rule for a *number*: the count is
    // masked to five bits and the operands are int32. A `bigint` has neither
    // rule -- the lowering skipped the `ToInt32` pair for it -- but it does not
    // get C's operator either, because a negative count reverses the direction
    // and C leaves both directions undefined for a count past the width. Its
    // helpers saturate downward and refuse upward results past signed 128 bits.
    if let Some(text) = shift_text(func, op, bin, lhs, rhs, &wrap, &cast) {
        return text;
    }

    if op.ty == HirType::BigInt
        && let Some(text) = checked_bigint_text(name, bin, lhs, rhs)
    {
        return text;
    }

    // A comparison against the absent reference is a comparison of addresses,
    // whatever the other side is. It has to come before the string rule below:
    // `s === null` is a question about the pointer, and answering it by reading
    // through the pointer would read through the null one.
    if let Some(text) = null_comparison(func, op, name, (bin, lhs, rhs)) {
        return text;
    }

    // After the null rule, which answers `x === null` for an erased `x` as a
    // question about absence, and before the string one, whose test is the
    // *static* type being a string and so would not fire for an erased side.
    if let Some(text) = erased_comparison(func, name, bin, lhs, rhs) {
        return text;
    }
    if let Some(text) = string_comparison(func, name, bin, lhs, rhs, inline_operands) {
        return text;
    }

    // After the string rule, which compares by value, and after the null one:
    // both of those are references too, and this would answer them by address.
    if let Some(text) = reference_comparison(func, name, bin, lhs, rhs) {
        return text;
    }

    let operator = match bin {
        BinOp::Add => "+",
        BinOp::Sub => "-",
        BinOp::Mul => "*",
        BinOp::Div => "/",
        BinOp::Rem => "%",
        BinOp::BitAnd => "&",
        BinOp::BitOr => "|",
        BinOp::BitXor => "^",
        BinOp::Lt => "<",
        BinOp::Le => "<=",
        BinOp::Gt => ">",
        BinOp::Ge => ">=",
        BinOp::Eq => "==",
        BinOp::Ne => "!=",
        // Every shift went to a helper above except `>>>` on a bigint, which
        // is a TypeError in JavaScript and is rejected by the typechecker long
        // before this. Reachable in this `match`, unreachable from a program.
        BinOp::Shl | BinOp::Shr | BinOp::UShr => {
            unreachable!("`>>>` on a bigint is a type error and does not arrive")
        }
        // Not `fmin`/`fmax`: those return the non-NaN operand where JavaScript
        // returns NaN, and disagree about the two zeroes.
        BinOp::Min | BinOp::Max => {
            // Two integers cannot be NaN and have no second zero, so the whole
            // reason the helper exists is absent and a comparison will do.
            let both_integers = matches!(func.values[lhs.0 as usize].ty, HirType::Int { .. })
                && matches!(func.values[rhs.0 as usize].ty, HirType::Int { .. });
            if both_integers {
                let test = if matches!(bin, BinOp::Min) { "<" } else { ">" };
                return format!(
                    "{name} = {0} {test} {1} ? {0} : {1};",
                    value_name(lhs),
                    value_name(rhs)
                );
            }
            let helper = if matches!(bin, BinOp::Min) {
                "nts_min"
            } else {
                "nts_max"
            };
            return wrap(format!(
                "{helper}({}, {})",
                value_name(lhs),
                value_name(rhs)
            ));
        }
        BinOp::Concat => {
            return format!(
                "{name} = nts_concat({}, {});",
                value_name(lhs),
                value_name(rhs)
            );
        }
    };

    if matches!(bin, BinOp::BitAnd | BinOp::BitOr | BinOp::BitXor) {
        return wrap(format!("{} {operator} {}", cast(lhs), cast(rhs)));
    }

    if let Some(text) = float_remainder(func, op, name, bin, lhs, rhs) {
        return text;
    }

    // Plain signed arithmetic only where core proved the result fits
    // (`Func::exact`); everything else wraps, as `| 0` defines.
    if !exact && let Some(text) = wrapping_arithmetic(op, name, bin, operator, lhs, rhs) {
        return text;
    }

    format!(
        "{name} = {} {operator} {};",
        value_name(lhs),
        value_name(rhs)
    )
}

/// `%` with a number result.
///
/// `%` is integer-only in C, and on doubles it is `fmod` -- which is not an
/// approximation of JavaScript's remainder but exactly it: ECMAScript defines
/// `%` as truncated division with the sign of the dividend, and so does C99.
/// `-4 % 2` is `-0` on both sides, and `x % 0` is NaN on both.
///
/// Specialization turns most of these into an integer `%` first, where the two
/// are also the same operation. This is what is left: a remainder over values
/// the analysis could not prove whole -- or over two that are, whose result is
/// a number because it can be NaN or `-0`. That one is the integers' remainder
/// and three tests, an order of magnitude cheaper than `fmod`.
fn float_remainder(
    func: &Func,
    op: &nts_core::hir::Op,
    name: &str,
    bin: BinOp,
    lhs: ValueId,
    rhs: ValueId,
) -> Option<String> {
    if let Some((a, b)) = nts_core::hir::specialize::integral_remainder(func, op) {
        return Some(format!(
            "{name} = nts_rem_i32({}, {});",
            value_name(a),
            value_name(b)
        ));
    }
    (matches!(bin, BinOp::Rem) && matches!(op.ty, HirType::Float { .. }))
        .then(|| format!("{name} = fmod({}, {});", value_name(lhs), value_name(rhs)))
}

/// Checked signed bigint arithmetic. The builtins expose the carry without
/// paying for a runtime call unless the exact result leaves the domain.
fn checked_bigint_text(name: &str, bin: BinOp, lhs: ValueId, rhs: ValueId) -> Option<String> {
    let left = value_name(lhs);
    let right = value_name(rhs);
    let intrinsic = match bin {
        BinOp::Add => "add",
        BinOp::Sub => "sub",
        BinOp::Mul => "mul",
        BinOp::Div => {
            return Some(format!(
                "if ({left} == NTS_BIGINT_MIN && {right} == -1) nts_bigint_overflow();\n\
                 {name} = {left} / {right};"
            ));
        }
        // C's % shares division's undefined min/-1 case, but the exact
        // remainder is representable and must answer zero.
        BinOp::Rem => {
            return Some(format!(
                "{name} = {left} == NTS_BIGINT_MIN && {right} == -1 ? 0 : {left} % {right};"
            ));
        }
        _ => return None,
    };
    Some(format!(
        "if (__builtin_{intrinsic}_overflow({left}, {right}, &{name})) nts_bigint_overflow();"
    ))
}

/// A shift, which is a helper call rather than a C operator.
///
/// JavaScript masks the count to five bits, where C leaves a shift by 32 or
/// more undefined; `<<` on a negative signed operand is undefined in C and
/// defined in JavaScript. Each goes through a helper that spells the real rule.
///
/// A `bigint` has neither rule -- the lowering skipped the `ToInt32` pair for it
/// -- but it does not get C's operator either, because a negative count
/// reverses the direction and C leaves both directions undefined for a count
/// past the width. Its helpers saturate downward and refuse upward results
/// past signed 128 bits.
///
/// `None` where the operator is not a shift, which is the caller's signal to
/// carry on.
fn shift_text(
    func: &Func,
    op: &nts_core::hir::Op,
    bin: BinOp,
    lhs: ValueId,
    rhs: ValueId,
    wrap: &impl Fn(String) -> String,
    cast: &impl Fn(ValueId) -> String,
) -> Option<String> {
    let wide = matches!(func.values[lhs.0 as usize].ty, HirType::BigInt);
    let helper = match (wide, bin) {
        (false, BinOp::Shl) => "nts_shl",
        (false, BinOp::Shr) => "nts_shr",
        (false, BinOp::UShr) => "nts_ushr",
        (true, BinOp::Shl) => "nts_bigint_shl",
        (true, BinOp::Shr) => "nts_bigint_shr",
        _ => return None,
    };
    // Cast to the slot the result goes in. `nts_ushr` answers a `uint32_t` --
    // `>>>` is defined to -- and the slot is an `int32_t`, so C narrowed it
    // silently. That is safe only because a shift by one or more clears the top
    // bit, which is an argument nobody had written down; `x >>> 0` is the case
    // it does not cover. Saying it makes the one place that has to think about
    // it visible.
    //
    // A shift's result is a scalar, so `c_type` answers it without the program;
    // if it somehow could not, the unannotated call is what this emitted before
    // and is no worse.
    let slot = c_type(&op.ty, &op.origin).unwrap_or("");
    Some(wrap(format!(
        "({slot}){helper}({}, {})",
        cast(lhs),
        cast(rhs)
    )))
}

/// Integer `+`, `-` and `*`, wrapped the way JavaScript defines them.
///
/// Signed overflow is undefined in C and *defined* in JavaScript, where
/// `(a + b) | 0` wraps modulo 2^32.
///
/// Specialization narrows an accumulator to `int32_t` wherever the values are
/// whole, which is not the same as proving the sum fits -- and a plain C
/// operator then tells clang the overflow cannot happen. It happens:
/// `total = (total + step.value) | 0` over a long enough walk passed `INT32_MAX`
/// and the program answered 3221225471 where node answers -1073741825. The same
/// thirty-two bits, read as unsigned, because the optimizer had been given a
/// promise the program does not keep.
///
/// Wrapped through the unsigned counterpart, which is defined, and cast back --
/// exactly the spelling `benchmarks/cases/accumulate`'s hand-written reference
/// uses, with a comment there saying the wrapping *is* the semantics. The C
/// emitted here is now held to the standard the reference is held to.
///
/// Only `+`, `-` and `*`. Division and remainder do not wrap, comparison does
/// not produce an integer, and the bitwise operators are answered before this.
///
/// The LLVM backend needs no equivalent: its `add` carries no `nsw`, so it
/// wraps by definition. Where core proved the result fits its type
/// (`Func::exact`), this writes the plain operator instead.
fn wrapping_arithmetic(
    op: &nts_core::hir::Op,
    name: &str,
    bin: BinOp,
    operator: &str,
    lhs: ValueId,
    rhs: ValueId,
) -> Option<String> {
    let HirType::Int { bits, signed: true } = op.ty else {
        return None;
    };
    if !matches!(bin, BinOp::Add | BinOp::Sub | BinOp::Mul) {
        return None;
    }
    if bits == 32 {
        // Unsigned arithmetic supplies the modulo bits. Copying those bits
        // avoids C's implementation-defined unsigned-to-signed conversion.
        return Some(format!(
            "{{ uint32_t __nts_wrapped = (uint32_t){} {operator} (uint32_t){}; memcpy(&{name}, &__nts_wrapped, sizeof({name})); }}",
            value_name(lhs),
            value_name(rhs)
        ));
    }
    Some(format!(
        "{name} = (int{bits}_t)((uint{bits}_t){} {operator} (uint{bits}_t){});",
        value_name(lhs),
        value_name(rhs)
    ))
}

/// Whether a bitwise result can be written without going through a `double`.
///
/// `Bool` counts. `a || b` lowers to a bitwise or of two comparisons, and
/// leaving it out sent the result through a `double` on its way into a `bool`
/// -- `(double)((int32_t)v31 | (int32_t)v33)` in a condition, so a float
/// compare where an integer test would do. Twenty-eight of those across the
/// examples, found by compiling the generated C with `-Wconversion`, which is a
/// question nothing had asked it before.
fn holds_an_integer(ty: &HirType) -> bool {
    matches!(ty, HirType::Int { .. } | HirType::BigInt | HirType::Bool)
}

/// The C spelling of a unary operation.
fn unary_text(
    func: &Func,
    name: &str,
    un: UnOp,
    operand: ValueId,
    result: &HirType,
    origin: &Origin,
) -> Result<String, Diagnostic> {
    // Integer arithmetic happens in the type of the *result*, not of the
    // operand, and the two differ exactly where it matters. The analysis widens
    // `-x` and `Math.abs(x)` on an `i32` to `i64` precisely because
    // `-INT32_MIN` does not fit; negating first and widening after is signed
    // overflow, which is undefined and which in practice yields `INT32_MIN`
    // again -- the one input `Math.abs` exists to handle. Differential testing
    // against node found it as `Math.abs(-2147483648)`.
    let widen = |value: ValueId| -> Result<String, Diagnostic> {
        if matches!(result, HirType::Int { .. }) {
            Ok(format!(
                "({}){}",
                c_type(result, origin)?,
                value_name(value)
            ))
        } else {
            Ok(value_name(value))
        }
    };

    Ok(match un {
        UnOp::Neg if *result == HirType::BigInt => format!(
            "if (__builtin_sub_overflow((__int128)0, {}, &{name})) nts_bigint_overflow();",
            value_name(operand)
        ),
        UnOp::Neg => format!("{name} = -{};", widen(operand)?),
        // IEEE-754 requires a correctly rounded square root, so C's is
        // JavaScript's -- on every input, including the negatives where both
        // are NaN and the negative zero both return unchanged.
        UnOp::Sqrt => format!("{name} = sqrt({});", value_name(operand)),
        UnOp::Not => format!("{name} = !{};", value_name(operand)),
        UnOp::Truthy => {
            // An integer is truthy exactly when it is non-zero, and `!= 0` says
            // so. A double additionally has to exclude NaN, which is falsy and
            // which `!= 0` would call true — every comparison with a NaN is
            // false, including the inequality.
            //
            // A reference is truthy when it is present, except that an *empty
            // string* is falsy in JavaScript however present it is. An array or
            // an object is truthy whatever it holds, including an empty one:
            // `if ([])` runs.
            match &func.values[operand.0 as usize].ty {
                HirType::Managed(ManagedType::String) => format!(
                    "{name} = {0} != 0 && {0}->length != 0;",
                    value_name(operand)
                ),
                // An integer, a `bigint` and a reference are all "not the zero
                // value". A `bigint` reached the double rule below and emitted
                // `isnan` on an `__int128`, which is not C -- it has no NaN to
                // exclude, being an exact integer, and `0n` is its only falsy
                // value.
                HirType::Int { .. }
                | HirType::BigInt
                | HirType::Managed(_)
                | HirType::NativePointer(_) => {
                    format!("{name} = {} != 0;", value_name(operand))
                }
                // An erased value carries which of those it is, so the rule is
                // a switch on the tag rather than a comparison. In the runtime,
                // because spelling it inline would put the whole of JavaScript
                // truthiness at every site that tests one.
                HirType::Erased => {
                    format!("{name} = nts_value_truthy({});", value_name(operand))
                }
                _ => format!("{name} = ({0} != 0.0) && !isnan({0});", value_name(operand)),
            }
        }
        UnOp::Floor | UnOp::Ceil | UnOp::Trunc | UnOp::Round | UnOp::Abs => {
            // An integer is already rounded, and taking its magnitude is a
            // comparison rather than a library call.
            let already_integral =
                matches!(func.values[operand.0 as usize].ty, HirType::Int { .. });
            if already_integral {
                return Ok(match un {
                    UnOp::Abs => {
                        let wide = widen(operand)?;
                        format!("{name} = {wide} < 0 ? -{wide} : {wide};")
                    }
                    _ => format!("{name} = {};", widen(operand)?),
                });
            }
            let call = match un {
                UnOp::Floor => "floor",
                UnOp::Ceil => "ceil",
                UnOp::Trunc => "trunc",
                UnOp::Abs => "fabs",
                // C's `round` rounds a half away from zero; JavaScript rounds it
                // toward positive infinity, so `Math.round(-1.5)` is `-1` and
                // `round(-1.5)` is `-2`.
                _ => "nts_round",
            };
            // Rounding in doubles and converting after, never the other way
            // round: `(int32_t)-3.7` is `-3` and `floor(-3.7)` is `-4`.
            // The cast is to the result's own width. Hardcoding `int32_t` here
            // truncated a `floor` whose range the analysis had already widened
            // past 32 bits.
            if matches!(result, HirType::Int { .. }) {
                return Ok(format!(
                    "{name} = ({}){call}({});",
                    c_type(result, origin)?,
                    value_name(operand)
                ));
            }
            format!("{name} = {call}({});", value_name(operand))
        }
        UnOp::ToInt32 | UnOp::ToUint32 => {
            // A value already in the target representation needs no coercion,
            // and that is the common case: integer code writing `x | 0` on
            // something already proven an integer.
            if coercion_is_free(func, un, operand) {
                return Ok(format!("{name} = {};", value_name(operand)));
            }

            // An *integer* of some other width is a truncation, which C spells
            // as a cast through the unsigned type of the target — exactly
            // ToInt32's "reduce modulo 2^32, reinterpret signed", and one
            // instruction. Only a genuine double needs the total, wrapping,
            // fmod-based helper, and reaching for it on an `int64_t` operand
            // costs a conversion to double and a library call in the loop body
            // that the whole analysis existed to speed up.
            if matches!(func.values[operand.0 as usize].ty, HirType::Int { .. }) {
                return Ok(match un {
                    UnOp::ToInt32 => {
                        format!("{name} = (int32_t)(uint32_t){};", value_name(operand))
                    }
                    _ => format!("{name} = (uint32_t){};", value_name(operand)),
                });
            }

            let helper = if matches!(un, UnOp::ToInt32) {
                "nts_to_int32"
            } else {
                "nts_to_uint32"
            };
            format!("{name} = {helper}({});", value_name(operand))
        }
    })
}

/// Allocation and field or element access: the operations that go through a
/// managed object's header.
/// Prepare an object that lives in the frame rather than on the heap.
///
/// The storage is a local declared with the others; this fills in what the
/// allocator would have. The descriptor because anything that reads an object
/// reads it there, and the count as `NTS_IMMORTAL` so that a retain or release
/// which somehow reaches a frame object is a no-op rather than `free` on a stack
/// address.
///
/// Every field starts zero, as it does in `nts_object_new`. This includes scalar
/// fields such as a captured binding's `ready` flag, not just references. A frame
/// slot is reused by every execution of the site that declares it, so on the second
/// pass through a loop it holds the pointers the first pass released -- and the
/// compiler emits a release of each reference field where the object ends.
/// Zeroing is what makes that release read a null rather than a pointer to
/// memory that is gone, on any path where a field was not written.
///
/// Clearing happens at the allocation site on every execution, rather than only
/// when the function's frame storage is declared. Clang can remove zeroes that
/// are overwritten before a read.
fn start_frame_object(
    writer: &mut CodeWriter,
    origin: &Origin,
    name: &str,
    descriptor: &str,
    layout: &nts_core::hir::Layout,
) {
    writer.line(
        origin,
        format!("{name}_frame.header.descriptor = &{descriptor};"),
    );
    writer.line(
        origin,
        format!("{name}_frame.header.reserved = NTS_IMMORTAL;"),
    );
    writer.line(origin, format!("{name}_frame.header.flags = 0;"));
    // Typed stores let clang discard defaults overwritten by constructors.
    // A whole-struct memset can retain a wide store spanning those fields and
    // padding, even when the fields are written immediately afterwards.
    for (at, field) in layout.fields.iter().enumerate() {
        let zero = if field.ty == HirType::Erased {
            // Match the heap's zero memory: undefined's tag and payload are
            // both zero. Aggregate initialization spells that storage value.
            "(NtsValue){0}"
        } else {
            "0"
        };
        writer.line(
            origin,
            format!("{name}_frame.{} = {zero};", c_member_at(layout, at)),
        );
    }
}

/// The two operations `hir::suspend` deals in.
///
/// `Await` never reaches here: the pass rewrites every one away, so arriving
/// with one means an `async` function was transformed by nobody, and there is
/// no C for "stop here and come back later".
fn suspension(
    op: &nts_core::hir::Op,
    name: &str,
    program: &Emission<'_>,
) -> Result<String, Diagnostic> {
    match &op.kind {
        // `drop` is null: the frame is released by the resumption that runs it,
        // and a task the queue discards instead is one the runtime never had --
        // `nts_promise_subscribe` is the only path in, and it either keeps the
        // task or hands it to the microtask queue.
        OpKind::Suspend {
            promise,
            frame,
            resume,
        } => {
            let task = if program.census.is_some() {
                format!("{name}_task")
            } else {
                format!(
                    "(NtsTask){{ &{}, 0, {} }}",
                    program.function(resume),
                    value_name(*frame)
                )
            };
            Ok(if let Some(promise) = promise {
                format!("nts_promise_subscribe({}, {task});", value_name(*promise))
            } else {
                // An already available value resumes directly on the queue.
                format!("nts_enqueue_microtask({task});")
            })
        }
        _ => Err(Diagnostic::error(
            "NTS2007",
            "an `await` reached code generation",
            op.origin.location,
        )),
    }
}

/// A checked read can survive solely for its bounds refusal.
fn array_read(
    func: &Func,
    value: ValueId,
    (array, index, checked): (ValueId, ValueId, bool),
    context: &Context<'_>,
) -> Result<String, Diagnostic> {
    let op = &func.values[value.0 as usize];
    let source = &func.values[array.0 as usize].ty;
    let element = element_type(context.program, source, &op.origin)?;
    let slot = index_expression(func, array, index, checked);
    let items = items_macro(source);
    let read = format!("{items}({}, {element})[{slot}]", value_name(array));
    let read = slot_load(read, element == "NtsValue");
    Ok(if context.read.contains(&value) {
        format!("{} = {read};", value_name(value))
    } else {
        format!("(void){read};")
    })
}

#[expect(clippy::too_many_lines, reason = "over 100 lines once formatted")]
fn memory_op(
    writer: &mut CodeWriter,
    func: &Func,
    value: ValueId,
    context: &Context<'_>,
) -> Result<(), Diagnostic> {
    let op = func.value(value);
    let name = value_name(value);
    let text = match &op.kind {
        OpKind::NativeMalloc { .. } if !context.read.contains(&value) => native_memory::operation(
            func,
            &op.kind,
            &op.ty,
            "",
            &op.origin,
            context.abi,
            context.program.census.is_some(),
        )?,
        OpKind::NativeLocal { .. }
        | OpKind::NativeMalloc { .. }
        | OpKind::NativeFree { .. }
        | OpKind::NativePointerBits { .. }
        | OpKind::NativeLoad { .. }
        | OpKind::NativeStore { .. }
        | OpKind::NativeIndexAddress { .. }
        | OpKind::NativeFieldAddress { .. }
        | OpKind::NativeBitLoad { .. }
        | OpKind::NativeBitStore { .. }
        | OpKind::NativeCopy { .. } => native_memory::operation(
            func,
            &op.kind,
            &op.ty,
            &name,
            &op.origin,
            context.abi,
            context.program.census.is_some(),
        )?,
        // One predictable branch. The string is compile-time text and is only
        // touched on the path that ends the program.
        OpKind::CellReady { cell, name } => format!(
            "if (!{}->ready) nts_cell_unready(\"{}\");",
            value_name(*cell),
            name.escape_default()
        ),
        // One instance, emitted once beside its descriptor. No allocation and
        // no reference counting: it is immortal, and there is nothing in it.
        // Read only by a bridge, which names a symbol instead.
        OpKind::ClosureStatic if !context.read.contains(&value) => return Ok(()),
        OpKind::ClosureStatic => static_closure_text(op, &name, context)?,
        OpKind::NativeBridge {
            closure,
            signature,
            once,
            bridging,
            ..
        } => bridge_text(
            func,
            op,
            *closure,
            (signature, bridging),
            *once,
            &name,
            context,
        )?,
        OpKind::ObjectNew { frame } => allocate_object(writer, op, &name, *frame, context)?,
        OpKind::FieldGet { object, field } => {
            field_load(func, op, *object, *field, &name, context)?
        }
        OpKind::SharedFieldGet { value, arms, field } => {
            shared_field_load(op, *value, arms, *field, &name, context)?
        }
        OpKind::FieldSet {
            object,
            field,
            value: stored,
        } => field_store(func, op, *object, *field, *stored, context)?,
        OpKind::Await { .. } | OpKind::Yield { .. } | OpKind::Suspend { .. } => {
            suspension(op, &name, context.program)?
        }
        OpKind::ArrayNew { length, fill } => {
            // Two entry points rather than a flag argument, so the branch is
            // taken here rather than once per allocation at run time.
            let allocate = if fill.zeroed() {
                "nts_array_new"
            } else {
                "nts_array_new_uninitialized"
            };
            format!(
                "{name} = {allocate}(&{}, {});",
                element_descriptor(&op.ty, &op.origin, context)?,
                value_name(*length)
            )
        }
        OpKind::Length(fragment)
            if matches!(func.value(*fragment).kind, OpKind::StringFragment { .. }) =>
        {
            let target = c_type(&op.ty, &op.origin)?;
            format!(
                "{name} = ({target})((const NtsStringFragment *){})->part.length;",
                value_name(*fragment)
            )
        }
        OpKind::Length(array) => {
            let target = c_type(&op.ty, &op.origin)?;
            match context.program.string_views.read(func, value) {
                // Read from the string's view, loaded once for every read it
                // serves (`hir::string_units`).
                Some((at, _)) => format!("{name} = ({target}){}.length;", units_name(at)),
                // A string *is* a header, so its length is a direct member.
                // Everything else here has one as its first field and reaches
                // through it -- an array because it can grow and a string
                // cannot, a table because it owns three arrays besides.
                None => format!(
                    "{name} = ({target}){};",
                    length_expression(&func.values[array.0 as usize].ty, *array)
                ),
            }
        }
        OpKind::ArrayGet {
            array,
            index,
            checked,
        } => array_read(func, value, (*array, *index, *checked), context)?,
        OpKind::ArraySet {
            array,
            index,
            value: stored,
            checked,
        } => {
            let element = element_type(
                context.program,
                &func.values[array.0 as usize].ty,
                &op.origin,
            )?;
            let slot = write_slot_expression(func, *array, *index, *checked);
            let items = items_macro(&func.values[array.0 as usize].ty);
            // The third storage this family needs and the third time it has
            // been found by a program rather than by looking: an argument gets
            // the cast at the call, a global gets it at the store, and an
            // element did not get it anywhere. `const entries: Entry[] = [...,
            // derived, ...]` is the plainest way anyone fills an array of a
            // base, and it emitted `NTS_ITEMS(v6, NtsObj_Entry *)[i] = v1;`
            // with `v1` an `NtsObj_Extended *`.
            //
            // Only an upcast is reachable -- the checker settled assignability
            // long before this -- and base-first layout makes one free: the
            // same address, with the base's fields at the base's offsets.
            let stored_ty = &func.values[stored.0 as usize].ty;
            let cast = match element_declared(&func.values[array.0 as usize].ty) {
                Some(declared)
                    if declared != *stored_ty
                        && declared.is_managed()
                        && !context.same_object_type(&declared, stored_ty) =>
                {
                    format!("({element})")
                }
                _ => String::new(),
            };
            // **Two statements, because a growing write reallocates.** C does
            // not order the subscript against the `NTS_ITEMS` read beside it,
            // so `NTS_ITEMS(v, T)[nts_slot_or_grow(v, i)] = x;` may take the
            // items pointer *before* the call that moves it -- a store through
            // a freed block, on the one path in a thousand that grows.
            //
            // Sequenced whether or not this store can grow: one shape is easier
            // to read than two, the slot is a local the C compiler folds away
            // where nothing moved, and a rule that applies only sometimes is one
            // that will be got wrong when the next helper is added.
            format!(
                "{{ uint32_t __nts_store_slot = {slot}; {items}({}, {element})[__nts_store_slot] = {cast}{}; }}",
                value_name(*array),
                value_name(*stored)
            )
        }
        _ => unreachable!("memory_op is only reached for memory operations"),
    };
    writer.line(&op.origin, text);
    Ok(())
}

/// The cast a store into a global needs, or nothing.
///
/// Only an *up*cast is reachable -- TypeScript checked assignability long
/// before this ran -- and base-first layout makes one free: the same address,
/// with the base's fields at the base's offsets. C still wants it spelled,
/// because the two pointers have different struct types.
fn upcast_to_global(
    global: u32,
    value: ValueId,
    func: &Func,
    context: &Context<'_>,
    origin: &Origin,
) -> String {
    let Some(declared) = context
        .program
        .globals
        .get(global as usize)
        .map(|held| &held.ty)
    else {
        return String::new();
    };
    let actual = &func.values[value.0 as usize].ty;
    if declared == actual || !declared.is_managed() || context.same_object_type(declared, actual) {
        return String::new();
    }
    c_type_of(context.program, declared, origin)
        .map_or_else(|_| String::new(), |ty| format!("({ty})"))
}

#[allow(clippy::too_many_lines)] // Keep the exhaustive operation dispatch together.
fn emit_op(
    writer: &mut CodeWriter,
    func: &Func,
    value: ValueId,
    context: &Context<'_>,
    cold: Option<&ColdCopies>,
) -> Result<(), Diagnostic> {
    let op = func.value(value);
    let name = value_name(value);
    let text = match &op.kind {
        OpKind::Validation(_) => {
            return Err(Diagnostic::error(
                "NTS2007",
                "validation predicate lowering is not connected",
                op.origin.location,
            ));
        }
        OpKind::Optional { .. } | OpKind::OptionalDefined(_) | OpKind::OptionalPayload(_) => {
            optional::operation(func, value, context)?
        }
        OpKind::ConstUndefined if matches!(op.ty, HirType::PossiblyUndefined(_)) => {
            optional::operation(func, value, context)?
        }
        // Nothing to compute at the definition site. A parameter *is* the C
        // parameter; a block parameter is written by the edges that jump here;
        // a return is spelled by the terminator.
        OpKind::Param(_) | OpKind::BlockParam(_) | OpKind::Return(_) => return Ok(()),
        OpKind::DispatchSlot(_) if !context.read.contains(&value) => return Ok(()),
        // Answered by preparation's first step (`hir::features`); arriving with
        // one means a program was emitted unprepared.
        OpKind::Provided(helper) => {
            return Err(Diagnostic::error(
                "NTS2007",
                format!("`typeof {helper}` reached the emitter unanswered"),
                op.origin.location,
            ));
        }
        OpKind::ConstInt(v) => format!("{name} = {};", integer_literal(*v)),
        OpKind::ConstHandle(bits) => {
            let ty = c_type_of(context.program, &op.ty, &op.origin)?;
            format!("{name} = ({ty})(uintptr_t)UINT64_C({bits});")
        }
        // A concrete value becomes an erased one, and reading one back. Both
        // are one line and both can fail, so they live together in
        // `erased_conversion` rather than growing this match by twenty.
        OpKind::Erase { .. } | OpKind::Unerase { .. } => {
            erased_conversion(func, op, &name, &op.kind, context)?
        }
        OpKind::TagOf { value: at } => format!("{name} = nts_value_tag({});", value_name(*at)),
        // The helper fills one `NtsTask`. Census emission names its slot so
        // that the declaration and its lifetime can be checked.
        //
        // `repeating` is **false**, and `nts_callback_task`'s own documentation
        // says why it is the part not to get wrong: a task the host runs again
        // and again gives its reference back at `drop`, and releasing on every
        // round "frees the callback under the timer that is about to call it,
        // which is a use-after-free that leaves the trace right, the totals
        // balanced, and AddressSanitizer silent". A reaction runs once.
        OpKind::PromiseSubscribe {
            promise,
            reaction,
            slot,
        } => {
            let column = context
                .program
                .dispatch_abi
                .callbacks
                .column(*slot)
                .ok_or_else(|| {
                    Diagnostic::error(
                        "NTS2006",
                        "a reaction has no compatible C ABI column",
                        op.origin.location,
                    )
                })?;
            let task = format!(
                "nts_callback_task((NtsHeader *){}, {column}, false)",
                value_name(*reaction)
            );
            let task = if context.program.census.is_some() {
                let slot = format!("{name}_task");
                writer.line(&op.origin, format!("{slot} = {task};"));
                slot
            } else {
                task
            };
            format!("nts_promise_subscribe({}, {task});", value_name(*promise))
        }
        OpKind::InstanceOf {
            value: at, classes, ..
        } => instance_of(&name, *at, classes, context),
        // A view just made, given its class: the class's descriptor written
        // into it, unless the allocation failed and there is no view.
        OpKind::ViewOfClass { view, class } => {
            let subject = value_name(*view);
            let Some(described) = context.program.view_classes.get(*class) else {
                return Err(Diagnostic::error(
                    "NTS2009",
                    "a view made as a class this program has no descriptor for",
                    op.origin.location,
                ));
            };
            format!(
                "if ({subject}) {subject}->header.descriptor = &{}.descriptor;",
                view_descriptor_name(described)
            )
        }
        // The absent reference. Typed, because C distinguishes a null
        // `NtsString *` from a null `NtsObj_Point *` even though the address is
        // the same one.
        // The absent value in an erased slot is a tag, not a null pointer:
        // there is nothing to point at and `undefined` is a kind of value here
        // rather than the absence of one.
        // Erased, the two are different values and carry different tags --
        // which is the whole reason a union holding both cannot be a pointer.
        OpKind::ConstNull if op.ty == HirType::Erased => {
            format!("{name} = nts_value_of_null();")
        }
        OpKind::ConstUndefined if op.ty == HirType::Erased => {
            format!("{name} = nts_value_of_undefined();")
        }
        // As a pointer, they are the same address -- and only one of them can
        // reach a given pointer, because a type holding both is erased instead.
        OpKind::ConstNull | OpKind::ConstUndefined => {
            let ty = c_type_of(context.program, &op.ty, &op.origin)?;
            format!("{name} = ({ty})0;")
        }
        // Enough digits to round-trip an f64 exactly. Fewer would change the
        // program's arithmetic.
        OpKind::ConstFloat(v) => format!("{name} = {};", float_literal(*v)),
        OpKind::DispatchSlot(slot) => format!(
            "{name} = {};",
            float_literal(f64::from(native_column(
                context.program,
                *slot,
                &op.origin
            )?))
        ),
        // The cached, required lookup a class send makes (`emit/objc.rs`).
        OpKind::ObjcClass { name: class, .. } => {
            format!(
                "{name} = {}();",
                nts_codegen_common::objc::class_symbol(class)
            )
        }
        OpKind::ObjcSelector { name: selector } => {
            format!(
                "{name} = {}();",
                nts_codegen_common::objc::selector_symbol(selector)
            )
        }
        // The size is this target's, so it is resolved here and not in HIR.
        OpKind::NativeSizeOf(storage) => {
            let shape =
                nts_core::hir::layout::native_shape(storage, context.abi).ok_or_else(|| {
                    Diagnostic::error(
                        "NTS2006",
                        "sizeof needs a complete native layout",
                        op.origin.location,
                    )
                })?;
            format!("{name} = {};", float_literal(f64::from(shape.size)))
        }
        OpKind::StringUnitAt {
            string,
            index,
            checked,
        } => {
            let inline = context.program.inline_strings.contains(func, *string);
            let viewed = context.program.string_views.read(func, value);
            // Proven inside the string, so there is no NaN to produce and no
            // range to test: a load, and the index is already an integer.
            if let Some((at, _)) = viewed {
                let units = units_name(at);
                let integral = func.value(*index).ty.is_scalar()
                    && !matches!(func.value(*index).ty, HirType::Float { .. });
                match (*checked, integral) {
                    (true, true) => format!(
                        "{name} = nts_units_char_code_at_int({units}, {});",
                        value_name(*index)
                    ),
                    (true, false) => format!(
                        "{name} = nts_units_char_code_at({units}, {});",
                        value_name(*index)
                    ),
                    (false, _) => format!(
                        "{name} = nts_units_at({units}, (uint32_t){});",
                        value_name(*index)
                    ),
                }
            } else if *checked {
                // An index specialization already made an integer does not go
                // back through a double to be range-tested. The general form
                // has to -- `s.charCodeAt(0.5)` is index 0 -- and paying that
                // per character is what the unchecked path exists to avoid,
                // which the checked path was quietly undoing.
                let integral = func.value(*index).ty.is_scalar()
                    && !matches!(func.value(*index).ty, HirType::Float { .. });
                let helper = match (inline, integral) {
                    (true, true) => "nts_inline_char_code_at_int",
                    (true, false) => "nts_inline_char_code_at",
                    (false, true) => "nts_str_char_code_at_int",
                    (false, false) => "nts_str_char_code_at",
                };
                format!(
                    "{name} = {helper}({}, {});",
                    value_name(*string),
                    value_name(*index)
                )
            } else {
                let helper = if inline {
                    "nts_inline_unit"
                } else {
                    "nts_unit"
                };
                format!(
                    "{name} = {helper}({}, (uint32_t){});",
                    value_name(*string),
                    value_name(*index)
                )
            }
        }
        OpKind::GlobalGet(global) => {
            let read = slot_load(
                global_name(context.program, *global),
                op.ty == HirType::Erased,
            );
            format!("{name} = {read};")
        }
        // A derived object stored where a base is declared, which for a global
        // is `let drain: Drain | undefined` holding an arrow: the closure's
        // class extends the signature's, so the two agree on every field and
        // the cast is a no-op -- but C will not take one pointer for the other
        // without being told, exactly as it will not at a call.
        //
        // The *alias* is what makes this visible. An inferred `let` takes the
        // closure's own class and needs nothing; a declared function type gives
        // the slot the signature's class, so the profile meets this where it
        // writes its host contracts down rather than everywhere it uses a
        // callback. Four sites in `events`, four in `stream`, three in `fs`.
        //
        // Only an *up*cast is reachable: TypeScript checked assignability
        // before any of this ran.
        OpKind::GlobalSet { global, value } => format!(
            "{} = {}{};",
            global_name(context.program, *global),
            upcast_to_global(*global, *value, func, context, &op.origin),
            value_name(*value)
        ),
        OpKind::ConstBool(v) => format!("{name} = {v};"),
        // A literal is immutable and known now, so it is static data rather
        // than an allocation. This is the difference between a string-heavy
        // program allocating once at startup and allocating in a loop.
        OpKind::ConstString(text) => {
            let literal = literal_name(context.literals, text);
            format!("{name} = (NtsString *)(void *)&{literal};")
        }
        OpKind::RegExpMatcher(matcher) => {
            let id = context.program.regexps.index(matcher);
            format!("{name} = (void *)&__nts_regexp_{id};")
        }
        OpKind::ConstTemplate { site, .. } => {
            context.literals.template(*site);
            format!("{name} = (NtsArray *)(void *)&__nts_template_{site};")
        }
        OpKind::StringFragment { input, format } => {
            let input = value_name(*input);
            let arguments = match format {
                nts_core::hir::StringFormat::BigInt => {
                    format!("(uint64_t){input}, (uint64_t)((unsigned __int128){input} >> 64)")
                }
                _ => input,
            };
            writer.line(
                &op.origin,
                format!("{}(&{name}_storage, {arguments});", format.helper()),
            );
            format!("{name} = &{name}_storage;")
        }
        OpKind::ConcatParts(parts) => {
            concat::emit_site(writer, func, value, parts, cold, context);
            return Ok(());
        }
        OpKind::Binary { op: bin, lhs, rhs } => binary_text(
            func,
            op,
            &name,
            *bin,
            *lhs,
            *rhs,
            (
                func.exact.contains_key(&value),
                context
                    .program
                    .inline_strings
                    .comparison_mask(func, *lhs, *rhs),
            ),
        ),
        OpKind::Call { callee, args, .. } => {
            call_text(func, &name, value, callee, args, context, &op.origin)?
        }
        OpKind::Unary { op: un, operand } => {
            unary_text(func, &name, *un, *operand, &op.ty, &op.origin)?
        }
        OpKind::NativeLocal { .. }
        | OpKind::NativeMalloc { .. }
        | OpKind::NativeFree { .. }
        | OpKind::NativePointerBits { .. }
        | OpKind::NativeLoad { .. }
        | OpKind::NativeStore { .. }
        | OpKind::NativeIndexAddress { .. }
        | OpKind::NativeFieldAddress { .. }
        | OpKind::NativeBitLoad { .. }
        | OpKind::NativeBitStore { .. }
        | OpKind::NativeCopy { .. }
        | OpKind::ObjectNew { .. }
        | OpKind::ClosureStatic
        | OpKind::NativeBridge { .. }
        | OpKind::CellReady { .. }
        | OpKind::FieldGet { .. }
        | OpKind::SharedFieldGet { .. }
        | OpKind::FieldSet { .. }
        | OpKind::ArrayNew { .. }
        | OpKind::Length(_)
        | OpKind::ArrayGet { .. }
        | OpKind::ArraySet { .. }
        | OpKind::Await { .. }
        | OpKind::Yield { .. }
        | OpKind::Suspend { .. } => return memory_op(writer, func, value, context),
        OpKind::OpenFieldGet { object, arms } => {
            return open_field_chain(writer, func, value, *object, arms, None, context);
        }
        OpKind::OpenFieldSet {
            object,
            arms,
            value: stored,
        } => {
            return open_field_chain(writer, func, value, *object, arms, Some(*stored), context);
        }
        OpKind::DelegateInvoke { signature } => {
            format!(
                "{name} = (void *){};",
                nts_codegen_common::com::delegate_invoke_symbol(signature)
            )
        }
        OpKind::NativeBlock {
            invoke,
            context,
            signature,
        } => objc::block_expression(
            &name,
            &value_name(*invoke),
            &value_name(*context),
            signature,
        ),
        // An erased value is not a pointer to cast: it is sixteen bytes that
        // hold one only when the tag says so, and the runtime helper is where
        // that question is asked. The compiler emits the same retain and
        // release it would for a reference and lets the tag decide -- which is
        // exactly the branch that specializing a site by its reaching
        // representations would remove.
        OpKind::Retain(object) | OpKind::Release(object) => {
            use nts_codegen_common::counting::{Counter, counter};
            let retain = matches!(op.kind, OpKind::Retain(_));
            let operand = value_name(*object);
            match counter(&func.value(*object).ty)
                .map_err(|why| Diagnostic::error("NTS2007", why, op.origin.location))?
            {
                Counter::Runtime if retain => format!("nts_retain((NtsHeader *){operand});"),
                Counter::Runtime if context.program.inline_strings.contains(func, *object) => {
                    format!("nts_release_inline_string((NtsHeader *){operand});")
                }
                Counter::Runtime => format!(
                    "{}((NtsHeader *){operand});",
                    release_for(context.program, context.typed, &func.value(*object).ty)
                ),
                Counter::Tagged if retain => format!("nts_value_retain({operand});"),
                Counter::Tagged => format!("nts_value_release({operand});"),
                Counter::Foreign(counting) => {
                    format!("{}((void *){operand});", counting.called(retain))
                }
            }
        }
        OpKind::FieldView { value: operand, .. } => {
            let target = c_type_of(context.program, &op.ty, &op.origin)?;
            format!("{name} = ({target}){};", value_name(*operand))
        }
        // A cast has no effect, so one nothing reads in C is not emitted: the
        // remainder `float_remainder` answers from the integers beneath its
        // operands leaves exactly that behind (`operands_in_c`). So does a
        // refusal test, which reads its built string's length and not the
        // refused string.
        OpKind::Convert(_) | OpKind::NativeStringView { .. } | OpKind::RefusedString
            if !context.read.contains(&value) =>
        {
            return Ok(());
        }
        // What a string-building helper answers past the language's limit
        // (`hir::string_limit`).
        OpKind::RefusedString => format!("{name} = NTS_REFUSED_STRING;"),
        // The string itself, as the opaque type C reads it through.
        OpKind::NativeStringView { string } => {
            let target = match &op.ty {
                HirType::NativePointer(pointee) => pointee.pointer_type(),
                other => c_type(other, &op.origin)?.to_owned(),
            };
            format!("{name} = ({target}){};", value_name(*string))
        }
        OpKind::Convert(operand) => {
            // A C cast. Between an integer and a double this is one instruction,
            // and every one is a place specialization decided two adjacent
            // values should live in different machine types.
            //
            // A native pointer is spelled from its pointee rather than through
            // `c_type`: the spelling is built from a layout's own tag or a
            // qualifier, so it is a `String` and not one of the fixed names
            // that function can return.
            let target = match &op.ty {
                HirType::NativePointer(pointee) => pointee.pointer_type(),
                other => c_type(other, &op.origin)?.to_owned(),
            };
            let source = value_name(*operand);
            if matches!(
                func.value(*operand).ty,
                HirType::Managed(ManagedType::Template)
            ) && matches!(op.ty, HirType::Managed(ManagedType::Array(_)))
            {
                format!("{name} = ({target})nts_array_writable((NtsArray *){source});")
            } else {
                format!("{name} = ({target}){source};")
            }
        }
    };
    writer.line(&op.origin, text);
    Ok(())
}

/// One scratch per parallel-copy cycle depth **and per C type**: a cycle swaps
/// values of its own type, and that type is whatever the values are --
/// `double` was every scratch's once, which is right for numbers and C that
/// does not compile for two arrays swapped in a loop (`t0 = a; a = b; b = t0;`).
fn declare_scratches(
    writer: &mut CodeWriter,
    func: &Func,
    context: &Context<'_>,
) -> Result<(), Diagnostic> {
    let mut scratches = std::collections::BTreeSet::new();
    for block in &func.blocks {
        for (target, args) in destruct::outgoing(&block.terminator) {
            for copy in destruct::edge_copies(&func.blocks[target.0 as usize].params, &args) {
                if let Copy::Save { temp, from } = copy {
                    let ty = c_type_of(context.program, &func.value(from).ty, &func.origin)?;
                    scratches.insert((scratch_name(temp, &ty), ty));
                }
            }
        }
    }
    for (name, ty) in &scratches {
        writer.line(&func.origin, format!("{ty} {name};"));
    }
    Ok(())
}

/// The scratch a parallel copy saves a value of C type `ty` into: one per
/// cycle depth and type, so the name carries both.
fn scratch_name(temp: u32, ty: &str) -> String {
    let spelled: String = ty
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() {
                c
            } else if c == '*' {
                'p'
            } else {
                '_'
            }
        })
        .collect();
    format!("__nts_t{temp}_{spelled}")
}

fn emit_terminator(
    writer: &mut CodeWriter,
    func: &Func,
    block: BlockId,
    next: Option<BlockId>,
    origin: &Origin,
    context: &Context<'_>,
) {
    let record = &func.blocks[block.0 as usize];

    // The copies an edge implies run before control leaves. A saved value
    // goes into the scratch of its own C type, and comes out of it with the
    // cast a move would have had.
    let emit_edge = |writer: &mut CodeWriter, target: BlockId, args: &[ValueId]| {
        let params = &func.blocks[target.0 as usize].params;
        let mut saved: Vec<(u32, ValueId)> = Vec::new();
        let scratch = |temp: u32, from: ValueId| {
            let ty = c_type_of(context.program, &func.value(from).ty, origin)
                .unwrap_or_else(|_| "double".to_owned());
            scratch_name(temp, &ty)
        };
        for copy in destruct::edge_copies(params, args) {
            let text = match copy {
                Copy::Move { to, from } => format!(
                    "{} = {}{};",
                    value_name(to),
                    upcast(func, context, &func.value(to).ty, from),
                    value_name(from)
                ),
                Copy::Save { temp, from } => {
                    saved.push((temp, from));
                    format!("{} = {};", scratch(temp, from), value_name(from))
                }
                Copy::Restore { to, temp } => {
                    let Some(&(_, from)) = saved.iter().rev().find(|(held, _)| *held == temp)
                    else {
                        continue;
                    };
                    format!(
                        "{} = {}{};",
                        value_name(to),
                        upcast(func, context, &func.value(to).ty, from),
                        scratch(temp, from)
                    )
                }
            };
            writer.line(origin, text);
        }
    };

    match &record.terminator {
        Terminator::Return(Some(value)) => {
            // A derived reference where a base is declared. The layout is base
            // first so the pointer is already right; C wants to be told.
            let cast = upcast(func, context, &func.return_type, *value);
            writer.line(origin, format!("return {cast}{};", value_name(*value)));
        }
        Terminator::Return(None) => writer.line(origin, "return;"),
        Terminator::Unreachable | Terminator::FellThrough => {
            // A claim the compiler made. Saying so lets the C compiler optimize on
            // it, and makes a violated claim a crash rather than a fall-through.
            //
            // The same code for both, and safe for the second only because the
            // verifier has already established that a `FellThrough` block is
            // unreachable. It is what this rendered before that check existed
            // that made the check worth having: a setter with a wrong return
            // type came out as a store followed by this line, which the C
            // compiler read as a licence to compute anything at all.
            writer.line(origin, "__builtin_unreachable();");
        }
        Terminator::Jump { target, args } => {
            emit_edge(writer, *target, args);
            // The block order exists so this is usually free.
            if next != Some(*target) {
                writer.line(origin, format!("goto {};", block_label(*target)));
            }
        }
        Terminator::Branch {
            cond,
            then_target,
            then_args,
            else_target,
            else_args,
        } => {
            // Each arm's copies belong to that arm, so they are emitted inside it.
            writer.line(origin, format!("if ({}) {{", value_name(*cond)));
            writer.nested(|writer| {
                emit_edge(writer, *then_target, then_args);
                writer.line(origin, format!("goto {};", block_label(*then_target)));
            });
            writer.line(origin, "} else {");
            writer.nested(|writer| {
                emit_edge(writer, *else_target, else_args);
                writer.line(origin, format!("goto {};", block_label(*else_target)));
            });
            writer.line(origin, "}");
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn runtime_casts_require_external_callee_identity() {
        use nts_core::hir::{Callee, native};
        let native = |name: &str| {
            Callee::Native(std::sync::Arc::new(native::Function {
                name: name.to_owned(),
                thunk: None,
                convention: native::Convention::C,
                parameters: Vec::new(),
                result: native::Type::Void,
                retention: Vec::new(),
                variadic: None,
                declared_at: None,
                roles: Vec::new(),
                returns_string: None,
                returns_array: None,
                returns_dictionary: None,
                returns_set: None,
                send: None,
                returns_owned: false,
                consumes: Vec::new(),
                frameworks: Vec::new(),
                libraries: Vec::new(),
                defaults: Vec::new(),
                result_as: None,
                result_as_number: false,
                vtable: None,
                hresult: false,
            }))
        };
        for &(name, at) in super::ERASES_CLASS {
            assert!(super::erases_class(&Callee::External(name.into()), at));
            for callee in [
                Callee::Direct(name.into()),
                Callee::Virtual {
                    declared: name.into(),
                    slot: 0,
                },
                native(name),
                Callee::Closure { slot: 0 },
            ] {
                assert!(!super::erases_class(&callee, at));
            }
        }
        for name in [
            "nts_promise_reference",
            "nts_environment_platform",
            "nts_region_detach",
        ] {
            assert!(super::erases_result(&Callee::External(name.into())));
            for callee in [Callee::Direct(name.into()), native(name)] {
                assert!(!super::erases_result(&callee));
            }
        }
    }

    /// `erasable` and `erased_tag` are one decision written twice, and they
    /// have disagreed six times.
    ///
    /// Each time the same way: a `ManagedType` variant is added, taught to the
    /// backend that has to spell it, and not to the predicate that decides
    /// whether it may be boxed into an `unknown`. `Symbol` was the fourth,
    /// `AnyView` the fifth, and `DataView` and `Date` together the sixth --
    /// that one found by the JVM lane failing to exercise `instanceof DataView`
    /// end to end, and by the C lane refusing the identical program, which is
    /// what said the gap was upstream of either backend.
    ///
    /// The comments on both lists already say some version of "a test is worth
    /// nothing if the value cannot get into the thing being tested". Writing it
    /// a seventh time is not the fix. This is.
    /// Every `ManagedType` variant, in a list that cannot go stale.
    ///
    /// The seventh drift was `Table`, and it is the one that says why the test
    /// below was not enough on its own. The list of variants was written by
    /// hand, so a variant nobody added was a variant nobody checked: the test
    /// passed, green, for the single case it existed to catch. **An instrument
    /// that enumerates its own inputs by hand can only fail for a variant it
    /// already knows about, which is the one thing it never needs to.**
    ///
    /// Three edits are now required to add a `ManagedType`, and each fails
    /// loudly until all three are done. `position` is exhaustive with no
    /// catch-all, so a new variant does not compile. `COUNT` sits beside it, so
    /// an arm added without bumping it fails here. And the samples must occupy
    /// `0..COUNT` exactly, so a bumped count with no sample fails here too --
    /// which matters because an arm that no sample reaches never runs, and a
    /// match arm is not evidence that anything was tested.
    fn every_managed_variant() -> Vec<ManagedType> {
        use nts_semantic_schema::schema::TypeId;
        const COUNT: usize = 17;
        fn position(kind: &ManagedType) -> usize {
            match kind {
                ManagedType::String => 0,
                ManagedType::Object(_) => 1,
                ManagedType::Array(_) => 2,
                ManagedType::Promise(_) => 3,
                ManagedType::Map(_, _) => 4,
                ManagedType::Table(_, _) => 5,
                ManagedType::Set(_) => 6,
                ManagedType::Date => 7,
                ManagedType::Buffer => 8,
                ManagedType::View(_) => 9,
                ManagedType::AnyView => 10,
                ManagedType::DataView => 11,
                ManagedType::Symbol => 12,
                ManagedType::Template => 13,
                ManagedType::BoxedBigInt => 14,
                ManagedType::Region => 15,
                ManagedType::RegExp => 16,
            }
        }
        let number = || Box::new(HirType::NUMBER);
        let samples = vec![
            ManagedType::String,
            ManagedType::Object(TypeId(1)),
            ManagedType::Array(number()),
            ManagedType::Promise(number()),
            ManagedType::Map(number(), number()),
            ManagedType::Table(number(), number()),
            ManagedType::Set(number()),
            ManagedType::Date,
            ManagedType::RegExp,
            ManagedType::Buffer,
            ManagedType::View(Box::new(HirType::Int {
                bits: 8,
                signed: false,
            })),
            ManagedType::AnyView,
            ManagedType::DataView,
            ManagedType::Symbol,
            ManagedType::Template,
            ManagedType::BoxedBigInt,
            ManagedType::Region,
        ];
        let mut covered: Vec<usize> = samples.iter().map(position).collect();
        covered.sort_unstable();
        covered.dedup();
        assert_eq!(
            covered,
            (0..COUNT).collect::<Vec<_>>(),
            "the samples do not cover every `ManagedType` variant exactly once; a \
             variant with a `position` arm and no sample is a variant this file \
             claims to check and does not",
        );
        samples
    }

    /// And for a handle of each family, which both lists answer from
    /// `tags::erased_handle_tag`: a family with a place in the block is
    /// tagged, and a C pointer nothing counts never is, nor a host family,
    /// whose pair only its binding names.
    #[test]
    fn the_two_erasure_lists_agree_about_handles() {
        use nts_core::hir::native::{Family, Handle, Pointee};
        let host = Family::Host(nts_core::hir::native::HostFamily::of(
            "host_retain",
            "host_release",
        ));
        for family in [Family::C, Family::Objc, Family::GObject, Family::Com, host] {
            let ty = HirType::NativePointer(Pointee::Opaque(Handle {
                tag: "_Thing".to_owned(),
                ancestors: Vec::new(),
                family,
                interface: false,
                spelling: nts_core::hir::native::Spelling::Tag,
            }));
            assert_eq!(
                nts_core::hir::lower::erasable(&ty),
                erased_tag(&ty).is_some(),
                "`erasable` and `erased_tag` disagree about a {family:?} handle"
            );
            assert_eq!(
                erased_tag(&ty).is_some(),
                !matches!(family, Family::C),
                "{family:?}"
            );
        }
    }

    #[test]
    fn the_two_erasure_lists_agree() {
        for kind in every_managed_variant() {
            let ty = HirType::Managed(kind);
            assert_eq!(
                nts_core::hir::lower::erasable(&ty),
                erased_tag(&ty).is_some(),
                "`erasable` and `erased_tag` disagree about {ty:?}; one of the two \
                 lists has learned a variant the other has not, which is how \
                 `Symbol`, `AnyView`, `DataView` and `Date` were each missed",
            );
        }
    }

    use super::*;

    #[test]
    fn literals_are_constant_and_index_the_static_string_hash_table() {
        use nts_diagnostics::{Location, SourceId, Span};
        let origin = Origin::source(Location {
            file: SourceId(0),
            span: Span::new(0, 1),
        });
        let mut texts: Vec<JsText> = [
            "",
            "ascii",
            "caf\u{e9}",
            "\u{4e16}\u{754c}",
            "\u{1f600}",
            "a\0b",
        ]
        .into_iter()
        .map(JsText::from)
        .collect();
        texts.push(JsText::from_utf16(vec![0xd800, 0, 0xdc00]));
        // Pool indices with gaps, as a program that keeps only some literals
        // has: a literal's table word is its place in the emitted list, after
        // the runtime's own static strings.
        let pooled: Vec<(usize, JsText)> = texts
            .iter()
            .cloned()
            .enumerate()
            .map(|(at, text)| (at * 3 + 1, text))
            .collect();
        let mut writer = CodeWriter::new();
        emit_literals(&mut writer, &origin, &pooled, (Product::Program, false));
        let first = nts_core::hir::layout::RUNTIME_STATIC_STRINGS as usize;
        for (at, (index, text)) in pooled.iter().enumerate() {
            let slot = first + at;
            let units: Vec<u16> = text.encode_utf16().collect();
            let width = if units.iter().any(|&unit| unit > 255) {
                "NTS_TWO_BYTE | "
            } else {
                ""
            };
            let facts = nts_core::hir::layout::string_literal_flags(&units);
            let line = writer
                .text()
                .lines()
                .find(|line| line.contains(&format!("__nts_str_{index} =")))
                .expect("literal emitted");
            // Constant data whose flags say nothing of a hash, and whose hash
            // word holds its index into the static-string hash table.
            assert!(line.starts_with("static const struct {"), "{line}");
            assert!(
                line.contains(&format!("NTS_IMMORTAL, {width}{facts}u, {}", units.len())),
                "{line}"
            );
            assert!(
                line.contains(&format!("}}, __nts_str_{index}.__nts_data, {slot}u, {{")),
                "{line}"
            );
            // The unit after the text, which C borrows read as a terminator.
            assert!(
                line.contains(&format!("__nts_data[{}];", units.len() + 1))
                    && line.ends_with(" 0 } };"),
                "{line}"
            );
        }
        // The runtime's words and one per literal, which the program's start
        // installs after it has the process key.
        let count = first + pooled.len();
        let text = writer.text();
        assert!(
            text.contains(&format!("static uint32_t __nts_static_hashes[{count}];")),
            "{text}"
        );
        assert!(
            text.contains(&format!(
                "__attribute__((constructor(103), cold, noinline)) static void __nts_product_start(void) {{ nts_program_start(__nts_static_hashes, {count}u); }}"
            )),
            "{text}"
        );
    }

    /// A program without literals lists no start, whatever it calls: it keeps
    /// the runtime's own table, whose constructor draws the key before any of
    /// its code runs, and one that calls nothing of the runtime links without
    /// it.
    #[test]
    fn a_program_without_literals_lists_no_start() {
        use nts_diagnostics::{Location, SourceId, Span};

        let origin = Origin::source(Location {
            file: SourceId(0),
            span: Span::new(0, 1),
        });
        for uses_runtime_helper in [false, true] {
            let mut writer = CodeWriter::new();
            emit_literals(
                &mut writer,
                &origin,
                &[],
                (Product::Program, uses_runtime_helper),
            );
            let text = writer.text();
            assert!(!text.contains("__nts_static_hashes"), "{text}");
            assert!(!text.contains("nts_program_start"), "{text}");
            assert!(!text.contains("nts_product_state"), "{text}");
        }
    }

    /// A library's start and its exports' entry follow what it calls and
    /// what it holds (`Product::starts`, `Product::enters`): a library that
    /// calls a runtime helper enters every export through the start, with an
    /// acquire load of the runtime's product state; one with literals has a start
    /// that installs their table; one with neither names nothing of the
    /// runtime, so it links without it. The start is a plain call: the
    /// runtime runs it once however many threads enter at once.
    #[test]
    fn a_librarys_start_follows_its_literals_and_its_runtime_calls() {
        use nts_diagnostics::{Location, SourceId, Span};

        let origin = Origin::source(Location {
            file: SourceId(0),
            span: Span::new(0, 1),
        });
        let emitted = |literals: &[(usize, JsText)], uses_runtime_helper: bool| {
            let mut writer = CodeWriter::new();
            emit_literals(
                &mut writer,
                &origin,
                literals,
                (Product::Library, uses_runtime_helper),
            );
            writer.text().to_owned()
        };
        let start = |text: &str| {
            text.lines()
                .find(|line| line.contains("static void __nts_product_start(void)"))
                .map(str::to_owned)
        };
        let entry = "static inline void __nts_product_entry(void) { \
                     if (__builtin_expect(__atomic_load_n(&nts_product_state, __ATOMIC_ACQUIRE) != 2u, 0)) \
                     __nts_product_start(); }";
        let first = nts_core::hir::layout::RUNTIME_STATIC_STRINGS;
        let with_table = format!(
            "__attribute__((constructor(103), cold, noinline)) static void __nts_product_start(void) {{ \
             nts_program_start(__nts_static_hashes, {}u); }}",
            first + 1
        );
        let literal = [(0, JsText::from("a"))];

        let both = emitted(&literal, true);
        assert_eq!(start(&both).as_deref(), Some(with_table.as_str()), "{both}");
        assert!(both.contains(entry), "{both}");

        let helper_only = emitted(&[], true);
        assert_eq!(
            start(&helper_only).as_deref(),
            Some(
                "__attribute__((constructor(103), cold, noinline)) static void __nts_product_start(void) { \
                 nts_program_start(NULL, 0u); }"
            ),
            "{helper_only}"
        );
        assert!(helper_only.contains(entry), "{helper_only}");

        // Its literals' table is installed by the start, but an export that
        // calls no helper hashes nothing, so it enters directly.
        let literals_only = emitted(&literal, false);
        assert_eq!(
            start(&literals_only).as_deref(),
            Some(with_table.as_str()),
            "{literals_only}"
        );
        assert!(
            !literals_only.contains("__nts_product_entry"),
            "{literals_only}"
        );

        let neither = emitted(&[], false);
        assert!(!neither.contains("nts_program_start"), "{neither}");
        assert!(!neither.contains("nts_product_state"), "{neither}");
        assert!(!neither.contains("__nts_product_"), "{neither}");
    }

    #[test]
    fn frame_objects_initialize_scalar_and_boolean_fields() {
        use nts_core::hir::{Field, Layout};
        use nts_diagnostics::{Location, SourceId, Span};

        let origin = Origin::source(Location {
            file: SourceId(0),
            span: Span::new(0, 1),
        });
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
        let mut writer = CodeWriter::new();
        start_frame_object(&mut writer, &origin, "cell", "nts_desc_Cell0", &layout);
        let text = writer.text();
        // Neither member is counted: limiting initialization to references
        // left both the value and the readiness guard as stack garbage.
        for at in 0..layout.fields.len() {
            let member = object_field_name(&layout, at);
            assert!(
                text.contains(&format!("cell_frame.{member} = 0;")),
                "{text}"
            );
        }
    }

    /// Every scalar an array can hold has a kind, so that "unknown" keeps
    /// meaning "untaught runtime" and never "untaught emitter".
    ///
    /// `nts_array_element` reads a slot by consulting the descriptor, and it
    /// refuses when the descriptor does not say what the slot holds. That
    /// refusal is correct for a hand-written descriptor from before the field
    /// existed -- `runtime/node` has three -- and it is wrong, and silent, for
    /// an element type this backend can spell perfectly well and forgot to
    /// list. The two look identical from the outside: an abort naming an array.
    ///
    /// So the emitter is not allowed to produce `NTS_ARRAY_UNKNOWN` at all.
    /// Anything `c_type` can spell for a scalar has to have an answer here, and
    /// adding a spelling without adding its kind fails this rather than
    /// deferring to a run that may never happen.
    #[test]
    fn every_element_type_this_backend_can_spell_has_a_kind() {
        let origin = Origin::source(nts_diagnostics::Location {
            file: nts_diagnostics::SourceId(0),
            span: nts_diagnostics::Span::new(0, 1),
        });
        let scalars = [
            HirType::Bool,
            HirType::BigInt,
            HirType::Erased,
            HirType::Float { bits: 32 },
            HirType::Float { bits: 64 },
            HirType::Int {
                bits: 8,
                signed: true,
            },
            HirType::Int {
                bits: 8,
                signed: false,
            },
            HirType::Int {
                bits: 16,
                signed: true,
            },
            HirType::Int {
                bits: 16,
                signed: false,
            },
            HirType::Int {
                bits: 32,
                signed: true,
            },
            HirType::Int {
                bits: 32,
                signed: false,
            },
            HirType::Int {
                bits: 64,
                signed: true,
            },
            HirType::Int {
                bits: 64,
                signed: false,
            },
        ];
        for ty in scalars {
            let Ok(spelling) = c_type(&ty, &origin) else {
                panic!("`c_type` refused {ty:?}, which an array can hold");
            };
            assert_ne!(
                array_element_kind(spelling),
                "NTS_ARRAY_UNKNOWN",
                "`array_element_kind` has no answer for `{spelling}` ({ty:?}), so an \
                 array of it would emit a descriptor that says nothing and abort on \
                 the first dynamic read -- indistinguishable from a runtime that \
                 predates the field",
            );
        }
    }

    /// The width the ambiguity is actually at.
    ///
    /// `size` and `references` were what a reader had before this field, and
    /// they do separate most element types. They do not separate these two, and
    /// these two are not exotic: `double` is what every `number[]` starts as,
    /// and `int64_t` is what element narrowing picks for one that leaves the
    /// `i32` range and stays inside the safe integers.
    #[test]
    fn eight_bytes_is_two_element_types_and_they_differ_only_here() {
        assert_eq!(array_element_kind("double"), "NTS_ARRAY_FLOAT");
        assert_eq!(array_element_kind("int64_t"), "NTS_ARRAY_INT");
        assert_eq!(
            std::mem::size_of::<f64>(),
            std::mem::size_of::<i64>(),
            "if these ever differ, the field is answering a question nobody asks",
        );
    }

    /// The runtime header's string limit, where a build passes none, is the
    /// compiler's only default: a program built by default and the runtime
    /// compiled by default agree on it.
    #[test]
    fn the_runtime_header_falls_back_to_the_compilers_string_limit() {
        let fallback = RUNTIME_HEADER
            .lines()
            .skip_while(|line| *line != "#ifndef NTS_STRING_LIMIT")
            .nth(1)
            .and_then(|line| line.strip_prefix("#define NTS_STRING_LIMIT "))
            .expect("nts_runtime.h falls back to a string limit");
        assert_eq!(
            fallback.parse::<u32>(),
            Ok(nts_core::hir::string_limit::MAX_STRING_LENGTH)
        );
    }

    /// The LLVM backend writes an array's element kind as the number the
    /// runtime `#define`s, from `nts_codegen_common::counting::array_element`;
    /// this backend writes it by name from the element's C type. Two
    /// derivations of one fact, held together here, and both held to the
    /// runtime header's own numbering.
    #[test]
    fn both_backends_answer_an_array_element_alike() {
        let defined = |name: &str| -> u32 {
            let line = RUNTIME_HEADER
                .lines()
                .find(|line| line.starts_with(&format!("#define {name} ")))
                .unwrap_or_else(|| panic!("{name} is not defined in nts_runtime.h"));
            line.rsplit(' ')
                .next()
                .and_then(|value| value.trim_end_matches('u').parse().ok())
                .unwrap_or_else(|| panic!("{name} is not defined as a number: {line}"))
        };
        let origin = Origin::source(nts_diagnostics::Location {
            file: nts_diagnostics::SourceId(0),
            span: nts_diagnostics::Span { start: 0, end: 0 },
        });
        let mut scalars = vec![
            HirType::Bool,
            HirType::BigInt,
            HirType::Erased,
            HirType::Float { bits: 64 },
            HirType::Float { bits: 32 },
        ];
        for bits in [8, 16, 32, 64] {
            scalars.push(HirType::Int { bits, signed: true });
            scalars.push(HirType::Int {
                bits,
                signed: false,
            });
        }
        for ty in scalars {
            let spelling =
                c_type(&ty, &origin).unwrap_or_else(|_| panic!("{ty:?} has no C spelling"));
            let by_name = array_element_kind(spelling);
            assert_eq!(
                defined(by_name),
                nts_codegen_common::counting::array_element(&ty),
                "{ty:?}: C says {by_name}, LLVM says {}",
                nts_codegen_common::counting::array_element(&ty)
            );
        }
    }

    #[test]
    fn a_c_keyword_is_not_a_usable_function_name() {
        // `function double()` is ordinary TypeScript.
        assert_eq!(c_identifier("double"), "double_");
        assert_eq!(c_identifier("int"), "int_");
        assert_eq!(c_identifier("switch"), "switch_");
        // `main` is not a keyword, but a second definition of it does not link.
        assert_eq!(c_identifier("main"), "main_");
    }

    #[test]
    fn a_name_this_backend_generates_is_also_reserved() {
        // A function called `v0` would shadow the first parameter of every
        // function that calls it.
        assert_eq!(c_identifier("v0"), "v0_");
        assert_eq!(c_identifier("t12"), "t12_");
        assert_eq!(c_identifier("b3"), "b3_");
        // Only the exact generated shape. These are ordinary names.
        assert_eq!(c_identifier("v"), "v");
        assert_eq!(c_identifier("value0"), "value0");
        assert_eq!(c_identifier("b3x"), "b3x");
    }

    #[test]
    fn a_leading_underscore_is_reserved_to_the_implementation() {
        assert_eq!(c_identifier("_internal"), "_internal_");
    }

    /// Integer `+`, `-` and `*` are emitted as wrapping arithmetic.
    ///
    /// Pinned on the emitted *text* rather than on an answer, and that is the
    /// point. Signed overflow is undefined in C, so a program that relies on it
    /// may give the right answer on Tuesday: three examples written to catch
    /// this agreed with node even with the fix reverted, because clang chose to
    /// wrap anyway at those shapes. A differential cannot hold a rule about
    /// undefined behaviour -- it can only notice the days the optimizer took
    /// the other branch.
    ///
    /// The rule it *can* hold is that the emitted C never asks. So this reads
    /// the text.
    #[test]
    fn integer_arithmetic_is_emitted_wrapping() {
        use nts_core::hir::Op;
        use nts_diagnostics::{Location, SourceId, Span};
        use nts_semantic_schema::Origin;

        let i32_ty = HirType::Int {
            bits: 32,
            signed: true,
        };
        let origin = Origin::source(Location {
            file: SourceId(0),
            span: Span::new(0, 1),
        });
        let value = |ty: HirType| Op {
            kind: OpKind::ConstFloat(0.0),
            ty,
            origin: origin.clone(),
        };
        let func = Func {
            name: "probe".to_owned(),
            params: Vec::new(),
            return_type: i32_ty.clone(),
            values: vec![value(i32_ty.clone()), value(i32_ty.clone())],
            blocks: Vec::new(),
            origin: origin.clone(),
            exported: false,
            raises: false,
            initializes_receiver: false,
            async_result: None,
            frame: None,
            abstract_declaration: false,
            obligations: Vec::new(),
            exact: nts_core::hir::ExactArithmetic::default(),
            written_return: None,
            result_absent: nts_core::hir::Absent::Impossible,
            validation: None,
            written_return_elements: Vec::new(),
        };
        let op = value(i32_ty);
        for (bin, operator) in [(BinOp::Add, "+"), (BinOp::Sub, "-"), (BinOp::Mul, "*")] {
            let text = binary_text(&func, &op, "out", bin, ValueId(0), ValueId(1), (false, 0));
            assert_eq!(
                text,
                format!(
                    "{{ uint32_t __nts_wrapped = (uint32_t)__nts_v0 {operator} (uint32_t)__nts_v1; memcpy(&out, &__nts_wrapped, sizeof(out)); }}"
                ),
                "`{operator}` on two int32 must wrap rather than invite the optimizer",
            );
        }
    }

    /// A function this backend refuses takes its callers with it.
    ///
    /// The failure this guards is the one node's `punycode` had: `error(type):
    /// never` was refused at emit time, its body was dropped, a diagnostic was
    /// pushed -- and its eight call sites were emitted anyway, into a
    /// translation unit that called a symbol nothing defines. `clang` was the
    /// only thing that noticed, and only because C wants a definition at link
    /// time.
    ///
    /// Transitive, which is the half a single pass would miss: `caller` goes
    /// because it calls `refused`, and `outer` goes because it calls `caller`.
    #[test]
    fn a_function_this_backend_refuses_takes_its_callers_with_it() {
        use nts_core::hir::{Block, Op, Terminator};
        use nts_diagnostics::{Location, SourceId, Span};
        use nts_semantic_schema::Origin;

        let origin = Origin::source(Location {
            file: SourceId(0),
            span: Span::new(0, 1),
        });
        let func = |name: &str, values: Vec<Op>| Func {
            name: name.to_owned(),
            params: Vec::new(),
            return_type: HirType::Void,
            blocks: vec![Block {
                params: Vec::new(),
                ops: (0..values.len())
                    .map(|at| ValueId(u32::try_from(at).unwrap_or(0)))
                    .collect(),
                terminator: Terminator::Return(None),
            }],
            values,
            origin: origin.clone(),
            exported: true,
            raises: false,
            initializes_receiver: false,
            async_result: None,
            frame: None,
            abstract_declaration: false,
            obligations: Vec::new(),
            exact: nts_core::hir::ExactArithmetic::default(),
            written_return: None,
            result_absent: nts_core::hir::Absent::Impossible,
            validation: None,
            written_return_elements: Vec::new(),
        };
        let calling = |name: &str| Op {
            kind: OpKind::Call {
                callee: Callee::Direct(name.to_owned()),
                args: Vec::new(),
                frame: None,
            },
            ty: HirType::Void,
            origin: origin.clone(),
        };
        // A value of type `never` is what this backend refuses, and it is the
        // shape `punycode` reached it by.
        let never = Op {
            kind: OpKind::ConstFloat(0.0),
            ty: HirType::Never,
            origin: origin.clone(),
        };

        let program = Program {
            funcs: vec![
                func("refused", vec![never]),
                func("caller", vec![calling("refused")]),
                func("outer", vec![calling("caller")]),
                func("unrelated", vec![]),
            ],
            public_api: ["refused", "caller", "outer", "unrelated"]
                .into_iter()
                .map(|name| (name.to_owned(), name.to_owned()))
                .collect(),
            ..Program::default()
        };
        let emitted = emit(&program, NativeAbi::LP64);
        let text = emitted.writer.text();

        for gone in ["refused", "caller", "outer"] {
            assert!(!emitted.header.contains(&format!("{gone}(")));
            assert!(
                !text.contains(&format!("{gone}(")),
                "`{gone}` is still called or defined in:\n{text}",
            );
        }
        assert!(
            text.contains("unrelated("),
            "a function that calls nothing refused must survive:\n{text}",
        );
        assert!(emitted.header.contains("unrelated(void);"));

        let codes: Vec<&str> = emitted
            .diagnostics
            .iter()
            .map(|diagnostic| diagnostic.code.as_str())
            .collect();
        assert_eq!(
            codes,
            ["NTS2002", "NTS2009", "NTS2009"],
            "one refusal and one report per caller it orphaned",
        );
    }

    /// A dropped body's case-conversion calls select no tables.
    ///
    /// Recording happens as each call is written, per body, and the union
    /// runs over the bodies that survive: `gone` below spells the lowercase
    /// helper in full before its call to a refused function orphans it, so
    /// a recorded direction must leave with the body that recorded it.
    #[test]
    fn a_dropped_bodys_case_calls_select_no_tables() {
        use nts_core::hir::{Block, ManagedType, Op, Terminator};
        use nts_diagnostics::{Location, SourceId, Span};
        use nts_semantic_schema::Origin;

        let origin = Origin::source(Location {
            file: SourceId(0),
            span: Span::new(0, 1),
        });
        let func = |name: &str, values: Vec<Op>| Func {
            name: name.to_owned(),
            params: Vec::new(),
            return_type: HirType::Void,
            blocks: vec![Block {
                params: Vec::new(),
                ops: (0..values.len())
                    .map(|at| ValueId(u32::try_from(at).unwrap_or(0)))
                    .collect(),
                terminator: Terminator::Return(None),
            }],
            values,
            origin: origin.clone(),
            exported: true,
            raises: false,
            initializes_receiver: false,
            async_result: None,
            frame: None,
            abstract_declaration: false,
            obligations: Vec::new(),
            exact: nts_core::hir::ExactArithmetic::default(),
            validation: None,
            written_return: None,
            result_absent: nts_core::hir::Absent::Impossible,
            written_return_elements: Vec::new(),
        };
        let call = |callee: Callee, ty: HirType| Op {
            kind: OpKind::Call {
                callee,
                args: Vec::new(),
                frame: None,
            },
            ty,
            origin: origin.clone(),
        };
        let lowering = call(
            Callee::External("nts_str_to_lower_case".to_owned()),
            HirType::Managed(ManagedType::String),
        );
        let never = Op {
            kind: OpKind::ConstFloat(0.0),
            ty: HirType::Never,
            origin: origin.clone(),
        };

        let program = Program {
            funcs: vec![
                func("refused", vec![never]),
                func(
                    "gone",
                    vec![
                        lowering,
                        call(Callee::Direct("refused".to_owned()), HirType::Void),
                    ],
                ),
                func("kept", vec![]),
            ],
            public_api: ["refused", "gone", "kept"]
                .into_iter()
                .map(|name| (name.to_owned(), name.to_owned()))
                .collect(),
            ..Program::default()
        };
        let emitted = emit(&program, NativeAbi::LP64);
        assert_eq!(emitted.unicode_needs(), UnicodeNeeds::NONE);
        let text = emitted.writer.text();
        assert!(!text.contains("nts_unicode_tables.h"), "{text}");

        // The control: the same lowering call in a surviving body records
        // the direction.
        let program = Program {
            funcs: vec![func(
                "kept_lowercase",
                vec![call(
                    Callee::External("nts_str_to_lower_case".to_owned()),
                    HirType::Managed(ManagedType::String),
                )],
            )],
            public_api: [("kept_lowercase".to_owned(), "kept_lowercase".to_owned())]
                .into_iter()
                .collect(),
            ..Program::default()
        };
        let emitted = emit(&program, NativeAbi::LP64);
        assert_eq!(
            emitted.unicode_needs(),
            UnicodeNeeds {
                lower: true,
                upper: false,
                ..UnicodeNeeds::NONE
            }
        );
    }

    #[test]
    fn changed_only_case_entries_select_their_unicode_tables() {
        for (helper, lower, upper) in [
            ("nts_str_to_lower_case_changed", true, false),
            ("nts_str_to_upper_case_changed", false, true),
        ] {
            let mut needs = UnicodeNeeds::NONE;
            needs.record(helper);
            assert_eq!(
                needs,
                UnicodeNeeds {
                    lower,
                    upper,
                    ..UnicodeNeeds::NONE
                }
            );
            assert!(super::UNICODE_HEADER.contains(&format!("{helper}(const NtsString *s)")));
        }
    }

    #[test]
    fn an_ordinary_name_is_left_alone() {
        // Mangling everything would be simpler and would make every exported
        // symbol worse to link against.
        assert_eq!(c_identifier("compute"), "compute");
        assert_eq!(c_identifier("sumTo"), "sumTo");
    }

    /// A closure with no body, handed to a native binding, is refused; the same
    /// closure kept to itself is not.
    ///
    /// Both halves matter and the second is the one that cost three rounds. The
    /// first version of this guard refused any *live* closure without a method,
    /// and `tests/programs/absent` builds five purely to ask `typeof` of them. The
    /// second added stores, and `tests/programs/library` puts seven exported `const`
    /// arrows into globals. Neither calls one; the pruner drops each `#call` as
    /// unreachable and is right to. What makes the native case different is not
    /// that the value moved -- it is that the caller is on the other side of the
    /// ABI and cannot be asked.
    #[test]
    fn a_bodiless_closure_is_refused_only_where_native_code_can_call_it() {
        use nts_core::hir::{Block, Field, Layout, Op, Terminator};
        use nts_diagnostics::{Location, SourceId, Span};
        use nts_semantic_schema::Origin;

        let origin = Origin::source(Location {
            file: SourceId(0),
            span: Span::new(0, 1),
        });
        let closure = nts_semantic_schema::TypeId(nts_core::hir::SYNTHETIC_CLOSURES + 9);
        let ty = HirType::Managed(ManagedType::Object(closure));
        let layout = Layout {
            types: vec![closure],
            name: "Closure9".to_owned(),
            fields: Vec::<Field>::new(),
            // A slot naming a body that is not in `defined`: the backend-refusal
            // half, which used to emit `(void *)Closure9__call` and not link.
            methods: [(0, "Closure9#call".to_owned())].into(),
            interfaces: Vec::new(),
            base: None,
        };
        let op = |kind, ty: &HirType| Op {
            kind,
            ty: ty.clone(),
            origin: origin.clone(),
        };
        let holder = |last: OpKind| Func {
            name: "holds".to_owned(),
            params: Vec::new(),
            return_type: HirType::Void,
            blocks: vec![Block {
                params: Vec::new(),
                ops: vec![ValueId(0), ValueId(1)],
                terminator: Terminator::Return(None),
            }],
            values: vec![op(OpKind::ClosureStatic, &ty), op(last, &HirType::Void)],
            origin: origin.clone(),
            exported: true,
            raises: false,
            initializes_receiver: false,
            async_result: None,
            frame: None,
            abstract_declaration: false,
            obligations: Vec::new(),
            exact: nts_core::hir::ExactArithmetic::default(),
            written_return: None,
            result_absent: nts_core::hir::Absent::Impossible,
            validation: None,
            written_return_elements: Vec::new(),
        };
        let defined: rustc_hash::FxHashSet<String> = ["holds".to_owned()].into_iter().collect();

        let handed_over = OpKind::Call {
            callee: Callee::External("nts_timers_install".to_owned()),
            args: vec![ValueId(0)],
            frame: None,
        };
        let mut program = Program {
            layouts: vec![layout.clone()],
            ..Program::default()
        };
        program.funcs = vec![holder(handed_over)];
        assert!(
            a_closure_with_nothing_to_call(&Emission::new(&program), &defined, &layout, &origin)
                .is_some(),
            "a closure with no body passed to a native binding must be refused"
        );

        // Kept to itself: stored in a global, which is what an exported `const`
        // arrow does, and never handed anywhere C can call it.
        let stored = OpKind::GlobalSet {
            global: 0,
            value: ValueId(0),
        };
        program.funcs = vec![holder(stored)];
        assert!(
            a_closure_with_nothing_to_call(&Emission::new(&program), &defined, &layout, &origin)
                .is_none(),
            "a store is not a call, and refusing one refuses programs that are right"
        );

        // And with the body present it is an ordinary closure either way.
        let present: rustc_hash::FxHashSet<String> =
            ["holds".to_owned(), "Closure9__call".to_owned()]
                .into_iter()
                .collect();
        program.funcs = vec![holder(OpKind::Call {
            callee: Callee::External("nts_timers_install".to_owned()),
            args: vec![ValueId(0)],
            frame: None,
        })];
        assert!(
            a_closure_with_nothing_to_call(&Emission::new(&program), &present, &layout, &origin)
                .is_none(),
            "a closure whose body was emitted has something to dispatch to"
        );
    }

    #[test]
    fn the_erasure_table_is_searchable() {
        assert!(
            ERASES_CLASS.windows(2).all(|pair| pair[0] < pair[1]),
            "ERASES_CLASS is binary-searched and is out of order"
        );
    }

    /// Every `NtsHeader *` parameter the header declares is in `ERASES_CLASS`.
    ///
    /// The list used to be kept by hand and went stale three times, each time
    /// as an `incompatible pointer types` error in a module that had done
    /// nothing unusual. Skips without clang, because a missing tool is not a
    /// broken table; fails when clang runs and refuses, because that is.
    #[test]
    fn the_erasures_still_match_the_header() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
        let header = root.join("runtime/c/nts_runtime.h");
        let dir = crate::scratch::StdScratchDir::path_in_std_target("nts-erasures");
        if std::fs::create_dir_all(&dir).is_err()
            || std::fs::copy(&header, dir.join("nts_runtime.h")).is_err()
            || std::fs::copy(
                root.join("runtime/c/nts_string_view.h"),
                dir.join("nts_string_view.h"),
            )
            .is_err()
            || std::fs::write(dir.join("probe.c"), "#include \"nts_runtime.h\"\n").is_err()
        {
            eprintln!("SKIP: the runtime header is unavailable");
            return;
        }
        let Ok(output) = std::process::Command::new("clang")
            .args(["-Xclang", "-ast-dump", "-fsyntax-only", "-I"])
            .arg(&dir)
            .arg(dir.join("probe.c"))
            .output()
        else {
            eprintln!("SKIP: clang is unavailable");
            return;
        };
        assert!(
            output.status.success(),
            "clang refused the header:\n{}",
            String::from_utf8_lossy(&output.stderr)
        );

        let dump = String::from_utf8_lossy(&output.stdout);
        let mut declared: Vec<(String, usize)> = Vec::new();
        for line in dump.lines() {
            // `FunctionDecl 0x… <…> … name 'returns (params)'`
            let Some(at) = line.find("FunctionDecl ") else {
                continue;
            };
            let rest = &line[at..];
            let (Some(open), Some(close)) = (rest.find(" '"), rest.rfind('\'')) else {
                continue;
            };
            if close <= open + 2 {
                continue;
            }
            let name = rest[..open].split_whitespace().last().unwrap_or("");
            if !name.starts_with("nts_") {
                continue;
            }
            let signature = &rest[open + 2..close];
            let Some(paren) = signature.find('(') else {
                continue;
            };
            for (index, parameter) in signature[paren + 1..]
                .trim_end_matches(')')
                .split(',')
                .enumerate()
            {
                if matches!(parameter.trim(), "NtsHeader *" | "const NtsHeader *") {
                    declared.push((name.to_owned(), index));
                }
            }
        }
        assert!(
            declared.len() > 15,
            "only {} header parameters parsed; the parse is wrong",
            declared.len()
        );
        declared.sort_unstable();
        declared.dedup();

        let known: Vec<(String, usize)> = ERASES_CLASS
            .iter()
            .map(|(name, at)| ((*name).to_owned(), *at))
            .collect();
        assert_eq!(
            declared, known,
            "the header's `NtsHeader *` parameters and `ERASES_CLASS` disagree"
        );
    }

    /// Every integer constant is spelled as a C literal of signed type.
    ///
    /// Each width's edges: int64's minimum, whose magnitude alone is not an
    /// int64, and the 128-bit values whose high half sets the sign bit. Each
    /// spelling is compiled under the warnings that caught them, with its
    /// value checked by a static assertion, so a spelling that is the right
    /// text but the wrong value fails too. clang is required: this crate's
    /// tests compile C, and a skipped check would pass a regression.
    #[test]
    #[allow(clippy::cast_sign_loss, clippy::cast_possible_truncation)]
    fn integer_literal_spells_every_width_edge_as_signed() {
        use std::fmt::Write as _;
        let cases: [(i128, &str); 12] = [
            (0, "0"),
            (-1, "-1"),
            (i128::from(i64::MAX), "9223372036854775807"),
            (i128::from(i64::MIN) + 1, "-9223372036854775807"),
            (i128::from(i64::MIN), "INT64_MIN"),
            (
                i128::from(i64::MIN) - 1,
                "((__int128)(((unsigned __int128)0xffffffffffffffffULL << 64) | 0x7fffffffffffffffULL))",
            ),
            (
                i128::from(i64::MAX) + 1,
                "((__int128)(((unsigned __int128)0x0ULL << 64) | 0x8000000000000000ULL))",
            ),
            (
                i128::from(u64::MAX),
                "((__int128)(((unsigned __int128)0x0ULL << 64) | 0xffffffffffffffffULL))",
            ),
            (
                -(1_i128 << 64),
                "((__int128)(((unsigned __int128)0xffffffffffffffffULL << 64) | 0x0ULL))",
            ),
            (
                i128::MAX,
                "((__int128)(((unsigned __int128)0x7fffffffffffffffULL << 64) | 0xffffffffffffffffULL))",
            ),
            (
                i128::MIN + 1,
                "((__int128)(((unsigned __int128)0x8000000000000000ULL << 64) | 0x1ULL))",
            ),
            (
                i128::MIN,
                "((__int128)(((unsigned __int128)0x8000000000000000ULL << 64) | 0x0ULL))",
            ),
        ];
        let mut probe = String::from("#include <stdint.h>\n");
        for (index, (value, spelled)) in cases.iter().enumerate() {
            assert_eq!(super::integer_literal(*value), *spelled, "{value}");
            // The expected bits, put together in unsigned arithmetic, which
            // cannot overflow; the sign assertion checks the conversion kept
            // the sign those bits carry.
            let bits = *value as u128;
            writeln!(
                probe,
                "_Static_assert(({spelled}) == (__int128)(((unsigned __int128)0x{:x}ULL << 64) | 0x{:x}ULL), \"case {index}\");\n\
                 _Static_assert((({spelled}) < 0) == {}, \"sign {index}\");",
                (bits >> 64) as u64,
                bits as u64,
                i32::from(*value < 0),
            )
            .expect("a String takes every write");
        }
        let dir = crate::scratch::StdScratchDir::path_in_std_target("nts-integer-literals");
        std::fs::create_dir_all(&dir).expect("the probe's scratch directory");
        std::fs::write(dir.join("probe.c"), &probe).expect("the probe's source");
        let output = std::process::Command::new("clang")
            .args([
                "-std=c11",
                "-Wall",
                "-Wextra",
                "-Wimplicitly-unsigned-literal",
                "-Wshift-sign-overflow",
                "-Werror",
                "-fsyntax-only",
            ])
            .arg(dir.join("probe.c"))
            .output()
            .expect("clang is required for this guard");
        assert!(
            output.status.success(),
            "the integer spellings compile as signed values:\n{}\n{probe}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
}

mod com;
mod gobject;
mod native_memory;
mod objc;
mod optional;

/// The foreign counting pairs the program calls, declared -- and for a pair
/// that does not take NULL quietly, the guard every count goes through
/// (`Counting::called`).
fn counting_declarations(writer: &mut CodeWriter, origin: &Origin, program: &Emission<'_>) {
    let held = nts_codegen_common::counting::held(program);
    let arrays = nts_codegen_common::counting::array_families(program);
    for counting in nts_codegen_common::counting::foreign_with(
        program,
        program.dispatch_abi.callbacks.foreign_counters(),
    ) {
        // **The name in parentheses**, which a function-like macro of that
        // name does not expand. A counting pair is declared here whether or
        // not its header is included (unlike a binding's own prototype, which
        // the header replaces), and glib-object.h defines `g_object_ref_sink`
        // as a macro, so a program including it for a header struct's layout
        // read `extern void *g_object_ref_sink(void *__nts_object);` as the macro's
        // expansion. `(name)` declares the same function, and the guarded
        // call below may still expand the macro, which is what the header
        // meant. The native witness spells its declarations the same way.
        writer.line(
            origin,
            format!("extern void *({})(void *__nts_object);", counting.retain),
        );
        writer.line(
            origin,
            format!("extern void ({})(void *__nts_object);", counting.release),
        );
        // A pair that does not take NULL quietly, guarded once here.
        if !counting.null_safe {
            writer.line(
                origin,
                format!(
                    "static inline void *{}(void *__nts_object) {{ return __nts_object ? {}(__nts_object) : __nts_object; }}",
                    nts_core::hir::native::Counting::guarded(counting.retain),
                    counting.retain
                ),
            );
            writer.line(
                origin,
                format!(
                    "static inline void {}(void *__nts_object) {{ if (__nts_object) {}(__nts_object); }}",
                    nts_core::hir::native::Counting::guarded(counting.release),
                    counting.release
                ),
            );
        }
        // How the runtime counts one of these where it holds it: a field
        // being freed, an array's elements. Both functions take NULL.
        if !held.contains(&counting) {
            continue;
        }
        let ops = nts_codegen_common::counting::ops_name(&counting);
        writer.line(
            origin,
            format!(
                "static const NtsFamilyOps {ops} = {{ {}, {} }};",
                counting.called(true),
                counting.called(false)
            ),
        );
        // An array of this family's objects: its one foreign slot names the
        // family, which the collector reads for holders, and its operations.
        if let Some((_, family)) = arrays.iter().find(|(known, _)| *known == counting) {
            let descriptor = nts_codegen_common::counting::array_descriptor_name(&counting);
            let cyclic = u32::from(family.holds_closures());
            let family_name = family.name();
            let family = family.runtime_id();
            writer.line(origin, format!("static const NtsForeignSlot {descriptor}_slot[] = {{ {{ 0u, {family}u, &{ops} }} }};"));
            writer.line(
                origin,
                format!(
                    "static const NtsDescriptor {descriptor} = {{ NTS_KIND_ARRAY, sizeof(void *), 0u, {cyclic}u, 0, 0, \"{family_name}[]\", 0u, 0, NTS_ARRAY_FOREIGN, 1u, {descriptor}_slot, NULL, NULL, NULL, NULL, 0u, nts_release_foreign }};"
                ),
            );
        }
    }
}
