use super::context::{BodyUses, Context, Emission};
use super::descriptors::{
    descriptor_for, emit_header_constants, identity_suffix, view_descriptor_name,
};
use super::fields::c_member_at;
use super::functions::value_name;
use super::literals::c_message;
use super::native_memory;
use super::types::c_type_of;
use nts_codegen_common::CodeWriter;
use nts_codegen_common::publication::{construction_entries, object_type_name};
use nts_core::hir::native::NativeAbi;
use nts_core::hir::{Func, HirType, ManagedType, OpKind, ValueId};
use nts_diagnostics::Diagnostic;
use nts_semantic_schema::Origin;
use rustc_hash::FxHashSet;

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
pub(super) fn placed(func: &Func) -> impl Iterator<Item = &nts_core::hir::Op> {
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
pub(super) struct Demand {
    /// Every class an operation of a kept body makes or tests
    /// ([`nts_core::hir::described_classes`]), and every class a host
    /// constructs through its published factory.
    pub(super) classes: FxHashSet<nts_core::hir::ClassId>,
    /// The types a kept body allocates or tests by their descriptor
    /// ([`nts_core::hir::identity_uses`]): what keeps a shape's own.
    identities: FxHashSet<nts_core::hir::ClassId>,
    /// The layouts that have descriptors ([`layouts_needing_descriptors`]).
    pub(super) layouts: FxHashSet<usize>,
}

impl Demand {
    pub(super) fn of(
        program: &Emission<'_>,
        bodies: &[(String, CodeWriter, &Func, BodyUses)],
    ) -> Self {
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
    pub(super) fn descriptors<'e>(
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

pub(super) fn published_class_layouts(program: &Emission<'_>) -> rustc_hash::FxHashSet<usize> {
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

/// The name of the single instance a named function's closure has.
/// The address of the one immortal instance of a closure with no captures.
pub(super) fn static_closure_text(
    op: &nts_core::hir::Op,
    name: &str,
    context: &Context<'_>,
) -> Result<String, Diagnostic> {
    let layout = layout_of(context.program, &op.ty, &op.origin)?;
    Ok(format!("{name} = &{};", static_closure_name(layout)))
}

pub(super) fn static_closure_name(layout: &nts_core::hir::Layout) -> String {
    format!("__nts_fnval_{}", object_type_name(layout))
}

/// A C struct per object type, and its descriptor.
///
/// A real struct rather than manual offsets, so the C compiler decides padding
/// and alignment and the emitted field access is `p->x` — which is both faster
/// to read and impossible to get wrong by an offset.
pub(super) fn emit_object_types(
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
pub(super) fn a_closure_with_nothing_to_call(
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

/// The layout an object-typed value refers to.
pub(super) fn layout_of<'a>(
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
pub(super) fn instance_of(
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
