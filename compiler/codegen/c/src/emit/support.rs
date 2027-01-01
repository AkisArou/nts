#[cfg(doc)]
use super::calls::call_text;
use super::notices;
#[cfg(doc)]
use super::program::Emitted;
#[cfg(doc)]
use super::{normalize_tables, unicode_tables};
use nts_core::hir::Program;

pub(super) mod runtime_files;

/// The C runtime, as source.
///
/// Real C compiled as its own translation unit rather than text pasted into
/// every generated file. It lives under `runtime/c/` and is included here, so
/// it can be read, edited and reviewed as C -- and so an unused external
/// function is not a warning, which is what let the whole "work out which
/// helpers this program reaches" apparatus be deleted.
pub const RUNTIME_HEADER_NAME: &str = "nts_runtime.h";
pub const RUNTIME_HEADER: &str = include_str!("../../../../../runtime/c/nts_runtime.h");
/// The shortest-decimal algorithm, zmij, vendored unedited as a `zmij/`
/// subdirectory and included by `nts_runtime.c`.
///
/// Included rather than a translation unit: the several places that build a
/// program name their `.c` files, and a second one would need all of them to
/// agree. The subdirectory mirrors the repository, so `#include "zmij/zmij.c"`
/// resolves the same from `runtime/c` and from a directory this emitted.
pub const ZMIJ_HEADER_NAME: &str = "zmij/zmij-c.h";
pub const ZMIJ_HEADER: &str = include_str!("../../../../../runtime/c/zmij/zmij-c.h");
pub const ZMIJ_SOURCE_NAME: &str = "zmij/zmij.c";
pub const ZMIJ_SOURCE: &str = include_str!("../../../../../runtime/c/zmij/zmij.c");
/// Decimal text to the nearest double, `ffc.h` (a C99 port of `fast_float`),
/// vendored unedited as an `ffc/` subdirectory and included by
/// `nts_runtime.c`, for the reason zmij is.
pub const FFC_HEADER_NAME: &str = "ffc/ffc.h";
pub const FFC_HEADER: &str = include_str!("../../../../../runtime/c/ffc/ffc.h");
/// `StringView`'s C half, included by the runtime header and shipped beside it
/// so a foreign C or C++ file can read a lent string without that header.
pub const STRING_VIEW_HEADER_NAME: &str = "nts_string_view.h";
pub const STRING_VIEW_HEADER: &str = include_str!("../../../../../runtime/c/nts_string_view.h");
pub const RUNTIME_SOURCE_NAME: &str = "nts_runtime.c";
/// Where this program's claims about foreign declarations are written, for a
/// consumer to `#include` after the headers that really declare them.
/// A `.c` and not a `.h`: the witness is a complete translation unit that
/// includes the headers its bindings name, so it is compiled, not included.
/// While it was a fragment, what it compared against was chosen by whoever
/// wrote the enclosing file -- and that choice decides the answer.
pub const NATIVE_WITNESS_NAME: &str = "native_witness.c";
pub const RUNTIME_SOURCE: &str = include_str!("../../../../../runtime/c/nts_runtime.c");
pub const CLOSED_PAIR_RUNTIME_SOURCE_NAME: &str = "nts_runtime_closed_pairs.c";
pub const CLOSED_PAIR_RUNTIME_SOURCE: &str = concat!(
    "#define NTS_CLOSED_PAIRS 1\n",
    include_str!("../../../../../runtime/c/nts_runtime.c")
);
const NUMERIC_VIEW_RUNTIME_SOURCE: &str = concat!(
    "#define NTS_NUMERIC_ERASED_VIEWS 1\n",
    include_str!("../../../../../runtime/c/nts_runtime.c")
);
const CLOSED_PAIR_NUMERIC_VIEW_RUNTIME_SOURCE: &str = concat!(
    "#define NTS_CLOSED_PAIRS 1\n#define NTS_NUMERIC_ERASED_VIEWS 1\n",
    include_str!("../../../../../runtime/c/nts_runtime.c")
);

/// A library can receive a view from another product. A closed application
/// needs bigint dispatch only if it can construct or receive a bigint view.
fn numeric_erased_views(program: &nts_core::hir::Program) -> bool {
    use nts_core::hir::{Callee, HirType, ManagedType, OpKind, reachable::OwnedRoots};
    matches!(program.roots, Some(OwnedRoots::Entry(_)))
        && !program
            .funcs
            .iter()
            .flat_map(nts_core::hir::Func::placed)
            .any(|op| {
                matches!(&op.ty, HirType::Managed(ManagedType::View(kind)) if kind.is_bigint())
                    || match &op.kind {
                        OpKind::Call {
                            callee: Callee::Native(_),
                            ..
                        } => true,
                        OpKind::Call {
                            callee: Callee::External(name),
                            ..
                        } => {
                            name == "nts_view_from_elements"
                                || name == "nts_bigint_view_new"
                                || (op.ty == HirType::Erased
                                    && nts_core::hir::runtime::raising(name).is_none())
                        }
                        _ => false,
                    }
            })
}

/// The native runtime selected from the prepared program and its emitted code.
#[must_use]
pub fn runtime_source(program: &nts_core::hir::Program, text: &str) -> Support<'static> {
    let pairs = nts_codegen_common::release::reaches_closed_pairs(text);
    let (name, contents) = match (pairs, numeric_erased_views(program)) {
        (false, false) => (RUNTIME_SOURCE_NAME, RUNTIME_SOURCE),
        (true, false) => (CLOSED_PAIR_RUNTIME_SOURCE_NAME, CLOSED_PAIR_RUNTIME_SOURCE),
        (false, true) => ("nts_runtime_numeric_views.c", NUMERIC_VIEW_RUNTIME_SOURCE),
        (true, true) => (
            "nts_runtime_closed_pairs_numeric_views.c",
            CLOSED_PAIR_NUMERIC_VIEW_RUNTIME_SOURCE,
        ),
    };
    Support {
        name,
        contents,
        compiled: true,
    }
}

/// The libuv host, for a standalone program.
///
/// Separate from the runtime because it is a *choice*: an embedder with its
/// own loop supplies its own host and links none of this, and a library
/// product has no loop at all. Written beside the program only when one is
/// asked for.
pub const UV_HOST_HEADER_NAME: &str = "nts_uv_host.h";
pub const UV_HOST_HEADER: &str = include_str!("../../../../../runtime/c/nts_uv_host.h");
pub const UV_HOST_SOURCE_NAME: &str = "nts_uv_host.c";
pub const UV_HOST_SOURCE: &str = include_str!("../../../../../runtime/c/nts_uv_host.c");
pub const GLIB_HOST_HEADER_NAME: &str = "nts_glib_host.h";
pub const GLIB_HOST_HEADER: &str = include_str!("../../../../../runtime/c/nts_glib_host.h");
pub const GLIB_HOST_SOURCE_NAME: &str = "nts_glib_host.c";
pub const GLIB_HOST_SOURCE: &str = include_str!("../../../../../runtime/c/nts_glib_host.c");
/// What a program that connects a signal needs of `GObject`: the connection
/// the collector can see through (`nts_gobject_connect`). Only for such a
/// program, which is what brings libgobject into the link.
pub const GOBJECT_HEADER_NAME: &str = "nts_gobject.h";
pub const GOBJECT_HEADER: &str = include_str!("../../../../../runtime/c/nts_gobject.h");
pub const GOBJECT_SOURCE_NAME: &str = "nts_gobject.c";
pub const GOBJECT_SOURCE: &str = include_str!("../../../../../runtime/c/nts_gobject.c");
/// What a program's `GObject` classes need of GTK itself -- a class built from a
/// template -- apart from `nts_gobject.c`, so a program using `GObject` without
/// GTK links none of it. Compiled where the program calls it (`nts_gtk_`).
pub const GTK_HEADER_NAME: &str = "nts_gtk.h";
pub const GTK_HEADER: &str = include_str!("../../../../../runtime/c/nts_gtk.h");
pub const GTK_SOURCE_NAME: &str = "nts_gtk.c";
pub const GTK_SOURCE: &str = include_str!("../../../../../runtime/c/nts_gtk.c");
/// A typed `JSON.parse`'s scan and reads (`nts_json_*` in the runtime
/// header), a translation unit of its own so that only a program that parses
/// links it -- [`reaches_json`] says which.
pub const JSON_SOURCE_NAME: &str = "nts_json.c";
pub const JSON_SOURCE: &str = include_str!("../../../../../runtime/c/nts_json.c");

/// Whether a program's emitted text parses JSON, and so links
/// [`JSON_SOURCE`]. Asked of the text because the text is what is compiled,
/// by every place that builds one (`Emitted::support_files`, the benchmark
/// harness): one answer, not one per builder. `nts_json_number` is
/// `nts_runtime.c`'s and needs nothing more.
#[must_use]
pub fn reaches_json(text: &str) -> bool {
    text.contains("nts_json_tape(")
}

/// The dictionary prototype marker is needed only for a table inspected at
/// runtime. A program that only reads or writes its entries uses the table ABI.
pub const TABLE_PROTOTYPE_HEADER_NAME: &str = "nts_table_prototype.h";
pub const TABLE_PROTOTYPE_HEADER: &str =
    include_str!("../../../../../runtime/c/nts_table_prototype.h");
pub const TABLE_PROTOTYPE_SOURCE_NAME: &str = "nts_table_prototype.c";
pub const TABLE_PROTOTYPE_SOURCE: &str =
    include_str!("../../../../../runtime/c/nts_table_prototype.c");

#[must_use]
pub fn reaches_table_prototype(text: &str) -> bool {
    text.contains("nts_table_new_null_proto(") || text.contains("nts_table_has_null_proto(")
}

/// The Windows Runtime at the boundary: HSTRING, COM counts, activation.
pub const WINRT_SOURCE_NAME: &str = "nts_winrt.c";
pub const WINRT_SOURCE: &str = include_str!("../../../../../runtime/c/nts_winrt.c");
pub const CF_HOST_HEADER_NAME: &str = "nts_cf_host.h";
pub const CF_HOST_HEADER: &str = include_str!("../../../../../runtime/c/nts_cf_host.h");
pub const CF_HOST_SOURCE_NAME: &str = "nts_cf_host.c";
pub const CF_HOST_SOURCE: &str = include_str!("../../../../../runtime/c/nts_cf_host.c");
pub const WIN_HOST_HEADER_NAME: &str = "nts_win_host.h";
pub const WIN_HOST_HEADER: &str = include_str!("../../../../../runtime/c/nts_win_host.h");
pub const WIN_HOST_SOURCE_NAME: &str = "nts_win_host.c";
pub const WIN_HOST_SOURCE: &str = include_str!("../../../../../runtime/c/nts_win_host.c");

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
    pub(super) const fn prefix(self) -> Option<&'static str> {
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
    pub(super) const fn run(self) -> &'static str {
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
pub const UNICODE_HEADER: &str = include_str!("../../../../../runtime/c/nts_unicode.h");
pub const UNICODE_SOURCE_NAME: &str = "nts_unicode.c";
pub const UNICODE_SOURCE: &str = include_str!("../../../../../runtime/c/nts_unicode.c");
/// Normalization (`String.prototype.normalize`), emitted beside the runtime
/// only for a program that calls it, with its generated tables
/// ([`normalize_tables::header`]).
pub const NORMALIZE_SOURCE_NAME: &str = "nts_normalize.c";
pub const NORMALIZE_SOURCE: &str = include_str!("../../../../../runtime/c/nts_normalize.c");

/// One file a program needs beside `program.c`.
///
/// `compiled` is what separates a translation unit from a header: the caller
/// puts those on the command line and merely writes the rest. Saying it here
/// rather than letting each caller match on `.c` means the several places that
/// build a program cannot disagree about it -- and there is nothing to get
/// wrong when a helper arrives with a new file.
#[derive(Clone, Copy, Debug)]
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
pub(super) const WINRT_HELPERS: [&str; 18] = [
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
        TABLE_PROTOTYPE_HEADER_NAME,
        TABLE_PROTOTYPE_SOURCE_NAME,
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
    pub lower: Casing,
    pub upper: Casing,
    pub normalization: Normalization,
    /// `RegExp` sets generated from the UCD (`\p{…}`), printed into the
    /// program's own matcher tables: they link no runtime file, and owe only
    /// the Unicode data notice.
    pub regexp_sets: bool,
}

/// What a program converts in one direction, each level including the one
/// below it: the language's mappings, and over them the `az`/`tr`, `lt` and
/// `el` rules a locale-sensitive conversion applies.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Ord, PartialOrd)]
pub enum Casing {
    #[default]
    None,
    Root,
    Locale,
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
        lower: Casing::None,
        upper: Casing::None,
        normalization: Normalization::None,
        regexp_sets: false,
    };
    pub const ALL: Self = Self {
        lower: Casing::Locale,
        upper: Casing::Locale,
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
        self.lowers() || self.uppers()
    }

    /// Whether anything is lowercased.
    #[must_use]
    pub const fn lowers(self) -> bool {
        !matches!(self.lower, Casing::None)
    }

    /// Whether anything is uppercased.
    #[must_use]
    pub const fn uppers(self) -> bool {
        !matches!(self.upper, Casing::None)
    }

    /// Whether the locales' rules are applied in either direction.
    #[must_use]
    pub const fn locale_case(self) -> bool {
        matches!(self.lower, Casing::Locale) || matches!(self.upper, Casing::Locale)
    }

    /// Whether normalization (`nts_normalize.c`) is linked.
    #[must_use]
    pub const fn normalization(self) -> bool {
        !matches!(self.normalization, Normalization::None)
    }

    pub(super) fn union(self, other: Self) -> Self {
        Self {
            lower: self.lower.max(other.lower),
            upper: self.upper.max(other.upper),
            normalization: self.normalization.max(other.normalization),
            regexp_sets: self.regexp_sets || other.regexp_sets,
        }
    }

    /// Every helper that reaches the tables, with what it needs of them.
    const HELPERS: [(&'static str, Self); 12] = {
        let lower = Self {
            lower: Casing::Root,
            ..Self::NONE
        };
        let upper = Self {
            upper: Casing::Root,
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
            (
                "nts_str_to_locale_lower_case",
                Self {
                    lower: Casing::Locale,
                    ..Self::NONE
                },
            ),
            (
                "nts_str_to_locale_upper_case",
                Self {
                    upper: Casing::Locale,
                    ..Self::NONE
                },
            ),
            ("nts_str_normalize_nfc", canonical),
            ("nts_str_normalize_nfd", canonical),
            ("nts_str_normalization_form", canonical),
            ("nts_str_normalize_nfkc", both),
            ("nts_str_normalize_nfkd", both),
            ("nts_str_normalize", both),
        ]
    };

    /// Note one helper name a written call names.
    pub(super) fn record(&mut self, name: &str) {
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
