//! The third backend: JVM class files.
//!
//! # What it is for
//!
//! TypeScript compiled for the JVM, with the platform collector owning every
//! object. It writes *class files*, through `compiler/jvm-emitter`, and
//! not Java source: `codegen/common` hands every backend a flat list of blocks
//! with jumps between them, C and JVM bytecode both have `goto`, and Java does
//! not. Each class carries a `SourceFile` and a `LineNumberTable` built from the
//! origin of every instruction.
//!
//! # What it does not decide
//!
//! Block order, the copies a block-parameter edge implies, and the conversions
//! at a runtime boundary are all `nts-codegen-common`'s and `hir::runtime`'s.
//! This is a printer, the same way the C backend is, and for the same reason:
//! two emitters answering one question differently is the failure that crate
//! exists to prevent.
//!
//! What *is* decided here, and is not in the other two:
//!
//! - **The JVM object model.** TypeScript objects are ordinary JVM references
//!   and the platform collector owns them. So no descriptors, no header, no
//!   retains -- and a function carrying `Retain` or `Release` is refused rather
//!   than emitted with them dropped, because a build that silently ignored them
//!   would have its lifetimes come from somewhere unexplained.
//! - **Where Java is not JavaScript.** `Math.min`, `max`, `floor`, `ceil`,
//!   `abs` and `sqrt` agree with the language exactly, including on `NaN` and
//!   the sign of zero, so they are called directly -- C's `fmin`/`fmax` do not
//!   and the native runtime has to provide its own. `d2i`, `Math.round` and
//!   `Double.toString` do *not* agree, and each has a helper in `runtime/jvm`.
//!
//! # Refused, not approximated
//!
//! What this backend cannot spell is refused **by name**, and the refusal
//! names the construct. A backend that emits something for every input is a
//! backend nobody can trust the output of.

pub mod body;
#[cfg(test)]
extern crate self as nts_codegen_jvm;
mod builder;
pub mod closures;
mod entry;
mod face;
#[cfg(test)]
mod field_cost_tests;
mod field_storage;
mod fuse;
pub mod generated_members;
mod guarded_members;
pub mod hierarchy;
mod key_names;
mod literal_data;
mod member_identity;
mod member_pairs;
mod optional;
mod program;
pub mod program_runtime;
mod publication;
mod regexp;
mod shared_reactions;
pub use program::JvmProgram;
mod intcall;
pub mod ops;

/// Whether this backend provides the runtime helper `helper`: whether its closed
/// table maps it to the JVM runtime (`ops::external`, or `ops::json_external`
/// in either tape form) or renders it inline (`ops::inline`). The answer to a
/// `typeof` of an intrinsic here (`nts_core::hir::features`).
#[must_use]
pub fn provides(helper: &str) -> bool {
    ops::external(helper).is_some()
        || ops::json_external(helper, false).is_some()
        || ops::inline(helper).is_some()
}
mod loop_helpers;
pub mod split;
mod split_faces;
pub mod types;
mod unbox;
pub mod widen;

use std::collections::BTreeSet;

use nts_core::hir::{FunctionName, Printed, Program};
use nts_diagnostics::Diagnostic;
use nts_jvm_emitter::class::access;
use nts_jvm_emitter::code::Code;
use nts_jvm_emitter::{Class, ClassBuilder, Kind, Pool, VType};
use rustc_hash::{FxHashMap, FxHashSet};

pub use body::{PROGRAM, RUNTIME, program_class};
pub use types::DEFAULT_PACKAGE;

fn name_refusal(program: &JvmProgram<'_>, reason: String) -> Diagnostic {
    Diagnostic::error("NTS4004", reason, program_origin(program).location)
}

/// The static a standalone program's launcher calls.
///
/// Module evaluation has one catalogue role, shared by the actual function
/// publication and the standalone launcher. It is never source-mangled.
#[must_use]
pub fn module_init_method() -> String {
    generated_members::MODULE_INIT.to_owned()
}

/// The runtime, as a jar.
///
/// Embedded rather than built: `nts` compiles TypeScript to class files with no
/// JDK on the machine, and only *running* the result needs one. The jar is
/// checked in and `tests/runtime_jar.rs` rebuilds it and compares byte for byte
/// wherever a JDK is present -- the same rule `codegen/llvm`'s signature test
/// states for clang, and for the same reason: a generated artifact is safe to
/// check in exactly as long as something notices when it drifts.
pub const RUNTIME_JAR: &[u8] = include_bytes!("../../../../runtime/jvm/nts-runtime.jar");
pub const RUNTIME_JAR_NAME: &str = "nts-runtime.jar";

pub use program_runtime::{ProgramRuntime, program_runtime};

/// The whole runtime jar, which [`program_runtime`] selects from for a program.
///
/// The embedded jar, unless `NTS_JVM_RUNTIME_JAR` names a file -- which lets a
/// test swap in a deliberately broken runtime without rebuilding this crate.
/// That is what `tooling/differential/tests/jvm_sabotage.rs` uses, and the
/// override exists for it: a suite that has never been made to fail is a suite
/// nobody has evidence about, and rebuilding Rust to find out is slow enough
/// that the evidence would be gathered by hand and then decay.
///
/// A missing or unreadable file is the embedded jar rather than an error,
/// because this is a debugging aid and a typo in it should not change what a
/// production build emits.
#[must_use]
pub fn runtime_jar() -> std::borrow::Cow<'static, [u8]> {
    if let Some(bytes) =
        std::env::var_os("NTS_JVM_RUNTIME_JAR").and_then(|path| std::fs::read(path).ok())
    {
        return std::borrow::Cow::Owned(bytes);
    }
    std::borrow::Cow::Borrowed(RUNTIME_JAR)
}

#[derive(Debug)]
pub struct Emitted {
    pub classes: Vec<Class>,
    pub diagnostics: Vec<Diagnostic>,
    regexp_unicode_data: bool,
}

impl Emitted {
    /// Whether every function was rendered. A caller that links anyway gets a
    /// `NoSuchMethodError` naming a method, which is a worse failure than this.
    #[must_use]
    pub fn is_complete(&self) -> bool {
        self.diagnostics.is_empty()
    }
}

/// Render a whole program as class files.
///
/// A function this cannot render is *absent* and reported, exactly as the C and
/// LLVM backends do.
#[must_use]
pub fn emit(program: &Program) -> Emitted {
    emit_into(types::DEFAULT_PACKAGE, program)
}

/// A class the program writes over a foreign one is registered with, or
/// composed by, that foreign runtime (Objective-C's, the Windows Runtime's),
/// which a JVM has none of: each refused by name, at its first method.
fn foreign_classes_refused(program: &JvmProgram<'_>) -> Vec<Diagnostic> {
    program
        .foreign_classes
        .iter()
        .filter_map(|class| {
            let at = class
                .methods
                .first()
                .and_then(|method| program.funcs.iter().find(|func| func.name == method.function))
                .or_else(|| program.funcs.first())?;
            Some(Diagnostic::error(
                "NTS4002",
                match class.family {
                    nts_core::hir::native::Family::Com => format!(
                        "a class the program writes over a composable Windows Runtime class (`{}`), which only a Windows program's runtime composes",
                        class.name
                    ),
                    _ => format!("an Objective-C class the program declares (`{}`), which only an Apple program's runtime registers", class.name),
                },
                at.origin.location,
            ))
        })
        .collect()
}

/// Emit into a named package.
#[must_use]
pub fn emit_into(package: &str, program: &Program) -> Emitted {
    let outlined = loop_helpers::outline(program);
    let empty = FxHashSet::default();
    let (program, helpers) = outlined
        .as_ref()
        .map_or((program, &empty), |(program, names)| (program, names));
    let (emitted, too_long) = emit_program(package, &JvmProgram::new(program), helpers);
    if too_long.is_empty() {
        return emitted;
    }
    split_and_emit(package, program, &too_long, helpers).unwrap_or(emitted)
}

/// The functions whose bodies came out past the class file's method-size
/// limit, split into helpers ([`split`]), and the program emitted again --
/// on that failure only, so a program whose every body fits pays nothing.
///
/// A try that leaves a body still too long (a helper, or the function
/// itself) starts again from the program as lowered with half the run
/// budget. A function no split helps keeps its decline, `None` when no
/// function could be split at all.
fn split_and_emit(
    package: &str,
    program: &Program,
    too_long: &[String],
    outlined: &FxHashSet<String>,
) -> Option<Emitted> {
    let mut budget = split::FIRST_BUDGET;
    let mut emitted = None;
    for _ in 0..split::TRIES {
        let mut taken: FxHashSet<String> = program
            .funcs
            .iter()
            .map(|func| nts_codegen_common::symbols::jvm_member_name(&func.name))
            .collect();
        let mut split_program = program.clone();
        let mut helpers = outlined.clone();
        let mut added = Vec::new();
        for func in &mut split_program.funcs {
            if !too_long.contains(&func.name) {
                continue;
            }
            if let Some((rewritten, extra)) =
                split::split_for_method_limit(func, budget, &mut taken)
            {
                *func = rewritten;
                helpers.extend(extra.iter().map(|helper| helper.name.clone()));
                added.extend(extra);
            }
        }
        if added.is_empty() {
            break;
        }
        split_program.funcs.extend(added);
        let (again, still) = emit_program(package, &JvmProgram::new(&split_program), &helpers);
        emitted = Some(again);
        if still.is_empty() || budget / 2 < split::MIN_BUDGET {
            break;
        }
        budget /= 2;
    }
    emitted
}

/// [`emit_into`], over the facts this backend derives once, and the names of
/// the functions declined only for a body past the method-size limit.
/// `helpers` are the functions a split made: private, synthetic, and named
/// by nothing outside the program class.
#[expect(clippy::too_many_lines, reason = "over 100 lines once formatted")]
fn emit_program(
    package: &str,
    program: &JvmProgram<'_>,
    helpers: &FxHashSet<String>,
) -> (Emitted, Vec<String>) {
    let mut too_long = Vec::new();
    let naming = member_identity::errors(program);
    if !naming.is_empty() {
        return (
            Emitted {
                classes: Vec::new(),
                regexp_unicode_data: false,
                diagnostics: naming
                    .into_iter()
                    .map(|reason| {
                        Diagnostic::error("NTS4004", reason, program_origin(program).location)
                    })
                    .collect(),
            },
            too_long,
        );
    }
    let mut pool = Pool::new();
    let mut diagnostics = foreign_classes_refused(program);
    let program_class = body::program_class(package);
    let mut builder = ClassBuilder::new(&program_class, "java/lang/Object");
    builder.access = access::PUBLIC | access::SUPER | access::FINAL;
    builder.source_file = Some("nts".to_owned());

    // Module-scope storage, as static fields. Private unless the program
    // exports it, for the reason the C backend makes it `static`: a name
    // outside the program is a name something outside can collide with.
    for (at, global) in program.globals.iter().enumerate() {
        let Some(descriptor) =
            program.global_descriptor(types::Shape::packaged(program, package), at)
        else {
            diagnostics.push(Diagnostic::error(
                "NTS4002",
                format!(
                    "a module-scope `{}` of unrepresentable type: {}",
                    global.name,
                    types::describe(&global.ty)
                ),
                global.origin.location,
            ));
            continue;
        };
        let visibility = if global.exported {
            access::PUBLIC
        } else {
            access::PRIVATE
        };
        builder.field(
            visibility | access::STATIC,
            program.global_field(at).to_owned(),
            descriptor,
        );
    }

    // One static instance per closure class that `ClosureStatic` names.
    //
    // A closure standing for a named function captures nothing, so there is
    // nothing to distinguish two of them -- and `finish === finish` has to be
    // true, because an event emitter removing a listener finds it by exactly
    // that comparison. One instance, immortal, and identity falls out of
    // `if_acmpeq` rather than needing a rule.
    //
    // On `nts/gen/Program` rather than as an `INSTANCE` on each closure class,
    // because which closure types are used as values is a fact about the
    // *program* -- a scan of its operations -- and `object_class` sees one
    // layout at a time. `LambdaMetafactory` is wrong here for a reason no
    // API level reaches: it does not promise one instance. The floor is 29 and
    // would run an `invoke-custom` happily; identity is what rules it out.
    // Built after the functions, below: which closures need one is a fact about
    // the functions that *render*, not every function the program carries.
    if let Err(error) = builder.default_constructor(&program_origin(program), &mut pool) {
        diagnostics.push(Diagnostic::error(
            "NTS4003",
            format!("the generated constructor could not be written: {error}"),
            program_origin(program).location,
        ));
    }

    // One decision for the whole program: a field and the values that flow

    // through it are widened together or not at all. See `widen`.

    let templates = nts_core::hir::templates::present(program);
    let plan = widen::plan(package, program);
    let mut declined: Vec<(&nts_core::hir::Func, Diagnostic)> = Vec::new();
    let mut regexp_matchers = BTreeSet::new();
    let mut literal_classes = Vec::new();
    // An alias or namespace can publish a function whose own declaration has
    // no export modifier. Preserve those entries using the recorded surface.

    for func in &program.funcs {
        // An abstract declaration is carried in `program.funcs` so that a call
        // through the slot can take its descriptor from somewhere, and that is
        // the whole of what it is for: nothing calls it, because an abstract
        // class is never instantiated and every reachable receiver is a
        // subclass whose override filled the slot. So there is no body to
        // emit. `object_class` gives it `ACC_ABSTRACT` with no `Code` instead.
        //
        // The flag is what makes this readable rather than inferred. The shape
        // is otherwise "one block, `Unreachable`, no operations beyond
        // `Param`" -- which is also exactly what a function that legitimately
        // cannot return looks like, and emitting nothing for one of those
        // would be a linkage error at the call site rather than dead bytes.
        if func.abstract_declaration || program.is_signature_only(&func.name) {
            continue;
        }
        match render(
            package,
            program,
            func,
            &plan,
            &mut pool,
            templates,
            &mut regexp_matchers,
        ) {
            Ok(Rendered {
                name,
                signature,
                body,
                literals,
            }) => {
                literal_classes.extend(literals);
                // javac cannot reference synthetic methods, while generated
                // bytecode can. Public free functions keep their source entry;
                // member_forwarders publishes instance methods on their class.
                let synthetic = if !program.public_entry(func) || method_of(program, func).is_some()
                {
                    access::SYNTHETIC
                } else {
                    0
                };
                let access =
                    if helpers.contains(&func.name) || program.strings.parameter(func).is_some() {
                        access::PRIVATE | access::STATIC | access::SYNTHETIC
                    } else {
                        access::PUBLIC | access::STATIC | synthetic
                    };
                if let Err(diagnostic) = publish(
                    package,
                    &mut builder,
                    program,
                    func,
                    access,
                    &name,
                    &signature,
                    body,
                    &mut pool,
                ) {
                    // The implementation was published; only its Java entry
                    // failed. Its internal callers and closure dependencies
                    // remain live.
                    diagnostics.push(diagnostic);
                }
            }
            Err(refused) => {
                if refused.too_long {
                    too_long.push(func.name.clone());
                }
                declined.push((func, refused.diagnostic));
            }
        }
    }
    // A singleton only for a closure a rendered function names. A declined
    // function becomes a stub that refuses by name, so its `ClosureStatic`
    // reads nothing; building its closure anyway allocated, in `<clinit>`, an
    // instance of a class whose every body lowering had refused -- no method at
    // all, and an `abstract erased_call$raises` it never implements (timers'
    // `Closure59`, built only for a declined `emitDestroy@raises`, 2026-10-04).
    let skipped: rustc_hash::FxHashSet<&str> = declined
        .iter()
        .map(|(func, _)| func.name.as_str())
        .collect();
    if let Err(error) = initialize_statics(package, program, &skipped, &mut builder, &mut pool) {
        diagnostics.push(error);
        return (
            Emitted {
                classes: Vec::new(),
                diagnostics,
                regexp_unicode_data: false,
            },
            too_long,
        );
    }

    // Which bound interfaces each closure is handed to; see
    // `closure_interfaces`. Computed once rather than per layout, because it
    // is a walk of every operation in the program.
    let (handed_to, reactions) = (closure_interfaces(program), reaction_types(program));
    let mut publications = publication::Plan::new(package, program);

    // **Lambda overloads, last**, because they add methods to the program class
    // and read every exported signature to decide which. Doing it inside the
    // loop above would ask the same question once per function.
    diagnostics.extend(lambda_overloads(
        package,
        program,
        &mut builder,
        &mut pool,
        &program_origin(program),
        &mut publications,
    ));
    let mut published =
        match publications.materialize(&plan, &handed_to, &reactions, &mut diagnostics) {
            Ok(published) => published,
            Err(conflicts) => {
                diagnostics.extend(conflicts);
                return (
                    Emitted {
                        classes: Vec::new(),
                        diagnostics,
                        regexp_unicode_data: false,
                    },
                    too_long,
                );
            }
        };

    finish_classes(
        package,
        program,
        declined,
        published.classes(),
        &mut diagnostics,
        &mut builder,
        &mut pool,
    );
    let origin = program_origin(program);
    let generated = regexp::emit(package, &program.regexps, &regexp_matchers, &origin)
        .and_then(|matchers| Ok((matchers, program.key_names.emit(package, &origin)?)));
    let ((matchers, regexp_unicode_data), key_names) = match generated {
        Ok(output) => output,
        Err(error) => {
            diagnostics.push(Diagnostic::error(
                "NTS4004",
                format!("a generated RegExp or key class could not be written: {error}"),
                origin.location,
            ));
            return (
                Emitted {
                    classes: Vec::new(),
                    diagnostics,
                    regexp_unicode_data: false,
                },
                too_long,
            );
        }
    };
    published.extend(key_names);
    published.extend(matchers);
    published.extend(literal_classes);
    match member_pairs::attribute(program, published.classes(), &builder) {
        Ok(attribute) => builder
            .attributes
            .push((generated_members::RAISING_PAIRS.to_owned(), attribute)),
        Err(message) => diagnostics.push(Diagnostic::error(
            "NTS4004",
            message,
            program_origin(program).location,
        )),
    }
    let emitted = match builder.build(pool) {
        Ok(class) => Emitted {
            classes: published.finish(class),
            diagnostics,
            regexp_unicode_data,
        },
        Err(error) => {
            diagnostics.push(Diagnostic::error(
                "NTS4004",
                format!("the program class could not be written: {error}"),
                program_origin(program).location,
            ));
            Emitted {
                classes: Vec::new(),
                diagnostics,
                regexp_unicode_data: false,
            }
        }
    };
    (emitted, too_long)
}

/// One class per layout: what it extends, the fields it declares, the
/// constructor `new` needs, and one forwarder per dispatch slot.
///
/// # `readonly` is not `ACC_FINAL` here
///
/// A TypeScript constructor is an ordinary method called after `new`, and since
/// JDK 9 a `putfield` to a final field outside its declaring `<init>` throws
/// `IllegalAccessError`. Inlining the constructor body into `<init>` would buy
/// the flag and cost the verifier's `uninitializedThis` state; it is a later
/// step and only worth taking if `benchmarks/cases/objects` says the JIT cares.
/// The fields one class adds, which is not the fields its objects have.
///
/// A base's fields are a prefix of the derived's, so redeclaring them here
/// would give the object two of each and leave `getfield` reading whichever the
/// descriptor named.
fn declare_fields(
    package: &str,
    program: &JvmProgram<'_>,
    layout: &nts_core::hir::Layout,
    plan: &widen::Plan,
    builder: &mut ClassBuilder,
    interface: bool,
    origin: &nts_semantic_schema::Origin,
) -> Result<(), Diagnostic> {
    #[cfg(debug_assertions)]
    for index in 0..layout.fields.len() {
        let owner = hierarchy::declares_field(program, layout, index);
        debug_assert!(
            hierarchy::ancestry(program, layout)
                .iter()
                .any(|ancestor| std::ptr::eq(*ancestor, owner))
                && index >= hierarchy::inherited(program, owner)
                && index < owner.fields.len(),
            "{}.{} names a field owner that does not declare it in the emitted ancestry",
            layout.name,
            index,
        );
    }
    // Two properties that mangle to one field name.
    //
    // `jvm_member_name` still maps ASCII punctuation to `$`, which is not
    // injective: `class C { "a.b": number; "a$b": number }` declares two
    // properties and produces two `public int a$b;` in one class file. The JVM
    // refuses that at load -- `ClassFormatError: Duplicate field name` -- so
    // the program is not miscompiled today so much as unloadable, and where
    // the descriptors happen to differ it is worse, because then it loads and
    // the two properties are told apart by their *types*, which is a rule
    // nobody can hold in their head.
    //
    // **Resolved by index first, refused only past that.** Each name comes from
    // `hierarchy::field_name`, which is C's rule: the second of a spelling
    // takes its slot index, `a$b_1`. That is what an async frame needed -- a
    // parameter named `state` beside the frame's own `state` declined
    // web-platform's `HttpCache$serve$frame` here and five modules with it.
    // What is left for this check is a property *spelled* like an index
    // suffix, `"a$b_1"` beside `"a b"` and `"a-b"`, which no rule of this
    // shape can tell apart; the refusals fixture holds both.
    let mut spelled: FxHashMap<String, String> = FxHashMap::default();
    let names = hierarchy::declared_names(program, layout)
        .map_err(|reason| name_refusal(program, reason))?;
    for (offset, (field, name)) in hierarchy::declared(program, layout)
        .iter()
        .zip(&names)
        .enumerate()
    {
        if let Some(other) = spelled.insert(name.clone(), field.name.to_string()) {
            return Err(Diagnostic::error(
                "NTS4013",
                format!(
                    "`{}` declares both `{}` and `{}`, which are different properties and \
                     become the same JVM field `{}` -- this backend will not emit a class \
                     the JVM cannot load",
                    layout.name, other, field.name, name
                ),
                origin.location,
            ));
        }
        if interface {
            // A JVM interface has no instance fields, so there is nowhere to
            // put this. Refused by name rather than dropped: an interface whose
            // properties silently vanished would read every one of them as the
            // zero of its type, which is a wrong answer rather than an error.
            return Err(Diagnostic::error(
                "NTS4001",
                format!(
                    "`{}` is implemented by another type and so is emitted as a JVM interface, \
                     but it declares the property `{}` -- an interface has no instance fields \
                     and this backend will not drop one",
                    layout.name, field.name
                ),
                origin.location,
            ));
        }
        let Some(storage) = hierarchy::resolved_field(
            program,
            layout,
            hierarchy::inherited(program, layout) + offset,
        )
        .and_then(|field| {
            field_storage::plan(
                program,
                package,
                field,
                plan.field(&types::class_name(package, layout), name),
            )
        }) else {
            return Err(Diagnostic::error(
                "NTS4006",
                format!(
                    "`{}.{}` has no representation: {}",
                    layout.name,
                    field.name,
                    types::describe(&field.ty)
                ),
                origin.location,
            ));
        };
        builder.field(access::PACKAGE, name.clone(), storage.descriptor);
        if let Some(defined) = storage.defined {
            builder.field(access::PACKAGE | access::SYNTHETIC, defined, "Z");
        }
    }
    Ok(())
}

/// The optional-property presence word, where some program point asks about one
/// of this hierarchy's classes.
///
/// On the root only: a receiver may be typed as any class in the chain, and one
/// field at the root answers for all of them. See `hierarchy::holds_presence`.
///
/// **Refused rather than shadowed if a declared property mangles to the same
/// name.** `declare_fields` makes that check for two *declared* properties and
/// cannot see this one, because it is not in the layout -- so a class with a
/// property spelled to collide would get two `$presence` fields and a
/// `ClassFormatError` at load. That is the failure NTS4013 exists to prevent,
/// arriving from the one direction that check does not cover.
fn declare_presence(
    program: &JvmProgram<'_>,
    layout: &nts_core::hir::Layout,
    builder: &mut ClassBuilder,
    pool: &mut Pool,
    origin: &nts_semantic_schema::Origin,
) -> Result<(), Diagnostic> {
    if builder
        .fields
        .iter()
        .any(|field| field.name == types::PRESENCE)
        && let Some(clash) = hierarchy::declared(program, layout)
            .iter()
            .zip(
                hierarchy::declared_names(program, layout)
                    .map_err(|reason| name_refusal(program, reason))?,
            )
            .find(|(_, name)| name == types::PRESENCE)
            .map(|(field, _)| field)
    {
        return Err(Diagnostic::error(
            "NTS4013",
            format!(
                "`{}` declares `{}`, which becomes the JVM field `{}` -- the name this \
                 backend gives an object's optional-property presence bits",
                layout.name,
                clash.name,
                types::PRESENCE
            ),
            origin.location,
        ));
    }
    builder.field(access::PACKAGE, types::PRESENCE.to_owned(), "I".to_owned());

    // And the same bits where `instanceof` can reach them, for the one helper
    // whose receiver has no declared type to name. Five bytes and a method
    // entry on a root that already carries the field.
    builder
        .interfaces
        .push(types::PRESENCE_INTERFACE.to_owned());
    let class = builder.name.clone();
    let mut code = Code::new(vec![VType::Object(class.clone())], 1);
    code.load(origin, Kind::Ref, 0);
    code.get_field(origin, pool, &class, types::PRESENCE, "I");
    code.ret(origin, Some(Kind::Int));
    let rendered = code.finish(pool).map_err(|error| {
        Diagnostic::error(
            "NTS4008",
            format!(
                "the presence reader for `{}` could not be written: {error}",
                layout.name
            ),
            origin.location,
        )
    })?;
    builder.method(
        access::PUBLIC,
        types::PRESENCE_MEMBER,
        "()I",
        Some(rendered),
    );
    let mut code = Code::new(vec![VType::Object(class.clone()), VType::Integer], 2);
    code.load(origin, Kind::Ref, 0);
    code.load(origin, Kind::Int, 1);
    code.put_field(origin, pool, &class, types::PRESENCE, "I");
    code.ret(origin, None);
    let rendered = code.finish(pool).map_err(|error| {
        Diagnostic::error(
            "NTS4008",
            format!(
                "the presence writer for `{}` could not be written: {error}",
                layout.name
            ),
            origin.location,
        )
    })?;
    builder.method(
        access::PUBLIC,
        types::PRESENCE_STORE,
        "(I)V",
        Some(rendered),
    );
    Ok(())
}

/// The empty subclass that gives one class its own identity.
///
/// The layout's class holds the ordinary fields. This class gives
/// `instanceof` an identity to distinguish and can own an Error message bit.
/// `final`, because nothing
/// extends a class token, and the JVM resolves a superclass field statically so
/// reaching `x` through it costs what reaching it through the base costs. The
/// one method it may declare is `nts$print`, where this class prints
/// differently from its layout (`Program::printing`).
///
/// Of a layout emitted as an interface it is that interface's implementation
/// instead, as `X$Object` is a literal's: an interface has no constructor to
/// extend and no field to hold, so the class extends `Object`.
fn identity_class(
    package: &str,
    program: &JvmProgram<'_>,
    layout: &nts_core::hir::Layout,
    class: &nts_core::hir::ClassIdentity,
) -> Result<Class, Diagnostic> {
    let mut pool = Pool::new();
    let interface = hierarchy::is_interface(program, layout);
    let base = if interface {
        "java/lang/Object".to_owned()
    } else {
        types::class_name(package, layout)
    };
    let name = types::identity_class_name(package, layout, class);
    let mut builder = ClassBuilder::new(&name, base);
    builder.access = access::PUBLIC | access::SUPER | access::FINAL;
    if interface {
        builder.interfaces.push(types::class_name(package, layout));
    }
    builder.source_file = Some("nts".to_owned());
    let origin = program_origin(program);
    if hierarchy::needs_error_message_presence(package, program, layout, Some(class)) {
        declare_presence(program, layout, &mut builder, &mut pool, &origin)?;
    }
    builder
        .default_constructor(&origin, &mut pool)
        .map_err(|error| {
            Diagnostic::error(
                "NTS4003",
                format!(
                    "the constructor for `{}` could not be written: {error}",
                    class.name
                ),
                origin.location,
            )
        })?;
    // Named for its layout and itself, `Layout__Class`, where C's descriptor
    // says only `Class`.
    class_named(&mut builder, &mut pool, &name, &class.name, &origin)?;
    if interface {
        thrown_message_method(package, program, layout, &mut builder, &mut pool, &origin)?;
    }
    // How an instance of this class prints, where that is not how its layout
    // prints. Two classes of one field shape share the layout's class and so
    // its inherited `nts$print`; the one whose own `toString` the layout's
    // entry does not name overrides it here. Of an interface layout there is
    // no layout class to inherit from, so the override is this class's only
    // `nts$print` and declares `NtsPrintable` itself.
    let own = program.printing(layout, Some(class));
    let needs_coercion = needs_string_coercion(program, layout, Some(class));
    if own != program.printing(layout, None)
        || needs_coercion != needs_string_coercion(program, layout, None)
    {
        let rendered = if needs_coercion {
            coercing_print_body(&name, &origin, &mut pool)?
        } else {
            print_body(package, program, layout, &name, &class.name, own, &mut pool)?
        };
        builder.method(
            access::PUBLIC,
            types::PRINT,
            "()Ljava/lang/String;",
            Some(rendered),
        );
        if interface {
            builder.interfaces.push(types::PRINTABLE.to_owned());
        }
    }
    primitive_methods(
        package,
        program,
        program.primitive_methods(layout, Some(class)),
        (&mut builder, &mut pool),
        &origin,
    )?;
    builder.build(pool).map_err(|error| {
        Diagnostic::error(
            "NTS4004",
            format!(
                "the class for `{}` could not be written: {error}",
                class.name
            ),
            origin.location,
        )
    })
}

/// A typed-array subclass. Both constructor forms delegate the original
/// buffer arguments through the hierarchy, allocating only the requested class.
/// `like` selects that class directly, without invoking an intermediate like.
fn view_subclass(
    package: &str,
    program: &JvmProgram<'_>,
    view: &nts_core::hir::ViewClass,
) -> Result<Class, Diagnostic> {
    let origin = program_origin(program);
    let failed = |what: &str| {
        Diagnostic::error(
            "NTS4004",
            format!("the class for `{}` could not be written: {what}", view.name),
            origin.location,
        )
    };
    let element = types::view_class(view.element);
    let base = types::view_parent_class(package, program, view);
    let name = types::view_class_name(package, view);
    let mut pool = Pool::new();
    let mut builder = ClassBuilder::new(&name, base.clone());
    builder.access = access::PUBLIC | access::SUPER;
    builder.source_file = Some("nts".to_owned());
    // The validated runtime entry point retains ToIndex, tracking and range
    // checks. The integer form is used only with subarray/slice's checked
    // buffer, offset and declared length, as in the runtime's own like().
    for (descriptor, parameters, loads, locals) in [
        (
            "(Lnts/rt/NtsBuffer;DDDZ)V",
            vec![VType::Double, VType::Double, VType::Double, VType::Integer],
            vec![
                (Kind::Double, 2),
                (Kind::Double, 4),
                (Kind::Double, 6),
                (Kind::Int, 8),
            ],
            9,
        ),
        (
            "(Lnts/rt/NtsBuffer;II)V",
            vec![VType::Integer, VType::Integer],
            vec![(Kind::Int, 2), (Kind::Int, 3)],
            4,
        ),
    ] {
        let mut types = vec![
            VType::Object(name.clone()),
            VType::Object("nts/rt/NtsBuffer".to_owned()),
        ];
        types.extend(parameters);
        let mut init = Code::new(types, locals);
        init.load(&origin, Kind::Ref, 0);
        init.load(&origin, Kind::Ref, 1);
        for (kind, slot) in loads {
            init.load(&origin, kind, slot);
        }
        init.invoke_special(&origin, &mut pool, &base, "<init>", descriptor);
        init.ret(&origin, None);
        let body = init
            .finish(&pool)
            .map_err(|error| failed(&error.to_string()))?;
        builder.method(access::PUBLIC, "<init>", descriptor, Some(body));
    }
    let like = format!("(Lnts/rt/NtsBuffer;II)L{element};");
    let mut species = Code::new(
        vec![
            VType::Object(name.clone()),
            VType::Object("nts/rt/NtsBuffer".to_owned()),
            VType::Integer,
            VType::Integer,
        ],
        4,
    );
    species.new_object(&origin, &mut pool, &name);
    species.dup(&origin);
    species.load(&origin, Kind::Ref, 1);
    species.load(&origin, Kind::Int, 2);
    species.load(&origin, Kind::Int, 3);
    species.invoke_special(
        &origin,
        &mut pool,
        &name,
        "<init>",
        "(Lnts/rt/NtsBuffer;II)V",
    );
    species.ret(&origin, Some(Kind::Ref));
    let body = species
        .finish(&pool)
        .map_err(|error| failed(&error.to_string()))?;
    builder.method(access::PUBLIC, "like", &like, Some(body));
    builder
        .build(pool)
        .map_err(|error| failed(&error.to_string()))
}

/// What a layout's class extends: its base's class, or -- for callable storage
/// with no base of its own -- the program's root, so every
/// class a signature-typed slot can hold is one class's subclass. One with a
/// base keeps it, and that base, a signature class, extends the root in turn.
/// See `types::callable_class`.
fn super_class(package: &str, program: &JvmProgram<'_>, layout: &nts_core::hir::Layout) -> String {
    if program
        .index(layout)
        .is_some_and(|at| program.shared_reactions.uses_layout(at))
    {
        return shared_reactions::STATE_CLASS.to_owned();
    }
    let root = (!hierarchy::is_interface(program, layout)
        && types::is_callable_storage(program, layout))
    .then(|| types::callable_class(package));
    crate::hierarchy::jvm_base(program, layout)
        .and_then(|at| program.layouts.get(at))
        .map(|l| types::class_name(package, l))
        .or(root)
        .unwrap_or_else(|| "java/lang/Object".to_owned())
}

/// A written signature's typed face, for Java; see `face`. Only where the class
/// does not declare it already: a signature some closure implements still
/// carries its typed `call` through `closure_slot`, and a second `call` at one
/// descriptor is a duplicate member the class is refused for.
///
/// **An abstract `call` is not a declaration the face gives way to.** It is
/// the signature's own slot (`Fn…#call`), which prune keeps once a
/// signature-typed value reaches a runtime helper (`String(f)`). Kept, it left
/// the adapter (`Fn…$Lambda`) nothing to inherit, and the first Java call
/// threw `AbstractMethodError`. The face replaces it.
fn typed_face(
    package: &str,
    program: &JvmProgram<'_>,
    layout: &nts_core::hir::Layout,
    builder: &mut ClassBuilder,
    pool: &mut Pool,
    origin: &nts_semantic_schema::Origin,
) -> Result<(), Diagnostic> {
    let Some(face) = face::of(package, program, layout).filter(|face| {
        !builder
            .methods
            .iter()
            .any(|m| m.name == "call" && m.descriptor == face.typed && m.body.is_some())
    }) else {
        return Ok(());
    };
    builder
        .methods
        .retain(|m| !(m.name == "call" && m.descriptor == face.typed));
    let body = face::typed_call(package, layout, &face, pool, origin).map_err(|error| {
        Diagnostic::error(
            "NTS4003",
            format!("the typed face of `{}`: {error}", layout.name),
            origin.location,
        )
    })?;
    builder.method(access::PUBLIC, "call".to_owned(), face.typed, Some(body));
    Ok(())
}

/// A declined function's stub: the method its callers name, whose body is a
/// named refusal.
///
/// **A declined function used to be omitted, and every reference to it left
/// pointing at nothing.** The verifier does not check that -- member linkage
/// is lazy -- so the module loaded, verified, and aborted with
/// `NoSuchMethodError` the first time a call reached one: 1069 references
/// across the runtime at ac1533ca4, from `Program` and from every class that
/// forwards to it, found by `JvmVerify`'s UNRESOLVED check.
///
/// The entry exists; its body refuses by name (`NtsRuntime.refused`, "nts:
/// refused: at run time: ..."), which the differential reads as a decline
/// rather than a wrong answer. A stub rather than a cascade to every caller:
/// declining callers would also decline the ones that reach this function only
/// on a path they never take, which costs compiled code for nothing, and it
/// could not reach the forwarders, bridges and closure entries that name a
/// `Program` static from another class.
///
/// **Not where the descriptor names a class that was not written.** A stub
/// taking a declined `ChildWritable` put that class in `Program`'s own method
/// table, and then `Program` itself failed to link in `child_process` and `cluster`
/// -- a whole module lost for one stub. Its callers name the missing class
/// already, so skipping the stub loses nothing, which is why the stubs are
/// added last, against `written`. Nor where the signature has no
/// representation: then no caller can name it either.
fn declined_stub(
    package: &str,
    program: &JvmProgram<'_>,
    func: &nts_core::hir::Func,
    why: &str,
    written: &rustc_hash::FxHashSet<&str>,
    builder: &mut ClassBuilder,
    pool: &mut Pool,
) {
    let Some(signature) = body::signature(package, program, func) else {
        return;
    };
    let ours = format!("{package}/");
    let mut rest = signature.as_str();
    while let Some(at) = rest.find('L') {
        let Some(end) = rest[at..].find(';') else {
            break;
        };
        let class = &rest[at + 1..at + end];
        if class.starts_with(&ours) && !written.contains(class) {
            return;
        }
        rest = &rest[at + end + 1..];
    }
    let name = entry::implementation_name(program, func);
    if builder
        .methods
        .iter()
        .any(|m| m.name == name && m.descriptor == signature)
    {
        return;
    }
    // The final descriptor is the physical ABI, including optional defined
    // components and caller scratch arrays. A source parameter list loses both.
    let Some(locals) = nts_jvm_emitter::descriptor::parameters(&signature).and_then(|parameters| {
        parameters
            .into_iter()
            .map(nts_jvm_emitter::descriptor::verification_type)
            .collect::<Option<Vec<_>>>()
    }) else {
        return;
    };
    let slots: u16 = locals.iter().map(VType::slots).sum();
    let origin = func.origin.clone();
    let mut code = Code::new(locals, slots);
    code.const_string(
        &origin,
        pool,
        &format!(
            "`{}` was declined: {why}",
            nts_core::hir::own::source_name(&func.name)
        ),
    );
    code.invoke_static(
        &origin,
        pool,
        body::RUNTIME,
        "refused",
        "(Ljava/lang/String;)V",
    );
    code.const_null(&origin);
    code.athrow(&origin);
    if let Ok(stub) = code.finish(pool) {
        let _ = publish(
            package,
            builder,
            program,
            func,
            (if program.strings.parameter(func).is_some() {
                access::PRIVATE
            } else {
                access::PUBLIC
            }) | access::STATIC
                | access::SYNTHETIC,
            &body::method_name(&func.name),
            &signature,
            stub,
            pool,
        );
    }
}

/// A layout no value can have: every type id it carries resolves, through
/// `Program::layout`, to an *earlier* layout, so every descriptor, `new` and
/// `checkcast` that names one of its types names that other class instead.
///
/// Lowering builds one for a generator's raising copy -- `upTo@raises` gets an
/// `upTo@raises` frame layout carrying `generator#0`, the type `upTo`'s own frame
/// already has, and both copies allocate `generator#0`. The second class was
/// written anyway, with a `resume()` forwarding itself to a static that takes
/// `upTo$frame`, and the verifier rejected it (2026-10-02,
/// outcomes/a-generator-passed-in-and-stepped-inside-a-try-ends-the-program).
/// Nothing loads it, so nothing ran wrongly; but a class nothing can name is
/// only a liability, and C keeps its struct and emits no descriptor for it.
///
/// On the runtime corpora it drops 6 to 9 classes per module: generator and
/// iterator frames, and `ReadableStreamDefaultReader<N>` instantiations whose
/// ids an earlier layout holds. None is named by any class that remains.
fn shadowed_layout(program: &JvmProgram<'_>, layout: &nts_core::hir::Layout) -> bool {
    !layout.types.is_empty()
        && layout.types.iter().all(|id| {
            program
                .layout(*id)
                .is_some_and(|owner| !std::ptr::eq(owner, layout))
        })
}

/// The classes that depend on every other one being known: an instance class
/// for each interface something allocates, then a stub in `Program` for each
/// declined function whose descriptor names only classes that were written --
/// and then each decline is reported, in the order the functions were rendered.
#[allow(clippy::too_many_arguments)]
fn finish_classes(
    package: &str,
    program: &JvmProgram<'_>,
    declined: Vec<(&nts_core::hir::Func, Diagnostic)>,
    classes: &[Class],
    diagnostics: &mut Vec<Diagnostic>,
    builder: &mut ClassBuilder,
    pool: &mut Pool,
) {
    let written: rustc_hash::FxHashSet<&str> = classes
        .iter()
        .map(|class| class.binary_name.as_str())
        .collect();
    for (func, diagnostic) in declined {
        declined_stub(
            package,
            program,
            func,
            &diagnostic.message,
            &written,
            builder,
            pool,
        );
        diagnostics.push(diagnostic);
    }
}

/// Layouts this backend emits as interfaces that some operation allocates; see
/// `types::instance_class`. Not where every allocation is of a class with an
/// identity, which allocates its own (`identity_class`).
fn constructed_interfaces<'a>(
    program: &'a JvmProgram<'_>,
) -> Vec<(usize, &'a nts_core::hir::Layout)> {
    program
        .layouts
        .iter()
        .enumerate()
        .filter(|(_, layout)| hierarchy::is_interface(program, layout))
        .filter(|(_, layout)| {
            program.funcs.iter().flat_map(nts_core::hir::Func::placed).any(|op| {
                matches!(op.kind, nts_core::hir::OpKind::ObjectNew { .. })
                    && matches!(&op.ty, nts_core::hir::HirType::Managed(nts_core::hir::ManagedType::Object(id))
                        if layout.types.contains(id) && hierarchy::identity_of(program, *id).is_none())
            })
        })
        .collect()
}

/// `X$Object`: the final class implementing interface `X` that `new` allocates.
fn interface_instance(
    package: &str,
    program: &JvmProgram<'_>,
    layout: &nts_core::hir::Layout,
) -> Result<Class, Diagnostic> {
    let origin = program_origin(program);
    let mut pool = Pool::new();
    let mut builder = ClassBuilder::new(
        types::instance_class(package, program, layout),
        "java/lang/Object".to_owned(),
    );
    builder.access = access::PUBLIC | access::SUPER | access::FINAL;
    builder.source_file = Some("nts".to_owned());
    builder.interfaces.push(types::class_name(package, layout));
    builder
        .default_constructor(&origin, &mut pool)
        .map_err(|error| {
            Diagnostic::error(
                "NTS4003",
                format!("`{}`'s instance class: {error}", layout.name),
                origin.location,
            )
        })?;
    thrown_message_method(package, program, layout, &mut builder, &mut pool, &origin)?;
    builder.build(pool).map_err(|error| {
        Diagnostic::error(
            "NTS4004",
            format!("`{}`'s instance class: {error}", layout.name),
            origin.location,
        )
    })
}

/// The program's callable root: `types::callable_class`, abstract, declaring
/// **every uniform entry** a callable class fills -- the erased one, and the
/// raising one where a `try` guards a call through a function value
/// (`Program::raising_call_slot`). `None` where no callable storage remains, so a
/// program without closures writes no class for them.
/// Stored but unused callbacks need the root even when every entry was pruned;
/// that root has no methods and does not manufacture call availability.
///
/// Every one, because a call through a signature-typed value is emitted on the
/// root (`types::reference_class`), so an entry the root does not declare is a
/// call site nothing links: the raising entry was
/// `NoSuchMethodError: Callable.erased_call$raises` at run time on the JVM,
/// with C agreeing, until it was declared here too.
///
/// Each entry's name and descriptor are read off a callable layout's own entry
/// at that slot rather than rebuilt: every one is built by the same
/// `uniform_params` at one program-wide width, so any of them is all of them,
/// and a second derivation of that shape is the thing that would drift. Each
/// slot is read from `Program` at use -- removing the unread `closure_slot`
/// renumbers the table.
/// The uniform entries the callable root declares, as `(member, descriptor)`:
/// the erased entry and, where some callable has a raising body, its raising
/// variant. One derivation for the root and for every class that must fill
/// them (`unfilled_entry_stubs`, the lambda adapter).
///
/// Either entry makes a program need the root: a closure every call to which
/// is inside a `try` fills only the raising one, and is callable all the same
/// (`types::is_callable`).
fn uniform_entries(package: &str, program: &JvmProgram<'_>) -> Vec<(String, String)> {
    uniform_entries_with_slots(package, program)
        .into_iter()
        .map(|(_, member, descriptor)| (member, descriptor))
        .collect()
}

fn uniform_entries_with_slots(
    package: &str,
    program: &JvmProgram<'_>,
) -> Vec<(u32, String, String)> {
    let entry_at = |slot: u32| {
        program.layouts.iter().find_map(|layout| {
            let name = layout.methods.get(&slot)?;
            let func = program.funcs.iter().find(|f| &f.name == name)?;
            let member = hierarchy::declared_member(program, layout, slot as usize)
                .ok()?
                .unwrap_or_else(|| hierarchy::member_name(name));
            Some((member, instance_descriptor(package, program, func)?))
        })
    };
    let mut entries = Vec::new();
    for (slot, (member, descriptor)) in program
        .uniform_call_slots()
        .filter_map(|slot| Some((slot, entry_at(slot)?)))
    {
        if !entries
            .iter()
            .any(|(_, name, shape)| name == &member && shape == &descriptor)
        {
            entries.push((slot, member, descriptor));
        }
    }
    entries
}

/// A concrete class under the callable root that does not fill an entry its
/// bases declare gets one that refuses by name, the way a declined function's
/// stub does. The entries are the root's uniform ones and, under a signature
/// the core calls typed, that signature's typed `call` ([`typed_entry`]).
/// Two shapes reach this, and neither may be given a body: a closure every
/// body of which lowering refused (`dns`' `Closure122`, timers' `Closure59`
/// -- refused honestly, so its raising entry must not become its ordinary
/// one), and a class-value token whose calls are refused
/// (`Ctor_PromiseResolver`). Left abstract, either is an `AbstractMethodError`
/// the first time a dispatch reaches it, and UNFILLED in `jvm-verifies`.
fn unfilled_entry_stubs(
    package: &str,
    program: &JvmProgram<'_>,
    layout: &nts_core::hir::Layout,
    builder: &mut ClassBuilder,
    pool: &mut Pool,
    origin: &nts_semantic_schema::Origin,
) -> Result<(), Diagnostic> {
    if builder.access & access::ABSTRACT != 0
        || !(types::is_callable_storage(program, layout)
            || hierarchy::ancestry(program, layout)
                .iter()
                .skip(1)
                .any(|at| types::is_callable_storage(program, at)))
    {
        return Ok(());
    }
    let class = types::class_name(package, layout);
    let mut entries: Vec<_> = uniform_entries_with_slots(package, program)
        .into_iter()
        .map(|(slot, member, descriptor)| {
            let params = nts_jvm_emitter::descriptor::parameters(&descriptor)
                .unwrap_or_default()
                .into_iter()
                .filter_map(nts_jvm_emitter::descriptor::verification_type)
                .collect();
            let refused_as = program.supplied_call_slots.get(&slot).map_or_else(
                || member.clone(),
                |entry| {
                    hierarchy::uniform_member(program, entry.original_slot as usize).unwrap_or_else(
                        || {
                            if program.raising_call_slot == Some(entry.original_slot) {
                                generated_members::RAISING_CALL.to_owned()
                            } else {
                                generated_members::ERASED_CALL.to_owned()
                            }
                        },
                    )
                },
            );
            (member, descriptor, params, refused_as)
        })
        .collect();
    entries.extend(
        typed_entry(package, program, layout).map(|(member, descriptor, params)| {
            let refused_as = member.clone();
            (member, descriptor, params, refused_as)
        }),
    );
    for (member, descriptor, params, refused_as) in entries {
        if builder
            .methods
            .iter()
            .any(|m| m.name == member && m.descriptor == descriptor)
        {
            continue;
        }
        let mut locals = vec![VType::Object(class.clone())];
        locals.extend(params);
        let slots: u16 = locals.iter().map(VType::slots).sum();
        let mut code = Code::new(locals, slots);
        // Only what is true of every case: a closure whose bodies lowering refused,
        // a class-value token that was never callable, one raising arm missing.
        let why = format!("`{}` has no `{refused_as}` to call", layout.name);
        code.const_string(origin, pool, &why);
        code.invoke_static(
            origin,
            pool,
            body::RUNTIME,
            "refused",
            "(Ljava/lang/String;)V",
        );
        code.const_null(origin);
        code.athrow(origin);
        let stub = code.finish(pool).map_err(|error| {
            Diagnostic::error(
                "NTS4003",
                format!("the refusing `{member}` of `{}`: {error}", layout.name),
                origin.location,
            )
        })?;
        builder.method(access::PUBLIC, member, descriptor, Some(stub));
    }
    Ok(())
}

/// The typed `call` a class under a typed signature (`types::is_typed_signature`)
/// must fill: the signature's own declaration at `closure_slot`, by its member
/// name and written descriptor, with the verification types of its
/// parameters. A call through the signature is `invokevirtual` on it, so a
/// closure under it without that member is an `AbstractMethodError` unless it
/// is given a stub. `None` for a class under no typed signature.
fn typed_entry(
    package: &str,
    program: &JvmProgram<'_>,
    layout: &nts_core::hir::Layout,
) -> Option<(String, String, Vec<VType>)> {
    let slot = program.closure_slot? as usize;
    let signature = hierarchy::ancestry(program, layout)
        .into_iter()
        .skip(1)
        .find(|at| types::is_typed_signature(program, at))?;
    let name = hierarchy::method_at(signature, slot)?;
    let func = program.funcs.iter().find(|f| &f.name == name)?;
    let descriptor = instance_descriptor(package, program, func)?;
    let shape = types::Shape::packaged(program, package);
    let params = func
        .params
        .iter()
        .enumerate()
        .skip(1)
        .map(|(index, param)| types::vtype(shape.parameter(func, index), &param.ty))
        .collect::<Option<Vec<_>>>()?;
    let member = hierarchy::declared_member(program, signature, slot)
        .ok()?
        .unwrap_or_else(|| hierarchy::member_name(name));
    Some((member, descriptor, params))
}

fn callable_root(
    package: &str,
    program: &JvmProgram<'_>,
    entries: Vec<(String, String)>,
) -> Result<Class, Diagnostic> {
    let origin = program_origin(program);
    let mut pool = Pool::new();
    let mut builder = ClassBuilder::new(
        types::callable_class(package),
        "java/lang/Object".to_owned(),
    );
    builder.access = access::PUBLIC | access::SUPER | access::ABSTRACT;
    builder.source_file = Some("nts".to_owned());
    for (member, descriptor) in entries {
        builder.method(access::PUBLIC | access::ABSTRACT, member, descriptor, None);
    }
    builder
        .default_constructor(&origin, &mut pool)
        .map_err(|error| {
            Diagnostic::error(
                "NTS4003",
                format!("the callable root's constructor could not be written: {error}"),
                origin.location,
            )
        })?;
    builder.build(pool).map_err(|error| {
        Diagnostic::error(
            "NTS4004",
            format!("the callable root could not be written: {error}"),
            origin.location,
        )
    })
}

/// The types a microtask is posted at: each `PromiseSubscribe`'s reaction
/// operand and each `nts_enqueue_job`'s closure, by the object type it holds.
/// Their classes become `NtsResumable`; see `reaction_resume`.
fn reaction_types(program: &JvmProgram<'_>) -> rustc_hash::FxHashSet<nts_semantic_schema::TypeId> {
    let mut found = rustc_hash::FxHashSet::default();
    for func in &program.funcs {
        for op in func.placed() {
            let posted = match &op.kind {
                nts_core::hir::OpKind::PromiseSubscribe { reaction, .. } => Some(*reaction),
                nts_core::hir::OpKind::Call {
                    callee: nts_core::hir::Callee::External(name),
                    args,
                    ..
                } if name == "nts_enqueue_job" => args.first().copied(),
                _ => None,
            };
            if let Some(held) = posted.and_then(|posted| func.values.get(posted.0 as usize))
                && let nts_core::hir::HirType::Managed(nts_core::hir::ManagedType::Object(id)) =
                    held.ty
            {
                found.insert(id);
            }
        }
    }
    found
}

/// A reaction's `resume()`: the contract C's `nts_callback_call` keeps -- the
/// receiver alone, nothing in, nothing out -- spelled as the `NtsResumable`
/// `NtsPromise.subscribe` takes, so the runtime needs nothing new.
///
/// The written `call` where it takes no parameter (what `.finally(f)` and a
/// `.then` handler declaring none are), else the uniform erased entry with
/// every argument `undefined`; the answer is dropped either way. **Per class,
/// not on the callable root**, which was the first cut: a closure nothing
/// calls through the uniform entry has no root to inherit from -- a
/// `(): void => {}` is `Closure0 implements NtsCallback` and nothing more.
fn reaction_resume(
    package: &str,
    program: &JvmProgram<'_>,
    layout: &nts_core::hir::Layout,
    builder: &mut ClassBuilder,
    pool: &mut Pool,
    origin: &nts_semantic_schema::Origin,
) -> Result<(), Diagnostic> {
    let entry = |slot: Option<u32>| {
        let slot = slot? as usize;
        let name = hierarchy::method_at(layout, slot)?;
        let func = program.funcs.iter().find(|f| &f.name == name)?;
        let member = hierarchy::declared_member(program, layout, slot)
            .ok()?
            .unwrap_or_else(|| hierarchy::member_name(name));
        Some((
            member,
            instance_descriptor(package, program, func)?,
            func.params.len(),
        ))
    };
    let (member, descriptor, padding) = if let Some((member, descriptor, _)) =
        entry(program.closure_slot).filter(|(_, _, params)| *params == 1)
    {
        (member, descriptor, 0)
    } else if let Some((member, descriptor, _)) = entry(program.erased_call_slot) {
        let width =
            nts_jvm_emitter::descriptor::parameters(&descriptor).map_or(0, |list| list.len());
        (member, descriptor, width)
    } else {
        return Err(Diagnostic::error(
            "NTS4009",
            format!(
                "`{}` is posted as a promise reaction and has no entry a reaction can call",
                layout.name
            ),
            origin.location,
        ));
    };
    let class = types::class_name(package, layout);
    let mut code = Code::new(vec![VType::Object(class.clone())], 1);
    code.load(origin, Kind::Ref, 0);
    // A reaction is called with no `this` and no argument, so the erased
    // entry's every parameter is `undefined`, its `this` among them.
    for _ in 0..padding {
        code.get_static(
            origin,
            pool,
            types::VALUE,
            "UNDEFINED_VALUE",
            types::VALUE_DESCRIPTOR,
        );
    }
    code.invoke_virtual(origin, pool, &class, &member, &descriptor);
    match descriptor.rsplit_once(')').map(|(_, result)| result) {
        Some("V") | None => {}
        Some("D" | "J") => code.pop(origin, 2),
        Some(_) => code.pop(origin, 1),
    }
    code.ret(origin, None);
    let body = code.finish(pool).map_err(|error| {
        Diagnostic::error(
            "NTS4008",
            format!(
                "the reaction `resume()` for `{}` could not be written: {error}",
                layout.name
            ),
            origin.location,
        )
    })?;
    builder.interfaces.push(types::RESUMABLE.to_owned());
    builder.method(access::PUBLIC, generated_members::RESUME, "()V", Some(body));
    Ok(())
}

/// Which **bound Java interfaces** a closure is handed to.
///
/// A closure class is emitted once and which interface it should implement
/// depends on where it is passed, so this is the one question in this backend
/// that has to be asked of the whole program rather than of a layout.
///
/// **One hop backwards is enough.** `setOnTouch(View.OnTouch | ((x, y) =>
/// boolean))` is a union, so the argument at the call is an `Erase` of the
/// closure rather than the closure -- and `OpKind::Erase` carries its operand,
/// so the closure is one step away. Without this the value reached Java as an
/// `NtsValue` and the first dispatch was `IncompatibleClassChangeError`; with
/// the unboxing but without the interface it was `ClassCastException` naming
/// `nts/gen/Closure0`, which is the same gap said more precisely.
fn closure_interfaces(
    program: &JvmProgram<'_>,
) -> FxHashMap<nts_semantic_schema::TypeId, Vec<String>> {
    let mut found: FxHashMap<nts_semantic_schema::TypeId, Vec<String>> = FxHashMap::default();
    let interfaces: std::collections::BTreeSet<&str> = program
        .foreign
        .iter()
        .filter(|(_, row)| row.kind == nts_core::hir::runtime::ForeignKind::Interface)
        .filter_map(|(key, _)| {
            key.split_once(':')?
                .0
                .rsplit_once('.')
                .map(|(owner, _)| owner)
        })
        .collect();
    for func in &program.funcs {
        for op in func.placed() {
            let nts_core::hir::OpKind::Call {
                callee: nts_core::hir::Callee::External(key),
                args,
                ..
            } = &op.kind
            else {
                continue;
            };
            let Some(row) = program.foreign.get(key.as_str()) else {
                continue;
            };
            let Some((_, descriptor)) = key.split_once(':') else {
                continue;
            };
            let Some(parameters) = nts_jvm_emitter::descriptor::parameters(descriptor) else {
                continue;
            };
            // A bound instance call carries its receiver in `args[0]` and the
            // descriptor does not mention it; see `push_foreign_arguments`.
            let rest = if row.kind == nts_core::hir::runtime::ForeignKind::Static {
                args.as_slice()
            } else {
                args.get(1..).unwrap_or(&[])
            };
            for (argument, want) in rest.iter().zip(parameters) {
                let Some(name) = want.strip_prefix('L').and_then(|it| it.strip_suffix(';')) else {
                    continue;
                };
                if !interfaces.contains(name) {
                    continue;
                }
                let mut value = *argument;
                if let Some(op) = func.values.get(value.0 as usize)
                    && let nts_core::hir::OpKind::Erase { value: inner, .. } = op.kind
                {
                    value = inner;
                }
                let Some(held) = func.values.get(value.0 as usize) else {
                    continue;
                };
                if let nts_core::hir::HirType::Managed(nts_core::hir::ManagedType::Object(id)) =
                    held.ty
                {
                    let seen = found.entry(id).or_default();
                    if !seen.iter().any(|it| it == name) {
                        seen.push(name.to_owned());
                    }
                }
            }
        }
    }
    found
}

#[expect(clippy::too_many_lines, reason = "over 100 lines once formatted")]
fn object_class(
    package: &str,
    program: &JvmProgram<'_>,
    layout: &nts_core::hir::Layout,
    plan: &widen::Plan,
    handed_to: &FxHashMap<nts_semantic_schema::TypeId, Vec<String>>,
    reactions: &rustc_hash::FxHashSet<nts_semantic_schema::TypeId>,
) -> Result<Option<Class>, Diagnostic> {
    let origin = program_origin(program);
    let mut pool = Pool::new();
    let name = types::class_name(package, layout);
    let super_name = super_class(package, program, layout);
    // A dispatch root the program declares -- something another layout says it
    // implements -- is emitted as a JVM interface, not as a class. Its methods
    // are already `ACC_ABSTRACT` by way of `Func::abstract_declaration`; what
    // changes here is the class itself, and three things follow from it: no
    // `SUPER` bit, no constructor, and no fields.
    let interface = hierarchy::is_interface(program, layout);
    let mut builder = ClassBuilder::new(name, super_name);
    if interface {
        // `ACC_INTERFACE` implies `ACC_ABSTRACT` and forbids `ACC_FINAL` and
        // `ACC_SUPER`; JVMS 4.1 rejects the combinations at load rather than at
        // first use, so getting this wrong is a `ClassFormatError` on every
        // program rather than a subtle one.
        builder.access = access::PUBLIC | access::INTERFACE | access::ABSTRACT;
    } else {
        // `final` only where nothing extends it. A base class marked final is
        // rejected at load time, not at emit time, so this is the one place the
        // hierarchy has to be consulted for something other than a name.
        builder.access = if hierarchy::extended(program, layout) {
            access::PUBLIC | access::SUPER
        } else {
            access::PUBLIC | access::SUPER | access::FINAL
        };
        // What this layout declares it implements. Pushed before the runtime
        // interfaces below so the program's own edges come first and the order
        // is the IR's, which is sorted. A split face's class implements its own
        // companion interface first: its values are referred to as it.
        if program.is_split(layout) {
            builder
                .interfaces
                .push(split_faces::interface_name(package, layout));
        }
        for name in hierarchy::implemented(package, program, layout) {
            builder.interfaces.push(name);
        }
    }
    builder.source_file = Some("nts".to_owned());
    declare_fields(
        package,
        program,
        layout,
        plan,
        &mut builder,
        interface,
        &origin,
    )?;
    if !interface
        && (hierarchy::holds_presence(package, program, layout)
            || hierarchy::needs_error_message_presence(package, program, layout, None))
    {
        declare_presence(program, layout, &mut builder, &mut pool, &origin)?;
    }
    // A frame a `Suspend` names implements `NtsResumable`, with `resume()`
    // forwarding to the static body -- the same shape as a dispatch slot's
    // forwarder, and the reason promises are not blocked behind the closure
    // base question: this relationship is created here rather than recovered
    // from the IR.
    // A layout whose dispatched `call` has a shape the ABI names is something
    // the runtime can call without knowing its class, which is what every
    // callback into generated code has to be. Decided from the *descriptor*
    // rather than from a list of class names, so it stays true of whatever the
    // lowering names a closure next.
    //
    // **The member name is part of the key, and used not to be.** The old rule
    // asked only whether some dispatched method was `()V`, so a class with an
    // ordinary `reset(): void` was told it implemented `NtsCallback` and did
    // not -- an `AbstractMethodError` waiting for the first caller to reach it
    // through the interface, and one the verifier does not catch because
    // interface implementation is checked at the call, not at load.
    // A closure handed to a bound Java interface implements it; the bridge
    // below carries the jar's own widths.
    for id in &layout.types {
        for interface in handed_to.get(id).into_iter().flatten() {
            if !builder.interfaces.iter().any(|it| it == interface) {
                builder.interfaces.push(interface.clone());
            }
        }
    }
    for interface in callback_interfaces(package, program, layout) {
        builder.interfaces.push(interface.to_owned());
    }
    // A tuple is laid out as a struct -- `[number, string]` has fields of
    // different types and cannot be a JVM array -- and the language calls it an
    // Array. `nts_is_array` reads this with `instanceof`, because nothing on
    // this lane carries a descriptor kind at run time.
    if nts_core::hir::is_tuple_layout_name(&layout.name) {
        builder.interfaces.push(types::TUPLE.to_owned());
    }
    let suspended_entry = if let Some(resume) = resumes(package, program, layout) {
        let target = program
            .funcs
            .iter()
            .find(|func| func.name == resume)
            .ok_or_else(|| {
                Diagnostic::error(
                    "NTS4008",
                    "a suspension resume body absent from the program",
                    origin.location,
                )
            })?;
        builder.interfaces.push(types::RESUMABLE.to_owned());
        let origin = program_origin(program);
        let mut code = Code::new(vec![VType::Object(types::class_name(package, layout))], 1);
        code.load(&origin, Kind::Ref, 0);
        code.invoke_static(
            &origin,
            &mut pool,
            &body::program_class(package),
            entry::implementation_name(program, target),
            &format!("(L{};)V", types::class_name(package, layout)),
        );
        code.ret(&origin, None);
        let rendered = code.finish(&pool).map_err(|error| {
            Diagnostic::error(
                "NTS4008",
                format!(
                    "the resume forwarder for `{}` could not be written: {error}",
                    layout.name
                ),
                program_origin(program).location,
            )
        })?;
        builder.method(
            access::PUBLIC,
            generated_members::RESUME,
            "()V",
            Some(rendered),
        );
        Some(target)
    } else {
        if layout.types.iter().any(|id| reactions.contains(id)) {
            reaction_resume(package, program, layout, &mut builder, &mut pool, &origin)?;
        }
        None
    };
    shared_reactions::declare(package, program, layout, (&mut builder, &mut pool), &origin)?;

    // **Dispatch first, and the order is load-bearing rather than tidy.**
    // Both of these declare instance methods on this class, and for a method
    // that is *both* a member of the layout and an entry in its dispatch table
    // -- which every override is -- they declare the same name and descriptor.
    // `dispatch_forwarders` is the one that must win: it names the method after
    // the layout that *declared* the slot rather than the one implementing it,
    // and it emits the covariant bridge. `member_forwarders` then skips what is
    // already there.
    //
    // Asking the builder what it already holds, rather than re-deriving which
    // functions occupy a slot, because two derivations of one fact disagree
    // eventually and the disagreement here is a class that does not load.
    dispatch_forwarders(
        package,
        program,
        layout,
        suspended_entry,
        &mut builder,
        &mut pool,
    )?;
    member_forwarders(package, program, layout, &mut builder, &mut pool)?;
    // What a split face's companion interface asks of this class and no
    // forwarder above answered: family defaults and field accessors.
    if !interface {
        split_faces::implement(
            program,
            package,
            plan,
            layout,
            &mut builder,
            &mut pool,
            &origin,
        )?;
    }
    unfilled_entry_stubs(package, program, layout, &mut builder, &mut pool, &origin)?;
    typed_face(package, program, layout, &mut builder, &mut pool, &origin)?;
    // A bound interface declares its own widths; see `foreign_bridges`.
    foreign_bridges(
        package,
        program,
        layout,
        handed_to,
        &mut pool,
        &mut builder,
        &origin,
    )?;
    // How an object of this layout prints. After every member is declared, so
    // that an actual duplicate generated protocol is reported at publication.
    // Not on an interface: its implementers carry it.
    if !interface {
        printing_method(package, program, layout, &mut builder, &mut pool, &origin)?;
        primitive_methods(
            package,
            program,
            program.primitive_methods(layout, None),
            (&mut builder, &mut pool),
            &origin,
        )?;
        naming_method(package, program, layout, &mut builder, &mut pool, &origin)?;
        thrown_message_method(package, program, layout, &mut builder, &mut pool, &origin)?;
        // A layout whose JVM name is not its own -- a generic instantiation's
        // `<` and `>` are spelled otherwise here -- says what C's descriptor
        // says, which is the layout's name.
        let class = types::class_name(package, layout);
        if class.rsplit('/').next() != Some(layout.name.as_str()) {
            class_named(&mut builder, &mut pool, &class, &layout.name, &origin)?;
        }
    }
    // A field the JVM zeroes to `null` where the language's zero is
    // `undefined`.
    //
    // The C lane gets this for free: an `NtsValue` is a struct, `UNDEFINED` is
    // tag 0, and zeroed storage *is* an undefined value. A JVM reference field
    // zeroes to `null`, which is a different value -- and `null` is a legal
    // TypeScript value in its own right, so it cannot be read as the absence.
    //
    // The symptom was a `NullPointerException` reading `NtsValue.ref` out of an
    // optional field that had never been assigned: `benchmarks/cases/optional-chain`
    // builds `{}` and calls `h.fn?.(1)`, and half its iterations reach a field
    // nothing ever wrote. `Func::initializes_receiver` promises the fields are
    // zeroed and this is what keeping that promise costs on this platform.
    let initial_fields: Vec<_> = hierarchy::declared(program, layout)
        .iter()
        .zip(hierarchy::declared_names(program, layout).map_err(|reason| name_refusal(program, reason))?)
        .filter_map(|(field, name)| {
            if matches!(field.ty, nts_core::hir::HirType::Erased) {
                Some((name, types::VALUE, "UNDEFINED_VALUE", types::VALUE_DESCRIPTOR))
            } else if matches!(&field.ty, nts_core::hir::HirType::PossiblyUndefined(payload) if optional::reference(payload)) {
                Some((name, "nts/rt/NtsUndefinedReference", "INSTANCE", "Ljava/lang/Object;"))
            } else {
                None
            }
        })
        .collect();
    let initial: Vec<nts_jvm_emitter::FieldFromStatic<'_>> = initial_fields
        .iter()
        .map(
            |(field, from_class, from_field, descriptor)| nts_jvm_emitter::FieldFromStatic {
                field,
                from_class,
                from_field,
                descriptor,
            },
        )
        .collect();
    // An interface may declare `<clinit>` and nothing else; an `<init>` on one
    // is a `ClassFormatError`. Nothing constructs an interface either -- a
    // dispatch root is never the class `ObjectNew` names.
    if !interface {
        builder
            .constructor(&origin, &mut pool, &initial)
            .map_err(|error| {
                Diagnostic::error(
                    "NTS4003",
                    format!(
                        "`{}` could not be given a constructor: {error}",
                        layout.name
                    ),
                    origin.location,
                )
            })?;
    }
    builder.build(pool).map(Some).map_err(|error| {
        Diagnostic::error(
            "NTS4004",
            format!("`{}` could not be written: {error}", layout.name),
            origin.location,
        )
    })
}

struct Rendered {
    name: String,
    signature: String,
    body: nts_jvm_emitter::Body,
    literals: Vec<Class>,
}

fn render(
    package: &str,
    program: &JvmProgram<'_>,
    func: &nts_core::hir::Func,
    plan: &widen::Plan,
    pool: &mut Pool,
    templates: bool,
    regexp_matchers: &mut BTreeSet<usize>,
) -> Result<Rendered, body::Declined> {
    pool.transaction(|pool| {
        let emitter = body::Emitter::new(package, program, func, plan, templates)?;
        let signature = body::signature(package, program, func)
            .ok_or_else(|| body::refuse(func, "a signature with no representation"))?;
        let literals = literal_data::classes(&emitter)?;
        let (body, matchers) = emitter.emit(pool)?;
        regexp_matchers.extend(matchers);
        Ok(Rendered {
            name: body::method_name(&func.name),
            signature,
            body,
            literals,
        })
    })
}

/// `nts$print`, how an object of this layout prints -- by the layout's own
/// entry (`Program::printing(layout, None)`), which `NtsValue.objectText`
/// calls for `String(o)`, `${o}` and an array's text on any object this
/// program made, closures included: the decision is the table's, as on C
/// and LLVM, so the three backends print one answer. A class of this layout
/// that prints differently overrides it in its identity subclass.
///
/// A method of its own rather than Java's `toString`, which Java calls
/// implicitly -- concatenation, a refusal's own message, a debugger -- and a
/// `toString` that refused would turn those into crashes. A class's own
/// TypeScript `toString` still overrides Java's, by way of its member
/// forwarder, so a Java caller keeps getting the program's text.
fn printing_method(
    package: &str,
    program: &JvmProgram<'_>,
    layout: &nts_core::hir::Layout,
    builder: &mut ClassBuilder,
    pool: &mut Pool,
    origin: &nts_semantic_schema::Origin,
) -> Result<(), Diagnostic> {
    if builder
        .methods
        .iter()
        .any(|method| method.name == types::PRINT)
    {
        return Err(Diagnostic::error(
            "NTS4009",
            format!(
                "`{}` declares a member named `{}`, which this backend reserves for how an \
                 object prints",
                layout.name,
                types::PRINT
            ),
            origin.location,
        ));
    }
    let class = types::class_name(package, layout);
    let rendered = if needs_string_coercion(program, layout, None) {
        coercing_print_body(&class, origin, pool)?
    } else {
        print_body(
            package,
            program,
            layout,
            &class,
            &layout.name,
            program.printing(layout, None),
            pool,
        )?
    };
    builder.method(
        access::PUBLIC,
        types::PRINT,
        "()Ljava/lang/String;",
        Some(rendered),
    );
    builder.interfaces.push(types::PRINTABLE.to_owned());
    Ok(())
}

fn needs_string_coercion(
    program: &JvmProgram<'_>,
    layout: &nts_core::hir::Layout,
    class: Option<&nts_core::hir::ClassIdentity>,
) -> bool {
    program
        .primitive_methods(layout, class)
        .is_some_and(|methods| methods.to_string.is_some())
}

fn coercing_print_body(
    owner: &str,
    origin: &nts_semantic_schema::Origin,
    pool: &mut Pool,
) -> Result<nts_jvm_emitter::Body, Diagnostic> {
    let mut code = Code::new(vec![VType::Object(owner.to_owned())], 1);
    code.load(origin, Kind::Ref, 0);
    code.invoke_static(
        origin,
        pool,
        types::VALUE,
        "coercingObjectText",
        "(Ljava/lang/Object;)Ljava/lang/String;",
    );
    code.ret(origin, Some(Kind::Ref));
    code.finish(pool).map_err(|error| {
        Diagnostic::error(
            "NTS4009",
            format!("coercing string printer of `{owner}`: {error}"),
            origin.location,
        )
    })
}

fn primitive_methods(
    package: &str,
    program: &JvmProgram<'_>,
    methods: Option<&nts_core::hir::PrimitiveMethods>,
    (builder, pool): (&mut ClassBuilder, &mut Pool),
    origin: &nts_semantic_schema::Origin,
) -> Result<(), Diagnostic> {
    let Some(methods) = methods else {
        return Ok(());
    };
    builder.interfaces.push("nts/rt/NtsPrimitive".to_owned());
    let owner = builder.name.clone();
    for (name, target) in [
        (generated_members::PRIMITIVE_VALUE, &methods.value_of),
        (generated_members::PRIMITIVE_STRING, &methods.to_string),
    ] {
        let Some((func, signature)) = target
            .as_deref()
            .and_then(|target| program_function(package, program, target))
        else {
            continue;
        };
        let mut code = Code::new(vec![VType::Object(owner.clone())], 1);
        call_on_this(&mut code, pool, package, program, func, &signature, origin);
        code.ret(origin, Some(Kind::Ref));
        let body = code.finish(pool).map_err(|error| {
            Diagnostic::error(
                "NTS4009",
                format!("primitive conversion method of `{owner}`: {error}"),
                origin.location,
            )
        })?;
        builder.method(access::PUBLIC, name, "()Lnts/rt/NtsValue;", Some(body));
    }
    Ok(())
}

/// Publish the same fixed string-message slot that native descriptors carry.
fn thrown_message_method(
    package: &str,
    program: &JvmProgram<'_>,
    layout: &nts_core::hir::Layout,
    builder: &mut ClassBuilder,
    pool: &mut Pool,
    origin: &nts_semantic_schema::Origin,
) -> Result<(), Diagnostic> {
    let Some(field) = layout.message_field() else {
        return Ok(());
    };
    let class = builder.name.clone();
    let owner = types::class_name(package, layout);
    let name = hierarchy::field_name(program, layout, field as usize).ok_or_else(|| {
        Diagnostic::error(
            "NTS4009",
            format!(
                "the message field of `{}` has no published JVM name",
                layout.name
            ),
            origin.location,
        )
    })?;
    // The symbolic reference qualifies the read with the receiver's type.
    // An inherited slot's declaring class decides its physical descriptor.
    let carrier = hierarchy::resolved_field(program, layout, field as usize).is_some_and(|field| {
        program
            .slot_strings
            .field(program, field.owner, field.index)
    });
    let descriptor = if carrier {
        builder::slots::DESCRIPTOR
    } else {
        "Ljava/lang/String;"
    };
    let mut code = Code::new(vec![VType::Object(class)], 1);
    code.load(origin, Kind::Ref, 0);
    code.get_field(origin, pool, &owner, &name, descriptor);
    if carrier {
        builder::slots::snapshot(&mut code, pool, origin);
    }
    code.ret(origin, Some(Kind::Ref));
    let rendered = code.finish(pool).map_err(|error| {
        Diagnostic::error(
            "NTS4009",
            format!(
                "the uncaught message projection for `{}` could not be written: {error}",
                layout.name
            ),
            origin.location,
        )
    })?;
    builder.method(
        access::PUBLIC,
        types::THROWN_MESSAGE,
        "()Ljava/lang/String;",
        Some(rendered),
    );
    builder
        .interfaces
        .push(types::THROWN_MESSAGE_INTERFACE.to_owned());
    Ok(())
}

/// The body of one `nts$print`: `owner` is the class declaring it (the type
/// of `this`), `name` what a refusal names (the layout, or the class whose
/// identity subclass this is, as C's per-class descriptor names it), and
/// `printed` the decision it answers by -- a layout's own entry on its
/// class, a class's own on its identity subclass.
fn print_body(
    package: &str,
    program: &JvmProgram<'_>,
    layout: &nts_core::hir::Layout,
    owner: &str,
    name: &str,
    printed: Option<&Printed>,
    pool: &mut Pool,
) -> Result<nts_jvm_emitter::Body, Diagnostic> {
    let origin = &program_origin(program);
    let mut code = Code::new(vec![VType::Object(owner.to_owned())], 1);
    let by = match printed {
        Some(Printed::By(function)) => program_function(package, program, function),
        _ => None,
    };
    match (printed, by) {
        (Some(Printed::By(_)), Some((func, signature))) => {
            call_on_this(&mut code, pool, package, program, func, &signature, origin);
        }
        (Some(Printed::Object), _) => code.const_string(origin, pool, "[object Object]"),
        // Its name in a built-in's text, or the refusal `runtime/c` makes for
        // a null `function_name`.
        (Some(Printed::Function), _) => {
            if let Some(FunctionName::Is(name)) = program.function_names.get(&layout.name) {
                code.const_string(
                    origin,
                    pool,
                    &format!("function {name}() {{ [native code] }}"),
                );
            } else {
                code.const_string(origin, pool, name);
                code.invoke_static(
                    origin,
                    pool,
                    "nts/rt/NtsValue",
                    "unnamed",
                    "(Ljava/lang/String;)Ljava/lang/String;",
                );
            }
        }
        (Some(Printed::BoundFunction), _) => {
            code.const_string(origin, pool, "function () { [native code] }");
        }
        // Refused, or a function this lane did not emit: the runtime names the
        // type and refuses, as `runtime/c` does for a null `to_string`.
        _ => {
            code.const_string(origin, pool, name);
            code.invoke_static(
                origin,
                pool,
                "nts/rt/NtsValue",
                "unprintable",
                "(Ljava/lang/String;)Ljava/lang/String;",
            );
        }
    }
    code.ret(origin, Some(Kind::Ref));
    code.finish(pool).map_err(|error| {
        Diagnostic::error(
            "NTS4009",
            format!("how `{}` prints could not be written: {error}", layout.name),
            origin.location,
        )
    })
}

/// `nts$name`, what a function of this layout is called
/// (`Program::function_names`), which `NtsValue.functionName` calls for a
/// `.name` the type does not settle: the name, or for a bound function whose
/// target is a value, `"bound "` and the target's. A layout with no entry does
/// not implement `NtsNamed`, and the runtime refuses it by name, as
/// `runtime/c` does for a null `function_name`.
fn naming_method(
    package: &str,
    program: &JvmProgram<'_>,
    layout: &nts_core::hir::Layout,
    builder: &mut ClassBuilder,
    pool: &mut Pool,
    origin: &nts_semantic_schema::Origin,
) -> Result<(), Diagnostic> {
    let Some(name) = program.function_names.get(&layout.name) else {
        return Ok(());
    };
    if builder
        .methods
        .iter()
        .any(|method| method.name == types::NAME)
    {
        return Err(Diagnostic::error(
            "NTS4009",
            format!(
                "`{}` declares a member named `{}`, which this backend reserves for what a \
                 function is called",
                layout.name,
                types::NAME
            ),
            origin.location,
        ));
    }
    let class = types::class_name(package, layout);
    if let FunctionName::Is(text) = name {
        return named(builder, pool, &class, text, origin);
    }
    // A bound function's: `"bound "` and its target's, which is field 0,
    // where `lower_bind` stores it.
    let Some(descriptor) = layout.fields.first().and_then(|field| {
        types::field_descriptor(
            types::Shape::packaged(program, package).field(layout, 0),
            &field.ty,
        )
    }) else {
        return Err(Diagnostic::error(
            "NTS4009",
            format!(
                "`{}` is a bound function whose target has no representation",
                layout.name
            ),
            origin.location,
        ));
    };
    let field = hierarchy::field_name(program, layout, 0).ok_or_else(|| {
        name_refusal(
            program,
            "a bound name field has unavailable source identity".to_owned(),
        )
    })?;
    let mut code = Code::new(vec![VType::Object(class.clone())], 1);
    code.load(origin, Kind::Ref, 0);
    code.get_field(origin, pool, &class, &field, &descriptor);
    code.invoke_static(
        origin,
        pool,
        "nts/rt/NtsValue",
        "boundName",
        "(Ljava/lang/Object;)Ljava/lang/String;",
    );
    named_by(builder, pool, code, &class, origin)
}

/// `nts$name` answering `text`, and `NtsNamed` declared.
fn named(
    builder: &mut ClassBuilder,
    pool: &mut Pool,
    class: &str,
    text: &str,
    origin: &nts_semantic_schema::Origin,
) -> Result<(), Diagnostic> {
    let mut code = Code::new(vec![VType::Object(class.to_owned())], 1);
    code.const_string(origin, pool, text);
    named_by(builder, pool, code, class, origin)
}

/// `nts$class`, what this class is called in the program where its JVM name
/// is not that, and `NtsClassNamed` declared: the name `runtime/c` reads off
/// its descriptor, which `NtsRuntime.className` reads here.
fn class_named(
    builder: &mut ClassBuilder,
    pool: &mut Pool,
    class: &str,
    text: &str,
    origin: &nts_semantic_schema::Origin,
) -> Result<(), Diagnostic> {
    if builder
        .methods
        .iter()
        .any(|method| method.name == types::CLASS_NAME)
    {
        return Err(Diagnostic::error(
            "NTS4009",
            format!(
                "`{text}` declares a member named `{}`, which this backend reserves for what a \
                 class is called",
                types::CLASS_NAME
            ),
            origin.location,
        ));
    }
    let mut code = Code::new(vec![VType::Object(class.to_owned())], 1);
    code.const_string(origin, pool, text);
    code.ret(origin, Some(Kind::Ref));
    let rendered = code.finish(pool).map_err(|error| {
        Diagnostic::error(
            "NTS4009",
            format!("what `{text}` is called could not be written: {error}"),
            origin.location,
        )
    })?;
    builder.method(
        access::PUBLIC,
        types::CLASS_NAME,
        "()Ljava/lang/String;",
        Some(rendered),
    );
    builder.interfaces.push(types::CLASS_NAMED.to_owned());
    Ok(())
}

/// `nts$name` as `code` computes it, onto the stack, and `NtsNamed` declared.
fn named_by(
    builder: &mut ClassBuilder,
    pool: &mut Pool,
    mut code: Code,
    class: &str,
    origin: &nts_semantic_schema::Origin,
) -> Result<(), Diagnostic> {
    code.ret(origin, Some(Kind::Ref));
    let rendered = code.finish(pool).map_err(|error| {
        Diagnostic::error(
            "NTS4009",
            format!("what `{class}` is called could not be written: {error}"),
            origin.location,
        )
    })?;
    builder.method(
        access::PUBLIC,
        types::NAME,
        "()Ljava/lang/String;",
        Some(rendered),
    );
    builder.interfaces.push(types::NAMED.to_owned());
    Ok(())
}

/// A function of this program and its descriptor, by name.
fn program_function<'p>(
    package: &str,
    program: &'p JvmProgram<'p>,
    name: &str,
) -> Option<(&'p nts_core::hir::Func, String)> {
    let func = program.funcs.iter().find(|func| func.name == name)?;
    body::signature(package, program, func).map(|signature| (func, signature))
}

/// `Program.<func>(this)`, leaving its answer on the stack.
fn call_on_this(
    code: &mut Code,
    pool: &mut Pool,
    package: &str,
    program: &JvmProgram<'_>,
    func: &nts_core::hir::Func,
    signature: &str,
    origin: &nts_semantic_schema::Origin,
) {
    code.load(origin, Kind::Ref, 0);
    code.invoke_static(
        origin,
        pool,
        &body::program_class(package),
        entry::implementation_name(program, func),
        signature,
    );
}

/// The `nts.rt` interfaces this layout implements, from the shape of its
/// dispatched `call`.
///
/// Deduplicated, because two slots can name one function -- a class inheriting
/// a callback and redeclaring it would otherwise list the interface twice, and
/// a duplicate entry in `interfaces` is a class file the verifier rejects.
fn callback_interfaces(
    package: &str,
    program: &JvmProgram<'_>,
    layout: &nts_core::hir::Layout,
) -> Vec<&'static str> {
    let mut found: Vec<&'static str> = Vec::new();
    // A written signature's interface comes from its face, which reads the
    // checker's signature; its dispatch table has no typed `call` since A6.
    if let Some(face) = face::of(package, program, layout) {
        found.push(face.interface);
    }
    for name in layout.methods.values() {
        if hierarchy::member_name(name) != "call" {
            continue;
        }
        let Some(interface) = program
            .funcs
            .iter()
            .find(|func| &func.name == name)
            .and_then(|func| instance_descriptor(package, program, func))
            .and_then(|descriptor| types::callback_interface(&descriptor))
        else {
            continue;
        };
        if !found.contains(&interface) {
            found.push(interface);
        }
    }
    found
}

/// A method with a **bound interface's own descriptor**, delegating to ours.
///
/// A TypeScript class may `implements View.OnTouch`, and the emitted class says
/// so -- but the interface declares `onTouch(II)Z` and every TypeScript
/// `number` is a `double`, so ours is `onTouch(DD)Z`. Those are different
/// methods to the JVM, so the class claimed an interface it did not implement
/// and the first dispatch through it was `IncompatibleClassChangeError`, at run
/// time, in the caller's Java.
///
/// **Not the byte-identical bridge [`bridge_for`] emits.** That one exists for
/// descriptors differing only in reference types, where the same code verifies
/// under both. A width is not like that: the body would load an `int` where it
/// expects a `double`. This converts each parameter, calls ours, and converts
/// the result back.
/// The body of a bridge: convert each parameter, call ours, convert the result.
///
/// Split out of [`foreign_bridges`] because "what does this method do" and
/// "which methods does this class need" are two questions, and the first is
/// where every width decision lives.
#[allow(clippy::too_many_arguments)]
#[expect(clippy::too_many_lines, reason = "over 100 lines once formatted")]
fn bridge_body(
    package: &str,
    program: &JvmProgram<'_>,
    layout: &nts_core::hir::Layout,
    ours: &nts_core::hir::Func,
    want: &str,
    full: &str,
    pool: &mut Pool,
    origin: &nts_semantic_schema::Origin,
) -> Result<nts_jvm_emitter::Body, Diagnostic> {
    let Some(parameters) = nts_jvm_emitter::descriptor::parameters(want) else {
        return Err(Diagnostic::error(
            "NTS4008",
            format!("a bridge against the unreadable descriptor `{want}`"),
            origin.location,
        ));
    };
    let mut locals = vec![VType::Object(types::class_name(package, layout))];
    for spelled in &parameters {
        locals.push(match *spelled {
            "I" | "S" | "B" | "C" | "Z" => VType::Integer,
            "J" => VType::Long,
            "F" => VType::Float,
            "D" => VType::Double,
            other => VType::Object(other.trim_matches(|c| c == 'L' || c == ';').to_owned()),
        });
    }
    let slots: u16 = locals.iter().map(VType::slots).sum();
    let mut code = Code::new(locals, slots);

    // **Ask which lane this is, before touching anything.**
    //
    // A Java framework may call a bound interface from a thread we do not own --
    // `Loader.load` in `tests/interop/android-shape` is exactly that shape --
    // and everything in this runtime except the inbox is confined to one lane.
    // Running a TypeScript body on a framework thread mutates that lane's heap
    // from outside it, with no happens-before edge. `NtsInbox`'s own header is
    // blunt about the consequence: a reader "may observe stale bytes
    // indefinitely with no race in the JavaScript sense. On x86 it will appear
    // to work. Android is ARM."
    //
    // Until 2026-09-15 the bridge went straight to the body and the crossing was
    // silent. It is not that the refusal had to be written -- `NtsEnv.current`
    // has always thrown `the default environment belongs to another lane` for a
    // second lane, by name, with the remedy in the message. **Nothing asked it.**
    // The body reached the table directly and never called into `NtsEnv` at all,
    // so the check that existed was never on the path that needed it.
    //
    // The result is discarded: this is a question, not a value. One `ThreadLocal`
    // get per callback on the lane, which is the UI path's whole cost, against a
    // corruption that only appears on the platform this lane is for.
    //
    // **When the shape can be delivered, ask the runtime instead.** It answers
    // `false` for "you are already on this closure's lane, run the body" and
    // `true` for "posted, you are done" -- and throws for anything else, which
    // is the thread that owns no lane and the inbox that is full. One question,
    // one boolean, and every piece of policy in a file that can be read.
    if let Some(delivery) = types::deliverable(want) {
        let direct = code.label();
        code.load(origin, Kind::Ref, 0);
        match delivery.method {
            "()V" => {}
            "([BDD)V" | "(Ljava/lang/String;)V" => code.load(origin, Kind::Ref, 1),
            _ => code.load(origin, Kind::Double, 1),
        }
        code.invoke_static(
            origin,
            pool,
            types::FOREIGN,
            delivery.deliver,
            delivery.delivers,
        );
        code.branch_zero(origin, nts_jvm_emitter::Compare::Eq, direct);
        code.ret(origin, None);
        code.bind(direct);
    } else {
        code.invoke_static(origin, pool, types::ENV, "current", "()Lnts/rt/NtsEnv;");
        code.pop(origin, 1);
    }

    code.load(origin, Kind::Ref, 0);
    let mut at: u16 = 1;
    for (spelled, param) in parameters.iter().zip(ours.params.iter().skip(1)) {
        let Some(kind) = types::kind(&param.ty) else {
            continue;
        };
        match *spelled {
            "I" | "S" | "B" | "C" | "Z" => {
                code.load(origin, Kind::Int, at);
                if kind == Kind::Double {
                    code.convert(origin, nts_jvm_emitter::insn::I2D, Kind::Int, Kind::Double);
                }
                at += 1;
            }
            "D" => {
                code.load(origin, Kind::Double, at);
                at += 2;
            }
            // A Java array meeting a typed array. The same copy a
            // bound method's *return* takes -- `NtsViewU8.from` and
            // its siblings -- because it is the same boundary read the
            // other way: a view is a window onto a buffer and a Java
            // array has none.
            spelled if spelled.starts_with('[') => {
                code.load(origin, Kind::Ref, at);
                at += 1;
                if let Some(want) =
                    types::descriptor(types::Shape::packaged(program, package), &param.ty)
                    && let Some(view) = want.strip_prefix('L').and_then(|it| it.strip_suffix(';'))
                    && view.starts_with("nts/rt/NtsView")
                {
                    code.invoke_static(origin, pool, view, "from", &format!("({spelled}){want}"));
                }
            }
            _ => {
                code.load(origin, kind, at);
                at += kind.words();
            }
        }
    }
    code.invoke_static(
        origin,
        pool,
        &body::program_class(package),
        entry::implementation_name(program, ours),
        full,
    );
    // The interface's return, from ours. `Z` against `Z` needs nothing;
    // a `double` answering an `I` takes the same `ToInt32` a bound
    // argument takes, because it is the same boundary.
    let returns = want.rsplit(')').next().unwrap_or("");
    let held = types::kind(&ours.return_type);
    if returns == "I" && held == Some(Kind::Double) {
        code.invoke_static(origin, pool, crate::body::RUNTIME, "toInt32", "(D)I");
    }
    code.ret(
        origin,
        match returns {
            "V" => None,
            "I" | "S" | "B" | "C" | "Z" => Some(Kind::Int),
            "J" => Some(Kind::Long),
            "F" => Some(Kind::Float),
            "D" => Some(Kind::Double),
            _ => Some(Kind::Ref),
        },
    );
    code.finish(pool).map_err(|error| {
        Diagnostic::error(
            "NTS4008",
            format!(
                "the bridge for `{}` could not be written: {error}",
                ours.name
            ),
            origin.location,
        )
    })
}

/// Whether this layout's class carries the lane its closure belongs to.
///
/// **One derivation, read from two places.** `foreign_bridges` uses it to emit
/// the field and `ops::coerce_callback` to emit the store that fills it; a
/// second copy of the rule would put the store on a class without the field, or
/// the field on a class nothing writes -- and the first is a `NoSuchFieldError`
/// at link time while the second is silent.
///
/// True exactly when some foreign interface this layout implements declares a
/// member the inbox can carry. `void` is necessary -- posting runs later and
/// there is nobody left to return a value to -- and not sufficient: the runtime
/// holds a holder for a fixed set of argument shapes, and a `void` member
/// outside them has nowhere to put its arguments. [`types::deliverable`] is the
/// set, and is the same function the bridge asks when it emits the post.
pub(crate) fn carries_env(
    package: &str,
    program: &JvmProgram<'_>,
    layout: &nts_core::hir::Layout,
) -> bool {
    let mut wanted: Vec<String> = hierarchy::implemented(package, program, layout);
    for id in &layout.types {
        for interface in closure_interfaces(program).get(id).into_iter().flatten() {
            if !wanted.iter().any(|it| it == interface) {
                wanted.push(interface.clone());
            }
        }
    }
    wanted
        .iter()
        .filter(|it| nts_core::hir::runtime::is_foreign_layout_name(it))
        .any(|interface| {
            program.foreign.iter().any(|(key, row)| {
                row.kind == nts_core::hir::runtime::ForeignKind::Interface
                    && key
                        .split_once(':')
                        .and_then(|(head, want)| {
                            head.rsplit_once('.').map(|(owner, _)| (owner, want))
                        })
                        .is_some_and(|(owner, want)| {
                            owner == interface && types::deliverable(want).is_some()
                        })
            })
        })
}

/// The body of a posted closure's callback method.
///
/// Four shapes, written out rather than adapted generically, because there are
/// four and a generic adapter with one real case reads as though it handles
/// more than it does. Each brings the holder's arguments to what our function
/// takes and calls it -- the same two steps the foreign bridge takes, from a
/// different starting descriptor.
fn delivered_body(
    (package, program): (&str, &JvmProgram<'_>),
    layout: &nts_core::hir::Layout,
    ours: &nts_core::hir::Func,
    delivery: &types::Deliverable,
    full: &str,
    pool: &mut Pool,
    origin: &nts_semantic_schema::Origin,
) -> Result<nts_jvm_emitter::Body, Diagnostic> {
    let this = VType::Object(types::class_name(package, layout));
    let locals = match delivery.method {
        "()V" => vec![this],
        "([BDD)V" => {
            vec![
                this,
                VType::Object("[B".to_owned()),
                VType::Double,
                VType::Double,
            ]
        }
        "(D)V" => vec![this, VType::Double],
        _ => vec![this, VType::Object("java/lang/String".to_owned())],
    };
    // **Summed, not written down.** A `double` is two slots, so `([BDD)V` is
    // six and not four -- and writing the number out gave five, which the JVM
    // rejects at load with `ClassFormatError: Arguments can't fit into locals`.
    // Every parameter of a callback arrives assigned, so the prologue has
    // nothing to initialise and the count is the whole frame.
    let slots: u16 = locals.iter().map(VType::slots).sum();
    let mut code = Code::new(locals, slots);
    code.initialize_locals(origin, slots);
    code.load(origin, Kind::Ref, 0);
    match delivery.method {
        "()V" => {}
        "([BDD)V" => {
            // The holder's window, honoured rather than ignored.
            code.load(origin, Kind::Ref, 1);
            code.load(origin, Kind::Double, 2);
            code.load(origin, Kind::Double, 4);
            code.invoke_static(
                origin,
                pool,
                "nts/rt/NtsViewU8",
                "from",
                "([BDD)Lnts/rt/NtsViewU8;",
            );
        }
        "(D)V" => code.load(origin, Kind::Double, 1),
        _ => code.load(origin, Kind::Ref, 1),
    }
    code.invoke_static(
        origin,
        pool,
        &body::program_class(package),
        entry::implementation_name(program, ours),
        full,
    );
    code.ret(origin, None);
    code.finish(pool).map_err(|error| {
        Diagnostic::error(
            "NTS4008",
            format!(
                "the delivery for `{}` could not be written: {error}",
                ours.name
            ),
            origin.location,
        )
    })
}

/// The `Nts*Callback` method a posted closure is driven through.
///
/// **The inbox needs a shape it already has a holder for.** `NtsForeign.postBytes`
/// takes an `NtsBytesCallback` and captures the array, the offset and the length
/// beside it; the closure implementing that interface is what lets the runtime's
/// existing helper own the holder, so no class is generated per bridge.
///
/// The body is the foreign bridge's, reached the same way: bring the arguments
/// to what our function takes, then call it. The difference is the offset and
/// length, which `postBytes` carries and which this must honour -- a callback
/// reading the whole array would be ignoring two of its own parameters, correct
/// only while every poster passes the whole array.
/// The field a closure carries its lane in, and the two accessors
/// `NtsLaneBound` declares.
///
/// Split from [`foreign_bridges`] because it is not a bridge: a bridge adapts
/// one of *our* functions to a descriptor a jar declared, and this is storage
/// plus the pair of methods that reach it. The two share only the question of
/// whether this class needs a lane at all, which [`carries_env`] answers for
/// both.
fn lane_accessors(
    package: &str,
    layout: &nts_core::hir::Layout,
    pool: &mut Pool,
    builder: &mut ClassBuilder,
    origin: &nts_semantic_schema::Origin,
) -> Result<(), Diagnostic> {
    builder.field(access::PACKAGE, types::ENV_MEMBER, types::ENV_DESCRIPTOR);
    let mut code = Code::new(
        vec![
            VType::Object(types::class_name(package, layout)),
            VType::Object(types::ENV.to_owned()),
        ],
        2,
    );
    code.initialize_locals(origin, 2);
    code.load(origin, Kind::Ref, 0);
    code.load(origin, Kind::Ref, 1);
    code.put_field(
        origin,
        pool,
        &types::class_name(package, layout),
        types::ENV_MEMBER,
        types::ENV_DESCRIPTOR,
    );
    code.ret(origin, None);
    let body = code.finish(pool).map_err(|error| {
        Diagnostic::error(
            "NTS4008",
            format!(
                "the lane setter for `{}` could not be written: {error}",
                layout.name
            ),
            origin.location,
        )
    })?;
    builder.method(
        access::PUBLIC,
        generated_members::BIND_LANE.to_owned(),
        format!("({}){}", types::ENV_DESCRIPTOR, "V"),
        Some(body),
    );

    // And the reader, so `NtsForeign` can decide delivery without the
    // emitter naming a generated field from inside the runtime.
    let mut code = Code::new(vec![VType::Object(types::class_name(package, layout))], 1);
    code.initialize_locals(origin, 1);
    code.load(origin, Kind::Ref, 0);
    code.get_field(
        origin,
        pool,
        &types::class_name(package, layout),
        types::ENV_MEMBER,
        types::ENV_DESCRIPTOR,
    );
    code.ret(origin, Some(Kind::Ref));
    let body = code.finish(pool).map_err(|error| {
        Diagnostic::error(
            "NTS4008",
            format!(
                "the lane reader for `{}` could not be written: {error}",
                layout.name
            ),
            origin.location,
        )
    })?;
    builder.method(
        access::PUBLIC,
        generated_members::LANE.to_owned(),
        format!("(){}", types::ENV_DESCRIPTOR),
        Some(body),
    );
    Ok(())
}

fn deliverable_bridges(
    package: &str,
    program: &JvmProgram<'_>,
    layout: &nts_core::hir::Layout,
    pool: &mut Pool,
    builder: &mut ClassBuilder,
    origin: &nts_semantic_schema::Origin,
) -> Result<(), Diagnostic> {
    let mut seen: Vec<&'static str> = Vec::new();
    let mut wanted: Vec<String> = hierarchy::implemented(package, program, layout);
    for id in &layout.types {
        for interface in closure_interfaces(program).get(id).into_iter().flatten() {
            if !wanted.iter().any(|it| it == interface) {
                wanted.push(interface.clone());
            }
        }
    }
    for interface in wanted {
        if !nts_core::hir::runtime::is_foreign_layout_name(&interface) {
            continue;
        }
        let mut rows: Vec<(&str, &str)> = program
            .foreign
            .iter()
            .filter(|(_, row)| row.kind == nts_core::hir::runtime::ForeignKind::Interface)
            .filter_map(|(key, _)| {
                let (head, want) = key.split_once(':')?;
                let (owner, member) = head.rsplit_once('.')?;
                (owner == interface).then_some((member, want))
            })
            .collect();
        rows.sort_unstable();
        for (_, want) in rows {
            let Some(delivery) = types::deliverable(want) else {
                continue;
            };
            // One class may implement two jar interfaces of the same shape; the
            // method is the shape's, so emitting it twice is a duplicate member
            // the JVM refuses at load.
            if seen.contains(&delivery.interface) {
                continue;
            }
            seen.push(delivery.interface);
            builder.interfaces.push(delivery.interface.to_owned());
            let closure = format!("{}#call", layout.name);
            let Some(ours) = program.funcs.iter().find(|f| f.name == closure) else {
                continue;
            };
            let Some(full) = body::signature(package, program, ours) else {
                continue;
            };
            let body = delivered_body(
                (package, program),
                layout,
                ours,
                &delivery,
                &full,
                pool,
                origin,
            )?;
            builder.method(
                access::PUBLIC,
                "call".to_owned(),
                delivery.method.to_owned(),
                Some(body),
            );
        }
    }
    Ok(())
}

/// Overloads that let a Java caller pass a lambda, and the adapters they need.
///
/// `eachUpTo(double, Fn3__5)` gains `eachUpTo(double, NtsNumberCallback)`, whose
/// body wraps the interface in an adapter and calls the real one. Overloading
/// rather than replacing: a TypeScript caller still passes its own closure to
/// the `Fn` form, `javac` picks the most specific for a real closure, and only a
/// lambda -- which is not an `Fn` -- reaches the wrapper.
fn lambda_overloads(
    package: &str,
    program: &JvmProgram<'_>,
    builder: &mut ClassBuilder,
    pool: &mut Pool,
    origin: &nts_semantic_schema::Origin,
    publications: &mut publication::Plan<'_, '_>,
) -> Vec<Diagnostic> {
    let mut diagnostics = Vec::new();
    let mut adapters: std::collections::BTreeMap<String, (&'static str, String)> =
        std::collections::BTreeMap::new();

    for func in &program.funcs {
        if !func.exported || method_of(program, func).is_some() {
            continue;
        }
        let Some(descriptor) = body::signature(package, program, func) else {
            continue;
        };
        let Some(parameters) = nts_jvm_emitter::descriptor::parameters(&descriptor) else {
            continue;
        };
        let swaps: Vec<(usize, String, &'static str, String)> = func
            .params
            .iter()
            .enumerate()
            .filter_map(|(at, param)| {
                lambda_interface(package, program, &param.ty)
                    .map(|(base, i, call)| (at, base, i, call))
            })
            .collect();
        if swaps.is_empty() {
            continue;
        }
        for (_, base, interface, call) in &swaps {
            adapters.insert(base.clone(), (interface, call.clone()));
        }
        match lambda_forward(
            (package, program),
            func,
            &descriptor,
            &parameters,
            &swaps,
            pool,
            origin,
        ) {
            Ok((want, body)) => {
                if let Err(diagnostic) = publish(
                    package,
                    builder,
                    program,
                    func,
                    access::PUBLIC | access::STATIC,
                    &body::method_name(&func.name),
                    &want,
                    body,
                    pool,
                ) {
                    diagnostics.push(diagnostic);
                }
            }
            Err(diagnostic) => diagnostics.push(diagnostic),
        }
    }

    for (base, (interface, call)) in adapters {
        publications.lambda(base, interface, call);
    }
    diagnostics
}

/// The lambda-accepting overload's descriptor and body.
///
/// Split from [`lambda_overloads`], which decides *which* functions get one:
/// this decides what the one it gets looks like. The seam is where the loop
/// ends and the single function begins, and it is also where the line count
/// stopped being about one thing.
fn lambda_forward(
    (package, program): (&str, &JvmProgram<'_>),
    func: &nts_core::hir::Func,
    descriptor: &str,
    parameters: &[&str],
    swaps: &[(usize, String, &'static str, String)],
    pool: &mut Pool,
    origin: &nts_semantic_schema::Origin,
) -> Result<(String, nts_jvm_emitter::Body), Diagnostic> {
    let swapped = |at: usize| swaps.iter().find(|(which, _, _, _)| *which == at);

    let mut want = String::from("(");
    let mut locals: Vec<VType> = Vec::new();
    for (at, spelled) in parameters.iter().enumerate() {
        if let Some((_, _, interface, _)) = swapped(at) {
            want.push('L');
            want.push_str(interface);
            want.push(';');
            locals.push(VType::Object((*interface).to_owned()));
        } else {
            want.push_str(spelled);
            locals.push(match *spelled {
                "I" | "S" | "B" | "C" | "Z" => VType::Integer,
                "J" => VType::Long,
                "F" => VType::Float,
                "D" => VType::Double,
                other => VType::Object(other.trim_matches(|c| c == 'L' || c == ';').to_owned()),
            });
        }
    }
    let returns = descriptor.rsplit(')').next().unwrap_or("V");
    want.push(')');
    want.push_str(returns);

    let slots: u16 = locals.iter().map(VType::slots).sum();
    let mut code = Code::new(locals.clone(), slots);
    code.initialize_locals(origin, slots);
    let mut at: u16 = 0;
    for (which, local) in locals.iter().enumerate() {
        if let Some((_, base, interface, _)) = swapped(which) {
            let adapter = format!("{base}$Lambda");
            code.new_object(origin, pool, &adapter);
            code.dup(origin);
            code.load(origin, Kind::Ref, at);
            code.invoke_special(
                origin,
                pool,
                &adapter,
                "<init>",
                &format!("(L{interface};)V"),
            );
        } else {
            let kind = match local {
                VType::Double => Kind::Double,
                VType::Long => Kind::Long,
                VType::Float => Kind::Float,
                VType::Integer => Kind::Int,
                _ => Kind::Ref,
            };
            code.load(origin, kind, at);
        }
        at += local.slots();
    }
    code.invoke_static(
        origin,
        pool,
        &body::program_class(package),
        entry::implementation_name(program, func),
        descriptor,
    );
    code.ret(
        origin,
        if returns == "V" {
            None
        } else {
            types::kind(&func.return_type)
        },
    );
    let body = code.finish(pool).map_err(|error| {
        Diagnostic::error(
            "NTS4003",
            format!(
                "the lambda overload for `{}`: {error}",
                nts_core::hir::own::source_name(&func.name)
            ),
            origin.location,
        )
    })?;
    Ok((want, body))
}

/// The closure base a parameter names, when Java could pass a lambda for it.
///
/// A closure's base is an `abstract class`, not an interface, and that is
/// deliberate: a closure call is `invokevirtual` on it, and making it an
/// interface would turn every closure call in every program into
/// `invokeinterface` to serve the ones Java reaches. So a lambda cannot be
/// passed directly -- Java has no syntax for an abstract class -- and the base
/// already implements the matching `Nts*Callback`, which Java *can* lambda.
fn lambda_interface(
    package: &str,
    program: &JvmProgram<'_>,
    ty: &nts_core::hir::HirType,
) -> Option<(String, &'static str, String)> {
    // The layout the parameter's *type* names, and its face: the descriptor
    // spells a signature as the callable root, which no layout is named, and
    // the typed `call` this used to find is not declared since A6.
    let nts_core::hir::HirType::Managed(nts_core::hir::ManagedType::Object(id)) = ty else {
        return None;
    };
    let layout = program.layout(*id)?;
    let face = face::of(package, program, layout)?;
    Some((
        types::class_name(package, layout),
        face.interface,
        face.typed,
    ))
}

/// The class that lets a Java lambda stand in for a closure.
///
/// `final class Fn3__5$Lambda extends Fn3__5 { NtsNumberCallback it; call(d) { it.call(d); } }`
///
/// **One allocation, and only where Java passes a lambda.** A TypeScript caller
/// passes its own closure and never reaches this; the cost lands on the crossing
/// that could not happen at all before, which is the shape this lane prefers to
/// a wrapper on the common path.
fn lambda_adapter(
    package: &str,
    program: &JvmProgram<'_>,
    base: &str,
    interface: &'static str,
    call: &str,
    origin: &nts_semantic_schema::Origin,
) -> Result<nts_jvm_emitter::Class, Diagnostic> {
    let name = format!("{base}$Lambda");
    let held = format!("L{interface};");
    let held_field = generated_members::INTERFACE_HELD;
    let mut pool = Pool::new();
    let mut builder = ClassBuilder::new(name.clone(), base.to_owned());
    // `final` because nothing may extend an adapter, and `SourceFile` because
    // every other generated class carries one -- a frame in a stack trace with
    // no source name is the one that stops a reader.
    builder.access |= access::FINAL;
    builder.source_file = Some("nts".to_owned());
    builder.field(access::PACKAGE, held_field, held.clone());

    // `<init>(I)V`: super(), then store the interface.
    let mut code = Code::new(
        vec![
            VType::Object(name.clone()),
            VType::Object(interface.to_owned()),
        ],
        2,
    );
    code.initialize_locals(origin, 2);
    code.load(origin, Kind::Ref, 0);
    code.invoke_special(origin, &mut pool, base, "<init>", "()V");
    code.load(origin, Kind::Ref, 0);
    code.load(origin, Kind::Ref, 1);
    code.put_field(origin, &mut pool, &name, held_field, &held);
    code.ret(origin, None);
    let body = code.finish(&pool).map_err(|error| {
        Diagnostic::error(
            "NTS4003",
            format!("the lambda adapter's constructor: {error}"),
            origin.location,
        )
    })?;
    builder.method(access::PUBLIC, "<init>", format!("({held})V"), Some(body));

    // `call(...)`: forward to the interface, whose method is also `call`.
    // **The uniform entry, not a typed `call`**: since A6 the signature class
    // declares `erased_call` abstract and its typed `call` concretely over it
    // (`face::typed_call`), so an adapter implements the entry -- unbox each
    // written position, call the Java lambda through its interface, answer
    // `undefined` because every callback interface returns `void`.
    let face = program
        .layouts
        .iter()
        .find(|layout| types::class_name(package, layout) == base)
        .and_then(|layout| face::of(package, program, layout))
        .filter(|face| face.typed == call)
        .ok_or_else(|| {
            Diagnostic::error(
                "NTS4003",
                format!("the lambda adapter for `{base}` has no typed face"),
                origin.location,
            )
        })?;
    lambda_members(package, program, &face, &mut builder, &mut pool, origin)?;

    // What it is called: `""`. To the program a Java lambda is an anonymous
    // function, whose `name` is `""` -- the language's answer, not a guess --
    // and it prints as one, `function () { [native code] }`.
    named(&mut builder, &mut pool, &name, "", origin)?;

    builder.build(pool).map_err(|error| {
        Diagnostic::error(
            "NTS4003",
            format!("the lambda adapter `{name}`: {error}"),
            origin.location,
        )
    })
}

fn callback_array_reader<'p>(
    package: &str,
    program: &'p JvmProgram<'_>,
    slot: Option<u32>,
    arity: usize,
    origin: &nts_semantic_schema::Origin,
) -> Result<Option<(usize, &'p str, String)>, Diagnostic> {
    let Some((first, name)) = slot
        .and_then(|slot| program.supplied_call_slots.get(&slot))
        .and_then(|call| call.array_reader.as_ref())
        .filter(|(first, _)| *first < arity)
    else {
        return Ok(None);
    };
    program
        .funcs
        .iter()
        .find(|func| &func.name == name)
        .and_then(|func| {
            let signature = body::signature(package, program, func)?;
            Some((*first, entry::implementation_name(program, func), signature))
        })
        .map(Some)
        .ok_or_else(|| {
            Diagnostic::error(
                "NTS4003",
                format!("the lambda adapter's position reader `{name}` is missing"),
                origin.location,
            )
        })
}

fn lambda_members(
    package: &str,
    program: &JvmProgram<'_>,
    face: &face::Face,
    builder: &mut ClassBuilder,
    pool: &mut Pool,
    origin: &nts_semantic_schema::Origin,
) -> Result<(), Diagnostic> {
    let held = format!("L{};", face.interface);
    // The ordinary uniform entry, and its raising variant where the root
    // declares one, with **one body**: a Java lambda cannot raise a JavaScript
    // error -- it fails by a Java exception, which propagates as one -- so the
    // raising entry is the ordinary entry and never sets the flag. Leaving it
    // abstract was UNFILLED (`dns`' `Fn25__188$Lambda`, 2026-10-04).
    let mut members: Vec<_> = uniform_entries_with_slots(package, program)
        .into_iter()
        .map(|(slot, member, descriptor)| (Some(slot), member, descriptor))
        .collect();
    if !members
        .iter()
        .any(|(_, member, descriptor)| *member == face.member && *descriptor == face.erased)
    {
        members.push((None, face.member.clone(), face.erased.clone()));
    }
    for (slot, member, descriptor) in members {
        let parameters = nts_jvm_emitter::descriptor::parameters(&descriptor).unwrap_or_default();
        let mut locals = vec![VType::Object(builder.name.clone())];
        locals.extend(
            parameters
                .iter()
                .filter_map(|ty| nts_jvm_emitter::descriptor::verification_type(ty)),
        );
        let slots = locals.iter().map(VType::slots).sum();
        let mut code = Code::new(locals, slots);
        let reader = callback_array_reader(package, program, slot, face.params.len(), origin)?;
        code.load(origin, Kind::Ref, 0);
        code.get_field(
            origin,
            pool,
            &builder.name,
            generated_members::INTERFACE_HELD,
            &held,
        );
        // Local `n` is the entry's parameter `n`, every one a reference: the
        // closure, the call's `this`, which a Java lambda has no use for, and
        // then the arguments.
        for (at, ty) in face.params.iter().enumerate() {
            let local = at + nts_core::hir::UNIFORM_ARGUMENTS;
            if let Some((first, name, signature)) = &reader
                && at >= *first
            {
                let array =
                    u16::try_from(first + nts_core::hir::UNIFORM_ARGUMENTS).unwrap_or(u16::MAX);
                code.load(origin, Kind::Ref, array);
                #[allow(clippy::cast_precision_loss)]
                code.const_double(origin, pool, (at - first) as f64);
                code.invoke_static(origin, pool, &body::program_class(package), name, signature);
            } else if parameters.get(local - 1) == Some(&types::VALUE_DESCRIPTOR) {
                code.load(origin, Kind::Ref, u16::try_from(local).unwrap_or(u16::MAX));
            } else {
                code.get_static(
                    origin,
                    pool,
                    types::VALUE,
                    "UNDEFINED_VALUE",
                    types::VALUE_DESCRIPTOR,
                );
            }
            face::unboxed(&mut code, pool, origin, ty);
        }
        code.invoke_interface(origin, pool, face.interface, "call", &face.typed);
        code.get_static(
            origin,
            pool,
            types::VALUE,
            "UNDEFINED_VALUE",
            types::VALUE_DESCRIPTOR,
        );
        code.ret(origin, Some(Kind::Ref));
        let body = code.finish(pool).map_err(|error| {
            Diagnostic::error(
                "NTS4003",
                format!("the lambda adapter's entry: {error}"),
                origin.location,
            )
        })?;
        builder.method(access::PUBLIC, member, descriptor, Some(body));
    }

    Ok(())
}

/// Add a function to the program class, with its generic signature if it has one.
///
/// **The whole of why this is a function and not two lines inline.** A generic
/// signature is the exception -- most methods have none -- so the decision is a
/// branch at every publish, and a branch repeated is a branch that drifts. The
/// alternative was a `match` at the one call site, which pushed `emit` over the
/// line limit and buried a one-sentence decision in the middle of a loop about
/// something else.
#[allow(clippy::too_many_arguments)]
fn publish(
    package: &str,
    builder: &mut ClassBuilder,
    program: &JvmProgram<'_>,
    func: &nts_core::hir::Func,
    access: u16,
    name: &str,
    descriptor: &str,
    body: nts_jvm_emitter::Body,
    pool: &mut Pool,
) -> Result<(), Diagnostic> {
    let implementation = entry::implementation_name(program, func);
    let bridge = entry::bridge(package, program, func, descriptor, implementation, pool);
    let internal_access = if entry::needs_bridge(func) {
        access | nts_jvm_emitter::class::access::SYNTHETIC
    } else {
        access
    };
    match generic_signature(package, program, func, descriptor, false) {
        Some(generic) => {
            builder.method_generic(
                internal_access,
                implementation,
                descriptor,
                generic,
                Some(body),
            );
        }
        None => builder.method(internal_access, implementation, descriptor, Some(body)),
    }
    // A Java entry can exceed the parameter-slot limit even when the internal
    // descriptor fits. Publish the implementation (including refusal stubs)
    // independently, so kept compiled callers always have a target.
    if let Some((descriptor, body)) = bridge? {
        let access = access & !nts_jvm_emitter::class::access::SYNTHETIC;
        match generic_signature(package, program, func, &descriptor, true) {
            Some(generic) => builder.method_generic(access, name, descriptor, generic, Some(body)),
            None => builder.method(access, name, descriptor, Some(body)),
        }
    }
    Ok(())
}

/// A method's generic signature, or `None` when the descriptor already says
/// everything.
///
/// Built beside the descriptor rather than instead of it: the two must agree
/// after erasure, and the cheapest way to keep them agreeing is to derive both
/// from the same types in the same order. Returns `None` when nothing in the
/// signature is parameterised, so the attribute appears only where it says
/// something -- an attribute on every method would be bytes that mean nothing
/// and one more thing to keep true.
fn generic_signature(
    package: &str,
    program: &JvmProgram<'_>,
    func: &nts_core::hir::Func,
    descriptor: &str,
    entry: bool,
) -> Option<String> {
    let shape = types::Shape::packaged(program, package);
    let mut rendered = String::from("(");
    let mut interesting = false;
    for (index, param) in func.params.iter().enumerate() {
        let shape = shape.parameter(func, index);
        let plain = if entry {
            types::entry_descriptor(shape, &param.ty)?
        } else {
            types::descriptor(shape, &param.ty)?
        };
        match types::parameterised(shape, &param.ty) {
            Some(generic) => {
                interesting = true;
                rendered.push_str(&generic);
            }
            None => rendered.push_str(&plain),
        }
    }
    rendered.push(')');
    let shape = shape.returned(func);
    match types::parameterised(shape, &func.return_type) {
        Some(generic) => {
            interesting = true;
            rendered.push_str(&generic);
        }
        None => rendered.push_str(
            (if entry && crate::entry::unsigned32(&func.return_type) {
                types::entry_descriptor(shape, &func.return_type)
            } else {
                types::return_descriptor(shape, &func.return_type)
            })
            .as_deref()
            .unwrap_or("V"),
        ),
    }
    // The erasure has to be the descriptor. If it is not, this lane has built a
    // signature for a shape it does not really emit, and an attribute nobody can
    // act on is worse than none: `javac` reads it in preference to the
    // descriptor.
    (interesting && erases_to(&rendered, descriptor)).then_some(rendered)
}

/// Whether a generic signature erases to a descriptor, by stripping every
/// `<...>` and comparing.
fn erases_to(signature: &str, descriptor: &str) -> bool {
    let mut erased = String::with_capacity(signature.len());
    let mut depth = 0usize;
    for ch in signature.chars() {
        match ch {
            '<' => depth += 1,
            '>' => depth = depth.saturating_sub(1),
            other if depth == 0 => erased.push(other),
            _ => {}
        }
    }
    erased == descriptor
}

fn foreign_bridges(
    package: &str,
    program: &JvmProgram<'_>,
    layout: &nts_core::hir::Layout,
    handed_to: &FxHashMap<nts_semantic_schema::TypeId, Vec<String>>,
    pool: &mut Pool,
    builder: &mut ClassBuilder,
    origin: &nts_semantic_schema::Origin,
) -> Result<(), Diagnostic> {
    // Deduplicated: a class can both declare `implements View.OnTouch` and be
    // handed to one, and emitting the bridge twice is a duplicate member the
    // JVM refuses at load -- which the emitter's own accounting caught rather
    // than the verifier, and said so by name.
    let mut wanted: Vec<String> = hierarchy::implemented(package, program, layout);
    for id in &layout.types {
        for interface in handed_to.get(id).into_iter().flatten() {
            if !wanted.iter().any(|it| it == interface) {
                wanted.push(interface.clone());
            }
        }
    }
    for interface in wanted {
        if !nts_core::hir::runtime::is_foreign_layout_name(&interface) {
            continue;
        }
        let mut rows: Vec<(&str, &str)> = program
            .foreign
            .iter()
            .filter(|(_, row)| row.kind == nts_core::hir::runtime::ForeignKind::Interface)
            .filter_map(|(key, _)| {
                let (head, want) = key.split_once(':')?;
                let (owner, member) = head.rsplit_once('.')?;
                (owner == interface).then_some((member, want))
            })
            .collect();
        // Sorted, so the emitted class does not reorder between runs.
        rows.sort_unstable();
        for (member, want) in rows {
            // A closure's single method is `call`, whatever the interface
            // names its own -- `View.OnTouch.onTouch` is served by
            // `Closure0#call`. Looked up by the interface's name first so a
            // class that really declares it wins.
            let named = format!("{}#{member}", layout.name);
            let closure = format!("{}#call", layout.name);
            let Some(ours) = program
                .funcs
                .iter()
                .find(|f| f.name == named)
                .or_else(|| program.funcs.iter().find(|f| f.name == closure))
            else {
                continue;
            };
            let Some(mine) = instance_descriptor(package, program, ours) else {
                continue;
            };
            if mine == want {
                continue;
            }
            let Some(full) = body::signature(package, program, ours) else {
                continue;
            };
            let rendered = bridge_body(package, program, layout, ours, want, &full, pool, origin)?;
            builder.method(
                access::PUBLIC | access::BRIDGE | access::SYNTHETIC,
                member.to_owned(),
                want.to_owned(),
                Some(rendered),
            );
        }
    }

    // **The lane this closure belongs to, captured where it crosses.**
    //
    // A framework may call a bound interface from a thread we do not own, and
    // everything here except the inbox is confined to one lane. To deliver such
    // a call rather than refuse it, the bridge has to know *which* lane -- and
    // it cannot ask when it runs, because by then it is on the wrong thread.
    //
    // Set at the crossing rather than at construction: a `ClosureStatic`
    // singleton is built in `<clinit>`, which may run on any thread that first
    // touches the class, while handing a closure to Java is always the
    // program's own code and therefore always on the lane.
    //
    // Package-private, like every generated field: `nts/gen/Program` writes it
    // and nothing outside the package may.
    if carries_env(package, program, layout) {
        lane_accessors(package, layout, pool, builder, origin)?;
        builder.interfaces.push(types::LANE_BOUND.to_owned());
        deliverable_bridges(package, program, layout, pool, builder, origin)?;
    }
    Ok(())
}

/// Choose an explicitly recorded identity projection's direct body only when
/// the complete machine signature and absence contract already agree. This is
/// a one-edge owned proof, never body-name or bytecode equivalence. Keeping
/// chains conservative avoids introducing a general alias-resolution policy.
/// Void carries no result or absence conversion; value results must retain
/// their exact absence interpretation as well as their machine descriptor.
fn identity_forwarder_target<'a>(
    package: &str,
    program: &'a JvmProgram<'_>,
    projected: &'a nts_core::hir::Func,
) -> &'a nts_core::hir::Func {
    let Some(name) = program.identity_projections.get(&projected.name) else {
        return projected;
    };
    if program.identity_projections.contains_key(name) {
        return projected;
    }
    let Some(target) = program.funcs.iter().find(|func| &func.name == name) else {
        return projected;
    };
    if projected.abstract_declaration
        || target.abstract_declaration
        || projected.params.len() != target.params.len()
        || projected.return_type != target.return_type
        || (projected.return_type != nts_core::hir::HirType::Void
            && projected.result_absent != target.result_absent)
        || projected.params.first().map(|param| &param.ty)
            != target.params.first().map(|param| &param.ty)
        || !projected
            .params
            .iter()
            .zip(&target.params)
            .all(|(one, other)| one.shape == other.shape)
    {
        return projected;
    }
    let Some(descriptor) = instance_descriptor(package, program, projected) else {
        return projected;
    };
    if instance_descriptor(package, program, target).as_ref() != Some(&descriptor) {
        return projected;
    }
    target
}

struct DispatchForwarder<'a> {
    slot: usize,
    target: &'a nts_core::hir::Func,
    full: String,
    member: String,
    descriptor: String,
    bridge: Option<Bridge>,
    compatibility: Option<String>,
}

/// One instance method per dispatch slot, forwarding to the static body.
///
/// The bodies stay static on `nts/gen/Program`, and each class gets a four-byte
/// `aload_0; invokestatic; return` per slot it implements. That is deliberate
/// and it is the cheaper half of a fork:
///
/// - A direct call stays `invokestatic`, which is what most calls are. Moving
///   the bodies onto the classes would make every call to a method virtual,
///   and C2 would have to devirtualise back to where it started.
/// - Nothing about how a body is emitted changes -- the signature, the slots
///   and the prologue are the same whether or not a method is dispatched.
/// - A forwarder is far below `FreqInlineSize`, so C2 inlines it away and the
///   frame does not exist at run time.
///
/// The overriding is done by the forwarders' *names and descriptors*, which is
/// why `slot` is unused on this backend: the JVM has its own vtable, and naming
/// the method lets the JIT devirtualise through class-hierarchy analysis. It
/// also means an override and the thing it overrides must agree on the
/// descriptor exactly -- if they do not, the JVM sees two unrelated methods,
/// both present, and dispatch quietly picks the wrong one with no verifier
/// error. `signatures::specialize` pinning anything a dispatch table names and
/// `unerase::narrow_returns` excluding `dispatched` are what make them agree
/// today, so the agreement is **checked here** rather than assumed.
#[expect(clippy::too_many_lines, reason = "over 100 lines once formatted")]
fn dispatch_forwarders(
    package: &str,
    program: &JvmProgram<'_>,
    layout: &nts_core::hir::Layout,
    suspended_entry: Option<&nts_core::hir::Func>,
    builder: &mut ClassBuilder,
    pool: &mut Pool,
) -> Result<(), Diagnostic> {
    let origin = program_origin(program);
    // **One JVM method per name and descriptor, whatever number of slots
    // reach it.** A class implementing an interface can hold one function in
    // two slots -- its own and the interface's -- and the JVM dispatches both
    // by name and descriptor, so a second declaration is not a second entry
    // but a duplicate member the class is refused for: stream's
    // `ClassicReadableSource` declared `__$asyncIterator$3288()` twice, so it
    // was never written and four runtime modules could not load (jvm-verifies
    // cause H). Two different bodies under one key must decline by name.
    // Include inherited entries: a newly declared method must not silently
    // replace an inherited interface's different absence conversion.
    let mut forwarded: FxHashMap<(String, String), &nts_core::hir::Func> = FxHashMap::default();
    // An async-generator resume can also be the already-published suspension
    // callback. Both requests must join by their actual implementation owner,
    // before another body is rendered. A different owner still conflicts.
    if let Some(target) = suspended_entry {
        forwarded.insert(
            (generated_members::RESUME.to_owned(), "()V".to_owned()),
            target,
        );
    }
    let mut planned = Vec::new();
    for (&slot, func_name) in &layout.methods {
        let slot = slot as usize;
        let selector =
            u32::try_from(slot).is_ok_and(|slot| program.interface_access.contains_selector(slot));
        let Some(target) = program.funcs.iter().find(|f| &f.name == func_name) else {
            // A slot naming a function the program does not carry is a fact
            // about the IR, not about this backend, so it is reported rather
            // than skipped -- a silently absent forwarder is an
            // `AbstractMethodError` at run time.
            return Err(Diagnostic::error(
                "NTS4008",
                format!(
                    "`{}` dispatches slot {slot} to `{func_name}`, which this program does not define",
                    layout.name
                ),
                origin.location,
            ));
        };
        // A field family's accessor declared and not given here: a class
        // answers it with the family's default (`split_faces::implement`),
        // and only a row is a forwarder. Left abstract, `new` on a face's own
        // class would be an `InstantiationError`.
        if selector && target.abstract_declaration {
            continue;
        }
        // Canonicalize the proven identity before grouping by the published
        // member. Both slot orders then select the same actual direct body.
        let target = identity_forwarder_target(package, program, target);
        let Some(full) = body::signature(package, program, target) else {
            return Err(Diagnostic::error(
                "NTS4008",
                format!("`{func_name}` has no representable signature to dispatch to"),
                origin.location,
            ));
        };
        // The declaring layout's name, not the implementer's. See
        // `hierarchy::declared_member`: a generator frame fills a slot declared
        // as `Generator0#resume` with a free function called `upTo__resume`, and
        // naming the forwarder after the implementer is an `AbstractMethodError`
        // the verifier cannot catch.
        let member = hierarchy::declared_member(program, layout, slot)
            .map_err(|reason| name_refusal(program, reason))?
            .unwrap_or_else(|| hierarchy::member_name(func_name));
        let descriptor = instance_descriptor(package, program, target).ok_or_else(|| {
            Diagnostic::error(
                "NTS4008",
                format!("`{func_name}` has no receiver to dispatch on"),
                origin.location,
            )
        })?;
        // A field family's row is called by the family's declared accessor,
        // name and descriptor (`JvmProgram::selector`). A row in another
        // representation -- `MIMEParams#keys#frame`'s `force` returns its own
        // `boolean` where the accessor returns an erased value -- is a method
        // no call reaches, and was a whole class declined under NTS4009. C
        // would call it through the declared signature. It answers by name
        // instead, under the declaration's descriptor, if a call arrives.
        // And a row whose family's declaration reachability removed is one
        // no call names at all, so it is not a method: `MIMEParams`' frames
        // were declined whole for one in `fs`.
        let declaration = program
            .selector(slot)
            .map(|name| program.funcs.iter().find(|f| f.name == name));
        if selector && matches!(declaration, Some(None)) {
            continue;
        }
        if selector
            && let Some(wanted) = declaration
                .flatten()
                .and_then(|declared| instance_descriptor(package, program, declared))
            && wanted != descriptor
        {
            if !builder
                .methods
                .iter()
                .any(|m| m.name == member && m.descriptor == wanted)
            {
                let body = split_faces::refusing(
                    &types::class_name(package, layout),
                    &wanted,
                    &format!(
                        "`{}`'s row for `{member}` is `{descriptor}` where the family's \
                         accessor is `{wanted}`",
                        layout.name
                    ),
                    pool,
                    &origin,
                )?;
                builder.method(access::PUBLIC, member, wanted, Some(body));
            }
            continue;
        }
        // The agreement that dispatch depends on, asserted where it is cheap --
        // and where the disagreement is one the JVM has an answer for, taken.
        //
        // A method returning `this` narrows its return type in every subclass:
        // `Counter.bump(): Counter` and `Doubling.bump(): Doubling`. That is a
        // covariant override, which Java has had since 5 and the *JVM* has
        // never had -- a method is identified by name and descriptor, so those
        // two are unrelated and dispatch through `Counter` would miss the
        // override entirely. javac's answer is a **bridge**: a second method on
        // the subclass with the inherited descriptor, whose body is the
        // forwarder's, and which the verifier accepts because a `Doubling`
        // returned where `Counter` is declared is an ordinary widening.
        //
        // Only the *return* may differ. Covariant parameters are not
        // overriding in any language on this platform -- they are overloading,
        // and a bridge would silently make one call the other.
        if let Some(previous) = forwarded.get(&(member.clone(), descriptor.clone())) {
            if previous.name == target.name {
                continue;
            }
            return Err(dispatch_conflict(
                layout,
                &previous.name,
                func_name,
                &member,
                &descriptor,
                &origin,
            ));
        }
        forwarded.insert((member.clone(), descriptor.clone()), target);
        // The class this one inherits the slot from: the nearest above it that
        // declares the slot, not only its immediate base (`declaring_base`).
        let declaring = hierarchy::declaring_base(program, layout, slot);
        // Emit only where the implementation differs from the inherited one,
        // after checking coherence across the complete table.
        if declaring.is_some_and(|(_, inherited)| inherited == func_name) {
            continue;
        }
        // What this forwarder overrides: the superclass that declares the
        // slot, else an interface that does -- `Narrow implements Sink` takes
        // `take()` where `Sink` declares `take(D)D`, and with only the
        // superclass asked there was no base, no bridge and an
        // `AbstractMethodError` at the call.
        let overridden = declaring
            .map(|(base, _)| base)
            .or_else(|| hierarchy::declaring_interface(program, layout, slot));
        let bridge = bridge_for(
            package,
            program,
            layout,
            overridden,
            slot,
            &member,
            &descriptor,
            &origin,
        )?;
        planned.push(DispatchForwarder {
            slot,
            target,
            full,
            member,
            descriptor,
            bridge,
            compatibility: program.guarded_member(slot).and_then(|_| {
                hierarchy::original_declared_member(program, layout, slot)
                    .ok()
                    .flatten()
            }),
        });
    }

    // Public compatibility entries share ownership BEFORE any bridge is chosen.
    // A dropped-tail adapter must keep suppressing its target's bridge in
    // either logical slot order; ClassBuilder alone is too late to prove it.
    let mut compatibility_entries = Vec::new();
    for entry in &planned {
        if let Some(plain) = &entry.compatibility {
            let key = (plain.clone(), entry.descriptor.clone());
            if let std::collections::hash_map::Entry::Vacant(vacant) = forwarded.entry(key) {
                vacant.insert(entry.target);
                compatibility_entries.push(DispatchForwarder {
                    slot: entry.slot,
                    target: entry.target,
                    full: entry.full.clone(),
                    member: plain.clone(),
                    descriptor: entry.descriptor.clone(),
                    bridge: None,
                    compatibility: None,
                });
            }
        }
    }
    planned.extend(compatibility_entries);

    // Decide bridge ownership against every concrete slot, before emission.
    // A covariant bridge can share a slot forwarder only when lowering proved
    // that it calls exactly this target without changing any argument or result.
    // Keep ClassBuilder.methods as the canonical member table: all subsequent
    // readers see the complete dispatch surface when this function returns.
    let mut bridged: FxHashMap<(String, String), &nts_core::hir::Func> = FxHashMap::default();
    for DispatchForwarder {
        slot,
        target,
        full,
        member,
        descriptor,
        bridge,
        compatibility,
    } in planned
    {
        let func_name = &target.name;
        let bridge = if let Some(bridge) = bridge {
            let key = (member.clone(), bridge.descriptor.clone());
            if let Some(replacement) = forwarded.get(&key) {
                if program.identity_projections.get(&replacement.name) != Some(func_name) {
                    return Err(dispatch_conflict(
                        layout,
                        &replacement.name,
                        func_name,
                        &member,
                        &bridge.descriptor,
                        &origin,
                    ));
                }
                None
            } else if let Some(previous) = bridged.get(&key) {
                if previous.name != *func_name {
                    return Err(dispatch_conflict(
                        layout,
                        &previous.name,
                        func_name,
                        &member,
                        &bridge.descriptor,
                        &origin,
                    ));
                }
                None
            } else {
                bridged.insert(key, target);
                Some(bridge)
            }
        } else {
            None
        };

        // An abstract declaration gets the method with no `Code`, and the
        // verifier is what makes the absence safe: `invokevirtual` on an
        // abstract method is legal exactly because a receiver can only be a
        // subclass that overrode it, and `new` on the abstract class does not
        // verify at all. That is the same guarantee the C lane gets from
        // nobody naming the symbol -- but enforced by the platform rather than
        // by the absence of a caller, which is the stronger of the two.
        //
        // `ACC_ABSTRACT` and `ACC_FINAL` together are rejected at load time.
        // `hierarchy::extended` is already true for any class worth declaring
        // abstract, so clearing it is belt-and-braces against a base nothing
        // happens to extend.
        if target.abstract_declaration {
            builder.access |= access::ABSTRACT;
            builder.access &= !access::FINAL;
            if let Some(plain) = compatibility {
                if hierarchy::is_interface(program, layout)
                    && !program.guarded_default(layout, slot)
                {
                    continue;
                }
                // EVERY physical abstract class needs a concrete wrapper,
                // including ordinary implementers of a marked face: an abstract
                // internal method shadows inherited defaults and burdens old
                // Java subclasses which override only the public plain method.
                let owner = types::class_name(package, layout);
                let default = guarded_members::default_forwarder(
                    package,
                    program,
                    (&owner, hierarchy::is_interface(program, layout)),
                    target,
                    (&plain, &descriptor),
                    pool,
                )?;
                builder.method(
                    access::PUBLIC | access::SYNTHETIC,
                    member,
                    descriptor,
                    Some(default),
                );
            } else {
                // **An abstract override still answers what it overrides.**
                // `abstract choose(): string` over `choose(mark): string` is a
                // second method on the JVM, and a concrete subclass agreeing
                // with its abstract parent gets no bridge of its own: without
                // this one, a call through the root was an
                // `AbstractMethodError` on every implementation below it.
                if let Some(bridge) = bridge {
                    let mut locals = dispatch_locals(package, program, layout, target, &origin)?;
                    locals.extend(bridge.dropped);
                    let class = types::class_name(package, layout);
                    let body = forwarding_bridge(
                        pool,
                        &class,
                        target,
                        &member,
                        &descriptor,
                        locals,
                        &origin,
                    )?;
                    builder.method(
                        access::PUBLIC | access::BRIDGE | access::SYNTHETIC,
                        member.clone(),
                        bridge.descriptor,
                        Some(body),
                    );
                }
                builder.method(access::PUBLIC | access::ABSTRACT, member, descriptor, None);
            }
            continue;
        }

        let locals = dispatch_locals(package, program, layout, target, &origin)?;
        let code_locals = locals.clone();
        let slots: u16 = locals.iter().map(VType::slots).sum();
        let mut code = Code::new(locals, slots);
        if program.is_signature_only(func_name) {
            // The virtual reference still resolves on its declared class.
            // Reaching this entry would contradict the executable dispatch rows.
            let error = "java/lang/AbstractMethodError";
            code.new_object(&origin, pool, error);
            code.dup(&origin);
            code.invoke_special(&origin, pool, error, "<init>", "()V");
            code.athrow(&origin);
        } else {
            code.load(&origin, Kind::Ref, 0);
            let mut at: u16 = 1;
            for param in target.params.iter().skip(1) {
                let Some(kind) = types::kind(&param.ty) else {
                    return Err(Diagnostic::error(
                        "NTS4008",
                        format!("`{func_name}` takes a parameter with no representation"),
                        origin.location,
                    ));
                };
                code.load(&origin, kind, at);
                at += kind.words();
            }
            if let Some(plain) = compatibility.as_ref()
                && forwarded
                    .get(&(plain.clone(), descriptor.clone()))
                    .is_some_and(|owner| owner.name == target.name)
            {
                // The public method preserves an existing Java subclass's override.
                let owner = types::class_name(package, layout);
                if builder.access & access::INTERFACE != 0 {
                    code.invoke_interface(&origin, pool, &owner, plain, &descriptor);
                } else {
                    code.invoke_virtual(&origin, pool, &owner, plain, &descriptor);
                }
            } else {
                code.invoke_static(
                    &origin,
                    pool,
                    &body::program_class(package),
                    entry::implementation_name(program, target),
                    &full,
                );
            }
            code.ret(&origin, types::kind(&target.return_type));
        }
        let rendered = code.finish(pool).map_err(|error| {
            Diagnostic::error(
                "NTS4008",
                format!("the forwarder for `{func_name}` could not be written: {error}"),
                origin.location,
            )
        })?;
        if let Some(bridge) = bridge {
            // Under the descriptor the base declared -- with slots for the
            // arguments it drops, because a method's frame starts with every
            // parameter its descriptor names -- calling the override
            // virtually (`forwarding_bridge`). `ACC_BRIDGE` is what tells a
            // reader, and any tool reading these classes, that the duplicate
            // is deliberate.
            let mut locals = code_locals.clone();
            locals.extend(bridge.dropped);
            let class = types::class_name(package, layout);
            let body =
                forwarding_bridge(pool, &class, target, &member, &descriptor, locals, &origin)?;
            builder.method(
                access::PUBLIC | access::BRIDGE | access::SYNTHETIC,
                member.clone(),
                bridge.descriptor,
                Some(body),
            );
        }
        builder.method(access::PUBLIC, member, descriptor, Some(rendered));
    }
    Ok(())
}

/// A dispatch method's frame: the receiver as this layout's class, then the
/// target's own parameters.
fn dispatch_locals(
    package: &str,
    program: &JvmProgram<'_>,
    layout: &nts_core::hir::Layout,
    target: &nts_core::hir::Func,
    origin: &nts_semantic_schema::Origin,
) -> Result<Vec<VType>, Diagnostic> {
    let mut locals = vec![VType::Object(types::class_name(package, layout))];
    for (index, param) in target.params.iter().enumerate().skip(1) {
        let Some(vtype) = types::vtype(
            types::Shape::packaged(program, package).parameter(target, index),
            &param.ty,
        ) else {
            return Err(Diagnostic::error(
                "NTS4008",
                format!("`{}` takes a parameter with no representation", target.name),
                origin.location,
            ));
        };
        locals.push(vtype);
    }
    Ok(locals)
}

fn dispatch_conflict(
    layout: &nts_core::hir::Layout,
    previous: &str,
    target: &str,
    member: &str,
    descriptor: &str,
    origin: &nts_semantic_schema::Origin,
) -> Diagnostic {
    Diagnostic::error(
        "NTS4001",
        format!(
            "`{}` needs distinct dispatch bodies `{previous}` and `{target}` \
             for JVM member `{member}{descriptor}`; one member name and descriptor \
             cannot distinguish these interface slots",
            layout.name
        ),
        origin.location,
    )
}

/// The layout this function is a method of, if it is one.
///
/// **One derivation, used twice**: the static's access flags ask it, and the
/// forwarder emission asks it. Two copies of this condition would drift into a
/// static marked synthetic with no instance method to replace it -- which is
/// not a wrong answer that runs, it is TypeScript becoming uncallable from
/// Java, because `javac` refuses to reference a synthetic member.
///
/// Ownership is read from the **type**: the lowering emits
/// `Session#bump(this: managed<obj#1>)` with the first parameter named `this`
/// and typed as the layout. The **name** is then an independent check rather
/// than the source of truth -- `<layout>#<member>` must agree -- and a
/// disagreement answers `None` rather than guessing, which keeps a
/// hand-written `function f(this: Foo)`, which TypeScript allows, from being
/// silently attached to a class.
fn method_of<'a>(
    program: &'a JvmProgram<'a>,
    func: &nts_core::hir::Func,
) -> Option<(&'a nts_core::hir::Layout, String)> {
    use nts_core::hir::{HirType, ManagedType};
    if !func.exported || func.abstract_declaration || program.is_signature_only(&func.name) {
        return None;
    }
    let receiver = func.params.first()?;
    if receiver.name != "this" {
        return None;
    }
    let HirType::Managed(ManagedType::Object(owner)) = &receiver.ty else {
        return None;
    };
    let (declared, member) = func.name.split_once('#')?;
    if member.is_empty() {
        return None;
    }
    let layout = program
        .layouts
        .iter()
        .find(|layout| layout.types.contains(owner) && layout.name == declared)?;
    Some((layout, member.to_owned()))
}

/// Instance methods on a layout's class, forwarding to the statics its methods
/// were lowered to.
///
/// # Why this exists
///
/// Every TypeScript method lowers to a free function, so a Java caller had to
/// write `Program.Session$bump(s)` rather than `s.bump()`. That is correct and
/// it reads as internals -- `$` is the JVM's own mark for a compiler-generated
/// name (`Outer$Inner`, `lambda$main$0`, `this$0`), so a caller typing one is
/// typing something that looks like it was not meant for them.
///
/// **Measured at zero.** `benchmarks/interop-facade` times the same static called
/// directly against the same static called through a forwarder: minima of
/// 458.96 ns and 457.43 ns over four sittings, with the spread *within* each arm
/// (6.2 ns) larger than the difference between them. Three instructions that C2
/// and ART inline away.
///
/// Our own call sites are untouched: they still `invokestatic` the original,
/// because `Callee::Direct` never looks here.
///
/// # How ownership is recovered, without asking HIR to carry it
///
/// `Func` has no owner field, and `Layout.methods` is the *dispatch* table, so
/// a non-virtual method is in neither. What the lowering does record is
/// structural: `export func Session#bump(this: managed<obj#1>)` -- **the first
/// parameter is named `this` and typed as the layout**, set deliberately in
/// `lower`.
///
/// So ownership is read from the **type**, and the name is an independent
/// check rather than the source of truth: the function must also be called
/// `<layout>#<member>`. Two derivations that must agree, with the second
/// asserting rather than computing -- and a disagreement skips the method
/// rather than guessing, which keeps a `this`-parameter function that a user
/// wrote by hand (TypeScript allows `function f(this: Foo)`) from being
/// silently attached to a class as a method.
fn member_forwarders(
    package: &str,
    program: &JvmProgram<'_>,
    layout: &nts_core::hir::Layout,
    builder: &mut ClassBuilder,
    pool: &mut Pool,
) -> Result<(), Diagnostic> {
    let class = types::class_name(package, layout);
    let origin = program_origin(program);

    for func in &program.funcs {
        let Some((owner, member)) = method_of(program, func) else {
            continue;
        };
        if owner.name != layout.name {
            continue;
        }

        let Some(signature) = body::signature(package, program, func) else {
            continue;
        };
        // The forwarder's own descriptor is the static's minus the receiver.
        let Some(rest) = signature.strip_prefix(&format!("(L{class};")) else {
            continue;
        };
        let forwarded = format!("({rest}");

        let shape = types::Shape::packaged(program, package);
        let mut locals = vec![VType::Object(class.clone())];
        let mut slots = 1u16;
        let mut ok = true;
        for (index, param) in func.params.iter().enumerate().skip(1) {
            let (Some(vtype), Some(kind)) = (
                types::vtype(shape.parameter(func, index), &param.ty),
                types::kind(&param.ty),
            ) else {
                ok = false;
                break;
            };
            // `Kind::words` is slots and stack words both -- "which is why the
            // JVM calls both category". A `long` or a `double` is two.
            slots += kind.words();
            locals.push(vtype);
        }
        if !ok {
            continue;
        }

        let mut code = Code::new(locals, slots);
        code.load(&origin, Kind::Ref, 0);
        let mut at = 1u16;
        for param in &func.params[1..] {
            let Some(kind) = types::kind(&param.ty) else {
                break;
            };
            code.load(&origin, kind, at);
            at += kind.words();
        }
        code.invoke_static(
            &origin,
            pool,
            &body::program_class(package),
            entry::implementation_name(program, func),
            &signature,
        );
        code.ret(&origin, types::kind(&func.return_type));

        let rendered = code.finish(pool).map_err(|error| {
            Diagnostic::error(
                "NTS4009",
                format!(
                    "the forwarder for `{member}` on `{}` could not be written: {error}",
                    layout.name
                ),
                origin.location,
            )
        })?;
        let name = body::method_name(&member);
        // Already declared by `dispatch_forwarders`, which ran first and had
        // more to say about it. A second copy is not a bigger surface: the JVM
        // rejects the whole class at load, which is what `DuplicateMember`
        // catches and what cost all eight `awfy-*` rows their JVM column
        // between 2026-09-13 and 2026-09-15 -- every one of those classes has a
        // `benchmark()D` that is an override.
        if builder
            .methods
            .iter()
            .any(|m| m.name == name && m.descriptor == forwarded)
        {
            continue;
        }
        builder.method(access::PUBLIC, name, forwarded, Some(rendered));
    }
    Ok(())
}

/// The body of a covariant or parameter-dropping bridge: receive the base's
/// parameters, forward those the override declares, and call the override
/// **virtually** at its own descriptor. `locals` is the whole frame, the
/// dropped arguments' slots included, and nothing reads them.
///
/// **Virtually, as javac's bridges do, not the forwarder's static call.** A
/// subclass that re-overrides the method at the *narrower* descriptor gets no
/// bridge of its own -- it agrees with its parent -- so it is reached through
/// this one. A bridge that byte-copied the forwarder's `invokestatic` ran the
/// parent's body instead: `Ring.copy(): Circle` over `Circle.copy(): Circle`
/// over `Shape.copy(): Shape`, called through a `Shape`, answered "circle"
/// where node answers "ring" (tests/programs/a-re-overridden-covariant-method-
/// through-its-root). Ported from Codex 67fe165df.
fn forwarding_bridge(
    pool: &mut Pool,
    class: &str,
    target: &nts_core::hir::Func,
    member: &str,
    derived: &str,
    locals: Vec<VType>,
    origin: &nts_semantic_schema::Origin,
) -> Result<nts_jvm_emitter::code::Body, Diagnostic> {
    let slots: u16 = locals.iter().map(VType::slots).sum();
    let mut code = Code::new(locals, slots);
    code.load(origin, Kind::Ref, 0);
    let mut at: u16 = 1;
    for param in target.params.iter().skip(1) {
        let Some(kind) = types::kind(&param.ty) else {
            break;
        };
        code.load(origin, kind, at);
        at += kind.words();
    }
    code.invoke_virtual(origin, pool, class, member, derived);
    code.ret(origin, types::kind(&target.return_type));
    code.finish(pool).map_err(|error| {
        Diagnostic::error(
            "NTS4008",
            format!("the bridge for `{member}` on `{class}` could not be written: {error}"),
            origin.location,
        )
    })
}

/// A bridge an override needs: the descriptor the base declared, and the
/// verification types of the base's parameters the override does not declare,
/// which the bridge receives and drops.
struct Bridge {
    descriptor: String,
    dropped: Vec<VType>,
}

/// The bridge an override needs, or `None` when it agrees with what it
/// overrides and no bridge is called for.
///
/// Refuses when they disagree in a way the JVM has no answer for.
#[allow(clippy::too_many_arguments)]
fn bridge_for(
    package: &str,
    program: &JvmProgram<'_>,
    layout: &nts_core::hir::Layout,
    base: Option<&nts_core::hir::Layout>,
    slot: usize,
    member: &str,
    descriptor: &str,
    origin: &nts_semantic_schema::Origin,
) -> Result<Option<Bridge>, Diagnostic> {
    let Some((overridden, inherited)) = base
        .and_then(|b| hierarchy::method_at(b, slot))
        .and_then(|name| program.funcs.iter().find(|f| &f.name == name))
        .and_then(|f| Some((f, instance_descriptor(package, program, f)?)))
        .filter(|(_, inherited)| inherited != descriptor)
    else {
        return Ok(None);
    };
    // **Fewer parameters than the base declares**, `class Transform { _read() }`
    // over `Readable._read(size)`. JavaScript passes the argument and the
    // override ignores it. C calls the narrower function through the base's
    // prototype, an arity mismatch the standard leaves undefined and every ABI
    // we target tolerates: the extra argument sits in a register the callee
    // ignores. (`-fsanitize=function` cannot isolate it -- it flags the
    // receiver's pointer type on every override, same arity or not.) The JVM
    // names a method by its descriptor and
    // declined `Transform`, `DuplexSide` and `IncomingMessage` under this
    // refusal -- stream, zlib, crypto, fs and http with them (jvm-verifies
    // cause E, an-override-declaring-fewer-parameters). A bridge with the
    // base's descriptor that receives the rest and drops it is that
    // semantics exactly, and it is the one other disagreement this answers:
    // the declared parameters still have to be the base's, in order.
    let declared = overridden
        .params
        .len()
        .min(1 + nts_jvm_emitter::descriptor::parameters(descriptor).map_or(0, |list| list.len()));
    let dropped: Option<Vec<VType>> = overridden
        .params
        .get(declared..)
        .unwrap_or_default()
        .iter()
        .enumerate()
        .map(|(index, param)| {
            types::vtype(
                types::Shape::packaged(program, package).parameter(overridden, declared + index),
                &param.ty,
            )
        })
        .collect();
    if let Some(dropped) = dropped
        && narrows_return(package, program, descriptor, &inherited, dropped.len())
    {
        return Ok(Some(Bridge {
            descriptor: inherited,
            dropped,
        }));
    }
    Err(Diagnostic::error(
        "NTS4009",
        format!(
            "`{}.{member}` is `{descriptor}` where the method it overrides is \
             `{inherited}` -- the JVM would treat these as two unrelated methods \
             and dispatch would silently reach the wrong one",
            layout.name
        ),
        origin.location,
    ))
}

/// Whether an override's descriptor can be reached through the base's by a
/// bridge: its parameters are the base's less the last `dropped`, and it
/// returns what the base returns or a subclass of it.
///
/// The parameters it declares must be the base's, in order: a difference
/// there is an overload, and bridging one to the other would make a call
/// reach a method that was never written for it.
fn narrows_return(
    package: &str,
    program: &JvmProgram<'_>,
    derived: &str,
    base: &str,
    dropped: usize,
) -> bool {
    let Some((_, derived_result)) = derived.split_once(')') else {
        return false;
    };
    let Some((_, base_result)) = base.split_once(')') else {
        return false;
    };
    let (Some(derived_params), Some(base_params)) = (
        nts_jvm_emitter::descriptor::parameters(derived),
        nts_jvm_emitter::descriptor::parameters(base),
    ) else {
        return false;
    };
    if derived_params.len() + dropped != base_params.len()
        || base_params[..derived_params.len()] != derived_params[..]
    {
        return false;
    }
    if derived_result == base_result {
        return dropped > 0;
    }
    let (Some(from), Some(to)) = (class_of(derived_result), class_of(base_result)) else {
        return false;
    };
    // A split face is spelled as its companion interface on either side.
    let spells = |l: &nts_core::hir::Layout, name: &str| {
        types::class_name(package, l) == name
            || (program.is_split(l) && split_faces::interface_name(package, l) == name)
    };
    let Some(layout) = program.layouts.iter().find(|l| spells(l, &from)) else {
        return false;
    };
    // **And a split face's interface is what every member of the face
    // implements** (`JvmProgram::settle_faces`), so a return narrowing to a
    // member is as covariant as one narrowing to a subclass:
    // `PerformanceMark.toJSON(): PerformanceEntryDetailJSON` over
    // `toJSON(): PerformanceEntryJSON`, once the base's face split.
    if let Some(face) = program
        .layouts
        .iter()
        .find(|l| program.is_split(l) && split_faces::interface_name(package, l) == to)
    {
        return hierarchy::ancestry(program, layout)
            .iter()
            .any(|a| std::ptr::eq(*a, face) || program.member(face, a));
    }
    hierarchy::ancestry(program, layout)
        .iter()
        .any(|a| types::class_name(package, a) == to)
}

/// The internal name inside an object descriptor, or `None` for anything else.
/// A primitive return that disagrees is not covariance and has no bridge.
fn class_of(descriptor: &str) -> Option<String> {
    descriptor
        .strip_prefix('L')
        .and_then(|rest| rest.strip_suffix(';'))
        .map(str::to_owned)
}

/// A dispatched method's descriptor as an *instance* method: its own signature
/// with the receiver dropped, because on the JVM the receiver is not a
/// parameter.
pub(crate) fn instance_descriptor(
    package: &str,
    program: &JvmProgram<'_>,
    func: &nts_core::hir::Func,
) -> Option<String> {
    let mut params = Vec::with_capacity(func.params.len());
    for (index, param) in func.params.iter().enumerate().skip(1) {
        params.push(types::descriptor(
            types::Shape::packaged(program, package).parameter(func, index),
            &param.ty,
        )?);
    }
    func.params.first()?;
    let borrowed: Vec<&str> = params.iter().map(String::as_str).collect();
    Some(nts_jvm_emitter::descriptor::method(
        &borrowed,
        &types::return_descriptor(
            types::Shape::packaged(program, package).returned(func),
            &func.return_type,
        )?,
    ))
}

/// The function that resumes this layout, where it is a suspended frame.
///
/// A scan of `Suspend` operations rather than a flag on the layout, for the
/// same reason `closure_singletons` scans: which layouts are frames is a fact
/// about the program's *operations*, and `object_class` sees one layout at a
/// time.
fn resumes(
    package: &str,
    program: &JvmProgram<'_>,
    layout: &nts_core::hir::Layout,
) -> Option<String> {
    let wanted = types::class_name(package, layout);
    for func in &program.funcs {
        for op in func.placed() {
            let nts_core::hir::OpKind::Suspend {
                frame,
                resume,
                shared: false,
                ..
            } = &op.kind
            else {
                continue;
            };
            let nts_core::hir::HirType::Managed(nts_core::hir::ManagedType::Object(id)) =
                func.values[frame.0 as usize].ty
            else {
                continue;
            };
            if program
                .layout(id)
                .map(|l| types::class_name(package, l))
                .as_deref()
                == Some(wanted.as_str())
            {
                return Some(resume.clone());
            }
        }
    }
    None
}

/// The closure classes this program uses as *values*, and the field each gets.
///
/// A scan rather than a flag on the layout: `ClosureStatic` is a fact about
/// call sites, and a closure class that is only ever constructed and called
/// needs no singleton. Sorted, so two runs of one compiler on one input emit
/// the same program -- the same rule `InstanceOf`'s class list keeps.
/// The closure classes this program *erases*, and the field each gets.
///
/// A `ClosureStatic` is already a `private static final INSTANCE`, because
/// `f === f` has to hold. Erasing one is equally constant -- the tag is
/// `FUNCTION` for every closure and the reference is that singleton -- and it
/// was rebuilt at every use: `NtsValue.ofTagged(4, closure$Closure0)`, which
/// allocates.
///
/// `optional-chain` assigns one to a field on half its iterations and measured
/// **1,600,000 bytes/op** -- 50,000 allocations of a value that could not
/// change. It was the only row in the suite where allocation was demonstrably
/// the cost, and the object being allocated was a constant.
///
/// Identity is not the reason to do this, but it is a reason it is safe: two
/// erasures of one closure are now the same `NtsValue` where they were equal
/// ones.
/// The cache key is the producer-owned source value, independent of the class
/// that physically represents it. Ordinary and erased caches share that key.
pub(crate) fn erased_field(
    program: &JvmProgram<'_>,
    id: nts_semantic_schema::TypeId,
) -> Result<String, String> {
    member_identity::static_value(program, id).map(|key| generated_members::erased_closure(&key))
}
pub(crate) fn closure_field(
    program: &JvmProgram<'_>,
    id: nts_semantic_schema::TypeId,
) -> Result<String, String> {
    member_identity::static_value(program, id).map(|key| generated_members::closure(&key))
}

pub(crate) fn closure_instances(
    package: &str,
    program: &JvmProgram<'_>,
    skipped: &rustc_hash::FxHashSet<&str>,
) -> Vec<(nts_semantic_schema::TypeId, String)> {
    let mut found = std::collections::BTreeSet::new();
    for func in program
        .funcs
        .iter()
        .filter(|func| !skipped.contains(func.name.as_str()))
    {
        // And only a *live* `ClosureStatic`: one a block holds, read by an
        // operation a block holds or by a terminator. `func.values` is the
        // arena, so it keeps ops a dropped module-scope statement left behind
        // after they were excised from every block; scanning it built a
        // singleton -- in `<clinit>` -- for timers' `Closure59` and dns'
        // `Closure122`/`123`/`206`/`207`, whose every body lowering had refused
        // and which nothing executable allocates (2026-10-04, traced by the
        // compiler lane's effects worker).
        let held: Vec<nts_core::hir::ValueId> = func
            .blocks
            .iter()
            .flat_map(|block| block.ops.iter().copied())
            .collect();
        let read: rustc_hash::FxHashSet<nts_core::hir::ValueId> = held
            .iter()
            .filter_map(|value| func.values.get(value.0 as usize))
            .flat_map(|op| nts_core::hir::operands_of(&op.kind))
            .chain(
                func.blocks
                    .iter()
                    .flat_map(|block| nts_core::hir::operands_of_terminator(&block.terminator)),
            )
            .collect();
        for value in &held {
            let Some(op) = func.values.get(value.0 as usize) else {
                continue;
            };
            if !matches!(op.kind, nts_core::hir::OpKind::ClosureStatic) || !read.contains(value) {
                continue;
            }
            if let nts_core::hir::HirType::Managed(nts_core::hir::ManagedType::Object(id)) = op.ty
                && let Some(layout) = program.layout(id)
            {
                found.insert((id, types::class_name(package, layout)));
            }
        }
    }
    found.into_iter().collect()
}

/// Declare and initialize source-site caches and closure singletons.
fn initialize_statics(
    package: &str,
    program: &JvmProgram<'_>,
    skipped: &rustc_hash::FxHashSet<&str>,
    builder: &mut ClassBuilder,
    pool: &mut Pool,
) -> Result<(), Diagnostic> {
    let instances = closure_instances(package, program, skipped);
    let singletons: Vec<_> = instances
        .iter()
        .map(|(id, class)| closure_field(program, *id).map(|field| (field, class.clone())))
        .collect::<Result<_, _>>()
        .map_err(|reason| name_refusal(program, reason))?;
    for (field, class) in &singletons {
        builder.field(
            access::PRIVATE | access::STATIC | access::FINAL,
            field.clone(),
            format!("L{class};"),
        );
    }
    let erased: Vec<_> = instances
        .iter()
        .map(|(id, class)| {
            Ok((
                erased_field(program, *id)?,
                closure_field(program, *id)?,
                class.clone(),
            ))
        })
        .collect::<Result<_, String>>()
        .map_err(|reason| name_refusal(program, reason))?;
    for (field, _, _) in &erased {
        builder.field(
            access::PRIVATE | access::STATIC | access::FINAL,
            field.clone(),
            types::VALUE_DESCRIPTOR.to_owned(),
        );
    }

    for object in nts_core::hir::templates::objects(program) {
        builder.field(
            access::PRIVATE | access::STATIC | access::FINAL,
            template_field(program, object.site).map_err(|reason| name_refusal(program, reason))?,
            types::TEMPLATE_DESCRIPTOR.to_owned(),
        );
    }
    if let Some(body) = class_initializer(package, program, &singletons, &erased, pool)? {
        builder.method(access::STATIC, "<clinit>", "()V", Some(body));
    }
    Ok(())
}

pub(crate) fn template_field(program: &JvmProgram<'_>, site: u32) -> Result<String, String> {
    member_identity::template(program, site)
}

/// `<clinit>` for nonzero globals, erased globals and immutable singleton
/// caches. No method is needed where Java's zeroed static storage suffices.
fn class_initializer(
    package: &str,
    program: &JvmProgram<'_>,
    singletons: &[(String, String)],
    erased: &[(String, String, String)],
    pool: &mut Pool,
) -> Result<Option<nts_jvm_emitter::Body>, Diagnostic> {
    let (interesting, undefined) = globals_to_write(package, program);
    let modules_wait = program
        .funcs
        .iter()
        .any(|func| func.name == nts_core::hir::lower::MODULES_UNSETTLED);
    if interesting.is_empty()
        && undefined.is_empty()
        && singletons.is_empty()
        && erased.is_empty()
        && nts_core::hir::templates::objects(program).is_empty()
        && !modules_wait
    {
        return Ok(None);
    }
    let mut code = Code::new(Vec::<VType>::new(), 0);
    let origin = program_origin(program);
    if modules_wait {
        // The launcher asks only a program that says so, so no other pays for
        // the question (`NtsMain`).
        code.const_int(&origin, pool, 1);
        code.put_static(&origin, pool, "nts/rt/NtsMain", "modulesWait", "Z");
    }
    initialize_templates(package, program, pool, &mut code)?;
    for (field, class) in singletons {
        code.new_object(&origin, pool, class);
        code.dup(&origin);
        code.invoke_special(&origin, pool, class, "<init>", "()V");
        code.put_static(
            &origin,
            pool,
            &body::program_class(package),
            field,
            &format!("L{class};"),
        );
    }
    // After the instances they wrap, and in the same method, so an erased form
    // cannot be read before the closure it names exists.
    for (field, ordinary, class) in erased {
        code.const_int(
            &origin,
            pool,
            i32::try_from(nts_core::hir::tags::FUNCTION).unwrap_or(0),
        );
        code.get_static(
            &origin,
            pool,
            &body::program_class(package),
            ordinary,
            &format!("L{class};"),
        );
        code.invoke_static(
            &origin,
            pool,
            types::VALUE,
            "ofTagged",
            "(ILjava/lang/Object;)Lnts/rt/NtsValue;",
        );
        code.put_static(
            &origin,
            pool,
            &body::program_class(package),
            field,
            types::VALUE_DESCRIPTOR,
        );
    }
    write_globals(package, program, &interesting, &undefined, pool, &mut code)?;
    let origin = program_origin(program);
    code.ret(&origin, None);
    code.finish(pool)
        .map(Some)
        .map_err(|error| initializer_refusal(program, &error.to_string()))
}

/// Module globals by index, as [`globals_to_write`] answers them.
type IndexedGlobals<'p> = Vec<(usize, &'p nts_core::hir::Global)>;

/// The module globals `<clinit>` writes, because Java's zeroed static is not
/// their zero: those whose initial value is not `+0`, and every erased one.
fn globals_to_write<'p>(
    package: &str,
    program: &'p JvmProgram<'_>,
) -> (IndexedGlobals<'p>, IndexedGlobals<'p>) {
    let interesting: Vec<_> = program
        .globals
        .iter()
        .enumerate()
        .filter(|(at, global)| {
            // Java's zero is `+0`, by its bits: `-0.0 != 0.0` is false, so a
            // global folded to `-0` -- test262's `var n_zero = -0;` -- went
            // unwritten and read `+0`, and `1 / n_zero` was `Infinity`.
            global.initial.to_bits() != 0.0f64.to_bits()
                && !matches!(global.ty, nts_core::hir::HirType::Erased)
                && types::descriptor(
                    types::Shape::packaged(program, package).global(*at),
                    &global.ty,
                )
                .is_some()
        })
        .collect();
    // **An erased global's zero is `undefined`, and Java's is `null`.** The
    // object fields' rule (`FieldFromStatic` in the constructor), for module
    // scope: on C a zeroed `NtsValue` is tag 0, which is `undefined`, so a
    // `var x;` read before anything assigns it -- hoisting makes that legal --
    // reads `undefined`. Here the static was Java `null`, which no erased value
    // is: `Number(x)` refused at run time ("Number() on a value that is not
    // there") in eight test262 `++`/`--` cases, `String(x)` in a ninth, and
    // `strictEq` threw `NullPointerException` in two more, all passing on C.
    let undefined: Vec<_> = program
        .globals
        .iter()
        .enumerate()
        .filter(|(_, global)| matches!(global.ty, nts_core::hir::HirType::Erased))
        .collect();
    (interesting, undefined)
}

/// Each of [`globals_to_write`], with its initial value.
fn write_globals(
    package: &str,
    program: &JvmProgram<'_>,
    interesting: &[(usize, &nts_core::hir::Global)],
    undefined: &[(usize, &nts_core::hir::Global)],
    pool: &mut Pool,
    code: &mut Code,
) -> Result<(), Diagnostic> {
    for &(at, global) in interesting {
        let origin = global.origin.clone();
        let descriptor = types::descriptor(
            types::Shape::packaged(program, package).global(at),
            &global.ty,
        )
        .ok_or_else(|| initializer_refusal(program, "an unrepresentable global initializer"))?;
        match types::kind(&global.ty)
            .ok_or_else(|| initializer_refusal(program, "an unrepresentable global initializer"))?
        {
            Kind::Double => code.const_double(&origin, pool, global.initial),
            #[allow(
                clippy::cast_possible_truncation,
                reason = "a float global's initial value was folded as one"
            )]
            Kind::Float => code.const_float(&origin, pool, global.initial as f32),
            #[allow(
                clippy::cast_possible_truncation,
                reason = "an integer global's initial value is whole by construction"
            )]
            Kind::Long => code.const_long(&origin, pool, global.initial as i64),
            #[allow(
                clippy::cast_possible_truncation,
                reason = "an integer global's initial value is whole by construction"
            )]
            _ => code.const_int(&origin, pool, global.initial as i32),
        }
        code.put_static(
            &origin,
            pool,
            &body::program_class(package),
            program.global_field(at),
            &descriptor,
        );
    }
    for &(at, global) in undefined {
        let origin = global.origin.clone();
        code.get_static(
            &origin,
            pool,
            types::VALUE,
            "UNDEFINED_VALUE",
            types::VALUE_DESCRIPTOR,
        );
        code.put_static(
            &origin,
            pool,
            &body::program_class(package),
            program.global_field(at),
            types::VALUE_DESCRIPTOR,
        );
    }
    Ok(())
}

/// Build each template once, without exposing its writable construction array.
fn initialize_templates(
    package: &str,
    program: &JvmProgram<'_>,
    pool: &mut Pool,
    code: &mut Code,
) -> Result<(), Diagnostic> {
    for object in nts_core::hir::templates::objects(program) {
        let origin = object.origin;
        code.const_int(
            origin,
            pool,
            i32::try_from(object.cooked.len())
                .map_err(|_| initializer_refusal(program, "a template past the JVM array limit"))?,
        );
        code.new_array(origin, pool, "Ljava/lang/String;");
        for (index, text) in object.cooked.iter().enumerate() {
            if Pool::string_text_length(text) > 65_535 {
                return Err(Diagnostic::error(
                    "NTS4003",
                    "a template string past the JVM's 65,535-byte constant limit",
                    object.origin.location,
                ));
            }
            code.dup(origin);
            code.const_int(
                origin,
                pool,
                i32::try_from(index).map_err(|_| {
                    initializer_refusal(program, "a template past the JVM array limit")
                })?,
            );
            code.const_text(origin, pool, text);
            code.array_store(origin, "Ljava/lang/String;");
        }
        code.invoke_static(
            origin,
            pool,
            types::TEMPLATE,
            "of",
            "([Ljava/lang/String;)Lnts/rt/NtsTemplate;",
        );
        code.put_static(
            origin,
            pool,
            &body::program_class(package),
            &template_field(program, object.site)
                .map_err(|reason| name_refusal(program, reason))?,
            types::TEMPLATE_DESCRIPTOR,
        );
    }
    Ok(())
}

fn initializer_refusal(program: &JvmProgram<'_>, detail: &str) -> Diagnostic {
    Diagnostic::error(
        "NTS4003",
        format!("the generated class initializer could not be written: {detail}"),
        program_origin(program).location,
    )
}

fn program_origin(program: &JvmProgram<'_>) -> nts_semantic_schema::Origin {
    program.funcs.first().map_or_else(
        || {
            nts_semantic_schema::Origin::source(nts_diagnostics::Location {
                file: nts_diagnostics::SourceId(0),
                span: nts_diagnostics::Span::new(0, 0),
            })
        },
        |func| func.origin.clone(),
    )
}

#[cfg(test)]
mod dispatch_identity_tests;

#[cfg(test)]
mod guarded_member_tests;

/// Shared JDK launch policy for tests and tooling.
pub use nts_jvm_emitter::toolchain;

#[cfg(test)]
#[path = "../tests/common/mod.rs"]
mod test_common;

/// The bound the shared driver runner (`test_common::bounded_java`) runs under.
#[cfg(test)]
#[allow(dead_code)] // The unit tests reach the runner, not every outcome accessor.
#[path = "../../../test-support/bounded_run.rs"]
mod bounded_run;

#[cfg(test)]
#[path = "../../../test-support/scratch.rs"]
mod scratch;
