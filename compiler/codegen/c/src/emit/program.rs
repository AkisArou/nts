use super::calls::emit_closure_call_slot;
use super::context::{BodyUses, Emission};
use super::descriptors::{
    descriptors_reached, emit_descriptors, emit_object_descriptors, typed_array_elements,
};
use super::functions::{BodyEmitter, emit_bodies};
use super::globals::emit_globals;
use super::layouts::{Demand, emit_object_types, layout_of};
use super::literals::{emit_key_names, emit_literals, emit_templates};
use super::native::{
    counting_declarations, emit_bridges, external_abi_diagnostics, external_prototypes,
    native_preamble, witness_file,
};
use super::support::{
    GOBJECT_HEADER, GOBJECT_HEADER_NAME, GOBJECT_SOURCE, GOBJECT_SOURCE_NAME, GTK_HEADER,
    GTK_HEADER_NAME, GTK_SOURCE, GTK_SOURCE_NAME, JSON_SOURCE, JSON_SOURCE_NAME,
    NATIVE_WITNESS_NAME, RUNTIME_HEADER_NAME, Support, TABLE_PROTOTYPE_HEADER,
    TABLE_PROTOTYPE_HEADER_NAME, TABLE_PROTOTYPE_SOURCE, TABLE_PROTOTYPE_SOURCE_NAME,
    UNICODE_HEADER_NAME, UnicodeNeeds, WINRT_HELPERS, WINRT_SOURCE, WINRT_SOURCE_NAME,
    reaches_json, reaches_table_prototype, support_files,
};
use super::{EntryAbi, PublishedEntries, com, dispatch_abi, header, native_memory, objc, regexp};
use nts_codegen_common::CodeWriter;
use nts_codegen_common::emission_reach::{Projection, Reached};
use nts_codegen_common::literals::Pool as Literals;
use nts_codegen_common::product::Product;
use nts_codegen_common::publication::{claim_construction_entries, construction_entries};
use nts_codegen_common::release::TypedReleases;
use nts_core::hir::native::NativeAbi;
use nts_core::hir::reachable::{OwnedRoots, Roots};
use nts_core::hir::string_units::{self, FuncViews};
use nts_core::hir::{Callee, ClassId, Func, Layout, OpKind, Program};
use nts_diagnostics::Diagnostic;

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
    runtime: Support<'static>,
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
        if let Some(runtime) = files
            .iter_mut()
            .find(|file| file.name == super::support::RUNTIME_SOURCE_NAME)
        {
            runtime.contents = self.runtime.contents;
        }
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
        if reaches_table_prototype(text) {
            files.extend([
                Support {
                    name: TABLE_PROTOTYPE_HEADER_NAME,
                    contents: TABLE_PROTOTYPE_HEADER,
                    compiled: false,
                },
                Support {
                    name: TABLE_PROTOTYPE_SOURCE_NAME,
                    contents: TABLE_PROTOTYPE_SOURCE,
                    compiled: true,
                },
            ]);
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
        let runtime = super::support::runtime_source(plan.program(), writer.text());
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
            runtime,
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
        if program
            .source
            .native_funcs()
            .any(|func| func.name == *emitted)
        {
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

impl<'p> Projection<'p> for EntryAbi<'p> {
    fn is_entry(&self, func: &Func) -> bool {
        self.source_symbols.is_public(&func.name)
    }

    fn constructed_classes(&self) -> impl Iterator<Item = ClassId> {
        construction_entries(self.program())
            .into_iter()
            .map(|entry| entry.class.receiver)
    }

    fn row_targets(&self, layout: &'p Layout) -> impl Iterator<Item = &'p str> {
        self.physical_row(layout)
            .into_iter()
            .flatten()
            .flatten()
            .map(dispatch_abi::RowTarget::function)
    }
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
    // Keep diagnostics from the original ABI validation in their assembly
    // position, including diagnostics on a foreign call in a refused body.
    let abi_diagnostics = external_abi_diagnostics(program, abi);
    let reached = Reached::settle(
        plan.program(),
        bodies.iter().map(|(_, _, func, _)| *func),
        &refused,
        plan,
    );
    emission.reached = Some(&reached);
    let program = &emission;
    let mut emitter = None;
    let bodies = match reached_bodies(
        bodies,
        &reached,
        program.source,
        &literals,
        |func, views, edited| {
            emitter
                .get_or_insert_with(|| {
                    BodyEmitter::new(
                        program,
                        abi,
                        (&cycles, &typed),
                        (&literals, program.product.enters(uses_runtime_helper)),
                    )
                })
                .emit_replanned(func, views, edited)
        },
    ) {
        Ok(bodies) => bodies,
        Err((name, diagnostic)) => {
            refused.push(name);
            diagnostics.push(diagnostic);
            return Emitted::empty(writer, diagnostics, refused, plan);
        }
    };
    let matcher_ids = reached
        .bodies()
        .flat_map(nts_core::hir::Func::placed)
        .filter_map(|op| match &op.kind {
            OpKind::RegExpMatcher(matcher) => Some(program.regexps.index(matcher)),
            _ => None,
        })
        .collect();
    let regexps = program.regexps.select_native(&matcher_ids);
    // Recorded now, from the bodies that survived, and so before the
    // translation unit below is assembled: the `#include` and the shipped
    // tables both read this one recording.
    let unicode_needs = recorded_unicode_needs(&bodies).union(UnicodeNeeds {
        regexp_sets: regexps.prints_unicode_data(),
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
    let demand = Demand::of(&reached);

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
    if bodies
        .iter()
        .any(|(_, body, _, _)| reaches_table_prototype(body.text()))
    {
        writer.line(
            &origin,
            format!("#include \"{TABLE_PROTOTYPE_HEADER_NAME}\""),
        );
    }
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
    let regexp_text = regexp::emit(&regexps, &literals);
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
    for prototype in external_prototypes(program, abi) {
        writer.line(&origin, prototype);
    }
    diagnostics.extend(abi_diagnostics);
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
    let literal_definitions = literals.definitions(&kept);
    emit_literals(
        &mut writer,
        &origin,
        &literal_definitions,
        (program.product, uses_runtime_helper),
    );
    emit_key_names(
        &mut writer,
        &origin,
        &literals,
        &literals.name_lists(&kept),
        &literal_definitions,
    );
    for line in regexp_text.lines() {
        writer.line(&origin, line);
    }
    writer.append(data);
    let mut published_values = rustc_hash::FxHashMap::default();
    if let Err(diagnostic) = emit_globals(
        &mut writer,
        program,
        &reached.globals,
        &mut published_values,
    ) {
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
    let runtime = super::support::runtime_source(program, writer.text());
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
        runtime,
    }
}

type RenderedBody<'p> = (String, CodeWriter, &'p Func, BodyUses);

/// Reuse successful text when both the body and its view schedule still
/// match. Pruning a reader can invalidate presence facts in other bodies, so
/// replan from the entire settled body view before comparing the schedules.
fn reached_bodies<'e>(
    bodies: Vec<RenderedBody<'_>>,
    reached: &'e Reached<'_>,
    source: &Program,
    literals: &Literals,
    mut emit: impl FnMut(
        &Func,
        Option<&FuncViews>,
        bool,
    ) -> Result<(String, CodeWriter, BodyUses), Diagnostic>,
) -> Result<Vec<RenderedBody<'e>>, (String, Diagnostic)> {
    let replanned = reached.has_body_edits().then(|| {
        let roots = source
            .roots
            .as_ref()
            .map_or(Roots::EveryExport, OwnedRoots::as_roots);
        let bodies: Vec<_> = reached.bodies().collect();
        string_units::plan_selected(source, roots, &bodies)
    });
    let mut emitted = Vec::new();
    let mut live = reached.bodies().peekable();
    for (signature, body, original, uses) in bodies {
        let Some(func) = live.next_if(|func| func.name == original.name) else {
            continue;
        };
        let edited = !std::ptr::eq(func, original);
        let views_changed = replanned
            .as_ref()
            .is_some_and(|views| views.of(func) != source.string_views.of(original));
        if edited || views_changed {
            let views = replanned.as_ref().and_then(|views| views.of(func));
            literals.discard_body(&func.name);
            let (signature, body, uses) =
                emit(func, views, edited).map_err(|diagnostic| (func.name.clone(), diagnostic))?;
            emitted.push((signature, body, func, uses));
        } else {
            emitted.push((signature, body, func, uses));
        }
    }
    Ok(emitted)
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
